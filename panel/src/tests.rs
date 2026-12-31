use super::*;
use axum::http::HeaderValue;

#[test]
fn reject_cross_origin_and_rebound_hosts() {
    let mut headers = HeaderMap::new();
    headers.insert("host", HeaderValue::from_static("127.0.0.1:9443"));
    assert!(!trusted(&headers, None));
    headers.insert("x-hy2", HeaderValue::from_static("1"));
    assert!(trusted(&headers, None));
    headers.insert("origin", HeaderValue::from_static("http://example.org"));
    assert!(!trusted(&headers, None));
    headers.insert("host", HeaderValue::from_static("example.org"));
    assert!(!trusted(&headers, None));
    assert!(!trusted(&headers, Some("example.org")));
    headers.insert("origin", HeaderValue::from_static("https://example.org"));
    assert!(trusted(&headers, Some("example.org")));
}

#[test]
fn wildcard_tls_accepts_ipv4_only_and_still_requires_matching_origin() {
    let mut headers = HeaderMap::new();
    headers.insert("x-hy2", HeaderValue::from_static("1"));
    for host in [
        "0.0.0.0",
        "example.com",
        "127.0.0.1@10.0.0.1",
        "239.0.0.1",
        "[::1]",
    ] {
        headers.insert("host", HeaderValue::from_static(host));
        assert!(!trusted(&headers, Some("0.0.0.0")));
    }
    headers.insert("host", HeaderValue::from_static("192.0.2.3:8443"));
    headers.insert("origin", HeaderValue::from_static("https://192.0.2.3:8443"));
    assert!(trusted(&headers, Some("0.0.0.0")));
    assert!(!trusted(&headers, Some("192.0.2.2")));
    assert!(!trusted(&headers, None));
    for origin in [
        "https://example.com",
        "http://192.0.2.3:8443",
        "https://192.0.2.3:9443",
    ] {
        headers.insert("origin", HeaderValue::from_static(origin));
        assert!(!trusted(&headers, Some("0.0.0.0")));
    }
}

#[test]
fn reject_injected_or_ambiguous_settings() {
    let mut settings = json!({"port":"30000-40000","hop":5,"sni":"node.example.com","bandwidth":0,"masquerade":"","password":"","reissue":false});
    assert!(helper::validate("config", &settings).is_ok());
    assert!(helper::validate("install", &settings).is_ok());
    for (key, bad) in [
        ("port", json!("65536")),
        ("port", json!("30000-20000")),
        ("hop", json!(4)),
        ("password", json!("$(touch /tmp/file)")),
        ("sni", json!("host\nmalicious")),
        ("masquerade", json!("example.com;id")),
    ] {
        let old = settings[key].take();
        settings[key] = bad;
        assert!(helper::validate("config", &settings).is_err());
        assert!(helper::validate("install", &settings).is_err());
        settings[key] = old;
    }
    assert!(helper::validate("service", &json!({"action":"restart nginx"})).is_err());
    assert!(helper::validate("service", &json!({"action":"install"})).is_err());
    assert!(helper::validate("install", &Value::Null).is_err());
    settings["reissue"] = json!(true);
    assert!(helper::validate("install", &settings).is_err());
    settings["reissue"] = json!(false);
    settings["binary"] = json!("/tmp/untrusted");
    assert!(helper::validate("install", &settings).is_err());
}

#[test]
fn upgrades_require_a_specific_release_and_never_accept_download_locations() {
    let command = |version: &str| json!({"action":"update-panel", "version":version});
    let target = if VERSION == "0123456789ab" {
        "fedcba987654"
    } else {
        "0123456789ab"
    };
    assert!(helper::validate("service", &command(target)).is_ok());
    for version in [
        VERSION,
        "",
        "0123456789AB",
        "aabbccddee0\n",
        "0000000000000",
    ] {
        assert!(helper::validate("service", &command(version)).is_err());
    }
    let mut injected = command(target);
    injected["url"] = json!("https://example.org/panel");
    assert!(helper::validate("service", &injected).is_err());
    assert!(helper::validate("service", &json!({"action":"update-panel"})).is_err());
    assert!(helper::validate("sync-cli", &Value::Null).is_err());
}

#[tokio::test]
async fn password_rotation_revokes_sessions_and_rejects_old_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin");
    let old = "a-strong-password";
    let new = "another-strong-password";
    auth::save(&path, old).unwrap();
    let auth = auth::Auth::new(path).unwrap();
    let ip = "127.0.0.1".parse().unwrap();
    let token = auth.login(ip, old.into()).await.unwrap();
    assert!(auth.valid(&token));
    assert!(
        auth.change(ip, &token, "wrong".into(), new.into())
            .await
            .is_err()
    );
    auth.change(ip, &token, old.into(), new.into())
        .await
        .unwrap();
    assert!(!auth.valid(&token));
    assert!(auth.login(ip, old.into()).await.is_err());
    assert!(auth.login(ip, new.into()).await.is_ok());
}
