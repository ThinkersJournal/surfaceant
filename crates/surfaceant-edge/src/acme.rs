//! Slice 4: our own certificate by DNS-01 (`docs/DESIGN-VPS-EDGE.md` 3.1). We are the
//! authoritative server, so the challenge TXT goes straight into `registry.db`. Every
//! nameserver given must answer with it before the CA is told, and the rows are removed
//! afterwards whether or not issuance succeeded. Tested against Pebble only
//! (`examples/acme_pebble.rs`); it has never spoken to a public CA.

use std::{
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use hickory_proto::{
    op::{Message, Query},
    rr::{Name, RData, RecordType},
};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, OrderStatus, RetryPolicy,
};
use rusqlite::params;
use tokio::{net::UdpSocket, time::Instant};

/// How long a challenge row stays servable if nothing removes it.
const CHALLENGE_TTL_SECS: i64 = 600;

pub struct Issue {
    /// ACME directory URL. Must be `https://`.
    pub directory: String,
    /// Extra trust root for the CA's own HTTPS (a test CA); `None` = the system's roots.
    pub ca_root: Option<PathBuf>,
    /// Account credentials: read if present, otherwise created and written (owner-only).
    pub account_file: PathBuf,
    /// Names on the certificate, e.g. `zone` and `*.zone`.
    pub names: Vec<String>,
    pub db: PathBuf,
    /// Every authoritative server (A and B); each must serve the TXT before the CA is told.
    pub nameservers: Vec<SocketAddr>,
    pub propagation_timeout: Duration,
}

pub struct Issued {
    pub chain_pem: String,
    pub key_pem: String,
}

pub async fn issue(cfg: &Issue) -> Result<Issued, String> {
    if !cfg.directory.starts_with("https://") {
        return Err("the ACME directory must be https://".into());
    }
    if cfg.nameservers.is_empty() {
        return Err("at least one nameserver to check is required".into());
    }
    // The database is opened per use: a connection must not be held across an await.
    let open = || crate::registry::open(&cfg.db).map_err(|e| format!("registry open: {e}"));
    drop(open()?);
    let account = account(cfg).await?;
    let mut written = Vec::new();
    let result = order(cfg, &account, &mut written).await;
    let conn = open()?;
    for (name, value) in &written {
        if let Err(e) = conn.execute(
            "DELETE FROM acme WHERE name = ?1 AND value = ?2",
            params![name, value],
        ) {
            eprintln!("surfaceant-edge: challenge row left to expire: {e}");
        }
    }
    result
}

