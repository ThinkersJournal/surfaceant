# Changelog

Versions are allocated by the portfolio PM at merge time; one version covers every crate in the workspace.

## 0.3.9 - 2026-12-29 (allocated by pm-assist; not breaking)

- `surfaceant-front` removes the `Domain` attribute from every `Set-Cookie` header it sends, so any cookie is host-only (`docs/DESIGN-VPS-EDGE.md` 8.1). Not deployed.
- Worker on `worker` / `worker-build` 0.10.0 (its entry is now `build/index.js`; an abort of the wasm instance now discards the isolate). Other dependencies on their latest releases; `vite` stays held on 8.3.x (on 8.4.6 the Worker tests still cannot load the `.wasm` file).

## 0.3.8 - 2026-12-28 (allocated by pm-assist; tests and docs, not breaking)

- EasyAnts card, client README facts, and tests for them. No change to the client source.

## 0.3.7 - 2026-12-27 (allocated by pm-assist; tests and docs, not breaking)

- README event types, client and relay tests, worker tests.

## 0.3.6 - 2026-12-26 (allocated by pm-assist; tests and docs, not breaking)

- Client tests for config and delivery, README claims census, a Rust dependency spike (not published). No change to the client source.

## 0.3.5 - 2026-12-25 (allocated by pm-assist; additive, not breaking)

- `surfaceant-client`: `deliver` now returns as soon as the status line is complete, without waiting for the connection to close.
- `surfaceant-client`: new non-default `aws-lc-rs` feature selects the `aws-lc-rs` TLS provider (post-quantum `X25519MLKEM768`, needs a C toolchain) instead of `ring`, which stays the default. Additive, not breaking.

## 0.3.4 - 2026-12-24 (allocated by pm-assist; dependency updates, not breaking)

- Dependencies on their latest releases: `rusqlite` 0.44.0 (edge and relay), `rustls` 0.23.49, `tokio` 1.55.0 and the rest of `Cargo.lock`; declared minimums raised to match. The Worker test packages (`wrangler`, `vitest`, `typescript`, Cloudflare types and plugin) and the CI actions `checkout` 7.0.1 and `setup-node` 7.2.0. Minimum Rust is unchanged (1.89). `spike/` test folders: same test packages, which takes `vite` past GHSA-p4f5-76q4-ffq7. `vite` is held on 8.3.x in `worker/` and `spike/rust/` (an `overrides` entry): under 8.4.5 the Worker tests cannot load the `.wasm` file.

## 0.3.3 - 2026-12-17 (allocated by pm-assist; CI only; not breaking)

- CI: the `deny` job's cargo-deny action is repinned to the composite action's fixed defaults (`--all-features`, the Docker action's argument order).

## 0.3.2 - 2026-12-11 (allocated by pm-assist; not breaking)

- `surfaceant-client`: opt-in extra trusted roots for a relay with a certificate from your own CA (`ExtraRoots::from_pem`, `run_with_roots`, `session_with_roots`). `run` still trusts the public roots only, and verification cannot be turned off.

## 0.3.1 - 2026-12-10 (allocated by pm-assist; not breaking)

- `Cargo.lock`: `p521` 0.14.1 (RUSTSEC-2026-0662, reached through `hpke`), `serde` 1.0.230 (1.0.229 is yanked), `serde_json` 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650).

## 0.3.0 - 2026-12-07 (allocated by pm-assist; **Breaking** for the unpublished edge crate only)

- edge: `surfaceant-front` ends a connection whose client takes no byte for 60 s, and an upgraded (WebSocket) connection with no traffic for 120 s. **Breaking** for library callers of the unpublished edge crate: `FrontConfig` has two new fields.
- relay: tested behind the front over TLS (throwaway certificate).

## 0.2.0 - 2026-12-06 (allocated by pm-assist; **Breaking** for the unpublished edge crate only)

- edge: `surfaceant-front` is now an HTTP/1.1 proxy: per-source request limit (`429`), idle and request timeouts, and `/admin` refused unless `--allow-admin`. WebSocket upgrades pass through.
- edge: `surfaceant-edge --acme-cert-group-read` stores the certificate and key file as 0640 (default stays 0600), for a front running as another user.
- edge: alerts (failed renewal, unusable replaced certificate) go through an `AlertSink` interface; the only real sink writes the `ALERT` log line. **Breaking** for library callers of the unpublished edge crate: `certstore::store`, `certstore::renew_once` and `FrontConfig` take new arguments.

