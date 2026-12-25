// SPDX-License-Identifier: MIT OR Apache-2.0

//! README "Use it": a connect the relay refuses is retried like an unreachable relay, and an error frame sent after
//! the connection is accepted ends the session with the relay's reason (`run` returns it).

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use surfaceant_client::{Config, Dedup, Frame, SessionEnd, session};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

fn cfg(port: u16) -> Config {
    Config {
        relay: format!("ws://127.0.0.1:{port}"),
        channel_id: "c".into(),
        token: "t".into(),
        target: "http://127.0.0.1:1".into(),
    }
}

async fn run(port: u16) -> SessionEnd {
    let mut seen = Dedup::new(8);
    let mut last = 0;
    tokio::time::timeout(
        Duration::from_secs(20),
        session(&cfg(port), &mut seen, &mut last, &|_, _| {}),
    )
    .await
    .expect("session returns")
}

#[tokio::test]
async fn a_refused_connect_is_retried_not_stopped() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    });
    let end = run(port).await;
    assert!(
        matches!(end, SessionEnd::Retry(_)),
        "a refused upgrade is retried, got {end:?}"
    );
}

#[tokio::test]
async fn an_error_frame_after_the_upgrade_stops_with_the_relays_reason() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.expect("upgrade");
        let _hello = ws.next().await;
        let bye = Frame::Error {
            code: "disabled".into(),
            message: "this channel was disabled".into(),
        };
        ws.send(tokio_tungstenite::tungstenite::Message::text(bye.to_text()))
            .await
            .expect("send error frame");
        let _ = ws.next().await;
    });
    let end = run(port).await;
    assert!(
        matches!(&end, SessionEnd::Stop(why) if why == "disabled: this channel was disabled"),
        "the relay's reason ends the session, got {end:?}"
    );
}
