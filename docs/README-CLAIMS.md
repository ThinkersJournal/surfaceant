# README claims census (surfaceant-client)

One row per behaviour sentence of `crates/surfaceant-client/README.md`: the test that proves it, or how it was checked by hand, or UNTESTED. Tests were matched by name, not re-run per row. Rows 3 and 6 of an earlier numbering were removed from the README.

| # | Claim | Evidence |
|---|---|---|
| 1 | keeps one outbound WebSocket | TEST: ws_to_loopback_completes_a_real_websocket_handshake_and_sends_hello |
| 2 | replayed over plain HTTP, body and signature intact, Host/Content-Length set by client | TEST: local_request_keeps_signature_and_drops_framing_headers; deliver_sends_exact_bytes_and_reads_status |
| 4 | Rust 1.89 | TEST: CI job msrv (1.89) |
| 5 | hello command and its 5 printed lines | TEST: CI test job README hello-world step |
| 7 | Use-it snippet compiles | TEST: doctest line 38 |
| 8 | ws:// only to loopback; non-loopback stops naming wss | TEST: relay_scheme: ws_to_a_public_address_is_refused_naming_the_rule, every_resolved_address_must_be_loopback, a_lookalike_name_does_not_pass_on_its_string, loopback_addresses_are_accepted |
| 9 | callback status is Option<u16> | TEST: doctests compile |
| 10 | run does not return while the relay is unreachable (retries for ever) | TEST: delivery: the_pause_grows_while_nothing_has_been_acknowledged (run loops, never returns) |
| 11 | pause 1,2,4..60 s | TEST: tests::backoff_doubles_caps_and_resets |
| 12 | pause restarts at 1 s once an event was acknowledged; grows until the first ack | TEST: delivery: the_pause_grows_... and the_pause_starts_over_once_an_event_was_acknowledged |
| 13 | a failed connect never ends the session (Retry) | TEST: a_refused_connect_is_retried_not_stopped; tls.rs wss_connect_reaches_the_tls_handshake_without_panicking |
| 14 | run returns the relay's code: message | TEST: an_error_frame_after_the_upgrade_stops_with_the_relays_reason |
| 15 | program answers any HTTP status; ack follows | TEST: e2e CI job; deliver_sends_exact_bytes_and_reads_status |
| 16 | unreachable program is an error, no callback | TEST: tests::unreachable_program_is_an_error_not_a_status |
| 17 | relay replays unacknowledged events after next connect | TEST: worker/test/relay.test.ts 'an offline buffer replays in order, once, and not again after ack' |
| 18 | a delivery id already handled is not sent again; callback runs with None | TEST: delivery: a_repeated_delivery_id_is_not_resent_... |
| 19 | client remembers last 1024 ids | HAND: `Dedup::new(1024)` at lib.rs run_inner (grep `Dedup::new(1024)`: 1 hit); Dedup's forgetting at capacity is tested by tests::dedup_remembers_recent_and_forgets_old. No test pushes 1025 events through `run`. |
| 20 | wrong token is HTTP 401 | TEST: worker/test/relay.test.ts 'a wrong, missing or malformed token is 401 on connect' |
| 21 | disabled channel at connect is 410; while connected an error frame | TEST: worker/test/relay.test.ts 'a disabled channel answers 410 and drops the socket' |
| 22 | Config: four String fields | TEST: doctest compile |
| 23 | Config has no Default and is Clone | HAND: `Config` derives only `Clone` (lib.rs `#[derive(Clone)] pub struct Config`; Debug is hand-written to hide the token). Clone is tested by tests/config.rs; the absence of `Default` is checked by reading the derive list, no compile-fail test. |
| 24 | Config Debug hides the token | TEST: tests::config_debug_never_prints_the_token |
| 25 | callback is a shared Fn, Event borrowed, Event fields and types | TEST: doctest (atomic captured by shared ref); lib tests build Event |
| 26 | run/run_with_roots return String; Error alias; from_pem(&[u8]) -> Result | TEST: doctests compile |
| 27 | any tokio 1.x works | HAND: Cargo.toml requires tokio `1`; only the locked tokio is built (CI builds the lock). |
| 28 | ExtraRoots and run_with_roots exist with either provider | TEST: CI jobs tls provider (ring) and (aws-lc-rs) build the tests that use ExtraRoots |
| 29 | a replayed event reaches the callback like any other with Some(status) | TEST: delivery: an_event_sent_again_after_the_program_was_down_reaches_the_callback_with_a_status |
| 30 | status is the program's status incl 4xx/5xx | TEST: delivery: ..._the_status_is_the_programs (statuses incl 4xx/5xx not all asserted: check) (README now names 200, 404, 500, 503; row 47 pins 200/404/500) |
| 31 | callback runs after delivery, before the ack is sent | TEST: delivery: ..._the_callback_precedes_the_ack |
| 32 | run_with_roots stops on an error frame like run | TEST: delivery: run_with_roots_returns_the_relays_code_and_message |
| 33 | from_pem skips non-CERTIFICATE blocks; errors on none or unusable | TEST: roots: from_pem_reads_certificate_blocks_skips_others_and_errors_on_none_or_unusable |
| 34 | run trusts the bundled Mozilla set, not the OS store | HAND: Cargo.toml has tokio-tungstenite feature `rustls-tls-webpki-roots` and the `webpki-roots` crate; no `rustls-native-certs`. No test connects to a public host. |
| 35 | run_with_roots keeps the public authorities trusted | HAND: ExtraRoots is built on top of the webpki set (reading `ExtraRoots::from_pem`); no test serves a public-CA certificate. |
| 36 | own self-signed certificate is trusted | TEST: extra_roots_make_a_self_signed_relay_trusted |
| 37 | several certificates or a CA-signed relay certificate accepted | TEST: roots: several_certificates_in_one_file_all_count; relay_scheme extra_roots_make_a_self_signed_relay_trusted |
| 38 | certificate is verified | TEST: wss_to_an_invalid_certificate_is_refused |
| 39 | host name is verified with extra roots | TEST: roots: the_host_name_is_still_verified_when_a_root_is_added |
| 40 | default provider is ring; aws-lc-rs feature installs aws-lc-rs; PQ group only with aws-lc-rs | TEST: tests/provider.rs both cases |
| 41 | both features on: aws-lc-rs wins | TEST: CI test job --all-features runs provider.rs (aws arm) |
| 42 | aws-lc-rs needs a C toolchain, ring does not | HAND: from the rustls / aws-lc-rs docs at the locked version (a C toolchain is needed); not testable. |
| 43 | an application's own provider installed first is kept | TEST: own_provider: a_provider_installed_first_is_the_one_in_use_afterwards |
| 44 | CI builds and tests both choices | TEST: CI job tls provider (ring (default)) and (aws-lc-rs) |
| 45 | `Event` is `Debug` and `Clone` | HAND: `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]` on `Event` in crates/surfaceant-proto/src/lib.rs:57; no client test. |
| 46 | `body_b64` is the raw body in standard, padded base64 | HAND: proto doc at lib.rs:73 and `STANDARD.encode`/`decode` at lib.rs:113-119 (decode error path tested at lib.rs:210); no client test. |
| 47 | a 500, a 404 and a 200 reach the callback as the program's own status | TEST: delivery: deliver_returns_the_programs_status_for_500_404_and_200 (and the 503 test) |
| 48 | `delivery_id` is the sender's header, else 32 hex; `received_at` is UTC RFC 3339 | TEST: surfaceant-relay tests/relay.rs delivery_id_comes_from_the_sender_or_is_32_hex_and_received_at_is_utc_rfc3339 (the Rust relay) and worker/test/relay.test.ts (the Worker; CI only, not run locally) |

