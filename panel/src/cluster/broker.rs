//! An agent polls only voters. Jobs travel once, in the reply to a live poll;
//! the next poll accounts for each dispatched job as running or completed.
//! A lost reply, cancelled browser request or change of leader never requeues it.

use super::{Identity, Member, Registry, dir, random_id, valid_member, wire};
use crate::{ApiError, invalid, node_allowed, node_request, traffic::Traffic};
use anyhow::{Result, ensure};
use axum::http::StatusCode;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::ErrorKind,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::{
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout, timeout_at},
};

#[cfg(test)]
mod tests;

const POLL: Duration = Duration::from_secs(1);
const DELIVERY: Duration = Duration::from_secs(5);
const CONFIRM: Duration = Duration::from_secs(2);
const OFFLINE: Duration = Duration::from_secs(10);
const STALE: Duration = Duration::from_secs(12);
const MAX_RUNNING: usize = 8;
const MAX_PENDING: usize = 16;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    status: Value,
    traffic: Value,
}

#[derive(Serialize, Deserialize)]
struct Completion {
    id: u64,
    value: Value,
    error: Option<u16>,
}

#[derive(Serialize, Deserialize)]
struct Poll {
    active: Vec<u64>,
    free: bool,
    result: Option<Completion>,
    snapshot: Option<Snapshot>,
}

#[derive(Serialize, Deserialize)]
struct Job {
    id: u64,
    op: String,
    data: Value,
    remaining_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct Dispatch {
    job: Option<Job>,
}

#[derive(Deserialize)]
struct Response {
    registry: Registry,
    leader: Option<u64>,
    reply: Option<Dispatch>,
}

struct Pending {
    id: u64,
    job: Option<Job>,
    mutation: bool,
    deliver_by: Instant,
    result: oneshot::Sender<Completion>,
}

struct Peer {
    seen: Instant,
    last_seen: i64,
    sample: Option<(Instant, Snapshot)>,
    pending: VecDeque<Pending>,
}

struct Discovery {
    registry: Arc<Registry>,
    leader: Option<u64>,
    seen: Instant,
}

#[derive(Clone, Default)]
pub struct Broker {
    peers: Arc<Mutex<HashMap<u64, Peer>>>,
    discovery: Arc<Mutex<Option<Discovery>>>,
}

// Drop queued credentials promptly even when the HTTP future is cancelled.
struct Waiting<'a> {
    broker: &'a Broker,
    node: u64,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(peer) = self.broker.peers.lock().unwrap().get_mut(&self.node) {
            peer.pending.retain(|p| p.id != self.id);
        }
    }
}

fn offline() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "节点连接已中断，请刷新后确认操作结果",
    )
}

fn timed_out() -> ApiError {
    ApiError(
        StatusCode::GATEWAY_TIMEOUT,
        "节点请求超时，请刷新后确认操作结果",
    )
}

fn budget(op: &str, data: &Value) -> Duration {
    Duration::from_secs(match op {
        "install" | "service" => 395,
        "share" => 48,
        _ if data.is_null() => 14,
        _ => 175,
    })
}

fn mutates(op: &str, data: &Value) -> bool {
    !data.is_null() && matches!(op, "config" | "install" | "service" | "device" | "source")
}

