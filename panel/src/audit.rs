//! Panel password checks only. No request bodies, raw headers or session data cross this boundary.
use crate::ApiError;
use anyhow::Result;
use axum::http::{HeaderMap, StatusCode, header};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    net::IpAddr,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const PATH: &str = "/var/lib/hy2-panel/login-audit.db";
const DAYS: i64 = 30;
const RETENTION: i64 = DAYS * 86_400_000;
const SUCCESS_LIMIT: usize = 1000;
const OTHER_LIMIT: usize = 2000;
const PENDING_LIMIT: usize = 256;

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
pub struct Client {
    ip: IpAddr,
    secure: bool,
    browser: &'static str,
    os: &'static str,
}

impl Client {
    pub fn new(ip: IpAddr, headers: &HeaderMap, secure: bool) -> Self {
        let ua = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        let ua = &ua[..ua.len().min(512)]; // HeaderValue::to_str only accepts visible ASCII.
        let label = |patterns: &[(&str, &'static str)]| {
            patterns
                .iter()
                .find_map(|(needle, name)| ua.contains(needle).then_some(*name))
                .unwrap_or("未知")
        };
        let browser = label(&[
            ("Edg/", "Edge"),
            ("EdgA/", "Edge"),
            ("EdgiOS/", "Edge"),
            ("OPR/", "Opera"),
            ("SamsungBrowser/", "Samsung Internet"),
            ("Firefox/", "Firefox"),
            ("FxiOS/", "Firefox"),
            ("Chrome/", "Chrome"),
            ("CriOS/", "Chrome"),
            ("Safari/", "Safari"),
        ]);
        let os = label(&[
            ("Android", "Android"),
            ("iPhone", "iOS"),
            ("iPad", "iPadOS"),
            ("iPod", "iOS"),
            ("Windows", "Windows"),
            ("Macintosh", "macOS"),
            ("CrOS", "ChromeOS"),
            ("Linux", "Linux"),
        ]);
        Self {
            ip: ip.to_canonical(),
            secure,
            browser,
            os,
        }
    }
}

struct Event {
    time: i64,
    client: Client,
    result: &'static str,
    count: u32,
}

pub struct Audit {
    path: PathBuf,
    pending: Mutex<HashMap<(Client, i64), Event>>,
    writer: Arc<tokio::sync::Mutex<()>>,
    degraded: AtomicBool,
}

impl Audit {
    fn new(path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            path,
            pending: Default::default(),
            writer: Default::default(),
            degraded: AtomicBool::new(false),
        })
    }

    pub fn start() -> Arc<Self> {
        let audit = Self::new(PATH.into());
        let worker = Arc::clone(&audit);
        tokio::spawn(async move {
            let mut cleanup = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tokio::select! {
                    _ = cleanup.tick() => (),
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                        if worker.pending.lock().unwrap().is_empty() { continue; }
                    }
                }
                let _ = worker.flush(None, false).await;
            }
        });
        audit
    }

    pub async fn record(self: &Arc<Self>, client: Client, status: StatusCode) {
        let result = match status {
            StatusCode::OK => "success",
            StatusCode::UNAUTHORIZED => "failed",
            StatusCode::TOO_MANY_REQUESTS => "limited",
            _ => "error",
        };
        let time = Utc::now().timestamp_millis();
        let event = Event {
            time,
            client,
            result,
            count: 1,
        };
        if status == StatusCode::TOO_MANY_REQUESTS {
            // Keep rejected requests cheap, even if storage stalls.
            let mut pending = self.pending.lock().unwrap();
            let key = (client, time / 60_000);
            if let Some(previous) = pending.get_mut(&key) {
                previous.time = previous.time.max(time);
                previous.count = previous.count.saturating_add(1);
            } else if pending.len() < PENDING_LIMIT {
                pending.insert(key, event);
            } else {
                self.mark_degraded();
            }
        } else {
            // A storage failure must not change the outcome of authentication.
            let _ = self.flush(Some(event), false).await;
        }
    }

    fn mark_degraded(&self) {
        if !self.degraded.swap(true, Ordering::Relaxed) {
            eprintln!("登录审计写入异常或队列已满，记录可能不完整，请检查面板数据目录和磁盘空间");
        }
    }

    pub async fn snapshot(self: &Arc<Self>) -> Result<Value, ApiError> {
        self.flush(None, true).await
    }

    async fn flush(self: &Arc<Self>, event: Option<Event>, read: bool) -> Result<Value, ApiError> {
        let guard = self.writer.clone().lock_owned().await;
        let audit = Arc::clone(self);
        let result = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let batch = std::mem::take(&mut *audit.pending.lock().unwrap());
            let result = store(
                &audit.path,
                batch.into_values().chain(event),
                Utc::now().timestamp_millis(),
                read,
            );
            if result.is_err() {
                audit.mark_degraded();
            }
            result
        })
        .await;
        match result {
            Ok(Ok(mut data)) => {
                if read {
                    data["degraded"] = json!(self.degraded.load(Ordering::Relaxed));
                }
                Ok(data)
            }
            _ => {
                self.mark_degraded();
                Err(ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "无法读取登录审计，请检查面板数据目录和磁盘空间",
                ))
            }
        }
    }
}

