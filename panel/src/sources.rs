use crate::{ApiError, helper, internal, invalid};
use anyhow::{Result, ensure};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    net::{IpAddr, SocketAddr},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const KNOWN: &str = "/var/lib/hy2-panel/known-sources.json";
const MAX_KNOWN: usize = 256;
const MAX_EVENTS: usize = 2000;
const JOURNAL_BYTES: u64 = 8 * 1024 * 1024;

// Only parse HY2's post-authentication event. A forwarded request, a client-supplied
// string in an error or a disconnect must never be treated as a successful login.
fn connected(message: &str) -> Option<(SocketAddr, Option<String>)> {
    let message = message.trim();
    let fields: Value = if message.starts_with('{') {
        let row: Value = serde_json::from_str(message).ok()?;
        if row["msg"] != "client connected" || row["level"] != "info" {
            return None;
        }
        row
    } else {
        // zap's console encoder colors the level even under systemd.
        let (prefix, fields) = message.split_at(message.find('{')?);
        let mut words = prefix.split_whitespace();
        let timestamp = words.next()?;
        chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
        let level = words.next()?;
        if !matches!(level, "INFO" | "\x1b[34mINFO\x1b[0m") || !words.eq(["client", "connected"]) {
            return None;
        }
        serde_json::from_str(fields).ok()?
    };
    let credential = fields["id"]
        .as_str()
        .filter(|id| crate::traffic::credential_id(id))
        .map(str::to_owned);
    Some((fields["addr"].as_str()?.parse().ok()?, credential))
}

fn event(line: &[u8]) -> Option<Value> {
    let entry: Value = serde_json::from_slice(line).ok()?;
    let time = entry["__REALTIME_TIMESTAMP"]
        .as_str()?
        .parse::<u64>()
        .ok()?
        / 1000;
    let bytes;
    let message = match &entry["MESSAGE"] {
        Value::String(text) => text.as_str(),
        // Journal JSON can represent control characters (including ANSI) as bytes.
        Value::Array(values) => {
            bytes = values
                .iter()
                .map(|b| u8::try_from(b.as_u64()?).ok())
                .collect::<Option<Vec<_>>>()?;
            std::str::from_utf8(&bytes).ok()?
        }
        _ => return None,
    };
    let (peer, credential) = connected(message)?;
    let ip = peer.ip().to_canonical();
    let mut row = json!({"ip":ip,"port":peer.port(),"time":time,"local":ip.is_loopback()});
    if let Some(id) = credential {
        row["credential"] = json!(id);
    }
    Some(row)
}

fn parse_journal(bytes: &[u8]) -> Value {
    let mut events = Vec::new();
    let mut skipped = 0;
    let mut truncated = false;
    for (index, line) in bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .enumerate()
    {
        if index >= MAX_EVENTS {
            truncated = true;
            break;
        }
        match event(line) {
            Some(row) => events.push(row),
            None => skipped += 1,
        }
    }
    json!({"events":events,"truncated":truncated,"skipped":skipped})
}

// Fixed arguments, trusted systemd unit metadata, no user-controlled filters.
// --reverse makes the most recent events survive the result cap.
pub async fn journal() -> Result<Value> {
    let mut child = Command::new("/usr/bin/journalctl")
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .args([
            "--no-pager",
            "--quiet",
            "--reverse",
            "--since=-7days",
            "--output=json",
            "--output-fields=MESSAGE",
            "--grep=client connected",
            "_SYSTEMD_UNIT=hysteria-server.service",
        ])
        .arg(format!("--lines={}", MAX_EVENTS + 1))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap().take(JOURNAL_BYTES + 1);
    let mut stderr = child.stderr.take().unwrap().take(4096);
    let (mut bytes, mut errors) = (Vec::new(), Vec::new());
    let status = timeout(Duration::from_secs(8), async {
        tokio::try_join!(
            stdout.read_to_end(&mut bytes),
            stderr.read_to_end(&mut errors)
        )?;
        ensure!(
            bytes.len() <= JOURNAL_BYTES as usize && errors.is_empty(),
            "journal read failed"
        );
        Ok::<_, anyhow::Error>(child.wait().await?)
    })
    .await??;
    // journalctl --grep exits with 1 and no diagnostic when there are no matches.
    ensure!(
        status.success() || (status.code() == Some(1) && bytes.is_empty()),
        "journal failed"
    );
    Ok(parse_journal(&bytes))
}

fn known(path: &Path) -> Result<BTreeSet<IpAddr>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(e.into()),
    }
}

pub async fn snapshot() -> Result<Value, ApiError> {
    let mut view = helper::request("sources", Value::Null).await?;
    let names = crate::devices::names().await?;
    if let Some(events) = view["events"].as_array_mut() {
        for entry in events {
            let Some(fields) = entry.as_object_mut() else {
                continue;
            };
            if let Some(Value::String(id)) = fields.remove("credential") {
                if let Some(name) = names.get(&id) {
                    fields.insert("device".into(), json!(name));
                } else if id != "user" {
                    fields.insert("device".into(), json!("已删除的设备密码"));
                }
            }
        }
    }
    let addresses = tokio::task::spawn_blocking(|| known(KNOWN.as_ref()))
        .await
        .map_err(internal)?
        .map_err(internal)?;
    view["known"] = json!(addresses);
    view["now"] = json!(Utc::now().timestamp_millis());
    Ok(view)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    ip: IpAddr,
    known: bool,
}

