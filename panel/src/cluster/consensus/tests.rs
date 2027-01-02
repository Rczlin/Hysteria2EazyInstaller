use super::*;
use std::{collections::BTreeMap, path::PathBuf};
use tempfile::TempDir;

fn member(id: u64) -> Member {
    Member {
        id,
        name: format!("node-{id}"),
        group: String::new(),
        addr: Some(([127, 0, 0, 1], 9400 + id as u16).into()),
        cert: format!("{id:02x}"),
        key: format!("{id:064x}"),
    }
}

fn identity(id: u64, seed: Registry) -> Identity {
    Identity {
        me: member(id),
        seed,
        cluster: "test".into(),
        signing_key: String::new(),
        tls_key: String::new(),
    }
}

// Deliver actual Raft messages, including snapshots and ReadIndex acknowledgements,
// on a logical clock. A missing node is an isolated voter, not a membership change.
struct Network {
    dir: TempDir,
    nodes: BTreeMap<u64, Node>,
    now: Instant,
}

impl Network {
    fn new() -> Self {
        let mut net = Self {
            dir: tempfile::tempdir().unwrap(),
            nodes: BTreeMap::new(),
            now: Instant::now(),
        };
        let mut seed = Registry {
            preferred: 1,
            ..Registry::default()
        };
        seed.members.insert(1, member(1));
        let first = Node::open(net.path(1), &identity(1, seed), true, net.now).unwrap();
        net.nodes.insert(1, first);
        net.pump();
        net
    }

    fn path(&self, id: u64) -> PathBuf {
        self.dir.path().join(format!("{id}.bin"))
    }

    fn join(&mut self, id: u64) {
        self.change(1, Change::Add(member(id)));
        let seed = (*self.nodes[&1].registry).clone();
        let node = Node::open(self.path(id), &identity(id, seed), false, self.now).unwrap();
        assert!(!node.raw.raft.promotable());
        self.nodes.insert(id, node);
        self.ticks(12);
        assert!(self.nodes[&id].raw.raft.promotable());
    }

    fn change(&mut self, id: u64, change: Change) {
        let goal = self
            .nodes
            .get_mut(&id)
            .unwrap()
            .request(Action::Change(change), self.now)
            .unwrap();
        self.pump();
        self.nodes[&id].outcome(&goal, self.now).unwrap().unwrap();
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.now += TICK;
            for node in self.nodes.values_mut() {
                node.tick(self.now);
            }
            self.pump();
        }
    }

    fn pump(&mut self) {
        for _ in 0..100 {
            let mut messages = Vec::new();
            for node in self.nodes.values_mut() {
                messages.extend(node.drive(self.now).unwrap());
            }
            if messages.is_empty() {
                return;
            }
            for msg in messages {
                let (to, from) = (msg.to, msg.from);
                let snapshot = msg.get_msg_type() == MessageType::MsgSnapshot;
                let delivered = self.nodes.get_mut(&to).is_some_and(|node| {
                    node.receive(Peer::Member(from), msg, self.now).unwrap();
                    true
                });
                if snapshot || !delivered {
                    self.nodes
                        .get_mut(&from)
                        .unwrap()
                        .report(to, snapshot, delivered);
                }
            }
        }
        panic!("replication did not settle");
    }
}

#[test]
fn leader_epoch_survives_renewal_but_not_an_unobserved_same_term_expiry() {
    let mut net = Network::new();
    let node = net.nodes.get_mut(&1).unwrap();
    let (tx, rx) = mpsc::channel(1);
    let (publish, view) = watch::channel(node.view(net.now, None));
    let consensus = Consensus { tx, view };
    let term = consensus.view.borrow().local_term.unwrap();
    let first = consensus.leader_epoch().unwrap();

    net.now += PROBE;
    node.drive(net.now).unwrap();
    publish.send_modify(|view| *view = node.view(net.now, Some(view)));
    assert_eq!(consensus.leader_epoch(), Some(first));

    // Renew exactly at expiry, with no intervening publication or reader.
    net.now += LEASE;
    node.drive(net.now).unwrap();
    publish.send_modify(|view| *view = node.view(net.now, Some(view)));
    assert_eq!(consensus.view.borrow().local_term, Some(term));
    assert!(consensus.leader_epoch().unwrap() > first);

    drop(rx);
    assert_eq!(consensus.leader_epoch(), None);
}

