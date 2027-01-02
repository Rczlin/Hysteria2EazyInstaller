use super::Address;
use anyhow::{Context, Result, anyhow, ensure};
use axum::{
    body::Bytes,
    extract::ws::{Message as ServerMessage, WebSocket, WebSocketUpgrade},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use rustls::{ClientConfig, RootCertStore};
use serde::Deserialize;
use std::{collections::HashMap, io::ErrorKind, path::Path, sync::Arc, time::Duration};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream},
    sync::OnceCell,
    time::timeout,
};
use tokio_tungstenite::{
    Connector, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{
        Error as WsError, Message, client::IntoClientRequest, handshake::client::Request,
        protocol::WebSocketConfig,
    },
};

#[cfg(test)]
mod tests;

const PATH: &str = "/cluster/v1";
const CA_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";
const ACCESS: &str = "/etc/hy2-panel/cluster-access.json";
const ACCESS_LIMIT: u64 = 64 * 1024;
const CHUNK: usize = 16 * 1024;
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    id: String,
    secret: String,
}

async fn access(origin: &str, path: &Path) -> Result<Option<Access>> {
    match fs::symlink_metadata(path).await {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        result => ensure!(result?.is_file(), "{ACCESS} 必须是普通文件"),
    }
    let file = fs::File::open(path).await?;
    let meta = file.metadata().await?;
    ensure!(meta.is_file(), "{ACCESS} 必须是普通文件");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            meta.permissions().mode() & 0o027 == 0,
            "{ACCESS} 权限不安全，请使用 0600 或 0640"
        );
    }
    let mut data = Vec::new();
    file.take(ACCESS_LIMIT + 1).read_to_end(&mut data).await?;
    ensure!(data.len() as u64 <= ACCESS_LIMIT, "{ACCESS} 过大");
    // Serde diagnostics can contain values or field names from the secret file.
    let mut entries: HashMap<String, Access> =
        serde_json::from_slice(&data).map_err(|_| anyhow!("{ACCESS} 格式错误"))?;
    Ok(entries.remove(origin))
}

async fn request(origin: &str, path: &Path) -> Result<Request> {
    ensure!(
        matches!(origin.parse::<Address>(), Ok(Address::Proxy(addr)) if addr == origin),
        "需要规范的 HTTPS 集群地址"
    );
    let authority = origin.strip_prefix("https://").context("需要 HTTPS 地址")?;
    let mut req = format!("wss://{authority}{PATH}").into_client_request()?;
    if let Some(access) = access(origin, path).await? {
        for (name, value) in [
            ("cf-access-client-id", access.id),
            ("cf-access-client-secret", access.secret),
        ] {
            ensure!(
                !value.is_empty() && value.bytes().all(|c| c.is_ascii_graphic()),
                "{ACCESS} 凭据无效"
            );
            let mut header = HeaderValue::from_str(&value)?;
            header.set_sensitive(true);
            req.headers_mut().insert(name, header);
        }
    }
    Ok(req)
}

fn tls_config(mut pem: &[u8]) -> Result<Arc<ClientConfig>> {
    let mut roots = RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut pem) {
        // A system bundle may contain legacy anchors unsupported by WebPKI.
        roots.add_parsable_certificates([cert?]);
    }
    ensure!(!roots.is_empty(), "{CA_BUNDLE} 中没有可用的 CA 证书");
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(Arc::new(config))
}

pub(crate) async fn connect(origin: &str) -> Result<DuplexStream> {
    static TLS: OnceCell<Arc<ClientConfig>> = OnceCell::const_new();
    timeout(Duration::from_secs(10), async {
        let req = request(origin, Path::new(ACCESS)).await?;
        let config = TLS
            .get_or_try_init(|| async {
                let pem = fs::read(CA_BUNDLE).await.context(CA_BUNDLE)?;
                tls_config(&pem)
            })
            .await?;
        dial(req, config.clone()).await
    })
    .await
    .context("连接集群 WSS 超时")?
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(CHUNK)
        .write_buffer_size(0)
        .max_write_buffer_size(2 * CHUNK)
        .max_frame_size(Some(CHUNK))
        .max_message_size(Some(CHUNK))
}

