use super::{Change, Cluster, Member, Registry, cli, token, valid_labels, valid_member};
use crate::{ApiError, internal, invalid};
use anyhow::{Result, ensure};
use axum::http::StatusCode;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::MutexGuard,
    time::{Duration, Instant},
};

const LIFETIME: Duration = Duration::from_secs(600);
const PROOF_LIFETIME: Duration = Duration::from_secs(30);

struct Invitation {
    expires: Instant,
    verified: Option<(Member, Instant)>,
}

#[derive(Default)]
struct Invitations(BTreeMap<[u8; 32], Invitation>);

#[derive(Debug, PartialEq)]
struct ProxyCheck {
    ticket: [u8; 32],
    member: Member,
    proof: String,
}

#[derive(Debug, PartialEq)]
enum Admission {
    Reply(Value),
    Verify(ProxyCheck),
    Propose(Member),
}

impl Invitations {
    fn issue(&mut self, now: Instant) -> Result<String, ApiError> {
        self.0.retain(|_, invite| invite.expires > now);
        if self.0.len() >= 128 {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "有效邀请过多，请稍后再试",
            ));
        }
        let secret = token();
        self.0.insert(
            Sha256::digest(&secret).into(),
            Invitation {
                expires: now + LIFETIME,
                verified: None,
            },
        );
        Ok(secret)
    }

    fn ticket(&mut self, digest: &[u8; 32], now: Instant) -> Result<&mut Invitation> {
        self.0
            .get_mut(digest)
            .filter(|invite| invite.expires > now)
            .ok_or_else(|| anyhow::anyhow!("invalid or expired invitation"))
    }

    fn accept(
        &mut self,
        from: u64,
        mut data: Value,
        registry: &Registry,
        now: Instant,
    ) -> Result<Admission> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Join {
            token: String,
            member: Member,
            #[serde(default)]
            check: bool,
        }
        let confirm = match data.as_object_mut().and_then(|o| o.remove("confirm")) {
            None => false,
            Some(Value::Bool(true)) if data.get("check").is_none() => true,
            Some(_) => anyhow::bail!("invalid join confirmation"),
        };
        let proof = data.as_object_mut().and_then(|o| o.remove("proof"));
        let Join {
            token,
            member,
            check,
        } = serde_json::from_value(data)?;
        if check || confirm {
            ensure!(member.addr.is_some(), "not a candidate");
        }
        let proxy = matches!(member.addr, Some(super::Address::Proxy(_)));
        let proof = match (proxy && check, proof) {
            (true, Some(Value::String(digest)))
                if digest.len() == 64 && super::canonical_hex(&digest) =>
            {
                Some(digest)
            }
            (false, None) => None,
            _ => anyhow::bail!("invalid proxy proof"),
        };
        // Only a definitive validation failure before submission lets a web
        // candidate discard its pending identity. Proposal errors are ambiguous.
        let (digest, invite) = match self.validate(from, &token, &member, registry, now) {
            Err(_) if confirm => return Ok(Admission::Reply(json!({"rejected":true}))),
            result => result?,
        };
        if let Some(proof) = proof {
            // A failed or cancelled retry must not leave an earlier check usable.
            invite.verified = None;
            return Ok(Admission::Verify(ProxyCheck {
                ticket: digest,
                member,
                proof,
            }));
        }
        if check {
            return Ok(Admission::Reply(json!({"checked":true})));
        }
        if proxy {
            ensure!(confirm, "proxy candidate must confirm");
            if !invite
                .verified
                .as_ref()
                .is_some_and(|(checked, until)| checked == &member && *until > now)
            {
                return Ok(Admission::Reply(json!({"rejected":true})));
            }
        }
        // Burn the ticket before proposing: a timed-out change may still commit.
        self.0.remove(&digest);
        Ok(Admission::Propose(member))
    }

    fn validate(
        &mut self,
        from: u64,
        token: &str,
        member: &Member,
        registry: &Registry,
        now: Instant,
    ) -> Result<([u8; 32], &mut Invitation)> {
        ensure!(token.len() == 64, "invalid invitation");
        let digest: [u8; 32] = Sha256::digest(token).into();
        let invite = self.ticket(&digest, now)?;
        ensure!(from == member.id && valid_member(member), "invalid member");
        ensure!(
            !registry.members.values().any(|m| {
                m.id == from
                    || m.key == member.key
                    || m.cert == member.cert
                    || (member.addr.is_some() && m.addr == member.addr)
            }),
            "member already registered"
        );
        Ok((digest, invite))
    }
}