fn save(path: &Path, mark: Mark) -> Result<Value, ApiError> {
    // Multiple panel sessions can mark different IPs concurrently. Readers always
    // see a complete file via atomic rename, including across panel upgrades.
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().map_err(internal)?;
    let mut addresses = known(path).map_err(internal)?;
    let ip = mark.ip.to_canonical();
    if mark.known {
        addresses.insert(ip);
        if addresses.len() > MAX_KNOWN {
            return Err(invalid("常用地址已达 256 个，请先移除不再使用的地址"));
        }
    } else {
        addresses.remove(&ip);
    }
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap()).map_err(internal)?;
    tmp.write_all(&serde_json::to_vec(&addresses).map_err(internal)?)
        .map_err(internal)?;
    tmp.as_file().sync_all().map_err(internal)?;
    tmp.persist(path).map_err(internal)?;
    Ok(json!({}))
}

pub async fn mark(data: Value) -> Result<Value, ApiError> {
    let mark: Mark = serde_json::from_value(data).map_err(|_| invalid("请输入有效的来源 IP"))?;
    tokio::task::spawn_blocking(move || save(KNOWN.as_ref(), mark))
        .await
        .map_err(internal)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(message: Value) -> String {
        json!({"__REALTIME_TIMESTAMP":"1798703013507085", "MESSAGE":message}).to_string() + "\n"
    }

    #[test]
    fn only_returns_the_peer_and_journal_time_for_unknown_ids() {
        let msg = "2026-12-31T08:00:00+08:00\t\x1b[34mINFO\x1b[0m\tclient connected\t{\"addr\":\"[2001:db8::4]:4321\",\"id\":\"secret\",\"tx\":100}";
        for message in [json!(msg), json!(msg.as_bytes())] {
            assert_eq!(
                event(entry(message).as_bytes()),
                Some(json!({
                    "ip":"2001:db8::4", "port":4321, "time":1798703013507_i64, "local":false
                }))
            );
        }
        let msg = json!({"level":"info", "msg":"client connected", "addr":"[::ffff:127.0.0.1]:1234", "time":1});
        let row = event(entry(json!(msg.to_string())).as_bytes()).unwrap();
        assert_eq!(row["ip"], "127.0.0.1");
        assert_eq!(row["local"], true);
        assert_eq!(row["time"], 1798703013507_i64);
    }

    #[test]
    fn keeps_only_recognized_credential_ids_for_device_lookup() {
        for id in [
            "user",
            "d-0123456789abcdef0123456789abcdef",
            "d-not-a-device",
        ] {
            let msg =
                json!({"level":"info", "msg":"client connected", "addr":"192.0.2.1:9000", "id":id});
            let row = event(entry(json!(msg.to_string())).as_bytes()).unwrap();
            if id == "d-not-a-device" {
                assert!(row.get("credential").is_none());
            } else {
                assert_eq!(row["credential"], id);
            }
        }
    }

    #[test]
    fn ignores_failures_disconnections_and_destination_addresses() {
        for text in [
            r#"2026-12-31T08:00:00Z INFO client disconnected {"addr":"192.0.2.4:132"}"#,
            r#"2026-12-31T08:00:00Z WARN client connected {"addr":"192.0.2.4:132"}"#,
            r#"2026-12-31T08:00:00Z INFO client connected {"reqAddr":"192.0.2.4:132"}"#,
            r#"{"msg":"TCP error","level":"error","error":"client connected","addr":"192.0.2.4:132"}"#,
            r#"{"msg":"client connected","level":"info","addr":"example.com:132"}"#,
        ] {
            assert!(connected(text).is_none());
        }
        let view = parse_journal(b"{\"MESSAGE\":null}\nnot json\n");
        assert_eq!(view["skipped"], 2);
        assert_eq!(view["events"], json!([]));
        assert_eq!(parse_journal(b"")["skipped"], 0);
    }

    #[test]
    fn limits_the_history_and_reports_incomplete_results() {
        let line = entry(json!(
            r#"2026-12-31T08:00:00Z INFO client connected {"addr":"192.0.2.4:132"}"#
        ));
        let input = line.repeat(MAX_EVENTS + 1);
        let result = parse_journal(input.as_bytes());
        assert_eq!(result["events"].as_array().unwrap().len(), MAX_EVENTS);
        assert_eq!(result["truncated"], true);
        assert!(result.to_string().len() < 1024 * 1024);
        assert!(helper::validate("sources", &Value::Null).is_ok());
        assert!(helper::validate("sources", &json!({"unit":"other"})).is_err());
    }

    #[test]
    fn known_ips_survive_reload_and_can_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.json");
        assert!(known(&path).unwrap().is_empty());
        assert!(serde_json::from_value::<Mark>(json!({"ip":"any","known":true})).is_err());
        let ip = "192.0.2.5".parse().unwrap();
        for addr in [ip, "::ffff:192.0.2.5".parse().unwrap()] {
            save(
                &path,
                Mark {
                    ip: addr,
                    known: true,
                },
            )
            .unwrap();
        }
        assert_eq!(known(&path).unwrap(), BTreeSet::from([ip]));
        save(&path, Mark { ip, known: false }).unwrap();
        assert!(known(&path).unwrap().is_empty());
    }
}
