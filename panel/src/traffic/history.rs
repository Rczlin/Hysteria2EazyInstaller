use std::collections::BTreeSet;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub(super) const RETENTION_SECONDS: i64 = 180 * 86_400;
const DETAIL_SECONDS: i64 = 7 * 86_400;
const PAGE_SIZE: usize = 100;
const MAX_POINTS: i64 = 1_200;

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS history_samples (
             step INTEGER NOT NULL,
             time INTEGER NOT NULL,
             up_bytes REAL NOT NULL,
             down_bytes REAL NOT NULL,
             elapsed REAL NOT NULL,
             streams INTEGER NOT NULL,
             PRIMARY KEY (step, time)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS history_hosts (
             id INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             last_minute INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS history_host_expiry ON history_hosts(last_minute);
         CREATE TABLE IF NOT EXISTS history_domains (
             step INTEGER NOT NULL,
             time INTEGER NOT NULL,
             host INTEGER NOT NULL,
             PRIMARY KEY (step, time, host)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS history_domain_times ON history_domains(host, step, time);",
    )?;
    Ok(())
}

// Keep the whole minute straddling the seven-day cutoff at five-second resolution.
fn detail_start(now: i64) -> i64 {
    (now - DETAIL_SECONDS).div_euclid(60) * 60
}

fn compact(db: &Connection, now: i64) -> Result<()> {
    let detail = detail_start(now);
    let oldest = (now - RETENTION_SECONDS).div_euclid(60) * 60;
    // All maintenance seeks by (step, time), including catch-up after downtime.
    // Bytes and duration are additive even when a later clock correction puts
    // another batch into an already rolled-up minute.
    db.prepare_cached(
        "INSERT INTO history_samples
         SELECT 60, time / 60 * 60 AS minute, SUM(up_bytes), SUM(down_bytes),
                SUM(elapsed), MAX(streams)
         FROM history_samples WHERE step=5 AND time>=?1 AND time<?2 GROUP BY minute
         ON CONFLICT(step, time) DO UPDATE SET
             up_bytes=up_bytes+excluded.up_bytes, down_bytes=down_bytes+excluded.down_bytes,
             elapsed=elapsed+excluded.elapsed, streams=MAX(streams, excluded.streams)",
    )?
    .execute([oldest, detail])?;
    db.prepare_cached(
        "INSERT OR IGNORE INTO history_domains
         SELECT 60, time / 60 * 60, host FROM history_domains
         WHERE step=5 AND time>=?1 AND time<?2",
    )?
    .execute([oldest, detail])?;
    for (step, before) in [(5, detail), (60, oldest)] {
        db.prepare_cached("DELETE FROM history_samples WHERE step=?1 AND time<?2")?
            .execute([step, before])?;
        db.prepare_cached("DELETE FROM history_domains WHERE step=?1 AND time<?2")?
            .execute([step, before])?;
    }
    db.prepare_cached("DELETE FROM history_hosts WHERE last_minute<?1")?
        .execute([oldest])?;
    Ok(())
}

pub(super) fn record(
    db: &mut Connection,
    time: i64,
    rates: Option<(f64, f64, f64)>,
    domains: Option<&BTreeSet<String>>,
) -> Result<()> {
    let tx = db.transaction()?;
    compact(&tx, time)?;
    if rates.is_some() || domains.is_some() {
        // Zero elapsed denotes a missing rate, distinct from measured idle time.
        // A duplicate tick replaces only a successful rate and unions the sites.
        let (up, down, elapsed) = rates.unwrap_or_default();
        tx.prepare_cached(
            "INSERT INTO history_samples VALUES (5, ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(step, time) DO UPDATE SET
                 up_bytes=CASE WHEN excluded.elapsed>0 THEN excluded.up_bytes ELSE up_bytes END,
                 down_bytes=CASE WHEN excluded.elapsed>0 THEN excluded.down_bytes ELSE down_bytes END,
                 elapsed=CASE WHEN excluded.elapsed>0 THEN excluded.elapsed ELSE elapsed END,
                 streams=MAX(streams, excluded.streams)",
        )?
        .execute(params![time, up * elapsed, down * elapsed, elapsed, domains.is_some()])?;
    }
    if let Some(names) = domains.filter(|names| !names.is_empty()) {
        let mut host = tx.prepare_cached(
            "INSERT INTO history_hosts(name, last_minute) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET last_minute=excluded.last_minute
             WHERE last_minute<excluded.last_minute",
        )?;
        let mut sighting = tx.prepare_cached(
            "INSERT OR IGNORE INTO history_domains
             SELECT 5, ?1, id FROM history_hosts WHERE name=?2",
        )?;
        let minute = time.div_euclid(60) * 60;
        for name in names {
            host.execute(params![name, minute])?;
            sighting.execute(params![time, name])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn chart_step(start: i64, end: i64, now: i64) -> i64 {
    let minimum = if end <= detail_start(now) { 60 } else { 5 };
    // Count aligned buckets, including partial buckets at either end.
    [
        5, 10, 15, 20, 30, 60, 120, 180, 300, 600, 900, 1200, 1800, 3600, 7200, 10800, 14400,
    ]
    .into_iter()
    .find(|&step| step >= minimum && (end - 1) / step - start / step < MAX_POINTS)
    .expect("validated history range spans at most 180 days")
}

fn domain_page(db: &Connection, start: i64, end: i64, after: &str) -> Result<(Vec<Value>, bool)> {
    // Short live views seek by time, rather than checking every host ever seen.
    // Wide views seek by name and stop at the page limit, regardless of how
    // many times each host occurs in the selected months.
    let sql = if end - start <= 3600 {
        "SELECT name FROM history_hosts WHERE name>?4 AND id IN (
             SELECT host FROM history_domains WHERE step=5 AND time>=?1 AND time<?2
             UNION ALL
             SELECT host FROM history_domains WHERE step=60 AND time>=?3 AND time<?2
         ) ORDER BY name LIMIT ?5"
    } else {
        "SELECT name FROM history_hosts WHERE name>?4 AND (
             EXISTS (SELECT 1 FROM history_domains WHERE host=id AND step=5 AND time>=?1 AND time<?2)
             OR EXISTS (SELECT 1 FROM history_domains WHERE host=id AND step=60 AND time>=?3 AND time<?2)
         ) ORDER BY name LIMIT ?5"
    };
    let mut statement = db.prepare(sql)?;
    let rows = statement.query_map(
        params![start, end, start.div_euclid(60) * 60, after, PAGE_SIZE + 1],
        |row| row.get(0).map(Value::String),
    )?;
    let mut names = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let more = names.len() > PAGE_SIZE;
    names.truncate(PAGE_SIZE);
    Ok((names, more))
}

pub(super) fn query(db: &Connection, start: i64, end: i64, after: &str, now: i64) -> Result<Value> {
    // A read snapshot prevents a concurrent rollup from splitting the chart
    // and its corresponding list of sites across two versions of the data.
    let tx = db.unchecked_transaction()?;
    let step = chart_step(start, end, now);
    let mut available = false;
    let mut points = Vec::new();
    {
        // Precise samples are instants. A compacted minute intersects any
        // selection within it; clip the first bucket to the visible time axis.
        let mut statement = tx.prepare(
            "SELECT MAX(?1, time / ?4 * ?4) AS bucket, SUM(up_bytes) / SUM(elapsed),
                    SUM(down_bytes) / SUM(elapsed), MAX(streams)
             FROM history_samples
             WHERE (step=5 AND time>=?1 AND time<?2) OR (step=60 AND time>=?3 AND time<?2)
             GROUP BY bucket ORDER BY bucket",
        )?;
        let mut rows = statement.query([start, end, start.div_euclid(60) * 60, step])?;
        while let Some(row) = rows.next()? {
            available |= row.get::<_, bool>(3)?;
            // SQLite returns NULL for buckets with no measured duration.
            if let Some(up) = row.get::<_, Option<f64>>(1)? {
                points.push(json!({
                    "time": row.get::<_, i64>(0)?, "up": up, "down": row.get::<_, f64>(2)?,
                }));
            }
        }
    }
    let (domains, more) = if available {
        domain_page(&tx, start, end, after)?
    } else {
        (Vec::new(), false)
    };
    tx.commit()?;
    let mut result = json!({"step":step, "more":more, "domainsAvailable":available, "now":now});
    result["points"] = Value::Array(points);
    result["domains"] = Value::Array(domains);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        db
    }

    #[test]
    fn second_bounds_distinguish_empty_streams_from_failed_samples() -> Result<()> {
        let mut db = database();
        let sites = BTreeSet::from(["cdn.example.org".to_owned()]);
        record(&mut db, 60, None, Some(&sites))?;
        record(&mut db, 65, Some((3.0, 4.0, 5.0)), None)?;
        record(&mut db, 70, None, Some(&BTreeSet::new()))?;
        record(&mut db, 75, None, Some(&sites))?;

        let rates = query(&db, 61, 70, "", 80)?;
        assert_eq!(rates["step"], 5);
        assert_eq!(rates["points"], json!([{"time":65,"up":3.0,"down":4.0}]));
        assert_eq!(rates["domainsAvailable"], false);
        assert_eq!(rates["domains"], json!([]));
        let empty = query(&db, 70, 75, "", 80)?;
        assert_eq!(empty["domainsAvailable"], true);
        assert_eq!(empty["domains"], json!([]));
        assert_eq!(empty["points"], json!([]));
        Ok(())
    }

    #[test]
    fn outage_compacts_only_whole_minutes_and_preserves_elapsed_weights() -> Result<()> {
        let mut db = database();
        let a = BTreeSet::from(["a.org".to_owned()]);
        let b = BTreeSet::from(["b.org".to_owned()]);
        record(&mut db, 60, Some((2.0, 5.0, 2.0)), Some(&a))?;
        record(&mut db, 65, Some((10.0, 1.0, 6.0)), Some(&b))?;
        record(&mut db, 120, Some((0.0, 0.0, 5.0)), Some(&a))?;
        record(&mut db, 125, None, Some(&b))?;

        let now = 604_800 + 120;
        record(&mut db, now - 5, None, None)?;
        let raw = query(&db, 65, 70, "", now - 5)?;
        assert_eq!(raw["domains"], json!(["b.org"]));
        assert_eq!(raw["points"], json!([{"time":65,"up":10.0,"down":1.0}]));

        record(&mut db, now, None, None)?;
        record(&mut db, now + 5, None, None)?;
        let old = query(&db, 82, 87, "", now + 5)?;
        assert_eq!(old["step"], 60);
        assert_eq!(old["points"], json!([{"time":82,"up":8.0,"down":2.0}]));
        assert_eq!(old["domainsAvailable"], true);
        assert_eq!(old["domains"], json!(["a.org", "b.org"]));
        let mixed = query(&db, 60, 125, "", now + 5)?;
        assert_eq!(mixed["step"], 5);
        assert_eq!(
            mixed["points"],
            json!([
                {"time":60,"up":8.0,"down":2.0}, {"time":120,"up":0.0,"down":0.0}
            ])
        );
        assert_eq!(
            query(&db, 120, 125, "", now + 5)?["domains"],
            json!(["a.org"])
        );
        Ok(())
    }

    #[test]
    fn repeated_wall_time_replaces_rates_once_and_keeps_observed_domains() -> Result<()> {
        let mut db = database();
        let a = BTreeSet::from(["a.org".to_owned()]);
        let b = BTreeSet::from(["b.org".to_owned()]);
        record(&mut db, 60, Some((90.0, 2.0, 5.0)), Some(&a))?;
        record(&mut db, 65, Some((4.0, 1.0, 5.0)), None)?;
        record(&mut db, 60, Some((2.0, 3.0, 5.0)), Some(&b))?;
        record(&mut db, 60, None, Some(&b))?;
        let point = query(&db, 60, 65, "", 70)?;
        assert_eq!(point["points"], json!([{"time":60,"up":2.0,"down":3.0}]));
        assert_eq!(point["domains"], json!(["a.org", "b.org"]));
        record(&mut db, 604_920, None, None)?;
        let old = query(&db, 60, 120, "", 604_920)?;
        assert_eq!(old["points"], json!([{"time":60,"up":3.0,"down":2.0}]));
        Ok(())
    }

    #[test]
    fn expiration_removes_rates_and_domains_even_after_a_long_outage() -> Result<()> {
        let mut db = database();
        let sites = BTreeSet::from(["gone.org".to_owned()]);
        record(&mut db, 60, Some((3.0, 6.0, 5.0)), Some(&sites))?;
        record(&mut db, 120, None, Some(&sites))?;
        let now = 15_552_000 + 60;
        record(&mut db, now, None, None)?;
        assert_eq!(
            query(&db, 60, 120, "", now)?["domains"],
            json!(["gone.org"])
        );
        record(&mut db, now + 60, None, None)?;
        let expired = query(&db, 60, 120, "", now + 60)?;
        assert_eq!(expired["points"], json!([]));
        assert_eq!(expired["domains"], json!([]));
        assert_eq!(expired["domainsAvailable"], false);
        assert_eq!(
            query(&db, 120, 180, "", now + 60)?["domains"],
            json!(["gone.org"])
        );
        record(&mut db, now + 120, None, None)?;
        let remaining: i64 =
            db.query_row("SELECT COUNT(*) FROM history_hosts", [], |r| r.get(0))?;
        assert_eq!(remaining, 0);
        Ok(())
    }

    #[test]
    fn domain_cursor_visits_each_name_once_across_old_and_new_samples() -> Result<()> {
        let mut db = database();
        let names: BTreeSet<_> = (0..215).map(|i| format!("host{i:03}.org")).collect();
        record(&mut db, 60, None, Some(&names))?;
        record(&mut db, 604_920, None, Some(&names))?;
        for start in [60, 604_920] {
            let mut seen: Vec<String> = Vec::new();
            loop {
                let after = seen.last().map_or("", String::as_str);
                let page = query(&db, start, 604_925, after, 604_925)?;
                let domains = page["domains"].as_array().unwrap();
                assert!(!domains.is_empty() && domains.len() <= 100);
                assert!(domains[0].as_str().unwrap() > after);
                seen.extend(domains.iter().map(|name| name.as_str().unwrap().to_owned()));
                if page["more"] == false {
                    break;
                }
            }
            assert!(seen.iter().eq(names.iter()));
        }
        Ok(())
    }

    #[test]
    fn full_retention_chart_bounds_density_and_weights_partial_buckets() -> Result<()> {
        let mut db = database();
        let end = 15_552_001;
        record(&mut db, 60, Some((2.0, 6.0, 2.0)), None)?;
        record(&mut db, 120, Some((6.0, 2.0, 6.0)), None)?;
        record(&mut db, end - 1, Some((1.0, 1.0, 5.0)), None)?;
        let view = query(&db, 1, end, "", end)?;
        let step = view["step"].as_i64().unwrap();
        assert!((end - 1) / step < 1200);
        let points = view["points"].as_array().unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0], json!({"time":1,"up":5.0,"down":3.0}));
        assert_eq!(points[1]["up"], 1.0);
        Ok(())
    }
}
