# First-release readiness (a check, not a publish)

Asked by pm-ants 2026-12-02 (PM GO). **`surfaceant-proto` and `surfaceant-client` are published on crates.io; the edge, the Worker and the root crate are not. No relay is public. The sections below record the readiness check as measured before the release.**
Facts only; anything not run is marked UNVERIFIED. Measured on branch `first-release-readiness` (on `origin/main` 2e564d3,
0.1.2, plus this PR as 0.1.3), rustc 1.99.1 stable, Windows 11, 2026-12-02. Format follows cpufish `docs/FIRST-RELEASE.md`.

**What would ship:** `surfaceant-proto` then `surfaceant-client` (the client depends on the proto crate). The root `surfaceant`
crate stays the 0.0.0 name reservation (no API). `surfaceant-edge` (VPS DNS server) and `surfaceant-worker` (Cloudflare Worker)
are services, not libraries, and stay unpublished.

## 1. README hello-world and the fresh-eyes trial
- **PASS.** `crates/surfaceant-client/README.md` opens with a one-command hello-world (`cargo run -p surfaceant-client --example hello`:
  an in-process stand-in relay plus stand-in program, no account or network) and the output it prints. The README is the crate's
  rustdoc (`#![doc = include_str!(...)]`), so its Rust block is compiled by `cargo test` (doc-test, 1 passed). CI `test` job runs the
  example and fails if any line of the README's output block is not printed by it.
- **Fresh-eyes trial (EXPECTATIONS 6.24): see section 8.**

## 2. Licences and NOTICE
- `LICENSE-MIT` and `LICENSE-APACHE` at the root, now also in `surfaceant-proto/` and `surfaceant-client/` (byte copies of the root files).
  Apache-2.0 text is the canonical one (0.0.22, sha256 cfc7749b...).
- **No `NOTICE` file**, none needed: no third-party file is vendored in a publishable crate (the crates hold our own source only). `docs/NOTICE-AND-TERMS.md` is the service abuse/terms draft, not a licence NOTICE.
- `cargo package -p surfaceant-proto --list`: `Cargo.toml`, `Cargo.lock`, `LICENSE-*`, `README.md`, `src/lib.rs`. The client's package list could not be read
  while `surfaceant-proto` was unpublished (cargo resolves the version from crates.io). Both crates are now published (0.1.6) and
  build from crates.io in a scratch project (2026-12-04).

## 3. Metadata
`surfaceant-proto` and `-client`: version (workspace, 0.1.3), edition 2024, rust-version 1.89, `MIT OR Apache-2.0`, repository, description,
`readme`, `keywords = [webhook, tunnel, relay]`, `categories = [network-programming]` (the keywords/categories match the 0.0.0 placeholders).
The client's description was a stale "skeleton" line; replaced.

## 4. MSRV
Declared 1.89. New CI job `msrv (1.89)`: `cargo check --locked --workspace --exclude surfaceant-worker --all-targets`. Run by hand: passes on 1.89.
**The Worker is excluded:** workers-rs 0.9.0 requires rustc 1.91 (the 1.89 check refuses `worker`, `worker-macros`, `worker-sys`); it is a wasm service, not published.
Not measured: how far below 1.89 `surfaceant-proto`/`-client` alone build (the declared 1.89 comes from the edge's rusqlite; a lower number for the two libraries is a PM call).

## 5. No path or git dependencies
`git grep` of dependency tables with `path =`/`git =`: 2 hits, both `surfaceant-proto` (client, with `version = "0.1.3"`; worker, unpublished, no version). 0 hits name another repo.
`Cargo.lock`: 217 crates.io registry sources, 0 `git+`, 222 packages (the 5 without a source are our workspace members).
**Latest-version check** (crates.io API `max_stable_version`, 2026-12-02, every direct dependency): current: base64 0.23.1, serde 1.0.229, serde_json 1.0.154,
futures-util 0.3.34, tokio 1.54.1, rustls 0.23.46, tokio-tungstenite 0.30.0, hmac 0.13.0, rcgen 0.14.10, tokio-rustls 0.26.6, async-trait 0.1.92, rusqlite 0.43.0,
ed25519-dalek 3.0.0, worker 0.9.0, subtle 2.6.1, getrandom 0.4.3. **Behind, now moved on this branch:** sha2 0.11.1 to 0.11.3 (client dev-dep, worker), hickory-proto and
hickory-server 0.26.3 to 0.26.4 (edge; needed `TXT::new` to `TXT::try_new`, deprecated in 0.26.4; a TXT string over 255 bytes now drops the record instead of being accepted).
Transitive: cargo reports 13 unchanged dependencies behind latest (held back by the 1.89 MSRV resolver; not investigated: UNVERIFIED). `cargo deny check`: advisories, bans, licenses, sources ok.

## 6. Yank policy
Written in `CHANGELOG.md` (0.1.3): yank only for a correctness bug that silently gives wrong results, a security problem, or a licence/provenance error; an ordinary bug is fixed forward;
each yank is recorded with reason and fixing version. Portfolio basis: CireSnave 2026-10-11, EXPECTATIONS 6.11 (*"We can always yank anything that is wrong after the fact."*).

## 7. Crate names
Read on crates.io 2026-12-02: `surfaceant` and `surfaceant-client` exist (0.0.0 placeholders, created 2026-10-31); **`surfaceant-proto` returns "does not exist"**. The client
cannot publish until `surfaceant-proto` is published, so the PM publishes proto first (or reserves it). `surfaceant-edge` and `surfaceant-worker` are also unreserved (not planned to publish).

## 8. Fresh-eyes trial
**Run, passed** (Sonnet subagent, README only, 2026-12-02): hello-world output matched the README line for line; the integration snippet compiled unchanged. Report and the four friction points (all
fixed in the README afterwards, not re-trialled) are in [`FIRST-RELEASE-TRIAL.md`](FIRST-RELEASE-TRIAL.md). Substitutions: local clone for the GitHub URL, `cargo add --path` for crates.io. Open: no public relay,
so end-to-end use needs the reader's own relay.
