use super::{Address, Identity, Member, Registry, random_id, token, valid_member};
use anyhow::{Context, Result, anyhow, bail, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use axum_server::tls_rustls::RustlsConfig;
use reqwest::Client;
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    net::Ipv4Addr,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

mod proxy;
pub(crate) use proxy::router;

#[cfg(test)]
mod tests;

const LIMIT: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
const SKEW: u64 = 30;
const SIGNATURE: &str = "x-hy2-signature";
const PATH: &str = "/cluster/v1";

pub type Handler = Arc<
    dyn Fn(u64, String, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync,
>;
type Lookup = Arc<dyn Fn(u64) -> Option<Member> + Send + Sync>;

pub fn identity(name: String, addr: Option<Address>) -> Result<Identity> {
    let san = match &addr {
        Some(addr) => addr.server_name()?.to_str().into_owned(),
        None => Ipv4Addr::LOCALHOST.to_string(),
    };
    let tls = rcgen::generate_simple_self_signed(vec![san])?;
    let signing_key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow!("无法生成集群签名密钥"))?;
    let key = signing_pair(signing_key.as_ref())?;
    let me = Member {
        id: random_id(),
        name,
        group: String::new(),
        addr,
        cert: hex::encode(tls.cert.der()),
        key: hex::encode(key.public_key().as_ref()),
    };
    ensure!(valid_member(&me), "无效的集群节点名称或地址");
    let seed = Registry {
        members: [(me.id, me.clone())].into(),
        auto: false,
        preferred: me.id,
    };
    Ok(Identity {
        me,
        tls_key: hex::encode(tls.key_pair.serialized_der()),
        signing_key: hex::encode(signing_key.as_ref()),
        seed,
        cluster: token(),
    })
}

fn signing_pair(der: &[u8]) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(der).map_err(|_| anyhow!("无效的集群签名密钥"))
}