#[test]
fn leader_epoch_fences_revocation_and_term_changes_before_expiry() {
    let mut net = Network::new();
    let node = net.nodes.get_mut(&1).unwrap();
    let (tx, _rx) = mpsc::channel(1);
    let (publish, view) = watch::channel(node.view(net.now, None));
    let consensus = Consensus { tx, view };
    let first = consensus.leader_epoch().unwrap();
    let term = node.raw.raft.term;

    node.revoke();
    publish.send_modify(|view| *view = node.view(net.now, Some(view)));
    node.drive(net.now).unwrap();
    publish.send_modify(|view| *view = node.view(net.now, Some(view)));
    assert_eq!(consensus.view.borrow().local_term, Some(term));
    let resumed = consensus.leader_epoch().unwrap();
    assert!(resumed > first);

    node.revoke();
    node.raw.raft.become_follower(term, 0);
    node.raw.campaign().unwrap();
    node.drive(net.now).unwrap();
    publish.send_modify(|view| *view = node.view(net.now, Some(view)));
    assert!(consensus.view.borrow().local_term.unwrap() > term);
    assert!(consensus.leader_epoch().unwrap() > resumed);

    publish.send_modify(|view| view.expires = Instant::now());
    assert_eq!(consensus.leader_epoch(), None);
}

#[test]
fn join_carries_founder_and_prior_agents_and_restart_never_reseeds() {
    let mut net = Network::new();
    let mut agent = member(4);
    agent.addr = None;
    net.change(1, Change::Add(agent.clone()));
    assert!(
        net.nodes
            .get_mut(&1)
            .unwrap()
            .request(Action::Change(Change::Auto(true)), net.now)
            .is_err()
    );
    net.join(2);
    assert_eq!(net.nodes[&2].registry.members[&1], member(1));
    assert_eq!(net.nodes[&2].registry.members[&4], agent);
    let stale = identity(2, (*net.nodes[&2].registry).clone());
    net.change(1, Change::Remove(4));
    let recovered = Node::open(net.path(2), &stale, false, net.now).unwrap();
    assert!(!recovered.registry.members.contains_key(&4));
    assert!(recovered.raw.raft.promotable());
    assert_eq!(recovered.raw.raft.term, net.nodes[&2].raw.raft.term);
    assert_eq!(
        recovered.raw.raft.raft_log.applied,
        net.nodes[&1].raw.raft.raft_log.applied
    );
}

#[test]
fn restarted_founder_wins_a_durable_vote_before_the_first_snapshot() {
    let mut net = Network::new();
    let founder = identity(1, (*net.nodes[&1].registry).clone());
    net.change(1, Change::Add(member(2)));
    let joined = identity(2, (*net.nodes[&1].registry).clone());
    let mut second = Node::open(net.path(2), &joined, false, net.now).unwrap();
    // A heartbeat may reach the joiner before the founder crashes, but no
    // snapshot. Losing the reply must not suppress the next election forever.
    let mut heartbeat = Message::default();
    heartbeat.set_msg_type(MessageType::MsgHeartbeat);
    heartbeat.from = 1;
    heartbeat.to = 2;
    heartbeat.term = net.nodes[&1].raw.raft.term;
    second.receive(Peer::Member(1), heartbeat, net.now).unwrap();
    second.drive(net.now).unwrap();
    net.nodes.clear();
    let mut first = Node::open(net.path(1), &founder, true, net.now).unwrap();
    for _ in 0..ELECTION {
        net.now += TICK;
        second.tick(net.now);
    }
    assert!(second.request(Action::Promote, net.now).is_err());
    first.request(Action::Promote, net.now).unwrap();
    for kind in [MessageType::MsgRequestPreVote, MessageType::MsgRequestVote] {
        let request = first.drive(net.now).unwrap().pop().unwrap();
        assert_eq!(request.get_msg_type(), kind);
        second.receive(Peer::Member(1), request, net.now).unwrap();
        let reply = second.drive(net.now).unwrap().pop().unwrap();
        assert_eq!(second.registry.members[&reply.to], founder.me);
        assert!(!reply.reject);
        assert!(!second.raw.raft.promotable());
        if kind == MessageType::MsgRequestVote {
            let saved = Node::open(net.path(2), &joined, false, net.now).unwrap();
            assert_eq!(saved.raw.raft.term, reply.term);
            assert_eq!(saved.raw.raft.vote, 1);
        }
        first.receive(Peer::Member(2), reply, net.now).unwrap();
    }
    net.nodes.insert(1, first);
    net.nodes.insert(2, second);
    net.ticks(12);
    assert_eq!(net.nodes[&1].leader(net.now), Some(1));
    assert!(net.nodes[&2].raw.raft.promotable());
    assert_eq!(net.nodes[&2].leader(net.now), Some(1));
}

