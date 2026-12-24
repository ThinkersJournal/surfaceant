// SPDX-License-Identifier: MIT OR Apache-2.0

//! The real relay behind `surfaceant-front`, over TLS with a throwaway certificate: a webhook
//! posted to the front arrives on a WebSocket opened through it.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use surfaceant_client::{Dedup, ExtraRoots, SessionEnd, session, session_with_roots};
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

#[allow(deprecated)] // `ring` provider: see `ensure_tls_provider` in surfaceant-client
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

/// The Rust client through the front, trusting the front's certificate by [`ExtraRoots`]. The controls: the public
/// roots alone and someone else's root both fail the handshake, and so does the right root under a name the
/// certificate does not carry.
#[tokio::test]
async fn the_rust_client_crosses_the_front_only_when_told_to_trust_its_root() {
    let dir = std::env::temp_dir().join(format!("sa-client-front-{}", std::process::id()));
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

    // `localhost` is the zone, so the client reaches the front without any DNS of ours.
    let c = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let cert = dir.join("localhost.pem");
    std::fs::write(
        &cert,
        format!("{}\n{}", c.signing_key.serialize_pem(), c.cert.pem()),
    )
    .unwrap();
    let (front_addr, _front) = front(FrontConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        apex: "localhost".into(),
        cert,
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
        allow_admin: true,
        alerts: Arc::new(Stderr),
    })
    .await
    .unwrap();

    let mut admin = TcpStream::connect(relay.addr).await.unwrap();
    admin
        .write_all(b"POST /admin/channels HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: 0\r\nauthorization: Bearer test-admin-secret\r\n\r\n")
        .await
        .unwrap();
    let mut out = String::new();
    admin.read_to_string(&mut out).await.unwrap();
    let made: Value = serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).unwrap();

    let cfg = surfaceant_client::Config {
        relay: format!("wss://localhost:{}", front_addr.port()),
        channel_id: made["channel_id"].as_str().unwrap().into(),
        token: made["token"].as_str().unwrap().into(),
        target: "http://127.0.0.1:1".into(),
    };
    let mut seen = Dedup::new(8);
    let mut last = 0;

    let refused = |end: SessionEnd| match end {
        SessionEnd::Retry(e) => e.to_string(),
        SessionEnd::Stop(why) => panic!("expected a failed handshake, got stop: {why}"),
    };
    let end = tokio::time::timeout(WAIT, session(&cfg, &mut seen, &mut last, &|_, _| {}))
        .await
        .expect("session returns");
    let why = refused(end);
    assert!(why.contains("UnknownIssuer"), "public roots only: {why}");

    let other = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let wrong = ExtraRoots::from_pem(other.cert.pem().as_bytes()).unwrap();
    let end = tokio::time::timeout(
        WAIT,
        session_with_roots(&cfg, &wrong, &mut seen, &mut last, &|_, _| {}),
    )
    .await
    .expect("session returns");
    // Same name and subject, another key: the signature does not check out.
    let why = refused(end);
    assert!(why.contains("certificate"), "someone else's root: {why}");

    let right = ExtraRoots::from_pem(c.cert.pem().as_bytes()).unwrap();
    let by_ip = surfaceant_client::Config {
        relay: format!("wss://127.0.0.1:{}", front_addr.port()),
        ..cfg.clone()
    };
    let end = tokio::time::timeout(
        WAIT,
        session_with_roots(&by_ip, &right, &mut seen, &mut last, &|_, _| {}),
    )
    .await
    .expect("session returns");
    refused(end);

    let program = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = surfaceant_client::Config {
        target: format!("http://{}", program.local_addr().unwrap()),
        ..cfg
    };
    // With the right root the webhook arrives. The local program is down, so the session ends on delivery:
    // that error is proof the event crossed the front.
    let posted = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut s = TcpStream::connect(relay.addr).await.unwrap();
        let request = format!(
            "POST /hooks/{} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: 7\r\n\r\npayload",
            cfg.channel_id
        );
        s.write_all(request.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 202"), "{out}");
    };
    let received = async {
        let (mut s, _) = program.accept().await.unwrap();
        let mut got = Vec::new();
        let mut chunk = [0u8; 1024];
        while !got.ends_with(b"payload") {
            let n = s.read(&mut chunk).await.unwrap();
            assert!(n > 0, "closed before the body");
            got.extend_from_slice(&chunk[..n]);
        }
        s.write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
            .await
            .unwrap();
    };
    tokio::time::timeout(WAIT, async {
        tokio::select! {
            end = session_with_roots(&cfg, &right, &mut seen, &mut last, &|_, _| {}) => {
                panic!("session ended early: {end:?}")
            }
            _ = async { tokio::join!(posted, received) } => {}
        }
    })
    .await
    .expect("the webhook arrives");

    relay.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