async fn account(cfg: &Issue) -> Result<Account, String> {
    let builder = match &cfg.ca_root {
        Some(p) => Account::builder_with_root(p),
        None => Account::builder(),
    }
    .map_err(|e| format!("acme client: {e}"))?;
    match std::fs::read(&cfg.account_file) {
        Ok(bytes) => {
            let creds: AccountCredentials =
                serde_json::from_slice(&bytes).map_err(|e| format!("account file: {e}"))?;
            builder
                .from_credentials(creds)
                .await
                .map_err(|e| format!("acme account: {e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (account, creds) = builder
                .create(
                    &NewAccount {
                        contact: &[],
                        terms_of_service_agreed: true,
                        only_return_existing: false,
                    },
                    cfg.directory.clone(),
                    None,
                )
                .await
                .map_err(|e| format!("acme account: {e}"))?;
            let json = serde_json::to_vec(&creds).map_err(|e| e.to_string())?;
            write_private(&cfg.account_file, &json).map_err(|e| format!("account file: {e}"))?;
            Ok(account)
        }
        Err(e) => Err(format!("account file: {e}")),
    }
}

/// Create a new file readable by its owner only (Unix mode; on Windows the directory's ACL
/// applies). Never overwrites.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

async fn order(
    cfg: &Issue,
    account: &Account,
    written: &mut Vec<(String, String)>,
) -> Result<Issued, String> {
    let err = |e: instant_acme::Error| format!("acme: {e}");
    let ids: Vec<Identifier> = cfg.names.iter().cloned().map(Identifier::Dns).collect();
    let mut order = account.new_order(&NewOrder::new(&ids)).await.map_err(err)?;

    // First pass: publish every TXT (the apex and the wildcard share one name).
    let mut authz = order.authorizations();
    while let Some(a) = authz.next().await {
        let mut a = a.map_err(err)?;
        if a.status == AuthorizationStatus::Valid {
            continue;
        }
        let challenge = a
            .challenge(ChallengeType::Dns01)
            .ok_or("the CA offered no dns-01 challenge")?;
        let name = challenge_name(&challenge.identifier().to_string());
        let value = challenge.key_authorization().dns_value();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs() as i64;
        crate::registry::open(&cfg.db)
            .map_err(|e| format!("registry open: {e}"))?
            .execute(
                "INSERT OR REPLACE INTO acme VALUES (?1, ?2, ?3)",
                params![name, value, now + CHALLENGE_TTL_SECS],
            )
            .map_err(|e| format!("challenge write: {e}"))?;
        written.push((name, value));
    }

    wait_for(&cfg.nameservers, written, cfg.propagation_timeout).await?;

    // Second pass: only now tell the CA.
    let mut authz = order.authorizations();
    while let Some(a) = authz.next().await {
        let mut a = a.map_err(err)?;
        if a.status != AuthorizationStatus::Pending {
            continue;
        }
        let mut challenge = a
            .challenge(ChallengeType::Dns01)
            .ok_or("the CA offered no dns-01 challenge")?;
        challenge.set_ready().await.map_err(err)?;
    }

    let status = order
        .poll_ready(&RetryPolicy::default())
        .await
        .map_err(err)?;
    if status != OrderStatus::Ready {
        return Err(format!("acme: order ended {status:?}"));
    }
    let key_pem = order.finalize().await.map_err(err)?;
    let chain_pem = order
        .poll_certificate(&RetryPolicy::default())
        .await
        .map_err(err)?;
    Ok(Issued { chain_pem, key_pem })
}

/// `*.zone` and `zone` are both proved at `_acme-challenge.zone`.
fn challenge_name(identifier: &str) -> String {
    let base = identifier.trim_start_matches("*.").trim_end_matches('.');
    format!("_acme-challenge.{}", base.to_ascii_lowercase())
}

async fn wait_for(
    servers: &[SocketAddr],
    records: &[(String, String)],
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    for server in servers {
        for (name, value) in records {
            while !serves_txt(*server, name, value).await {
                if Instant::now() >= deadline {
                    return Err(format!("{server} does not serve the challenge for {name}"));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
    Ok(())
}

/// One UDP query: does `server` answer TXT `name` with `value`? Any failure is "no".
async fn serves_txt(server: SocketAddr, name: &str, value: &str) -> bool {
    async fn ask(server: SocketAddr, name: &str) -> Option<Message> {
        let mut q = Message::query();
        q.metadata.recursion_desired = false;
        q.add_query(Query::query(Name::from_ascii(name).ok()?, RecordType::TXT));
        let local: SocketAddr = if server.is_ipv4() {
            "0.0.0.0:0".parse().ok()?
        } else {
            "[::]:0".parse().ok()?
        };
        let s = UdpSocket::bind(local).await.ok()?;
        s.connect(server).await.ok()?;
        s.send(&q.to_vec().ok()?).await.ok()?;
        let mut buf = vec![0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(2), s.recv(&mut buf))
            .await
            .ok()?
            .ok()?;
        let reply = Message::from_vec(&buf[..n]).ok()?;
        (reply.metadata.id == q.metadata.id).then_some(reply)
    }
    ask(server, name).await.is_some_and(|reply| {
        reply.answers.iter().any(|r| match &r.data {
            RData::TXT(t) => t.txt_data.concat() == value.as_bytes(),
            _ => false,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_and_apex_share_the_challenge_name() {
        assert_eq!(challenge_name("*.Zone.test"), "_acme-challenge.zone.test");
        assert_eq!(challenge_name("zone.test."), "_acme-challenge.zone.test");
    }

    #[tokio::test]
    async fn refuses_a_plain_http_directory_before_touching_anything() {
        let cfg = Issue {
            directory: "http://127.0.0.1:1/dir".into(),
            ca_root: None,
            account_file: "never-written".into(),
            names: vec!["zone.test".into()],
            db: "never-opened".into(),
            nameservers: vec!["127.0.0.1:1".parse().unwrap()],
            propagation_timeout: Duration::from_secs(1),
        };
        assert!(issue(&cfg).await.err().unwrap().contains("https"));
        assert!(!cfg.db.exists() && !cfg.account_file.exists());
    }

    #[tokio::test]
    async fn a_silent_nameserver_times_out_instead_of_telling_the_ca() {
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let e = wait_for(
            &[silent.local_addr().unwrap()],
            &[("_acme-challenge.zone.test".into(), "v".into())],
            Duration::from_millis(10),
        )
        .await
        .unwrap_err();
        assert!(e.contains("does not serve"), "{e}");
    }
}