| 49 | a 404 or a 500 is acknowledged like a 200 | HAND: the client acknowledges after `deliver` returns a status, whatever it is (`deliver` returns any parsed status, row 47); no test of the ack frame per status. |
| 50 | no answer within 30 s counts as the program being unreachable | TEST: client tests/delivery.rs a_program_that_never_answers_is_an_error_after_30_seconds (the error); HAND: that the client treats that error like an unreachable program, crates/surfaceant-client/src/lib.rs around `tokio::time::timeout(Duration::from_secs(30)...)`. |
| 51 | `ExtraRoots` is `Clone` and `Debug` | HAND: `#[derive(Clone, Debug)]` at lib.rs:53. |
| 52 | the client does not check webhook signatures; it passes headers on | TEST: lib.rs `local_request_keeps_signature_and_drops_framing_headers`; HAND: `hmac` and `sha2` are dev-dependencies only (crates/surfaceant-client/Cargo.toml). |
| 53 | the `delivery_id` header names match without regard to case | HAND: `eq_ignore_ascii_case` in crates/surfaceant-logic/src/lib.rs:88; the relay test sends mixed-case names (row 48). |

| 54 | the 30 s limit for the program's answer is fixed | HAND: literal `Duration::from_secs(30)` at crates/surfaceant-client/src/lib.rs:249, no `Config` field for it. |
| 55 | the relay keeps an event for 5 minutes by default | TEST: surfaceant-logic lib.rs:362 `BUFFER_TTL_SECONDS == 300` and `Limits::default()` uses it. |

| 56 | `Event`, `Config` and `ExtraRoots` are `Send` and `Sync` | TEST: client tests/config.rs event_config_and_extra_roots_are_send_and_sync (a compile check) |
| 57 | no answer within 30 s is an error, not a status | TEST: client tests/delivery.rs a_program_that_never_answers_is_an_error_after_30_seconds (waits the real 30 s); the test behind row 50 |
| 58 | `headers`: lower-case names, repeats once per value in order, hop-by-hop dropped | TEST: relay tests/relay.rs bytes_headers_path_and_query_arrive_untouched_once_and_in_order (set-cookie twice, host absent; names matched in lower case) |
| 59 | running a relay means the Worker or the `surfaceant-relay` server | HAND: both are workspace members (Cargo.toml `members`); docs/DEPLOY.md not re-read for this change |
| 60 | the closing list of what the crate does not do | HAND: a summary of items stated elsewhere in the README (no signature checks: row 52; fixed 30 s: rows 54, 57); `Config` without `Default` and the synchronous callback are not separately tested |

58 clauses: 43 tested, 15 by named hand check (19, 23, 27, 34, 35, 42, 45, 46, 49, 50, 51, 53, 54, 59, 60), 0 unlabelled.