impl Broker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn agent_view(&self) -> Option<(Registry, Option<u64>)> {
        let discovery = self.discovery.lock().unwrap();
        let d = discovery.as_ref()?;
        Some((
            (*d.registry).clone(),
            d.leader.filter(|_| d.seen.elapsed() < OFFLINE),
        ))
    }

    pub fn revoke(&self, id: u64) {
        self.peers.lock().unwrap().remove(&id);
    }

    pub fn clear(&self) {
        self.peers.lock().unwrap().clear();
    }

    pub fn summary(&self, id: u64) -> Value {
        let peers = self.peers.lock().unwrap();
        let peer = peers.get(&id);
        let connected = peer.is_some_and(|p| p.seen.elapsed() < OFFLINE);
        let sample = peer.and_then(|p| p.sample.as_ref());
        let mut summary = json!({
            "connected":connected, "lastSeen":peer.map(|p| p.last_seen),
            "status":sample.map(|(_, s)| &s.status),
            "traffic":sample.map(|(_, s)| &s.traffic),
        });
        if let Some((expires, _)) = sample
            && (!connected || Instant::now() >= *expires)
        {
            summary["traffic"]["available"] = Value::Bool(false);
        }
        summary
    }

    pub async fn request(&self, id: u64, op: &str, data: Value) -> Result<Value, ApiError> {
        if !node_allowed(op, &data) {
            return Err(invalid("未知节点操作或请求格式错误"));
        }
        let now = Instant::now();
        let deadline = now + budget(op, &data);
        let mutation = mutates(op, &data);
        let mut wake = now + DELIVERY;
        let job_id = random_id();
        let (tx, mut rx) = oneshot::channel();
        {
            let mut peers = self.peers.lock().unwrap();
            let peer = peers
                .get_mut(&id)
                .filter(|p| p.seen.elapsed() < OFFLINE)
                .ok_or_else(offline)?;
            if peer.pending.len() >= MAX_PENDING
                || (mutation && peer.pending.iter().any(|p| p.mutation))
            {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "节点繁忙，请稍后再试",
                ));
            }
            peer.pending.push_back(Pending {
                id: job_id,
                mutation,
                job: Some(Job {
                    id: job_id,
                    op: op.into(),
                    data,
                    remaining_ms: 0,
                }),
                deliver_by: wake,
                result: tx,
            });
        }
        let _waiting = Waiting {
            broker: self,
            node: id,
            id: job_id,
        };
        loop {
            if let Ok(result) = timeout_at(wake.into(), &mut rx).await {
                let result = result.map_err(|_| offline())?;
                // Never reflect an agent's text or authentication status to the browser.
                return match result.error {
                    None => Ok(result.value),
                    Some(400) => Err(invalid("节点拒绝了操作，请检查参数和节点状态")),
                    Some(504) => Err(timed_out()),
                    Some(_) => Err(ApiError(
                        StatusCode::BAD_GATEWAY,
                        "节点操作失败，请检查节点服务日志",
                    )),
                };
            }
            let peers = self.peers.lock().unwrap();
            let peer = peers
                .get(&id)
                .filter(|p| p.seen.elapsed() < OFFLINE)
                .ok_or_else(offline)?;
            if Instant::now() >= deadline
                || peer
                    .pending
                    .iter()
                    .any(|p| p.id == job_id && p.job.is_some())
            {
                return Err(timed_out());
            }
            wake = deadline.min(peer.seen + OFFLINE);
        }
    }

    pub async fn poll(&self, id: u64, data: Value) -> Result<Value> {
        let Poll {
            active,
            free,
            result,
            snapshot,
        } = serde_json::from_value(data)?;
        ensure!(active.len() <= MAX_RUNNING, "too many active jobs");
        if let Some(s) = &snapshot {
            ensure!(s.status.is_object() || s.status.is_null(), "invalid status");
            ensure!(s.traffic["now"].is_i64(), "invalid traffic sample");
        }
        let mut peers = self.peers.lock().unwrap();
        let now = Instant::now();
        let peer = peers.entry(id).or_insert_with(|| Peer {
            seen: now,
            last_seen: 0,
            sample: None,
            pending: VecDeque::new(),
        });
        if now.duration_since(peer.seen) >= OFFLINE {
            peer.pending.clear();
            // Keep last totals, but don't carry a wall-clock ordering fence
            // across a disconnect, even if the first heartbeat has no sample.
            if let Some((expires, _)) = &mut peer.sample {
                *expires = now;
            }
        }
        peer.seen = now;
        peer.last_seen = Utc::now().timestamp();
        if let Some(s) = snapshot
            && peer.sample.as_ref().is_none_or(|(expires, prev)| {
                now >= *expires || s.traffic["now"].as_i64() > prev.traffic["now"].as_i64()
            })
        {
            peer.sample = Some((now + STALE, s));
        }
        if let Some(result) = result
            && let Some(pos) = peer
                .pending
                .iter()
                .position(|p| p.id == result.id && p.job.is_none())
        {
            let _ = peer.pending.remove(pos).unwrap().result.send(result);
        }
        peer.pending.retain(|p| {
            !p.result.is_closed()
                && if p.job.is_some() {
                    now < p.deliver_by
                } else {
                    active.contains(&p.id)
                }
        });
        let mut job = None;
        if free
            && active.len() < MAX_RUNNING
            && let Some(next) = peer.pending.iter_mut().find(|p| p.job.is_some())
        {
            job = next.job.take().map(|mut job| {
                job.remaining_ms = (next.deliver_by - now).as_millis() as u64;
                job
            });
        }
        drop(peers);
        Ok(serde_json::to_value(Dispatch { job })?)
    }
}

