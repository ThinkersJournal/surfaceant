// SPDX-License-Identifier: MIT OR Apache-2.0

//! The EasyAnts hub reads `easyants-card.toml` from the repository root (its `docs/CARD-FORMAT.md`) and shows
//! `example_lines` of `example_path` on a card. This test keeps the card valid under that format's rules and fails
//! when the shown lines drift from the text pinned here.

use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `key = "string"` and `key = [a, b]` lines, the only forms the card uses. A comment line starts with `#`.
fn fields(card: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in card.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("not a field: {line:?}"));
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(v);
        assert!(
            out.insert(k.trim().to_string(), v.to_string()).is_none(),
            "{k} twice"
        );
    }
    out
}

/// The five lines the card shows, as they must read.
const SHOWN: &str = r#"    let why = run(cfg, |e, status| {
        println!("event {} delivered, program answered {status:?}", e.seq)
    })
    .await;
    println!("client stopped: {why}");"#;

fn card() -> BTreeMap<String, String> {
    fields(
        &std::fs::read_to_string(root().join("easyants-card.toml"))
            .expect("easyants-card.toml at the root"),
    )
}

#[test]
fn the_card_follows_the_hubs_rules_for_a_ready_card() {
    let c = card();
    let known = [
        "name",
        "sentence",
        "status",
        "install_url",
        "install_snippet",
        "docs",
        "example_path",
        "example_lines",
    ];
    for k in c.keys() {
        assert!(known.contains(&k.as_str()), "unknown field {k}");
    }
    for k in known {
        assert!(c.contains_key(k), "missing {k}");
    }
    assert_eq!(c["name"], "SurfaceAnt");
    assert_eq!(c["status"], "ready");
    assert!(
        c["sentence"].chars().count() <= 160,
        "sentence over 160 characters"
    );
    for k in ["install_url", "docs"] {
        assert!(c[k].starts_with("https://"), "{k} is not https");
    }
    assert!(c["install_url"].starts_with("https://crates.io/crates/surfaceant-client"));
    // A ready card installs the published crate: no git, path or pinned version that might not be published.
    let snip = &c["install_snippet"];
    assert!(
        !snip.contains('\n') && snip.starts_with("cargo add "),
        "{snip}"
    );
    for bad in ["--git", "--path", "@"] {
        assert!(!snip.contains(bad), "install_snippet has {bad}");
    }
    assert!(snip.contains("surfaceant-client"));
}

#[test]
fn the_shown_lines_are_exactly_the_pinned_ones_and_within_the_hubs_limit() {
    let c = card();
    let path = &c["example_path"];
    assert!(
        path.starts_with("crates/surfaceant-client/examples/"),
        "not a compiled example: {path}"
    );
    let src = std::fs::read_to_string(root().join(path)).expect("the example file exists");
    let range = c["example_lines"].trim_matches(|ch| ch == '[' || ch == ']');
    let (a, b) = range.split_once(',').expect("two numbers");
    let (a, b): (usize, usize) = (a.trim().parse().unwrap(), b.trim().parse().unwrap());
    assert!(
        1 <= a && a <= b && b <= src.lines().count(),
        "range {a}..={b} is outside the file"
    );
    assert!(b - a < 10, "more than 10 lines");
    let shown: Vec<&str> = src.lines().skip(a - 1).take(b - a + 1).collect();
    assert!(!src.contains("<script"));
    assert_eq!(shown.join("\n"), SHOWN.replace("\r\n", "\n"));
}
