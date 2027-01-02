use super::*;

#[test]
fn a_dashboard_losing_its_term_reports_unavailability_not_bad_credentials() {
    assert!(controller_term(7, Some(7)).is_ok());
    for current in [None, Some(8)] {
        let error = controller_term(7, current).unwrap_err();
        assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(error.1.contains("控制节点") && error.1.contains("登录"));
    }
    assert_eq!(denied().0, StatusCode::UNAUTHORIZED);
}

#[test]
fn scoped_requests_never_fall_back_to_the_local_node() {
    let mut h = HeaderMap::new();
    assert_eq!(node_target(&h, None).unwrap(), None);
    assert!(node_target(&h, Some(7)).is_err());
    for bad in ["", "0", "07", "+7", "7,8", "7 ", "9007199254740992"] {
        h.insert("x-hy2-node", bad.parse().unwrap());
        assert!(node_target(&h, Some(7)).is_err(), "{bad}");
    }
    h.insert("x-hy2-node", "7".parse().unwrap());
    assert!(node_target(&h, None).is_err());
    assert_eq!(node_target(&h, Some(7)).unwrap(), None);
    assert_eq!(node_target(&h, Some(8)).unwrap(), Some(7));
    h.append("x-hy2-node", "7".parse().unwrap());
    assert!(node_target(&h, Some(8)).is_err());
}

#[tokio::test]
async fn agents_reject_admin_operations_and_wrong_method_payloads() {
    let traffic = traffic::start();
    let version = if VERSION == "000000000000" {
        "123456789abc"
    } else {
        "000000000000"
    };
    let upgrade = json!({"action":"update-panel", "version":version});
    assert!(helper::validate("service", &upgrade).is_ok());
    for (op, data) in [
        ("login", json!({"password":"secret"})),
        ("password", json!({"current":"secret", "password":"other"})),
        ("logout", json!({})),
        ("cluster", json!({"action":"promote"})),
        ("session", Value::Null),
        ("login-audit", Value::Null),
        ("updates", Value::Null),
        ("service", upgrade),
        ("update-panel", json!({"version":version})),
        ("install", Value::Null),
        ("config", json!("unexpected")),
        ("traffic", json!({})),
    ] {
        assert!(!node_allowed(op, &data), "{op}");
        let error = node_request(&traffic, op, data).await.unwrap_err();
        assert_eq!(error.0, StatusCode::BAD_REQUEST, "{op}");
    }
}

#[test]
fn service_upgrades_are_scoped_to_the_correct_machine() {
    assert!(node_allowed("service", &json!({"action":"update-core"})));
    assert!(!node_allowed("service", &json!({"action":"update-panel"})));
    assert!(!node_allowed("service", &json!({"action":"install"})));
    let mut h = HeaderMap::new();
    h.insert("x-hy2-node", "2".parse().unwrap());
    assert!(unscoped(&h).is_err());
}

#[test]
fn switching_protocols_selects_only_the_corresponding_cookie() {
    let mut headers = HeaderMap::new();
    for secure in [false, true] {
        let value = if secure { "tls" } else { "plain" };
        let res = cookie(value, secure);
        let set = res.headers()[header::SET_COOKIE].to_str().unwrap();
        assert_eq!(set.contains("; Secure"), secure);
        assert!(set.contains("; HttpOnly; SameSite=Strict"));
        headers.append(
            header::COOKIE,
            set.split(';').next().unwrap().parse().unwrap(),
        );
    }
    assert_eq!(session(&headers, true), "tls");
    assert_eq!(session(&headers, false), "plain");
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