fn matches_member(registry: &Registry, member: &Member) -> bool {
    registry.members.get(&member.id).is_some_and(|m| {
        m.id == member.id && m.key == member.key && m.cert == member.cert && m.addr == member.addr
    })
}

fn same_registry(a: &Registry, b: &Registry) -> bool {
    a.auto == b.auto && a.preferred == b.preferred && a.members == b.members
}

fn voters(registry: &Registry) -> impl Iterator<Item = &Member> {
    registry.members.values().filter(|m| m.addr.is_some())
}

async fn pinned_view(me: Arc<Identity>, voter: Member) -> Option<Response> {
    let raw = wire::call(&me, &voter, "view", json!({})).await.ok()?;
    serde_json::from_value(raw).ok()
}

// Only the previous pins can attest to a new roster. A newly elected voter
// may not be known yet; it must be admitted before we can poll it for a job.
async fn corroborated<F>(
    trusted: &Registry,
    proposed: &Registry,
    controller: u64,
    remaining_ms: Option<u64>,
    started: Instant,
    query: impl Fn(Member) -> F,
) -> bool
where
    F: Future<Output = Option<Response>> + Send + 'static,
{
    if remaining_ms.is_none()
        && voters(trusted).count() == voters(proposed).count()
        && voters(trusted).all(|m| matches_member(proposed, m))
    {
        return true;
    }
    let delivery = remaining_ms
        .map_or(DELIVERY, Duration::from_millis)
        .min(DELIVERY);
    let deadline = (started + delivery).min(Instant::now() + CONFIRM);
    if Instant::now() >= deadline {
        return false;
    }
    let mut calls = JoinSet::new();
    let mut controller_ok = remaining_ms.is_none();
    for voter in voters(trusted) {
        let id = voter.id;
        if id == controller {
            controller_ok = false;
        }
        let view = query(voter.clone());
        calls.spawn(async move { (id, view.await) });
    }
    let majority = calls.len() / 2 + 1;
    let mut votes = 0;
    while !calls.is_empty() && votes + calls.len() >= majority {
        let Ok(Some(Ok((id, view)))) = timeout_at(deadline.into(), calls.join_next()).await else {
            return false;
        };
        let agrees = view
            .is_some_and(|v| v.leader == Some(controller) && same_registry(&v.registry, proposed));
        if id == controller {
            if !agrees {
                return false;
            }
            controller_ok = true;
        }
        if agrees {
            votes += 1;
            if votes >= majority && controller_ok {
                return Instant::now() < deadline;
            }
        }
    }
    false
}

fn valid_registry(registry: &Registry, me: &Member) -> bool {
    matches_member(registry, me)
        && registry.unique_proxy_origins()
        && registry.members.values().any(|m| m.addr.is_some())
        && registry
            .members
            .iter()
            .all(|(&id, m)| id == m.id && valid_member(m))
}

fn load_peers(root: &Path, me: &Identity) -> Result<Registry> {
    let registry = match fs::File::open(root.join("peers.json")) {
        Ok(file) => serde_json::from_reader(file)?,
        Err(e) if e.kind() == ErrorKind::NotFound => me.seed.clone(),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        valid_registry(&registry, &me.me),
        "invalid discovery registry"
    );
    Ok(registry)
}

