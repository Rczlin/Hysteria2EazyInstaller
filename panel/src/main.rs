mod access;
mod audit;
mod auth;
mod cluster;
mod devices;
mod helper;
mod sources;
#[cfg(test)]
mod tests;
mod traffic;
mod updates;

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use include_dir::{Dir, include_dir};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, BufReader},
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
const VERSION: &str = match option_env!("HY2_BUILD") {
    Some(revision) => revision,
    None => "本地构建",
};
const CERT: &str = "/etc/hy2-panel/panel.crt";
const KEY: &str = "/etc/hy2-panel/panel.key";
const NODE_HEADER: &str = "x-hy2-node";
const ROLE_INTERVAL: Duration = Duration::from_millis(200);

struct Panel {
    audit: Arc<audit::Audit>,
    auth: auth::Auth,
    traffic: traffic::Traffic,
    cluster: Option<cluster::Cluster>,
    term: u64,
    access: access::Access,
    pin: String,
}

#[derive(Debug)]
struct ApiError(StatusCode, &'static str);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
fn denied() -> ApiError {
    ApiError(StatusCode::UNAUTHORIZED, "密码错误或登录已过期")
}
fn invalid(msg: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg)
}
fn internal(e: impl std::fmt::Display) -> ApiError {
    eprintln!("{e}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "服务暂时不可用，请检查面板服务日志",
    )
}

// A browser must not overwrite a Secure cookie from an HTTP page. Keep
// protocols separate when an administrator changes the listener in place.
fn cookie_name(secure: bool) -> &'static str {
    if secure {
        "hy2_session"
    } else {
        "hy2_http_session"
    }
}

fn session(h: &HeaderMap, secure: bool) -> &str {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find_map(|(name, value)| (name == cookie_name(secure)).then_some(value))
        .unwrap_or("")
}

fn cookie(token: &str, secure: bool) -> Response {
    let seconds = if token.is_empty() { 0 } else { auth::LIFETIME };
    let suffix = if secure { "; Secure" } else { "" };
    let name = cookie_name(secure);
    let value =
        format!("{name}={token}; Path=/api; HttpOnly; SameSite=Strict; Max-Age={seconds}{suffix}");
    ([(header::SET_COOKIE, value)], Json(json!({}))).into_response()
}

fn unscoped(h: &HeaderMap) -> Result<(), ApiError> {
    if h.contains_key(NODE_HEADER) {
        return Err(invalid("此操作不接受节点标识"));
    }
    Ok(())
}

// None means execute locally, never fall back to local on a bad selector.
fn node_target(h: &HeaderMap, local: Option<u64>) -> Result<Option<u64>, ApiError> {
    let Some(local) = local else {
        unscoped(h)?;
        return Ok(None);
    };
    let mut values = h.get_all(NODE_HEADER).iter();
    let id = values
        .next()
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&id| id < (1 << 53) && values.next().is_none())
        .ok_or(invalid("请选择有效的集群节点"))?;
    Ok((id != local).then_some(id))
}

// The broker and the executing node use the same allowlist. Null is a GET;
// only JSON objects are writes. Panel administration never enters this API.
enum NodeOp {
    Traffic,
    Devices,
    Sources,
    Share,
    History,
    Mark,
    Edit,
    DeviceShare,
    Helper,
}

fn node_op(op: &str, data: &Value) -> Option<NodeOp> {
    match (op, data) {
        ("traffic", Value::Null) => Some(NodeOp::Traffic),
        ("devices", Value::Null) => Some(NodeOp::Devices),
        ("sources", Value::Null) => Some(NodeOp::Sources),
        ("share", Value::Null) => Some(NodeOp::Share),
        ("config" | "status" | "logs", Value::Null) => Some(NodeOp::Helper),
        ("traffic-history", Value::Object(_)) => Some(NodeOp::History),
        ("source", Value::Object(_)) => Some(NodeOp::Mark),
        ("device", Value::Object(_)) => Some(NodeOp::Edit),
        ("device-share", Value::Object(_)) => Some(NodeOp::DeviceShare),
        ("config" | "install" | "diagnose", Value::Object(_)) => Some(NodeOp::Helper),
        ("service", Value::Object(_))
            if matches!(
                data["action"].as_str(),
                Some("start" | "stop" | "restart" | "backup" | "restore" | "update-core")
            ) =>
        {
            Some(NodeOp::Helper)
        }
        _ => None,
    }
}

pub(crate) fn node_allowed(op: &str, data: &Value) -> bool {
    node_op(op, data).is_some()
}

