mod history;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, RwLock, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{Client, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const SECRET_PATH: &str = "/etc/hy2-panel/stats.secret";
const DATABASE_PATH: &str = "/var/lib/hy2-panel/traffic.db";
const TRAFFIC_URL: &str = "http://127.0.0.1:19999/traffic";
const ONLINE_URL: &str = "http://127.0.0.1:19999/online";
const STREAMS_URL: &str = "http://127.0.0.1:19999/dump/streams";
const KICK_URL: &str = "http://127.0.0.1:19999/kick";
const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
const SAVE_INTERVAL: Duration = Duration::from_secs(30);
const STALE_AFTER: Duration = Duration::from_secs(12);
const LIVE_SECONDS: i64 = 360;
const LIVE_POINTS: usize = LIVE_SECONDS as usize / SAMPLE_INTERVAL.as_secs() as usize + 1;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct HistoryRange {
    start: i64,
    end: i64,
    #[serde(default)]
    after: String,
}

impl HistoryRange {
    fn parse(data: Value, now: i64) -> Result<Self, crate::ApiError> {
        if let Some(span) = data.get("live").and_then(Value::as_i64) {
            if !(5..=360).contains(&span) {
                return Err(crate::invalid("无效的实时图表时长"));
            }
            return Ok(Self {
                start: now - span,
                end: now,
                after: String::new(),
            });
        }
        let mut range: Self =
            serde_json::from_value(data).map_err(|_| crate::invalid("无效的流量查询参数"))?;
        if range.end.saturating_sub(range.start) > history::RETENTION_SECONDS
            || range.after.len() > 253
        {
            return Err(crate::invalid("请查询最近 180 天内的流量"));
        }
        // The rolling window can advance between selecting a preset and receiving it.
        range.start = range.start.max(now - history::RETENTION_SECONDS);
        range.end = range.end.min(now);
        if range.start >= range.end {
            return Err(crate::invalid("请选择最近 180 天内的有效时段"));
        }
        Ok(range)
    }
}

pub(crate) async fn history_range(data: Value) -> Result<Value, crate::ApiError> {
    let now = Utc::now().timestamp() + 1;
    let range = HistoryRange::parse(data, now)?;
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let db = Connection::open_with_flags(DATABASE_PATH, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_millis(250))?;
        history::query(&db, range.start, range.end, &range.after, now)
    })
    .await
    .map_err(crate::internal)?
    .map_err(crate::internal)
}

/// A cheap, clonable handle. Snapshots never perform network or database I/O.
#[derive(Clone)]
pub struct Traffic {
    state: Arc<RwLock<State>>,
}

/// Call once from inside the panel's Tokio runtime.
pub fn start() -> Traffic {
    let traffic = Traffic {
        state: Arc::new(RwLock::new(State::default())),
    };
    tokio::spawn(collect(Arc::downgrade(&traffic.state)));
    traffic
}

impl Traffic {
    pub fn snapshot(&self) -> Value {
        self.state
            .read()
            .expect("traffic state lock poisoned")
            .snapshot(Utc::now(), Instant::now())
    }

    pub fn usage(&self, id: &str) -> Value {
        self.state
            .read()
            .expect("traffic state lock poisoned")
            .usage(id, Instant::now())
    }
}

