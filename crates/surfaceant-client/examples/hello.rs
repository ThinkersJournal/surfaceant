// SPDX-License-Identifier: MIT OR Apache-2.0
//! The README hello-world: no account, no network. A stand-in relay and a stand-in local program run in this
//! process; the client connects to the relay, receives one forwarded request and replays it to the program.
//!
//! Run: `cargo run -p surfaceant-client --example hello`

use futures_util::{SinkExt, StreamExt};
use surfaceant_client::{Config, Event, Frame, PROTOCOL_VERSION, run};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

#[tokio::main]
async fn main() {
    // Your program: any HTTP server on this machine. This one prints the request it gets and answers 200.
    let program = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let program_addr = program.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut s, _) = program.accept().await.unwrap();
        // Read the request: the head, then Content-Length bytes of body.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let (head, body) = loop {
            let n = s.read(&mut chunk).await.unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let want = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if body.len() >= want || n == 0 {
                    break (head.to_string(), body.to_string());
                }
            }
            assert!(
                n != 0,
                "connection closed before the end of the request head"
            );
        };
        println!("your program got: {}", head.lines().next().unwrap());
        println!("with body: {body}");
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
    });

    // The relay: in real use this is a SurfaceAnt relay on the internet. Here it forwards one request, then stops the client.
    let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_addr = relay.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = relay.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let _hello = ws.next().await; // the client's first frame
        let event = Event {
            seq: 1,
            delivery_id: "demo-1".into(),
            received_at: "2026-01-01T00:00:00Z".into(),
            method: "POST".into(),
            path_suffix: "/hook".into(),
            query: String::new(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
            body_b64: String::new(),
        }
        .with_body(b"hello from the relay");
        ws.send(Message::text(Frame::Event(event).to_text()))
            .await
            .unwrap();
        let _ack = ws.next().await; // the client acknowledges once your program has answered
        let bye = Frame::Error {
            code: "done".into(),
            message: "demo finished".into(),
        };
        ws.send(Message::text(bye.to_text())).await.unwrap();
    });

    let cfg = Config {
        relay: format!("ws://{relay_addr}"), // ws:// is allowed only to loopback; a real relay is wss://
        channel_id: "demo".into(),
        token: "demo-token".into(),
        target: format!("http://{program_addr}"),
    };
    println!("protocol version {PROTOCOL_VERSION}");
    let why = run(cfg, |e, status| {
        println!("event {} delivered, program answered {status:?}", e.seq)
    })
    .await;
    println!("client stopped: {why}");
}
