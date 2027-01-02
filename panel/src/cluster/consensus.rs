//! The Raft owner is the only writer. It publishes a view, releases outbound
//! messages and acknowledges requests only after the corresponding Ready and
//! LightReady are durable. TLS calls run independently of ticks and disk I/O.
mod storage;
#[cfg(test)]
mod tests;

use super::{Change, Identity, Member, Registry, dir, wire};
use anyhow::{Context, Result, anyhow, bail, ensure};
use protobuf::Message as _;
use raft::{
    Config, RawNode, SnapshotStatus, StateRole,
    eraftpb::{ConfChange, ConfChangeType, Entry, EntryType, Message, MessageType},
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use storage::{MAX_REGISTRY, Store};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::{MissedTickBehavior, interval, timeout},
};

const TICK: Duration = Duration::from_millis(100);
const ELECTION: usize = 30;
const PROBE: Duration = Duration::from_millis(600);
const LEASE: Duration = Duration::from_secs(2);
const MAX_MESSAGE: usize = 1024 * 1024;

fn voter(registry: &Registry, id: u64) -> bool {
    registry.members.get(&id).is_some_and(|m| m.addr.is_some())
}

fn decode(data: Value) -> Result<Message> {
    let encoded = data.as_str().context("invalid Raft payload")?;
    ensure!(encoded.len() <= MAX_MESSAGE * 2, "Raft message too large");
    Ok(Message::parse_from_bytes(&hex::decode(encoded)?)?)
}

#[derive(Clone)]
pub struct Consensus {
    tx: mpsc::Sender<Command>,
    view: watch::Receiver<View>,
}

struct View {
    registry: Arc<Registry>,
    applied_index: u64,
    applied_term: u64,
    leader: Option<u64>,
    local_term: Option<u64>,
    epoch: u64,
    expires: Instant,
}

enum Peer {
    Member(u64),
    Recovery(u64),
}

enum Action {
    Change(Change),
    Transfer(u64),
    Promote,
    Receive(Peer, Box<Message>),
}

enum Goal {
    Applied { term: u64, index: u64 },
    Transferred(u64),
    Promoted,
    Received,
}

type Reply = oneshot::Sender<Result<()>>;
type Command = (Action, Reply);

impl Consensus {
    pub fn start(identity: &Identity, bootstrap: bool) -> Result<Self> {
        let node = Node::open(dir().join("raft.bin"), identity, bootstrap, Instant::now())?;
        let (publish, view) = watch::channel(node.view(Instant::now(), None));
        let (tx, rx) = mpsc::channel(64);
        let runtime = tokio::runtime::Handle::current();
        let identity = Arc::new(identity.clone());
        std::thread::Builder::new()
            .name("cluster-raft".into())
            .spawn(move || {
                if let Err(err) = runtime.block_on(node.run(identity, rx, publish)) {
                    eprintln!("Raft stopped: {err:#}");
                }
            })?;
        Ok(Self { tx, view })
    }

    pub fn registry(&self) -> Registry {
        (*self.view.borrow().registry).clone()
    }

    pub fn member(&self, id: u64) -> Option<Member> {
        self.view.borrow().registry.members.get(&id).cloned()
    }

    pub fn leader(&self) -> Option<u64> {
        let view = self.view.borrow();
        view.leader
            .filter(|_| !self.tx.is_closed() && Instant::now() < view.expires)
    }

    /// Opaque generation of uninterrupted local service, not a Raft term.
    pub fn leader_epoch(&self) -> Option<u64> {
        let view = self.view.borrow();
        (view.local_term.is_some() && !self.tx.is_closed() && Instant::now() < view.expires)
            .then_some(view.epoch)
    }

    async fn submit(&self, action: Action) -> Result<()> {
        let (reply, result) = oneshot::channel();
        self.tx
            .try_send((action, reply))
            .map_err(|_| anyhow!("Raft busy or unavailable"))?;
        timeout(Duration::from_secs(7), result)
            .await
            .context("Raft request timed out")??
    }

    pub async fn change(&self, change: Change) -> Result<()> {
        self.submit(Action::Change(change)).await
    }

    pub async fn transfer(&self, id: u64) -> Result<()> {
        self.submit(Action::Transfer(id)).await
    }

