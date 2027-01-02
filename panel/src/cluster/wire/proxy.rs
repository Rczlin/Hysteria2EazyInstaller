//! A WebSocket carries only a pinned TLS session. Each exchange is one u32 BE
//! JSON length, the fixed-width hex signature, and the signed JSON bytes. The
//! TLS-authenticated response is u32 BE length + JSON. Any error ends the session.
use super::{
    Address, Endpoint, Handler, Identity, LIMIT, Lookup, Message, PATH, Peer, TIMEOUT, now,
    pinned_tls,
};
use crate::cluster::tunnel;
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
    routing::get,
};
use futures_util::FutureExt;
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use serde_json::Value;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout},
};
use tokio_rustls::{TlsAcceptor, TlsConnector, client::TlsStream};

const SIGNATURE_LEN: usize = 128;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CLIENT_IDLE: Duration = Duration::from_secs(15);
const SERVER_IDLE: Duration = Duration::from_secs(30);

impl Peer {
    // Both ends retire an agent tunnel between exchanges, even if it polls
    // continuously. Join replies never establish a reusable session.
    fn exchanges(self) -> usize {
        match self {
            Self::Join => 1,
            Self::Agent(_) => 32,
            Self::Voter(_) => usize::MAX,
        }
    }
}

struct Session {
    stream: Box<TlsStream<DuplexStream>>,
    remaining: usize,
}

struct Pool {
    addr: Address,
    cert: String,
    peer: Peer,
    connector: TlsConnector,
    slots: Semaphore,
    idle: Mutex<Vec<(Instant, Session)>>,
}

impl Pool {
    fn get(addr: &Address, cert: &str, peer: Peer) -> Result<Arc<Self>> {
        static POOLS: Mutex<VecDeque<Arc<Pool>>> = Mutex::new(VecDeque::new());
        let mut pools = POOLS.lock().unwrap();
        if let Some(pool) = pools
            .iter()
            .find(|p| p.peer == peer && p.addr == *addr && p.cert == cert)
        {
            return Ok(pool.clone());
        }
        let pool = Arc::new(Self {
            addr: addr.clone(),
            cert: cert.to_owned(),
            peer,
            connector: TlsConnector::from(Arc::new(pinned_tls(cert)?)),
            slots: Semaphore::new(8),
            idle: Mutex::default(),
        });
        if pools.len() == 64 {
            pools.pop_front();
        }
        // Release parked tunnels even if this peer is removed from the roster
        // and nothing ever checks another session out of this pool.
        let weak = Arc::downgrade(&pool);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(CLIENT_IDLE).await;
                let Some(pool) = weak.upgrade() else { break };
                pool.idle
                    .lock()
                    .unwrap()
                    .retain(|(since, _)| since.elapsed() < CLIENT_IDLE);
            }
        });
        pools.push_back(pool.clone());
        Ok(pool)
    }

    fn checkout(&self) -> Option<Session> {
        loop {
            let (since, mut session) = self.idle.lock().unwrap().pop()?;
            // Nothing may arrive between replies. EOF, an error or unsolicited
            // plaintext invalidates the tunnel before we write any request.
            if since.elapsed() < CLIENT_IDLE
                && session.stream.read(&mut [0]).now_or_never().is_none()
            {
                return Some(session);
            }
        }
    }

    fn park(&self, session: Session) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < 4 {
            idle.push((Instant::now(), session));
        }
    }
}

pub(super) async fn read_len(stream: &mut (impl AsyncRead + Unpin)) -> Result<usize> {
    let len = stream.read_u32().await? as usize;
    ensure!((1..=LIMIT).contains(&len), "无效的集群消息长度");
    Ok(len)
}

