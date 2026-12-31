//! HY2 authenticates via a separate, loopback-only systemd socket. The web
//! server is the only writer. Atomic replacement makes revocations visible to
//! the next authentication request without restarting HY2 or the listener.
use crate::{ApiError, helper, internal, invalid, traffic};
use anyhow::{Context, Result, anyhow, ensure};
use axum::{Json, Router, extract::DefaultBodyLimit, routing::post};
use rand::{RngCore, rngs::OsRng};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Write},
    net::SocketAddr,
    os::fd::FromRawFd,
    path::Path,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tempfile::NamedTempFile;

const ENABLED: &str = "/etc/hy2-panel/auth.enabled";
const SECRET: &str = "/etc/hy2-panel/auth.secret";
const KEY: &str = "/etc/hy2-panel/devices.key";
const STORE: &str = "/var/lib/hy2-panel/devices.bin";
const ADDRESS: &str = "127.0.0.1:19998";
const CONTEXT: &[u8] = b"hy2-panel devices v1";
const DEFAULT: &str = "user";
const MAX_DEVICES: usize = 64;

#[derive(Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    password: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Enable,
    Create {
        name: String,
    },
    Rotate {
        id: String,
        password: Option<String>,
    },
    Disable {
        id: String,
    },
    Resume {
        id: String,
    },
    Delete {
        id: String,
    },
}

pub fn managed() -> bool {
    Path::new(ENABLED).is_file()
}

pub fn valid_password(s: &str) -> bool {
    (8..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._~@+=-".contains(&c))
}

fn random_hex() -> String {
    let mut bytes = [0; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_le_bytes(bytes))
}

// Secrets must be recoverable for explicitly requested QR/config exports.
// Keep the encryption key in a separate, root-controlled directory.
fn key() -> Result<LessSafeKey> {
    let bytes = fs::read(KEY)?;
    let key =
        UnboundKey::new(&CHACHA20_POLY1305, &bytes).map_err(|_| anyhow!("invalid device key"))?;
    Ok(LessSafeKey::new(key))
}

fn write_store(path: &Path, key: &LessSafeKey, devices: &[Device], create: bool) -> Result<()> {
    let mut nonce = [0; 12];
    OsRng.fill_bytes(&mut nonce);
    let mut payload = serde_json::to_vec(devices)?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(CONTEXT),
        &mut payload,
    )
    .map_err(|_| anyhow!("device encryption failed"))?;
    let parent = path.parent().context("missing data directory")?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(&nonce)?;
    file.write_all(&payload)?;
    file.as_file().sync_all()?;
    if create {
        file.persist_noclobber(path)?;
    } else {
        file.persist(path)?;
    }
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

fn read_store(path: &Path, key: &LessSafeKey) -> Result<Vec<Device>> {
    let mut data = fs::read(path)?;
    ensure!(
        (28..=65536).contains(&data.len()),
        "bad device store length"
    );
    let (nonce, payload) = data.split_at_mut(12);
    let body = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce.try_into()?),
            Aad::from(CONTEXT),
            payload,
        )
        .map_err(|_| anyhow!("device store unavailable"))?;
    Ok(serde_json::from_slice(body)?)
}

fn read() -> Result<Vec<Device>> {
    read_store(STORE.as_ref(), &key()?)
}

pub fn init() -> Result<()> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let password = line.trim_end_matches(['\r', '\n']);
    ensure!(
        valid_password(password),
        "无法迁移旧密码，请先更换为标准节点密码"
    );
    let device = Device {
        id: DEFAULT.into(),
        name: "默认密码".into(),
        password: password.into(),
        enabled: true,
    };
    write_store(STORE.as_ref(), &key()?, &[device], true)
}

// The root CLI runs this as the panel user. No passwords in process arguments.
pub fn export(any: bool) -> Result<()> {
    let devices = read()?;
    let device = devices
        .iter()
        .find(|d| d.enabled && (any || d.id == DEFAULT))
        .context("没有可用的设备密码")?;
    println!("{}", device.password);
    Ok(())
}

