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
fn reject_injected_or_ambiguous_settings() {
    let mut settings = json!({"port":"30000-40000","hop":5,"sni":"node.example.com","bandwidth":0,"masquerade":"","password":"","reissue":false});
    assert!(helper::validate("config", &settings).is_ok());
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
        settings[key] = old;
    }
    assert!(helper::validate("service", &json!({"action":"restart nginx"})).is_err());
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
