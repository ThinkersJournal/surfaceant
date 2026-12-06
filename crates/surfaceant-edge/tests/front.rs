//! The TLS front over real sockets, with a throwaway certificate and a stand-in relay.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use surfaceant_edge::{
    alert::{Recorded, Stderr},
    front::{FrontConfig, serve},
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

/// A relay stand-in that echoes.
async fn echo() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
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
        alerts: Arc::new(Stderr),
    };
    (cfg, der)
}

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

async fn echoes(s: &mut TlsStream<TcpStream>) {
    s.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    tokio::time::timeout(WAIT, s.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"ping");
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
    let (cfg, trust) = config("names", echo().await);
    let (addr, _task) = serve(cfg).await.unwrap();
    for sni in ["zone.test", "hooks.zone.test"] {
        echoes(&mut tls(addr, &trust, sni).await.unwrap()).await;
    }
    // The certificate covers other.example, so only the front's own check can refuse it.
    for sni in ["other.example", "mail.alice.zone.test"] {
        assert!(tls(addr, &trust, sni).await.is_err(), "{sni}");
    }
}

#[tokio::test]
async fn plain_http_and_silence_get_no_bytes() {
    let (cfg, _) = config("plain", echo().await);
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
    let (mut cfg, trust) = config("cap", echo().await);
    cfg.max_per_source = 1;
    let (addr, _task) = serve(cfg).await.unwrap();
    let mut first = tls(addr, &trust, "zone.test").await.unwrap();
    echoes(&mut first).await;
    assert!(tls(addr, &trust, "zone.test").await.is_err());
    drop(first);
    // The slot comes back.
    for _ in 0..100 {
        if let Ok(mut s) = tls(addr, &trust, "zone.test").await {
            echoes(&mut s).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("slot never freed");
}

#[tokio::test]
async fn a_replaced_certificate_is_picked_up_and_a_broken_one_is_not() {
    let (mut cfg, old) = config("reload", echo().await);
    let sink = Arc::new(Recorded::default());
    cfg.alerts = sink.clone();
    let path = cfg.cert.clone();
    let (addr, _task) = serve(cfg).await.unwrap();
    // File times are coarse on some systems.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let new = certificate(&path);
    echoes(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
    assert!(tls(addr, &old, "zone.test").await.is_err());
    assert!(sink.taken().is_empty(), "a good replacement is silent");
    tokio::time::sleep(Duration::from_millis(1100)).await;
    std::fs::write(&path, "garbage").unwrap();
    echoes(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
    echoes(&mut tls(addr, &new, "zone.test").await.unwrap()).await;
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
