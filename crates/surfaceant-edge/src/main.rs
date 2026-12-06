//! `surfaceant-edge` has two modes, both UDP and TCP until interrupted:
//!
//! * zone file (slice 1): `--origin <zone.> --zone-file <path> [--bind <addr:port>]`
//! * registry (slice 2): `--origin <zone.> --registry <registry.db> --edge-a <ip[,ip]>
//!   [--edge-aaaa <ip[,ip]>] [--ns <host[,host]>] [--caa <issuer[,issuer]>] [--bind <addr:port>]
//!   [--rate <queries/sec/source>] [--burst <n>] [--reload-secs <n>]`
//!
//! Registry mode answers from `registry.db` per query (`docs/DESIGN-VPS-EDGE.md` 1.1) and
//! reloads it every `--reload-secs` (default 5), keeping the last good copy on a failed reload.
//!
//! With `--acme-directory` (registry mode) it also obtains the apex and wildcard certificate
//! by DNS-01, stores it at `--acme-cert` and renews it. Tested against Pebble only.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use surfaceant_edge::{
    acme::{Issue, issue},
    alert::Stderr,
    certstore::{KeyAccess, renew_once},
    rate::Limit,
    service::{RegistryConfig, SnapshotIngest, serve_registry},
};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn list<T: std::str::FromStr>(args: &[String], name: &str) -> Result<Vec<T>, String> {
    match arg(args, name) {
        None => Ok(vec![]),
        Some(v) => v
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| format!("bad {name} value {s:?}")))
            .collect(),
    }
}

fn num<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> Result<T, String> {
    match arg(args, name) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("bad {name} value {v:?}")),
    }
}

fn parse_pubkey(hex: &str) -> Result<ed25519_dalek::VerifyingKey, String> {
    let b: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect::<Option<_>>()
        .ok_or("--snapshot-pubkey must be hex")?;
    let arr: [u8; 32] = b
        .try_into()
        .map_err(|_| "--snapshot-pubkey must be 32 bytes (64 hex)")?;
    ed25519_dalek::VerifyingKey::from_bytes(&arr).map_err(|e| format!("bad --snapshot-pubkey: {e}"))
}

const USAGE: &str = "usage: surfaceant-edge --origin <zone.> (--zone-file <path> | --registry <db> --edge-a <ip,..> [--edge-aaaa <ip,..>] [--ns <host,..>] [--caa <issuer,..>] [--rate <q/s>] [--burst <n>] [--reload-secs <n>] [--snapshot-inbox <file> --snapshot-pubkey <hex> [--snapshot-pull <addr:port>]]) [--bind <addr:port>] [--snapshot-serve <addr:port> --snapshot-file <path>] [--acme-directory <https url> --acme-account <file> --acme-cert <file> --acme-ns <addr:port,..> [--acme-ca-root <pem>] [--acme-wait-secs <n>] [--acme-cert-group-read]]";

fn registry_config(args: &[String], origin: &str, db: String) -> Result<RegistryConfig, String> {
    let edge_a = list(args, "--edge-a")?;
    if edge_a.is_empty() {
        return Err("--edge-a is required in registry mode".into());
    }
    let rate: f64 = num(args, "--rate", 20.0)?;
    let burst: f64 = num(args, "--burst", 40.0)?;
    Ok(RegistryConfig {
        origin: origin.to_owned(),
        db: PathBuf::from(db),
        bind: num(args, "--bind", "127.0.0.1:5353".parse().unwrap())?,
        edge_a,
        edge_aaaa: list(args, "--edge-aaaa")?,
        ns: list(args, "--ns")?,
        caa: {
            let c: Vec<String> = list(args, "--caa")?;
            if c.is_empty() {
                vec!["letsencrypt.org".into()]
            } else {
                c
            }
        },
        ttl: num(args, "--ttl", 300)?,
        limit: (rate > 0.0).then_some(Limit {
            burst,
            per_sec: rate,
        }),
        reload: Duration::from_secs(num(args, "--reload-secs", 5)?),
        snapshot: match (
            arg(args, "--snapshot-inbox"),
            arg(args, "--snapshot-pubkey"),
        ) {
            (None, None) => None,
            (Some(inbox), Some(hex)) => Some(SnapshotIngest {
                inbox: PathBuf::from(inbox),
                key: parse_pubkey(&hex)?,
                pull: arg(args, "--snapshot-pull")
                    .map(|a| a.parse().map_err(|e| format!("bad --snapshot-pull: {e}")))
                    .transpose()?,
            }),
            _ => return Err("--snapshot-inbox and --snapshot-pubkey go together".into()),
        },
    })
}

