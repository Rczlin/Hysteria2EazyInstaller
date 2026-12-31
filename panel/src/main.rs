mod auth;
mod devices;
mod helper;
mod sources;
#[cfg(test)]
mod tests;
mod traffic;
mod updates;

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header, uri::Authority},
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
};

static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
const VERSION: &str = match option_env!("HY2_BUILD") {
    Some(revision) => revision,
    None => "本地构建",
};
const CERT: &str = "/etc/hy2-panel/panel.crt";
const KEY: &str = "/etc/hy2-panel/panel.key";

struct Panel {
    auth: auth::Auth,
    traffic: traffic::Traffic,
    host: Option<String>,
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

fn trusted(h: &HeaderMap, tls_host: Option<&str>) -> bool {
    if !h.get("x-hy2").is_some_and(|v| v == "1") {
        return false;
    }
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Ok(addr) = host.parse::<Authority>() else {
        return false;
    };
    if host.contains('@') {
        return false;
    }
    let name = addr.host().trim_matches(['[', ']']);
    let scheme =
        match tls_host {
            // A wildcard IPv4 listener can sit behind NAT. Accept only literal
            // addresses here. Named TLS hosts and local HTTP keep their exact rules.
            Some("0.0.0.0") => {
                if !addr.host().parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
                    !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast()
                }) {
                    return false;
                }
                "https"
            }
            Some(expected) if name.eq_ignore_ascii_case(expected) => "https",
            None if matches!(name, "127.0.0.1" | "localhost" | "::1") => "http",
            _ => return false,
        };
    h.get(header::ORIGIN)
        .is_none_or(|v| v == format!("{scheme}://{host}").as_str())
}

fn session(h: &HeaderMap) -> &str {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix("hy2_session="))
        .unwrap_or("")
}

fn cookie(token: &str, secure: bool) -> Response {
    let seconds = if token.is_empty() { 0 } else { auth::LIFETIME };
    let suffix = if secure { "; Secure" } else { "" };
    ([(header::SET_COOKIE,format!("hy2_session={token}; Path=/api; HttpOnly; SameSite=Strict; Max-Age={seconds}{suffix}"))],Json(json!({}))).into_response()
}

async fn read_api(
    State(p): State<Arc<Panel>>,
    Path(op): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    if !trusted(&h, p.host.as_deref()) || !p.auth.valid(session(&h)) {
        return Err(denied());
    }
    Ok(Json(match op.as_str() {
        "session" => json!({"version":VERSION,"secure":p.host.is_some(),"panelPin":p.pin}),
        "traffic" => p.traffic.snapshot(),
        "updates" => updates::check().await?,
        "devices" => devices::list(&p.traffic).await?,
        "sources" => sources::snapshot().await?,
        "share" if devices::managed() => devices::share(json!({"id":"user"})).await?,
        "config" | "status" | "share" | "logs" => helper::request(&op, Value::Null).await?,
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
    if !trusted(&h, p.host.as_deref()) {
        return Err(denied());
    }
    let Json(data) = payload.map_err(|_| invalid("请求格式错误，请发送不超过 8 KiB 的 JSON"))?;
    let secure = p.host.is_some();
    let field = |k: &str| {
        data[k]
            .as_str()
            .map(str::to_owned)
            .ok_or(invalid("缺少密码"))
    };
    if op == "login" {
        let password = field("password")?;
        let token = tokio::spawn(async move { p.auth.login(peer.ip(), password).await })
            .await
            .map_err(internal)??;
        return Ok(cookie(&token, secure));
    }
    let token = session(&h);
    if !p.auth.valid(token) {
        return Err(denied());
    }
    match op.as_str() {
        "source" => Ok(Json(sources::mark(data).await?).into_response()),
        "device" => Ok(Json(devices::edit(&p.traffic, data).await?).into_response()),
        "device-share" => Ok(Json(devices::share(data).await?).into_response()),
        "logout" => {
            p.auth.logout(token);
            Ok(cookie("", secure))
        }
        "password" => {
            let (current, new, token) = (field("current")?, field("password")?, token.to_owned());
            tokio::spawn(async move { p.auth.change(peer.ip(), &token, current, new).await })
                .await
                .map_err(internal)??;
            Ok(cookie("", secure))
        }
        "config" | "install" | "service" | "diagnose" if data.is_object() => {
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

async fn headers(mut req: axum::http::Request<Body>, next: Next) -> Response {
    // HTTP/2 carries :authority instead of Host.
    if let Some(authority) = req.uri().authority().cloned() {
        if let Ok(value) = HeaderValue::from_str(authority.as_str()) {
            req.headers_mut().insert(header::HOST, value);
        }
    }
    let mut res = next.run(req).await;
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

async fn serve() -> Result<()> {
    let address: SocketAddr = env::var("HY2_LISTEN")?.parse()?;
    let (host, pin) = match env::var("HY2_TLS")?.as_str() {
        "0" if address.ip().is_loopback() => (None, String::new()),
        "1" => {
            let mut reader = BufReader::new(fs::File::open(CERT)?);
            let der = rustls_pemfile::certs(&mut reader)
                .next()
                .context("面板证书为空")??;
            let mut host = env::var("HY2_HOST")?;
            ensure!(!host.is_empty(), "缺少面板地址");
            if env::var("HY2_IP_HOSTS").as_deref() == Ok("1") {
                ensure!(
                    address.ip().is_ipv4()
                        && address.ip().is_unspecified()
                        && host.parse::<std::net::Ipv4Addr>().is_ok(),
                    "无效的 IPv4 监听配置"
                );
                host = "0.0.0.0".to_owned();
            }
            (Some(host), format!("{:X}", Sha256::digest(der.as_ref())))
        }
        _ => anyhow::bail!("非本机访问必须启用 HTTPS"),
    };
    let tls = host.is_some();
    let panel = Panel {
        auth: auth::Auth::new(auth::PASSWORD.into())?,
        traffic: traffic::start(),
        host,
        pin,
    };
    let app = Router::new()
        .route("/api/{op}", get(read_api).post(write_api))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(8192))
        .layer(middleware::from_fn(headers))
        .with_state(Arc::new(panel))
        .into_make_service_with_connect_info::<SocketAddr>();
    if tls {
        let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(CERT, KEY).await?;
        axum_server::bind_rustls(address, config).serve(app).await?;
    } else {
        axum::serve(tokio::net::TcpListener::bind(address).await?, app).await?;
    }
    Ok(())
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
        Some("serve") => serve().await?,
        _ => anyhow::bail!("用法: hy2-panel serve|helper|password|version"),
    }
    Ok(())
}
