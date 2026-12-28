//! The TLS front over real sockets, with a throwaway certificate and a stand-in relay.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use surfaceant_edge::{
    alert::{Recorded, Stderr},
    front::{FrontConfig, serve},
    rate::Limit,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        ClientConfig, RootCertStore,
        crypto::ring,
        pki_types::{CertificateDer, ServerName},
    },
};

const WAIT: Duration = Duration::from_secs(10);
const BIG: usize = 64 * 1024 * 1024;

/// Writes key + chain for the zone to `path` and returns the certificate to trust.
fn certificate(path: &PathBuf) -> CertificateDer<'static> {
    let c = rcgen::generate_simple_self_signed(vec![
        "zone.test".to_string(),
        "*.zone.test".to_string(),
        "other.example".to_string(),
    ])
    .unwrap();
    std::fs::write(
        path,
        format!("{}\n{}", c.signing_key.serialize_pem(), c.cert.pem()),
    )
    .unwrap();
    c.cert.der().clone()
}

/// Reads up to the blank line that ends an HTTP head; empty if the peer closed first.
async fn head<S: AsyncReadExt + Unpin>(s: &mut S) -> String {
    let mut got = Vec::new();
    let mut b = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        match tokio::time::timeout(WAIT, s.read(&mut b)).await.unwrap() {
            Ok(1) => got.push(b[0]),
            _ => return String::new(),
        }
    }
    String::from_utf8(got).unwrap()
}

/// A relay stand-in: `ok` for a request; for an upgrade, 101 and then an echo.
async fn relay() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let request = head(&mut s).await;
                if request.contains("upgrade: websocket") {
                    let r = "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n";
                    s.write_all(r.as_bytes()).await.unwrap();
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                } else if request.starts_with("GET /big") {
                    // More than any socket buffer holds.
                    let r = format!("HTTP/1.1 200 OK\r\ncontent-length: {BIG}\r\n\r\n");
                    let _ = s.write_all(r.as_bytes()).await;
                    let _ = s.write_all(&vec![0u8; BIG]).await;
                } else if request.starts_with("GET /cookies") {
                    let r = "HTTP/1.1 200 OK\r\nset-cookie: a=b; Domain=zone.test; Path=/\r\nset-cookie: c=d; domain = .zone.test; Secure\r\ncontent-length: 2\r\n\r\nok";
                    let _ = s.write_all(r.as_bytes()).await;
                } else {
                    let r = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
                    let _ = s.write_all(r.as_bytes()).await;
                }
            });
        }
    });
    a
}

fn config(name: &str, upstream: SocketAddr) -> (FrontConfig, CertificateDer<'static>) {
    let dir = std::env::temp_dir().join(format!("sa-front-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cert = dir.join("wildcard.pem");
    let der = certificate(&cert);
    let cfg = FrontConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        apex: "zone.test".into(),
        cert,
        upstream,
        handshake_timeout: Duration::from_secs(2),
        max_connections: 64,
        max_per_source: 32,
        rate: None,
        request_rate: None,
        idle_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(5),
        write_stall_timeout: Duration::from_secs(5),
        upgraded_idle_timeout: Duration::from_secs(5),
        allow_admin: false,
        alerts: Arc::new(Stderr),
    };
    (cfg, der)
}

#[allow(deprecated)] // `ring` provider: see `ensure_tls_provider` in surfaceant-client
async fn tls(
    addr: SocketAddr,
    trust: &CertificateDer<'static>,
    sni: &str,
) -> std::io::Result<TlsStream<TcpStream>> {
    let mut roots = RootCertStore::empty();
    roots.add(trust.clone()).unwrap();
    let cfg = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from(sni.to_string()).unwrap();
    let tcp = TcpStream::connect(addr).await?;
    tokio::time::timeout(WAIT, TlsConnector::from(Arc::new(cfg)).connect(name, tcp))
        .await
        .expect("handshake settles")
}

/// One request on an open connection; the status code.
async fn get(s: &mut TlsStream<TcpStream>, path: &str) -> u16 {
    let r = format!("GET {path} HTTP/1.1\r\nhost: zone.test\r\n\r\n");
    s.write_all(r.as_bytes()).await.unwrap();
    let h = head(s).await;
    let status = h.split(' ').nth(1).expect("a response").parse().unwrap();
    if h.contains("content-length: 2") {
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"ok");
    }
    status
}

