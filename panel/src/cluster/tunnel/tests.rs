use super::*;
use std::fs;
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};

#[tokio::test]
async fn access_headers_are_sensitive_exact_origin_only_and_reloaded() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path();
    let origin = "https://hk.example.com:8443";
    fs::write(
        path,
        r#"{"https://hk.example.com:8443":{"id":"token-id","secret":"token-value"}}"#,
    )
    .unwrap();
    let req = request(origin, path).await.unwrap();
    assert_eq!(req.uri(), "wss://hk.example.com:8443/cluster/v1");
    assert_eq!(req.headers()["cf-access-client-id"], "token-id");
    assert_eq!(req.headers()["cf-access-client-secret"], "token-value");
    assert!(!format!("{req:?}").contains("token-"));
    for other in [
        "https://hk.example.com",
        "https://hk.example.com.evil.net:8443",
    ] {
        let req = request(other, path).await.unwrap();
        assert!(!req.headers().contains_key("cf-access-client-id"));
        assert!(!req.headers().contains_key("cf-access-client-secret"));
    }
    fs::write(path, "{}").unwrap();
    let req = request(origin, path).await.unwrap();
    assert!(!req.headers().contains_key("cf-access-client-secret"));
    for invalid in [
        "https://hk.example.com:8443@evil.net",
        "https://hk.example.com:8443/foo",
        "http://hk.example.com",
        "127.0.0.1:443",
    ] {
        assert!(request(invalid, path).await.is_err());
    }
}

#[tokio::test]
async fn unsafe_access_file_fails_closed_without_disclosing_credentials() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path();
    let origin = "https://hk.example.com";
    for invalid in [
        r#"{"https://hk.example.com":{"id":"private-id","secret":"private-key\r\nx: injected"}}"#,
        r#"{"https://hk.example.com":{"private-key":"bad-field"}}"#,
    ] {
        fs::write(path, invalid).unwrap();
        let err = request(origin, path).await.unwrap_err();
        assert!(!format!("{err:?}").contains("private-"));
    }
    fs::write(path, format!("{{}}{}", " ".repeat(128 * 1024))).unwrap();
    assert!(request(origin, path).await.is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, "{}").unwrap();
        for mode in [0o604, 0o620] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(request(origin, path).await.is_err());
        }
    }
}

async fn local_tls(
    name: &str,
) -> (
    Request,
    Arc<ClientConfig>,
    tokio::net::TcpListener,
    tokio_rustls::TlsAcceptor,
) {
    use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    let key = rcgen::generate_simple_self_signed(vec![name.to_owned()]).unwrap();
    let tls = tls_config(key.cert.pem().as_bytes()).unwrap();
    let server =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![key.cert.der().clone()],
                PrivatePkcs8KeyDer::from(key.key_pair.serialize_der()).into(),
            )
            .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let req = format!("wss://{}/cluster/v1", listener.local_addr().unwrap())
        .into_client_request()
        .unwrap();
    (req, tls, listener, TlsAcceptor::from(Arc::new(server)))
}

#[tokio::test]
async fn trusted_certificate_for_another_host_fails_before_http_upgrade() {
    let (req, tls, listener, acceptor) = local_tls("other.example.com").await;
    let handshake = async {
        let (socket, _) = listener.accept().await.unwrap();
        assert!(acceptor.accept(socket).await.is_err());
    };
    let ((), result) = tokio::join!(handshake, dial(req, tls));
    assert!(result.is_err());
}

#[tokio::test]
async fn verified_wss_rejects_redirect_without_exposing_response() {
    let (req, tls, listener, acceptor) = local_tls("127.0.0.1").await;
    let redirect = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut conn = acceptor.accept(socket).await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(conn.read_u8().await.unwrap());
        }
        conn.write_all(
            b"HTTP/1.1 302 Found\r\nLocation: https://other.example.com/private\r\n\r\n",
        )
        .await
        .unwrap();
        conn.shutdown().await.unwrap();
    };
    let ((), result) = tokio::join!(redirect, dial(req, tls));
    let err = result.unwrap_err();
    assert!(err.to_string().contains("302"));
    assert!(!format!("{err:?}").contains("private"));
}

async fn pair() -> (DuplexStream, WebSocketStream<DuplexStream>) {
    let (a, b) = tokio::io::duplex(1024);
    let client = WebSocketStream::from_raw_socket(a, Role::Client, Some(ws_config())).await;
    let server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    (client_stream(client), server)
}

#[tokio::test]
async fn pooled_stream_can_alternate_requests_until_peer_close() {
    let (mut stream, mut ws) = pair().await;
    for n in 0..4_u8 {
        stream.write_u8(n).await.unwrap();
        assert_eq!(ws.next().await.unwrap().unwrap(), Message::binary(vec![n]));
        ws.send(Message::binary(vec![n + 1])).await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), n + 1);
    }
    ws.close(None).await.unwrap();
    assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
}

#[tokio::test]
async fn control_frames_stay_out_of_payload_and_shutdown_drains_the_last_chunk() {
    let (mut stream, mut ws) = pair().await;
    let response = vec![42; 100_003];
    let local = async {
        let mut request = [0; 3];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"rpc");
        stream.write_all(&response).await.unwrap();
        stream.shutdown().await.unwrap();
        drop(stream);
    };
    let remote = async {
        ws.send(Message::Ping(b"xyz".as_slice().into()))
            .await
            .unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap(),
            Message::Pong(b"xyz".as_slice().into())
        );
        ws.send(Message::binary(b"rpc".as_slice())).await.unwrap();
        let mut result = Vec::new();
        loop {
            match ws.next().await.unwrap().unwrap() {
                Message::Binary(data) => {
                    assert!(data.len() <= CHUNK);
                    result.extend_from_slice(&data);
                }
                Message::Close(_) => break,
                _ => panic!("expected a binary stream"),
            }
        }
        assert_eq!(result, response);
    };
    tokio::join!(local, remote);
}

#[tokio::test]
async fn late_inbound_data_cannot_cancel_a_buffered_reply_on_drop() {
    let (mut stream, mut ws) = pair().await;
    let reply = vec![0x11; CHUNK];
    stream.write_all(&reply).await.unwrap();
    drop(stream);
    // The underlying socket is smaller than the reply, so the outbound write
    // cannot complete until we start reading. Race it with a final inbound frame.
    ws.send(Message::binary(b"late".as_slice())).await.unwrap();
    let mut result = Vec::new();
    while let Message::Binary(data) = ws.next().await.unwrap().unwrap() {
        result.extend_from_slice(&data);
    }
    assert_eq!(result, reply);
}

#[tokio::test]
async fn non_binary_or_oversized_messages_end_the_byte_stream() {
    for message in [Message::text("bad"), Message::binary(vec![1; CHUNK + 1])] {
        let (mut stream, mut ws) = pair().await;
        let _ = ws.send(message).await;
        assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
    }
}