fn store(
    path: &Path,
    events: impl IntoIterator<Item = Event>,
    now: i64,
    read: bool,
) -> Result<Value> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_millis(500))?;
    let tx = db.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS logins (
        time INTEGER NOT NULL, ip TEXT NOT NULL, result TEXT NOT NULL,
        browser TEXT NOT NULL, os TEXT NOT NULL, secure INTEGER NOT NULL, count INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS by_time ON logins(time);
    CREATE UNIQUE INDEX IF NOT EXISTS per_minute ON logins(ip,browser,os,secure,time/60000)
        WHERE result='limited';",
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO logins(time,ip,result,browser,os,secure,count)
            VALUES(?,?,?,?,?,?,?) ON CONFLICT DO UPDATE SET
            time=max(time,excluded.time), count=count+excluded.count",
        )?;
        for e in events {
            let c = e.client;
            insert.execute(params![
                e.time,
                c.ip.to_string(),
                e.result,
                c.browser,
                c.os,
                c.secure,
                e.count
            ])?;
        }
    }
    tx.execute("DELETE FROM logins WHERE time < ?", [now - RETENTION])?;
    // A flood of rejected attempts must never evict the successful logins.
    for (success, limit) in [(true, SUCCESS_LIMIT), (false, OTHER_LIMIT)] {
        tx.execute(
            "DELETE FROM logins WHERE rowid IN (
            SELECT rowid FROM logins WHERE (result='success')=?
            ORDER BY time DESC, rowid DESC LIMIT -1 OFFSET ?)",
            params![success, limit],
        )?;
    }
    tx.commit()?;
    if !read {
        return Ok(Value::Null);
    }
    let mut query = db.prepare(
        "SELECT time,ip,result,browser,os,secure,count FROM logins ORDER BY time DESC, rowid DESC",
    )?;
    let events = query.query_map([], |row| Ok(json!({
        "time":row.get::<_,i64>(0)?, "ip":row.get::<_,String>(1)?, "result":row.get::<_,String>(2)?,
        "browser":row.get::<_,String>(3)?, "os":row.get::<_,String>(4)?, "secure":row.get::<_,bool>(5)?,
        "count":row.get::<_,i64>(6)?,
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let successes = events.iter().filter(|e| e["result"] == "success").count();
    let truncated = successes >= SUCCESS_LIMIT || events.len() - successes >= OTHER_LIMIT;
    Ok(json!({"now":now,"days":DAYS,"events":events,"truncated":truncated}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn client() -> Client {
        let mut h = HeaderMap::new();
        h.insert(
            "user-agent",
            "Mozilla/5.0 (iPhone) AppleWebKit/605.1 CriOS/122.0 Safari/604.1 PrivateAgent"
                .parse()
                .unwrap(),
        );
        h.insert("cookie", "hy2_session=private-token".parse().unwrap());
        Client::new("::ffff:192.0.2.1".parse().unwrap(), &h, true)
    }

    #[tokio::test]
    async fn login_results_survive_reopening_without_raw_headers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let audit = Audit::new(path.clone());
        for status in [
            StatusCode::OK,
            StatusCode::UNAUTHORIZED,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::TOO_MANY_REQUESTS,
        ] {
            audit.record(client(), status).await;
        }
        let first = audit.snapshot().await.unwrap();
        let next = Audit::new(path.clone()).snapshot().await.unwrap();
        assert_eq!(next["events"], first["events"]);
        assert_eq!(next["degraded"], false);
        assert_eq!(next["truncated"], false);
        let rows = next["events"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["result"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["limited", "error", "failed", "success"]
        );
        assert_eq!(rows[0]["ip"], "192.0.2.1");
        assert_eq!(rows[0]["browser"], "Chrome");
        assert_eq!(rows[0]["os"], "iOS");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let bytes = fs::read(&path).unwrap();
        for marker in ["Mozilla", "PrivateAgent", "private-token"] {
            assert!(!bytes.windows(marker.len()).any(|s| s == marker.as_bytes()));
        }
    }

    #[test]
    fn throttle_buckets_merge_across_writes_but_not_minutes_or_clients() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let limited = |time, client| Event {
            time,
            client,
            result: "limited",
            count: 1,
        };
        store(&path, [limited(60_001, client())], 60_001, false).unwrap();
        let other = Client {
            os: "Android",
            ..client()
        };
        let snapshot = store(
            &path,
            [
                limited(120_000, client()),
                limited(119_999, client()),
                limited(66_000, other),
            ],
            120_000,
            true,
        )
        .unwrap();
        let events = snapshot["events"].as_array().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1]["time"], 119_999);
        assert_eq!(events[1]["count"], 2);
        assert_eq!(events[2]["os"], "Android");
    }

    #[test]
    fn expiry_and_capacity_are_independent_for_successful_logins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.db");
        let now = RETENTION + 100_000;
        let rows = |limit, result| {
            (0..=limit).map(move |i| Event {
                time: now - i as i64,
                client: client(),
                result,
                count: 1,
            })
        };
        let data = store(
            &path,
            rows(SUCCESS_LIMIT, "success").chain(rows(OTHER_LIMIT, "failed")),
            now,
            true,
        )
        .unwrap();
        assert_eq!(data["truncated"], true);
        let events = data["events"].as_array().unwrap();
        assert_eq!(events.len(), SUCCESS_LIMIT + OTHER_LIMIT);
        assert_eq!(
            events.iter().filter(|e| e["result"] == "success").count(),
            SUCCESS_LIMIT
        );
        assert_eq!(events.last().unwrap()["time"], now - OTHER_LIMIT as i64 + 1);
        let expired = store(&path, [], now + RETENTION + 1, true).unwrap();
        assert_eq!(expired["events"], json!([]));
        assert_eq!(expired["truncated"], false);
    }

    #[tokio::test]
    async fn unavailable_storage_and_full_buffers_report_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing/audit.db");
        let audit = Audit::new(path.clone());
        audit.record(client(), StatusCode::OK).await;
        assert!(audit.snapshot().await.is_err());
        fs::create_dir(path.parent().unwrap()).unwrap();
        assert_eq!(audit.snapshot().await.unwrap()["degraded"], true);
        let audit = Audit::new(path);
        for i in 0..=PENDING_LIMIT {
            let client = Client {
                ip: std::net::Ipv4Addr::from(i as u32).into(),
                ..client()
            };
            audit.record(client, StatusCode::TOO_MANY_REQUESTS).await;
        }
        assert_eq!(audit.pending.lock().unwrap().len(), PENDING_LIMIT);
        assert_eq!(audit.snapshot().await.unwrap()["degraded"], true);
    }
}