async fn works(s: &mut TlsStream<TcpStream>) {
    assert_eq!(get(s, "/hooks/x").await, 200);
}

/// Everything the front sends before closing.
async fn reply_to(addr: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).await.unwrap();
    if !bytes.is_empty() {
        s.write_all(bytes).await.unwrap();
    }
    let mut got = Vec::new();
    // A reset is also "closed".
    let _ = tokio::time::timeout(WAIT, s.read_to_end(&mut got))
        .await
        .expect("the front closes the connection");
    got
}

#[tokio::test]
async fn forwards_our_names_and_refuses_every_other() {
    let (cfg, trust) = config("names", relay().await);
    let (addr, _task) = serve(cfg).await.unwrap();
    for sni in ["zone.test", "hooks.zone.test"] {
        works(&mut tls(addr, &trust, sni).await.unwrap()).await;
    }
    // The certificate covers other.example, so only the front's own check can refuse it.
    for sni in ["other.example", "mail.alice.zone.test"] {
        assert!(tls(addr, &trust, sni).await.is_err(), "{sni}");
    }
}

#[tokio::test]
async fn plain_http_and_silence_get_no_bytes() {
    let (cfg, _) = config("plain", relay().await);
    let (addr, _task) = serve(cfg).await.unwrap();
    assert!(
        reply_to(addr, b"GET / HTTP/1.1\r\nHost: zone.test\r\n\r\n")
            .await
            .is_empty()
    );
    assert!(reply_to(addr, b"").await.is_empty(), "handshake timeout");
}