fn save_peers(root: &Path, registry: &Registry) -> Result<()> {
    let mut file = NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut file, registry)?;
    file.as_file().sync_all()?;
    file.persist(root.join("peers.json"))?;
    fs::File::open(root)?.sync_all()?;
    Ok(())
}

type View = Arc<dyn Fn() -> (Registry, Option<u64>) + Send + Sync>;

struct Running {
    origin: u64,
    key: String,
    mutation: bool,
    id: u64,
    task: JoinHandle<Completion>,
}

impl Running {
    fn belongs_to(&self, target: &Member) -> bool {
        self.origin == target.id && self.key == target.key
    }
}

async fn execute(traffic: Traffic, job: Job) -> Completion {
    let duration = budget(&job.op, &job.data);
    let result = timeout(duration, node_request(&traffic, &job.op, job.data)).await;
    let (value, error) = match result {
        Ok(Ok(value)) => (value, None),
        Ok(Err(e)) => (Value::Null, Some(e.0.as_u16())),
        Err(_) => (Value::Null, Some(504)),
    };
    Completion {
        id: job.id,
        value,
        error,
    }
}

// Status may wait on a helper lock. Keep both that and long operations off
// the heartbeat path; history and chart data are fetched on demand only.
struct Sampler {
    next: Instant,
    status: Option<JoinHandle<Value>>,
}