pub(crate) fn credential_id(id: &str) -> bool {
    id == "user"
        || id.strip_prefix("d-").is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

// Hysteria's traffic logger is already client-relative: tx is upload and rx is
// download, unlike the server bandwidth configuration's tx/rx convention.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
struct Counters {
    tx: u64,
    rx: u64,
}

#[derive(Default)]
struct Usage {
    up: u64,
    down: u64,
    dirty: bool,
}

impl Usage {
    fn add(&mut self, up: u64, down: u64) {
        self.up = self.up.saturating_add(up);
        self.down = self.down.saturating_add(down);
        self.dirty = true;
    }
}

struct Sample {
    counters: HashMap<String, Counters>,
    online: u64,
    connections: HashMap<String, u64>,
}

impl Sample {
    fn new(
        counters: HashMap<String, Counters>,
        mut connections: HashMap<String, u64>,
    ) -> Result<Self> {
        let online = connections
            .values()
            .try_fold(0_u64, |total, count| total.checked_add(*count))
            .context("online connection count overflow")?;
        // Custom HY2 accounts still contribute to global totals. Only keep
        // individual metrics for identifiers issued by this panel.
        connections.retain(|id, _| credential_id(id));
        Ok(Self {
            counters,
            online,
            connections,
        })
    }
}

#[derive(Serialize)]
struct LivePoint {
    time: i64,
    up: f64,
    down: f64,
}

#[derive(Default)]
struct State {
    baseline: Option<HashMap<String, Counters>>,
    invocation: Option<String>,
    last_sample: Option<Instant>,
    rates: Option<(f64, f64, f64)>, // up/s, down/s, elapsed seconds
    online: u64,
    connections: HashMap<String, u64>,
    by_credential: HashMap<String, Usage>,
    days: BTreeMap<NaiveDate, Usage>,
    total: u64,
    live: VecDeque<LivePoint>,
    dirty: bool,
    storage_failed: bool,
}

impl State {
    fn set_invocation(&mut self, id: Option<String>) {
        let Some(id) = id else { return };
        if self.invocation.as_ref() == Some(&id) {
            return;
        }
        if self.invocation.is_some() {
            // Both new counters can already exceed the previous values at the first poll.
            self.baseline = Some(HashMap::new());
            self.last_sample = None;
        }
        self.invocation = Some(id);
        self.dirty = true;
    }

    fn record(&mut self, now: DateTime<Utc>, tick: Instant, sample: Sample) {
        self.connections = sample.connections;
        self.observe(now, tick, sample.counters, sample.online);
    }

    fn observe(
        &mut self,
        now: DateTime<Utc>,
        tick: Instant,
        counters: HashMap<String, Counters>,
        online: u64,
    ) {
        let mut up = 0_u64;
        let mut down = 0_u64;
        let mut changed = self.baseline.is_none();
        if let Some(previous) = &self.baseline {
            changed = previous.len() != counters.len();
            for (id, current) in &counters {
                let old = previous.get(id);
                changed |= old != Some(current);
                let (tx, rx) = match old {
                    Some(old) if current.tx >= old.tx && current.rx >= old.rx => {
                        (current.tx - old.tx, current.rx - old.rx)
                    }
                    // Either decreasing counter marks a new counter epoch. A
                    // newly appearing ID also starts at zero, not at its first
                    // observed value, once monitoring has a baseline.
                    _ => (current.tx, current.rx),
                };
                up = up.saturating_add(tx);
                down = down.saturating_add(rx);
                if (tx != 0 || rx != 0) && credential_id(id) {
                    self.by_credential
                        .entry(id.clone())
                        .or_default()
                        .add(tx, rx);
                }
            }
        }
        self.dirty |= changed;
        self.baseline = Some(counters);

        // A counter delta has no per-byte timestamps. Attribute it to the UTC
        // date on which it was observed; do not invent a split across midnight
        // or replay pre-monitoring traffic as today's usage.
        if up != 0 || down != 0 {
            self.days.entry(now.date_naive()).or_default().add(up, down);
            self.total = self.total.saturating_add(up).saturating_add(down);
        }

        self.rates = self
            .last_sample
            .and_then(|last| tick.checked_duration_since(last))
            .filter(|elapsed| !elapsed.is_zero() && *elapsed <= STALE_AFTER)
            .map(|elapsed| {
                let seconds = elapsed.as_secs_f64();
                (up as f64 / seconds, down as f64 / seconds, seconds)
            });
        if let Some((up, down, _)) = self.rates {
            let time = now.timestamp();
            // A backwards wall-clock correction must not make the plot loop.
            if self.live.back().is_some_and(|point| point.time >= time) {
                self.live.clear();
            }
            while self.live.len() >= LIVE_POINTS
                || self
                    .live
                    .front()
                    .is_some_and(|point| point.time < time - LIVE_SECONDS)
            {
                self.live.pop_front();
            }
            self.live.push_back(LivePoint { time, up, down });
        }
        self.last_sample = Some(tick);
        self.online = online;
    }

    fn unavailable(&mut self) {
        // Preserve counters and history for recovery, but never average an
        // outage into a supposedly current rate or append invented zero points.
        self.last_sample = None;
        self.rates = None;
        self.online = 0;
        self.connections.clear();
    }

    fn available(&self, tick: Instant) -> bool {
        !self.storage_failed
            && self.rates.is_some()
            && self
                .last_sample
                .and_then(|last| tick.checked_duration_since(last))
                .is_some_and(|age| age <= STALE_AFTER)
    }

    fn usage(&self, id: &str, tick: Instant) -> Value {
        let totals = self.by_credential.get(id);
        let online = (credential_id(id) && self.available(tick))
            .then(|| self.connections.get(id).copied().unwrap_or(0));
        json!({
            "up": totals.map_or(0, |usage| usage.up),
            "down": totals.map_or(0, |usage| usage.down),
            "online": online,
        })
    }

    fn snapshot(&self, now: DateTime<Utc>, tick: Instant) -> Value {
        let available = self.available(tick);
        let (up, down) = if available {
            let (up, down, _) = self.rates.unwrap();
            (up, down)
        } else {
            (0.0, 0.0)
        };
        let date = now.date_naive();
        let today = self
            .days
            .get(&date)
            .map_or(0, |day| day.up.saturating_add(day.down));
        let month_start = date.with_day(1).expect("valid UTC month");
        let month = self
            .days
            .range(month_start..=date)
            .fold(0_u64, |sum, (_, day)| {
                sum.saturating_add(day.up).saturating_add(day.down)
            });
        let days: Vec<Value> = self
            .days
            .iter()
            .map(|(date, day)| json!({ "date": date.to_string(), "up": day.up, "down": day.down }))
            .collect();
        let live: Vec<&LivePoint> = self
            .live
            .iter()
            .filter(|point| {
                point.time >= now.timestamp() - LIVE_SECONDS && point.time <= now.timestamp()
            })
            .collect();
        json!({
            "now": now.timestamp(),
            "available": available,
            "online": if available { self.online } else { 0 },
            "up": up,
            "down": down,
            "today": today,
            "month": month,
            "total": self.total,
            "live": live,
            "days": days,
        })
    }

    fn saved(&mut self) {
        self.dirty = false;
        self.storage_failed = false;
        for usage in self
            .days
            .values_mut()
            .chain(self.by_credential.values_mut())
        {
            usage.dirty = false;
        }
    }
}

struct Store {
    connection: Connection,
}

impl Store {
    fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_connection(Connection::open(path)?)
    }

    fn from_connection(connection: Connection) -> Result<Self> {
        connection.busy_timeout(Duration::from_millis(250))?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        ensure!(version <= 1, "unsupported traffic database version");
        connection.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             BEGIN;
             CREATE TABLE IF NOT EXISTS traffic_days (
                 date TEXT PRIMARY KEY,
                 up INTEGER NOT NULL CHECK(up >= 0),
                 down INTEGER NOT NULL CHECK(down >= 0)
             );
             CREATE TABLE IF NOT EXISTS traffic_counters (
                 id TEXT PRIMARY KEY,
                 tx INTEGER NOT NULL CHECK(tx >= 0),
                 rx INTEGER NOT NULL CHECK(rx >= 0)
             );
             CREATE TABLE IF NOT EXISTS credential_usage (
                 id TEXT PRIMARY KEY,
                 up INTEGER NOT NULL CHECK(up >= 0),
                 down INTEGER NOT NULL CHECK(down >= 0)
             );
             CREATE TABLE IF NOT EXISTS traffic_meta (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 invocation TEXT,
                 initialized INTEGER NOT NULL CHECK(initialized IN (0, 1))
             );
             PRAGMA user_version=1;
             COMMIT;",
        )?;
        history::init(&connection)?;
        Ok(Self { connection })
    }

    fn load(&self) -> Result<State> {
        let mut state = State::default();
        let mut statement = self
            .connection
            .prepare("SELECT date, up, down FROM traffic_days ORDER BY date")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u64>(1)?,
                row.get::<_, u64>(2)?,
            ))
        })?;
        for row in rows {
            let (date, up, down) = row?;
            let date = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                .context("invalid traffic history date")?;
            state.total = state.total.saturating_add(up).saturating_add(down);
            state.days.insert(
                date,
                Usage {
                    up,
                    down,
                    dirty: false,
                },
            );
        }
        // Additive migration: historical global totals cannot be attributed
        // retroactively. Keep the persisted counters as the starting baseline.
        let mut statement = self
            .connection
            .prepare("SELECT id, up, down FROM credential_usage")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Usage {
                    up: row.get(1)?,
                    down: row.get(2)?,
                    dirty: false,
                },
            ))
        })?;
        for row in rows {
            let (id, usage) = row?;
            if credential_id(&id) {
                state.by_credential.insert(id, usage);
            }
        }
        let initialized: bool = self
            .connection
            .query_row(
                "SELECT initialized FROM traffic_meta WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false);
        if initialized {
            state.invocation = self.connection.query_row(
                "SELECT invocation FROM traffic_meta WHERE id=1",
                [],
                |r| r.get(0),
            )?;
            let mut statement = self
                .connection
                .prepare("SELECT id, tx, rx FROM traffic_counters")?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    Counters {
                        tx: row.get(1)?,
                        rx: row.get(2)?,
                    },
                ))
            })?;
            state.baseline = Some(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?);
        }
        Ok(state)
    }

    fn save(&mut self, state: &State) -> Result<()> {
        if !state.dirty {
            return Ok(());
        }
        let Some(counters) = &state.baseline else {
            return Ok(());
        };
        // Usage and baselines commit together: a crash cannot replay already
        // saved bytes or advance the baseline without saving those bytes.
        let transaction = self.connection.transaction()?;
        {
            let mut statement = transaction.prepare_cached(
                "INSERT INTO traffic_days(date, up, down) VALUES (?1, ?2, ?3)
                 ON CONFLICT(date) DO UPDATE SET up=excluded.up, down=excluded.down",
            )?;
            for (date, day) in state.days.iter().filter(|(_, day)| day.dirty) {
                statement.execute(params![date.to_string(), day.up, day.down])?;
            }
        }
        {
            let mut statement = transaction.prepare_cached(
                "INSERT INTO credential_usage(id, up, down) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET up=excluded.up, down=excluded.down",
            )?;
            for (id, usage) in state.by_credential.iter().filter(|(_, usage)| usage.dirty) {
                statement.execute(params![id, usage.up, usage.down])?;
            }
        }
        transaction.execute("DELETE FROM traffic_counters", [])?;
        {
            let mut statement = transaction
                .prepare_cached("INSERT INTO traffic_counters(id, tx, rx) VALUES (?1, ?2, ?3)")?;
            for (id, counters) in counters {
                statement.execute(params![id, counters.tx, counters.rx])?;
            }
        }
        transaction.execute(
            "INSERT INTO traffic_meta(id, initialized, invocation) VALUES (1, 1, ?1)
             ON CONFLICT(id) DO UPDATE SET initialized=1, invocation=excluded.invocation",
            params![state.invocation],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

fn local_client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(2))
        .build()?)
}