#[test]
fn partition_expires_authority_and_preserves_uncommitted_suffix() {
    let mut net = Network::new();
    net.join(2);
    net.nodes.remove(&2);
    let leader = net.nodes.get_mut(&1).unwrap();
    let goal = leader
        .request(Action::Change(Change::Add(member(3))), net.now)
        .unwrap();
    net.pump();
    let leader = &net.nodes[&1];
    assert!(leader.outcome(&goal, net.now).is_none());
    let stale = identity(1, (*leader.registry).clone());
    let restart = Node::open(net.path(1), &stale, true, net.now).unwrap();
    assert_eq!(
        restart.raw.raft.raft_log.last_index(),
        leader.raw.raft.raft_log.last_index()
    );
    assert!(!restart.registry.members.contains_key(&3));
    assert!(restart.leader(net.now).is_none());
    net.ticks(2 * ELECTION);
    let isolated = net.nodes.get_mut(&1).unwrap();
    assert!(isolated.leader(net.now).is_none());
    assert_ne!(isolated.raw.raft.state, StateRole::Leader);
    assert!(
        isolated
            .request(Action::Change(Change::Remove(2)), net.now)
            .is_err()
    );
}

#[test]
fn rebooted_majority_cannot_elect_during_the_isolated_leaders_lease() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    let isolated = net.nodes.remove(&1).unwrap();
    for id in [2, 3] {
        let me = identity(id, (*net.nodes.remove(&id).unwrap().registry).clone());
        let node = Node::open(net.path(id), &me, false, net.now).unwrap();
        net.nodes.insert(id, node);
    }
    net.now += LEASE - TICK;
    assert_eq!(
        isolated.view(net.now, None).local_term,
        Some(isolated.raw.raft.term)
    );
    assert!(
        net.nodes
            .get_mut(&2)
            .unwrap()
            .request(Action::Promote, net.now)
            .is_err()
    );
    let voter = net.nodes.get_mut(&3).unwrap();
    for kind in [MessageType::MsgRequestPreVote, MessageType::MsgRequestVote] {
        let mut request = Message::default();
        request.set_msg_type(kind);
        request.from = 2;
        request.to = 3;
        request.term = isolated.raw.raft.term + 1;
        request.index = isolated.raw.raft.raft_log.last_index();
        request.log_term = isolated.raw.raft.term;
        voter.receive(Peer::Member(2), request, net.now).unwrap();
        assert!(voter.drive(net.now).unwrap().is_empty());
    }
    net.ticks(1);
    assert!(isolated.view(net.now, None).local_term.is_none());
    net.nodes
        .get_mut(&2)
        .unwrap()
        .request(Action::Promote, net.now)
        .unwrap();
    net.pump();
    assert_eq!(net.nodes[&2].leader(net.now), Some(2));
}

