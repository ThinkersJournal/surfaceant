# surfaceant-client

Let a program on your machine be reached from the internet without opening a port. This client keeps one outbound
WebSocket to a SurfaceAnt relay; every request the relay receives for your channel is replayed, untouched, to your
program over plain HTTP on this machine. Your program checks the sender's signature itself; the relay never holds your secret.

Needs Rust 1.89 or newer (`rustc --version`).

## Try it in one command (no account, no network)

```sh
git clone https://github.com/ThinkersJournal/surfaceant && cd surfaceant
cargo run -p surfaceant-client --example hello
```

The first build compiles about 75 crates and takes a minute or more with no progress message before the output appears; it has not hung.

It starts a stand-in relay and a stand-in program inside one process and prints:

```text
protocol version 1
your program got: POST /hook HTTP/1.1
with body: hello from the relay
event 1 delivered, program answered Some(200)
client stopped: done: demo finished
```

## Use it

In a new project (not inside the clone above):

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

You need a relay, a channel id and a token: the channel id and token come from whoever runs the relay (there is no public relay yet; to run your own see [`docs/DEPLOY.md`](https://github.com/ThinkersJournal/surfaceant/blob/main/docs/DEPLOY.md)). Export the token as `SURFACEANT_TOKEN` before `cargo run` (PowerShell: `$env:SURFACEANT_TOKEN="your-token"`). The callback runs only when an event arrives, with the `Event` (`event.seq` is an `i64`) and the HTTP status your program answered (`Option<u16>`; `None` only for a delivery id this `run` has already handled (the client remembers the last 1024 in memory, so a restarted process forgets them and an event can reach your program again: tolerate repeats, by delivery id), which is acknowledged again without being resent; a program that cannot be reached gives no callback: the client drops the relay connection and reconnects after the pause). A relay that cannot be reached (this includes a certificate your roots do not trust, with `run_with_roots` too) is retried for ever: `run` and `run_with_roots` do not return and nothing prints, so check the relay URL and your network if it stays silent.

`run` reconnects with a growing pause (1, 2, 4 ... up to 60 seconds; once the client has acknowledged an event, the pause starts over at 1 second after each loss; a failed connect never ends it) until the relay tells it to stop, then returns the reason as a `String`. Delivery is at-least-once:
an event is acknowledged once your program has answered with any HTTP status; if it cannot be reached the relay replays the
event after the next connect. A delivery id the client has already handed over is not sent to your program again; the callback still runs for it, with status `None`. A connect the relay refuses (a wrong token is refused with HTTP 401, a disabled channel with 410) is retried like an unreachable relay, so a wrong token looks the same as a relay that is down; if the relay accepts the connection and then sends an error frame (for example, the channel was disabled), `run` returns its reason; a `ws://` relay that is not on loopback stops with a message that says to use `wss://`.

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

## Status

Pre-1.0: a breaking change raises the second number. The relay is a Cloudflare Worker in the same repository; there is no
public relay yet, so today you run your own (`docs/DEPLOY.md`). Minimum Rust: 1.89. Licensed under either of Apache-2.0
([`LICENSE-APACHE`](https://github.com/ThinkersJournal/surfaceant/blob/main/LICENSE-APACHE)) or MIT ([`LICENSE-MIT`](https://github.com/ThinkersJournal/surfaceant/blob/main/LICENSE-MIT)), at your option.