pub(super) async fn call(
    addr: &Address,
    cert: &str,
    peer: Peer,
    body: &[u8],
    signature: &str,
    connect: impl Future<Output = Result<DuplexStream>>,
) -> Result<Value> {
    let pool = Pool::get(addr, cert, peer)?;
    let _permit = pool.slots.try_acquire().context("集群节点连接繁忙")?;
    timeout(TIMEOUT, async {
        // Exclusive checkout: neither cancellation nor a partial exchange can
        // put a desynchronized stream back, and a lost reply is never retried.
        let mut session = match pool.checkout() {
            Some(session) => session,
            None => {
                let name = addr.server_name()?;
                let handshake = async {
                    Ok::<_, anyhow::Error>(pool.connector.connect(name, connect.await?).await?)
                };
                Session {
                    stream: Box::new(timeout(CONNECT_TIMEOUT, handshake).await??),
                    remaining: peer.exchanges(),
                }
            }
        };
        let stream = &mut session.stream;
        let mut header = [0; 4 + SIGNATURE_LEN];
        header[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
        header[4..].copy_from_slice(signature.as_bytes());
        stream.write_all(&header).await?;
        stream.write_all(body).await?;
        stream.flush().await?;
        let mut reply = vec![0; read_len(stream).await?];
        stream.read_exact(&mut reply).await?;
        let value = serde_json::from_slice(&reply)?;
        session.remaining -= 1;
        if session.remaining > 0 {
            pool.park(session);
        }
        Ok(value)
    })
    .await?
}

struct Lane {
    sessions: Semaphore,
    slots: Semaphore,
}

struct Server {
    tls: TlsAcceptor,
    endpoint: Endpoint,
    pending: Arc<Semaphore>,
    agents: Lane,
    voters: Lane,
}

pub(crate) fn router(me: &Identity, lookup: Lookup, handler: Handler) -> Result<Router> {
    let server = Server::new(me, lookup, handler)?;
    Ok(Router::new()
        .route(PATH, get(upgrade))
        .with_state(Arc::new(server)))
}

async fn upgrade(
    State(server): State<Arc<Server>>,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let ws = tunnel::upgrade(ws, &headers, &uri)?;
    let pending = server
        .pending
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(ws.on_upgrade(move |socket| async move {
        let _ = server.serve(tunnel::accept(socket), pending).await;
    }))
}

impl Server {
    fn new(me: &Identity, lookup: Lookup, handler: Handler) -> Result<Self> {
        let tls =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_single_cert(
                    vec![hex::decode(&me.me.cert)?.into()],
                    PrivatePkcs8KeyDer::from(hex::decode(&me.tls_key)?).into(),
                )?;
        Ok(Self {
            tls: TlsAcceptor::from(Arc::new(tls)),
            endpoint: Endpoint::new(me, lookup, handler),
            pending: Arc::new(Semaphore::new(16)),
            agents: Lane {
                sessions: Semaphore::new(224),
                slots: Semaphore::new(16),
            },
            voters: Lane {
                sessions: Semaphore::new(32),
                slots: Semaphore::new(8),
            },
        })
    }

    async fn request(
        &self,
        stream: &mut (impl AsyncRead + Unpin),
        len: usize,
    ) -> Result<(Message, Peer)> {
        let mut sig = [0; SIGNATURE_LEN];
        stream.read_exact(&mut sig).await?;
        let mut body = vec![0; len];
        stream.read_exact(&mut body).await?;
        self.endpoint
            .auth
            .verify(&body, std::str::from_utf8(&sig)?, now()?)
    }

    async fn reply(&self, stream: &mut (impl AsyncWrite + Unpin), message: Message) -> Result<()> {
        let reply = self
            .endpoint
            .reply(message)
            .await
            .map_err(|status| anyhow::anyhow!(status))?;
        stream.write_u32(reply.len() as u32).await?;
        stream.write_all(&reply).await?;
        stream.flush().await?;
        Ok(())
    }

    async fn serve(&self, socket: DuplexStream, pending: OwnedSemaphorePermit) -> Result<()> {
        let mut stream = timeout(CONNECT_TIMEOUT, self.tls.accept(socket)).await??;
        let len = timeout(CONNECT_TIMEOUT, read_len(&mut stream)).await??;
        let admission = timeout(TIMEOUT, async {
            let (message, peer) = self.request(&mut stream, len).await?;
            let lane = match peer {
                Peer::Join => {
                    // A check or rejection can also be a successful RPC. Keep
                    // it pending through the reply, then close the tunnel.
                    self.reply(&mut stream, message).await?;
                    return Ok::<_, anyhow::Error>(None);
                }
                Peer::Agent(_) => &self.agents,
                Peer::Voter(_) => &self.voters,
            };
            let _slot = lane.slots.try_acquire()?;
            drop(pending);
            self.reply(&mut stream, message).await?;
            Ok(Some((peer, lane)))
        })
        .await??;
        let Some((owner, lane)) = admission else {
            return Ok(());
        };
        // Only reuse needs a session permit. Full idle pools never prevent a
        // new member's first RPC, and agent pressure cannot displace voters.
        let Ok(_session) = lane.sessions.try_acquire() else {
            return Ok(());
        };
        for _ in 1..owner.exchanges() {
            let len = timeout(SERVER_IDLE, read_len(&mut stream)).await??;
            let _slot = lane.slots.try_acquire()?;
            timeout(TIMEOUT, async {
                let (message, peer) = self.request(&mut stream, len).await?;
                ensure!(peer == owner, "集群连接身份不匹配");
                self.reply(&mut stream, message).await
            })
            .await??;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::wire::identity;
    use serde_json::json;

    fn fixture() -> Result<(Identity, Identity, Arc<Server>)> {
        let voter = identity(
            "controller".into(),
            Some("https://peer.example.com".parse()?),
        )?;
        let mut agent = identity("agent".into(), None)?;
        agent.cluster.clone_from(&voter.cluster);
        let members = [voter.me.clone(), agent.me.clone()];
        let server = Server::new(
            &voter,
            Arc::new(move |id| members.iter().find(|m| m.id == id).cloned()),
            Arc::new(|_, op, data| {
                Box::pin(async move {
                    if op == "join" {
                        return Ok(json!({"rejected": data["confirm"] == true}));
                    }
                    Ok(data)
                })
            }),
        )?;
        Ok((voter, agent, Arc::new(server)))
    }

    fn connect(
        server: &Arc<Server>,
    ) -> Result<(DuplexStream, tokio::task::JoinHandle<Result<()>>)> {
        let (client, socket) = tokio::io::duplex(16384);
        let pending = server.pending.clone().try_acquire_owned()?;
        let server = server.clone();
        let task = tokio::spawn(async move { server.serve(socket, pending).await });
        Ok((client, task))
    }

    #[tokio::test]
    async fn join_replies_never_park_even_for_a_known_voter_key() -> Result<()> {
        let (voter, _, server) = fixture()?;
        let addr = voter.me.addr.as_ref().unwrap();
        for confirm in [false, true] {
            let data = json!({"member": voter.me, "confirm": confirm, "check": !confirm});
            let (body, sig) = Message::new(&voter, &voter.me, "join", data)?.sign(&voter)?;
            let (client, task) = connect(&server)?;
            let reply = call(addr, &voter.me.cert, Peer::Join, &body, &sig, async {
                Ok(client)
            })
            .await?;
            assert_eq!(reply["rejected"], confirm);
            timeout(Duration::from_secs(1), task).await???;
        }
        Ok(())
    }

    #[tokio::test]
    async fn continuous_polls_reuse_but_eventually_release_their_tunnel() -> Result<()> {
        let (voter, agent, server) = fixture()?;
        let addr = voter.me.addr.as_ref().unwrap();
        let peer = Peer::Agent(agent.me.id);
        let mut connections = 0;
        for n in 0..64 {
            let (body, sig) = Message::new(&agent, &voter.me, "poll", json!(n))?.sign(&agent)?;
            let reply = call(addr, &voter.me.cert, peer, &body, &sig, async {
                connections += 1;
                Ok(connect(&server)?.0)
            })
            .await?;
            assert_eq!(reply, n);
        }
        assert!((2..64).contains(&connections));
        Ok(())
    }

    #[tokio::test]
    async fn saturated_agents_cannot_exclude_a_new_poll_or_a_voter() -> Result<()> {
        let (voter, agent, server) = fixture()?;
        let addr = voter.me.addr.as_ref().unwrap();
        let cert = &voter.me.cert;
        let sessions = &server.agents.sessions;
        let _full = sessions.try_acquire_many(sessions.available_permits() as u32)?;
        let poll = || Message::new(&agent, &voter.me, "poll", json!(7))?.sign(&agent);
        // Even when there is no room to park, serve the first signed request.
        // The terminated stream must be discarded before writing the next one.
        for _ in 0..2 {
            let (client, task) = connect(&server)?;
            let (body, sig) = poll()?;
            let peer = Peer::Agent(agent.me.id);
            let reply = call(addr, cert, peer, &body, &sig, async { Ok(client) }).await?;
            assert_eq!(reply, 7);
            timeout(Duration::from_secs(1), task).await???;
        }
        let slots = &server.agents.slots;
        let busy = slots.try_acquire_many(slots.available_permits() as u32)?;
        let peer = Peer::Voter(voter.me.id);
        for op in ["view", "raft"] {
            let (body, sig) = Message::new(&voter, &voter.me, op, json!(op))?.sign(&voter)?;
            let result = call(addr, cert, peer, &body, &sig, async {
                ensure!(op == "view", "voter could not keep its tunnel");
                Ok(connect(&server)?.0)
            })
            .await?;
            assert_eq!(result, op);
        }
        drop(busy);
        // A valid signature for a different member cannot borrow the voter lane.
        let (body, sig) = poll()?;
        assert!(
            call(addr, cert, peer, &body, &sig, async {
                panic!("expected an existing voter tunnel")
            })
            .await
            .is_err()
        );
        Ok(())
    }
}
