# surfaceant-client

Let a program on your machine be reached from the internet without opening a port. This client keeps one outbound
WebSocket to a SurfaceAnt relay; every request the relay receives for your channel is replayed to your
program over plain HTTP on this machine, with its body and signature header intact (the client sets `Host` and `Content-Length` itself). Your program checks the sender's signature itself.

Needs Rust 1.89 or newer (`rustc --version`).

## Try it in one command (no account, no network, no relay of your own)

```sh
git clone https://github.com/ThinkersJournal/surfaceant && cd surfaceant
cargo run -p surfaceant-client --example hello
```

The first build compiles all the dependencies (`cargo tree` lists them) and takes a minute or more with no progress message before the output appears; it has not hung.

It starts a stand-in relay and a stand-in program inside one process and prints:

```text
protocol version 1
your program got: POST /hook HTTP/1.1
with body: hello from the relay
event 1 delivered, program answered Some(200)
client stopped: done: demo finished
```

## Use it

In a new project (not inside the clone above; `cargo add` takes the crate from crates.io):

```sh
cargo new myapp && cd myapp
cargo add surfaceant-client
cargo add tokio --features rt-multi-thread,macros
```

```rust,no_run
use surfaceant_client::{Config, run};

#[tokio::main]
async fn main() {
    let cfg = Config {
        relay: "wss://relay.example".into(),          // your relay; ws:// is accepted only to a loopback address
        channel_id: "your-channel-id".into(),          // from whoever runs the relay
        token: std::env::var("SURFACEANT_TOKEN").expect("set SURFACEANT_TOKEN"), // keep it out of source control
        target: "http://127.0.0.1:8080".into(),        // your program
    };
    let why = run(cfg, |event, status| println!("event {} -> {status:?}", event.seq)).await;
    eprintln!("stopped: {why}");
}
```

