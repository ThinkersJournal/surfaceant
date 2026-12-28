// SPDX-License-Identifier: MIT OR Apache-2.0

//! README claims about what the callback sees and when, against a stand-in relay (a loopback `ws://` server that
//! speaks the frames) and a stand-in program (a loopback HTTP responder):
//! - a delivery id the client already handled is not sent to the program again, and the callback sees `None` for it;
//! - the status is whatever the program answered (503 here), and the callback runs before the acknowledgement;
//! - an event the relay sends again because the program was down reaches the callback as `Some(status)`;
//! - `run_with_roots` returns the relay's `code: message` when the relay sends an error frame.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use surfaceant_client::{
    Config, Dedup, Event, ExtraRoots, Frame, SessionEnd, deliver, run, run_with_roots, session,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

fn event(seq: i64, id: &str) -> Event {
    Event {
        seq,
        delivery_id: id.into(),
        received_at: "2026-12-24T00:00:00Z".into(),
        method: "POST".into(),
        path_suffix: "/hook".into(),
        query: String::new(),
        headers: vec![],
        body_b64: String::new(),
    }
}

/// A program that answers every request with `status` and counts the requests it got.
async fn program(status: u16) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = s.read(&mut buf).await;
            h.fetch_add(1, Ordering::SeqCst);
            let reply =
                format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = s.write_all(reply.as_bytes()).await;
        }
    });
    (port, hits)
}

/// A relay stand-in: after `hello` it sends `events`, waits for an `ack` of the last one, then ends the session with
/// an error frame `done: bye`. `on_ack(seq)` runs when each acknowledgement arrives.
async fn relay(events: Vec<Event>, on_ack: impl Fn(i64) + Send + 'static) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.expect("upgrade");
        let _hello = ws.next().await;
        let last = events.last().map(|e| e.seq).unwrap_or(0);
        for e in events {
            ws.send(Message::text(Frame::Event(e).to_text()))
                .await
                .unwrap();
        }
        while last > 0
            && let Some(Ok(Message::Text(t))) = ws.next().await
        {
            if let Ok(Frame::Ack { seq }) = Frame::from_text(t.as_str()) {
                on_ack(seq);
                if seq >= last {
                    break;
                }
            }
        }
        let bye = Frame::Error {
            code: "done".into(),
            message: "bye".into(),
        };
        let _ = ws.send(Message::text(bye.to_text())).await;
        let _ = ws.next().await;
    });
    port
}

fn cfg(relay_port: u16, target_port: u16) -> Config {
    Config {
        relay: format!("ws://127.0.0.1:{relay_port}"),
        channel_id: "c".into(),
        token: "t".into(),
        target: format!("http://127.0.0.1:{target_port}"),
    }
}

#[tokio::test]
async fn a_repeated_delivery_id_is_not_resent_the_status_is_the_programs_and_the_callback_precedes_the_ack()
 {
    let (target, hits) = program(503).await;
    let log: Arc<Mutex<Vec<Option<u16>>>> = Arc::default();
    let seen_at_ack: Arc<Mutex<Vec<(i64, usize)>>> = Arc::default();
    let (l2, s2) = (log.clone(), seen_at_ack.clone());
    let port = relay(vec![event(1, "d1"), event(2, "d1")], move |seq| {
        s2.lock().unwrap().push((seq, l2.lock().unwrap().len()));
    })
    .await;
    let mut seen = Dedup::new(1024);
    let mut last = 0;
    let l3 = log.clone();
    let end = tokio::time::timeout(
        Duration::from_secs(20),
        session(&cfg(port, target), &mut seen, &mut last, &move |_, st| {
            l3.lock().unwrap().push(st)
        }),
    )
    .await
    .expect("session returns");
    assert!(
        matches!(&end, SessionEnd::Stop(w) if w == "done: bye"),
        "{end:?}"
    );
    // 503 is a status, not a failure: Some(503) the first time, None for the repeat of the same delivery id.
    assert_eq!(*log.lock().unwrap(), vec![Some(503), None]);
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "the program got the delivery once"
    );
    // When the relay saw ack N, the callback had already run for event N (it may have run for later ones too).
    let acks = seen_at_ack.lock().unwrap();
    assert_eq!(acks.iter().map(|a| a.0).collect::<Vec<_>>(), vec![1, 2]);
    assert!(
        acks.iter()
            .all(|&(seq, callbacks)| callbacks >= seq as usize),
        "{acks:?}"
    );
}

