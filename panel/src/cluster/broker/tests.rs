use super::*;

fn beat() -> Value {
    json!({"active":[],"free":true})
}

fn report(now: i64, total: u64) -> Value {
    json!({
        "active":[], "free":true,
        "snapshot":{
            "status":{"active":true},
            "traffic":{"now":now, "total":total, "available":true, "up":12.5}
        }
    })
}

#[tokio::test]
async fn snapshots_replace_totals_and_expire_even_if_the_agent_still_polls() {
    let broker = Broker::new();
    assert_eq!(broker.summary(2)["lastSeen"], Value::Null);
    for (time, total) in [(100, 120), (105, 150), (105, 150), (100, 120)] {
        broker.poll(2, report(time, total)).await.unwrap();
    }
    assert_eq!(broker.summary(2)["traffic"]["total"], 150);
    assert_eq!(broker.summary(2)["traffic"]["available"], true);
    assert_eq!(broker.summary(3)["traffic"], Value::Null);
    {
        let mut peers = broker.peers.lock().unwrap();
        peers.get_mut(&2).unwrap().sample.as_mut().unwrap().0 -= STALE;
    }
    broker.poll(2, beat()).await.unwrap();
    let stale = broker.summary(2);
    assert_eq!(stale["connected"], true);
    assert_eq!(stale["traffic"]["available"], false);
    assert_eq!(stale["traffic"]["total"], 150);
    broker.poll(2, report(80, 175)).await.unwrap();
    assert_eq!(broker.summary(2)["traffic"]["total"], 175);
    assert_eq!(broker.summary(2)["traffic"]["available"], true);
}