impl Sampler {
    async fn take(&mut self, traffic: &Traffic) -> Option<Snapshot> {
        let now = Instant::now();
        if self.status.is_none() && now >= self.next {
            self.next = now + Duration::from_secs(5);
            let traffic = traffic.clone();
            self.status = Some(tokio::spawn(async move {
                timeout(
                    Duration::from_secs(4),
                    node_request(&traffic, "status", Value::Null),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(Value::Null)
            }));
        }
        if !self.status.as_ref()?.is_finished() {
            return None;
        }
        let status = self.status.take()?.await.unwrap_or(Value::Null);
        let mut traffic = traffic.snapshot();
        traffic["live"] = json!([]);
        traffic["days"] = json!([]);
        Some(Snapshot { status, traffic })
    }
}

pub fn start(me: Identity, traffic: Traffic, view: View, broker: Broker) {
    tokio::spawn(async move {
        let me = Arc::new(me);
        let outbound = me.me.addr.is_none();
        let mut registry = if outbound {
            let Ok(cached) = load_peers(&dir(), &me) else {
                eprintln!("节点发现缓存无效，请检查集群目录中的 peers.json");
                return;
            };
            Arc::new(cached)
        } else {
            Arc::new(Registry::default())
        };
        let mut leader = None;
        let mut hint = None;
        let mut tried = HashSet::new();
        let mut running: Vec<Running> = Vec::new();
        let mut recent = VecDeque::new();
        let mut sampler = Sampler {
            next: Instant::now(),
            status: None,
        };
        let mut delay = Duration::ZERO;
        let mut dirty = outbound && !dir().join("peers.json").exists();
        if outbound {
            *broker.discovery.lock().unwrap() = Some(Discovery {
                registry: registry.clone(),
                leader: None,
                seen: Instant::now(),
            });
        }
        loop {
            if !delay.is_zero() {
                sleep(delay).await;
            }
            delay = POLL;
            if !outbound {
                let (current, elected) = view();
                registry = Arc::new(current);
                leader = elected;
                if leader == Some(me.me.id) || !matches_member(&registry, &me.me) {
                    running.retain(|r| !r.task.is_finished());
                    tried.clear();
                    hint = None;
                    continue;
                }
            }
            let eligible =
                |m: &&Member| m.addr.is_some() && m.id != me.me.id && !tried.contains(&m.id);
            // A hint selects an existing pin, never an address from a reply.
            let Some(target) = hint
                .take()
                .and_then(|id| registry.members.get(&id))
                .filter(eligible)
                .or_else(|| {
                    leader
                        .and_then(|id| registry.members.get(&id))
                        .filter(eligible)
                })
                .or_else(|| registry.members.values().find(eligible))
            else {
                tried.clear();
                continue;
            };
            let origin = target.id;
            tried.insert(origin);
            // Results may include credentials: bind them to the requesting voter.
            let result = if let Some(index) = running
                .iter()
                .position(|r| r.belongs_to(target) && r.task.is_finished())
            {
                running.swap_remove(index).task.await.ok()
            } else {
                None
            };
            let poll = Poll {
                active: running
                    .iter()
                    .filter(|r| r.belongs_to(target))
                    .map(|r| r.id)
                    .collect(),
                free: running.len() < MAX_RUNNING,
                result,
                snapshot: sampler.take(&traffic).await,
            };
            let Ok(payload) = serde_json::to_value(poll) else {
                continue;
            };
            let started = Instant::now();
            let Ok(Ok(raw)) = timeout(DELIVERY, wire::call(&me, target, "poll", payload)).await
            else {
                continue;
            };
            let Ok(response) = serde_json::from_value::<Response>(raw) else {
                continue;
            };
            let Some(controller) = response.leader else {
                continue;
            };
            let next = response.registry;
            let changed = !same_registry(&registry, &next);
            if !matches_member(&next, target)
                || (changed && !valid_registry(&next, &me.me))
                || !next
                    .members
                    .get(&controller)
                    .is_some_and(|m| m.addr.is_some())
            {
                continue;
            }
            let job = if controller == origin {
                let Some(dispatch) = response.reply else {
                    continue;
                };
                dispatch.job
            } else {
                if !outbound
                    || registry
                        .members
                        .get(&controller)
                        .is_some_and(|m| matches_member(&next, m))
                {
                    hint = Some(controller);
                    continue;
                }
                // Don't accept a dispatch on behalf of another controller.
                None
            };
            if outbound {
                if (changed || job.is_some())
                    && !corroborated(
                        &registry,
                        &next,
                        controller,
                        job.as_ref().map(|j| j.remaining_ms),
                        started,
                        |voter| pinned_view(me.clone(), voter),
                    )
                    .await
                {
                    continue;
                }
            } else {
                let (current, elected) = view();
                if elected != Some(origin)
                    || !matches_member(&current, target)
                    || !matches_member(&current, &me.me)
                {
                    continue;
                }
            }
            tried.clear();
            running.retain(|r| r.belongs_to(target) || !r.task.is_finished());
            if controller != origin {
                delay = Duration::ZERO;
            } else if let Some(job) = job
                && running.len() < MAX_RUNNING
                && !recent.contains(&(origin, job.id))
                && !running
                    .iter()
                    .any(|r| r.belongs_to(target) && r.id == job.id)
                && started.elapsed() < Duration::from_millis(job.remaining_ms).min(DELIVERY)
                && node_allowed(&job.op, &job.data)
                && !(mutates(&job.op, &job.data)
                    && running.iter().any(|r| r.mutation && !r.task.is_finished()))
            {
                // A completion leaves `running` before the next reply arrives.
                // Retain dispatch IDs across that handoff and leader changes.
                if recent.len() == MAX_PENDING {
                    recent.pop_front();
                }
                recent.push_back((origin, job.id));
                running.push(Running {
                    origin,
                    key: target.key.clone(),
                    mutation: mutates(&job.op, &job.data),
                    id: job.id,
                    task: tokio::spawn(execute(traffic.clone(), job)),
                });
                delay = Duration::ZERO;
            } else if running
                .iter()
                .any(|r| r.belongs_to(target) && r.task.is_finished())
            {
                // Drain concurrently completed reads without adding a polling
                // interval per result or combining several large responses.
                delay = Duration::ZERO;
            }
            if outbound {
                if changed {
                    registry = Arc::new(next);
                    dirty = true;
                }
                leader = Some(controller);
                *broker.discovery.lock().unwrap() = Some(Discovery {
                    registry: registry.clone(),
                    leader,
                    seen: Instant::now(),
                });
            }
            if dirty {
                let latest = registry.clone();
                dirty = !matches!(
                    tokio::task::spawn_blocking(move || save_peers(&dir(), &latest)).await,
                    Ok(Ok(()))
                );
                if dirty {
                    eprintln!("无法保存节点发现缓存 peers.json");
                }
            }
        }
    });
}
