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
use tokio::sync::{Semaphore, watch};
use tower::ServiceExt;

static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
const VERSION: &str = match option_env!("HY2_BUILD") {
    Some(revision) => revision,
    None => "本地构建",
};
const CERT: &str = "/etc/hy2-panel/panel.crt";
const KEY: &str = "/etc/hy2-panel/panel.key";
const NODE_HEADER: &str = "x-hy2-node";
const ROLE_INTERVAL: Duration = Duration::from_millis(200);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

struct Panel {
    audit: Arc<audit::Audit>,
    auth: auth::Auth,
    traffic: traffic::Traffic,
    cluster: Option<cluster::Cluster>,
    term: u64,
    control: DashboardControl,
    access: Arc<access::Access>,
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

fn unavailable() -> ApiError {
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "当前面板已失去控制权，请找到当前控制节点并重新登录。",
    )
}

fn controller_term(term: u64, current: Option<u64>) -> Result<(), ApiError> {
    (current == Some(term))
        .then_some(())
        .ok_or_else(unavailable)
}

enum PanelChange {
    Probe,
    Setup,
    Upgrade,
}

#[derive(Clone)]
struct DashboardControl {
    loopback: bool,
    changes: Arc<Semaphore>,
    handle: axum_server::Handle,
}

impl DashboardControl {
    fn new(address: SocketAddr) -> Self {
        Self {
            loopback: address.ip().is_loopback(),
            changes: Arc::new(Semaphore::new(1)),
            handle: axum_server::Handle::new(),
        }
    }

    fn active(&self) -> Result<(), ApiError> {
        if self.changes.is_closed() {
            return Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "本机已启用集群，请在控制节点重新登录。",
            ));
        }
        Ok(())
    }

    fn allow_setup(&self, clustered: bool, request: &access::Request) -> Result<(), ApiError> {
        if clustered {
            return Err(invalid("本机已启用集群管理"));
        }
        let direct = self.loopback && request.ip.is_loopback() && !request.tunneled;
        if !request.secure && !direct {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "请通过 HTTPS 或仅监听本机的本地面板配置集群。",
            ));
        }
        Ok(())
    }

    // The task owns the gate through persistence and shutdown, even when the
    // browser disconnects. Never queue a second change behind a stale session.
    async fn change(
        &self,
        change: PanelChange,
        operation: impl Future<Output = Result<Value, ApiError>> + Send + 'static,
    ) -> Result<Value, ApiError> {
        let permit =
            self.changes.clone().try_acquire_owned().map_err(|_| {
                ApiError(StatusCode::CONFLICT, "正在配置集群或升级面板，请稍后再试。")
            })?;
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let reply = operation.await?;
            match change {
                PanelChange::Probe => drop(permit),
                PanelChange::Setup => {
                    permit.semaphore().close();
                    handle.graceful_shutdown(Some(DRAIN_TIMEOUT));
                }
                // The helper returns before systemd restarts this process.
                PanelChange::Upgrade => permit.forget(),
            }
            Ok(reply)
        })
        .await
        .map_err(internal)?
    }
}