#[tokio::test]
async fn an_event_sent_again_after_the_program_was_down_reaches_the_callback_with_a_status() {
    let down = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let down_port = down.local_addr().unwrap().port();
    drop(down); // nothing listens here now
    let (up_port, hits) = program(200).await;
    let mut seen = Dedup::new(1024);
    let mut last = 0;
    let log: Arc<Mutex<Vec<Option<u16>>>> = Arc::default();

    let first = relay(vec![event(1, "d1")], |_| {}).await;
    let l = log.clone();
    let end = tokio::time::timeout(
        Duration::from_secs(20),
        session(
            &cfg(first, down_port),
            &mut seen,
            &mut last,
            &move |_, st| l.lock().unwrap().push(st),
        ),
    )
    .await
    .expect("returns");
    assert!(
        matches!(end, SessionEnd::Retry(_)),
        "an unreachable program ends the session for a retry: {end:?}"
    );
    assert!(
        log.lock().unwrap().is_empty(),
        "no callback while the program is unreachable"
    );
    assert_eq!(last, 0, "and the event is not acknowledged");

    let second = relay(vec![event(1, "d1")], |_| {}).await;
    let l = log.clone();
    let end = tokio::time::timeout(
        Duration::from_secs(20),
        session(
            &cfg(second, up_port),
            &mut seen,
            &mut last,
            &move |_, st| l.lock().unwrap().push(st),
        ),
    )
    .await
    .expect("returns");
    assert!(matches!(end, SessionEnd::Stop(_)), "{end:?}");
    assert_eq!(
        *log.lock().unwrap(),
        vec![Some(200)],
        "the replay is a normal event"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn run_with_roots_returns_the_relays_code_and_message() {
    let (target, _) = program(200).await;
    let port = relay(vec![], |_| {}).await;
    let ck = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).expect("cert");
    let roots = ExtraRoots::from_pem(ck.cert.pem().as_bytes()).expect("roots");
    let why = tokio::time::timeout(
        Duration::from_secs(20),
        run_with_roots(cfg(port, target), roots, |_, _| {}),
    )
    .await
    .expect("run_with_roots returns on an error frame");
    assert_eq!(why, "done: bye");
}

/// Reading the program's answer ends at the end of the status line; a program that keeps the connection open after
/// answering must not stall the client until the 30 s deadline.
#[tokio::test]
async fn the_status_is_read_without_waiting_for_the_program_to_hang_up() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf).await;
        s.write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await; // keeps the connection open
    });
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        deliver(&format!("http://127.0.0.1:{port}"), &event(1, "d")),
    )
    .await
    .expect("answered without waiting for the connection to close");
    assert_eq!(got.expect("status"), 204);
}

/// The status is the program's own, for 5xx and 4xx and 2xx alike: `deliver` returns exactly what the program answered.
#[tokio::test]
async fn deliver_returns_the_programs_status_for_500_404_and_200() {
    for status in [500u16, 404, 200] {
        let (port, hits) = program(status).await;
        let got = deliver(&format!("http://127.0.0.1:{port}"), &event(1, "d"))
            .await
            .expect("status");
        assert_eq!(got, status);
        assert_eq!(hits.load(Ordering::SeqCst), 1, "sent once for {status}");
    }
}

/// The status line may arrive in pieces: the client keeps reading until the line is complete, and does not take the
/// first bytes it gets as the answer.
#[tokio::test]
async fn a_status_line_split_across_two_reads_is_still_read_whole() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf).await;
        s.write_all(b"HTTP/1.1 20").await.unwrap();
        s.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        s.write_all(b"2 Accepted\r\n\r\n").await.unwrap();
    });
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        deliver(&format!("http://127.0.0.1:{port}"), &event(1, "d")),
    )
    .await
    .expect("answered");
    assert_eq!(got.expect("status"), 202);
}

/// A program that hangs up before it sent any status is an error, reported as soon as it hangs up (not after the
/// 30 s deadline).
#[tokio::test]
async fn a_program_that_hangs_up_without_a_status_is_an_error_at_once() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf).await;
        drop(s);
    });
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        deliver(&format!("http://127.0.0.1:{port}"), &event(1, "d")),
    )
    .await
    .expect("returned without waiting for the 30 s deadline");
    assert!(got.is_err(), "no status line was sent: {got:?}");
}

/// README: a program that takes the request but does not answer within 30 seconds is an error (the same as unreachable).
/// This test waits the real 30 s.
#[tokio::test]
async fn a_program_that_never_answers_is_an_error_after_30_seconds() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf).await;
        tokio::time::sleep(Duration::from_secs(60)).await; // never answers
        drop(s);
    });
    let start = std::time::Instant::now();
    let got = tokio::time::timeout(
        Duration::from_secs(45),
        deliver(&format!("http://127.0.0.1:{port}"), &event(1, "d")),
    )
    .await
    .expect("deliver gave up on its own");
    let waited = start.elapsed();
    let why = got.expect_err("no status was sent").to_string();
    assert!(why.contains("did not answer within 30 s"), "{why}");
    assert!(
        waited >= Duration::from_secs(29) && waited < Duration::from_secs(40),
        "{waited:?}"
    );
}