    pub async fn promote(&self) -> Result<()> {
        self.submit(Action::Promote).await
    }

    pub async fn receive(&self, from: u64, data: Value) -> Result<Value> {
        ensure!(
            voter(&self.view.borrow().registry, from),
            "sender is not a voter"
        );
        self.submit(Action::Receive(Peer::Member(from), Box::new(decode(data)?)))
            .await?;
        Ok(Value::Null)
    }

    // The caller authenticated this temporary peer against a majority of the
    // previous roster. Only the owner may admit its snapshot, never other RPCs.
    pub async fn catch_up(&self, from: u64, data: Value) -> Result<Value> {
        self.submit(Action::Receive(
            Peer::Recovery(from),
            Box::new(decode(data)?),
        ))
        .await?;
        Ok(Value::Null)
    }

    pub fn snapshot_for(&self, to: u64) -> Result<Value> {
        // Keep the registry and its durable position from the same publication.
        let view = self.view.borrow();
        let term = view.local_term.context("not local leader")?;
        let from = view.leader.context("no leader")?;
        ensure!(
            !self.tx.is_closed() && Instant::now() < view.expires,
            "no local quorum"
        );
        ensure!(
            to != from && voter(&view.registry, to),
            "invalid snapshot recipient"
        );
        let mut message = Message::default();
        message.set_msg_type(MessageType::MsgSnapshot);
        message.from = from;
        message.to = to;
        message.term = term;
        let snapshot = message.mut_snapshot();
        snapshot.data = serde_json::to_vec(&*view.registry)?.into();
        let meta = snapshot.mut_metadata();
        meta.index = view.applied_index;
        meta.term = view.applied_term;
        meta.mut_conf_state().voters = view
            .registry
            .members
            .values()
            .filter_map(|m| m.addr.as_ref().map(|_| m.id))
            .collect();
        Ok(Value::String(hex::encode(message.write_to_bytes()?)))
    }
}

struct Node {
    raw: RawNode<Store>,
    registry: Arc<Registry>,
    elections_after: Instant,
    // A successful ReadIndex proves a majority responded after the start of
    // this probe. Never extend authority from the time a late reply arrives.
    sequence: u64,
    probes: VecDeque<(u64, Instant)>,
    until: Option<Instant>,
    // A manual election must commit its preference before serving the UI.
    activation: Option<u64>,
}

impl Node {
    fn open(path: PathBuf, identity: &Identity, bootstrap: bool, now: Instant) -> Result<Self> {
        let (store, registry) = Store::open(path, identity, bootstrap)?;
        let config = Config {
            id: identity.me.id,
            applied: store.applied.get_metadata().index,
            election_tick: ELECTION,
            heartbeat_tick: 3,
            pre_vote: true,
            check_quorum: true,
            max_size_per_msg: (MAX_MESSAGE - 4096) as u64,
            max_inflight_msgs: 8,
            max_uncommitted_size: MAX_MESSAGE as u64,
            ..Config::default()
        };
        let logger = slog::Logger::root(slog::Discard, slog::o!());
        let mut raw = RawNode::new(&config, store, &logger)?;
        // Raft forgets the previous leader on restart. A voter that could have
        // acknowledged its ReadIndex must outwait that lease before electing.
        let elections_after = if raw.raft.term != 0 && !raw.raft.prs().is_singleton() {
            now + LEASE
        } else {
            now
        };
        if raw.raft.promotable() && raw.raft.prs().is_singleton() && !raw.has_ready() {
            raw.campaign()?;
        }
        Ok(Self {
            raw,
            registry: Arc::new(registry),
            elections_after,
            sequence: 0,
            probes: VecDeque::new(),
            until: None,
            activation: None,
        })
    }

    fn tick(&mut self, now: Instant) {
        let raft = &mut self.raw.raft;
        if raft.promotable()
            && now >= self.elections_after
            && (raft.state == StateRole::Leader
                || self.registry.auto
                || self.registry.preferred == raft.id)
        {
            self.raw.tick();
        } else {
            // Even an empty joiner can remember a heartbeat. Expire the
            // follower lease without allowing a local campaign.
            raft.election_elapsed = (raft.election_elapsed + 1).min(ELECTION);
            if raft.election_elapsed >= ELECTION
                && (raft.leader_id != 0 || raft.state != StateRole::Follower)
            {
                let term = raft.term;
                raft.become_follower(term, 0);
            }
        }
    }