fn change(devices: &mut Vec<Device>, action: Action) -> Result<(String, bool), ApiError> {
    let index = |id: &str| {
        devices
            .iter()
            .position(|d| d.id == id)
            .ok_or(invalid("该设备密码已不存在，请刷新"))
    };
    let mut revoke = false;
    let id = match action {
        Action::Create { name } => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 32 || name.chars().any(char::is_control) {
                return Err(invalid("请输入 1–32 个字符的设备名"));
            }
            if devices.len() >= MAX_DEVICES {
                return Err(invalid("设备密码已达 64 个上限"));
            }
            if devices.iter().any(|d| d.name == name) {
                return Err(invalid("设备名已存在"));
            }
            let id = format!("d-{}", random_hex());
            devices.push(Device {
                id: id.clone(),
                name: name.into(),
                password: random_hex(),
                enabled: true,
            });
            id
        }
        Action::Rotate { id, password } => {
            let i = index(&id)?;
            let password = password
                .filter(|s| !s.is_empty())
                .unwrap_or_else(random_hex);
            if !valid_password(&password) {
                return Err(invalid("设备密码格式不正确"));
            }
            if devices.iter().any(|d| d.password == password) {
                return Err(invalid("请使用未被占用的新密码"));
            }
            devices[i].password = password;
            revoke = devices[i].enabled;
            id
        }
        Action::Disable { id } => {
            let i = index(&id)?;
            revoke = devices[i].enabled;
            devices[i].enabled = false;
            id
        }
        Action::Resume { id } => {
            let i = index(&id)?;
            devices[i].enabled = true;
            id
        }
        Action::Delete { id } => {
            if id == DEFAULT {
                return Err(invalid("默认密码可以停用，不能删除"));
            }
            let i = index(&id)?;
            revoke = devices.remove(i).enabled;
            id
        }
        Action::Enable => return Err(invalid("面板认证已启用")),
    };
    Ok((id, revoke))
}

async fn records() -> Result<Vec<Device>, ApiError> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(internal)?
        .map_err(internal)
}

pub async fn names() -> Result<HashMap<String, String>, ApiError> {
    if !managed() {
        return Ok(HashMap::new());
    }
    Ok(records()
        .await?
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect())
}

pub async fn list(stats: &traffic::Traffic) -> Result<Value, ApiError> {
    if !managed() {
        return Ok(json!({"managed":false,"devices":[]}));
    }
    let items: Vec<Value> = records()
        .await?
        .into_iter()
        .map(|d| json!({"id":d.id,"name":d.name,"enabled":d.enabled,"usage":stats.usage(&d.id)}))
        .collect();
    Ok(json!({"managed":true,"devices":items}))
}

pub async fn edit(stats: &traffic::Traffic, data: Value) -> Result<Value, ApiError> {
    let action: Action = serde_json::from_value(data).map_err(|_| invalid("无效的设备操作"))?;
    if !managed() {
        return match action {
            Action::Enable => helper::request("enable-auth", Value::Null).await,
            _ => Err(invalid("请先启用面板认证")),
        };
    }
    let (id, revoke) = tokio::task::spawn_blocking(move || {
        static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = WRITER.lock().map_err(internal)?;
        let key = key().map_err(internal)?;
        let mut devices = read_store(STORE.as_ref(), &key).map_err(internal)?;
        let result = change(&mut devices, action)?;
        write_store(STORE.as_ref(), &key, &devices, false).map_err(internal)?;
        Ok::<_, ApiError>(result)
    })
    .await
    .map_err(internal)??;
    let mut result = json!({"id":id});
    // /kick sets a single-use flag. Avoid leaving it set on an idle identity.
    if revoke && stats.usage(&id)["online"].as_u64().is_some_and(|n| n > 0) {
        result["kick"] = json!(traffic::kick(&id).await.is_ok());
    }
    Ok(result)
}

pub async fn share(data: Value) -> Result<Value, ApiError> {
    if !managed() {
        return Err(invalid("尚未启用面板认证"));
    }
    let id = data["id"].as_str().ok_or(invalid("请选择设备密码"))?;
    let device = records()
        .await?
        .into_iter()
        .find(|d| d.id == id && d.enabled)
        .ok_or(invalid("该密码不可用，请选择已启用的设备密码"))?;
    helper::request("device-share", Value::String(device.password)).await
}

#[derive(Deserialize)]
struct Login {
    #[serde(rename = "addr")]
    _addr: SocketAddr,
    auth: String,
    #[serde(rename = "tx")]
    _tx: u64,
}

fn verify(devices: &[Device], password: &str) -> Option<String> {
    // Compare fixed-length digests in constant time. Never put auth strings in IDs.
    let candidate = Sha256::digest(password.as_bytes());
    let mut result = None;
    for device in devices {
        if bool::from(candidate.ct_eq(&Sha256::digest(device.password.as_bytes())))
            && device.enabled
        {
            result = Some(device.id.clone());
        }
    }
    result
}

async fn callback(Json(login): Json<Login>) -> Json<Value> {
    let Login { auth, .. } = login;
    let id = if valid_password(&auth) {
        tokio::task::spawn_blocking(move || read().ok().and_then(|rows| verify(&rows, &auth)))
            .await
            .unwrap_or_default()
    } else {
        None
    };
    Json(json!({"ok":id.is_some(),"id":id.unwrap_or_default()}))
}

fn auth_path() -> Result<String> {
    let secret = fs::read_to_string(SECRET)?;
    let secret = secret.trim();
    ensure!(
        secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid auth secret"
    );
    Ok(format!("/auth/{secret}"))
}

