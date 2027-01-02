use super::{Address, tunnel};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    extract::ws::WebSocketUpgrade,
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
    routing::get,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    net::SocketAddr,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    time::timeout,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const REVERSE_TIMEOUT: Duration = Duration::from_secs(4);
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// Only the outbound check owns the proof. Cancellation invalidates even an
// upgrade already accepted by the router but not yet handed to the WebSocket.
struct Proof([u8; 32]);
static ACTIVE: Mutex<Weak<Proof>> = Mutex::new(Weak::new());

fn publish() -> Arc<Proof> {
    let proof = Arc::new(Proof(rand::random()));
    *ACTIVE.lock().unwrap() = Arc::downgrade(&proof);
    proof
}

pub(crate) fn router() -> Router {
    Router::new().route("/cluster/v1", get(upgrade))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response, StatusCode> {
    let ws = tunnel::upgrade(ws, &headers, &uri)?;
    let pending = std::mem::take(&mut *ACTIVE.lock().unwrap());
    if pending.strong_count() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(ws.on_upgrade(move |socket| async move {
        if let Some(proof) = pending.upgrade() {
            let mut stream = tunnel::accept(socket);
            let _ = stream.write_all(&proof.0).await;
        }
    }))
}

fn validate_origin(origin: &str) -> Result<()> {
    ensure!(
        matches!(origin.parse::<Address>(), Ok(Address::Proxy(addr)) if addr == origin),
        "请使用规范的 HTTPS 域名地址，例如 https://hk.example.com"
    );
    Ok(())
}

enum Expected<'a> {
    Local(&'a [u8; 32]),
    Remote([u8; 32]),
}

impl Expected<'_> {
    fn remote(digest: &str) -> Result<Self> {
        let mut expected = [0; 32];
        hex::decode_to_slice(digest, &mut expected).context("候选节点探测摘要无效")?;
        Ok(Self::Remote(expected))
    }
}

async fn read_proof(mut stream: DuplexStream, expected: Expected<'_>) -> Result<()> {
    let mut reply = [0; 32];
    stream
        .read_exact(&mut reply)
        .await
        .context("未收到完整的探测响应")?;
    match expected {
        Expected::Local(bytes) => ensure!(&reply == bytes, "反向代理未连接到本机，请检查回源地址"),
        Expected::Remote(digest) => ensure!(
            Sha256::digest(reply)[..] == digest,
            "反向代理未连接到候选节点，请检查回源地址"
        ),
    }
    Ok(())
}

async fn probe(origin: &str, expected: Expected<'_>, limit: Duration) -> Result<()> {
    // The tunnel performs one verified WSS handshake at the fixed /cluster/v1
    // path, without following redirects or sending proof material in the URL.
    timeout(limit, async {
        let stream = tunnel::connect(origin).await?;
        read_proof(stream, expected).await
    })
    .await
    .context("探测超时，请检查域名、证书及 /cluster/v1 的 WebSocket 转发")?
}

pub(crate) async fn check(origin: &str, offline: bool) -> Result<()> {
    validate_origin(origin)?;
    with_probe(offline, |proof| async move {
        probe(origin, Expected::Local(&proof.0), PROBE_TIMEOUT).await
    })
    .await
}

pub(crate) async fn verify_remote(origin: &str, digest: &str) -> Result<()> {
    validate_origin(origin)?;
    probe(origin, Expected::remote(digest)?, REVERSE_TIMEOUT).await
}

pub(crate) async fn with_proof<F, Fut>(offline: bool, f: F) -> Result<Value>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Value>>,
{
    with_probe(offline, |proof| async move {
        f(hex::encode(Sha256::digest(proof.0))).await
    })
    .await
}

async fn with_probe<T, Fut>(offline: bool, f: impl FnOnce(Arc<Proof>) -> Fut) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
{
    let _guard = SERIAL.lock().await;
    // Publish only once the listener is ready. The callback owns the sole
    // strong reference until it returns or the caller cancels the operation.
    let run = async { f(publish()).await };
    if !offline {
        return run.await;
    }

    // The CLI runs with the panel stopped. Serve only the probe, on the same
    // socket as the eventual panel, and keep the server in this task's scope.
    let address: SocketAddr = env::var("HY2_LISTEN")?.parse()?;
    ensure!(address.port() != 0, "面板监听端口不能为零");
    let tls = crate::access::Access::from_env(address.ip())?.tls;
    let handle = axum_server::Handle::new();
    let server = crate::listen(address, tls, router(), handle.clone());
    tokio::pin!(server);
    let result = tokio::select! {
        biased;
        stopped = &mut server => {
            stopped.context("无法启动本机探测监听，请检查面板配置和端口占用")?;
            bail!("本机探测监听已停止");
        }
        result = async {
            handle.listening().await.context("无法监听面板地址")?;
            run.await
        } => result,
    };
    handle.graceful_shutdown(Some(crate::DRAIN_TIMEOUT));
    server.await?;
    result
}

#[cfg(test)]
mod tests;
