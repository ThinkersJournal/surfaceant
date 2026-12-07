// SPDX-License-Identifier: MIT OR Apache-2.0

//! The real relay behind `surfaceant-front`, over TLS with a throwaway certificate: a webhook
//! posted to the front arrives on a WebSocket opened through it.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use surfaceant_edge::{
    alert::Stderr,
    front::{FrontConfig, serve as front},
};
use surfaceant_logic::Limits;
use surfaceant_relay::{Config, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        ClientConfig, RootCertStore, crypto::ring, pki_types::CertificateDer, pki_types::ServerName,
    },
};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const WAIT: Duration = Duration::from_secs(10);

async fn tls(addr: SocketAddr, trust: &CertificateDer<'static>) -> TlsStream<TcpStream> {
    let mut roots = RootCertStore::empty();
    roots.add(trust.clone()).unwrap();
    let cfg = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = TcpStream::connect(addr).await.unwrap();
    TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("hooks.zone.test").unwrap(), tcp)
        .await
        .unwrap()
}

/// One `POST` on its own connection: status and body.
async fn post(
    addr: SocketAddr,
    trust: &CertificateDer<'static>,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, String) {
    let mut s = tls(addr, trust).await;
    let request = format!(
        "POST {path} HTTP/1.1\r\nhost: hooks.zone.test\r\nconnection: close\r\ncontent-length: {}\r\n{headers}\r\n{body}",
        body.len()
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    // A close without close_notify is also "closed".
    let _ = tokio::time::timeout(WAIT, s.read_to_end(&mut out))
        .await
        .expect("a reply");
    let out = String::from_utf8(out).unwrap();
    let status = out.split(' ').nth(1).expect("a response").parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

#[tokio::test]
async fn a_webhook_crosses_the_front_to_the_relay_and_back_down_the_websocket() {
    let dir = std::env::temp_dir().join(format!("sa-behind-front-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let relay = serve(Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        registry: dir.join("registry.db"),
        buffer: dir.join("buffer.db"),
        channel_key: "test-channel-key".into(),
        admin_secret: "test-admin-secret".into(),
        limits: Limits::default(),
    })
    .await
    .unwrap();

    let c = rcgen::generate_simple_self_signed(vec!["*.zone.test".to_string()]).unwrap();
    let cert = dir.join("wildcard.pem");
    std::fs::write(
        &cert,
        format!("{}\n{}", c.signing_key.serialize_pem(), c.cert.pem()),
    )
    .unwrap();
    let trust = c.cert.der().clone();
    let config = |allow_admin| FrontConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        apex: "zone.test".into(),
        cert: cert.clone(),
        upstream: relay.addr,
        handshake_timeout: WAIT,
        max_connections: 16,
        max_per_source: 16,
        rate: None,
        request_rate: None,
        idle_timeout: WAIT,
        request_timeout: WAIT,
        write_stall_timeout: WAIT,
        upgraded_idle_timeout: WAIT,
        allow_admin,
        alerts: Arc::new(Stderr),
    };
    let (public, _public) = front(config(false)).await.unwrap();
    let (operator, _operator) = front(config(true)).await.unwrap();

    let auth = "authorization: Bearer test-admin-secret\r\n";
    let (status, _) = post(public, &trust, "/admin/channels", auth, "").await;
    assert_eq!(status, 404, "the right secret does not get through");
    let (status, body) = post(operator, &trust, "/admin/channels", auth, "").await;
    assert_eq!(status, 201);
    let made: Value = serde_json::from_str(&body).unwrap();
    let (id, token) = (
        made["channel_id"].as_str().unwrap(),
        made["token"].as_str().unwrap(),
    );

    let mut req = format!("wss://hooks.zone.test/connect/{id}")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::client_async(req, tls(public, &trust).await)
        .await
        .unwrap();
    macro_rules! next {
        () => {{
            let m = tokio::time::timeout(WAIT, ws.next())
                .await
                .expect("a frame")
                .expect("socket open")
                .unwrap();
            let Message::Text(t) = m else {
                panic!("not text: {m:?}")
            };
            serde_json::from_str::<Value>(t.as_str()).unwrap()
        }};
    }
    let hello = json!({"type": "hello", "v": 1, "last_acked_seq": 0});
    ws.send(Message::text(hello.to_string())).await.unwrap();
    assert_eq!(next!()["type"], "welcome");

    let (status, _) = post(
        public,
        &trust,
        &format!("/hooks/{id}"),
        "x-github-delivery: gh-1\r\n",
        "payload",
    )
    .await;
    assert_eq!(status, 202);
    let event = next!();
    assert_eq!(event["delivery_id"], "gh-1");
    assert_eq!(event["body_b64"], "cGF5bG9hZA==");

    ws.send(Message::text(json!({"type": "ping"}).to_string()))
        .await
        .unwrap();
    assert_eq!(next!(), json!({"type": "pong"}));

    relay.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
