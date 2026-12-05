// SPDX-License-Identifier: MIT OR Apache-2.0

//! Encrypted backups of `registry.db` and the restore (`docs/DESIGN-VPS-EDGE.md` 5.2, 5.3).
//! `buffer.db` is never backed up. A backup is a consistent `VACUUM INTO` copy encrypted to an
//! age public key: the box that makes backups cannot read them. Copying them off the box is a
//! deployment step and is not done here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use time::OffsetDateTime;

/// Days of which the newest backup is kept.
pub const KEEP_DAILY: usize = 14;
/// Weeks (Monday to Sunday, UTC) of which the newest backup is kept.
pub const KEEP_WEEKLY: usize = 4;

const PREFIX: &str = "registry-";
const SUFFIX: &str = ".db.age";

fn err(what: &str, e: impl std::fmt::Display) -> String {
    format!("{what}: {e}")
}

/// `registry-<unix seconds, 12 digits>.db.age`.
fn name(unix: u64) -> String {
    format!("{PREFIX}{unix:012}{SUFFIX}")
}

fn unix_of(file_name: &str) -> Option<u64> {
    file_name
        .strip_prefix(PREFIX)?
        .strip_suffix(SUFFIX)?
        .parse()
        .ok()
}

/// Back up the registry at `registry` into `dir`, encrypted to `recipient` (`age1pq1...`, post-quantum).
/// Returns the file written. `now_unix` names it.
pub fn backup(
    registry: &Path,
    dir: &Path,
    recipient: &str,
    now_unix: u64,
) -> Result<PathBuf, String> {
    let recipient: age::pq::Recipient = recipient
        .trim()
        .parse()
        .map_err(|e| err("bad age recipient", e))?;
    if !registry.is_file() {
        return Err(format!("no registry at {}", registry.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| err("backup dir", e))?;
    // The unencrypted copy stays beside the registry, never in the backup directory.
    let scratch = registry.with_extension("backup-scratch");
    let _ = std::fs::remove_file(&scratch);
    let plain = (|| {
        let c = Connection::open(registry).map_err(|e| err("open registry", e))?;
        c.execute("VACUUM INTO ?1", [scratch.to_string_lossy().as_ref()])
            .map_err(|e| err("copy registry", e))?;
        std::fs::read(&scratch).map_err(|e| err("read copy", e))
    })();
    let _ = std::fs::remove_file(&scratch);
    let sealed = age::encrypt(&recipient, &plain?).map_err(|e| err("encrypt", e))?;
    let out = dir.join(name(now_unix));
    let part = out.with_extension("part");
    std::fs::write(&part, sealed).map_err(|e| err("write backup", e))?;
    std::fs::rename(&part, &out).map_err(|e| err("rename backup", e))?;
    Ok(out)
}

/// Of these backup times, the ones retention keeps: the newest of each of the last
/// [`KEEP_DAILY`] days that have one, and of each of the last [`KEEP_WEEKLY`] weeks.
pub fn keep(times: &[u64]) -> BTreeSet<u64> {
    let mut newest_first = times.to_vec();
    newest_first.sort_unstable_by(|a, b| b.cmp(a));
    let mut kept = BTreeSet::new();
    // 1970-01-01 was a Thursday, so +3 puts week boundaries on Mondays.
    let day = |t: u64| t / 86_400;
    let week = |t: u64| (day(t) + 3) / 7;
    let periods: [(&dyn Fn(u64) -> u64, usize); 2] = [(&day, KEEP_DAILY), (&week, KEEP_WEEKLY)];
    for (period, count) in periods {
        let mut seen = BTreeSet::new();
        for &t in &newest_first {
            if seen.len() == count {
                break;
            }
            if seen.insert(period(t)) {
                kept.insert(t);
            }
        }
    }
    kept
}

/// Delete the backups in `dir` that retention does not keep. Other files are left alone.
pub fn prune(dir: &Path) -> Result<usize, String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| err("backup dir", e))? {
        let entry = entry.map_err(|e| err("backup dir", e))?;
        if let Some(t) = entry.file_name().to_str().and_then(unix_of) {
            found.push((t, entry.path()));
        }
    }
    let kept = keep(&found.iter().map(|f| f.0).collect::<Vec<_>>());
    let mut removed = 0;
    for (t, path) in found {
        if !kept.contains(&t) {
            std::fs::remove_file(path).map_err(|e| err("remove old backup", e))?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Decrypt `backup` with the age identity (`AGE-SECRET-KEY-PQ-1...`; comment lines allowed) and
/// install it at `dest`, which must not exist: a restore never overwrites a registry. The copy
/// is installed only if it passes SQLite's integrity check and loads as a registry.
pub fn restore(backup: &Path, identity: &str, dest: &Path) -> Result<(), String> {
    let identity: age::pq::Identity = identity
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .ok_or("empty identity")?
        .parse()
        .map_err(|e| err("bad age identity", e))?;
    let mut wal = dest.as_os_str().to_owned();
    wal.push("-wal");
    if dest.exists() || Path::new(&wal).exists() {
        return Err(format!(
            "{} (or its -wal file) already exists: restore into an empty place",
            dest.display()
        ));
    }
    let sealed = std::fs::read(backup).map_err(|e| err("read backup", e))?;
    let plain = age::decrypt(&identity, &sealed).map_err(|e| err("decrypt", e))?;
    let tmp = dest.with_extension("restoring");
    std::fs::write(&tmp, plain).map_err(|e| err("write", e))?;
    let check = (|| {
        let c = Connection::open(&tmp).map_err(|e| e.to_string())?;
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if ok != "ok" {
            return Err(format!("integrity_check: {ok}"));
        }
        surfaceant_edge::registry::load(&c, 0).map_err(|e| e.to_string())?;
        c.query_row("SELECT COUNT(*) FROM channels", [], |_| Ok(()))
            .map_err(|e| e.to_string())
    })();
    if let Err(e) = check {
        let _ = std::fs::remove_file(&tmp);
        return Err(err("not a usable registry", e));
    }
    std::fs::rename(&tmp, dest).map_err(|e| err("install", e))
}

/// Seconds since 1970, for naming a backup.
pub fn now_unix() -> u64 {
    u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    #[test]
    fn retention_keeps_fourteen_days_and_four_weeks() {
        // Two backups a day for 60 days, ending on day 20_059.
        let times: Vec<u64> = (0..60)
            .flat_map(|d| {
                let start = (20_000 + d) * DAY;
                [start + 100, start + 200]
            })
            .collect();
        let kept = keep(&times);
        assert!(kept.iter().all(|t| t % DAY == 200), "newest of its day");
        let days: BTreeSet<u64> = kept.iter().map(|t| t / DAY).collect();
        assert!((20_046..=20_059).all(|d| days.contains(&d)), "14 daily");
        // The 4 newest weeks fall mostly inside the 14 days; at least one older one is extra.
        assert!(kept.len() > KEEP_DAILY && kept.len() <= KEEP_DAILY + KEEP_WEEKLY);
        assert!(!days.contains(&20_000));
        assert!(keep(&[]).is_empty());
    }

    #[test]
    fn prune_leaves_files_that_are_not_backups() {
        let d = std::env::temp_dir().join(format!("sa-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name(5)), b"x").unwrap();
        std::fs::write(d.join(name(6)), b"x").unwrap(); // same day: only this one is kept
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        assert_eq!(prune(&d).unwrap(), 1);
        assert!(d.join(name(6)).exists() && d.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