You need a relay, a channel id and a token: the channel id and token come from whoever runs the relay (there is no public relay yet; to run your own see [`docs/DEPLOY.md`](https://github.com/ThinkersJournal/surfaceant/blob/main/docs/DEPLOY.md)). Export the token as `SURFACEANT_TOKEN` before `cargo run` (PowerShell: `$env:SURFACEANT_TOKEN="your-token"`).

The callback runs only when an event arrives, with the `Event` (`event.seq` is an `i64`) and the HTTP status your program answered, an `Option<u16>`:

- `Some(status)`: your program answered with that status.
- `None`: only for a delivery id this `run` has already handled. The client remembers the last 1024 in memory, so a restarted process forgets them and an event can reach your program again: tolerate repeats, by delivery id. That event is acknowledged again without being resent.
- No callback at all when your program cannot be reached: the client drops the relay connection and reconnects after the pause.

A relay that cannot be reached (this includes a certificate your roots do not trust, with `run_with_roots` too) is retried for ever, a refusal with HTTP 401 or 410 included: `run` and `run_with_roots` do not return and nothing prints, so check the relay URL and your network if it stays silent.

`run` reconnects with a growing pause (1, 2, 4 ... up to 60 seconds; once the client has acknowledged an event, the pause starts over at 1 second after each loss; a failed connect never ends it) until the relay tells it to stop, then returns the reason as a `String`. Delivery is at-least-once:
an event is acknowledged once your program has answered with any HTTP status (a 404, a 500 or a 503 counts, as a 200 does; no status changes what the client does next); if it cannot be reached (this includes no answer within 30 seconds; that limit is fixed, not configurable, and counts the same as a program that cannot be reached) the relay replays the
event after the next connect. The relay keeps an event for 5 minutes by default (its operator can change that); the client has no retry count. Running a relay means deploying the Worker in this repository to your own Cloudflare account, or running the `surfaceant-relay` server; the steps are in [`docs/DEPLOY.md`](https://github.com/ThinkersJournal/surfaceant/blob/main/docs/DEPLOY.md). A delivery id the client has already handed over is not sent to your program again; the callback still runs for it, with status `None`. A connect the relay refuses (a wrong token is refused with HTTP 401, a disabled channel with 410) is retried like an unreachable relay, so a wrong token looks the same as a relay that is down; if the relay accepts the connection and then sends an error frame (for example, the channel was disabled), `run` returns its reason; a `ws://` relay that is not on loopback stops with a message that says to use `wss://`.

### Types and setup

Everything the examples above rely on, as a program that compiles (`cargo test --doc` builds it):

```rust,no_run
use std::sync::atomic::{AtomicU64, Ordering};
use surfaceant_client::{Config, Error, ExtraRoots, run_with_roots};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let cfg = Config {
        relay: "wss://relay.example".into(),
        channel_id: std::env::var("MY_CHANNEL_ID")?, // the crate reads no environment variable itself; the names are yours
        token: std::env::var("MY_TOKEN")?,
        target: "http://127.0.0.1:9000".into(),
    };
    let roots = ExtraRoots::from_pem(&std::fs::read("my-ca.pem")?)?; // relative to the working directory
    let seen = AtomicU64::new(0); // the callback is a shared `Fn`: keep state in atomics or a `Mutex`
    let why: String = run_with_roots(cfg, roots, |event, status| {
        let n = seen.fetch_add(1, Ordering::Relaxed) + 1;
        println!("#{n} seq {} id {} -> {status:?}", event.seq, event.delivery_id);
    })
    .await;
    eprintln!("stopped: {why}");
    Ok(())
}
```

- `Config` has exactly the four public `String` fields shown, no others and no `Default`; it is `Clone`, and its `Debug` hides the token. `relay` is a bare `wss://host` (a `ws://` loopback relay may carry a port, such as `ws://127.0.0.1:8787`).
- The callback is `impl Fn(&Event, Option<u16>) + Sync`: an ordinary synchronous closure called once per event, with the `Event` borrowed. `Event` has `seq: i64`, `delivery_id`, `received_at`, `method`, `path_suffix`, `query` (all `String`), `headers: Vec<(String, String)>` and `body_b64: String` (the raw body in standard, padded base64). `Event` is `Debug` and `Clone`, so `{event:?}` prints it. `headers` holds `(name, value)` text pairs: names are in lower case, a repeated header appears once per value in the order sent, and hop-by-hop headers such as `host` and `connection` are not forwarded. `Event`, `Config` and `ExtraRoots` are `Send` and `Sync`. `delivery_id` is the first non-empty `X-GitHub-Delivery`, `X-Delivery-Id` or `Idempotency-Key` header of the request, or a random 32-character lowercase hex string when it has none; `received_at` is when the relay stored the event, in UTC, RFC 3339 (such as `2026-12-26T05:55:49.123Z`). For slow work, hand the event to a channel and return.
- `run` and `run_with_roots` return a `String`. `Error` is `Box<dyn std::error::Error + Send + Sync>`, so `?` converts I/O errors and `main` can return `Result<(), Error>`. `Error` is an alias for a boxed error, so it is neither `Clone` nor something to match on. `ExtraRoots::from_pem` takes `&[u8]` and returns `Result<ExtraRoots, Error>`; `ExtraRoots` is `Clone` and `Debug`.
- tokio: `rt-multi-thread` and `macros` are for your own `#[tokio::main]`; any tokio 1.x works. `ExtraRoots` and `run_with_roots` exist with either TLS provider.

More corners, each read from the client's code:

- An event the relay sends again because your program could not be reached the first time reaches the callback like any other, with `Some(status)`; only an event that already got through once (same delivery id) arrives as `None`. The status is whatever HTTP status your program answered; a 200, a 404, a 500 and a 503 each arrive as themselves (tested). The callback runs after delivery and before the acknowledgement is sent.
- "The relay tells it to stop" means an error frame, and the `String` is the relay's `code: message` (the demo above stops with `done: demo finished`). That holds for `run` and `run_with_roots` alike. A channel already disabled when you connect is refused with 410 before any frame and is retried silently, so only a channel disabled while you are connected ends `run`.
- A program that cannot be reached gives no acknowledgement, so until the client has acknowledged its first event the pause keeps growing as above.
- `ExtraRoots::from_pem` reads every `CERTIFICATE` block and skips the other blocks; it is an error if there is none or one is not a usable root.

### A relay with a certificate from your own CA

`run` trusts the public certificate authorities only (the Mozilla root set bundled in the crate through `webpki-roots`, not your operating system's store). To also trust your own, pass its certificate to `run_with_roots`
instead; the public authorities stay trusted, `my-ca.pem` may hold one or several certificates (a CA or the server's own self-signed certificate), and the server certificate and host name are still verified.

```rust,no_run
# use surfaceant_client::{Config, Error, ExtraRoots, run_with_roots};
# async fn demo(cfg: Config) -> Result<(), Error> {
let roots = ExtraRoots::from_pem(&std::fs::read("my-ca.pem")?)?;
let why = run_with_roots(cfg, roots, |event, status| println!("event {} -> {status:?}", event.seq)).await;
# eprintln!("stopped: {why}");
# Ok(())
# }
```

### Choosing the TLS crypto provider

The client uses `ring` by default. Turn on the `aws-lc-rs` feature to use `aws-lc-rs` instead:

```toml
surfaceant-client = { version = "0.3", default-features = false, features = ["aws-lc-rs"] }
```

The difference, read from rustls 0.23.49's own documentation: only the `aws-lc-rs` provider offers the post-quantum
hybrid key exchange `X25519MLKEM768`, and `aws-lc-rs` needs a C toolchain at build time (cmake and a C compiler, see
its requirements page), where `ring` does not. If both features are on (Cargo adds features up), `aws-lc-rs` wins. An
application that installs its own rustls provider first keeps it. CI builds and tests both choices.

## Where to look for what is not here

`run` and `run_with_roots` are `async fn`s: call them from a Tokio runtime. How the relay stores and replays events, and how to deploy one, is in [`docs/DESIGN.md`](https://github.com/ThinkersJournal/surfaceant/blob/main/docs/DESIGN.md) and [`docs/DEPLOY.md`](https://github.com/ThinkersJournal/surfaceant/blob/main/docs/DEPLOY.md). The client does not check webhook signatures: it passes headers such as `X-Hub-Signature-256` to your program, which checks them. The names of the `delivery_id` headers match without regard to case.

In short, what this crate does not do: it checks no webhook signatures, it has no public relay to point at, it does not use the operating system's certificate store (only the bundled public roots and the ones you pass to `run_with_roots`), its 30-second wait for your program is fixed, its callback is synchronous, and `Config` has no `Default`.

## Status

Pre-1.0: a breaking change raises the second number. The relay is a Cloudflare Worker in the same repository; there is no
public relay yet, so today you run your own (`docs/DEPLOY.md`). Minimum Rust: 1.89. Licensed under either of Apache-2.0
([`LICENSE-APACHE`](https://github.com/ThinkersJournal/surfaceant/blob/main/LICENSE-APACHE)) or MIT ([`LICENSE-MIT`](https://github.com/ThinkersJournal/surfaceant/blob/main/LICENSE-MIT)), at your option.