impl Panel {
    fn active(&self) -> Result<(), ApiError> {
        match &self.cluster {
            Some(c) => controller_term(self.term, c.leader_term()),
            None => self.control.active(),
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
        "cluster-setup" => {
            p.control.allow_setup(p.cluster.is_some(), &request)?;
            cluster::cli::setup_info((!request.tunneled).then(|| request.authority.host())).await
        }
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
    lease: Option<axum::Extension<DashboardLease>>,
    payload: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    // JSON extraction can outlive the lease that admitted this request.
    if let Some(axum::Extension(lease)) = lease {
        lease.check()?;
    }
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
        "cluster-probe" | "cluster-setup" => {
            p.control.allow_setup(p.cluster.is_some(), &request)?;
            let reply = if op == "cluster-probe" {
                p.control
                    .change(PanelChange::Probe, cluster::cli::web_probe(data))
                    .await?
            } else {
                p.control
                    .change(PanelChange::Setup, cluster::cli::web_setup(data))
                    .await?
            };
            Ok(Json(reply).into_response())
        }
        "cluster" if data["action"] != "promote" => {
            let cluster = p.cluster()?;
            cluster_write(data, |data| cluster.manage(data)).await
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
            let update = helper::request("service", data);
            let reply = if p.cluster.is_none() {
                p.control.change(PanelChange::Upgrade, update).await?
            } else {
                update.await?
            };
            Ok(Json(reply).into_response())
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

// Transfer ends the lease; committing a voter removal invalidates it too.
// Only their successful, data-free ACKs may cross both response fences.
#[derive(Clone)]
struct LeaseChangeAck;

async fn cluster_write<F>(
    data: Value,
    manage: impl FnOnce(Value) -> F,
) -> Result<Response, ApiError>
where
    F: Future<Output = Result<Value, ApiError>>,
{
    let lease_change = matches!(data["action"].as_str(), Some("transfer" | "remove"));
    let reply = manage(data).await?;
    if lease_change && reply.as_object().is_some_and(|fields| fields.is_empty()) {
        return Ok((axum::Extension(LeaseChangeAck), Json(reply)).into_response());
    }
    Ok(Json(reply).into_response())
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
    if panel.cluster.is_some() && res.extensions().get::<LeaseChangeAck>().is_none() {
        if let Err(error) = panel.active() {
            res = error.into_response();
        }
    }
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

async fn listen(
    address: SocketAddr,
    tls: bool,
    app: Router,
    handle: axum_server::Handle,
) -> Result<()> {
    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    if tls {
        let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(CERT, KEY).await?;
        axum_server::bind_rustls(address, config)
            .handle(handle)
            .serve(service)
            .await?;
    } else {
        axum_server::bind(address)
            .handle(handle)
            .serve(service)
            .await?;
    }
    Ok(())
}

type ActiveDashboard = Option<(u64, Router)>;

// A lease may lapse and be restored without a Raft term change. Keep the
// watch version at request admission through body extraction and dispatch.
#[derive(Clone)]
struct DashboardLease(watch::Receiver<ActiveDashboard>);

impl DashboardLease {
    fn check(&self) -> Result<(), ApiError> {
        match self.0.has_changed() {
            Ok(false) => Ok(()),
            _ => Err(unavailable()),
        }
    }
}

fn set_dashboard(
    web: &watch::Sender<ActiveDashboard>,
    term: Option<u64>,
    build: impl FnOnce(u64) -> Result<Router>,
) -> Result<()> {
    if web.borrow().as_ref().map(|(active, _)| *active) == term {
        return Ok(());
    }
    // Drop the previous session store even if the new password file is invalid.
    web.send_replace(None);
    if let Some(term) = term {
        web.send_replace(Some((term, build(term)?)));
    }
    Ok(())
}

fn proxy_routes(rpc: Router, mut web: watch::Receiver<ActiveDashboard>) -> Router {
    // Dispatch each request (including keep-alive and HTTP/2) to one lease epoch.
    // The inner router checks the live lease both before and after extraction.
    rpc.fallback(move |mut req: axum::http::Request<Body>| async move {
        let current = web.borrow_and_update().as_ref().map(|(_, app)| app.clone());
        if let Some(app) = current {
            let lease = DashboardLease(web);
            if req.method() == axum::http::Method::POST {
                req.extensions_mut().insert(lease.clone());
            }
            let reply = app.oneshot(req).await.unwrap();
            if lease.check().is_ok() || reply.extensions().get::<LeaseChangeAck>().is_some() {
                return reply;
            }
        }
        ([(header::CACHE_CONTROL, "no-store")], unavailable()).into_response()
    })
}

async fn dashboard(
    traffic: &traffic::Traffic,
    audit: &mut Option<Arc<audit::Audit>>,
    cluster: Option<&cluster::Cluster>,
) -> Result<()> {
    let address: SocketAddr = env::var("HY2_LISTEN")?.parse()?;
    let access = Arc::new(access::Access::from_env(address.ip())?);
    let pin = if access.tls {
        certificate_pin()?
    } else {
        String::new()
    };
    let control = DashboardControl::new(address);
    let handle = control.handle.clone();
    let mut build = |term| -> Result<Router> {
        let auth = auth::Auth::new(auth::PASSWORD.into())?;
        let panel = Arc::new(Panel {
            audit: audit.get_or_insert_with(audit::Audit::start).clone(),
            auth,
            traffic: traffic.clone(),
            cluster: cluster.cloned(),
            term,
            control: control.clone(),
            access: access.clone(),
            pin: pin.clone(),
        });
        Ok(Router::new()
            .route("/api/{op}", get(read_api).post(write_api))
            .fallback(get(asset))
            .layer(DefaultBodyLimit::max(8192))
            .layer(middleware::from_fn_with_state(panel.clone(), headers))
            .with_state(panel))
    };
    let Some(cluster) = cluster else {
        let app = build(0)?.merge(cluster::probe::router());
        return listen(address, access.tls, app, handle).await;
    };
    if let Some(rpc) = cluster.proxy_router() {
        let (web, rx) = watch::channel(None);
        let server = listen(address, access.tls, proxy_routes(rpc, rx), handle);
        tokio::pin!(server);
        loop {
            let delay = match set_dashboard(&web, cluster.leader_term(), &mut build) {
                Ok(()) => ROLE_INTERVAL,
                Err(error) => {
                    eprintln!("面板初始化失败，稍后重试：{error:#}");
                    Duration::from_secs(5)
                }
            };
            tokio::select! {
                result = &mut server => return result,
                () = tokio::time::sleep(delay) => (),
            }
        }
    }
    let Some(term) = cluster.leader_term() else {
        return Ok(());
    };
    let server = listen(address, access.tls, build(term)?, handle.clone());
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => result,
        () = async {
            while cluster.leader_term() == Some(term) {
                tokio::time::sleep(ROLE_INTERVAL).await;
            }
        } => {
            // Stop accepting now; let transfer and removal ACKs drain.
            handle.graceful_shutdown(Some(DRAIN_TIMEOUT));
            server.await
        }
    }
}

fn certificate_pin() -> Result<String> {
    let mut reader = BufReader::new(fs::File::open(CERT)?);
    let der = rustls_pemfile::certs(&mut reader)
        .next()
        .context("面板证书为空")??;
    Ok(format!("{:X}", Sha256::digest(der.as_ref())))
}

async fn serve() -> Result<()> {
    let traffic = traffic::start();
    let mut audit = None;
    let cluster = match cluster::start(traffic.clone()).await? {
        Some(cluster) => cluster,
        None => {
            dashboard(&traffic, &mut audit, None).await?;
            // The standalone listener has drained. Reload only the committed
            // identity; a leader gets a fresh Auth and no standalone sessions.
            cluster::start(traffic.clone())
                .await?
                .context("未找到已保存的集群身份")?
        }
    };
    // Only proxy voters need the HTTP listener while following. Direct voters
    // and outbound agents continue to run without a local Web configuration.
    let shared = cluster.proxy_router().is_some();
    loop {
        if shared || cluster.leader() {
            if let Err(error) = dashboard(&traffic, &mut audit, Some(&cluster)).await {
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
