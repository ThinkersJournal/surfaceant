# Fresh-eyes trial, surfaceant-client README (EXPECTATIONS 6.24)

Run 2026-12-02 by a Sonnet subagent (model pinned, not Opus) given ONLY `crates/surfaceant-client/README.md` at commit 861ef9c. Two stated
substitutions, because nothing is published or pushed: `git clone` took a local clone of the commit instead of the GitHub URL, and
`cargo add surfaceant-client` was `cargo add --path`. The crates.io path is therefore untested. This is the agent's final report as returned (not a raw tool transcript).

Commands and results: `git clone` ok; `cargo run -p surfaceant-client --example hello` built (1m03s) and printed, line for line, the README's block
(`protocol version 1` / `your program got: POST /hook HTTP/1.1` / `with body: hello from the relay` / `event 1 delivered, program answered Some(200)` / `client stopped: done: demo finished`);
`cargo new myapp`, `cargo add --path ...`, `cargo add tokio --features rt-multi-thread,macros`, README snippet pasted unchanged into `src/main.rs`, `cargo build` ok in 19.5 s, no warnings. No command failed. The binary was not run.

Verdict: a stranger reaches both outcomes the README promises. Friction reported: (1) Rust 1.89 minimum appeared only at the bottom; (2) no `cargo new` step; (3) the token/relay origin was not explained
and DEPLOY.md was unlinked (the snippet cannot be seen working without a relay); (4) first build takes about a minute. **CORRECTION (2026-12-02): only item 3 (token/relay paragraph) had actually landed in a73c743; items 1, 2 and 4 were NOT in the README. They were added after trial 2, below.** Claimed fixed at the time (items 1-4: note up front, `cargo new` step,
token/relay paragraph with the DEPLOY.md link, build-time note). The fixed README was not re-trialled; the changes add text only. Not fixed: no public relay exists, so the "Use it" snippet cannot be seen end to end without running your own.

## Trial 2 (2026-12-02, Sonnet subagent, model pinned, README only)

Same two substitutions as trial 1 (local clone; `cargo add --path`), commit a73c743, rustc 1.100.1 (so the 1.89 minimum was not exercised). Agent's final report, condensed:

- Demo: `cargo run -p surfaceant-client --example hello` cold build 1m13s with no progress message ("looks like a hang"); output matched the README block line for line.
- Use it: no `cargo new` step; `cargo add` from outside a project fails (`could not find Cargo.toml`), and inside the clone it would touch the workspace. After `cargo new myapp` + `cargo add --path` + `cargo add tokio ...`, the snippet pasted unchanged built in 20.5 s, no warnings.
- `cargo run` without the token panicked (`Result::unwrap() on an Err value: NotPresent`, naming no variable); with `SURFACEANT_TOKEN=abc` and the placeholder relay it printed nothing and retried until killed at 40 s (callback prints only on events).
- MSRV 1.89 only at the bottom; token/relay origin clear (the one landed fix); licence links are relative and break on crates.io.
- Verdict: the one-command demo works exactly as written; the snippet compiles; the real outcome needs a relay, channel id and token that no public source provides.

**Finding:** trial 2 therefore ran on a README with only the token paragraph edited. Edits made after it, **not re-trialled**: MSRV line up front, build-time note, `cargo new` step, `.expect("set SURFACEANT_TOKEN")`, a note that an unreachable relay looks silent. Not fixed: the relative licence links; no public relay.