/// `--acme-directory` turns on certificate issue and renewal (registry mode, box A).
fn acme_config(
    args: &[String],
    origin: &str,
    db: &Path,
) -> Result<Option<(Issue, PathBuf)>, String> {
    let Some(directory) = arg(args, "--acme-directory") else {
        return Ok(None);
    };
    let need = |n: &str| arg(args, n).ok_or(format!("{n} is required with --acme-directory"));
    let apex = origin.trim_end_matches('.').to_ascii_lowercase();
    let cert = PathBuf::from(need("--acme-cert")?);
    let issue = Issue {
        directory,
        ca_root: arg(args, "--acme-ca-root").map(PathBuf::from),
        account_file: PathBuf::from(need("--acme-account")?),
        names: vec![apex.clone(), format!("*.{apex}")],
        db: db.to_owned(),
        nameservers: list(args, "--acme-ns")?,
        propagation_timeout: Duration::from_secs(num(args, "--acme-wait-secs", 120)?),
    };
    if issue.nameservers.is_empty() {
        return Err("--acme-ns (every authoritative server, addr:port) is required".into());
    }
    Ok(Some((issue, cert)))
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(origin) = arg(&args, "--origin") else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let _carrier = match (
        arg(&args, "--snapshot-serve"),
        arg(&args, "--snapshot-file"),
    ) {
        (None, None) => None,
        (Some(a), Some(f)) => {
            let addr: SocketAddr = match a.parse() {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("bad --snapshot-serve: {e}");
                    return ExitCode::from(2);
                }
            };
            match surfaceant_edge::carrier::serve(addr, PathBuf::from(f)).await {
                Ok((bound, task)) => {
                    eprintln!("surfaceant-edge: snapshot carrier on tcp {bound}");
                    Some(task)
                }
                Err(e) => {
                    eprintln!("surfaceant-edge: snapshot carrier: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        _ => {
            eprintln!("--snapshot-serve and --snapshot-file go together");
            return ExitCode::from(2);
        }
    };
    if let Some(db) = arg(&args, "--registry") {
        let cfg = match registry_config(&args, &origin, db) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("surfaceant-edge: {e}\n{USAGE}");
                return ExitCode::from(2);
            }
        };
        let acme = match acme_config(&args, &origin, &cfg.db) {
            Ok(a) => a,
            Err(e) => {
                eprintln!(
                    "surfaceant-edge: {e}
{USAGE}"
                );
                return ExitCode::from(2);
            }
        };
        let mut run = match serve_registry(cfg).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("surfaceant-edge: {e}");
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "surfaceant-edge: serving {origin} from the registry on udp {} and tcp {}",
            run.edge.udp, run.edge.tcp
        );
        let access = if args.iter().any(|a| a == "--acme-cert-group-read") {
            KeyAccess::OwnerAndGroup
        } else {
            KeyAccess::Owner
        };
        let renewal = acme.map(|(issue_cfg, cert)| {
            tokio::spawn(async move {
                loop {
                    let now = std::time::UNIX_EPOCH
                        .elapsed()
                        .map_or(i64::MAX, |d| d.as_secs() as i64);
                    let wait = renew_once(&cert, now, access, &Stderr, || issue(&issue_cfg)).await;
                    tokio::time::sleep(wait).await;
                }
            })
        });
        let _ = tokio::signal::ctrl_c().await;
        if let Some(r) = renewal {
            r.abort();
        }
        run.reloader.abort();
        let _ = run.edge.server.shutdown_gracefully().await;
        return ExitCode::SUCCESS;
    }
    let Some(zone) = arg(&args, "--zone-file") else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let bind: SocketAddr = match arg(&args, "--bind")
        .unwrap_or_else(|| "127.0.0.1:5353".into())
        .parse()
    {
        Ok(b) => b,
        Err(e) => {
            eprintln!("bad --bind: {e}");
            return ExitCode::from(2);
        }
    };
    let mut edge = match surfaceant_edge::serve(&origin, &PathBuf::from(zone), bind).await {
        Ok(e) => e,
        Err(e) => {
            eprintln!("surfaceant-edge: {e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "surfaceant-edge: serving {origin} on udp {} and tcp {}",
        edge.udp, edge.tcp
    );
    let _ = tokio::signal::ctrl_c().await;
    let _ = edge.server.shutdown_gracefully().await;
    ExitCode::SUCCESS
}