#[tokio::test]
async fn offline_nodes_keep_last_totals_but_cannot_queue_writes() {
    let broker = Broker::new();
    broker.poll(2, report(100, 123)).await.unwrap();
    broker.peers.lock().unwrap().get_mut(&2).unwrap().seen -= Duration::from_secs(60);
    let summary = broker.summary(2);
    assert_eq!(summary["connected"], false);
    assert_eq!(summary["traffic"]["available"], false);
    assert_eq!(summary["traffic"]["total"], 123);
    assert!(summary["lastSeen"].is_number());
    let err = broker
        .request(2, "service", json!({"action":"stop"}))
        .await
        .unwrap_err();
    assert_eq!(err.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(broker.poll(2, beat()).await.unwrap()["job"].is_null());
    assert_eq!(broker.summary(2)["traffic"]["available"], false);
    broker.poll(2, report(40, 155)).await.unwrap();
    assert_eq!(broker.summary(2)["traffic"]["total"], 155);
}

#[tokio::test]
async fn another_agent_cannot_take_or_complete_a_job_and_a_poll_never_reissues_it() {
    let broker = Broker::new();
    broker.poll(2, beat()).await.unwrap();
    let request = broker.request(2, "service", json!({"action":"restart"}));
    tokio::pin!(request);
    tokio::select! {
        biased;
        _ = &mut request => panic!("request should wait for the agent"),
        _ = std::future::ready(()) => {}
    }
    assert!(broker.poll(3, beat()).await.unwrap()["job"].is_null());
    let reply = broker.poll(2, beat()).await.unwrap();
    let job = &reply["job"];
    assert_eq!(job["data"]["action"], "restart");
    let id = job["id"].as_u64().unwrap();
    let active = json!({"active":[id],"free":true});
    assert!(broker.poll(2, active).await.unwrap()["job"].is_null());
    for node in [3, 2] {
        let result = json!({"id":id,"value":{"from":node}});
        broker
            .poll(node, json!({"active":[],"free":true,"result":result}))
            .await
            .unwrap();
    }
    assert_eq!(request.await.unwrap(), json!({"from":2}));
}

#[tokio::test]
async fn an_unacknowledged_mutation_is_not_replayed_or_overlapped() {
    let broker = Broker::new();
    broker.poll(2, beat()).await.unwrap();
    let request = broker.request(2, "install", json!({"port":"443"}));
    tokio::pin!(request);
    tokio::select! {
        biased;
        _ = &mut request => panic!("request should wait for the agent"),
        _ = std::future::ready(()) => {}
    }
    let first = broker.poll(2, beat()).await.unwrap();
    assert_eq!(first["job"]["op"], "install");
    let err = broker
        .request(2, "service", json!({"action":"stop"}))
        .await
        .unwrap_err();
    assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);
    // The agent restarted or never received the dispatch. Its next heartbeat
    // omits that ID, so the caller gets an uncertain outcome instead of success.
    assert!(broker.poll(2, beat()).await.unwrap()["job"].is_null());
    assert_eq!(
        request.await.unwrap_err().0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn cancelled_or_revoked_jobs_are_never_dispatched_after_reconnect() {
    let broker = Broker::new();
    for revoke in [false, true] {
        broker.poll(2, beat()).await.unwrap();
        {
            let request = broker.request(2, "service", json!({"action":"stop"}));
            tokio::pin!(request);
            tokio::select! {
                biased;
                _ = &mut request => panic!("request should wait for the agent"),
                _ = std::future::ready(()) => {}
            }
            if revoke {
                broker.revoke(2);
                assert!(request.await.is_err());
                assert_eq!(broker.summary(2)["connected"], false);
            }
        }
        assert!(broker.poll(2, beat()).await.unwrap()["job"].is_null());
    }
}

#[tokio::test]
async fn admin_operations_do_not_enter_the_node_queue() {
    let broker = Broker::new();
    broker.poll(2, beat()).await.unwrap();
    for (op, data) in [
        ("login", json!({})),
        ("password", json!({})),
        ("login-audit", Value::Null),
        ("cluster", json!({"action":"promote"})),
        ("updates", Value::Null),
        (
            "service",
            json!({"action":"update-panel","version":"123456789abc"}),
        ),
    ] {
        let err = broker.request(2, op, data).await.unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
    }
}

#[test]
fn cached_discovery_accepts_label_edits_but_not_replaced_identity_keys() {
    let agent = wire::identity("agent".into(), None).unwrap();
    let voter = wire::identity("voter".into(), Some("127.0.0.1:9443".parse().unwrap())).unwrap();
    let mut registry = voter.seed;
    let mut member = agent.me.clone();
    member.name = "renamed".into();
    registry.members.insert(member.id, member);
    let root = tempfile::tempdir().unwrap();
    save_peers(root.path(), &registry).unwrap();
    let saved = load_peers(root.path(), &agent).unwrap();
    assert_eq!(saved.members, registry.members);
    registry.members.get_mut(&agent.me.id).unwrap().key = voter.me.key;
    save_peers(root.path(), &registry).unwrap();
    assert!(load_peers(root.path(), &agent).is_err());
}

#[test]
fn agent_rejects_cached_voters_sharing_a_proxy_origin() {
    let agent = wire::identity("agent".into(), None).unwrap();
    let voter =
        |origin: &str| wire::identity("voter".into(), Some(origin.parse().unwrap())).unwrap();
    let mut registry = voter("https://hk.example.com").seed;
    registry.members.insert(agent.me.id, agent.me.clone());
    let root = tempfile::tempdir().unwrap();
    save_peers(root.path(), &registry).unwrap();
    assert_eq!(load_peers(root.path(), &agent).unwrap(), registry);

    let duplicate = voter("https://HK.example.com:443").me;
    registry.members.insert(duplicate.id, duplicate);
    save_peers(root.path(), &registry).unwrap();
    assert!(load_peers(root.path(), &agent).is_err());
}

fn voters_for_test(count: u16) -> Registry {
    let mut registry = Registry::default();
    for port in 1..=count {
        let addr = ([127, 0, 0, 1], 9000 + port).into();
        let mut member = wire::identity(port.to_string(), Some(addr)).unwrap().me;
        member.id = u64::from(port);
        registry.members.insert(member.id, member);
    }
    registry
}

fn observed(registry: &Registry, leader: Option<u64>) -> Option<Response> {
    Some(Response {
        registry: registry.clone(),
        leader,
        reply: None,
    })
}

#[tokio::test]
async fn a_redirect_cannot_use_its_own_new_pins_to_make_a_majority() {
    let proposed = voters_for_test(5);
    let mut trusted = proposed.clone();
    trusted.members.retain(|&id, _| id <= 3);
    let accepted = corroborated(&trusted, &proposed, 5, None, Instant::now(), |m| {
        std::future::ready(if m.id == 2 || m.id == 3 {
            observed(&trusted, Some(1))
        } else {
            observed(&proposed, Some(5))
        })
    })
    .await;
    assert!(!accepted);

    // Two pinned witnesses can attest to multiple joins and a new leader
    // while the third voter is unreachable.
    let accepted = corroborated(&trusted, &proposed, 5, None, Instant::now(), |m| {
        let view = observed(&proposed, Some(5));
        async move {
            if m.id == 1 {
                std::future::pending().await
            } else {
                view
            }
        }
    })
    .await;
    assert!(accepted);
}

#[tokio::test]
async fn jobs_need_the_origin_and_a_majority_on_the_exact_registry() {
    let trusted = voters_for_test(3);
    let mut changed = trusted.clone();
    changed.auto = true;
    for (origin_leader, peers, expected) in [
        (Some(2), &trusted, false),
        (Some(1), &changed, false),
        (Some(1), &trusted, true),
    ] {
        let accepted = corroborated(&trusted, &trusted, 1, Some(5000), Instant::now(), |m| {
            std::future::ready(if m.id == 1 {
                observed(&trusted, origin_leader)
            } else {
                observed(peers, Some(1))
            })
        })
        .await;
        assert_eq!(accepted, expected);
    }
}

#[tokio::test]
async fn singleton_jobs_recheck_leadership_and_the_original_delivery_deadline() {
    let trusted = voters_for_test(1);
    for (leader, age, expected) in [
        (None, Duration::ZERO, false),
        (Some(1), DELIVERY, false),
        (Some(1), Duration::ZERO, true),
    ] {
        let accepted = corroborated(
            &trusted,
            &trusted,
            1,
            Some(1000),
            Instant::now() - age,
            |_| std::future::ready(observed(&trusted, leader)),
        )
        .await;
        assert_eq!(accepted, expected);
    }
}

#[tokio::test]
async fn ordinary_edits_do_not_require_quorum_but_replaced_pins_do() {
    let trusted = voters_for_test(3);
    let mut edited = trusted.clone();
    edited.auto = true;
    edited.preferred = 2;
    edited.members.get_mut(&1).unwrap().name = "new name".into();
    let mut agent = wire::identity("agent".into(), None).unwrap().me;
    agent.id = 4;
    edited.members.insert(4, agent);
    let unavailable = |_| std::future::ready(None);
    assert!(corroborated(&trusted, &edited, 2, None, Instant::now(), unavailable).await);
    edited.members.get_mut(&1).unwrap().addr = Some(([127, 0, 0, 1], 9999).into());
    assert!(!corroborated(&trusted, &edited, 2, None, Instant::now(), unavailable).await);
}

#[tokio::test]
async fn proxy_port_or_certificate_changes_require_previous_voters() {
    let addr = Some("https://hk.example.com".parse().unwrap());
    let trusted = wire::identity("voter".into(), addr.clone()).unwrap().seed;
    let id = trusted.preferred;
    let mut edited = trusted.clone();
    let unavailable = |_| std::future::ready(None);
    edited.members.get_mut(&id).unwrap().name = "renamed".into();
    assert!(corroborated(&trusted, &edited, id, None, Instant::now(), unavailable).await);
    edited.members.get_mut(&id).unwrap().addr =
        Some("https://hk.example.com:8443".parse().unwrap());
    assert!(!corroborated(&trusted, &edited, id, None, Instant::now(), unavailable).await);
    let replacement = wire::identity("voter".into(), addr).unwrap().me;
    let peer = edited.members.get_mut(&id).unwrap();
    peer.addr = replacement.addr;
    peer.cert = replacement.cert;
    assert!(!corroborated(&trusted, &edited, id, None, Instant::now(), unavailable).await);
}