#[derive(Default)]
pub(super) struct Leadership {
    epoch: Option<u64>,
    invitations: Invitations,
}

impl Leadership {
    fn verified(&mut self, epoch: u64, check: ProxyCheck, now: Instant) -> Result<Value> {
        ensure!(self.epoch == Some(epoch), "controller lease changed");
        let invite = self.invitations.ticket(&check.ticket, now)?;
        invite.verified = Some((check.member, now + PROOF_LIFETIME));
        Ok(json!({"checked":true}))
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Status,
    Invite,
    Promote,
    Auto {
        enabled: bool,
    },
    Edit {
        id: String,
        name: String,
        group: String,
    },
    Remove {
        id: String,
    },
    Transfer {
        id: String,
    },
}

fn target<'a>(registry: &'a Registry, id: &str) -> Result<&'a Member, ApiError> {
    id.parse::<u64>()
        .ok()
        .and_then(|id| registry.members.get(&id))
        .ok_or_else(|| invalid("节点不存在"))
}

fn not_leader() -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "本机不是当前控制端或集群未达多数，请检查集群状态",
    )
}

fn change_failed(_: anyhow::Error) -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "集群变更未确认，请检查多数节点的连通性并刷新状态",
    )
}

impl Cluster {
    fn leadership(&self) -> MutexGuard<'_, Leadership> {
        let mut active = self.leadership.lock().unwrap();
        let epoch = self.consensus.as_ref().and_then(|c| c.leader_epoch());
        if active.epoch != epoch {
            self.broker.clear();
            active.invitations.0.clear();
            active.epoch = epoch;
        }
        active
    }

    /// Opaque generation of the current uninterrupted local controller lease.
    pub fn leader_term(&self) -> Option<u64> {
        self.leadership().epoch
    }

    pub fn leader(&self) -> bool {
        self.leader_term().is_some()
    }

    pub(super) async fn join(&self, from: u64, data: Value) -> Result<Value> {
        let _change = self.changes.try_lock()?;
        let consensus = self
            .consensus
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("not a voter"))?;
        let (epoch, admission) = {
            let mut active = self.leadership();
            let epoch = active
                .epoch
                .ok_or_else(|| anyhow::anyhow!("not the controller"))?;
            let admission =
                active
                    .invitations
                    .accept(from, data, &consensus.registry(), Instant::now())?;
            (epoch, admission)
        };
        match admission {
            Admission::Reply(reply) => return Ok(reply),
            Admission::Verify(check) => {
                let Some(super::Address::Proxy(origin)) = &check.member.addr else {
                    unreachable!();
                };
                ensure!(
                    self.leader_term() == Some(epoch),
                    "controller lease changed"
                );
                super::probe::verify_remote(origin, &check.proof).await?;
                return self.leadership().verified(epoch, check, Instant::now());
            }
            Admission::Propose(member) => {
                ensure!(
                    self.leader_term() == Some(epoch),
                    "controller lease changed"
                );
                consensus.change(Change::Add(member)).await?;
            }
        }
        // Adding a second voter changes quorum immediately. It needs this committed
        // configuration to start, before the leader can regain a majority.
        Ok(serde_json::to_value(consensus.registry())?)
    }

    async fn status(&self) -> Value {
        let mut status = tokio::time::timeout(
            Duration::from_secs(3),
            crate::node_request(&self.traffic, "status", Value::Null),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(Value::Null);
        let (registry, leader) = self.view();
        let mut nodes = Vec::with_capacity(registry.members.len());
        for m in registry.members.into_values() {
            let mut node = if m.id == self.id() {
                let mut node = json!({"connected":true,"lastSeen":Utc::now().timestamp()});
                node["status"] = status.take();
                node["traffic"] = self.traffic.snapshot();
                node
            } else {
                self.broker.summary(m.id)
            };
            node["id"] = Value::String(m.id.to_string());
            node["name"] = Value::String(m.name);
            node["group"] = Value::String(m.group);
            node["addr"] = json!(m.addr);
            nodes.push(node);
        }
        let mut result = json!({
            "id":self.id().to_string(),"leader":leader.map(|id| id.to_string()),
            "auto":registry.auto,
        });
        result["nodes"] = Value::Array(nodes);
        result
    }

    pub async fn manage(&self, data: Value) -> Result<Value, ApiError> {
        let action: Action =
            serde_json::from_value(data).map_err(|_| invalid("集群操作参数无效"))?;
        if matches!(action, Action::Status) {
            return Ok(self.status().await);
        }
        let consensus = self.consensus.as_ref().ok_or_else(not_leader)?;
        let _change = self
            .changes
            .try_lock()
            .map_err(|_| ApiError(StatusCode::CONFLICT, "其他集群变更正在进行，请稍后再试"))?;
        if matches!(action, Action::Promote) {
            consensus.promote().await.map_err(change_failed)?;
            return Ok(json!({}));
        }
        if matches!(action, Action::Invite) {
            let mut active = self.leadership();
            active.epoch.ok_or_else(not_leader)?;
            let voter = consensus.member(self.id()).ok_or_else(not_leader)?;
            let secret = active.invitations.issue(Instant::now())?;
            let ticket =
                cli::invitation(&self.identity.cluster, &voter, &secret).map_err(internal)?;
            return Ok(
                json!({"ticket":ticket,"expires":Utc::now().timestamp() + LIFETIME.as_secs() as i64}),
            );
        }
        let term = self.leader_term().ok_or_else(not_leader)?;
        let registry = consensus.registry();
        let voters = || {
            registry
                .members
                .values()
                .filter(|m| m.addr.is_some())
                .count()
        };
        let change = match action {
            Action::Edit { id, name, group } => {
                let id = target(&registry, &id)?.id;
                if !valid_labels(&name, &group) {
                    return Err(invalid(
                        "名称不能为空，名称和分组各限 64 字节且不能含控制字符",
                    ));
                }
                Change::Edit { id, name, group }
            }
            Action::Auto { enabled } => {
                if enabled && voters() < 3 {
                    return Err(invalid("自动选举需要至少三个投票节点"));
                }
                Change::Auto(enabled)
            }
            Action::Remove { id } => {
                let member = target(&registry, &id)?;
                if member.id == self.id() {
                    return Err(invalid("移除当前控制端前请先转移控制权"));
                }
                if member.addr.is_some() && registry.auto && voters() <= 3 {
                    return Err(invalid("移除后不足三个投票节点，请先关闭自动选举"));
                }
                consensus
                    .change(Change::Remove(member.id))
                    .await
                    .map_err(change_failed)?;
                self.broker.revoke(member.id);
                return Ok(json!({}));
            }
            Action::Transfer { id } => {
                let member = target(&registry, &id)?;
                if member.id == self.id() || member.addr.is_none() {
                    return Err(invalid("请选择其他投票节点接管控制权"));
                }
                if !registry.auto {
                    consensus
                        .change(Change::Prefer(member.id))
                        .await
                        .map_err(change_failed)?;
                }
                if let Err(error) = consensus.transfer(member.id).await {
                    if !registry.auto && self.leader_term() == Some(term) {
                        consensus
                            .change(Change::Prefer(self.id()))
                            .await
                            .map_err(change_failed)?;
                    }
                    return Err(change_failed(error));
                }
                return Ok(json!({}));
            }
            Action::Status | Action::Promote | Action::Invite => unreachable!(),
        };
        consensus.change(change).await.map_err(change_failed)?;
        Ok(json!({}))
    }

    pub async fn remote(&self, id: u64, op: &str, data: Value) -> Result<Value, ApiError> {
        let term = self.leader_term().ok_or_else(not_leader)?;
        if id == self.id() || self.consensus.as_ref().and_then(|c| c.member(id)).is_none() {
            return Err(invalid("远程节点不存在"));
        }
        let reply = self.broker.request(id, op, data).await?;
        if self.leader_term() != Some(term) {
            return Err(not_leader());
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::{Address, wire};

    fn proxy_candidate(origin: &str) -> Member {
        wire::identity("candidate".into(), Some(origin.parse().unwrap()))
            .unwrap()
            .me
    }

    #[test]
    fn proxy_invitation_rejects_an_occupied_origin_before_consuming_the_ticket() {
        let mut active = Leadership {
            epoch: Some(1),
            ..Leadership::default()
        };
        let now = Instant::now();
        let secret = active.invitations.issue(now).unwrap();
        let occupied = proxy_candidate("https://hk.example.com");
        let mut registry = Registry::default();
        registry.members.insert(occupied.id, occupied);

        let duplicate = proxy_candidate("https://hk.example.com");
        let check = |m: &Member| json!({"member":m,"token":secret,"check":true,"proof":token()});
        let mut data = check(&duplicate);
        data["member"]["addr"] = json!("https://HK.example.com:443");
        let invites = &mut active.invitations;
        assert!(invites.accept(duplicate.id, data, &registry, now).is_err());
        let confirm = |member: &Member| json!({"member":member,"token":secret,"confirm":true});
        assert_eq!(
            invites
                .accept(duplicate.id, confirm(&duplicate), &registry, now)
                .unwrap(),
            Admission::Reply(json!({"rejected":true}))
        );

        let other = proxy_candidate("https://tokyo.example.com");
        let mut alias = confirm(&other);
        alias["member"]["addr"] = json!("https://other.example.com");
        assert_eq!(
            invites.accept(other.id, alias, &registry, now).unwrap(),
            Admission::Reply(json!({"rejected":true}))
        );
        let Admission::Verify(probe) = invites
            .accept(other.id, check(&other), &registry, now)
            .unwrap()
        else {
            panic!("proxy must be probed before admission");
        };
        assert_eq!(
            active.verified(1, probe, now).unwrap(),
            json!({"checked":true})
        );
        assert_eq!(
            active
                .invitations
                .accept(other.id, confirm(&other), &registry, now)
                .unwrap(),
            Admission::Propose(other)
        );
    }

    #[test]
    fn proxy_requires_a_successful_probe_and_an_exact_one_time_confirmation() {
        let mut active = Leadership {
            epoch: Some(1),
            ..Leadership::default()
        };
        let now = Instant::now();
        let secret = active.invitations.issue(now).unwrap();
        let other = active.invitations.issue(now).unwrap();
        let registry = Registry::default();
        let member = proxy_candidate("https://hk.example.com");
        let confirm = |m: &Member, ticket: &str| json!({"member":m,"token":ticket,"confirm":true});
        let rejected = Admission::Reply(json!({"rejected":true}));
        let accept = |active: &mut Leadership, data| {
            active.invitations.accept(member.id, data, &registry, now)
        };
        for mut data in [
            json!({"check":true}),
            json!({"check":true,"proof":null}),
            json!({"check":true,"proof":"ab"}),
            json!({"check":true,"proof":"x".repeat(64)}),
            json!({"proof":token()}),
            json!({"confirm":true,"proof":token()}),
        ] {
            data["member"] = json!(member);
            data["token"] = json!(secret);
            assert!(accept(&mut active, data).is_err());
        }
        let proof = token();
        let check = json!({"member":member,"token":secret,"check":true,"proof":proof});
        let Admission::Verify(probe) = accept(&mut active, check).unwrap() else {
            panic!("proxy preflight cannot approve itself");
        };
        assert_eq!(probe.proof, proof);
        assert_eq!(
            accept(&mut active, confirm(&member, &secret)).unwrap(),
            rejected
        );
        active.verified(1, probe, now).unwrap();
        for data in [
            json!({"member":member,"token":secret}),
            json!({"member":member,"token":secret,"check":false}),
        ] {
            assert!(accept(&mut active, data).is_err());
        }
        assert_eq!(
            accept(&mut active, confirm(&member, &other)).unwrap(),
            rejected
        );
        let replacement = proxy_candidate("https://hk.example.com");
        for changed in [
            Member {
                key: replacement.key,
                ..member.clone()
            },
            Member {
                cert: replacement.cert,
                ..member.clone()
            },
            Member {
                addr: Some("https://hk.example.com:8443".parse().unwrap()),
                ..member.clone()
            },
            Member {
                name: "renamed".into(),
                ..member.clone()
            },
        ] {
            assert!(valid_member(&changed));
            assert_eq!(
                accept(&mut active, confirm(&changed, &secret)).unwrap(),
                rejected
            );
        }
        assert_eq!(
            accept(&mut active, confirm(&member, &secret)).unwrap(),
            Admission::Propose(member.clone())
        );
        assert_eq!(
            accept(&mut active, confirm(&member, &secret)).unwrap(),
            rejected
        );
    }

    #[test]
    fn proxy_proof_expires_and_cannot_cross_a_lease_or_ticket_boundary() {
        let mut active = Leadership {
            epoch: Some(2),
            ..Leadership::default()
        };
        let now = Instant::now();
        let secret = active.invitations.issue(now).unwrap();
        let registry = Registry::default();
        let member = proxy_candidate("https://hk.example.com");
        let check = |active: &mut Leadership, at| {
            let data = json!({"member":member,"token":secret,"check":true,"proof":token()});
            let Admission::Verify(probe) = active
                .invitations
                .accept(member.id, data, &registry, at)
                .unwrap()
            else {
                panic!("expected a new reverse probe");
            };
            probe
        };
        let refused = |active: &mut Leadership, at| {
            let data = json!({"member":member,"token":secret,"confirm":true});
            assert_eq!(
                active
                    .invitations
                    .accept(member.id, data, &registry, at)
                    .unwrap(),
                Admission::Reply(json!({"rejected":true}))
            );
        };
        let old = check(&mut active, now);
        assert!(active.verified(1, old, now).is_err());
        refused(&mut active, now);
        let probe = check(&mut active, now);
        active.verified(2, probe, now).unwrap();
        let expired = now + PROOF_LIFETIME;
        refused(&mut active, expired);
        let probe = check(&mut active, expired);
        active.verified(2, probe, expired).unwrap();
        let retry = check(&mut active, expired);
        refused(&mut active, expired);
        assert!(active.verified(2, retry, now + LIFETIME).is_err());
    }

    #[test]
    fn candidate_preflight_leaves_one_real_join_and_rejects_replay() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let candidate = wire::identity("candidate".into(), Some("127.0.0.1:9443".parse().unwrap()))
            .unwrap()
            .me;
        let registry = Registry::default();
        let request = || json!({"member":candidate,"token":secret});
        let mut check = request();
        check["check"] = json!(true);
        assert_eq!(
            invites
                .accept(candidate.id, check.clone(), &registry, now)
                .unwrap(),
            Admission::Reply(json!({"checked":true}))
        );
        let joined = invites
            .accept(candidate.id, request(), &registry, now)
            .unwrap();
        assert_eq!(joined, Admission::Propose(candidate.clone()));
        assert!(invites.accept(candidate.id, check, &registry, now).is_err());
        assert!(
            invites
                .accept(candidate.id, request(), &registry, now)
                .is_err()
        );
    }

    #[test]
    fn preflight_validates_the_candidate_and_never_commits_a_malformed_check() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let identity =
            wire::identity("candidate".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
        let member = identity.me;
        let registry = Registry::default();
        let request = |check: Value| json!({"member":member,"token":secret,"check":check});
        for malformed in [Value::Null, json!("true"), json!(1)] {
            assert!(
                invites
                    .accept(member.id, request(malformed), &registry, now)
                    .is_err()
            );
        }
        let check = || request(json!(true));
        assert!(invites.accept(0, check(), &registry, now).is_err());
        let mut nonvoter = check();
        nonvoter["member"]["addr"] = Value::Null;
        assert!(invites.accept(member.id, nonvoter, &registry, now).is_err());
        assert!(
            invites
                .accept(member.id, check(), &identity.seed, now)
                .is_err()
        );
        assert!(
            invites
                .accept(member.id, check(), &registry, now + LIFETIME)
                .is_err()
        );
        let joined = invites
            .accept(member.id, request(json!(false)), &registry, now)
            .unwrap();
        assert_eq!(joined, Admission::Propose(member));
    }

    #[test]
    fn candidate_confirmation_reports_definitive_rejections_and_proposes_once() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let addr = Some("127.0.0.1:9443".parse().unwrap());
        let candidate = wire::identity("candidate".into(), addr.clone()).unwrap();
        let occupied = wire::identity("other".into(), addr).unwrap();
        let member = candidate.me;
        let registry = Registry::default();
        let request = || json!({"member":member,"token":secret,"confirm":true});
        let rejected = Admission::Reply(json!({"rejected":true}));
        let mut bad_token = request();
        bad_token["token"] = json!("invalid");
        let mut bad_member = request();
        bad_member["member"]["name"] = json!("");
        for (data, view, at) in [
            (bad_token, &registry, now),
            (bad_member, &registry, now),
            (request(), &candidate.seed, now),
            (request(), &occupied.seed, now),
            (request(), &registry, now + LIFETIME),
        ] {
            assert_eq!(invites.accept(member.id, data, view, at).unwrap(), rejected);
        }
        assert_eq!(
            invites
                .accept(member.id, request(), &registry, now)
                .unwrap(),
            Admission::Propose(member.clone())
        );
        assert_eq!(
            invites
                .accept(member.id, request(), &registry, now)
                .unwrap(),
            rejected
        );
    }

    #[test]
    fn malformed_confirmation_or_unknown_fields_never_consume_an_invitation() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let registry = Registry::default();
        let member = wire::identity("candidate".into(), Some("127.0.0.1:9443".parse().unwrap()))
            .unwrap()
            .me;
        let request = || json!({"member":member,"token":secret});
        for mut data in [
            json!({"confirm":false}),
            json!({"confirm":null}),
            json!({"confirm":"true"}),
            json!({"confirm":true,"check":true}),
            json!({"confirm":true,"check":false}),
            json!({"confirm":true,"extra":true}),
            json!({"check":true,"extra":true}),
            json!({"check":true,"proof":token()}),
            json!({"proof":null}),
            json!({"extra":true}),
        ] {
            data["token"] = json!(secret);
            data["member"] = json!(member);
            assert!(invites.accept(member.id, data, &registry, now).is_err());
        }
        let mut ordinary = request();
        ordinary["confirm"] = json!(true);
        ordinary["member"]["addr"] = Value::Null;
        assert!(invites.accept(member.id, ordinary, &registry, now).is_err());
        assert_eq!(
            invites
                .accept(member.id, request(), &registry, now)
                .unwrap(),
            Admission::Propose(member)
        );
    }

    #[test]
    fn enrollment_consumes_a_ticket_once_even_for_a_different_identity() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let first = wire::identity("first".into(), None).unwrap().me;
        let second = wire::identity("second".into(), None).unwrap().me;
        let registry = Registry::default();
        let request = |m: &Member| json!({"member": m, "token": secret});
        let accepted = invites
            .accept(first.id, request(&first), &registry, now)
            .unwrap();
        assert_eq!(accepted, Admission::Propose(first.clone()));
        assert!(
            invites
                .accept(first.id, request(&first), &registry, now)
                .is_err()
        );
        assert!(
            invites
                .accept(second.id, request(&second), &registry, now)
                .is_err()
        );
    }

    #[test]
    fn enrollment_rejects_mismatched_sender_and_duplicate_credentials() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let identity = wire::identity("node".into(), None).unwrap();
        let mut member = identity.me;
        let original = member.id;
        member.id = if original == 1 { 2 } else { 1 };
        let request = || json!({"member": member, "token": secret});
        let empty = Registry::default();
        assert!(invites.accept(original, request(), &empty, now).is_err());
        assert!(
            invites
                .accept(member.id, request(), &identity.seed, now)
                .is_err()
        );
    }

    #[test]
    fn enrollment_expires_even_when_no_new_ticket_is_issued() {
        let mut invites = Invitations::default();
        let now = Instant::now();
        let secret = invites.issue(now).unwrap();
        let member = wire::identity("node".into(), None).unwrap().me;
        let request = json!({"member":member,"token":secret});
        let expiry = now + Duration::from_secs(600);
        assert!(
            invites
                .accept(member.id, request, &Registry::default(), expiry)
                .is_err()
        );
    }

    #[test]
    fn member_validation_checks_utf8_bytes_keys_and_advertised_ip() {
        let mut member = wire::identity("节点".into(), Some("127.0.0.1:9443".parse().unwrap()))
            .unwrap()
            .me;
        member.group = "é".repeat(32);
        assert!(valid_member(&member));
        member.group.push('x');
        assert!(!valid_member(&member));
        member.group.clear();
        for invalid in [" ", "node\n", "a\0b"] {
            assert!(!valid_member(&Member {
                name: invalid.into(),
                ..member.clone()
            }));
        }
        for id in [0, 1 << 53] {
            assert!(!valid_member(&Member {
                id,
                ..member.clone()
            }));
        }
        for addr in ["0.0.0.0:9443", "127.0.0.1:0", "192.0.2.1:9443"] {
            assert!(!valid_member(&Member {
                addr: Some(Address::Direct(addr.parse().unwrap())),
                ..member.clone()
            }));
        }
        assert!(!valid_member(&Member {
            key: "ab".into(),
            ..member.clone()
        }));
        member.cert = "ff".repeat(256);
        assert!(!valid_member(&member));
    }
}
