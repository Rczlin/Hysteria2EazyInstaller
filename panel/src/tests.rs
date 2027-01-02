use super::*;

#[test]
fn a_dashboard_losing_its_lease_reports_unavailability_not_bad_credentials() {
    assert!(controller_term(7, Some(7)).is_ok());
    for current in [None, Some(8)] {
        let error = controller_term(7, current).unwrap_err();
        assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(error.1.contains("控制节点") && error.1.contains("登录"));
    }
    assert_eq!(denied().0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn shared_listener_keeps_rpc_live_but_not_sessions_across_elections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin");
    let password = "temporary-password";
    auth::save(&path, password).unwrap();
    let first = auth::Auth::new(path.clone()).unwrap();
    let peer: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    let token = first.login(peer.ip(), password.into()).await.unwrap();
    let admin = |auth| {
        Router::new()
            .route(
                "/api/{op}",
                get(
                    |State(auth): State<Arc<auth::Auth>>,
                     ConnectInfo(_): ConnectInfo<SocketAddr>,
                     Path(op): Path<String>,
                     h: HeaderMap| async move {
                        if op == "session" && auth.valid(session(&h, false)) {
                            StatusCode::OK
                        } else {
                            StatusCode::UNAUTHORIZED
                        }
                    },
                ),
            )
            .with_state(Arc::new(auth))
    };
    let (web, rx) = watch::channel(None);
    let app = proxy_routes(cluster::probe::router(), rx);
    let request = |uri: &str| {
        app.clone().oneshot(
            axum::http::Request::builder()
                .uri(uri)
                .extension(ConnectInfo(peer))
                .header(header::COOKIE, format!("hy2_http_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    for uri in ["/", "/api/session"] {
        let response = request(uri).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    // A plain GET reaches the WebSocket extractor even on a follower.
    let rpc = request("/cluster/v1").await.unwrap();
    assert!(rpc.status().is_client_error());
    assert!(!rpc.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    set_dashboard(&web, Some(7), |_| Ok(admin(first))).unwrap();
    set_dashboard(&web, Some(7), |_| Ok(admin(auth::Auth::new(path.clone())?))).unwrap();
    assert_eq!(
        request("/api/session").await.unwrap().status(),
        StatusCode::OK
    );
    set_dashboard(&web, Some(8), |_| Ok(admin(auth::Auth::new(path.clone())?))).unwrap();
    assert_eq!(
        request("/api/session").await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(set_dashboard(&web, Some(9), |_| anyhow::bail!("missing password")).is_err());
    assert_eq!(
        request("/api/session").await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(request("/cluster/v1").await.unwrap().status(), rpc.status());
}

#[tokio::test]
async fn a_delayed_admin_reply_cannot_cross_a_leadership_gap() {
    let (web, rx) = watch::channel(None);
    let app = proxy_routes(Router::new(), rx);
    let delayed = Router::new().route(
        "/",
        get({
            let web = web.clone();
            move || async move {
                set_dashboard(&web, None, |_| unreachable!()).unwrap();
                set_dashboard(&web, Some(3), |_| Ok(Router::new())).unwrap();
                "private data"
            }
        }),
    );
    set_dashboard(&web, Some(3), |_| Ok(delayed)).unwrap();
    let reply = app
        .oneshot(axum::http::Request::new(Body::empty()))
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn only_successful_remove_and_transfer_acks_survive_lease_loss() {
    for (action, success, expected) in [
        ("remove", true, StatusCode::OK),
        ("transfer", true, StatusCode::OK),
        ("remove", false, StatusCode::SERVICE_UNAVAILABLE),
        ("transfer", false, StatusCode::SERVICE_UNAVAILABLE),
        ("edit", true, StatusCode::SERVICE_UNAVAILABLE),
        ("invite", true, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let (web, rx) = watch::channel(None);
        let app = proxy_routes(Router::new(), rx);
        let dashboard = Router::new().route(
            "/api/cluster",
            axum::routing::post({
                let web = web.clone();
                move || async move {
                    cluster_write(json!({"action":action}), |_| async move {
                        web.send_replace(None);
                        if !success {
                            return Err(invalid("操作失败"));
                        }
                        if action == "invite" {
                            return Ok(json!({"ticket":"private"}));
                        }
                        Ok(json!({}))
                    })
                    .await
                }
            }),
        );
        set_dashboard(&web, Some(7), |_| Ok(dashboard)).unwrap();
        let request = axum::http::Request::post("/api/cluster")
            .body(Body::empty())
            .unwrap();
        let reply = app.oneshot(request).await.unwrap();
        assert_eq!(reply.status(), expected, "{action} success={success}");
    }
}

#[test]
fn setup_requires_a_standalone_dashboard_and_a_private_transport() {
    let local = DashboardControl::new("127.0.0.1:8080".parse().unwrap());
    let public = DashboardControl::new("0.0.0.0:8080".parse().unwrap());
    let mut request = access::Request {
        ip: "127.0.0.1".parse().unwrap(),
        authority: "127.0.0.1:8080".parse().unwrap(),
        secure: false,
        tunneled: false,
    };
    assert!(local.allow_setup(false, &request).is_ok());
    assert_eq!(
        public.allow_setup(false, &request).unwrap_err().0,
        StatusCode::FORBIDDEN
    );
    request.ip = "192.0.2.17".parse().unwrap();
    assert!(local.allow_setup(false, &request).is_err());
    assert!(public.allow_setup(false, &request).is_err());
    request.secure = true;
    assert!(public.allow_setup(false, &request).is_ok());
    assert!(public.allow_setup(true, &request).is_err());
    request.tunneled = true;
    assert!(local.allow_setup(false, &request).is_ok());
}

#[tokio::test]
async fn disconnect_cannot_cancel_enrollment_or_allow_a_competing_update() {
    let control = DashboardControl::new("127.0.0.1:8080".parse().unwrap());
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, commit) = tokio::sync::oneshot::channel();
    let request = tokio::spawn({
        let control = control.clone();
        async move {
            control
                .change(PanelChange::Setup, async move {
                    started.send(()).unwrap();
                    commit.await.unwrap();
                    Ok(json!({"id":"7"}))
                })
                .await
        }
    });
    ready.await.unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    for change in [PanelChange::Probe, PanelChange::Setup, PanelChange::Upgrade] {
        let error = control
            .change(change, async { Ok(json!({})) })
            .await
            .unwrap_err();
        assert_eq!(error.0, StatusCode::CONFLICT);
    }
    finish.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(1), control.changes.acquire())
        .await
        .unwrap();
    assert!(result.is_err());
    assert_eq!(
        control.active().unwrap_err().0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn failed_setup_allows_retry_and_the_success_reply_survives_keep_alive() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let control = DashboardControl::new(address);
    let failure = control
        .change(PanelChange::Setup, async { Err(invalid("邀请无效")) })
        .await
        .unwrap_err();
    assert_eq!(failure.0, StatusCode::BAD_REQUEST);
    control
        .change(PanelChange::Probe, async { Ok(json!({"ok":true})) })
        .await
        .unwrap();
    assert!(control.active().is_ok());

    let handle = control.handle.clone();
    let app = Router::new().route(
        "/",
        get(|| async { StatusCode::NO_CONTENT }).post(move || async move {
            control
                .change(PanelChange::Setup, async { Ok(json!({"id":"9"})) })
                .await
                .map(Json)
        }),
    );
    let server = tokio::spawn(
        axum_server::from_tcp(listener)
            .handle(handle)
            .serve(app.into_make_service()),
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        let stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut client = tokio::io::BufReader::new(stream);
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut reply = String::new();
        while !reply.ends_with("\r\n\r\n") {
            assert_ne!(client.read_line(&mut reply).await.unwrap(), 0);
        }
        assert!(reply.starts_with("HTTP/1.1 204"));
        client
            .write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        reply.clear();
        client.read_to_string(&mut reply).await.unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"));
        assert_eq!(reply.split_once("\r\n\r\n").unwrap().1, r#"{"id":"9"}"#);
        server.await.unwrap().unwrap();
    })
    .await
    .unwrap();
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
        ("cluster-setup", Value::Null),
        ("cluster-setup", json!({"action":"recover"})),
        ("cluster-probe", json!({"addr":"https://example.org"})),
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
