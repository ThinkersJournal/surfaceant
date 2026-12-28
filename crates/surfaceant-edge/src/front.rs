//! Slice 4: the TLS front (`docs/DESIGN-VPS-EDGE.md` 3.3, 3.6, 3.7 option B). It reads the
//! ClientHello, terminates TLS with our certificate for the apex and one-label names, and
//! forwards HTTP/1.1 requests (and WebSocket upgrades) to the relay on loopback, with a
//! per-source request limit, idle and stalled-write limits and no `/admin` unless asked. No cookie
//! leaves with a `Domain` attribute (8.1). Everything else is closed without a reply: not TLS,
//! no SNI, another zone, or a deeper name (passthrough waits for the stream tunnel, slice 7).

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use http_body_util::{Either, Empty};
use hyper::{
    Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{HeaderValue, SET_COOKIE},
    server::conn::http1 as server,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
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
    watched::{Activity, Watched},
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
    /// Requests per source across all its connections; over it gets 429. `None` = unlimited.
    pub request_rate: Option<Limit>,
    /// Longest wait for the next request's headers, on a new or a kept-alive connection.
    pub idle_timeout: Duration,
    /// Longest time to send a request and get the response headers back (a slow upload ends
    /// here).
    pub request_timeout: Duration,
    /// Longest a write to the client may wait without it taking a byte.
    pub write_stall_timeout: Duration,
    /// An upgraded (WebSocket) connection with no bytes either way for this long is closed.
    /// Keep it above the relay's own limit (90 s) and the client's ping (25 s).
    pub upgraded_idle_timeout: Duration,
    /// Forward `/admin` paths. Off: they are answered 404 and never reach the relay.
    pub allow_admin: bool,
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

#[allow(deprecated)] // `ring` provider: see `ensure_tls_provider` in surfaceant-client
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
    let requests = Arc::new(cfg.request_rate.map(|l| RateLimiter::new(l, 100_000)));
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
            let forward = Forward {
                cfg: cfg.clone(),
                requests: requests.clone(),
                source: src,
                started,
                slot: Arc::new(slot),
            };
            let certs = certs.clone();
            tokio::spawn(connection(stream, forward, certs));
        }
    });
    Ok((bound, task))
}

/// What every request on one connection needs.
#[derive(Clone)]
struct Forward {
    cfg: Arc<FrontConfig>,
    requests: Arc<Option<RateLimiter>>,
    source: IpAddr,
    started: std::time::Instant,
    /// Held by the connection and by an upgraded stream, so both count against the caps.
    slot: Arc<Slot>,
}

type Body = Either<Incoming, Empty<Bytes>>;

fn refuse(status: StatusCode) -> Response<Body> {
    let mut r = Response::new(Either::Right(Empty::new()));
    *r.status_mut() = status;
    r
}

/// The relay's admin routes, however many slashes lead the path.
fn is_admin(path: &str) -> bool {
    path.trim_start_matches('/').split('/').next() == Some("admin")
}

/// A `Set-Cookie` value without its `Domain` attribute, so the cookie is host-only
/// (`docs/DESIGN-VPS-EDGE.md` 8.1). The first part is the cookie itself and always stays.
fn host_only(cookie: &HeaderValue) -> HeaderValue {
    let kept: Vec<&[u8]> = cookie
        .as_bytes()
        .split(|&b| b == b';')
        .enumerate()
        .filter(|(i, part)| {
            let name = part.split(|&b| b == b'=').next().unwrap_or_default();
            *i == 0 || !name.trim_ascii().eq_ignore_ascii_case(b"domain")
        })
        .map(|(_, part)| part)
        .collect();
    HeaderValue::from_bytes(&kept.join(&b';')).expect("parts of a valid header value")
}