    fn leader(&self, now: Instant) -> Option<u64> {
        let raft = &self.raw.raft;
        if !raft.promotable() || !voter(&self.registry, raft.leader_id) {
            return None;
        }
        if raft.state == StateRole::Leader {
            if self.until.is_some_and(|end| now < end)
                && self
                    .activation
                    .is_some_and(|index| index <= raft.raft_log.applied)
            {
                return Some(raft.id);
            }
        } else if raft.election_elapsed < ELECTION {
            return Some(raft.leader_id);
        }
        None
    }

    fn view(&self, now: Instant, previous: Option<&View>) -> View {
        let leader = self.leader(now);
        let raft = &self.raw.raft;
        let meta = self.raw.store().applied.get_metadata();
        let local_term = (leader == Some(raft.id)).then_some(raft.term);
        // A new ReadIndex may arrive after the published lease expired, even
        // if no reader or intermediate publication observed the gap.
        let mut epoch = previous.map_or(0, |view| view.epoch);
        if local_term.is_some()
            && previous.is_none_or(|view| view.local_term != local_term || now >= view.expires)
        {
            epoch += 1;
        }
        View {
            registry: self.registry.clone(),
            applied_index: meta.index,
            applied_term: meta.term,
            leader,
            local_term,
            epoch,
            expires: self.until.unwrap_or(now + TICK * ELECTION as u32),
        }
    }

    fn request(&mut self, action: Action, now: Instant) -> Result<Goal> {
        let raft = &self.raw.raft;
        match action {
            Action::Receive(peer, message) => {
                self.receive(peer, *message, now)?;
                Ok(Goal::Received)
            }
            Action::Promote => {
                ensure!(
                    now >= self.elections_after,
                    "previous leader lease may be active"
                );
                ensure!(
                    raft.promotable() && voter(&self.registry, raft.id),
                    "not an active voter"
                );
                ensure!(
                    self.leader(now).is_none() && raft.state != StateRole::Leader,
                    "leader still active"
                );
                // RawNode::campaign starts pre-voting without resetting this
                // clock; give the explicit attempt a full election window.
                self.raw.raft.election_elapsed = 0;
                self.raw.campaign()?;
                Ok(Goal::Promoted)
            }
            Action::Change(change) => {
                ensure!(self.leader(now) == Some(raft.id), "no local quorum");
                let term = raft.term;
                let index = self.propose(change)?;
                Ok(Goal::Applied { term, index })
            }
            Action::Transfer(id) => {
                ensure!(self.leader(now) == Some(raft.id), "no local quorum");
                ensure!(
                    id != raft.id && voter(&self.registry, id),
                    "invalid transfer target"
                );
                ensure!(
                    self.registry.auto || self.registry.preferred == id,
                    "transfer preference not committed"
                );
                // TimeoutNow can elect the target before we hear back, even
                // if we remain isolated for the rest of the current lease.
                self.revoke();
                self.raw.transfer_leader(id);
                Ok(Goal::Transferred(id))
            }
        }
    }

    fn outcome(&self, goal: &Goal, now: Instant) -> Option<Result<()>> {
        let raft = &self.raw.raft;
        match *goal {
            Goal::Applied { term, .. } if term != raft.term || raft.state != StateRole::Leader => {
                Some(Err(anyhow!("leadership changed")))
            }
            Goal::Applied { index, .. } if raft.raft_log.applied >= index => Some(Ok(())),
            Goal::Transferred(id) if self.leader(now) == Some(id) => Some(Ok(())),
            Goal::Transferred(_)
                if raft.state == StateRole::Leader && raft.lead_transferee.is_none() =>
            {
                Some(Err(anyhow!("leadership transfer failed")))
            }
            Goal::Promoted if self.leader(now) == Some(raft.id) => Some(Ok(())),
            Goal::Received => Some(Ok(())),
            _ => None,
        }
    }

