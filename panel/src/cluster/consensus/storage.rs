//! One atomic image: hard state, the last applied registry snapshot, and every
//! log entry after it (including uncommitted ones). The in-memory log keeps a
//! short history for ordinary catch-up; a restart can discard that history.
use super::{Identity, Registry, voter};
use anyhow::{Context, Result, ensure};
use protobuf::{CodedInputStream, CodedOutputStream, Message as _};
use raft::{
    GetEntriesContext, RaftState, Storage, StorageError,
    eraftpb::{ConfState, Entry, HardState, Snapshot},
    storage::MemStorage,
};
use ring::digest::{SHA256, digest};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::PathBuf,
};
use tempfile::NamedTempFile;

pub(super) const MAX_REGISTRY: usize = 768 * 1024;
const MAX_IMAGE: usize = 16 * 1024 * 1024;

pub(super) struct Store {
    path: PathBuf,
    owner: String,
    pub memory: MemStorage,
    pub applied: Snapshot,
}

impl Store {
    pub fn open(path: PathBuf, identity: &Identity, bootstrap: bool) -> Result<(Self, Registry)> {
        let id = identity.me.id;
        ensure!(
            id != 0 && identity.me.addr.is_some(),
            "invalid voter identity"
        );
        let marker = path.with_extension("started");
        let mut store = Store {
            path,
            owner: format!("hy2-raft-v1:{}:{id}", identity.cluster),
            memory: MemStorage::new(),
            applied: Snapshot::default(),
        };
        match fs::File::open(&store.path) {
            Ok(file) => {
                use std::io::Read;
                let mut bytes = Vec::new();
                file.take(MAX_IMAGE as u64 + 1).read_to_end(&mut bytes)?;
                ensure!(
                    (32..=MAX_IMAGE).contains(&bytes.len()),
                    "invalid Raft image size"
                );
                let (data, checksum) = bytes.split_at(bytes.len() - 32);
                ensure!(
                    digest(&SHA256, data).as_ref() == checksum,
                    "corrupt Raft image"
                );
                let mut input = CodedInputStream::from_bytes(data);
                ensure!(
                    input.read_string()? == store.owner,
                    "Raft identity mismatch"
                );
                let hard: HardState = input.read_message()?;
                store.applied = input.read_message()?;
                let meta = store.applied.get_metadata();
                let mut last = meta.index;
                let mut term = meta.term;
                let mut suffix = Vec::new();
                while !input.eof()? {
                    let entry: Entry = input.read_message()?;
                    ensure!(
                        entry.index == last + 1 && entry.term >= term,
                        "invalid Raft log"
                    );
                    last = entry.index;
                    term = entry.term;
                    suffix.push(entry);
                }
                ensure!(
                    (meta.index..=last).contains(&hard.commit) && term <= hard.term,
                    "invalid Raft hard state"
                );
                let mut memory = store.memory.wl();
                if !store.applied.is_empty() {
                    memory.apply_snapshot(store.applied.clone())?;
                }
                memory.append(&suffix)?;
                memory.set_hardstate(hard);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                ensure!(
                    !marker.try_exists()?,
                    "missing Raft image for previously initialized voter"
                );
                if bootstrap {
                    ensure!(
                        identity.seed.members.len() == 1
                            && identity.seed.members.get(&id) == Some(&identity.me),
                        "invalid bootstrap registry"
                    );
                    // Index 1 is the genesis snapshot. An empty joiner can never
                    // match this prefix and must install a complete registry.
                    let meta = store.applied.mut_metadata();
                    meta.index = 1;
                    meta.term = 1;
                    meta.mut_conf_state().voters.push(id);
                    store.applied.data = serde_json::to_vec(&identity.seed)?.into();
                    store.memory.wl().apply_snapshot(store.applied.clone())?;
                }
                store.persist()?;
            }
            Err(err) => return Err(err.into()),
        }
        let registry = if store.applied.is_empty() {
            // Only used to authenticate and route traffic until catch-up. It
            // does not initialize the Raft tracker, log or state machine.
            identity.seed.clone()
        } else {
            registry_from_snapshot(&store.applied)?
        };
        // The seed cannot reconstruct a prior vote or committed membership.
        // Publish the marker only after the image is durable and valid, even
        // when upgrading a legacy image, before RawNode can participate.
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(marker)?
            .sync_all()?;
        fs::File::open(store.path.parent().context("missing Raft directory")?)?.sync_all()?;
        Ok((store, registry))
    }

