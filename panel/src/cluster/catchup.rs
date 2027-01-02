//! A voter offline through a membership change may reject the new leader's
//! Raft traffic. Only an old quorum can introduce the pin used for this pull.
use super::{Consensus, Identity, Member, Registry, valid_member, wire};
use protobuf::Message as _;
use raft::eraftpb::{Message, MessageType};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};

const RETRY: Duration = Duration::from_secs(4);
const DEADLINE: Duration = Duration::from_secs(3);
const PROBE: Duration = Duration::from_secs(1);
const PARALLEL: usize = 8;

#[derive(Deserialize)]
struct View {
    registry: Registry,
    leader: u64,
}

fn pinned(registry: &Registry, voter: &Member) -> bool {
    voter.addr.is_some()
        && registry.members.get(&voter.id).is_some_and(|m| {
            m.id == voter.id && m.key == voter.key && m.addr == voter.addr && m.cert == voter.cert
        })
}

struct Tally<'a> {
    trusted: &'a Registry,
    local: &'a Member,
    majority: usize,
    votes: BTreeMap<(u64, [u8; 32]), usize>,
}

impl<'a> Tally<'a> {
    fn new(trusted: &'a Registry, local: &'a Member) -> Self {
        let voters = trusted
            .members
            .values()
            .filter(|m| m.addr.is_some())
            .count();
        Self {
            trusted,
            local,
            majority: voters / 2 + 1,
            votes: BTreeMap::new(),
        }
    }

    fn record(&mut self, peer: &Member, view: View) -> Option<(Member, [u8; 32])> {
        let View {
            mut registry,
            leader,
        } = view;
        if self.trusted.members.contains_key(&leader)
            || !pinned(&registry, self.local)
            || !pinned(&registry, peer)
            || registry.members.get(&leader)?.addr.is_none()
        {
            return None;
        }
        // The applied snapshot is serialized from the same ordered registry.
        // Keep a digest per distinct reply instead of retaining whole rosters.
        let digest = Sha256::digest(serde_json::to_vec(&registry).ok()?).into();
        let count = self.votes.entry((leader, digest)).or_default();
        *count += 1;
        if *count < self.majority
            || !registry.unique_proxy_origins()
            || !registry
                .members
                .iter()
                .all(|(&id, m)| id == m.id && valid_member(m))
        {
            return None;
        }
        Some((registry.members.remove(&leader)?, digest))
    }
}

async fn discover(me: &Arc<Identity>, trusted: &Registry) -> Option<(Member, [u8; 32])> {
    let mut tally = Tally::new(trusted, &me.me);
    // Probe each prior voter once. The local voter counts in the denominator
    // but cannot attest to a registry it has never applied.
    let mut peers = trusted
        .members
        .values()
        .filter(|m| m.addr.is_some() && m.id != me.me.id);
    let mut calls = JoinSet::new();
    loop {
        while calls.len() < PARALLEL
            && let Some(peer) = peers.next()
        {
            let peer = peer.clone();
            let me = me.clone();
            calls.spawn(async move {
                let raw = timeout(PROBE, wire::call(&me, &peer, "view", json!({})))
                    .await
                    .ok()?
                    .ok()?;
                Some((peer, serde_json::from_value::<View>(raw).ok()?))
            });
        }
        if let Ok(Some((peer, view))) = calls.join_next().await?
            && let Some(candidate) = tally.record(&peer, view)
        {
            return Some(candidate);
        }
    }
}

fn matches_snapshot(message: &Message, from: u64, to: u64, digest: [u8; 32]) -> bool {
    let actual: [u8; 32] = Sha256::digest(&message.get_snapshot().data).into();
    message.get_msg_type() == MessageType::MsgSnapshot
        && message.from == from
        && message.to == to
        && actual == digest
}

async fn pull(me: &Arc<Identity>, trusted: &Registry) -> Option<(u64, Value)> {
    let (leader, digest) = discover(me, trusted).await?;
    let data = wire::call(me, &leader, "view", json!({"snapshot":true}))
        .await
        .ok()?;
    let message = Message::parse_from_bytes(&hex::decode(data.as_str()?).ok()?).ok()?;
    matches_snapshot(&message, leader.id, me.me.id, digest).then_some((leader.id, data))
}

