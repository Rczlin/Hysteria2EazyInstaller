use crate::{ApiError, internal, invalid};
use anyhow::{Context, Result, bail, ensure};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    process::Command,
    sync::Semaphore,
    time::timeout,
};

const SOCKET: &str = "/run/hy2-helper/control";
const BRIDGE: &str = include_str!("control.sh");
const LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    port: String,
    hop: u32,
    sni: String,
    masquerade: String,
    bandwidth: u32,
    password: String,
    reissue: bool,
}

fn port(v: &str) -> Option<u16> {
    if v.starts_with('0') || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

fn domain(v: &str) -> bool {
    v.len() <= 253
        && v.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

fn valid_site(site: &str) -> bool {
    if site.is_empty() {
        return true;
    }
    let (server, path) = site.split_once('/').unwrap_or((site, ""));
    let host = match server.split_once(':') {
        Some((host, p)) if port(p).is_some() => host,
        Some(_) => return false,
        None => server,
    };
    site.len() <= 1024
        && domain(host)
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._~/%-".contains(&c))
}

// The helper is a privilege boundary. Validate here regardless of what the UI accepts.
fn action(op: &str, data: &Value) -> Result<(String, Option<Settings>)> {
    match op {
        "config" | "install" if !data.is_null() => {
            let s: Settings = serde_json::from_value(data.clone())?;
            let valid_port = match s.port.split_once('-') {
                Some((a, b)) => matches!((port(a),port(b)),(Some(a),Some(b)) if a<b),
                None => port(&s.port).is_some(),
            };
            ensure!(
                valid_port && s.hop >= 5 && domain(&s.sni) && valid_site(&s.masquerade),
                "invalid settings"
            );
            ensure!(
                s.password.is_empty() || crate::devices::valid_password(&s.password),
                "invalid password"
            );
            if op == "install" {
                ensure!(
                    !s.reissue,
                    "cannot reissue a certificate during installation"
                );
                Ok(("install".into(), Some(s)))
            } else {
                Ok(("apply".into(), Some(s)))
            }
        }
        "sources" | "enable-auth" if data.is_null() => Ok((op.into(), None)),
        "device-share" if data.as_str().is_some_and(crate::devices::valid_password) => {
            Ok((op.into(), None))
        }
        "config" | "status" | "logs" | "share" | "diagnose" => Ok((op.into(), None)),
        "service" => match data["action"].as_str() {
            Some(a @ ("start" | "stop" | "restart" | "backup" | "restore" | "update-core")) => {
                Ok((a.into(), None))
            }
            Some("update-panel")
                if data.as_object().is_some_and(|o| o.len() == 2)
                    && data["version"].as_str().is_some_and(|v| {
                        crate::updates::revision(v, 12) && v != crate::VERSION
                    }) =>
            {
                Ok(("update-panel".into(), None))
            }
            _ => bail!("invalid service action"),
        },
        _ => bail!("unknown method"),
    }
}

pub(super) fn validate(op: &str, data: &Value) -> Result<()> {
    action(op, data).map(drop)
}

pub async fn request(op: &str, data: Value) -> Result<Value, ApiError> {
    validate(op, &data).map_err(|_| {
        if op == "service" {
            invalid("操作或目标版本无效，请重新检查更新。")
        } else {
            invalid("请检查端口、跳跃间隔、SNI、密码和伪装地址")
        }
    })?;
    let mut socket = UnixStream::connect(SOCKET).await.map_err(internal)?;
    socket
        .write_all(&serde_json::to_vec(&(op, data)).map_err(internal)?)
        .await
        .map_err(internal)?;
    socket.shutdown().await.map_err(internal)?;
    let mut bytes = Vec::new();
    timeout(
        Duration::from_secs(390),
        socket.take(LIMIT + 1).read_to_end(&mut bytes),
    )
    .await
    .map_err(internal)?
    .map_err(internal)?;
    let reply: Value = serde_json::from_slice(&bytes).map_err(internal)?;
    if let Some(code) = reply["failure"].as_u64() {
        let msg = match code {
            10 => "未找到可用的节点配置，请刷新面板查看安装状态。",
            11 => "证书无效或无法获取节点地址，已取消导出",
            12 => "UDP 端口被占用，请更换端口",
            13 => "应用失败，已恢复原配置",
            14 => "恢复未完成，请通过 SSH 执行 hy2 diag",
            15 => "配置正在变更，请稍后再试",
            16 => "下载或校验失败，请检查服务器到 GitHub 的网络连接后重试。",
            17 => "没有可用的配置备份",
            18 => "节点含自定义配置或与脚本参数不一致。为保护原有设置，请在服务器上编辑配置。",
            19 => "读取节点连接记录失败，请检查系统日志服务和访问权限。",
            20 => "请先备份自定义脚本，再用最新版安装脚本的菜单 6 更新 hy2 命令。",
            21 => "启用失败，请检查本机 TCP 19998、认证服务和节点配置。",
            22 => "节点密码由面板认证管理，请前往设备密码页面。",
            23 => "备份的认证模式与当前模式不同，已取消恢复，避免重新启用旧密码。",
            24 => "检测到节点文件、服务或同名账户，已停止安装以保护原有数据。请刷新页面检查。",
            25 => "节点安装失败，请检查服务日志、文件权限及防火墙设置后重试。",
            26 => {
                "本机 TCP 19998 或 19999 已被占用，或本机认证服务启动失败。请检查端口和服务日志。"
            }
            27 => "GitHub 发布版本已变化，请重新检查更新后再试。",
            28 => "面板升级任务无法启动，请检查 hy2-panel-upgrade 日志。",
            124 => "下载或安装超时，请刷新页面确认节点状态后重试。",
            _ => "操作失败，请检查 hy2-helper 服务日志",
        };
        let status = match code {
            10 | 12 | 15 | 17 | 18 | 20 | 22 | 23 | 24 | 26 | 27 => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        return Err(ApiError(status, msg));
    }
    Ok(reply)
}

async fn execute(op: &str, data: Value) -> Result<Value> {
    let (name, settings) = action(op, &data)?;
    if name == "sources" {
        // Only the helper can read the journal. Never forward raw entries to the panel.
        return Ok(crate::sources::journal()
            .await
            .unwrap_or_else(|_| json!({"failure":19})));
    }
    // GNU timeout signals the process group; allow the EXIT trap to roll back.
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .args([
            "-k",
            "15s",
            "370s",
            "/bin/bash",
            "-c",
            BRIDGE,
            "hy2-control",
            &name,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    if name == "update-panel" {
        let version = data["version"].as_str().context("missing update target")?;
        stdin.write_all(format!("{version}\n").as_bytes()).await?;
    } else if name == "device-share" {
        stdin
            .write_all(data.as_str().context("missing device password")?.as_bytes())
            .await?;
        stdin.write_all(b"\n").await?;
    } else if let Some(s) = settings {
        // Secrets never appear in command arguments or the journal.
        let input = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            s.port, s.hop, s.sni, s.masquerade, s.bandwidth, s.password, s.reissue
        );
        stdin.write_all(input.as_bytes()).await?;
    }
    drop(stdin);
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() <= LIMIT as usize, "response too large");
    let status = child.wait().await?;
    if !status.success() {
        return Ok(json!({"failure":status.code().unwrap_or(1)}));
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut fields = text.split_terminator('\0');
    let mut next = || fields.next().context("missing response field");
    Ok(match name.as_str() {
        "status" => {
            let mut status = json!({"active":next()?=="active","enabled":next()?=="enabled","since":next()?,"version":next()?,"port":next()?,"sni":next()?,"pinSHA256":next()?,"backup":next()?=="yes"});
            let phase = next()?;
            status["installed"] = json!(phase == "installed");
            status["installing"] = json!(phase == "installing");
            status["installBlocked"] = json!(phase == "blocked");
            status
        }
        "config" => {
            json!({"port":next()?,"hop":next()?.parse::<u32>()?,"sni":next()?,"masquerade":next()?,"bandwidth":next()?.parse::<u32>()?,"managed":crate::devices::managed()})
        }
        "share" | "device-share" => {
            json!({"url":next()?,"official":next()?,"yaml":next()?,"json":next()?,"clash":next()?,"pinSHA256":next()?})
        }
        "logs" | "diagnose" => json!({"text":text}),
        _ => json!({}),
    })
}

async fn handle(mut stream: UnixStream) -> Result<()> {
    let mut buf = Vec::new();
    timeout(
        Duration::from_secs(3),
        (&mut stream).take(16384).read_to_end(&mut buf),
    )
    .await??;
    let (op, data): (String, Value) = serde_json::from_slice(&buf)?;
    let reply = match execute(&op, data).await {
        Ok(v) => v,
        Err(_) => {
            eprintln!("HY2 管理请求无效或执行失败");
            json!({"failure":1})
        }
    };
    timeout(
        Duration::from_secs(5),
        stream.write_all(&serde_json::to_vec(&reply)?),
    )
    .await??;
    Ok(())
}

pub async fn run() -> Result<()> {
    // An upgrade launched by a pre-Web-install CLI only replaces the binary.
    // Bring recognized legacy scripts forward as well. This private operation
    // is not accepted on the helper socket. A fresh install already holds the
    // configuration lock and installs the matching script itself.
    let _ = Command::new("/bin/bash")
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .args(["-c", BRIDGE, "hy2-control", "sync-cli"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .await;
    match fs::remove_file(SOCKET) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let listener = UnixListener::bind(SOCKET)?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o660))?;
    let slots = Arc::new(Semaphore::new(4));
    loop {
        let permit = slots.clone().acquire_owned().await?;
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handle(stream).await;
        });
    }
}
