// SPDX-License-Identifier: MIT OR Apache-2.0

//! The relay as our own server (`docs/DESIGN-VPS-EDGE.md` section 2): the Cloudflare Worker's
//! routes, status codes and limits over `registry.db` (durable) and `buffer.db` (disposable).
//!
//! It speaks plain HTTP and therefore **binds loopback only**: TLS is the edge's job (slice 4),
//! and nothing unencrypted may listen on a network (section 3.6).
//!
//! Where the Worker has one Durable Object per channel, this has one lock per channel
//! (`Slot`) holding the rate limiter and the live socket's outbox; holding it serialises that
//! channel's writes and sends as the object did.

pub mod backup;
pub mod buffer;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use rusqlite::{Connection, OptionalExtension, params};
use surfaceant_logic::{self as logic, Limits, TokenBucket};
use surfaceant_proto::{Frame, PROTOCOL_VERSION};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use buffer::{Buffer, NewEvent};

/// Longest a sender may take to deliver a request body.
const BODY_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest one WebSocket send may take before the client is dropped.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// A socket that sends nothing for this long is dead (the client pings every 25 s).
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Largest frame accepted from a client; clients only send `hello`, `ack`, `ping`, `pong`.
const MAX_CLIENT_FRAME: usize = 64 * 1024;
/// Largest admin request body.
const MAX_ADMIN_BODY: usize = 4096;
/// How often expired events are removed.
const SWEEP_EVERY: Duration = Duration::from_secs(5);

/// What the server needs to run.
pub struct Config {
    /// Must be a loopback address.
    pub bind: SocketAddr,
    pub registry: PathBuf,
    pub buffer: PathBuf,
    /// HMAC key of every channel id.
    pub channel_key: String,
    pub admin_secret: String,
    pub limits: Limits,
}

enum Out {
    Text(String),
    Close(u16, &'static str),
}

/// The live connection of a channel.
struct Conn {
    generation: u64,
    tx: mpsc::Sender<Out>,
    helloed: bool,
    sent_upto: i64,
}

impl Conn {
    /// Queue an `error` frame and then the close.
    fn refuse(&self, code: &str, message: &str, close: u16, reason: &'static str) {
        let frame = Frame::Error {
            code: code.into(),
            message: message.into(),
        };
        let _ = self.tx.try_send(Out::Text(frame.to_text()));
        let _ = self.tx.try_send(Out::Close(close, reason));
    }
}

#[derive(Default)]
struct Slot {
    bucket: Option<TokenBucket>,
    conn: Option<Conn>,
    generations: u64,
}

struct App {
    registry: Mutex<Connection>,
    buffer: Mutex<Buffer>,
    slots: Mutex<HashMap<String, Arc<Mutex<Slot>>>>,
    channel_key: String,
    admin_hash: String,
    limits: Limits,
    started: Instant,
}

/// A lock that survives a panic elsewhere: the data is in SQLite and stays consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn rfc3339(ms: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default()
}

fn random<const N: usize>() -> Result<[u8; N], Failure> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Failure(e.to_string()))?;
    Ok(b)
}

/// An internal error: logged, answered 500 with no detail.
struct Failure(String);

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        Self(e.to_string())
    }
}

fn empty(code: StatusCode) -> Response {
    code.into_response()
}

fn json(code: StatusCode, v: serde_json::Value) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "application/json")],
        v.to_string(),
    )
        .into_response()
}

struct ChannelRow {
    token_hash: String,
    abuse_contact: Option<String>,
    disabled: bool,
}

impl App {
    /// The channel `id`, if the id was minted under our key and is provisioned.
    fn channel(&self, id: &str) -> Result<Option<ChannelRow>, Failure> {
        if !self.id_ok(id) {
            return Ok(None);
        }
        Ok(lock(&self.registry)
            .query_row(
                "SELECT token_hash, abuse_contact, disabled FROM channels WHERE id = ?1",
                [id],
                |r| {
                    Ok(ChannelRow {
                        token_hash: r.get(0)?,
                        abuse_contact: r.get(1)?,
                        disabled: r.get::<_, i64>(2)? != 0,
                    })
                },
            )
            .optional()?)
    }

    fn id_ok(&self, id: &str) -> bool {
        logic::channel_id_is_valid(self.channel_key.as_bytes(), id)
    }