pub async fn serve() -> Result<()> {
    ensure!(
        env::var("LISTEN_PID")? == std::process::id().to_string() && env::var("LISTEN_FDS")? == "1",
        "expected one systemd socket"
    );
    // SAFETY: systemd hands this process a single owned file descriptor starting
    // at SD_LISTEN_FDS_START. Only this entry point consumes it, exactly once.
    let listener = unsafe { std::net::TcpListener::from_raw_fd(3) };
    ensure!(
        listener.local_addr()? == ADDRESS.parse::<SocketAddr>()?,
        "unexpected authentication listener"
    );
    listener.set_nonblocking(true)?;
    let path = auth_path()?;
    let app = Router::new()
        .route(&path, post(callback))
        .route(
            &format!("{path}/ready"),
            axum::routing::get(|| async {
                if matches!(tokio::task::spawn_blocking(read).await, Ok(Ok(_))) {
                    axum::http::StatusCode::NO_CONTENT
                } else {
                    axum::http::StatusCode::SERVICE_UNAVAILABLE
                }
            }),
        )
        .layer(DefaultBodyLimit::max(4096));
    axum::serve(tokio::net::TcpListener::from_std(listener)?, app).await?;
    Ok(())
}

pub async fn check() -> Result<()> {
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?
        .get(format!("http://{ADDRESS}{}/ready", auth_path()?))
        .send()
        .await
        .map_err(|e| e.without_url())?;
    ensure!(
        response.status() == reqwest::StatusCode::NO_CONTENT,
        "认证服务未就绪"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy() -> Vec<Device> {
        vec![Device {
            id: DEFAULT.into(),
            name: "默认密码".into(),
            enabled: true,
            password: "Old.node+pass=".into(),
        }]
    }

    #[test]
    fn independent_passwords_rotate_revoke_and_resume_without_changing_ids() {
        let mut rows = legacy();
        let (id, _) = change(
            &mut rows,
            Action::Create {
                name: " 手机 ".into(),
            },
        )
        .unwrap();
        assert!(traffic::credential_id(&id));
        assert_eq!(rows[1].name, "手机");
        let old = rows[1].password.clone();
        assert_eq!(verify(&rows, &old).as_deref(), Some(id.as_str()));
        assert!(
            change(
                &mut rows,
                Action::Rotate {
                    id: id.clone(),
                    password: Some("Old.node+pass=".into())
                }
            )
            .is_err()
        );
        let (_, revoke) = change(&mut rows, Action::Disable { id: id.clone() }).unwrap();
        assert!(revoke && verify(&rows, &old).is_none());
        change(
            &mut rows,
            Action::Rotate {
                id: id.clone(),
                password: Some("new.pass+123".into()),
            },
        )
        .unwrap();
        assert!(verify(&rows, "new.pass+123").is_none());
        change(&mut rows, Action::Resume { id: id.clone() }).unwrap();
        assert!(verify(&rows, &old).is_none());
        assert_eq!(verify(&rows, "new.pass+123").as_deref(), Some(id.as_str()));
        change(&mut rows, Action::Delete { id }).unwrap();
        assert!(verify(&rows, "new.pass+123").is_none());
        assert_eq!(verify(&rows, "Old.node+pass=").as_deref(), Some(DEFAULT));
        change(&mut rows, Action::Disable { id: DEFAULT.into() }).unwrap();
        assert!(verify(&rows, "Old.node+pass=").is_none());
        assert!(change(&mut rows, Action::Delete { id: DEFAULT.into() }).is_err());
    }

    #[test]
    fn validates_credentials_on_both_sides_of_helper_boundary() {
        for name in [" ", "默认密码", "ab\ncd", &"名".repeat(33)] {
            assert!(change(&mut legacy(), Action::Create { name: name.into() }).is_err());
        }
        for password in [
            "",
            "short",
            "longenough\n",
            "bad';example",
            &"z".repeat(129),
        ] {
            assert!(!valid_password(password));
            assert!(helper::validate("device-share", &json!(password)).is_err());
        }
        assert!(helper::validate("device-share", &json!("ok.abc+def@")).is_ok());
        assert!(helper::validate("enable-auth", &json!({"url":"http://example.org"})).is_err());
        assert!(
            serde_json::from_value::<Action>(json!({"action":"create","name":"x","id":"user"}))
                .is_err()
        );
    }

    #[test]
    fn store_round_trips_without_plaintext_and_detects_wrong_keys_or_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.bin");
        let make_key =
            |byte| LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &[byte; 32]).unwrap());
        let key = make_key(1);
        let rows = legacy();
        write_store(&path, &key, &rows, true).unwrap();
        assert!(write_store(&path, &key, &rows, true).is_err());
        assert_eq!(
            read_store(&path, &key).unwrap()[0].password,
            rows[0].password
        );
        assert!(read_store(&path, &make_key(2)).is_err());
        let bytes = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(&rows[0].password));
        write_store(&path, &key, &rows, false).unwrap();
        let mut rewritten = fs::read(&path).unwrap();
        assert_ne!(bytes, rewritten);
        rewritten[13] ^= 1;
        fs::write(&path, rewritten).unwrap();
        assert!(read_store(&path, &key).is_err());
    }
}