    pub fn persist(&self) -> Result<()> {
        let parent = self.path.parent().context("missing Raft directory")?;
        let hard = self.memory.rl().hard_state().clone();
        let next = self.applied.get_metadata().index + 1;
        let end = self.memory.last_index()? + 1;
        let suffix = if next < end {
            self.memory
                .entries(next, end, None, GetEntriesContext::empty(false))?
        } else {
            Vec::new()
        };
        let mut bytes = Vec::with_capacity(self.applied.data.len() + 256);
        {
            let mut out = CodedOutputStream::vec(&mut bytes);
            out.write_string_no_tag(&self.owner)?;
            hard.write_length_delimited_to(&mut out)?;
            self.applied.write_length_delimited_to(&mut out)?;
            for entry in &suffix {
                entry.write_length_delimited_to(&mut out)?;
            }
            out.flush()?;
        }
        ensure!(bytes.len() + 32 <= MAX_IMAGE, "Raft log exceeds limit");
        let mut file = NamedTempFile::new_in(parent)?;
        file.write_all(&bytes)?;
        file.write_all(digest(&SHA256, &bytes).as_ref())?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        fs::File::open(parent)?.sync_all()?;

        // MemStorage::compact alone does not retain the term immediately
        // before first_index. Rebase on the durable snapshot instead.
        if next >= self.memory.first_index()? + 32 {
            let mut memory = self.memory.wl();
            memory.apply_snapshot(self.applied.clone())?;
            memory.append(&suffix)?;
            memory.set_hardstate(hard);
        }
        Ok(())
    }
}

pub(super) fn registry_from_snapshot(snapshot: &Snapshot) -> Result<Registry> {
    let meta = snapshot.get_metadata();
    ensure!(
        meta.term > 0
            && meta.index > 0
            && meta.index < i64::MAX as u64
            && snapshot.data.len() <= MAX_REGISTRY,
        "invalid Raft snapshot"
    );
    let registry: Registry = serde_json::from_slice(&snapshot.data)?;
    check_config(&registry, meta.get_conf_state())?;
    Ok(registry)
}

pub(super) fn check_config(registry: &Registry, conf: &ConfState) -> Result<()> {
    let mut voters = conf.voters.clone();
    voters.sort_unstable();
    ensure!(
        conf.learners.is_empty()
            && conf.voters_outgoing.is_empty()
            && conf.learners_next.is_empty()
            && !conf.auto_leave
            && !voters.contains(&0)
            && voters.iter().copied().eq(registry
                .members
                .iter()
                .filter_map(|(&id, m)| m.addr.as_ref().map(|_| id)))
            && registry.members.iter().all(|(&id, m)| m.id == id)
            && registry.unique_proxy_origins()
            && voter(registry, registry.preferred),
        "registry and Raft configuration disagree"
    );
    Ok(())
}

// MemStorage's synthetic snapshot has no application data. Only expose the
// actual applied snapshot, never a registry paired with a newer commit index.
impl Storage for Store {
    fn initial_state(&self) -> raft::Result<RaftState> {
        self.memory.initial_state()
    }

    fn entries(
        &self,
        low: u64,
        high: u64,
        max: impl Into<Option<u64>>,
        ctx: GetEntriesContext,
    ) -> raft::Result<Vec<Entry>> {
        self.memory.entries(low, high, max, ctx)
    }

    fn term(&self, index: u64) -> raft::Result<u64> {
        self.memory.term(index)
    }

    fn first_index(&self) -> raft::Result<u64> {
        self.memory.first_index()
    }

    fn last_index(&self) -> raft::Result<u64> {
        self.memory.last_index()
    }

    fn snapshot(&self, request: u64, to: u64) -> raft::Result<Snapshot> {
        let meta = self.applied.get_metadata();
        if meta.index < request || !meta.get_conf_state().voters.contains(&to) {
            return Err(raft::Error::Store(
                StorageError::SnapshotTemporarilyUnavailable,
            ));
        }
        Ok(self.applied.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::wire;

    #[test]
    fn snapshot_rejects_two_remote_voters_sharing_a_proxy_origin() {
        let voter = |id, addr: &str| {
            let mut m = wire::identity("voter".into(), Some(addr.parse().unwrap()))
                .unwrap()
                .me;
            m.id = id;
            m
        };
        let mut registry = Registry {
            preferred: 1,
            members: [
                (1, voter(1, "127.0.0.1:9443")),
                (2, voter(2, "https://hk.example.com")),
                (3, voter(3, "https://hk.example.com:8443")),
            ]
            .into(),
            auto: true,
        };
        let mut snapshot = Snapshot::default();
        let meta = snapshot.mut_metadata();
        meta.index = 3;
        meta.term = 1;
        meta.mut_conf_state().voters = vec![1, 2, 3];
        snapshot.data = serde_json::to_vec(&registry).unwrap().into();
        assert_eq!(registry_from_snapshot(&snapshot).unwrap(), registry);

        registry
            .members
            .insert(3, voter(3, "https://HK.example.com:443"));
        snapshot.data = serde_json::to_vec(&registry).unwrap().into();
        assert!(registry_from_snapshot(&snapshot).is_err());
    }
}