#[test]
fn isolated_transferor_is_fenced_before_timeout_now_is_delivered() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    net.change(1, Change::Prefer(2));
    let mut old = net.nodes.remove(&1).unwrap();
    old.request(Action::Transfer(2), net.now).unwrap();
    assert!(old.view(net.now, None).local_term.is_none());
    let handoff = old
        .drive(net.now)
        .unwrap()
        .into_iter()
        .find(|msg| msg.get_msg_type() == MessageType::MsgTimeoutNow)
        .unwrap();
    net.nodes
        .get_mut(&2)
        .unwrap()
        .receive(Peer::Member(1), handoff, net.now)
        .unwrap();
    net.pump();
    assert_eq!(net.nodes[&2].leader(net.now), Some(2));
    assert!(old.view(net.now, None).local_term.is_none());
}

#[test]
fn failed_transfer_needs_a_new_quorum_proof() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    net.change(1, Change::Auto(true));
    net.nodes.remove(&3);
    let goal = net
        .nodes
        .get_mut(&1)
        .unwrap()
        .request(Action::Transfer(3), net.now)
        .unwrap();
    net.ticks(ELECTION - 1);
    assert!(net.nodes[&1].view(net.now, None).local_term.is_none());
    let other = net.nodes.remove(&2).unwrap();
    net.ticks(1);
    assert!(net.nodes[&1].outcome(&goal, net.now).unwrap().is_err());
    assert!(net.nodes[&1].view(net.now, None).local_term.is_none());
    net.nodes.insert(2, other);
    net.ticks(8);
    assert_eq!(net.nodes[&1].leader(net.now), Some(1));
}

#[test]
fn manual_survivors_wait_for_promotion_then_can_transfer() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    net.nodes.remove(&1);
    net.ticks(3 * ELECTION);
    assert!(
        net.nodes
            .values()
            .all(|node| node.leader(net.now).is_none())
    );
    let goal = net
        .nodes
        .get_mut(&2)
        .unwrap()
        .request(Action::Promote, net.now)
        .unwrap();
    // A pre-vote response may take longer than one tick. The expired lease
    // of the old leader must not cancel the explicit election immediately.
    net.ticks(1);
    net.nodes[&2].outcome(&goal, net.now).unwrap().unwrap();
    assert_eq!(net.nodes[&3].registry.preferred, 2);
    net.change(2, Change::Prefer(3));
    let goal = net
        .nodes
        .get_mut(&2)
        .unwrap()
        .request(Action::Transfer(3), net.now)
        .unwrap();
    assert!(net.nodes[&2].outcome(&goal, net.now).is_none());
    net.pump();
    net.nodes[&2].outcome(&goal, net.now).unwrap().unwrap();
    assert_eq!(net.nodes[&3].leader(net.now), Some(3));
}

#[test]
fn automatic_election_requires_voters_and_handles_an_absent_founder() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    net.change(1, Change::Auto(true));
    net.nodes.remove(&1);
    net.nodes
        .get_mut(&2)
        .unwrap()
        .raw
        .raft
        .set_randomized_election_timeout(ELECTION + 1);
    net.nodes
        .get_mut(&3)
        .unwrap()
        .raw
        .raft
        .set_randomized_election_timeout(ELECTION + 8);
    net.ticks(ELECTION + 4);
    assert_eq!(net.nodes[&2].leader(net.now), Some(2));
    net.change(2, Change::Auto(false));
    assert_eq!(net.nodes[&3].registry.preferred, 2);
}

#[test]
fn network_cannot_inject_local_commands_or_impersonate_another_voter() {
    let mut net = Network::new();
    net.join(2);
    let mut agent = member(3);
    agent.addr = None;
    net.change(1, Change::Add(agent));
    let node = net.nodes.get_mut(&1).unwrap();
    let mut message = Message::default();
    message.to = 1;
    message.from = 2;
    message.term = node.raw.raft.term;
    for ty in [
        MessageType::MsgPropose,
        MessageType::MsgTransferLeader,
        MessageType::MsgHup,
        MessageType::MsgTimeoutNow,
    ] {
        message.set_msg_type(ty);
        assert!(
            node.receive(Peer::Member(2), message.clone(), net.now)
                .is_err()
        );
    }
    message.set_msg_type(MessageType::MsgRequestVote);
    assert!(
        node.receive(Peer::Member(3), message.clone(), net.now)
            .is_err()
    );
    message.from = 3;
    assert!(node.receive(Peer::Member(3), message, net.now).is_err());
}