    fn propose(&mut self, change: Change) -> Result<u64> {
        let raft = &self.raw.raft;
        let last = raft.raft_log.last_index();
        // Registry updates are serialized so each image is based on exactly
        // its committed predecessor. Raft can silently turn a second pending
        // conf change into a no-op, which must never be reported as success.
        ensure!(
            last == raft.raft_log.applied && !raft.has_pending_conf(),
            "Raft update pending"
        );
        let mut next = (*self.registry).clone();
        let mut membership = None;
        match change {
            Change::Add(member) => {
                ensure!(
                    member.id != 0 && !next.members.contains_key(&member.id),
                    "duplicate member"
                );
                if matches!(&member.addr, Some(super::Address::Proxy(_))) {
                    ensure!(
                        !next.members.values().any(|m| m.addr == member.addr),
                        "duplicate voter proxy origin"
                    );
                }
                if member.addr.is_some() {
                    membership = Some((ConfChangeType::AddNode, member.id));
                }
                next.members.insert(member.id, member);
            }
            Change::Remove(id) => {
                ensure!(id != raft.id, "transfer leadership before removal");
                if next
                    .members
                    .remove(&id)
                    .context("unknown member")?
                    .addr
                    .is_some()
                {
                    membership = Some((ConfChangeType::RemoveNode, id));
                }
                if next.preferred == id {
                    next.preferred = raft.id;
                }
            }
            Change::Edit { id, name, group } => {
                let member = next.members.get_mut(&id).context("unknown member")?;
                member.name = name;
                member.group = group;
            }
            Change::Auto(enabled) => {
                ensure!(
                    !enabled || next.members.values().filter(|m| m.addr.is_some()).count() >= 3,
                    "automatic election requires three voters"
                );
                next.auto = enabled;
                if !enabled {
                    next.preferred = raft.id;
                }
            }
            Change::Prefer(id) => {
                ensure!(voter(&next, id), "preferred member is not a voter");
                next.preferred = id;
            }
        }
        let data = serde_json::to_vec(&next)?;
        ensure!(data.len() <= MAX_REGISTRY, "cluster registry too large");
        if let Some((kind, id)) = membership {
            let mut cc = ConfChange::default();
            cc.set_change_type(kind);
            cc.node_id = id;
            self.raw.propose_conf_change(data, cc)?;
        } else {
            self.raw.propose(Vec::new(), data)?;
        }
        Ok(last + 1)
    }

    fn receive(&mut self, peer: Peer, message: Message, now: Instant) -> Result<()> {
        use MessageType::*;
        let raft = &self.raw.raft;
        let kind = message.get_msg_type();
        let from = match peer {
            Peer::Member(id) => {
                ensure!(voter(&self.registry, id), "sender is not a voter");
                id
            }
            Peer::Recovery(id) => {
                ensure!(
                    kind == MsgSnapshot
                        && !self.registry.members.contains_key(&id)
                        && self.leader(now).is_none()
                        && raft.state != StateRole::Leader
                        && message.term >= raft.term
                        && message.get_snapshot().get_metadata().index > raft.raft_log.committed,
                    "invalid recovery snapshot"
                );
                id
            }
        };
        ensure!(
            from != raft.id && from == message.from && message.to == raft.id,
            "invalid Raft peer"
        );
        ensure!(
            message.term > 0 && message.term < i64::MAX as u64 && message.index < i64::MAX as u64,
            "invalid Raft position"
        );
        // An empty joiner can be the founder's only other voter. It can vote
        // using the seed for authentication and reply routing, but cannot run
        // for office until a snapshot installs the actual configuration.
        ensure!(
            raft.promotable()
                || (self.raw.store().applied.is_empty()
                    && voter(&self.registry, raft.id)
                    && matches!(
                        kind,
                        MsgAppend | MsgHeartbeat | MsgSnapshot | MsgRequestVote | MsgRequestPreVote
                    )),
            "local voter not active"
        );
        match kind {
            MsgAppend => {
                ensure!(message.entries.len() <= 4096, "too many Raft entries");
                for (offset, entry) in message.entries.iter().enumerate() {
                    ensure!(
                        entry.index == message.index + offset as u64 + 1
                            && entry.term > 0
                            && entry.term <= message.term,
                        "invalid append sequence"
                    );
                }
            }
            MsgSnapshot => {
                let snapshot = message.get_snapshot();
                let registry = storage::registry_from_snapshot(snapshot)?;
                ensure!(
                    snapshot.get_metadata().term <= message.term
                        && voter(&registry, raft.id)
                        && voter(&registry, from),
                    "invalid snapshot participants"
                );
            }
            MsgHeartbeat => ensure!(
                message.commit <= raft.raft_log.last_index(),
                "heartbeat ahead of log"
            ),
            MsgAppendResponse => ensure!(
                message.reject || message.index <= raft.raft_log.last_index(),
                "invalid append acknowledgement"
            ),
            MsgTimeoutNow => ensure!(
                raft.leader_id == from && raft.term == message.term,
                "invalid leadership handoff"
            ),
            MsgHeartbeatResponse
            | MsgRequestVote
            | MsgRequestVoteResponse
            | MsgRequestPreVote
            | MsgRequestPreVoteResponse => {}
            _ => bail!("local Raft command not permitted"),
        }
        if now < self.elections_after
            && matches!(kind, MsgRequestVote | MsgRequestPreVote | MsgTimeoutNow)
        {
            return Ok(());
        }
        self.raw.step(message)?;
        Ok(())
    }