    fn admin_ok(&self, headers: &HeaderMap) -> bool {
        let got = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        logic::bearer(got)
            .is_some_and(|t| logic::secret_eq(&logic::hash_token(t), &self.admin_hash))
    }

    /// Only call for a provisioned channel: an entry lives as long as the process.
    fn slot(&self, id: &str) -> Arc<Mutex<Slot>> {
        lock(&self.slots).entry(id.to_string()).or_default().clone()
    }

    fn cutoff_ms(&self) -> i64 {
        let ttl_ms = self.limits.buffer_ttl_seconds.saturating_mul(1000);
        now_ms().saturating_sub(i64::try_from(ttl_ms).unwrap_or(i64::MAX))
    }

    /// Send the next events to the connected client, keeping at most `window` unacknowledged.
    fn pump(&self, id: &str, slot: &mut Slot) -> Result<(), Failure> {
        let Some(conn) = slot.conn.as_mut().filter(|c| c.helloed) else {
            return Ok(());
        };
        let events = {
            let buffer = lock(&self.buffer);
            let room = self.limits.window - buffer.in_flight(id, conn.sent_upto)?;
            if room <= 0 {
                return Ok(());
            }
            buffer.after(id, conn.sent_upto, room, self.cutoff_ms(), rfc3339)?
        };
        for e in events {
            let seq = e.seq;
            let text = Frame::Event(e).to_text();
            if conn.tx.try_send(Out::Text(text)).is_err() {
                // A client that does not read is dropped; its events stay buffered.
                slot.conn = None;
                break;
            }
            conn.sent_upto = seq;
        }
        Ok(())
    }
}

