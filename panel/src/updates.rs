//! The dist branch points to the last successful build. A newer main commit
//! is informative only. Never use a URL supplied by a client for an update.
use crate::{ApiError, VERSION};
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};

const RELEASE: &str =
    "https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/refs/heads/dist/SOURCE_COMMIT";
const MAIN: &str = "https://api.github.com/repos/Rczlin/Hysteria2EazyInstaller/commits/main";

pub fn revision(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn parse(bytes: &[u8]) -> Option<String> {
    let id = std::str::from_utf8(bytes).ok()?.trim();
    revision(id, 40).then(|| id[..12].to_owned())
}

// Use Debian's system trust store via the already-required curl. The panel
// user runs both reads. No admin session, node address or local secrets leave it.
async fn read_revision(url: &'static str) -> Option<String> {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear()
        .args([
            "-q",
            "--proto",
            "=https",
            "-fsS",
            "--max-time",
            "15",
            "--connect-timeout",
            "8",
            "--max-filesize",
            "128",
            "-H",
            "Cache-Control: no-cache",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if url == MAIN {
        cmd.args(["-H", "Accept: application/vnd.github.sha"]);
    }
    let output = timeout(Duration::from_secs(18), cmd.arg(url).output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse(&output.stdout)
}

fn report(current: &str, latest: &str, main: Option<&str>) -> Value {
    json!({
        "current":current, "latest":latest, "main":main,
        "available": current != latest && main != Some(current),
        "building": main.is_some_and(|head| head != latest),
    })
}

pub async fn check() -> Result<Value, ApiError> {
    let (release, main) = tokio::join!(read_revision(RELEASE), read_revision(MAIN));
    let latest = release.ok_or(ApiError(
        StatusCode::BAD_GATEWAY,
        "无法从 GitHub 获取有效发布版本，请检查服务器网络后重试。",
    ))?;
    Ok(report(VERSION, &latest, main.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_only_full_published_commit_ids() {
        let id = "f324f1b4ec6b5d5d5195369daffdbf9fcbb3eadd";
        assert_eq!(
            parse(format!("{id}\n").as_bytes()).as_deref(),
            Some(&id[..12])
        );
        for value in [
            "",
            "bad",
            "<html>failure</html>",
            &id[..12],
            &format!("{id}\nextra"),
        ] {
            assert_eq!(parse(value.as_bytes()), None);
        }
    }

    #[test]
    fn unreleased_main_is_not_an_update_target() {
        let current = "1234567890ab";
        let latest = "4567890abcde";
        let main = "9876543210ab";
        assert_eq!(report(current, latest, None)["available"], true);
        assert_eq!(report(latest, latest, Some(main))["building"], true);
        assert_eq!(report(latest, latest, Some(main))["available"], false);
        assert_eq!(report(main, latest, Some(main))["available"], false);
        assert_eq!(report(current, latest, Some(main))["latest"], latest);
    }
}
