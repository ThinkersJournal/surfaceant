// SPDX-License-Identifier: MIT OR Apache-2.0

//! README "A relay with a certificate from your own CA": which PEM inputs `ExtraRoots::from_pem` accepts, that
//! several certificates may share one file, and that the host name is still verified when a root is added.

use std::sync::Arc;
use std::time::Duration;

use surfaceant_client::{Config, Dedup, ExtraRoots, SessionEnd, session_with_roots};
use tokio::net::TcpListener;

#[cfg(feature = "aws-lc-rs")]
fn provider() -> tokio_rustls::rustls::crypto::CryptoProvider {
    tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()
}
#[cfg(all(feature = "ring", not(feature = "aws-lc-rs")))]
#[allow(deprecated)] // `ring` provider: see `ensure_tls_provider` in surfaceant-client
fn provider() -> tokio_rustls::rustls::crypto::CryptoProvider {
    tokio_rustls::rustls::crypto::ring::default_provider()
}

fn cert(name: &str) -> rcgen::CertifiedKey<rcgen::KeyPair> {
    rcgen::generate_simple_self_signed(vec![name.to_string()]).expect("cert")
}

#[test]
fn from_pem_reads_certificate_blocks_skips_others_and_errors_on_none_or_unusable() {
    let ck = cert("127.0.0.1");
    let c = ck.cert.pem();
    let key = ck.signing_key.serialize_pem();
    assert!(
        ExtraRoots::from_pem(format!("{key}\n{c}").as_bytes()).is_ok(),
        "a private-key block beside the certificate is skipped"
    );
    assert!(
        ExtraRoots::from_pem(key.as_bytes()).is_err(),
        "a key and no certificate is an error"
    );
    assert!(
        ExtraRoots::from_pem(b"").is_err(),
        "an empty file is an error"
    );
    let unusable = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    assert!(
        ExtraRoots::from_pem(unusable.as_bytes()).is_err(),
        "a certificate block that is not a root is an error"
    );
}

/// A TLS server presenting `ck`; returns its port and the server-side handshake result.
async fn tls_server(
    ck: &rcgen::CertifiedKey<rcgen::KeyPair>,
) -> (u16, tokio::task::JoinHandle<Result<(), String>>) {
    let key = tokio_rustls::rustls::pki_types::PrivateKeyDer::Pkcs8(
        ck.signing_key.serialize_der().into(),
    );
    let cfg = tokio_rustls::rustls::ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(vec![ck.cert.der().clone()], key)
        .expect("server config");
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let h = tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        acceptor
            .accept(s)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    (port, h)
}

async fn connect(host: &str, port: u16, roots: &ExtraRoots) -> SessionEnd {
    let cfg = Config {
        relay: format!("wss://{host}:{port}"),
        channel_id: "c".into(),
        token: "t".into(),
        target: "http://127.0.0.1:1".into(),
    };
    let (mut seen, mut last) = (Dedup::new(8), 0);
    tokio::time::timeout(
        Duration::from_secs(20),
        session_with_roots(&cfg, roots, &mut seen, &mut last, &|_, _| {}),
    )
    .await
    .expect("session returns")
}

#[tokio::test]
async fn several_certificates_in_one_file_all_count() {
    let (a, b) = (cert("127.0.0.1"), cert("127.0.0.1"));
    let pem = format!("{}\n{}", a.cert.pem(), b.cert.pem());
    let roots = ExtraRoots::from_pem(pem.as_bytes()).expect("roots");
    let _ = provider().install_default();
    let (port, server) = tls_server(&b).await; // the SECOND certificate in the file
    let _ = connect("127.0.0.1", port, &roots).await;
    assert!(
        server.await.unwrap().is_ok(),
        "a certificate that is not first in the file is trusted too"
    );
}

#[tokio::test]
async fn the_host_name_is_still_verified_when_a_root_is_added() {
    let ck = cert("127.0.0.1"); // valid for the address only
    let roots = ExtraRoots::from_pem(ck.cert.pem().as_bytes()).expect("roots");
    let _ = provider().install_default();
    let (port, server) = tls_server(&ck).await;
    let end = connect("localhost", port, &roots).await; // trusted certificate, wrong name
    let SessionEnd::Retry(err) = &end else {
        panic!("expected a refusal, got {end:?}")
    };
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("notvalidforname") || msg.contains("not valid for"),
        "{err}"
    );
    assert!(
        server.await.unwrap().is_err(),
        "the client aborted the handshake"
    );
}