## 0.1.8 - 2026-12-06 (allocated by pm-assist; not breaking)

- edge: issue our apex and wildcard certificate by DNS-01 through our own DNS server (`surfaceant_edge::acme`), tested against Pebble only (DESIGN-VPS-EDGE slice 4, first part).
- edge: renewal of that certificate (`surfaceant-edge --acme-directory`), and `surfaceant-front`, the TLS front before the relay. Local only.
- edge: fix `_acme-challenge.<apex>` answering NXDOMAIN while a challenge was live.

## 0.1.7 - 2026-12-05 (allocated by pm-assist; not breaking)

- `surfaceant-relay` (new, unpublished): the relay as our own server, with the Worker's routes and limits on SQLite, `/admin/usage`, encrypted registry backups and restore (DESIGN-VPS-EDGE slice 3). Local and fixtures only; nothing is deployed.
- `surfaceant-logic` (new, unpublished): the relay logic shared with the Worker, moved from `worker/src/logic.rs`.
- edge: `registry.db` gains a `channels` table; in registry mode without a snapshot inbox it now writes the daily usage-log row.

## 0.1.6 - 2026-12-04 (allocated by pm-assist; example only; not breaking)

- `surfaceant-client`: the `hello` example fails with a message when the connection closes before the end of the request head.

## 0.1.5 - 2026-12-04 (allocated by pm-assist; publishable libraries; not breaking)

- `surfaceant-proto` and `surfaceant-client`: the two library crates are publishable.

## 0.1.4 - 2026-12-04 (allocated by the gate; CI only)

- CI: the README hello-world step is bounded at 10 minutes.

## 0.1.3 - first-release readiness (version carried by the lane; pm-assist allocates; not breaking)