#[tokio::test]
async fn one_source_cannot_hold_more_than_its_share() {
    let (mut cfg, trust) = config("cap", relay().await);
    cfg.max_per_source = 1;
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut first = tls(addr, &trust, "zone.test").await.unwrap();
    works(&mut first).await;
    assert!(tls(addr, &trust, "zone.test").await.is_err());
    drop(first);
    // The slot comes back.
    for _ in 0..100 {
        if let Ok(mut s) = tls(addr, &trust, "zone.test").await {
            works(&mut s).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("slot never freed");
}

#[tokio::test]
async fn a_replaced_certificate_is_picked_up_and_a_broken_one_is_not() {
    let (mut cfg, old) = config("reload", relay().await);
    let sink = Arc::new(Recorded::default());
    cfg.alerts = sink.clone();
    let path = cfg.cert.clone();
    let (addr, _task) = serve(cfg).await.unwrap();
    // File times are coarse on some systems.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let new = certificate(&path);
    works(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
    assert!(tls(addr, &old, "zone.test").await.is_err());
    assert!(sink.taken().is_empty(), "a good replacement is silent");
    tokio::time::sleep(Duration::from_millis(1100)).await;
    std::fs::write(&path, "garbage").unwrap();
    works(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
    works(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
    let raised = sink.taken();
    assert_eq!(raised.len(), 1, "once per bad file, not per connection");
    assert_eq!(raised[0].0, "surfaceant-front");
    assert!(raised[0].1.starts_with("keeping the old certificate"));
}

#[tokio::test]
async fn a_non_loopback_upstream_is_refused() {
    let (cfg, _) = config("upstream", "192.0.2.1:80".parse().unwrap());
    assert!(serve(cfg).await.err().unwrap().contains("loopback"));
}

#[tokio::test]
async fn one_source_gets_429_over_its_request_limit_even_on_new_connections() {
    let (mut cfg, trust) = config("requests", relay().await);
    cfg.request_rate = Some(Limit {
        burst: 2.0,
        per_sec: 0.001,
    });
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut s = tls(addr, &trust, "zone.test").await.unwrap();
    assert_eq!(get(&mut s, "/hooks/x").await, 200);
    assert_eq!(get(&mut s, "/hooks/x").await, 200);
    assert_eq!(get(&mut s, "/hooks/x").await, 429);
    let mut other = tls(addr, &trust, "zone.test").await.unwrap();
    assert_eq!(get(&mut other, "/hooks/x").await, 429);
}

#[tokio::test]
async fn no_cookie_reaches_the_client_with_a_domain() {
    let (cfg, trust) = config("cookies", relay().await);
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut s = tls(addr, &trust, "alice.zone.test").await.unwrap();
    s.write_all(b"GET /cookies HTTP/1.1\r\nhost: alice.zone.test\r\n\r\n")
        .await
        .unwrap();
    let h = head(&mut s).await;
    let cookies: Vec<&str> = h
        .lines()
        .filter_map(|l| l.strip_prefix("set-cookie: "))
        .collect();
    assert_eq!(cookies, ["a=b; Path=/", "c=d; Secure"], "{h}");
}

#[tokio::test]
async fn admin_is_not_forwarded_unless_allowed() {
    for (allow, want) in [(false, 404), (true, 200)] {
        let (mut cfg, trust) = config(&format!("admin-{allow}"), relay().await);
        cfg.allow_admin = allow;
        let (addr, _task) = serve(cfg).await.unwrap();
        let mut s = tls(addr, &trust, "zone.test").await.unwrap();
        assert_eq!(get(&mut s, "/admin/usage").await, want);
        // On the same connection, a later request is judged on its own.
        assert_eq!(get(&mut s, "/hooks/x").await, 200);
    }
}

#[tokio::test]
async fn the_request_idle_limit_does_not_apply_to_an_upgraded_connection() {
    let (mut cfg, trust) = config("idle", relay().await);
    cfg.idle_timeout = Duration::from_millis(500);
    let (addr, _task) = serve(cfg).await.unwrap();

    let mut quiet = tls(addr, &trust, "zone.test").await.unwrap();
    works(&mut quiet).await;
    let mut rest = Vec::new();
    // A close without close_notify is also "closed".
    let _ = tokio::time::timeout(WAIT, quiet.read_to_end(&mut rest))
        .await
        .expect("the idle connection is closed");

    let mut ws = tls(addr, &trust, "zone.test").await.unwrap();
    ws.write_all(b"GET /connect HTTP/1.1\r\nhost: zone.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n")
        .await
        .unwrap();
    assert!(head(&mut ws).await.starts_with("HTTP/1.1 101"));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    ws.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    tokio::time::timeout(WAIT, ws.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"ping");
}

/// Waits until the only slot of this source can be taken again.
async fn slot_frees(addr: SocketAddr, trust: &CertificateDer<'static>) {
    for _ in 0..100 {
        if let Ok(mut s) = tls(addr, trust, "zone.test").await {
            works(&mut s).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("slot never freed");
}

#[tokio::test]
async fn a_client_that_stops_reading_loses_its_connection() {
    let (mut cfg, trust) = config("stall", relay().await);
    cfg.max_per_source = 1;
    cfg.write_stall_timeout = Duration::from_millis(500);
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut s = tls(addr, &trust, "zone.test").await.unwrap();
    s.write_all(b"GET /big HTTP/1.1\r\nhost: zone.test\r\n\r\n")
        .await
        .unwrap();
    // Held open and never read.
    slot_frees(addr, &trust).await;
    drop(s);
}

#[tokio::test]
async fn a_silent_upgraded_connection_is_closed_and_a_chatty_one_is_kept() {
    let (mut cfg, trust) = config("ws-idle", relay().await);
    cfg.upgraded_idle_timeout = Duration::from_millis(1000);
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut ws = tls(addr, &trust, "zone.test").await.unwrap();
    ws.write_all(b"GET /connect HTTP/1.1\r\nhost: zone.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n")
        .await
        .unwrap();
    assert!(head(&mut ws).await.starts_with("HTTP/1.1 101"));
    // Twice the limit in total, never that long without bytes.
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        ws.write_all(b"ping").await.unwrap();
        let mut b = [0u8; 4];
        tokio::time::timeout(WAIT, ws.read_exact(&mut b))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&b, b"ping");
    }
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(WAIT, ws.read_to_end(&mut rest))
        .await
        .expect("the silent upgraded connection is closed");
}