// A trust anchor alone also trusts certificates issued by that key. Require the
// exact enrolled leaf before sending the request, in addition to all WebPKI checks.
#[derive(Debug)]
struct Pinned {
    leaf: CertificateDer<'static>,
    webpki: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if leaf != &self.leaf {
            return Err(TlsError::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        self.webpki
            .verify_server_cert(leaf, intermediates, name, ocsp, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.webpki.verify_tls12_signature(message, cert, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.webpki.verify_tls13_signature(message, cert, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.webpki.supported_verify_schemes()
    }
}

fn pinned_tls(cert: &str) -> Result<ClientConfig> {
    let leaf = CertificateDer::from(hex::decode(cert)?);
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(leaf.as_ref()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Pinned {
        leaf,
        webpki: WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
            .build()?,
    };
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

fn client(cert: &str) -> Result<Client> {
    // Reuse connections for heartbeats. A replacement pin gets a separate pool.
    static POOLS: Mutex<VecDeque<(String, Client)>> = Mutex::new(VecDeque::new());
    let mut pools = POOLS.lock().unwrap();
    if let Some((_, client)) = pools.iter().find(|(pin, _)| pin == cert) {
        return Ok(client.clone());
    }
    let client = Client::builder()
        .use_preconfigured_tls(pinned_tls(cert)?)
        .https_only(true)
        .http1_only()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(2))
        .timeout(TIMEOUT)
        .pool_max_idle_per_host(4)
        .build()?;
    if pools.len() == 64 {
        pools.pop_front();
    }
    pools.push_back((cert.to_owned(), client.clone()));
    Ok(client)
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    cluster: String,
    from: u64,
    to: u64,
    time: u64,
    nonce: [u8; 16],
    op: String,
    data: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Peer {
    Join,
    Agent(u64),
    Voter(u64),
}

impl Peer {
    fn for_request(member: &Member, op: &str) -> Self {
        if op == "join" {
            Self::Join
        } else if member.addr.is_some() {
            Self::Voter(member.id)
        } else {
            Self::Agent(member.id)
        }
    }
}

impl Message {
    fn new(me: &Identity, target: &Member, op: &str, data: Value) -> Result<Self> {
        ensure!(
            matches!(op, "join" | "poll" | "view" | "raft"),
            "未知集群请求"
        );
        Ok(Self {
            cluster: me.cluster.clone(),
            from: me.me.id,
            to: target.id,
            time: now()?,
            nonce: rand::random(),
            op: op.into(),
            data,
        })
    }

    fn sign(&self, me: &Identity) -> Result<(Vec<u8>, String)> {
        let body = serde_json::to_vec(self)?;
        ensure!(body.len() <= LIMIT, "集群请求过大");
        let pair = signing_pair(&hex::decode(&me.signing_key)?)?;
        let signature = hex::encode(pair.sign(&body).as_ref());
        Ok((body, signature))
    }
}

pub async fn call(me: &Identity, target: &Member, op: &str, data: Value) -> Result<Value> {
    let addr = target.addr.as_ref().context("目标节点不是候选节点")?;
    let (body, signature) = Message::new(me, target, op, data)?.sign(me)?;
    if let Address::Proxy(origin) = addr {
        return proxy::call(
            addr,
            &target.cert,
            Peer::for_request(&me.me, op),
            &body,
            &signature,
            super::tunnel::connect(origin),
        )
        .await;
    }
    let response = client(&target.cert)?
        .post(format!("https://{addr}{PATH}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(SIGNATURE, signature)
        .body(body)
        .send()
        .await
        .map_err(|error| error.without_url())?;
    read_response(response).await
}

async fn read_response(response: reqwest::Response) -> Result<Value> {
    ensure!(
        response.status() == StatusCode::OK,
        "集群请求失败 ({})",
        response.status()
    );
    // Limit the stream, including chunked replies without a Content-Length.
    let body = Body::new(reqwest::Body::from(response));
    Ok(serde_json::from_slice(&to_bytes(body, LIMIT).await?)?)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Budget {
    Join,
    Raft,
    Member(u64),
}

#[derive(Default)]
struct Replay {
    latest: u64,
    seen: HashMap<(u64, [u8; 16]), (u64, Budget)>,
    counts: HashMap<Budget, usize>,
}

impl Replay {
    fn accept(&mut self, message: &Message, now: u64, limit: usize) -> bool {
        if self.latest < now {
            self.latest = now;
            let oldest = now.saturating_sub(SKEW);
            self.seen.retain(|_, (time, budget)| {
                if *time >= oldest {
                    return true;
                }
                let count = self.counts.get_mut(budget).unwrap();
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(budget);
                }
                false
            });
        }
        if message.time < self.latest.saturating_sub(SKEW) {
            return false;
        }
        // Share nonce history across member operations, but never charge polls
        // or views against consensus traffic or another member's allowance.
        let budget = match message.op.as_str() {
            "join" => Budget::Join,
            "raft" => Budget::Raft,
            _ => Budget::Member(message.from),
        };
        let key = (message.from, message.nonce);
        let std::collections::hash_map::Entry::Vacant(entry) = self.seen.entry(key) else {
            return false;
        };
        let count = self.counts.entry(budget).or_default();
        if *count >= limit {
            return false;
        }
        *count += 1;
        entry.insert((message.time, budget));
        true
    }
}

struct Auth {
    cluster: String,
    id: u64,
    lookup: Lookup,
    joins: Mutex<Replay>,
    members: Mutex<Replay>,
}

impl Auth {
    fn new(me: &Identity, lookup: Lookup) -> Self {
        Self {
            cluster: me.cluster.clone(),
            id: me.me.id,
            lookup,
            joins: Mutex::default(),
            members: Mutex::default(),
        }
    }

    fn verify(&self, body: &[u8], signature: &str, now: u64) -> Result<(Message, Peer)> {
        let mut sig = [0; 64];
        hex::decode_to_slice(signature, &mut sig)?;
        let message: Message = serde_json::from_slice(body)?;
        ensure!(
            message.cluster == self.cluster && message.to == self.id,
            "集群目标不匹配"
        );
        ensure!(message.time.abs_diff(now) <= SKEW, "集群请求时间无效");
        // A join proves possession of the proposed key, not membership. Its
        // invitation is checked by the handler; keep its replay budget separate.
        let (member, replay, limit) = match message.op.as_str() {
            "join" => (
                Member::deserialize(&message.data["member"])?,
                &self.joins,
                1024,
            ),
            "raft" | "poll" | "view" => {
                let member = (self.lookup)(message.from).context("未知集群节点")?;
                ensure!(message.op != "raft" || member.addr.is_some(), "非候选节点");
                let limit = if message.op == "raft" { 65536 } else { 1024 };
                (member, &self.members, limit)
            }
            _ => bail!("未知集群请求"),
        };
        ensure!(member.id == message.from, "集群节点身份不匹配");
        let mut key = [0; 32];
        hex::decode_to_slice(&member.key, &mut key)?;
        UnparsedPublicKey::new(&ED25519, key)
            .verify(body, &sig)
            .map_err(|_| anyhow!("集群签名无效"))?;
        ensure!(
            replay.lock().unwrap().accept(&message, now, limit),
            "拒绝重复集群请求"
        );
        let peer = Peer::for_request(&member, &message.op);
        Ok((message, peer))
    }
}

struct Endpoint {
    auth: Auth,
    handler: Handler,
    slots: Semaphore,
}

impl Endpoint {
    fn new(me: &Identity, lookup: Lookup, handler: Handler) -> Self {
        Self {
            auth: Auth::new(me, lookup),
            handler,
            slots: Semaphore::new(16),
        }
    }

    async fn reply(&self, message: Message) -> Result<Vec<u8>, StatusCode> {
        let reply = (self.handler)(message.from, message.op, message.data)
            .await
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        let bytes = serde_json::to_vec(&reply).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if bytes.len() > LIMIT {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        Ok(bytes)
    }
}

async fn receive(
    State(endpoint): State<Arc<Endpoint>>,
    request: Request,
) -> Result<Response, StatusCode> {
    let (parts, body) = request.into_parts();
    let signature = parts
        .headers
        .get(SIGNATURE)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (message, _) = {
        let _permit = endpoint
            .slots
            .try_acquire()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let bytes = timeout(TIMEOUT, to_bytes(body, LIMIT))
            .await
            .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        now()
            .and_then(|time| endpoint.auth.verify(&bytes, signature, time))
            .map_err(|_| StatusCode::UNAUTHORIZED)?
    };
    let bytes = endpoint.reply(message).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

pub async fn serve(me: &Identity, lookup: Lookup, handler: Handler) -> Result<()> {
    let addr = me
        .me
        .addr
        .as_ref()
        .and_then(Address::direct)
        .context("仅直连候选节点可监听集群端口")?;
    start(TcpListener::bind(addr).await?, me, lookup, handler).await
}

async fn start(
    listener: TcpListener,
    me: &Identity,
    lookup: Lookup,
    handler: Handler,
) -> Result<()> {
    let tls =
        RustlsConfig::from_der(vec![hex::decode(&me.me.cert)?], hex::decode(&me.tls_key)?).await?;
    let app = Router::new()
        .route(PATH, post(receive))
        .with_state(Arc::new(Endpoint::new(me, lookup, handler)));
    let server = axum_server::from_tcp_rustls(listener.into_std()?, tls);
    tokio::spawn(async move {
        if server.serve(app.into_make_service()).await.is_err() {
            eprintln!("集群监听服务异常退出");
        }
    });
    Ok(())
}