#[test]
fn stale_voter_accepts_only_a_corroborated_leaders_snapshot() {
    let mut net = Network::new();
    net.join(2);
    net.join(3);
    let mut stale = net.nodes.remove(&3).unwrap();
    net.join(4);
    net.change(1, Change::Prefer(4));
    net.nodes
        .get_mut(&1)
        .unwrap()
        .request(Action::Transfer(4), net.now)
        .unwrap();
    net.pump();
    let leader = &net.nodes[&4];
    let (tx, _rx) = mpsc::channel(1);
    let (_publish, view) = watch::channel(leader.view(net.now, None));
    let consensus = Consensus { tx, view };
    assert!(consensus.snapshot_for(5).is_err());
    let snapshot = decode(consensus.snapshot_for(3).unwrap()).unwrap();
    assert!(
        stale
            .receive(Peer::Recovery(4), snapshot.clone(), net.now)
            .is_err()
    );
    for _ in 0..ELECTION {
        net.now += TICK;
        stale.tick(net.now);
    }
    assert!(
        stale
            .receive(Peer::Member(4), snapshot.clone(), net.now)
            .is_err()
    );
    let mut bad = snapshot.clone();
    bad.set_msg_type(MessageType::MsgHeartbeat);
    assert!(stale.receive(Peer::Recovery(4), bad, net.now).is_err());
    let mut bad = snapshot.clone();
    bad.from = 5;
    assert!(stale.receive(Peer::Recovery(5), bad, net.now).is_err());
    let mut bad = snapshot.clone();
    bad.to = 2;
    assert!(stale.receive(Peer::Recovery(4), bad, net.now).is_err());
    let mut bad = snapshot.clone();
    bad.term = 0;
    assert!(stale.receive(Peer::Recovery(4), bad, net.now).is_err());
    assert!(!stale.registry.members.contains_key(&4));
    stale.receive(Peer::Recovery(4), snapshot, net.now).unwrap();
    stale.drive(net.now).unwrap();
    assert_eq!(stale.registry.members[&4], member(4));
    assert_eq!(stale.leader(net.now), Some(4));
    assert_eq!(
        stale.raw.raft.raft_log.applied,
        leader.raw.raft.raft_log.applied
    );
}

#[test]
fn corrupt_image_does_not_allow_founder_to_bootstrap_again() {
    let mut net = Network::new();
    let original = identity(1, (*net.nodes[&1].registry).clone());
    net.join(2);
    let path = net.path(1);
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(file.metadata().unwrap().len() - 1).unwrap();
    assert!(Node::open(path, &original, true, net.now).is_err());
}

#[test]
fn losing_the_image_cannot_reset_the_founder_or_a_joined_voter() {
    let mut net = Network::new();
    let founder = identity(1, (*net.nodes[&1].registry).clone());
    net.join(2);
    let voter = identity(2, (*net.nodes[&2].registry).clone());
    net.nodes.clear();
    for (me, bootstrap) in [(founder, true), (voter, false)] {
        let path = net.path(me.me.id);
        std::fs::remove_file(&path).unwrap();
        assert!(Node::open(path.clone(), &me, bootstrap, net.now).is_err());
        assert!(!path.exists());
    }
}

#[test]
fn legacy_image_restores_membership_and_protects_subsequent_restarts() {
    let mut net = Network::new();
    let founder = identity(1, (*net.nodes[&1].registry).clone());
    net.join(2);
    net.nodes.clear();
    let path = net.path(1);
    std::fs::remove_file(path.with_extension("started")).unwrap();
    let restored = Node::open(path.clone(), &founder, true, net.now).unwrap();
    assert_eq!(restored.registry.members[&2], member(2));
    drop(restored);
    std::fs::remove_file(&path).unwrap();
    assert!(Node::open(path, &founder, true, net.now).is_err());
}