async fn route(State(app): State<Arc<App>>, req: Request) -> Response {
    match dispatch(app, req).await {
        Ok(r) => r,
        Err(Failure(why)) => {
            eprintln!("surfaceant-relay: internal error: {why}");
            empty(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

async fn dispatch(app: Arc<App>, req: Request) -> Result<Response, Failure> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    // The path split like the Worker's `url.path_segments()`.
    let segs: Vec<&str> = path.strip_prefix('/').unwrap_or(&path).split('/').collect();
    let admin = segs.first() == Some(&"admin");
    let admin_ok = admin && app.admin_ok(req.headers());
    Ok(match (segs.as_slice(), &method) {
        (["hooks", id, ..], &Method::POST) => hook(&app, id, req).await?,
        (["hooks", ..], _) => empty(StatusCode::METHOD_NOT_ALLOWED),
        (["connect", id], &Method::GET) => connect(app.clone(), id, req).await?,
        (["admin", "channels"], &Method::POST)
        | (["admin", "channels", _], &Method::GET)
        | (["admin", "channels", _, "disable"], &Method::POST)
        | (["admin", "usage"], &Method::GET)
            if !admin_ok =>
        {
            empty(StatusCode::UNAUTHORIZED)
        }
        (["admin", "channels"], &Method::POST) => provision(&app, req.into_body()).await?,
        (["admin", "channels", id], &Method::GET) => match app.channel(id)? {
            Some(c) => json(
                StatusCode::OK,
                serde_json::json!({"abuse_contact": c.abuse_contact, "disabled": c.disabled}),
            ),
            None => empty(StatusCode::NOT_FOUND),
        },
        (["admin", "channels", id, "disable"], &Method::POST) => disable(&app, id)?,
        (["admin", "usage"], &Method::GET) => usage(&app)?,
        _ => empty(StatusCode::NOT_FOUND),
    })
}

/// The body, `Ok(None)` once it passes `max` (the rest is never buffered).
async fn read_capped(body: Body, max: usize) -> Result<Option<Vec<u8>>, StatusCode> {
    let read = async {
        let mut out = Vec::new();
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            out.extend_from_slice(&chunk.map_err(|_| StatusCode::BAD_REQUEST)?);
            if out.len() > max {
                return Ok(None);
            }
        }
        Ok(Some(out))
    };
    tokio::time::timeout(BODY_TIMEOUT, read)
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
}

async fn hook(app: &App, id: &str, req: Request) -> Result<Response, Failure> {
    let Some(channel) = app.channel(id)? else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    if channel.disabled {
        return Ok(empty(StatusCode::GONE));
    }
    let slot = app.slot(id);
    let wait = {
        let now = app.started.elapsed().as_secs_f64() * 1000.0;
        lock(&slot)
            .bucket
            .get_or_insert_with(|| TokenBucket::new(&app.limits, now))
            .take(&app.limits, now)
    };
    if let Err(wait) = wait {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, wait.to_string())],
        )
            .into_response());
    }
    let (parts, body) = req.into_parts();
    let declared: Option<usize> = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    if declared.is_some_and(|n| n > app.limits.max_body_bytes) {
        return Ok(empty(StatusCode::PAYLOAD_TOO_LARGE));
    }
    let body = match read_capped(body, app.limits.max_body_bytes).await {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(empty(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(code) => return Ok(empty(code)),
    };
    let mut headers = Vec::new();
    for (n, v) in &parts.headers {
        if logic::forward_header(n.as_str()) {
            // The wire carries header values as text. Refuse rather than alter one.
            let Ok(v) = std::str::from_utf8(v.as_bytes()) else {
                return Ok(empty(StatusCode::BAD_REQUEST));
            };
            headers.push((n.as_str().to_string(), v.to_string()));
        }
    }
    let delivery_id = match logic::delivery_id_from(&headers) {
        Some(d) => d,
        None => logic::hex(&random::<16>()?),
    };
    let suffix = parts
        .uri
        .path()
        .strip_prefix("/hooks/")
        .and_then(|r| r.split_once('/'))
        .map(|(_, rest)| format!("/{rest}"))
        .unwrap_or_default();
    let mut s = lock(&slot);
    // Disabled while the body was arriving: nothing more is stored.
    if app.channel(id)?.is_none_or(|c| c.disabled) {
        return Ok(empty(StatusCode::GONE));
    }
    let stored = lock(&app.buffer).store(
        id,
        &NewEvent {
            delivery_id: &delivery_id,
            method: parts.method.as_str(),
            path_suffix: &suffix,
            query: parts.uri.query().unwrap_or(""),
            headers: &headers,
            body: &body,
        },
        now_ms(),
        &app.limits,
    )?;
    if !stored {
        return Ok(empty(StatusCode::OK)); // already stored: answered, not stored twice
    }
    // The event is durable: a failure to push it now must not make the sender think it is lost.
    if let Err(Failure(why)) = app.pump(id, &mut s) {
        eprintln!("surfaceant-relay: send after store: {why}");
    }
    Ok(empty(StatusCode::ACCEPTED))
}

async fn provision(app: &App, body: Body) -> Result<Response, Failure> {
    let raw = match read_capped(body, MAX_ADMIN_BODY).await {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(empty(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(code) => return Ok(empty(code)),
    };
    let abuse_contact = if raw.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) else {
            return Ok(empty(StatusCode::BAD_REQUEST));
        };
        match v.get("abuse_contact") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) if logic::abuse_contact_is_valid(s) => {
                Some(s.trim().to_string())
            }
            Some(_) => return Ok(empty(StatusCode::BAD_REQUEST)),
        }
    };
    let id = logic::make_channel_id(app.channel_key.as_bytes(), random()?);
    let token = logic::hex(&random::<32>()?);
    lock(&app.registry).execute(
        "INSERT INTO channels (id, token_hash, abuse_contact) VALUES (?1, ?2, ?3)",
        params![id, logic::hash_token(&token), abuse_contact],
    )?;
    Ok(json(
        StatusCode::CREATED,
        serde_json::json!({"channel_id": id, "token": token, "abuse_contact": abuse_contact}),
    ))
}

fn disable(app: &App, id: &str) -> Result<Response, Failure> {
    if app.channel(id)?.is_none() {
        return Ok(empty(StatusCode::NOT_FOUND));
    }
    let slot = app.slot(id);
    let mut s = lock(&slot);
    lock(&app.registry).execute("UPDATE channels SET disabled = 1 WHERE id = ?1", [id])?;
    if let Some(conn) = s.conn.take() {
        conn.refuse("disabled", "this channel was disabled", 4002, "disabled");
    }
    Ok(empty(StatusCode::NO_CONTENT))
}

