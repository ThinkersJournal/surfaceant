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

## Trial 3 (2026-12-02, Sonnet subagent, model pinned, README only)

The agent was given commit afadaa03. Substitutions: a local clone of that commit instead of the GitHub URL; `cargo add --path` instead of `cargo add surfaceant-client` (nothing is published, so the crates.io path is untested). rustc 1.100.1, so the 1.89 minimum was not exercised.
The report below is as the agent returned it, except that local paths are redacted: 2 temp-directory prefixes read `<temp>` and 1 source-checkout path reads `<worktree>`.

> Trial 3 report. I followed only crates/surfaceant-client/README.md. I did not read the README-linked docs/DEPLOY.md or any other repo file.
>
> **Setup**
> - `rustc --version` printed `rustc 1.100.1 (20ddd0171 2026-11-25)`.
> - I cloned into <temp>\trial3\surfaceant and ran `git checkout afadaa03...`. It printed `HEAD is now at afadaa0 docs: README fixes that the first trial claimed but had not landed; trial 2 report`.
> - I set RUSTC_WRAPPER= (empty) before every cargo call.
> - <worktree> was not modified.
>
> **README "Try it in one command"**
> - The README says `git clone https://github.com/...` then `cargo run -p surfaceant-client --example hello`. I substituted the local clone as instructed and ran the cargo command in the clone.
> - The command printed: `Finished dev profile [unoptimized + debuginfo] target(s) in 2m 07s`, then `Running target\debug\examples\hello.exe`. Wall time was 2m9s.
> - Compile lines showed progress here, but the README's note that nothing prints for a minute or more (and that it has not hung) is accurate for a pipe or a quiet terminal. 2m07s is longer than the README's "a minute or more".
> - I piped the output through `tail`, so I did not count the crates. The README says "about 75". The `cargo add` step below reported 76 locked packages in the new project, which is consistent.
> - The program printed exactly:
>   ```
>   protocol version 1
>   your program got: POST /hook HTTP/1.1
>   with body: hello from the relay
>   event 1 delivered, program answered Some(200)
>   client stopped: done: demo finished
>   ```
> - This matches the README block line for line, all 5 lines.
>
> **README "Use it"**
> - I created a new project outside the clone, at <temp>\trial3\new\myapp, with `cargo new myapp`. It printed only a note, which is fine.
> - I ran `cargo add --path ../../surfaceant/crates/surfaceant-client` in place of `cargo add surfaceant-client`. It printed `Adding surfaceant-client (local) to dependencies` and `Locking 76 packages to highest Rust 1.100.1 compatible versions`.
> - `cargo add tokio --features rt-multi-thread,macros` added tokio v1.54.1 with macros, rt and rt-multi-thread.
> - Cargo.toml then contained `edition = "2024"`, `surfaceant-client = { version = "0.1.3", path = ... }` and `tokio = { version = "1.54.1", features = ["rt-multi-thread", "macros"] }`.
> - I pasted the README snippet verbatim into src/main.rs.
> - `cargo build` compiled with no errors or warnings in 39.10s (`Finished dev profile ... in 39.10s`). The snippet compiled as written, so the `Config` field names and the `run` signature match.
>
> **Running the snippet (20s timeout, placeholder relay wss://relay.example)**
> - Without SURFACEANT_TOKEN, the program exited with code 101 immediately:
>   ```
>   thread 'main' (71460) panicked at src\main.rs:8:50:
>   set SURFACEANT_TOKEN: NotPresent
>   ```
>   This is a panic with a Rust backtrace hint. It is clear enough, but not friendly.
> - With SURFACEANT_TOKEN=dummy, the program printed nothing for the full 20s. It started with `Running target\debug\myapp.exe` and was then killed by `timeout`, which gave exit 124. cargo reported `exit code: 143`.
> - No `stopped:` line appeared. This matches the README's warning that an unreachable relay looks silent until `run` returns.
> - Because the placeholder host does not exist, the retry-with-reason behaviour was not observable. A stranger gets no hint that DNS failed or that it is retrying, and I did not wait longer than 20s.
>
> **Friction and confusion**
> 1. The README says "Export the token as `SURFACEANT_TOKEN` before `cargo run`", but gives no shell syntax. On Windows PowerShell this would be `$env:SURFACEANT_TOKEN=...`. I did not need this in Git Bash.
> 2. The first build took longer than "a minute or more" on this machine (2m07s). The README does cover the silent wait.
> 3. The `use it` half cannot reach a real end state, because no public relay exists. A stranger can only see the silent-wait behaviour. The README is honest about this.
> 4. The README gives no way to test the "Use it" snippet locally. For example, there is no pointer to the stand-in relay from the `hello` example, or to a loopback `ws://` relay with a target program.
> 5. Without the token the program panics instead of exiting with a message. A stranger who skips the export gets a backtrace note.
> 6. With the path substitution for `cargo add`, the project requires `../../surfaceant` to exist. This is an artifact of the trial setup, not a README defect.
>
> **Verdict**
> - Promised outcome 1, the one-command demo: reached. The output matches exactly and the build succeeded.
> - Promised outcome 2, a new project that builds with the snippet: reached.
> - The promised behaviours "callback prints only when an event arrives" and "silent when the relay is unreachable" were confirmed.
> - Actual relay delivery could not be exercised, as the README itself says. A stranger who follows the README reaches every outcome it promises, and nothing in it misled me.

**After trial 3 (text only, so no re-trial):** the client README licence links are now absolute GitHub URLs (the relative-link gap noted in trial 2; trial 3 did not report it), and a PowerShell line for setting `SURFACEANT_TOKEN` was added (trial 3 friction 1). Still open: no public relay (friction 3) and frictions 2, 4 and 5.

## Trials 7 to 10 (cold reader, README only, fresh Sonnet each time)

Brief (trials 9 and 10 verbatim apart from the file path): read only `crates/surfaceant-client/README.md`; answer each of nine questions from it with the exact quoted sentence, or write NOT STATED; then list every guess tagged `missing-fact`, `ambiguous` or `wording`, with a count per kind. The questions: (1) what status acknowledges an event and what a 200, 404, 500 and 503 do; (2) the type and encoding of `body_b64`; (3) what `delivery_id` and `received_at` contain; (4) whether `Event` prints and `Config` and `ExtraRoots` clone; (5) whether `run` needs a Tokio runtime; (6) whether you must run a relay and where deploy is explained; (7) what happens when the relay is unreachable or the program does not answer for long; (8) whether the client verifies signatures; (9) what the README does not cover. Trials 7 and 8 had seven and eight questions (no 4's `ExtraRoots`, no 8).

| Trial | README at | Answered with a quote | missing-fact | ambiguous | wording |
|-------|-----------|-----------------------|--------------|-----------|---------|
| 7 | a53175f (before the status sentence of a7b3c2f) | 7 of 7 | n/a (untagged) | n/a | n/a |
| 8 | a7b3c2f | 8 of 8 | 1 | 3 | 3 |
| 9 | 6600083 | 9 of 9 | 2 | 3 | 3 |
| 10 | 1902001 | 9 of 9 | 5 | 3 | 3 |

Every question was answered with a quote in every trial and none came back NOT STATED. What changed between trials: trial 8's gaps were fixed in 6600083, trial 9's two missing facts (lowercase hex, 5xx) in dc3b8a5 and its ambiguous and wording items in 1902001. Trial 10 re-read the dc3b8a5 facts: both were answered with the new sentences.

Open after trial 10 (not fixed here): `missing-fact` 5: whether the 30 s case counts as "answered", `Send`/`Sync` of `Event` and `Config`, what running a relay involves, a consolidated limitations list, and whether header values are decoded. `ambiguous` 3: "does not return" against "until the relay tells it to stop", the 30 s parenthesis read as a timeout, and "Debug hides the token" for printing a `Config`. `wording` 3: the `None` and unreachable bullets, the long reconnect-pause sentence, and the case-insensitivity note's distance from `delivery_id`.

Stop label: **stopped at round 10, not converged; last edits not re-read.** The rule (verified zero, or two equal counts of the same kind with a reason) was not met: `ambiguous` 3 and `wording` 3 repeated but with different items each time, and `missing-fact` went 1, 2, 5. Every question was answered with a quote in every trial. The five `missing-fact` items of trial 10 are new topics, not answers to the nine questions; each was then added to the README from code with a check (a `Send`/`Sync` compile test, a test that waits the real 30 s, the header behaviour already pinned by the relay test, and a closing list), after trial 10 and not re-read by a reader. The ambiguous and wording items of trial 10 are untouched.