pub(crate) async fn node_request(
    traffic: &traffic::Traffic,
    op: &str,
    data: Value,
) -> Result<Value, ApiError> {
    match node_op(op, &data).ok_or(invalid("未知节点操作或请求格式错误"))? {
        NodeOp::Traffic => Ok(traffic.snapshot()),
        NodeOp::Devices => devices::list(traffic).await,
        NodeOp::Sources => sources::snapshot().await,
        NodeOp::Share if devices::managed() => devices::share(json!({"id":"user"})).await,
        NodeOp::History => traffic::history_range(data).await,
        NodeOp::Mark => sources::mark(data).await,
        NodeOp::Edit => devices::edit(traffic, data).await,
        NodeOp::DeviceShare => devices::share(data).await,
        NodeOp::Share | NodeOp::Helper => helper::request(op, data).await,
    }
}

fn controller_term(term: u64, current: Option<u64>) -> Result<(), ApiError> {
    if current != Some(term) {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "当前面板已失去控制权，请找到当前控制节点并重新登录。",
        ));
    }
    Ok(())
}

impl Panel {
    fn active(&self) -> Result<(), ApiError> {
        match &self.cluster {
            Some(c) => controller_term(self.term, c.leader_term()),
            None => Ok(()),
        }
    }

    fn cluster(&self) -> Result<&cluster::Cluster, ApiError> {
        self.cluster.as_ref().ok_or(invalid("未启用集群管理"))
    }

    async fn node(&self, h: &HeaderMap, op: &str, data: Value) -> Result<Value, ApiError> {
        let local = self.cluster.as_ref().map(cluster::Cluster::id);
        match node_target(h, local)? {
            Some(id) => self.cluster()?.remote(id, op, data).await,
            None => node_request(&self.traffic, op, data).await,
        }
    }
}

async fn read_api(
    State(p): State<Arc<Panel>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(op): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    p.active()?;
    let request = p.access.request(&h, peer.ip()).ok_or_else(denied)?;
    if !p.auth.valid(session(&h, request.secure)) {
        return Err(denied());
    }
    if node_allowed(&op, &Value::Null) {
        return p.node(&h, &op, Value::Null).await.map(Json);
    }
    unscoped(&h)?;
    Ok(Json(match op.as_str() {
        "session" => json!({
            "version":VERSION,"secure":request.secure,
            "cluster":p.cluster.is_some(),
            "panelPin":if request.tunneled {""} else {&p.pin},
        }),
        "cluster" => p.cluster()?.manage(json!({"action":"status"})).await?,
        "updates" => updates::check().await?,
        "login-audit" => p.audit.snapshot().await?,
        _ => return Err(invalid("未知操作")),
    }))
}

async fn write_api(
    State(p): State<Arc<Panel>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(op): Path<String>,
    h: HeaderMap,
    payload: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    // JSON extraction can outlive the term that accepted this connection.
    p.active()?;
    let Some(request) = p.access.request(&h, peer.ip()) else {
        if op == "login" {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "面板地址或请求来源不匹配。请核对协议和域名。使用 Cloudflare Tunnel 时，请检查 hy2 panel tunnel 设置和回源请求头。",
            ));
        }
        return Err(denied());
    };
    let Json(data) = payload.map_err(|_| invalid("请求格式错误，请发送不超过 8 KiB 的 JSON"))?;
    let secure = request.secure;
    let ip = request.ip;
    let field = |k: &str| {
        data[k]
            .as_str()
            .map(str::to_owned)
            .ok_or(invalid("缺少密码"))
    };
    if op == "login" {
        unscoped(&h)?;
        let password = field("password")?;
        let client = audit::Client::new(ip, &h, secure);
        let token = tokio::spawn(async move {
            let result = p.auth.login(ip, password).await;
            let status = result.as_ref().err().map(|e| e.0).unwrap_or(StatusCode::OK);
            p.audit.record(client, status).await;
            result
        })
        .await
        .map_err(internal)??;
        return Ok(cookie(&token, secure));
    }
    let token = session(&h, secure);
    if !p.auth.valid(token) {
        return Err(denied());
    }
    if data.is_object() && node_allowed(&op, &data) {
        return Ok(Json(p.node(&h, &op, data).await?).into_response());
    }
    unscoped(&h)?;
    match op.as_str() {
        "cluster" if data["action"] != "promote" => {
            Ok(Json(p.cluster()?.manage(data).await?).into_response())
        }
        "logout" => {
            p.auth.logout(token);
            Ok(cookie("", secure))
        }
        "password" => {
            let (current, new, token) = (field("current")?, field("password")?, token.to_owned());
            tokio::spawn(async move { p.auth.change(ip, &token, current, new).await })
                .await
                .map_err(internal)??;
            Ok(cookie("", secure))
        }
        "service" if data["action"] == "update-panel" => {
            Ok(Json(helper::request(&op, data).await?).into_response())
        }
        _ => Err(invalid("未知操作或请求格式错误")),
    }
}

