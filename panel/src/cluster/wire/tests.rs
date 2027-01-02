use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn peers() -> Result<(Identity, Identity)> {
    let voter = identity("controller".into(), Some("127.0.0.1:9443".parse()?))?;
    let mut agent = identity("agent".into(), None)?;
    agent.cluster.clone_from(&voter.cluster);
    Ok((voter, agent))
}

#[test]
fn modified_or_misdirected_requests_cannot_consume_or_reuse_a_nonce() -> Result<()> {
    let (voter, agent) = peers()?;
    let member = agent.me.clone();
    let auth = Auth::new(
        &voter,
        Arc::new(move |id| (id == member.id).then(|| member.clone())),
    );
    let mut message = Message::new(&agent, &voter.me, "poll", json!({"counter": 1}))?;
    let now = message.time;
    let (body, signature) = message.sign(&agent)?;
    message.data["counter"] = json!(2);
    let (changed, _) = message.sign(&agent)?;
    assert!(auth.verify(&changed, &signature, now).is_err());
    message.to = agent.me.id;
    let (wrong_target, sig) = message.sign(&agent)?;
    assert!(auth.verify(&wrong_target, &sig, now).is_err());
    message.to = voter.me.id;
    message.cluster.push('0');
    let (other_cluster, sig) = message.sign(&agent)?;
    assert!(auth.verify(&other_cluster, &sig, now).is_err());
    assert!(auth.verify(&body, &signature, now - 300).is_err());
    assert_eq!(auth.verify(&body, &signature, now)?.data["counter"], 1);
    assert!(auth.verify(&body, &signature, now).is_err());
    assert!(auth.verify(&body, &signature, now + 300).is_err());
    Ok(())
}

#[test]
fn joining_requires_possession_of_the_advertised_key_and_does_not_grant_raft_access() -> Result<()>
{
    let (voter, agent) = peers()?;
    let unknown = Auth::new(&voter, Arc::new(|_| None));
    let mut message = Message::new(&agent, &voter.me, "join", json!({"member": agent.me}))?;
    let (join, signature) = message.sign(&agent)?;
    message.data["member"]["key"] = json!(voter.me.key);
    let (body, sig) = message.sign(&agent)?;
    assert!(unknown.verify(&body, &sig, message.time).is_err());
    assert_eq!(
        unknown.verify(&join, &signature, message.time)?.from,
        agent.me.id
    );
    let member = agent.me.clone();
    let known = Auth::new(&voter, Arc::new(move |_| Some(member.clone())));
    for op in ["poll", "view"] {
        let request = Message::new(&agent, &voter.me, op, Value::Null)?;
        let (body, sig) = request.sign(&agent)?;
        assert!(unknown.verify(&body, &sig, request.time).is_err());
        let (_, forged) = request.sign(&voter)?;
        assert!(known.verify(&body, &forged, request.time).is_err());
        assert_eq!(known.verify(&body, &sig, request.time)?.from, agent.me.id);
        assert!(known.verify(&body, &sig, request.time).is_err());
    }
    let mut request = Message::new(&agent, &voter.me, "raft", Value::Null)?;
    let (body, sig) = request.sign(&agent)?;
    assert!(known.verify(&body, &sig, request.time).is_err());
    request.op = "login".into();
    let (body, sig) = request.sign(&agent)?;
    assert!(known.verify(&body, &sig, request.time).is_err());
    Ok(())
}

#[test]
fn saturated_polls_leave_capacity_for_other_members_and_raft() -> Result<()> {
    let (voter, agent) = peers()?;
    let mut poll = Message::new(&agent, &voter.me, "poll", Value::Null)?;
    poll.time = 100;
    poll.nonce = [1; 16];
    let mut view = Message::new(&agent, &voter.me, "view", Value::Null)?;
    view.time = 101;
    view.nonce = [2; 16];
    let mut replay = Replay::default();
    assert!(replay.accept(&poll, 100, 1));
    assert!(!replay.accept(&view, 101, 1));
    view.from = voter.me.id;
    assert!(replay.accept(&view, 101, 1));
    let mut raft = Message::new(&voter, &voter.me, "raft", Value::Null)?;
    raft.time = 101;
    raft.nonce = view.nonce;
    assert!(!replay.accept(&raft, 101, 1));
    raft.nonce = [3; 16];
    assert!(replay.accept(&raft, 101, 1));
    assert!(!replay.accept(&poll, 101, 2));
    view.from = agent.me.id;
    assert!(replay.accept(&view, 131, 1));
    assert!(!replay.accept(&raft, 131, 2));
    Ok(())
}

#[test]
fn replay_capacity_never_evicts_live_nonces_even_with_clock_skew() -> Result<()> {
    let (voter, agent) = peers()?;
    let mut first = Message::new(&agent, &voter.me, "poll", Value::Null)?;
    first.time = 100;
    first.nonce = [1; 16];
    let mut second = Message::new(&agent, &voter.me, "poll", Value::Null)?;
    second.time = 130;
    second.nonce = [2; 16];
    let mut replay = Replay::default();
    assert!(replay.accept(&first, 70, 1));
    assert!(!replay.accept(&second, 130, 1));
    assert!(!replay.accept(&first, 130, 1));
    assert!(replay.accept(&second, 131, 1));
    assert!(!replay.accept(&first, 100, 2));
    Ok(())
}

#[tokio::test]
async fn tls_rejects_a_different_leaf_even_with_the_same_ip_and_private_key() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (mut voter, agent) = peers()?;
    voter.me.addr = Some(listener.local_addr()?);
    let member = agent.me.clone();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let handler: Handler = Arc::new(move |id, op, data| {
        count.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move { Ok(json!([id, op, data])) })
    });
    start(
        listener,
        &voter,
        Arc::new(move |_| Some(member.clone())),
        handler,
    )
    .await?;
    let data = json!({"value": "test"});
    assert_eq!(
        call(&agent, &voter.me, "poll", data.clone()).await?,
        json!([agent.me.id, "poll", data])
    );
    let key = rcgen::KeyPair::try_from(hex::decode(&voter.tls_key)?.as_slice())?;
    let mut params = rcgen::CertificateParams::new(vec!["127.0.0.1".into()])?;
    params.serial_number = Some(1234u64.into());
    let mut different = voter.me.clone();
    different.cert = hex::encode(params.self_signed(&key)?.der());
    assert!(call(&agent, &different, "poll", data).await.is_err());
    assert_eq!(hits.load(Ordering::Relaxed), 1);
    Ok(())
}

#[tokio::test]
async fn exact_certificate_still_requires_the_advertised_ip_san() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut voter = identity("controller".into(), Some("192.0.2.1:9443".parse()?))?;
    voter.me.addr = Some(listener.local_addr()?);
    let member = voter.me.clone();
    start(
        listener,
        &voter,
        Arc::new(move |_| Some(member.clone())),
        Arc::new(|_, _, _| Box::pin(async { Ok(Value::Null) })),
    )
    .await?;
    assert!(call(&voter, &voter.me, "raft", Value::Null).await.is_err());
    Ok(())
}

#[tokio::test]
async fn response_limit_is_enforced_on_actual_bytes() -> Result<()> {
    for (size, allowed) in [(4 * 1024 * 1024, true), (4 * 1024 * 1024 + 1, false)] {
        let body = format!("\"{}\"", "a".repeat(size - 2));
        let response = axum::http::Response::new(reqwest::Body::from(body));
        let result = read_response(response.into()).await;
        assert_eq!(result.is_ok(), allowed);
        if allowed {
            assert_eq!(result?.as_str().unwrap().len(), size - 2);
        }
    }
    Ok(())
}