pub(super) fn start(me: Arc<Identity>, consensus: Consensus) {
    tokio::spawn(async move {
        loop {
            sleep(RETRY).await;
            if consensus.leader().is_some() {
                continue;
            }
            let trusted = consensus.registry();
            if !pinned(&trusted, &me.me) {
                continue;
            }
            if let Ok(Some((from, data))) = timeout(DEADLINE, pull(&me, &trusted)).await
                && consensus.leader().is_none()
                && consensus.registry() == trusted
            {
                let _ = consensus.catch_up(from, data).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_requires_the_previous_majority_and_unchanged_pins() {
        let voter = |id: u64| {
            let addr = match id {
                2 => "https://hk.example.com".parse().unwrap(),
                4 => "https://tokyo.example.com".parse().unwrap(),
                _ => ([127, 0, 0, 1], 9400 + id as u16).into(),
            };
            let mut member = wire::identity(id.to_string(), Some(addr)).unwrap().me;
            member.id = id;
            member
        };
        let [a, b, c, d] = [1, 2, 3, 4].map(voter);
        let trusted = Registry {
            members: [(1, a.clone()), (2, b.clone()), (3, c.clone())].into(),
            preferred: 1,
            auto: false,
        };
        let mut next = trusted.clone();
        next.members.insert(4, d.clone());
        next.preferred = 4;
        next.members.get_mut(&3).unwrap().name = "renamed".into();
        let view = |registry| View {
            registry,
            leader: 4,
        };

        for (id, replacement) in [
            (
                3,
                Member {
                    key: a.key.clone(),
                    ..c.clone()
                },
            ),
            (
                3,
                Member {
                    addr: a.addr.clone(),
                    ..c.clone()
                },
            ),
            (
                3,
                Member {
                    cert: a.cert.clone(),
                    ..c.clone()
                },
            ),
            (
                2,
                Member {
                    key: d.key.clone(),
                    ..b.clone()
                },
            ),
            (
                2,
                Member {
                    addr: Some("https://hk.example.com:8443".parse().unwrap()),
                    ..b.clone()
                },
            ),
            (4, voter(4)),
        ] {
            let mut changed = next.clone();
            changed.members.insert(id, replacement);
            let mut tally = Tally::new(&trusted, &c);
            assert!(tally.record(&a, view(next.clone())).is_none());
            assert!(tally.record(&b, view(changed.clone())).is_none());
            if id != 4 {
                let mut tally = Tally::new(&trusted, &c);
                assert!(tally.record(&a, view(changed.clone())).is_none());
                assert!(tally.record(&b, view(changed)).is_none());
            }
        }

        // Both witnesses agree, but the new leader reuses a witness's origin.
        let mut duplicate = next.clone();
        let mut alias = wire::identity("alias".into(), b.addr.clone()).unwrap().me;
        alias.id = 4;
        duplicate.members.insert(4, alias);
        let mut tally = Tally::new(&trusted, &c);
        assert!(tally.record(&a, view(duplicate.clone())).is_none());
        assert!(tally.record(&b, view(duplicate)).is_none());

        let mut tally = Tally::new(&trusted, &c);
        assert!(tally.record(&a, view(next.clone())).is_none());
        let (leader, digest) = tally.record(&b, view(next.clone())).unwrap();
        assert_eq!(leader, d);

        let mut message = Message::default();
        message.set_msg_type(MessageType::MsgSnapshot);
        message.from = 4;
        message.to = 3;
        message.mut_snapshot().data = serde_json::to_vec(&next).unwrap().into();
        assert!(matches_snapshot(&message, 4, 3, digest));
        next.members.get_mut(&4).unwrap().cert = voter(4).cert;
        message.mut_snapshot().data = serde_json::to_vec(&next).unwrap().into();
        assert!(!matches_snapshot(&message, 4, 3, digest));
    }
}