/// The usage log (section 8.2): counts and dates only.
fn usage(app: &App) -> Result<Response, Failure> {
    let c = lock(&app.registry);
    let mut st = c.prepare(
        "SELECT date_utc, distinct_holders, names_total, le_issuances_this_week
         FROM usage_log ORDER BY date_utc",
    )?;
    let rows = st
        .query_map([], |r| {
            Ok(serde_json::json!({
                "date_utc": r.get::<_, String>(0)?,
                "distinct_holders": r.get::<_, i64>(1)?,
                "names_total": r.get::<_, i64>(2)?,
                "le_issuances_this_week": r.get::<_, i64>(3)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json(StatusCode::OK, serde_json::json!({ "rows": rows })))
}

async fn connect(app: Arc<App>, id: &str, req: Request) -> Result<Response, Failure> {
    let Some(channel) = app.channel(id)? else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    if channel.disabled {
        return Ok(empty(StatusCode::GONE));
    }
    let auth = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if !logic::bearer(auth)
        .is_some_and(|t| logic::secret_eq(&logic::hash_token(t), &channel.token_hash))
    {
        return Ok(empty(StatusCode::UNAUTHORIZED));
    }
    let (mut parts, _) = req.into_parts();
    let Ok(upgrade) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
        return Ok(empty(StatusCode::UPGRADE_REQUIRED));
    };
    let id = id.to_string();
    Ok(upgrade
        .max_message_size(MAX_CLIENT_FRAME)
        .max_frame_size(MAX_CLIENT_FRAME)
        .on_upgrade(move |ws| serve_socket(app, id, ws)))
}

async fn serve_socket(app: Arc<App>, id: String, ws: WebSocket) {
    let (mut sink, mut stream) = ws.split();
    // Room for a full window of events plus the control frames around it.
    let capacity = usize::try_from(app.limits.window).unwrap_or(0).max(1) + 8;
    let (tx, mut rx) = mpsc::channel::<Out>(capacity);
    let slot = app.slot(&id);
    let generation = {
        let mut s = lock(&slot);
        if let Some(old) = s.conn.take() {
            old.refuse(
                "replaced",
                "another connection took over this channel",
                4000,
                "replaced",
            );
        }
        s.generations += 1;
        let conn = Conn {
            generation: s.generations,
            tx,
            helloed: false,
            sent_upto: 0,
        };
        // Disabled between the upgrade request and now: say so and leave.
        if matches!(app.channel(&id), Ok(Some(c)) if !c.disabled) {
            s.conn = Some(conn);
        } else {
            conn.refuse("disabled", "this channel was disabled", 4002, "disabled");
        }
        s.generations
    };

    // Ends after a close, a failed send, or when every sender is gone.
    let mut writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            let (msg, last) = match out {
                Out::Text(t) => (Message::Text(t.into()), false),
                Out::Close(code, reason) => (
                    Message::Close(Some(CloseFrame {
                        code,
                        reason: reason.into(),
                    })),
                    true,
                ),
            };
            let sent = tokio::time::timeout(SEND_TIMEOUT, sink.send(msg)).await;
            if last || !matches!(sent, Ok(Ok(()))) {
                break;
            }
        }
        let _ = tokio::time::timeout(SEND_TIMEOUT, sink.close()).await;
    });

    let mut writer_done = false;
    loop {
        let next = tokio::select! {
            next = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => next,
            _ = &mut writer => {
                writer_done = true;
                break;
            }
        };
        let Ok(Some(Ok(msg))) = next else { break };
        let mut s = lock(&slot);
        if !client_frame(&app, &id, &mut s, generation, msg) {
            break;
        }
    }
    {
        let mut s = lock(&slot);
        if s.conn.as_ref().is_some_and(|c| c.generation == generation) {
            s.conn = None;
        }
    }
    // Every sender is dropped now, so the writer drains what is queued and closes.
    if !writer_done {
        let _ = writer.await;
    }
}