async fn dial(req: Request, config: Arc<ClientConfig>) -> Result<DuplexStream> {
    // One handshake only. Do not retain a proxy response (including Location,
    // cookies or a body that could reflect the request's Access headers).
    let (ws, _) = connect_async_tls_with_config(
        req,
        Some(ws_config()),
        true,
        Some(Connector::Rustls(config)),
    )
    .await
    .map_err(|err| match err {
        WsError::Http(response) => anyhow!("集群 WebSocket 升级失败：HTTP {}", response.status()),
        WsError::Io(err) => anyhow!("集群 WSS 网络或证书错误：{}", err.kind()),
        WsError::Tls(_) => anyhow!("集群 WSS 证书验证失败"),
        _ => anyhow!("集群 WebSocket 握手失败"),
    })?;
    Ok(client_stream(ws))
}

pub(super) fn upgrade(
    ws: WebSocketUpgrade,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<WebSocketUpgrade, StatusCode> {
    if headers.contains_key(header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    if uri.path() != PATH
        || uri.query().is_some()
        || headers.contains_key(header::TRANSFER_ENCODING)
        || headers
            .get_all(header::CONTENT_LENGTH)
            .iter()
            .any(|n| n != "0")
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(ws
        .read_buffer_size(CHUNK)
        .write_buffer_size(0)
        .max_write_buffer_size(2 * CHUNK)
        .max_frame_size(CHUNK)
        .max_message_size(CHUNK))
}

pub(super) fn client_stream<S>(ws: WebSocketStream<S>) -> DuplexStream
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    bridge(ws, |msg| match msg {
        Message::Binary(bytes) => Some(bytes),
        Message::Ping(_) | Message::Pong(_) => Some(Bytes::new()),
        _ => None,
    })
}

pub(crate) fn accept(ws: WebSocket) -> DuplexStream {
    bridge(ws, |msg| match msg {
        ServerMessage::Binary(bytes) => Some(bytes),
        ServerMessage::Ping(_) | ServerMessage::Pong(_) => Some(Bytes::new()),
        _ => None,
    })
}

fn bridge<W, M, E>(ws: W, binary: fn(M) -> Option<Bytes>) -> DuplexStream
where
    W: Stream<Item = Result<M, E>> + Sink<M> + Send + 'static,
    M: From<Vec<u8>> + Send + 'static,
    E: Send + 'static,
{
    let (stream, pipe) = tokio::io::duplex(CHUNK);
    tokio::spawn(async move {
        let (mut tx, mut rx) = ws.split();
        let (mut reader, mut writer) = tokio::io::split(pipe);
        // RPC owns pooled-session idle expiry. Bound only stalled writes here,
        // including an in-flight network send after the caller drops its pipe.
        {
            let outgoing = async {
                loop {
                    let mut chunk = Vec::with_capacity(CHUNK);
                    match reader.read_buf(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let sent = timeout(WRITE_TIMEOUT, tx.send(chunk.into())).await;
                            if !matches!(sent, Ok(Ok(()))) {
                                break;
                            }
                        }
                    }
                }
            };
            let incoming = async {
                while let Some(Ok(msg)) = rx.next().await {
                    let Some(bytes) = binary(msg) else { break };
                    // Both WS implementations flush automatic pongs on the next read.
                    if !bytes.is_empty() {
                        match timeout(WRITE_TIMEOUT, writer.write_all(&bytes)).await {
                            Ok(Ok(())) => (),
                            Ok(Err(_)) => return true,
                            Err(_) => break,
                        }
                    }
                }
                false
            };
            tokio::pin!(outgoing);
            tokio::select! {
                _ = &mut outgoing => (),
                local_drop = incoming => {
                    // Dropping the caller's pipe closes *both* directions. Its
                    // final response may still be queued when our write fails.
                    if local_drop {
                        outgoing.await;
                    }
                }
            }
        }
        let _ = timeout(Duration::from_secs(1), tx.close()).await;
    });
    stream
}