/// A byte that would split or forge a header line is refused before anything is sent: `\r`, `\n` or `:` in a name,
/// `\r` or `\n` in a value. The refusal is told apart from a connection failure by its message.
#[tokio::test]
async fn every_control_byte_in_a_header_is_refused_and_a_clean_header_is_not() {
    let refused = "header with a control character refused";
    let cases: Vec<(&str, &str)> = vec![
        ("X-A\rB", "v"),
        ("X-A\nB", "v"),
        ("X-A:B", "v"),
        ("X-A", "v\rw"),
        ("X-A", "v\nw"),
    ];
    for (n, v) in cases {
        let mut e = event(1, "d");
        e.headers.push((n.into(), v.into()));
        let err = deliver("http://127.0.0.1:1", &e)
            .await
            .expect_err("refused");
        assert_eq!(err.to_string(), refused, "name {n:?} value {v:?}");
    }
    let mut e = event(1, "d");
    e.headers.push(("X-A".into(), "v".into()));
    let err = deliver("http://127.0.0.1:1", &e)
        .await
        .expect_err("nothing listens on port 1");
    assert_ne!(
        err.to_string(),
        refused,
        "control: a clean header gets as far as connecting"
    );
}

#[tokio::test]
async fn run_returns_the_relays_reason() {
    let (target, _) = program(200).await;
    let port = relay(vec![], |_| {}).await;
    let why = tokio::time::timeout(Duration::from_secs(20), run(cfg(port, target), |_, _| {}))
        .await
        .expect("run returns on an error frame");
    assert_eq!(why, "done: bye");
}

enum Conn {
    Drop,
    AckThenDrop,
    Bye,
}

/// A relay stand-in that serves one scripted connection after another and notes when each one arrived.
async fn scripted_relay(script: Vec<Conn>) -> (u16, Arc<Mutex<Vec<std::time::Instant>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let arrivals: Arc<Mutex<Vec<std::time::Instant>>> = Arc::default();
    let a = arrivals.clone();
    tokio::spawn(async move {
        for (i, step) in script.into_iter().enumerate() {
            let (s, _) = l.accept().await.unwrap();
            a.lock().unwrap().push(std::time::Instant::now());
            match step {
                Conn::Drop => drop(s),
                Conn::AckThenDrop | Conn::Bye => {
                    let mut ws = tokio_tungstenite::accept_async(s).await.expect("upgrade");
                    let _hello = ws.next().await;
                    if matches!(step, Conn::AckThenDrop) {
                        ws.send(Message::text(
                            Frame::Event(event(i as i64 + 1, "d")).to_text(),
                        ))
                        .await
                        .unwrap();
                        while let Some(Ok(Message::Text(t))) = ws.next().await {
                            if matches!(Frame::from_text(t.as_str()), Ok(Frame::Ack { .. })) {
                                break;
                            }
                        }
                    } else {
                        let bye = Frame::Error {
                            code: "done".into(),
                            message: "bye".into(),
                        };
                        let _ = ws.send(Message::text(bye.to_text())).await;
                        let _ = ws.next().await;
                    }
                }
            }
        }
    });
    (port, arrivals)
}

fn gaps(a: &Arc<Mutex<Vec<std::time::Instant>>>) -> Vec<f64> {
    let a = a.lock().unwrap();
    a.windows(2).map(|w| (w[1] - w[0]).as_secs_f64()).collect()
}

/// The pause between attempts grows 1 s, 2 s while nothing has been acknowledged.
#[tokio::test]
async fn the_pause_grows_while_nothing_has_been_acknowledged() {
    let (target, _) = program(200).await;
    let (port, arrivals) = scripted_relay(vec![Conn::Drop, Conn::Drop, Conn::Bye]).await;
    let why = tokio::time::timeout(Duration::from_secs(30), run(cfg(port, target), |_, _| {}))
        .await
        .expect("run returns");
    assert_eq!(why, "done: bye");
    let g = gaps(&arrivals);
    assert!(
        g[0] >= 0.9 && g[1] >= 1.9,
        "gaps {g:?}: expected about 1 s then 2 s"
    );
}

/// Once an event has been acknowledged, the pause starts over at 1 s after each loss.
#[tokio::test]
async fn the_pause_starts_over_once_an_event_was_acknowledged() {
    let (target, _) = program(200).await;
    let (port, arrivals) = scripted_relay(vec![Conn::AckThenDrop, Conn::Drop, Conn::Bye]).await;
    let why = tokio::time::timeout(Duration::from_secs(30), run(cfg(port, target), |_, _| {}))
        .await
        .expect("run returns");
    assert_eq!(why, "done: bye");
    let g = gaps(&arrivals);
    assert!(
        g[0] >= 0.9 && g[1] >= 0.9 && g[1] < 1.9,
        "gaps {g:?}: expected about 1 s and 1 s, not 1 s then 2 s"
    );
}