    fn apply(&mut self, entries: Vec<Entry>) -> Result<()> {
        for entry in entries {
            let data = match entry.get_entry_type() {
                EntryType::EntryNormal => entry.data,
                EntryType::EntryConfChange => {
                    let change = ConfChange::parse_from_bytes(&entry.data)?;
                    let conf = self.raw.apply_conf_change(&change)?;
                    self.raw
                        .mut_store()
                        .applied
                        .mut_metadata()
                        .set_conf_state(conf.clone());
                    self.raw.store().memory.wl().set_conf_state(conf);
                    // A proof for the previous electorate is no longer valid.
                    self.until = None;
                    self.probes.clear();
                    entry.context
                }
                EntryType::EntryConfChangeV2 => bail!("unexpected joint configuration"),
            };
            let snapshot = &mut self.raw.mut_store().applied;
            if !data.is_empty() {
                let registry = serde_json::from_slice(&data)?;
                storage::check_config(&registry, snapshot.get_metadata().get_conf_state())?;
                self.registry = Arc::new(registry);
                snapshot.data = data;
            }
            let meta = snapshot.mut_metadata();
            meta.index = entry.index;
            meta.term = entry.term;
        }
        Ok(())
    }

    fn drain_ready(&mut self, messages: &mut Vec<Message>) -> Result<()> {
        while self.raw.has_ready() {
            let mut ready = self.raw.ready();
            let snapshot = ready.snapshot();
            let dirty = !snapshot.is_empty()
                || !ready.entries().is_empty()
                || ready.hs().is_some()
                || !ready.committed_entries().is_empty();
            if !snapshot.is_empty() {
                self.registry = Arc::new(storage::registry_from_snapshot(snapshot)?);
                self.raw
                    .store()
                    .memory
                    .wl()
                    .apply_snapshot(snapshot.clone())?;
                self.raw.mut_store().applied = snapshot.clone();
            }
            {
                let mut memory = self.raw.store().memory.wl();
                memory.append(ready.entries())?;
                if let Some(hard) = ready.hs() {
                    memory.set_hardstate(hard.clone());
                }
            }
            for read in ready.read_states() {
                if let Some(&(_, sent)) = self
                    .probes
                    .iter()
                    .find(|(seq, _)| read.request_ctx == seq.to_be_bytes())
                {
                    self.until = Some(sent + LEASE);
                }
            }
            self.apply(ready.take_committed_entries())?;
            if dirty {
                self.raw.store().persist()?;
            }
            messages.extend(ready.take_messages());
            messages.extend(ready.take_persisted_messages());
            let mut light = self.raw.advance(ready);
            let changed = light.commit_index().is_some() || !light.committed_entries().is_empty();
            if let Some(commit) = light.commit_index() {
                self.raw.store().memory.wl().mut_hard_state().commit = commit;
            }
            self.apply(light.take_committed_entries())?;
            if changed {
                self.raw.store().persist()?;
            }
            messages.extend(light.take_messages());
            self.raw.advance_apply();
        }
        Ok(())
    }

