use super::*;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Error, client::IntoClientRequest},
};

#[test]
fn only_canonical_https_origins_are_probed() {
    assert!(validate_origin("https://node.example.com:8443").is_ok());
    for origin in [
        "127.0.0.1:8443",
        "http://node.example.com",
        "https://NODE.example.com",
        "https://node.example.com/",
        "https://node.example.com/cluster/v1",
        "https://node.example.com?token=private",
    ] {
        assert!(validate_origin(origin).is_err(), "{origin}");
    }
}

#[tokio::test]
async fn wrong_node_and_truncated_replies_fail() -> Result<()> {
    let expected = [0; 32];
    let digest = "66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925";
    for reply in [&[2; 32][..], &expected[..31], &expected[..]] {
        for check in [Expected::Local(&expected), Expected::remote(digest)?] {
            let (mut tx, rx) = tokio::io::duplex(32);
            tx.write_all(reply).await?;
            drop(tx);
            assert_eq!(read_proof(rx, check).await.is_ok(), reply == expected);
        }
    }
    Ok(())
}

#[test]
fn remote_proof_requires_a_full_hex_digest() {
    for invalid in ["00".repeat(31), "00".repeat(33), "zz".repeat(32)] {
        assert!(Expected::remote(&invalid).is_err());
    }
}

#[tokio::test]
async fn cancelling_preflight_revokes_an_unclaimed_proof() -> Result<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let pending = tokio::select! {
        result = with_proof(false, |_| async move {
            let pending = ACTIVE.lock().unwrap().clone();
            assert!(pending.upgrade().is_some());
            tx.send(pending).unwrap();
            std::future::pending().await
        }) => panic!("preflight stopped unexpectedly: {result:?}"),
        pending = rx => pending.unwrap(),
    };
    assert!(pending.upgrade().is_none());

    let _guard = SERIAL.lock().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/cluster/v1", listener.local_addr()?);
    tokio::select! {
        result = axum::serve(listener, router()) => bail!("listener stopped: {result:?}"),
        result = timeout(Duration::from_secs(3), connect_async(&url)) => {
            assert!(matches!(result?, Err(Error::Http(reply)) if reply.status() == StatusCode::NOT_FOUND));
        }
    }
    Ok(())
}

#[tokio::test]
async fn only_one_non_browser_upgrade_can_collect_the_live_proof() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/cluster/v1", listener.local_addr()?);
    let client = with_proof(false, |digest| async move {
        let mut browser = url.as_str().into_client_request()?;
        browser
            .headers_mut()
            .insert("origin", "https://site.example.com".parse()?);
        assert!(matches!(connect_async(browser).await, Err(Error::Http(_))));
        for suffix in ["?token=test", "/extra"] {
            assert!(matches!(
                connect_async(format!("{url}{suffix}")).await,
                Err(Error::Http(_))
            ));
        }

        let (ws, _) = connect_async(&url).await?;
        read_proof(tunnel::client_stream(ws), Expected::remote(&digest)?).await?;
        assert!(matches!(connect_async(&url).await, Err(Error::Http(_))));
        Ok(Value::Null)
    });
    tokio::select! {
        result = axum::serve(listener, router()) => bail!("listener stopped: {result:?}"),
        result = timeout(Duration::from_secs(3), client) => result??,
    };
    Ok(())
}
