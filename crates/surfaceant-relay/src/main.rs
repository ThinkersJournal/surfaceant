// SPDX-License-Identifier: MIT OR Apache-2.0

//! `surfaceant-relay serve | backup | restore`. Secrets are read from files, never from
//! arguments. Limits come from the Worker's variable names as environment variables
//! (`MAX_BODY_BYTES`, `BUFFER_TTL_SECONDS`, `BUFFER_MAX_EVENTS`, `BUFFER_MAX_BYTES`,
//! `RATE_PER_SEC`, `RATE_BURST`, `WINDOW`).

use std::{path::PathBuf, process::ExitCode, time::Duration};

use surfaceant_logic::Limits;
use surfaceant_relay::{Config, backup, serve};

const USAGE: &str = "usage:
  surfaceant-relay serve --registry <db> --buffer <db> --channel-key-file <f> --admin-secret-file <f>
      [--bind <loopback addr:port>] [--backup-dir <dir> --backup-recipient <age1pq1...>]
  surfaceant-relay backup --registry <db> --backup-dir <dir> --backup-recipient <age1pq1...>
  surfaceant-relay restore --from <backup> --identity-file <f> --registry <new db>";

/// How often `serve` backs up when asked to.
const BACKUP_EVERY: Duration = Duration::from_secs(15 * 60);

struct Args(Vec<String>);

impl Args {
    fn opt(&self, name: &str) -> Option<&str> {
        let i = self.0.iter().position(|a| a == name)?;
        self.0.get(i + 1).map(String::as_str)
    }

    fn need(&self, name: &str) -> Result<&str, String> {
        self.opt(name).ok_or_else(|| format!("{name} is required"))
    }

    fn secret(&self, name: &str) -> Result<String, String> {
        let path = self.need(name)?;
        let s = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
        Ok(s.trim().to_string())
    }
}

/// The variable `name`, or `default` when unset. A value that does not parse is an error,
/// never silently the default.
fn var<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match std::env::var(name) {
        Err(_) => Ok(default),
        Ok(v) => v
            .trim()
            .parse()
            .map_err(|_| format!("bad {name} value {v:?}")),
    }
}

fn limits() -> Result<Limits, String> {
    let d = Limits::default();
    Ok(Limits {
        max_body_bytes: var("MAX_BODY_BYTES", d.max_body_bytes)?,
        buffer_ttl_seconds: var("BUFFER_TTL_SECONDS", d.buffer_ttl_seconds)?,
        buffer_max_events: var("BUFFER_MAX_EVENTS", d.buffer_max_events)?,
        buffer_max_bytes: var("BUFFER_MAX_BYTES", d.buffer_max_bytes)?,
        rate_per_sec: var("RATE_PER_SEC", d.rate_per_sec)?,
        rate_burst: var("RATE_BURST", d.rate_burst)?,
        window: var("WINDOW", d.window)?,
    })
}

fn back_up(registry: &str, dir: &str, recipient: &str) -> Result<(), String> {
    let file = backup::backup(
        registry.as_ref(),
        dir.as_ref(),
        recipient,
        backup::now_unix(),
    )?;
    let removed = backup::prune(dir.as_ref())?;
    eprintln!(
        "surfaceant-relay: backup {} ({removed} old removed)",
        file.display()
    );
    Ok(())
}

async fn run(args: Args) -> Result<(), String> {
    match args.0.first().map(String::as_str) {
        Some("serve") => {
            let registry = args.need("--registry")?.to_string();
            let backups = match (args.opt("--backup-dir"), args.opt("--backup-recipient")) {
                (None, None) => None,
                (Some(d), Some(r)) => Some((d.to_string(), r.to_string())),
                _ => return Err("--backup-dir and --backup-recipient go together".into()),
            };
            let running = serve(Config {
                bind: args
                    .opt("--bind")
                    .unwrap_or("127.0.0.1:8787")
                    .parse()
                    .map_err(|e| format!("bad --bind: {e}"))?,
                registry: PathBuf::from(&registry),
                buffer: PathBuf::from(args.need("--buffer")?),
                channel_key: args.secret("--channel-key-file")?,
                admin_secret: args.secret("--admin-secret-file")?,
                limits: limits()?,
            })
            .await?;
            eprintln!("surfaceant-relay: listening on http://{}", running.addr);
            let backup_task = backups.map(|(dir, recipient)| {
                tokio::spawn(async move {
                    let mut every = tokio::time::interval(BACKUP_EVERY);
                    loop {
                        every.tick().await; // the first tick is immediate: a bad setup shows at start
                        if let Err(e) = back_up(&registry, &dir, &recipient) {
                            eprintln!("surfaceant-relay: BACKUP FAILED: {e}");
                        }
                    }
                })
            });
            let _ = tokio::signal::ctrl_c().await;
            running.stop();
            if let Some(t) = backup_task {
                t.abort();
            }
            Ok(())
        }
        Some("backup") => back_up(
            args.need("--registry")?,
            args.need("--backup-dir")?,
            args.need("--backup-recipient")?,
        ),
        Some("restore") => backup::restore(
            args.need("--from")?.as_ref(),
            &args.secret("--identity-file")?,
            args.need("--registry")?.as_ref(),
        ),
        _ => Err("expected serve, backup or restore".into()),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args(std::env::args().skip(1).collect())).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("surfaceant-relay: {e}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}