    fn revoke(&mut self) {
        self.probes.clear();
        self.until = None;
        self.activation = None;
    }

    fn drive(&mut self, now: Instant) -> Result<Vec<Message>> {
        let mut messages = Vec::new();
        self.drain_ready(&mut messages)?;
        if self.raw.raft.state != StateRole::Leader
            || !self.raw.raft.promotable()
            || self.raw.raft.lead_transferee.is_some()
        {
            self.revoke();
            return Ok(messages);
        }
        while self
            .probes
            .front()
            .is_some_and(|&(_, sent)| now >= sent + LEASE)
        {
            self.probes.pop_front();
        }
        if self.raw.raft.apply_to_current_term()
            && self
                .probes
                .back()
                .is_none_or(|&(_, sent)| now >= sent + PROBE)
        {
            self.sequence += 1;
            self.probes.push_back((self.sequence, now));
            self.raw.read_index(self.sequence.to_be_bytes().to_vec());
            self.drain_ready(&mut messages)?;
        }
        if self.activation.is_none() && self.until.is_some_and(|end| now < end) {
            let id = self.raw.raft.id;
            let index = if !self.registry.auto && self.registry.preferred != id {
                self.propose(Change::Prefer(id))?
            } else {
                self.raw.raft.raft_log.applied
            };
            self.activation = Some(index);
            self.drain_ready(&mut messages)?;
        }
        Ok(messages)
    }

    fn report(&mut self, id: u64, snapshot: bool, delivered: bool) {
        if snapshot {
            let status = if delivered {
                SnapshotStatus::Finish
            } else {
                SnapshotStatus::Failure
            };
            self.raw.report_snapshot(id, status);
        }
        if !delivered {
            self.raw.report_unreachable(id);
        }
    }

    async fn run(
        mut self,
        identity: Arc<Identity>,
        mut rx: mpsc::Receiver<Command>,
        publish: watch::Sender<View>,
    ) -> Result<()> {
        let mut calls = JoinSet::new();
        let mut timer = interval(TICK);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut pending: Option<(Goal, Reply)> = None;
        let mut received: Option<Reply> = None;
        loop {
            let messages = self.drive(Instant::now())?;
            publish.send_modify(|view| *view = self.view(Instant::now(), Some(view)));
            if let Some(reply) = received.take() {
                let _ = reply.send(Ok(()));
            }
            if let Some((goal, reply)) = pending.take() {
                if let Some(result) = self.outcome(&goal, Instant::now()) {
                    let _ = reply.send(result);
                } else if !reply.is_closed() {
                    pending = Some((goal, reply));
                }
            }
            for msg in messages {
                let to = msg.to;
                let snapshot = msg.get_msg_type() == MessageType::MsgSnapshot;
                let Some(target) = self.registry.members.get(&to) else {
                    continue;
                };
                if calls.len() >= 256 {
                    self.report(to, snapshot, false);
                    continue;
                }
                let me = identity.clone();
                let peer = target.clone();
                calls.spawn(async move {
                    let delivered = send(&me, &peer, msg).await.is_ok();
                    (to, snapshot, delivered)
                });
            }
            tokio::select! {
                _ = timer.tick() => self.tick(Instant::now()),
                Some(result) = calls.join_next(), if !calls.is_empty() => {
                    let (to, snapshot, delivered) = result?;
                    self.report(to, snapshot, delivered);
                }
                command = rx.recv() => {
                    let Some((action, reply)) = command else { return Ok(()) };
                    if reply.is_closed() {
                        continue;
                    }
                    if pending.is_some() && !matches!(action, Action::Receive(..)) {
                        let _ = reply.send(Err(anyhow!("Raft update pending")));
                        continue;
                    }
                    match self.request(action, Instant::now()) {
                        Ok(Goal::Received) => received = Some(reply),
                        Ok(goal) => pending = Some((goal, reply)),
                        Err(err) => { let _ = reply.send(Err(err)); }
                    }
                }
            }
        }
    }
}

async fn send(me: &Identity, target: &Member, msg: Message) -> Result<()> {
    let payload = Value::String(hex::encode(msg.write_to_bytes()?));
    timeout(
        Duration::from_secs(2),
        wire::call(me, target, "raft", payload),
    )
    .await??;
    Ok(())
}