async fn asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let Some(file) = WEB.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    ([(header::CONTENT_TYPE, mime.as_ref())], file.contents()).into_response()
}

async fn headers(
    State(panel): State<Arc<Panel>>,
    mut req: axum::http::Request<Body>,
    next: Next,
) -> Response {
    // HTTP/2 carries :authority instead of Host.
    if let Some(authority) = req.uri().authority().cloned() {
        if let Ok(value) = HeaderValue::from_str(authority.as_str()) {
            req.headers_mut().insert(header::HOST, value);
        }
    }
    let mut res = match panel.active() {
        Ok(()) => next.run(req).await,
        Err(error) => error.into_response(),
    };
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'"));
    res
}

async fn dashboard(
    traffic: traffic::Traffic,
    audit: Arc<audit::Audit>,
    cluster: Option<cluster::Cluster>,
    term: u64,
) -> Result<()> {
    let address: SocketAddr = env::var("HY2_LISTEN")?.parse()?;
    let access = access::Access::from_env(address.ip())?;
    let tls = access.tls;
    let pin = if tls {
        let mut reader = BufReader::new(fs::File::open(CERT)?);
        let der = rustls_pemfile::certs(&mut reader)
            .next()
            .context("面板证书为空")??;
        format!("{:X}", Sha256::digest(der.as_ref()))
    } else {
        String::new()
    };
    let panel = Arc::new(Panel {
        audit,
        auth: auth::Auth::new(auth::PASSWORD.into())?,
        traffic,
        cluster,
        term,
        access,
        pin,
    });
    let app = Router::new()
        .route("/api/{op}", get(read_api).post(write_api))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(8192))
        .layer(middleware::from_fn_with_state(panel.clone(), headers))
        .with_state(panel.clone())
        .into_make_service_with_connect_info::<SocketAddr>();
    let handle = axum_server::Handle::new();
    let server = async {
        if tls {
            let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(CERT, KEY).await?;
            if panel.active().is_ok() {
                axum_server::bind_rustls(address, config)
                    .handle(handle.clone())
                    .serve(app)
                    .await?;
            }
        } else if panel.cluster.is_none() {
            axum::serve(tokio::net::TcpListener::bind(address).await?, app).await?;
        } else if panel.active().is_ok() {
            axum_server::bind(address)
                .handle(handle.clone())
                .serve(app)
                .await?;
        }
        Ok(())
    };
    if panel.cluster.is_none() {
        return server.await;
    }
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => result,
        () = async {
            while panel.active().is_ok() {
                tokio::time::sleep(ROLE_INTERVAL).await;
            }
        } => {
            // Stop accepting now; let a successful transfer finish its reply.
            handle.graceful_shutdown(Some(Duration::from_secs(2)));
            server.await
        }
    }
}

async fn serve() -> Result<()> {
    let traffic = traffic::start();
    let Some(cluster) = cluster::start(traffic.clone()).await? else {
        return dashboard(traffic, audit::Audit::start(), None, 0).await;
    };
    // Keep the sampler, Raft and outbound agent alive across terms. Only a
    // leader needs a Web configuration, password, or login audit worker.
    let mut audit = None;
    loop {
        if let Some(term) = cluster.leader_term() {
            let audit = audit.get_or_insert_with(audit::Audit::start);
            if let Err(error) =
                dashboard(traffic.clone(), audit.clone(), Some(cluster.clone()), term).await
            {
                eprintln!("面板监听失败，稍后重试：{error:#}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
        tokio::time::sleep(ROLE_INTERVAL).await;
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    match env::args().nth(1).as_deref() {
        Some("version") => println!("{VERSION}"),
        Some("authenticate") => devices::serve().await?,
        Some("check-auth") => devices::check().await?,
        Some("init-devices") => devices::init()?,
        Some("export-default") => devices::export(false)?,
        Some("export-test") => devices::export(true)?,
        Some("installer") => print!("{}", include_str!("../../Hy2Installer.sh")),
        Some("password") => {
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            auth::save(auth::PASSWORD.as_ref(), line.trim_end_matches(['\r', '\n']))?;
        }
        Some("helper") => helper::run().await?,
        Some("cluster") => cluster::cli::run(env::args().skip(2).collect()).await?,
        Some("serve") => serve().await?,
        _ => anyhow::bail!("用法: hy2-panel serve|cluster|helper|password|version"),
    }
    Ok(())
}
