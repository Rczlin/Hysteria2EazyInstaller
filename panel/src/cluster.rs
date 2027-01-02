mod address;
mod broker;
mod catchup;
pub(crate) mod cli;
mod consensus;
mod management;
pub(crate) mod probe;
pub(crate) mod tunnel;
mod wire;

use crate::traffic::Traffic;
pub(crate) use address::Address;
use anyhow::{Context, Result, bail, ensure};
use broker::Broker;
use consensus::Consensus;
use management::Leadership;
use rand::{Rng, RngCore, rngs::OsRng};
use rustls::{client::verify_server_name, pki_types::CertificateDer, server::ParsedCertificate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tempfile::NamedTempFile;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Member {
    pub id: u64,
    pub name: String,
    pub group: String,
    pub addr: Option<Address>,
    pub cert: String,
    pub key: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Registry {
    pub members: BTreeMap<u64, Member>,
    pub auto: bool,
    pub preferred: u64,
}

impl Registry {
    fn unique_proxy_origins(&self) -> bool {
        let mut seen = HashSet::new();
        self.members.values().all(|member| match &member.addr {
            Some(Address::Proxy(origin)) => seen.insert(origin),
            _ => true,
        })
    }

    fn peer_view(&self, local: u64, from: u64, leader: Option<u64>) -> Result<Value> {
        let voter = |id: &u64| self.members.get(id).is_some_and(|m| m.addr.is_some());
        ensure!(
            voter(&local) && self.members.contains_key(&from),
            "removed member"
        );
        Ok(json!({"registry":self,"leader":leader.filter(voter)}))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    Add(Member),
    Remove(u64),
    Edit {
        id: u64,
        name: String,
        group: String,
    },
    Auto(bool),
    Prefer(u64),
}

// Only this host's identity contains its private keys. Never replicate this
// structure or serialize it into status replies or invitation payloads.
#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
    pub me: Member,
    pub tls_key: String,
    pub signing_key: String,
    pub seed: Registry,
    pub cluster: String,
}

const MAX_ID: u64 = (1 << 53) - 1;

pub fn random_id() -> u64 {
    OsRng.gen_range(1..=MAX_ID)
}

pub fn token() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn valid_labels(name: &str, group: &str) -> bool {
    !name.trim().is_empty()
        && [name, group]
            .iter()
            .all(|s| s.len() <= 64 && !s.chars().any(char::is_control))
}

fn canonical_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn valid_member(m: &Member) -> bool {
    if !(1..=MAX_ID).contains(&m.id)
        || !valid_labels(&m.name, &m.group)
        || m.key.len() != 64
        || !canonical_hex(&m.key)
        || m.key.bytes().all(|b| b == b'0')
        || m.cert.len() > 16 * 1024
        || !canonical_hex(&m.cert)
    {
        return false;
    }
    let Ok(der) = hex::decode(&m.cert) else {
        return false;
    };
    let cert = CertificateDer::from(der);
    let Ok(parsed) = ParsedCertificate::try_from(&cert) else {
        return false;
    };
    m.addr.as_ref().is_none_or(|addr| {
        addr.server_name()
            .is_ok_and(|name| verify_server_name(&parsed, &name).is_ok())
    })
}

pub fn dir() -> PathBuf {
    env::var_os("HY2_CLUSTER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/hy2-panel/cluster"))
}

fn validate_identity(identity: &Identity) -> Result<()> {
    ensure!(
        identity.cluster.len() == 64
            && canonical_hex(&identity.cluster)
            && valid_member(&identity.me)
            && identity.seed.members.get(&identity.me.id) == Some(&identity.me)
            && identity.seed.unique_proxy_origins()
            && identity.seed.members.values().any(|m| m.addr.is_some()),
        "invalid cluster identity"
    );
    Ok(())
}

fn read_identity(path: &Path) -> Result<Option<Identity>> {
    let bytes = match fs::read(path.join("identity.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            for file in [
                "pending.json",
                "raft.started",
                "raft.bin",
                "peers.json",
                "identity.json",
            ] {
                match path.join(file).symlink_metadata() {
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(e.into()),
                    Ok(_) if file == "pending.json" => {
                        bail!("集群加入尚未完成，请运行 hy2 cluster recover")
                    }
                    Ok(_) => {
                        bail!("发现集群状态 {file}，但缺少有效的 identity.json，请恢复集群身份")
                    }
                }
            }
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    let identity = serde_json::from_slice(&bytes).context("invalid cluster identity file")?;
    validate_identity(&identity)?;
    Ok(Some(identity))
}

pub fn load() -> Result<Option<Identity>> {
    read_identity(&dir())
}

fn persist(path: &Path, identity: &Identity) -> Result<()> {
    validate_identity(identity)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    let mut temp = NamedTempFile::new_in(path)?;
    serde_json::to_writer(&mut temp, identity)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path.join("identity.json"))?;
    fs::File::open(path)?.sync_all()?;
    Ok(())
}

pub fn save(identity: &Identity) -> Result<()> {
    persist(&dir(), identity)
}

#[derive(Clone)]
pub struct Cluster {
    identity: Arc<Identity>,
    consensus: Option<Consensus>,
    proxy_router: Option<axum::Router>,
    traffic: Traffic,
    broker: Broker,
    leadership: Arc<Mutex<Leadership>>,
    changes: Arc<tokio::sync::Mutex<()>>,
}

impl Cluster {
    pub(crate) fn proxy_router(&self) -> Option<axum::Router> {
        self.proxy_router.clone()
    }

    pub fn id(&self) -> u64 {
        self.identity.me.id
    }

    fn view(&self) -> (Registry, Option<u64>) {
        match &self.consensus {
            Some(c) => (c.registry(), c.leader()),
            None => self
                .broker
                .agent_view()
                .unwrap_or_else(|| (self.identity.seed.clone(), None)),
        }
    }

    async fn receive(&self, from: u64, op: &str, data: Value) -> Result<Value> {
        let consensus = self.consensus.as_ref().context("not a voter")?;
        ensure!(from != self.id(), "invalid sender");
        match op {
            "join" => self.join(from, data).await,
            "raft" => {
                ensure!(
                    consensus.member(from).is_some_and(|m| m.addr.is_some()),
                    "not a voter"
                );
                consensus.receive(from, data).await
            }
            "view" if data["snapshot"] == true => consensus.snapshot_for(from),
            "view" => {
                // A committed join can leave the original voter without a quorum.
                // Read the roster without polling for work or requiring a lease.
                let (registry, leader) = self.view();
                registry.peer_view(self.id(), from, leader)
            }
            "poll" => {
                ensure!(consensus.member(from).is_some(), "unknown member");
                let term = self.leader_term();
                let mut reply = match term {
                    Some(_) => self.broker.poll(from, data).await?,
                    None => Value::Null,
                };
                let (registry, mut leader) = self.view();
                if term.is_none() || self.leader_term() != term || leader != Some(self.id()) {
                    reply = Value::Null;
                    leader = leader.filter(|id| *id != self.id());
                }
                let mut result = registry.peer_view(self.id(), from, leader)?;
                result["reply"] = reply;
                Ok(result)
            }
            _ => bail!("unknown cluster operation"),
        }
    }
}

pub async fn start(traffic: Traffic) -> Result<Option<Cluster>> {
    let Some(identity) = load()? else {
        return Ok(None);
    };
    let consensus = if identity.me.addr.is_some() {
        Some(Consensus::start(
            &identity,
            identity.seed.members.len() == 1,
        )?)
    } else {
        None
    };
    let mut cluster = Cluster {
        identity: Arc::new(identity),
        consensus,
        proxy_router: None,
        traffic: traffic.clone(),
        broker: Broker::new(),
        leadership: Arc::default(),
        changes: Arc::default(),
    };
    if let Some(consensus) = cluster.consensus.clone() {
        let lookup = Arc::new(move |id| consensus.member(id));
        let server = cluster.clone();
        let handler: wire::Handler = Arc::new(move |from, op, data| {
            let server = server.clone();
            Box::pin(async move { server.receive(from, &op, data).await })
        });
        if matches!(cluster.identity.me.addr, Some(Address::Proxy(_))) {
            // The wire router and its replay cache outlive dashboard leadership terms.
            cluster.proxy_router = Some(wire::router(&cluster.identity, lookup, handler)?);
        } else {
            wire::serve(&cluster.identity, lookup, handler).await?;
        }
    }
    cli::serve(cluster.clone()).await?;
    if let Some(consensus) = &cluster.consensus {
        catchup::start(cluster.identity.clone(), consensus.clone());
    }
    let observer = cluster.clone();
    broker::start(
        (*cluster.identity).clone(),
        traffic,
        Arc::new(move || observer.view()),
        cluster.broker.clone(),
    );
    Ok(Some(cluster))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_voters_must_have_distinct_proxy_origins() {
        let mut identity =
            wire::identity("hk".into(), Some("https://hk.example.com".parse().unwrap())).unwrap();
        let mut peer = wire::identity(
            "other".into(),
            Some("https://HK.example.com:443/".parse().unwrap()),
        )
        .unwrap()
        .me;
        peer.id = identity.me.id % MAX_ID + 1;
        identity.seed.members.insert(peer.id, peer.clone());
        assert!(validate_identity(&identity).is_err());
        peer.addr = Some("https://hk.example.com:8443".parse().unwrap());
        identity.seed.members.insert(peer.id, peer);
        validate_identity(&identity).unwrap();
    }

    #[test]
    fn voter_certificates_must_cover_the_advertised_ip_or_proxy_name() {
        for (addr, wrong) in [
            ("https://hk.example.com:8443", "https://us.example.com"),
            ("192.0.2.1:9443", "192.0.2.2:9443"),
        ] {
            let mut member = wire::identity("voter".into(), Some(addr.parse().unwrap()))
                .unwrap()
                .me;
            assert!(valid_member(&member));
            member.addr = Some(wrong.parse().unwrap());
            assert!(!valid_member(&member));
        }
    }

    #[test]
    fn a_registered_voter_can_recover_the_roster_without_a_leader() {
        let local = wire::identity("first".into(), Some(([127, 0, 0, 1], 9443).into())).unwrap();
        let mut peer = wire::identity("second".into(), Some(([127, 0, 0, 1], 9444).into()))
            .unwrap()
            .me;
        let id = local.me.id;
        peer.id = id % MAX_ID + 1;
        let mut registry = local.seed;
        registry.members.insert(peer.id, peer.clone());

        let view = registry.peer_view(id, peer.id, None).unwrap();
        assert_eq!(view, json!({"registry":registry,"leader":null}));
        assert!(registry.peer_view(id, 0, None).is_err());

        registry.members.get_mut(&peer.id).unwrap().addr = None;
        assert_eq!(
            registry.peer_view(id, peer.id, Some(id)).unwrap()["leader"],
            id
        );
        assert!(registry.peer_view(id, peer.id, Some(peer.id)).unwrap()["leader"].is_null());
        registry.members.remove(&id);
        assert!(registry.peer_view(id, peer.id, None).is_err());
    }

    #[test]
    fn incomplete_enrollment_never_starts_a_standalone_dashboard() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        for file in ["raft.started", "raft.bin", "peers.json"] {
            fs::write(path.join(file), b"").unwrap();
            assert!(read_identity(path).is_err(), "orphaned {file}");
            fs::remove_file(path.join(file)).unwrap();
        }
        fs::write(path.join("pending.json"), b"{}").unwrap();
        let err = read_identity(path).err().unwrap();
        assert!(err.to_string().contains("hy2 cluster recover"));

        let identity = wire::identity("saved".into(), Some(([127, 0, 0, 1], 9443).into())).unwrap();
        persist(path, &identity).unwrap();
        assert_eq!(read_identity(path).unwrap().unwrap().me, identity.me);
    }

    #[test]
    fn existing_identity_cannot_be_replaced_by_a_second_init() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cluster");
        let address = Some("127.0.0.1:9443".parse().unwrap());
        let first = wire::identity("original".into(), address.clone()).unwrap();
        let second = wire::identity("other".into(), address).unwrap();
        persist(&path, &first).unwrap();
        assert!(persist(&path, &second).is_err());
        let saved = read_identity(&path).unwrap().unwrap();
        assert_eq!(saved.me, first.me);
        assert_eq!(saved.cluster, first.cluster);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(path.join("identity.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }

    #[test]
    fn corrupt_enrollment_does_not_start_a_standalone_dashboard() {
        let root = tempfile::tempdir().unwrap();
        assert!(read_identity(root.path()).unwrap().is_none());
        fs::write(root.path().join("identity.json"), b"{").unwrap();
        assert!(read_identity(root.path()).is_err());
    }
}