/// Act on one message from the client; `false` ends the connection.
fn client_frame(app: &App, id: &str, slot: &mut Slot, generation: u64, msg: Message) -> bool {
    let Some(conn) = slot.conn.as_mut().filter(|c| c.generation == generation) else {
        // Replaced or disabled: keep reading so the close handshake can finish.
        return !matches!(msg, Message::Close(_));
    };
    let text = match msg {
        Message::Text(t) => t,
        Message::Binary(_) => {
            conn.refuse("protocol", "text frames only", 1003, "text frames only");
            return false;
        }
        Message::Close(_) => return false,
        Message::Ping(_) | Message::Pong(_) => return true,
    };
    let done = match Frame::from_text(text.as_str()) {
        Ok(Frame::Hello { v, .. }) if !conn.helloed && v != PROTOCOL_VERSION => {
            conn.refuse(
                "unsupported_version",
                "this relay speaks protocol version 1",
                4001,
                "unsupported_version",
            );
            return false;
        }
        Ok(Frame::Hello { last_acked_seq, .. }) if !conn.helloed => {
            hello(app, id, slot, last_acked_seq)
        }
        Ok(Frame::Ack { seq }) if conn.helloed => {
            let seq = seq.min(conn.sent_upto); // never delete what was not sent
            let acked = lock(&app.buffer).ack(id, seq).map_err(Failure::from);
            acked.and_then(|()| app.pump(id, slot))
        }
        Ok(Frame::Ping) => {
            let _ = conn.tx.try_send(Out::Text(Frame::Pong.to_text()));
            Ok(())
        }
        Ok(Frame::Pong) => Ok(()),
        _ => {
            conn.refuse(
                "protocol",
                "unexpected or malformed frame",
                1002,
                "protocol",
            );
            return false;
        }
    };
    match done {
        Ok(()) => true,
        Err(Failure(why)) => {
            eprintln!("surfaceant-relay: internal error: {why}");
            false
        }
    }
}

fn hello(app: &App, id: &str, slot: &mut Slot, last_acked: i64) -> Result<(), Failure> {
    let last_acked = last_acked.max(0);
    let dropped = lock(&app.buffer).hello(id, last_acked)?;
    let Some(conn) = slot.conn.as_mut() else {
        return Ok(());
    };
    conn.helloed = true;
    conn.sent_upto = last_acked;
    let welcome = Frame::Welcome {
        v: PROTOCOL_VERSION,
        max_event_bytes: app.limits.max_body_bytes as u64,
        ttl_seconds: app.limits.buffer_ttl_seconds,
        server_time: rfc3339(now_ms()),
        dropped_events: dropped,
    };
    let _ = conn.tx.try_send(Out::Text(welcome.to_text()));
    app.pump(id, slot)
}

/// A running relay.
pub struct Running {
    /// The address actually bound (port 0 resolves here).
    pub addr: SocketAddr,
    pub server: tokio::task::JoinHandle<()>,
    pub sweeper: tokio::task::JoinHandle<()>,
}

impl Running {
    /// Stop listening and sweeping. Open sockets end with the runtime.
    pub fn stop(&self) {
        self.server.abort();
        self.sweeper.abort();
    }
}

/// Open the two databases and serve.
pub async fn serve(cfg: Config) -> Result<Running, String> {
    if !cfg.bind.ip().is_loopback() {
        return Err(format!(
            "refusing to bind {}: this server speaks plain HTTP and listens on loopback only; \
             TLS in front of it is required for anything else (docs/DESIGN-VPS-EDGE.md 3.6)",
            cfg.bind
        ));
    }
    if cfg.channel_key.is_empty() || cfg.admin_secret.is_empty() {
        return Err("the channel key and the admin secret must not be empty".into());
    }
    if cfg.registry == cfg.buffer {
        return Err("registry.db and buffer.db must be different files".into());
    }
    let registry =
        surfaceant_edge::registry::open(&cfg.registry).map_err(|e| format!("registry: {e}"))?;
    let app = Arc::new(App {
        registry: Mutex::new(registry),
        buffer: Mutex::new(Buffer::open(&cfg.buffer).map_err(|e| format!("buffer: {e}"))?),
        slots: Mutex::default(),
        channel_key: cfg.channel_key,
        admin_hash: logic::hash_token(&cfg.admin_secret),
        limits: cfg.limits,
        started: Instant::now(),
    });
    let listener = TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let sweeper = tokio::spawn({
        let app = app.clone();
        async move {
            let mut every = tokio::time::interval(SWEEP_EVERY);
            loop {
                every.tick().await;
                if let Err(e) = lock(&app.buffer).sweep(app.cutoff_ms()) {
                    eprintln!("surfaceant-relay: sweep: {e}");
                }
            }
        }
    });
    let router = Router::new().fallback(route).with_state(app);
    let server = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("surfaceant-relay: server: {e}");
        }
    });
    Ok(Running {
        addr,
        server,
        sweeper,
    })
}