async fn get_json<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    secret: &HeaderValue,
) -> Result<T> {
    let mut response = client
        .get(url)
        .header(AUTHORIZATION, secret.clone())
        .send()
        .await?;
    ensure!(
        response.status() == StatusCode::OK,
        "statistics endpoint returned {}",
        response.status()
    );
    ensure!(
        response.content_length().unwrap_or(0) <= MAX_RESPONSE_BYTES as u64,
        "statistics response too large"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            chunk.len() <= MAX_RESPONSE_BYTES - body.len(),
            "statistics response too large"
        );
        body.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&body)?)
}

async fn stats_secret() -> Result<HeaderValue> {
    // Re-read the small secret to pick up installer rotations without keeping
    // an obsolete credential for the lifetime of the web process.
    let secret = tokio::fs::read_to_string(SECRET_PATH)
        .await
        .context("reading statistics secret")?;
    let secret = secret.trim();
    ensure!(!secret.is_empty(), "statistics secret is empty");
    let mut secret = HeaderValue::from_str(secret).context("invalid statistics secret")?;
    secret.set_sensitive(true);
    Ok(secret)
}

fn kick_request(client: &Client, id: &str, secret: HeaderValue) -> reqwest::RequestBuilder {
    client
        .post(KICK_URL)
        .header(AUTHORIZATION, secret)
        .json(&[id])
}

