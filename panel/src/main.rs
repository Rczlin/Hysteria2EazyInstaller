mod access;
mod audit;
mod auth;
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
};

static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
const VERSION: &str = match option_env!("HY2_BUILD") {
    Some(revision) => revision,
    None => "本地构建",
};
const CERT: &str = "/etc/hy2-panel/panel.crt";
const KEY: &str = "/etc/hy2-panel/panel.key";

struct Panel {
    audit: Arc<audit::Audit>,
    auth: auth::Auth,
    traffic: traffic::Traffic,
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

async fn read_api(
    State(p): State<Arc<Panel>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(op): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let request = p.access.request(&h, peer.ip()).ok_or_else(denied)?;
    if !p.auth.valid(session(&h, request.secure)) {
        return Err(denied());
    }
    Ok(Json(match op.as_str() {
        "session" => json!({
            "version":VERSION,"secure":request.secure,
            "panelPin":if request.tunneled {""} else {&p.pin},
        }),
        "traffic" => p.traffic.snapshot(),
        "updates" => updates::check().await?,
        "devices" => devices::list(&p.traffic).await?,
        "sources" => sources::snapshot().await?,
        "login-audit" => p.audit.snapshot().await?,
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
    match op.as_str() {
        "traffic-history" => Ok(Json(traffic::history_range(data).await?).into_response()),
        "source" => Ok(Json(sources::mark(data).await?).into_response()),
        "device" => Ok(Json(devices::edit(&p.traffic, data).await?).into_response()),
        "device-share" => Ok(Json(devices::share(data).await?).into_response()),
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
    let panel = Panel {
        audit: audit::Audit::start(),
        auth: auth::Auth::new(auth::PASSWORD.into())?,
        traffic: traffic::start(),
        access,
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
