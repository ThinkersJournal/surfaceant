# Fresh-eyes trial, surfaceant-client README (EXPECTATIONS 6.24)

Run 2026-12-02 by a Sonnet subagent (model pinned, not Opus) given ONLY `crates/surfaceant-client/README.md` at commit 861ef9c. Two stated
substitutions, because nothing is published or pushed: `git clone` took a local clone of the commit instead of the GitHub URL, and
`cargo add surfaceant-client` was `cargo add --path`. The crates.io path is therefore untested. This is the agent's final report as returned (not a raw tool transcript).

Commands and results: `git clone` ok; `cargo run -p surfaceant-client --example hello` built (1m03s) and printed, line for line, the README's block
(`protocol version 1` / `your program got: POST /hook HTTP/1.1` / `with body: hello from the relay` / `event 1 delivered, program answered Some(200)` / `client stopped: done: demo finished`);
`cargo new myapp`, `cargo add --path ...`, `cargo add tokio --features rt-multi-thread,macros`, README snippet pasted unchanged into `src/main.rs`, `cargo build` ok in 19.5 s, no warnings. No command failed. The binary was not run.

Verdict: a stranger reaches both outcomes the README promises. Friction reported: (1) Rust 1.89 minimum appeared only at the bottom; (2) no `cargo new` step; (3) the token/relay origin was not explained
and DEPLOY.md was unlinked (the snippet cannot be seen working without a relay); (4) first build takes about a minute. **Fixed in the README after the trial** (items 1-4: note up front, `cargo new` step,
token/relay paragraph with the DEPLOY.md link, build-time note). The fixed README was not re-trialled; the changes add text only. Not fixed: no public relay exists, so the "Use it" snippet cannot be seen end to end without running your own.