- `surfaceant-client` and `surfaceant-proto`: crate READMEs (the client's has a one-command hello-world, `cargo run -p surfaceant-client --example hello`, run and compared with the README in CI), `readme`/`keywords`/`categories`, licence files in each crate, the README is the crate documentation (its Rust example is compiled by `cargo test`). `surfaceant-client` depends on `surfaceant-proto` with a version as well as a path. CI: an MSRV job on 1.89. Dependencies: `sha2` 0.11.3, `hickory-proto` and `hickory-server` 0.26.4. Nothing is published; `publish = false` stays until the PM lifts it. See `docs/FIRST-RELEASE.md`.
- **Yank policy:** a version is yanked only for a correctness bug that silently gives wrong results (for example an event delivered altered, dropped without being acknowledged-as-delivered, or delivered to the wrong target), a security problem, or a licence or provenance error; an ordinary bug is fixed forward in a patch release. Each yank is recorded here with the reason and the fixing version.

## 0.1.2 - 2026-12-02 (allocated by pm-assist; lock only: curve25519-dalek 5.0.0 to 5.1.0 for RUSTSEC-2026-0620; no code change; not breaking)

- Dependencies: `Cargo.lock` takes `curve25519-dalek` 5.1.0, the patched version. No source or API change.

## 0.1.1 - 2026-11-26 (allocated by pm-assist; CI only: portfolio workflow pinned to coderipper 467fd259, 0.48.1; no code change; not breaking)

## 0.1.0 (snapshot carrier; this release also ships the 0.0.20 to 0.0.22 entries and the breaking entry below; allocated by pm-assist 2026-11-23)

- edge: the snapshot carrier (`carrier.rs`, `DESIGN-VPS-EDGE.md` section 9). Framed TCP, not HTTP: the ed25519 signature is the trust and WireGuard is only access control. A serves the current snapshot file (`--snapshot-serve <addr:port> --snapshot-file <path>`, 8 connections max, 10 s per step); B pulls each reload tick (`--snapshot-pull <addr:port>`, 30 s timeout, sends its last sequence, gets bytes only if newer, size-capped) into the existing inbox, where `ingest` verifies and installs. A client that is not ours gets the connection closed with no reply. 2 tests (newer-only delivery verified on B; oversized reply, dead peer, wrong protocol). Nothing is deployed.

## 0.0.22

- edge: slice 2, snapshot to box B (`DESIGN-VPS-EDGE.md` sections 1.1 and 9). New `snapshot.rs`: ed25519-signed registry snapshot (`VACUUM INTO` copy, `SASNAP1` format, sequence number against rollback, SQLite integrity check, atomic rename install; B holds only the public key); 3 tests. `service.rs` `ingest` and `main.rs --snapshot-inbox <file> --snapshot-pubkey <hex>`: each reload tick installs a waiting snapshot into `registry.db` before reloading, consumes the inbox file whether accepted or refused, and keeps the registry in place on a refusal (1 test: install, replay, wrong key). The carrier that writes the inbox (HTTP over WireGuard, A serves and B polls) is NOT built. Also: `ANY` answered as RFC 8482 `HINFO`, four named tests from the real-export diff, `examples/zone_diff.rs` (refuses relative owners unless `--assume-absolute-owners`) with the real-export results in `DESIGN-VPS-EDGE.md` section 9 (export read from a path, not in the repo). Nothing of the edge is deployed.
- licence: `LICENSE-APACHE` replaced with the canonical Apache-2.0 text (sha256 cfc7749b..., equal to apache.org and PersistAnt's copy); licence text only, no scope change (pm-ants apache-text-fix).

## 0.0.21

- edge: slice 2 continued (`DESIGN-VPS-EDGE.md` section 9, item 2). New `registry.rs` (SQLite `registry.db` via rusqlite 0.43 bundled, plus the daily `usage_log` table and `record_usage`; MSRV raised to 1.89 to take it), `rate.rs` (per-source UDP token bucket: over-limit queries are dropped, not refused; IPv6 keyed by /64; TCP is not limited), `service.rs` and `main.rs --registry` (answers from a hot-swapped `Synth`, reloaded every N seconds, the last good copy kept if a reload fails; bind retry for Windows excluded ports). Tests: registry (3), rate (3), real-socket tests for the 1232-byte UDP cap with truncation, rate limiting and an idle TCP connection closed after `TCP_IDLE` (5 s); `TCP_MAX_CONNECTIONS` (4096) is now a named constant. Still not done: snapshot to box B, the real-export comparison and the Cloudflare diff (wait for the export), nothing of slices 1 and 2 is deployed.

## 0.0.20

- edge: slice 2 (part), per-query answer synthesis instead of a zone file (`DESIGN-VPS-EDGE.md` sections 1.1 and 9). `synth.rs` is a pure decision function over registry data (registered users at any depth, reserved names, suspended and unknown names NXDOMAIN, `_acme-challenge` TXT from a live table, minimal `ANY`, `REFUSED` out of zone); `handler.rs` is a hickory `RequestHandler` that answers from it (AA, SOA in authority, EDNS payload advertised at most 1232); `bind_both` serves any handler on UDP and TCP. Tested with 8 unit tests and a real-socket test over the made-up FIXTURE zone `fixture.test`; this removes the wildcard-at-any-depth difference from the file store for synthesised names. Not yet: the SQLite `registry.db`, RRL and TCP caps, a test of a reply over 1232 bytes, snapshot to box B, the usage-log table, `main.rs` wiring; the real-export comparison and Cloudflare diff still wait for the export. CHANGELOG 0.0.19: the breaking client `ws://` change is now the first line (PM request on #18).

### Breaking entry shipped in 0.1.0 (formerly numbered 0.0.19)

- **BREAKING (pre-0.1, client): `ws://` is accepted only when the relay host resolves to loopback.** Any other `ws://` relay now stops the client with an error naming the rule; use `wss://` (certificate validated, unchanged). The host is resolved once, every answer must be loopback (`127.0.0.0/8`, `::1`), and the client connects to that checked address. `Config::relay` doc updated, `check_ws_addrs` exported, tests in `crates/surfaceant-client/tests/relay_scheme.rs` (CireSnave 2026-11-17, secure protocols only; PM ruling LOOPBACK-ONLY).
- edge: new crate `surfaceant-edge`, slice 1 of `DESIGN-VPS-EDGE.md` section 9: `hickory-server` 0.26.3 serving one zone from a standard master file on UDP and TCP (`--origin`, `--zone-file`, `--bind`). Tested over real sockets against made-up FIXTURE zones (`fixture.test`, `nowild.test`; not the real export): apex SOA/NS/A/CAA, a named record beating the wildcard, NODATA, NXDOMAIN, TCP, truncation to TCP, `REFUSED` out of zone. **Finding:** hickory's file store matches the apex wildcard at any depth (not RFC 4592), pinned by a test; the real-export comparison and the diff against Cloudflare wait for the export. Not yet: RRL, EDNS 1232 cap, `ANY` handling (CI is workspace-wide, so the crate is already covered). docs: `DESIGN-VPS-EDGE.md` section 10 "Direct mode" (PM task): user `AAAA`/health-checked `A` with the relay as fallback, what clients do (curl and Python measured, others UNVERIFIED), user-side prerequisites, security rules for a user-controlled address, privacy opt-in recommendation, build order; fixture gains a two-`A` name and a test. docs: section 3.6 secure-protocols-only rule (CireSnave 2026-11-17): no plain-HTTP listener, port 80 closed and removed from the firewall list, no redirect, DNS-01 only; `NOTICE-AND-TERMS.md` term 7.

## 0.0.18

- docs: `DESIGN-VPS-EDGE.md` interim-until-PSL (PM task, CireSnave 2026-11-17): section 8.1 interim isolation (events/named users only, `Set-Cookie` `Domain` strip rule and test, passthrough waits, surface-mode gate kept), section 3.5 certificates before the entry (rate-limit request, Google Trust Services fallback read from its own page, ZeroSSL/SSL.com unverified), section 8.2 day-one usage log.

## 0.0.17

- docs: `docs/DESIGN-VPS-EDGE.md` (board 457, option F): `thinkersjournal.net` on two VPS nameservers; authoritative DNS (hickory-server), the relay re-hosted as a server on the same wire protocol, our own wildcard and per-user wildcard TLS with SNI passthrough, user page, backups and restore, cutover and rollback, Public Suffix List, build order. Supersedes option (e) of `DESIGN-SUBDOMAINS.md`.

## 0.0.16

- docs: DESIGN-SUBDOMAINS.md option (e), one delegated child zone on two VPS nameservers, with the delegation facts (verified/UNVERIFIED); option (d) corrected with the NS and zone-record limits. Live smoke result recorded in DEPLOY.md, ROADMAP row 4 (done) and README; CPU/cold start still not measured.

## 0.0.15

- client: select the rustls `ring` crypto provider explicitly, so a `wss://` connection no longer panics (found by the live smoke run); test added. DEPLOY.md: secret custody and rotation, TLS note, CPU is read from the dashboard. docs: DESIGN-SUBDOMAINS.md gains "Nested names and where TLS ends" (facts marked verified/UNVERIFIED, options a-d, recommendation).

## 0.0.14

- docs: board 447 rulings recorded (`docs/ROW5-DECISIONS.md`), draft notice and terms (`docs/NOTICE-AND-TERMS.md`), subdomain design note with options A/B/C (`docs/DESIGN-SUBDOMAINS.md`); ROADMAP row 5 -> review.

## 0.0.13

- relay: optional per-service abuse contact on channel provisioning (`POST /admin/channels` body `{"abuse_contact": email-or-https-url}`), read back with admin-only `GET /admin/channels/<id>`; malformed is 400 (board 447).

## 0.0.12

- relay: buffer TTL 24 h -> 5 minutes (`BUFFER_TTL_SECONDS` = 300; board 447). **Behaviour change:** an event for an offline service is dropped after 5 minutes; an online service still receives it at once.
- README rewritten: no longer a placeholder; states "built, not deployed, UNVERIFIED live".

## 0.0.11

- client: `Config` no longer prints its connection token through `Debug` (CodeRipper SEC-012); test added.
- SPDX headers on every source file (SUP-016); `Channel` documented (MOD-001).

## 0.0.10

- CI: move the shared portfolio workflow to CodeRipper 0.47.5 (`c72a6e0`). The rule-id migration found nothing to rename.
- docs: `docs/ROW5-DECISIONS.md` records the board numbers (447 for items 1-5, 445 for item 6).

## 0.0.9

- docs: ROADMAP row statuses refreshed.

## 0.0.8

- docs: abuse, privacy and terms decision items (`docs/ROW5-DECISIONS.md`).

## 0.0.7

- Deploy script, runbook and live smoke test (`deploy/deploy.sh`, `docs/DEPLOY.md`, `examples/smoke.rs`); `workers_dev` off, observability on.

## 0.0.6

- `surfaceant-client` (connect, replay, ack, reconnect) and the end-to-end example; CI job `e2e`.

## 0.0.5 and earlier

- Rust Worker: channel Durable Object, HMAC channel ids, caps, admin provisioning; `surfaceant-proto`; design note; language spike.
