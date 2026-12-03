# surfaceant-proto

The wire frames of the SurfaceAnt relay protocol (events mode), shared by the relay Worker and
[`surfaceant-client`](https://crates.io/crates/surfaceant-client). You normally want the client, not this crate.

Every frame is one JSON object in one WebSocket text frame, tagged by `type`:

```rust
use surfaceant_proto::{Frame, PROTOCOL_VERSION};

let text = Frame::Ack { seq: 7 }.to_text();
assert_eq!(Frame::from_text(&text).unwrap(), Frame::Ack { seq: 7 });
assert_eq!(PROTOCOL_VERSION, 1);
```

Pre-1.0: a breaking change raises the second number. Minimum Rust: 1.89. Licensed under either of Apache-2.0
([`LICENSE-APACHE`](LICENSE-APACHE)) or MIT ([`LICENSE-MIT`](LICENSE-MIT)), at your option.
