//! Slice 4: the TLS front (`docs/DESIGN-VPS-EDGE.md` 3.3, 3.6, 3.7 option B). It reads the
//! ClientHello, terminates TLS with our certificate for the apex and one-label names, and
//! copies bytes to the relay on loopback. Everything else is closed without a reply: not TLS,
//! no SNI, another zone, or a deeper name (passthrough waits for the stream tunnel, slice 7).

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use tokio_rustls::{
    LazyConfigAcceptor,
    rustls::{
        ServerConfig,
        crypto::ring,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        server::Acceptor,
    },
};

use crate::{
    alert::Alerts,
    rate::{Limit, RateLimiter},
};

#[derive(Clone)]
pub struct FrontConfig {
    pub bind: SocketAddr,
    /// Zone apex, no trailing dot.
    pub apex: String,
    /// The key and chain in one file, as `certstore` writes it. Re-read when it changes.
    pub cert: PathBuf,
    /// The relay. Must be loopback: what is sent there is not encrypted.
    pub upstream: SocketAddr,
    /// From accept to a finished handshake.
    pub handshake_timeout: Duration,
    /// Open connections, in total and per source (IPv6 by /64).
    pub max_connections: usize,
    pub max_per_source: usize,
    /// New connections per source; `None` = unlimited.
    pub rate: Option<Limit>,
    /// Told when a replaced certificate file is unusable.
    pub alerts: Alerts,
}

/// True for the apex and for exactly one label below it.
fn ours(sni: &str, apex: &str) -> bool {
    let name = sni.trim_end_matches('.').to_ascii_lowercase();
    let apex = apex.trim_end_matches('.').to_ascii_lowercase();
    name == apex
        || name
            .strip_suffix(&apex)
            .and_then(|rest| rest.strip_suffix('.'))
            .is_some_and(|label| !label.is_empty() && !label.contains('.'))
}

fn load(path: &PathBuf) -> Result<Arc<ServerConfig>, String> {
    let pem = std::fs::read(path).map_err(|e| format!("certificate file: {e}"))?;
    let chain: Vec<CertificateDer> = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("certificate: {e}"))?;
    let key = PrivateKeyDer::from_pem_slice(&pem).map_err(|e| format!("private key: {e}"))?;
    let cfg = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|e| format!("certificate and key: {e}"))?;
    Ok(Arc::new(cfg))
}

/// The configuration for the file as it is now; a bad replacement keeps the last good one.
struct Certs {
    path: PathBuf,
    alerts: Alerts,
    current: Mutex<(Option<SystemTime>, Arc<ServerConfig>)>,
}

impl Certs {
    fn open(path: PathBuf, alerts: Alerts) -> Result<Self, String> {
        let seen = modified(&path);
        let cfg = load(&path)?;
        Ok(Self {
            path,
            alerts,
            current: Mutex::new((seen, cfg)),
        })
    }

    fn get(&self) -> Arc<ServerConfig> {
        let mut c = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let seen = modified(&self.path);
        if seen != c.0 {
            c.0 = seen;
            match load(&self.path) {
                Ok(cfg) => c.1 = cfg,
                Err(e) => self.alerts.alert(
                    "surfaceant-front",
                    &format!("keeping the old certificate: {e}"),
                ),
            }
        }
        c.1.clone()
    }
}

fn modified(path: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn source(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => {
            let mut o = v6.octets();
            o[8..].fill(0);
            IpAddr::V6(o.into())
        }
        v4 => v4,
    }
}

#[derive(Default)]
struct Open {
    total: usize,
    by_source: HashMap<IpAddr, usize>,
}

/// One counted connection; uncounted when dropped.
struct Slot {
    open: Arc<Mutex<Open>>,
    source: IpAddr,
}

impl Slot {
    fn take(open: &Arc<Mutex<Open>>, source: IpAddr, cfg: &FrontConfig) -> Option<Self> {
        let mut o = open.lock().unwrap_or_else(|e| e.into_inner());
        let mine = o.by_source.get(&source).copied().unwrap_or(0);
        if o.total >= cfg.max_connections || mine >= cfg.max_per_source {
            return None;
        }
        o.total += 1;
        o.by_source.insert(source, mine + 1);
        Some(Self {
            open: open.clone(),
            source,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut o = self.open.lock().unwrap_or_else(|e| e.into_inner());
        o.total -= 1;
        if let Some(n) = o.by_source.get_mut(&self.source) {
            *n -= 1;
            if *n == 0 {
                o.by_source.remove(&self.source);
            }
        }
    }
}

/// Bind and serve until the returned task is aborted.
pub async fn serve(cfg: FrontConfig) -> Result<(SocketAddr, JoinHandle<()>), String> {
    if !cfg.upstream.ip().is_loopback() {
        return Err(format!(
            "refusing upstream {}: it is sent unencrypted and must be loopback",
            cfg.upstream
        ));
    }
    let certs = Arc::new(Certs::open(cfg.cert.clone(), cfg.alerts.clone())?);
    let listener = TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    let cfg = Arc::new(cfg);
    let open = Arc::new(Mutex::new(Open::default()));
    let limiter = cfg.rate.map(|l| RateLimiter::new(l, 100_000));
    let started = std::time::Instant::now();
    let task = tokio::spawn(async move {
        loop {
            let (stream, peer) = match listener.accept().await {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("surfaceant-front: accept: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let src = source(peer.ip());
            if limiter
                .as_ref()
                .is_some_and(|l| !l.allow(src, started.elapsed()))
            {
                continue;
            }
            let Some(slot) = Slot::take(&open, src, &cfg) else {
                continue;
            };
            let (cfg, certs) = (cfg.clone(), certs.clone());
            tokio::spawn(async move {
                let _slot = slot;
                connection(stream, &cfg, &certs).await;
            });
        }
    });
    Ok((bound, task))
}

async fn connection(stream: TcpStream, cfg: &FrontConfig, certs: &Certs) {
    let handshake = async {
        // Anything that does not begin like a TLS handshake record gets no bytes at all.
        let mut first = [0u8; 1];
        if stream.peek(&mut first).await.ok()? != 1 || first[0] != 0x16 {
            return None;
        }
        let start = LazyConfigAcceptor::new(Acceptor::default(), stream)
            .await
            .ok()?;
        if !start
            .client_hello()
            .server_name()
            .is_some_and(|n| ours(n, &cfg.apex))
        {
            return None;
        }
        start.into_stream(certs.get()).await.ok()
    };
    let Ok(Some(mut tls)) = tokio::time::timeout(cfg.handshake_timeout, handshake).await else {
        return;
    };
    let mut relay = match TcpStream::connect(cfg.upstream).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("surfaceant-front: relay unreachable: {e}");
            let _ = tls.shutdown().await;
            return;
        }
    };
    let _ = tokio::io::copy_bidirectional(&mut tls, &mut relay).await;
}

#[cfg(test)]
mod tests {
    use super::ours;

    #[test]
    fn only_the_apex_and_one_label_are_ours() {
        for yes in ["zone.test", "hooks.Zone.test", "alice.zone.test."] {
            assert!(ours(yes, "zone.test"), "{yes}");
        }
        for no in [
            "mail.alice.zone.test",
            "evilzone.test",
            ".zone.test",
            "zone.test.evil.example",
            "other.example",
        ] {
            assert!(!ours(no, "zone.test"), "{no}");
        }
    }
}