/// HY2 only consumes a kick when the ID next passes traffic. Revoking
/// credentials must happen independently, before requesting a disconnect.
pub async fn kick(id: &str) -> Result<()> {
    ensure!(credential_id(id), "invalid credential id");
    let response = kick_request(&local_client()?, id, stats_secret().await?)
        .send()
        .await?;
    ensure!(
        response.status() == StatusCode::OK,
        "kick endpoint returned {}",
        response.status()
    );
    Ok(())
}

#[derive(Deserialize)]
struct StreamDump {
    streams: Vec<StreamTarget>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StreamTarget {
    req_addr: String,
    hooked_req_addr: String,
}

impl StreamDump {
    fn domains(self) -> BTreeSet<String> {
        fn host(address: &str) -> Option<&str> {
            let (name, port) = address.rsplit_once(':')?;
            port.parse::<u16>().ok()?;
            let name = name.strip_suffix('.').unwrap_or(name);
            crate::access::domain(name).then_some(name)
        }
        self.streams
            .into_iter()
            .filter_map(|stream| {
                host(&stream.hooked_req_addr)
                    .or_else(|| host(&stream.req_addr))
                    .map(str::to_ascii_lowercase)
            })
            .collect()
    }
}

async fn sample(client: &Client, secret: &HeaderValue) -> Result<Sample> {
    let (traffic, online) = tokio::try_join!(
        get_json::<HashMap<String, Counters>>(client, TRAFFIC_URL, secret),
        get_json::<HashMap<String, u64>>(client, ONLINE_URL, secret),
    )?;
    Sample::new(traffic, online)
}

async fn collect(shared: Weak<RwLock<State>>) {
    let opened = tokio::task::spawn_blocking(|| -> Result<(Store, State)> {
        let store = Store::open(DATABASE_PATH)?;
        let state = store.load()?;
        Ok((store, state))
    })
    .await;
    let (mut store, restored) = match opened {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            eprintln!("traffic history unavailable: {error:#}");
            return;
        }
        Err(error) => {
            eprintln!("traffic history worker failed: {error}");
            return;
        }
    };
    let Some(state) = shared.upgrade() else {
        return;
    };
    *state.write().expect("traffic state lock poisoned") = restored;
    drop(state);
    let client = match local_client() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("traffic client unavailable: {error:#}");
            return;
        }
    };
    let period = SAMPLE_INTERVAL.as_secs() as i64;
    let delay = period * 1000 - Utc::now().timestamp_millis().rem_euclid(period * 1000);
    let first = tokio::time::Instant::now() + Duration::from_millis(delay as u64);
    let mut interval = tokio::time::interval_at(first, SAMPLE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut next_save = Instant::now();
    let mut sampling_failed = false;
    let mut storage_failed = false;
    let mut history_failed = false;
    loop {
        interval.tick().await;
        let Some(state) = shared.upgrade() else {
            return;
        };
        let now = Utc::now();
        // A tick may fire just before the wall-clock boundary. Round to the
        // scheduled slot rather than assigning two readings to the same slot.
        let slot = (now.timestamp_millis() + period * 500).div_euclid(period * 1000) * period;
        let pending = Path::new("/etc/hy2-panel/node.pending").exists();
        // Keep expiring history when the node is stopped or awaiting installation.
        if pending && slot % 60 != 0 {
            continue;
        }
        // systemd exposes a unique, unprivileged invocation ID for each activation.
        // On older systems without it we still detect decreasing counters.
        let invocation =
            tokio::fs::read_link("/run/systemd/units/invocation:hysteria-server.service")
                .await
                .ok()
                .and_then(|v| v.into_os_string().into_string().ok());
        // Stream inspection is optional. Its failure or latency must not change
        // counter deltas, the elapsed time used for rates or node availability.
        let (result, tick, domains) = if pending {
            (Ok(None), Instant::now(), None)
        } else {
            match stats_secret().await {
                Ok(secret) => {
                    let ((sample, tick), streams) = tokio::join!(
                        async { (sample(&client, &secret).await, Instant::now()) },
                        get_json::<StreamDump>(&client, STREAMS_URL, &secret),
                    );
                    (
                        sample.map(Some),
                        tick,
                        streams.ok().map(StreamDump::domains),
                    )
                }
                Err(error) => (Err(error), Instant::now(), None),
            }
        };
        let rates = match result {
            Ok(Some(sample)) => {
                let mut state = state.write().expect("traffic state lock poisoned");
                state.set_invocation(invocation);
                state.record(now, tick, sample);
                sampling_failed = false;
                state.rates
            }
            Ok(None) => None,
            Err(error) => {
                state
                    .write()
                    .expect("traffic state lock poisoned")
                    .unavailable();
                if !sampling_failed {
                    eprintln!("traffic statistics unavailable: {error:#}");
                }
                sampling_failed = true;
                None
            }
        };
        let save_totals = Instant::now() >= next_save;
        let save_state = state.clone();
        // SQLite work never blocks the Tokio executor. A read lock permits
        // concurrent API snapshots while the transaction is being committed.
        let saved = tokio::task::spawn_blocking(move || {
            let recorded = history::record(&mut store.connection, slot, rates, domains.as_ref());
            let result = save_totals
                .then(|| store.save(&save_state.read().expect("traffic state lock poisoned")));
            (store, recorded, result)
        })
        .await;
        match saved {
            Ok((returned_store, recorded, result)) => {
                store = returned_store;
                if let Err(error) = &recorded
                    && !history_failed
                {
                    eprintln!("traffic sample storage failed: {error:#}");
                }
                history_failed = recorded.is_err();
                let Some(result) = result else { continue };
                let mut state = state.write().expect("traffic state lock poisoned");
                match result {
                    Ok(()) => {
                        state.saved();
                        storage_failed = false;
                    }
                    Err(error) => {
                        state.storage_failed = true;
                        if !storage_failed {
                            eprintln!("traffic history save failed: {error:#}");
                        }
                        storage_failed = true;
                    }
                }
            }
            Err(error) => {
                state
                    .write()
                    .expect("traffic state lock poisoned")
                    .storage_failed = true;
                eprintln!("traffic history worker failed: {error}");
                return;
            }
        }
        next_save = Instant::now() + SAVE_INTERVAL;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_targets_keep_only_unique_dns_names() {
        let dump: StreamDump = serde_json::from_value(json!({"streams": [
            {"req_addr":"203.0.113.3:443", "hooked_req_addr":"CDN.Example.org.:443", "auth":"secret"},
            {"req_addr":"cdn.example.org:80", "hooked_req_addr":""},
            {"req_addr":"www.example.org:443", "hooked_req_addr":"[2001:db8::1]:443"},
            {"req_addr":"tracker.example.org:443", "hooked_req_addr":"actual.example.org:443"},
            {"req_addr":"203.0.113.3:443"}, {"req_addr":"[2001:db8::1]:443"},
            {"req_addr":"https://example.org/private:443"}, {"req_addr":"user@x.example.org:80"},
            {"req_addr":"localhost:80"}, {"req_addr":"x.example.org:bogus"}, {}
        ]})).unwrap();
        assert_eq!(
            dump.domains(),
            BTreeSet::from([
                "actual.example.org".to_owned(),
                "cdn.example.org".to_owned(),
                "www.example.org".to_owned()
            ])
        );
    }

    #[test]
    fn history_bounds_accept_five_seconds_and_limit_the_rolling_window() {
        let now = 20_000_000;
        let live = HistoryRange::parse(json!({"live":360}), now).unwrap();
        assert_eq!((live.start, live.end), (19_999_640, now));
        assert!(HistoryRange::parse(json!({"live":-5}), now).is_err());
        let bounds = |start: i64, end: i64| {
            HistoryRange::parse(json!({"start":start,"end":end}), now).map(|r| (r.start, r.end))
        };
        assert_eq!(bounds(19_999_995, now).unwrap(), (19_999_995, now));
        assert_eq!(bounds(4_448_000, now).unwrap(), (4_448_000, now));
        assert_eq!(bounds(4_447_995, now - 5).unwrap(), (4_448_000, now - 5));
        assert!(bounds(4_447_999, now).is_err());
        assert!(bounds(now, now - 1).is_err());
        assert!(bounds(i64::MIN, i64::MAX).is_err());
        assert!(bounds(now + 5, now + 10).is_err());
    }

    fn wall(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn counters(entries: &[(&str, u64, u64)]) -> HashMap<String, Counters> {
        entries
            .iter()
            .map(|&(id, tx, rx)| (id.to_owned(), Counters { tx, rx }))
            .collect()
    }

    const DEVICE: &str = "d-1234567890abcdef1234567890abcdef";

    #[test]
    fn credentials_count_independent_deltas_without_exposing_ids_in_snapshots() {
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        let mut state = State::default();
        state.observe(now, tick, counters(&[("user", 50, 60)]), 1);
        assert_eq!(
            state.usage("user", tick),
            json!({"up":0, "down":0, "online":null})
        );
        let next = tick + Duration::from_secs(3);
        let sample = Sample::new(
            counters(&[("user", 55, 80), (DEVICE, 11, 17), ("other", 1, 2)]),
            HashMap::from([(DEVICE.into(), 2), ("other".into(), 1)]),
        )
        .unwrap();
        state.record(now, next, sample);
        assert_eq!(
            state.usage("user", next),
            json!({"up":5,"down":20,"online":0})
        );
        assert_eq!(
            state.usage(DEVICE, next),
            json!({"up":11,"down":17,"online":2})
        );
        assert_eq!(
            state.usage("other", next),
            json!({"up":0,"down":0,"online":null})
        );
        assert_eq!(state.by_credential.len(), 2);
        let view = state.snapshot(now, next);
        assert_eq!(view["online"], 3);
        assert_eq!(view["total"], 56);
        assert!(!view.to_string().contains(DEVICE));
        assert_eq!(
            state.usage(DEVICE, next + STALE_AFTER + Duration::from_secs(1))["online"],
            Value::Null
        );
        state.storage_failed = true;
        assert_eq!(state.usage(DEVICE, next)["online"], Value::Null);
        state.unavailable();
        assert_eq!(
            state.usage(DEVICE, next),
            json!({"up":11,"down":17,"online":null})
        );
    }

    #[test]
    fn existing_db_keeps_history_and_credentials_survive_counter_resets() {
        let mut store = Store::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        // Reopen a version-1 database created before per-credential accounting.
        store
            .connection
            .execute_batch(
                "DROP TABLE credential_usage;
             INSERT INTO traffic_days VALUES ('2026-11-30', 3000, 1000);
             INSERT INTO traffic_counters VALUES ('user', 1, 2);
             INSERT INTO traffic_meta VALUES (1, 'a', 1);",
            )
            .unwrap();
        store = Store::from_connection(store.connection).unwrap();
        let mut state = store.load().unwrap();
        state.observe(
            now,
            tick,
            counters(&[("user", 11, 14), (DEVICE, 50, 60)]),
            2,
        );
        store.save(&state).unwrap();
        let mut state = store.load().unwrap();
        assert_eq!(state.total, 4132);
        assert_eq!(
            state.usage("user", tick),
            json!({"up":10,"down":12,"online":null})
        );
        state.observe(now, tick, counters(&[(DEVICE, 5, 7)]), 0);
        store.save(&state).unwrap();
        let mut state = store.load().unwrap();
        state.set_invocation(Some("b".into()));
        state.observe(now, tick, counters(&[(DEVICE, 8, 11)]), 0);
        store.save(&state).unwrap();
        let restored = Traffic {
            state: Arc::new(RwLock::new(store.load().unwrap())),
        };
        assert_eq!(
            restored.usage(DEVICE),
            json!({"up":63,"down":78,"online":null})
        );
        assert_eq!(
            restored.usage("user"),
            json!({"up":10,"down":12,"online":null})
        );
    }

    #[tokio::test]
    async fn only_stable_credential_ids_can_be_kicked() {
        assert!(credential_id("user"));
        assert!(credential_id(DEVICE));
        for id in [
            "",
            "User",
            "user1",
            "d-1234",
            "d-1234567890abcdef1234567890abcdeF",
            "d-1234567890abcdef1234567890abcdef0",
        ] {
            assert_eq!(
                kick(id).await.unwrap_err().to_string(),
                "invalid credential id"
            );
        }
        let request = kick_request(
            &local_client().unwrap(),
            DEVICE,
            HeaderValue::from_static("local-secret"),
        )
        .build()
        .unwrap();
        assert_eq!(request.url().as_str(), "http://127.0.0.1:19999/kick");
        assert_eq!(request.method(), "POST");
        assert_eq!(request.headers()[AUTHORIZATION], "local-secret");
        assert_eq!(
            request.body().unwrap().as_bytes().unwrap(),
            json!([DEVICE]).to_string().as_bytes()
        );
    }

    #[test]
    fn new_invocation_counts_all_bytes_even_after_panel_restart() {
        let mut store = Store::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        state.set_invocation(Some("a".into()));
        state.observe(now, Instant::now(), counters(&[("node", 100, 200)]), 1);
        store.save(&state).unwrap();
        let mut state = store.load().unwrap();
        state.set_invocation(Some("b".into()));
        state.observe(now, Instant::now(), counters(&[("node", 160, 290)]), 1);
        assert_eq!(state.total, 450);
    }

    #[test]
    fn initial_counters_are_not_invented_as_todays_usage() {
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 9_000, 40_000)]), 2);
        let view = state.snapshot(now, tick);
        assert_eq!(view["total"], 0);
        assert_eq!(view["available"], false);
        assert_eq!(view["live"], json!([]));

        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 9_060, 40_090)]),
            2,
        );
        let view = state.snapshot(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
        );
        assert_eq!(view["available"], true);
        assert_eq!(view["online"], 2);
        assert_eq!(view["up"].as_f64(), Some(20.0));
        assert_eq!(view["down"].as_f64(), Some(30.0));
        assert_eq!(view["total"], 150);
        assert_eq!(
            view["days"],
            json!([{"date":"2026-12-01","up":60,"down":90}])
        );
    }

    #[test]
    fn decreased_counter_starts_a_new_epoch_for_both_directions() {
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 100, 200)]), 1);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 160, 290)]),
            1,
        );
        // A reset can already have exceeded the old download counter.
        state.observe(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
            counters(&[("node", 10, 400)]),
            1,
        );
        let view = state.snapshot(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
        );
        assert_eq!(view["total"], 560);
        assert_eq!(view["days"][0]["up"], 70);
        assert_eq!(view["days"][0]["down"], 490);
    }

    #[test]
    fn disappeared_users_do_not_reset_other_users_counters() {
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("a", 100, 200), ("b", 900, 800)]), 2);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("a", 110, 220)]),
            1,
        );
        state.observe(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
            counters(&[("a", 120, 240), ("b", 5, 15)]),
            2,
        );
        let view = state.snapshot(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
        );
        assert_eq!(view["total"], 80);
        assert_eq!(view["days"][0]["up"], 25);
        assert_eq!(view["days"][0]["down"], 55);
    }

    #[test]
    fn offline_and_stale_samples_never_report_old_rates_as_live() {
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 100, 200)]), 1);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 160, 290)]),
            1,
        );
        let stale = state.snapshot(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
        );
        assert_eq!(stale["available"], false);
        assert_eq!(stale["online"], 0);
        assert_eq!(stale["up"], 0.0);
        assert_eq!(stale["total"], 150);

        state.unavailable();
        let offline = state.snapshot(
            now + chrono::Duration::seconds(4),
            tick + Duration::from_secs(4),
        );
        assert_eq!(offline["available"], false);
        assert_eq!(offline["down"], 0.0);
        assert_eq!(offline["live"], stale["live"]);
        state.observe(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
            counters(&[("node", 220, 380)]),
            2,
        );
        let recovered = state.snapshot(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
        );
        assert_eq!(recovered["total"], 300);
        assert_eq!(recovered["available"], false);
        assert_eq!(recovered["live"], offline["live"]);
        state.observe(
            now + chrono::Duration::seconds(33),
            tick + Duration::from_secs(33),
            counters(&[("node", 250, 440)]),
            2,
        );
        let live = state.snapshot(
            now + chrono::Duration::seconds(33),
            tick + Duration::from_secs(33),
        );
        assert_eq!(live["available"], true);
        assert_eq!(live["up"].as_f64(), Some(10.0));
        assert_eq!(live["down"].as_f64(), Some(20.0));
    }

    #[test]
    fn utc_rollover_changes_today_and_month_even_while_offline() {
        let mut state = State::default();
        let now = wall("2026-11-30T23:59:55Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 0, 0)]), 1);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 30, 60)]),
            1,
        );
        state.unavailable();
        let midnight = state.snapshot(
            now + chrono::Duration::seconds(5),
            tick + Duration::from_secs(5),
        );
        assert_eq!(midnight["today"], 0);
        assert_eq!(midnight["month"], 0);
        assert_eq!(midnight["total"], 90);
        state.observe(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
            counters(&[("node", 40, 80)]),
            1,
        );
        let view = state.snapshot(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
        );
        assert_eq!(view["today"], 30);
        assert_eq!(view["month"], 30);
        assert_eq!(view["total"], 120);
        assert_eq!(
            view["days"],
            json!([
                {"date":"2026-11-30","up":30,"down":60},
                {"date":"2026-12-01","up":10,"down":20}
            ])
        );
    }

    #[test]
    fn sqlite_restores_history_and_baselines_without_double_counting() {
        let mut store = Store::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut state = store.load().unwrap();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 100, 200)]), 1);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 160, 320)]),
            1,
        );
        store.save(&state).unwrap();
        let mut restored = store.load().unwrap();
        restored.observe(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
            counters(&[("node", 190, 380)]),
            1,
        );
        let view = restored.snapshot(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
        );
        assert_eq!(view["total"], 270);
        assert_eq!(view["available"], false);
        store.save(&restored).unwrap();
        let restored_again = store.load().unwrap();
        assert_eq!(restored_again.snapshot(now, tick)["total"], 270);
    }

    #[test]
    fn an_empty_saved_baseline_still_counts_later_traffic() {
        let mut store = Store::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut state = store.load().unwrap();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, HashMap::new(), 0);
        store.save(&state).unwrap();
        let mut restored = store.load().unwrap();
        restored.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 10, 20)]),
            1,
        );
        assert_eq!(restored.snapshot(now, tick)["total"], 30);
    }

    #[test]
    fn failed_transaction_does_not_save_counters_without_usage() {
        let mut store = Store::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut state = store.load().unwrap();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[(DEVICE, 10, 20)]), 1);
        store.save(&state).unwrap();
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[(DEVICE, 40, 80)]),
            1,
        );
        store.connection.execute_batch("CREATE TRIGGER reject_counter BEFORE INSERT ON traffic_counters BEGIN SELECT RAISE(ABORT, 'read-only fixture'); END;").unwrap();
        assert!(store.save(&state).is_err());
        let mut restored = store.load().unwrap();
        assert!(restored.by_credential.is_empty());
        restored.observe(
            now + chrono::Duration::seconds(6),
            tick + Duration::from_secs(6),
            counters(&[(DEVICE, 50, 100)]),
            1,
        );
        assert_eq!(restored.snapshot(now, tick)["total"], 120);
        assert_eq!(
            restored.usage(DEVICE, tick),
            json!({"up":40,"down":80,"online":null})
        );
    }

    #[test]
    fn invalid_api_counters_are_not_coerced_to_zero() {
        assert!(
            serde_json::from_str::<HashMap<String, Counters>>(r#"{"node":{"tx":10}}"#).is_err()
        );
        assert!(
            serde_json::from_str::<HashMap<String, Counters>>(r#"{"node":{"tx":-1,"rx":20}}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<HashMap<String, u64>>(r#"{"node":-1}"#).is_err());
    }

    #[test]
    fn a_long_sampling_gap_preserves_usage_but_cannot_create_a_live_rate() {
        let mut state = State::default();
        let now = wall("2026-12-01T12:00:00Z");
        let tick = Instant::now();
        state.observe(now, tick, counters(&[("node", 100, 200)]), 1);
        state.observe(
            now + chrono::Duration::seconds(3),
            tick + Duration::from_secs(3),
            counters(&[("node", 160, 290)]),
            1,
        );
        state.observe(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
            counters(&[("node", 220, 380)]),
            1,
        );
        let view = state.snapshot(
            now + chrono::Duration::seconds(30),
            tick + Duration::from_secs(30),
        );
        assert_eq!(view["available"], false);
        assert_eq!(view["total"], 300);
        assert_eq!(
            view["live"],
            json!([{"time":1796126403_i64,"up":20.0,"down":30.0}])
        );
        let later = state.snapshot(
            now + chrono::Duration::minutes(10),
            tick + Duration::from_secs(600),
        );
        assert_eq!(later["live"], json!([]));
    }

    async fn http_response(response: String) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let size = socket.read(&mut buffer).await.unwrap();
                assert_ne!(size, 0, "request ended before headers");
                request.extend_from_slice(&buffer[..size]);
                assert!(
                    request.len() < 8192,
                    "request headers exceeded fixture bound"
                );
            }
            socket.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        (format!("http://{address}/traffic"), server)
    }

    #[tokio::test]
    async fn http_sampling_authenticates_without_clearing_upstream_counters() {
        let body = r#"{"node":{"tx":60,"rx":90}}"#;
        let (url, server) = http_response(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len(),
        )).await;
        let counters: HashMap<String, Counters> = get_json(
            &local_client().unwrap(),
            &url,
            &HeaderValue::from_static("local-secret"),
        )
        .await
        .unwrap();
        assert_eq!(counters["node"], Counters { tx: 60, rx: 90 });
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /traffic HTTP/1.1\r\n"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("\r\nauthorization: local-secret\r\n")
        );
    }

    #[tokio::test]
    async fn redirects_are_rejected_even_when_the_redirect_body_looks_valid() {
        let (url, server) = http_response(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/secret\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_owned(),
        ).await;
        let error = get_json::<HashMap<String, Counters>>(
            &local_client().unwrap(),
            &url,
            &HeaderValue::from_static("local-secret"),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("302"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn oversized_statistics_are_rejected_before_reading_the_body() {
        let (url, server) = http_response(
            "HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\nConnection: close\r\n\r\n".to_owned(),
        )
        .await;
        let error = get_json::<HashMap<String, Counters>>(
            &local_client().unwrap(),
            &url,
            &HeaderValue::from_static("local-secret"),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("too large"));
        server.await.unwrap();
    }
}