impl Forward {
    async fn request(self, mut req: Request<Incoming>, activity: Activity) -> Response<Body> {
        if self
            .requests
            .as_ref()
            .as_ref()
            .is_some_and(|l| !l.allow(self.source, self.started.elapsed()))
        {
            return refuse(StatusCode::TOO_MANY_REQUESTS);
        }
        if !self.cfg.allow_admin && is_admin(req.uri().path()) {
            return refuse(StatusCode::NOT_FOUND);
        }
        let client_upgrade = hyper::upgrade::on(&mut req);
        let send = async {
            let relay = TcpStream::connect(self.cfg.upstream).await.ok()?;
            let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(relay))
                .await
                .ok()?;
            tokio::spawn(conn.with_upgrades());
            sender.send_request(req).await.ok()
        };
        let mut response = match tokio::time::timeout(self.cfg.request_timeout, send).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                eprintln!("surfaceant-front: relay request failed");
                return refuse(StatusCode::BAD_GATEWAY);
            }
            Err(_) => return refuse(StatusCode::GATEWAY_TIMEOUT),
        };
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            let relay_upgrade = hyper::upgrade::on(&mut response);
            let slot = self.slot.clone();
            let idle = self.cfg.upgraded_idle_timeout;
            tokio::spawn(async move {
                let _slot = slot;
                if let (Ok(c), Ok(r)) = tokio::join!(client_upgrade, relay_upgrade) {
                    let (mut c, mut r) = (TokioIo::new(c), TokioIo::new(r));
                    // Either side ending, or nothing moving, drops both.
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut c, &mut r) => {}
                        _ = activity.idle(idle) => {}
                    }
                }
            });
        }
        for (name, value) in response.headers_mut() {
            if name == SET_COOKIE {
                *value = host_only(value);
            }
        }
        response.map(Either::Left)
    }
}

async fn connection(stream: TcpStream, forward: Forward, certs: Arc<Certs>) {
    let cfg = forward.cfg.clone();
    let handshake = async {
        // Anything that does not begin like a TLS handshake record gets no bytes at all.
        let mut first = [0u8; 1];
        if stream.peek(&mut first).await.ok()? != 1 || first[0] != 0x16 {
            return None;
        }
        let stream = Watched::new(stream, cfg.write_stall_timeout);
        let activity = stream.activity();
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
        Some((start.into_stream(certs.get()).await.ok()?, activity))
    };
    let Ok(Some((tls, activity))) = tokio::time::timeout(cfg.handshake_timeout, handshake).await
    else {
        return;
    };
    let service = service_fn(move |req| {
        let (forward, activity) = (forward.clone(), activity.clone());
        async move { Ok::<_, std::convert::Infallible>(forward.request(req, activity).await) }
    });
    // An error here is the client's (bad request, timeout, reset): nothing to report.
    let _ = server::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(cfg.idle_timeout)
        .serve_connection(TokioIo::new(tls), service)
        .with_upgrades()
        .await;
}

#[cfg(test)]
mod tests {
    use super::{HeaderValue, host_only, is_admin, ours};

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

    #[test]
    fn a_cookie_loses_only_its_domain() {
        for (sent, out) in [
            ("a=b; Domain=zone.test; Path=/", "a=b; Path=/"),
            ("a=b; domain = .zone.test; Secure", "a=b; Secure"),
            ("a=b; DOMAIN=alice.zone.test", "a=b"),
            ("a=b;\tDomain\t=zone.test;Domain;HttpOnly", "a=b;HttpOnly"),
            ("a=b; Path=/; Max-Age=1", "a=b; Path=/; Max-Age=1"),
            // A cookie that is merely named "domain" is not an attribute.
            ("domain=b; Path=/", "domain=b; Path=/"),
            ("a=b; NotDomain=x", "a=b; NotDomain=x"),
        ] {
            assert_eq!(host_only(&HeaderValue::from_static(sent)), out, "{sent}");
        }
    }

    #[test]
    fn admin_paths_are_recognised() {
        for yes in ["/admin", "/admin/usage", "//admin/x"] {
            assert!(is_admin(yes), "{yes}");
        }
        for no in ["/", "/administrator", "/hooks/admin", "/connect"] {
            assert!(!is_admin(no), "{no}");
        }
    }
}
