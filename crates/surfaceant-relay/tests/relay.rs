// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Worker's vitest cases (`worker/test/relay.test.ts`) against the server, over real
//! sockets with the same small limits, plus restart and the restore drill.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use surfaceant_logic::Limits;
use surfaceant_relay::{Config, Running, backup, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const ADMIN: &str = "test-admin-secret";
const KEY: &str = "test-channel-key";

fn limits() -> Limits {
    Limits {
        max_body_bytes: 4096,
        buffer_max_events: 5,
        rate_per_sec: 0.001,
        rate_burst: 20.0,
        window: 2,
        ..Limits::default()
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("sa-relay-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn config(dir: &Dir, limits: Limits) -> Config {
    Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        registry: dir.0.join("registry.db"),
        buffer: dir.0.join("buffer.db"),
        channel_key: KEY.into(),
        admin_secret: ADMIN.into(),
        limits,
    }
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Reply {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n");
    if !headers
        .iter()
        .any(|h| h.0.eq_ignore_ascii_case("transfer-encoding"))
    {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (n, v) in headers {
        head.push_str(&format!("{n}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut out = Vec::new();
    // A refused body may be reset after the reply: keep what arrived.
    let _ = s.read_to_end(&mut out).await;
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&out[..split]).to_ascii_lowercase();
    Reply {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head,
        body: out[split..].to_vec(),
    }
}

const AUTH: (&str, &str) = ("Authorization", "Bearer test-admin-secret");

struct Channel {
    id: String,
    token: String,
}

async fn provision(r: &Running) -> Channel {
    let reply = http(r.addr, "POST", "/admin/channels", &[AUTH], b"").await;
    assert_eq!(reply.status, 201);
    let v = reply.json();
    Channel {
        id: v["channel_id"].as_str().unwrap().into(),
        token: v["token"].as_str().unwrap().into(),
    }
}

async fn post(r: &Running, id: &str, delivery: &str, body: &[u8]) -> u16 {
    let h = [("X-GitHub-Delivery", delivery)];
    http(r.addr, "POST", &format!("/hooks/{id}"), &h, body)
        .await
        .status
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open(r: &Running, id: &str, token: Option<&str>) -> Result<Ws, u16> {
    let mut req = format!("ws://{}/connect/{id}", r.addr)
        .into_client_request()
        .unwrap();
    if let Some(t) = token {
        req.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {t}")).unwrap(),
        );
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Err(resp.status().as_u16()),
        Err(e) => panic!("connect: {e}"),
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::text(v.to_string())).await.unwrap();
}

/// The next text frame within 5 s.
async fn next(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("no frame within 5 s")
            .expect("socket ended")
            .unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(t.as_str()).unwrap();
        }
    }
}

/// Nothing more arrives for 300 ms.
async fn quiet(ws: &mut Ws) {
    let got = tokio::time::timeout(Duration::from_millis(300), ws.next()).await;
    assert!(got.is_err(), "unexpected: {got:?}");
}

async fn hello(ws: &mut Ws, last: i64) -> Value {
    send(ws, json!({"type": "hello", "v": 1, "last_acked_seq": last})).await;
    next(ws).await
}

async fn connect(r: &Running, c: &Channel) -> (Ws, Value) {
    let mut ws = open(r, &c.id, Some(&c.token)).await.unwrap();
    let welcome = hello(&mut ws, 0).await;
    assert_eq!(welcome["type"], "welcome");
    (ws, welcome)
}

#[tokio::test]
async fn provisioning_ids_methods_and_admin_auth() {
    let dir = Dir::new("admin");
    let r = serve(config(&dir, limits())).await.unwrap();
    let get = async |p: &str, h: &[(&str, &str)]| http(r.addr, "GET", p, h, b"").await;
    assert_eq!(
        http(r.addr, "POST", "/admin/channels", &[], b"")
            .await
            .status,
        401
    );
    let bad = [("Authorization", "Bearer nope")];
    assert_eq!(
        http(r.addr, "POST", "/admin/channels", &bad, b"")
            .await
            .status,
        401
    );
    assert_eq!(get("/admin/usage", &[]).await.status, 401);
    assert_eq!(
        get("/admin/usage", &[AUTH]).await.json(),
        json!({"rows": []})
    );

    let body = br#"{"abuse_contact":"abuse@service.example"}"#;
    let made = http(r.addr, "POST", "/admin/channels", &[AUTH], body).await;
    assert_eq!(made.status, 201);
    let id = made.json()["channel_id"].as_str().unwrap().to_string();
    let info = format!("/admin/channels/{id}");
    assert_eq!(
        get(&info, &[AUTH]).await.json(),
        json!({"abuse_contact": "abuse@service.example", "disabled": false})
    );
    assert_eq!(get(&info, &[]).await.status, 401);
    for bad in [
        &br#"{"abuse_contact":"nope"}"#[..],
        br#"{"abuse_contact":5}"#,
        b"not json",
    ] {
        let st = http(r.addr, "POST", "/admin/channels", &[AUTH], bad).await;
        assert_eq!(st.status, 400);
    }

    let forged = format!("{}{}", &id[..63], if id.ends_with('0') { "1" } else { "0" });
    for unknown in [
        forged.as_str(),
        &"0".repeat(64),
        "short",
        &"x".repeat(64),
        "",
    ] {
        let reply = http(r.addr, "POST", &format!("/hooks/{unknown}"), &[], b"x").await;
        assert_eq!((reply.status, reply.body.len()), (404, 0), "{unknown:?}");
    }
    assert_eq!(post(&r, &id, "d", b"x").await, 202, "positive control");
    assert_eq!(get(&format!("/hooks/{id}"), &[]).await.status, 405);
    assert_eq!(get("/nope", &[]).await.status, 404);
}

#[tokio::test]
async fn bytes_headers_path_and_query_arrive_untouched_once_and_in_order() {
    let dir = Dir::new("deliver");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    let body = [0xff, 0xfe, 0x00, 0x80, 0x0a];
    let headers = [
        ("X-GitHub-Delivery", "gh-1"),
        ("X-Hub-Signature-256", "sha256=ab"),
        ("Set-Cookie", "a=1"),
        ("Set-Cookie", "b=2"),
        ("X-Forwarded-For", "192.0.2.1"),
    ];
    let path = format!("/hooks/{}/a/b?x=1&y=%20", c.id);
    assert_eq!(
        http(r.addr, "POST", &path, &headers, &body).await.status,
        202
    );
    assert_eq!(post(&r, &c.id, "gh-1", &body).await, 200, "duplicate");
    for n in ["2", "3"] {
        assert_eq!(post(&r, &c.id, n, b"x").await, 202);
    }

    let (mut ws, _) = connect(&r, &c).await;
    let e1 = next(&mut ws).await;
    assert_eq!(e1["delivery_id"], "gh-1");
    assert_eq!(e1["method"], "POST");
    assert_eq!(e1["path_suffix"], "/a/b");
    assert_eq!(e1["query"], "x=1&y=%20");
    assert_eq!(e1["body_b64"], "//4AgAo=");
    let sent: Vec<(String, String)> = serde_json::from_value(e1["headers"].clone()).unwrap();
    let values = |n: &str| -> Vec<&str> {
        sent.iter()
            .filter(|h| h.0 == n)
            .map(|h| h.1.as_str())
            .collect()
    };
    assert_eq!(values("x-hub-signature-256"), ["sha256=ab"]);
    assert_eq!(values("set-cookie"), ["a=1", "b=2"]);
    assert!(values("host").is_empty() && values("x-forwarded-for").is_empty());

    let e2 = next(&mut ws).await;
    assert_eq!(e2["delivery_id"], "2");
    assert!(e2["seq"].as_i64() > e1["seq"].as_i64());
    quiet(&mut ws).await; // window 2: the third is held
    send(&mut ws, json!({"type": "ack", "seq": e2["seq"]})).await;
    assert_eq!(next(&mut ws).await["delivery_id"], "3");
    send(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(next(&mut ws).await, json!({"type": "pong"}));

    // A live event reaches the connected client.
    let e3_acked = json!({"type": "ack", "seq": e2["seq"].as_i64().unwrap() + 1});
    send(&mut ws, e3_acked).await;
    assert_eq!(post(&r, &c.id, "live", b"x").await, 202);
    let live = next(&mut ws).await;
    assert_eq!(live["delivery_id"], "live");
    send(&mut ws, json!({"type": "ack", "seq": live["seq"]})).await;

    // A second connection replaces the first; acknowledged events do not replay.
    let (mut again, _) = connect(&r, &c).await;
    assert_eq!(next(&mut ws).await["code"], "replaced");
    quiet(&mut again).await;
}

/// README: `delivery_id` is the first non-empty `X-GitHub-Delivery`, `X-Delivery-Id` or `Idempotency-Key` header, else
/// a random 32-character hex string; `received_at` is RFC 3339 in UTC.
#[tokio::test]
async fn delivery_id_comes_from_the_sender_or_is_32_hex_and_received_at_is_utc_rfc3339() {
    let dir = Dir::new("formats");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    let path = format!("/hooks/{}", c.id);
    for headers in [
        vec![("X-Delivery-Id", "xd-1")],
        vec![("Idempotency-Key", "ik-1")],
        vec![("X-GitHub-Delivery", ""), ("Idempotency-Key", "ik-2")],
        vec![],
    ] {
        assert_eq!(
            http(r.addr, "POST", &path, &headers, b"x").await.status,
            202
        );
    }
    let (mut ws, _) = connect(&r, &c).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        let e = next(&mut ws).await;
        let at = e["received_at"].as_str().unwrap().to_string();
        let b = at.as_bytes();
        assert!(
            at.len() >= 20
                && b[4] == b'-'
                && b[7] == b'-'
                && b[10] == b'T'
                && b[13] == b':'
                && b[16] == b':'
                && at.ends_with('Z'),
            "received_at {at:?}"
        );
        ids.push(e["delivery_id"].as_str().unwrap().to_string());
        send(&mut ws, json!({"type": "ack", "seq": e["seq"]})).await; // window 2: ack to release the next
    }
    assert_eq!(&ids[..3], ["xd-1", "ik-1", "ik-2"]);
    assert!(
        ids[3].len() == 32
            && ids[3]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "random id {:?}",
        ids[3]
    );
}

#[tokio::test]
async fn refusals_tokens_sizes_protocol_and_disable() {
    let dir = Dir::new("refuse");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    assert_eq!(post(&r, &c.id, "at-cap", &[0; 4096]).await, 202);
    assert_eq!(post(&r, &c.id, "over", &[0; 4097]).await, 413);
    let mut chunked = Vec::new();
    for _ in 0..6 {
        chunked.extend_from_slice(b"400\r\n");
        chunked.extend_from_slice(&[b'a'; 1024]);
        chunked.extend_from_slice(b"\r\n");
    }
    chunked.extend_from_slice(b"0\r\n\r\n");
    let te = [("Transfer-Encoding", "chunked")];
    let reply = http(r.addr, "POST", &format!("/hooks/{}", c.id), &te, &chunked).await;
    assert_eq!(reply.status, 413);

    for token in [None, Some("wrong"), Some(&c.token[1..])] {
        assert_eq!(open(&r, &c.id, token).await.err(), Some(401));
    }
    let bearer = format!("Bearer {}", c.token);
    let auth = [("Authorization", bearer.as_str())];
    let plain = http(r.addr, "GET", &format!("/connect/{}", c.id), &auth, b"").await;
    assert_eq!(plain.status, 426);

    let mut ws = open(&r, &c.id, Some(&c.token)).await.unwrap();
    send(
        &mut ws,
        json!({"type": "hello", "v": 2, "last_acked_seq": 0}),
    )
    .await;
    assert_eq!(next(&mut ws).await["code"], "unsupported_version");
    let mut ws = open(&r, &c.id, Some(&c.token)).await.unwrap();
    send(&mut ws, json!({"type": "ack", "seq": 1})).await;
    assert_eq!(next(&mut ws).await["code"], "protocol");

    let (mut ws, welcome) = connect(&r, &c).await;
    assert_eq!(welcome["ttl_seconds"], 300);
    assert_eq!(next(&mut ws).await["delivery_id"], "at-cap");
    let disable = format!("/admin/channels/{}/disable", c.id);
    assert_eq!(http(r.addr, "POST", &disable, &[], b"").await.status, 401);
    assert_eq!(
        http(r.addr, "POST", &disable, &[AUTH], b"").await.status,
        204
    );
    assert_eq!(next(&mut ws).await["code"], "disabled");
    assert_eq!(post(&r, &c.id, "late", b"x").await, 410);
    assert_eq!(open(&r, &c.id, Some(&c.token)).await.err(), Some(410));
}

#[tokio::test]
async fn caps_drop_the_oldest_and_the_rate_limit_is_per_channel() {
    let dir = Dir::new("caps");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    for i in 0..7 {
        assert_eq!(post(&r, &c.id, &format!("d{i}"), b"e").await, 202);
    }
    let (mut ws, welcome) = connect(&r, &c).await;
    assert_eq!(welcome["dropped_events"], 2);
    assert_eq!(next(&mut ws).await["delivery_id"], "d2");

    for i in 7..20 {
        assert_eq!(post(&r, &c.id, &format!("d{i}"), b"e").await, 202);
    }
    let over = http(r.addr, "POST", &format!("/hooks/{}", c.id), &[], b"x").await;
    assert_eq!(over.status, 429);
    assert!(over.head.contains("retry-after: "), "{}", over.head);
    let other = provision(&r).await;
    assert_eq!(post(&r, &other.id, "o", b"x").await, 202);
}

#[tokio::test]
async fn an_expired_event_is_not_delivered() {
    let dir = Dir::new("ttl");
    let l = Limits {
        buffer_ttl_seconds: 1,
        ..limits()
    };
    let r = serve(config(&dir, l)).await.unwrap();
    let c = provision(&r).await;
    assert_eq!(post(&r, &c.id, "old", b"x").await, 202);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (mut ws, _) = connect(&r, &c).await;
    quiet(&mut ws).await;
    assert_eq!(post(&r, &c.id, "new", b"x").await, 202, "control");
    assert_eq!(next(&mut ws).await["delivery_id"], "new");
}

#[tokio::test]
async fn only_loopback_is_bound() {
    let dir = Dir::new("bind");
    let mut cfg = config(&dir, limits());
    cfg.bind = "0.0.0.0:0".parse().unwrap();
    let e = serve(cfg).await.err().expect("refused");
    assert!(e.contains("loopback only"), "{e}");
}

/// Section 5.3 on one machine: back up, lose the box's data, restore, and the channel the
/// client already holds works again. Buffered events are gone, by design.
#[tokio::test]
async fn restore_drill() {
    use age::secrecy::ExposeSecret;
    let dir = Dir::new("drill");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    assert_eq!(post(&r, &c.id, "buffered", b"x").await, 202);
    let identity = age::pq::Identity::generate();
    let recipient = identity.to_public().to_string();
    let secret = identity.to_string();
    let backups = dir.0.join("backups");
    let file = backup::backup(&dir.0.join("registry.db"), &backups, &recipient, 1000).unwrap();
    let sealed = std::fs::read(&file).unwrap();
    assert!(
        !sealed.windows(c.id.len()).any(|w| w == c.id.as_bytes()),
        "the backup is not readable"
    );
    r.stop();

    let fresh = Dir::new("drill-restored");
    let dest = fresh.0.join("registry.db");
    let other = age::pq::Identity::generate().to_string();
    assert!(backup::restore(&file, other.expose_secret(), &dest).is_err());
    assert!(!dest.exists());
    let with_comment = format!("# created: today\n{}\n", secret.expose_secret());
    backup::restore(&file, &with_comment, &dest).unwrap();
    assert!(
        backup::restore(&file, &with_comment, &dest).is_err(),
        "never overwrites"
    );

    let r = serve(config(&fresh, limits())).await.unwrap();
    let (mut ws, _) = connect(&r, &c).await;
    quiet(&mut ws).await;
    assert_eq!(post(&r, &c.id, "after", b"x").await, 202);
    assert_eq!(next(&mut ws).await["delivery_id"], "after");
}

#[tokio::test]
async fn a_restart_keeps_channels_and_buffered_events() {
    let dir = Dir::new("restart");
    let r = serve(config(&dir, limits())).await.unwrap();
    let c = provision(&r).await;
    assert_eq!(post(&r, &c.id, "kept", b"x").await, 202);
    r.stop();
    let r = serve(config(&dir, limits())).await.unwrap();
    let (mut ws, _) = connect(&r, &c).await;
    assert_eq!(next(&mut ws).await["delivery_id"], "kept");
}
