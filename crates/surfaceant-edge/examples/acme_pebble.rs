//! Issue our apex + wildcard certificate from Pebble through our own DNS server and
//! registry. Fails (non-zero) on any problem, including missing environment.
//!
//! `PEBBLE_ROOT` = the PEM that signs Pebble's HTTPS. Start Pebble with its `-dnsserver`
//! pointing at `DNS_BIND` (default `0.0.0.0:15353`) as seen from Pebble.

use std::{path::PathBuf, time::Duration};

use surfaceant_edge::{
    acme::{Issue, issue},
    certstore::{KeyAccess, needs_renewal, store},
    service::{RegistryConfig, serve_registry},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::var("PEBBLE_ROOT")?);
    let directory =
        std::env::var("PEBBLE_DIRECTORY").unwrap_or_else(|_| "https://localhost:14000/dir".into());
    let bind: std::net::SocketAddr = std::env::var("DNS_BIND")
        .unwrap_or_else(|_| "0.0.0.0:15353".into())
        .parse()?;
    let dir = std::env::temp_dir().join(format!("sa-acme-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let db = dir.join("registry.db");
    surfaceant_edge::registry::open(&db)?;

    let _run = serve_registry(RegistryConfig {
        origin: "fixture.test".into(),
        db: db.clone(),
        bind,
        edge_a: vec!["192.0.2.10".parse()?],
        edge_aaaa: vec![],
        ns: vec![],
        caa: vec!["pebble.letsencrypt.org".into()],
        ttl: 1,
        limit: None,
        reload: Duration::from_secs(1),
        snapshot: None,
    })
    .await?;

    let cfg = Issue {
        directory,
        ca_root: Some(root),
        account_file: dir.join("account.json"),
        names: vec!["fixture.test".into(), "*.fixture.test".into()],
        db: db.clone(),
        nameservers: vec![format!("127.0.0.1:{}", bind.port()).parse()?],
        propagation_timeout: Duration::from_secs(30),
    };
    // Twice: the second run reuses the stored account.
    for round in 1..=2 {
        let got = issue(&cfg).await?;
        assert!(got.chain_pem.contains("BEGIN CERTIFICATE"));
        assert!(got.key_pem.contains("PRIVATE KEY"));
        let cert = dir.join("wildcard.pem");
        store(&cert, &got, KeyAccess::Owner)?;
        let now = std::time::UNIX_EPOCH.elapsed()?.as_secs() as i64;
        assert!(!needs_renewal(&cert, now), "a fresh certificate is kept");
        let left: i64 = surfaceant_edge::registry::open(&db)?.query_row(
            "SELECT COUNT(*) FROM acme",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(left, 0, "challenge rows are removed");
        println!("ok   round {round}: certificate issued, no challenge rows left");
    }
    std::fs::remove_dir_all(&dir)?;
    println!("acme e2e ok");
    Ok(())
}
