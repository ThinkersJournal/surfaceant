//! Slice 4: where our certificate lives on the box and when to renew it
//! (`docs/DESIGN-VPS-EDGE.md` 3.1: renew when one third of the lifetime is left). The chain
//! and key are one file, so a reader can never pair a new chain with an old key.

use std::{future::Future, path::Path, time::Duration};

use x509_parser::pem::Pem;

use crate::acme::{Issued, write_private};

/// Replace `path` with the key and chain, atomically (write beside it, then rename).
pub fn store(path: &Path, issued: &Issued) -> std::io::Result<()> {
    let tmp = path.with_extension("new");
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    write_private(
        &tmp,
        format!("{}\n{}", issued.key_pem.trim(), issued.chain_pem).as_bytes(),
    )?;
    std::fs::rename(&tmp, path)
}

/// How often a good certificate is looked at again.
pub const CHECK_EVERY: Duration = Duration::from_secs(12 * 3600);

/// Wait after a failed attempt. Let's Encrypt allows 5 failed authorizations an hour per name
/// and a renewal makes up to 2 (apex and wildcard), so one attempt an hour stays inside it.
pub const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(3600);

/// One look: renew if due, and say how long to wait before the next. A failure keeps the
/// stored certificate and writes an `ALERT` line (where alerts go is a deployment choice).
pub async fn renew_once<F, Fut>(path: &Path, now_unix: i64, obtain: F) -> Duration
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Issued, String>>,
{
    if !needs_renewal(path, now_unix) {
        return CHECK_EVERY;
    }
    let result = match obtain().await {
        Ok(issued) => store(path, &issued).map_err(|e| format!("store: {e}")),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => {
            eprintln!("surfaceant-edge: certificate stored at {}", path.display());
            CHECK_EVERY
        }
        Err(e) => {
            eprintln!("surfaceant-edge: ALERT certificate renewal failed: {e}");
            RETRY_AFTER_FAILURE
        }
    }
}

/// `(not_before, not_after)` of the leaf (the first certificate), in unix seconds.
fn validity(pem: &[u8]) -> Result<(i64, i64), String> {
    for block in Pem::iter_from_buffer(pem) {
        let block = block.map_err(|e| format!("bad PEM: {e}"))?;
        if block.label != "CERTIFICATE" {
            continue;
        }
        let cert = block
            .parse_x509()
            .map_err(|e| format!("bad certificate: {e}"))?;
        let v = cert.validity();
        return Ok((v.not_before.timestamp(), v.not_after.timestamp()));
    }
    Err("no certificate in the file".into())
}

/// True if a certificate must be obtained now: none stored, unreadable, or a third of its
/// lifetime or less is left.
pub fn needs_renewal(path: &Path, now_unix: i64) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return true;
    };
    match validity(&bytes) {
        Ok((from, to)) => to.saturating_sub(now_unix) <= to.saturating_sub(from) / 3,
        Err(e) => {
            eprintln!("surfaceant-edge: stored certificate unusable: {e}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issued() -> Issued {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec!["zone.test".into()]).unwrap();
        // 2030-01-01 to 2030-04-01: 90 days.
        p.not_before = rcgen::date_time_ymd(2030, 1, 1);
        p.not_after = rcgen::date_time_ymd(2030, 4, 1);
        Issued {
            chain_pem: p.self_signed(&key).unwrap().pem(),
            key_pem: key.serialize_pem(),
        }
    }

    #[tokio::test]
    async fn a_failed_renewal_keeps_the_old_file_and_a_good_one_is_not_repeated() {
        let dir = std::env::temp_dir().join(format!("sa-renew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("wildcard.pem");
        let from = 1_893_456_000;
        let fail = || async { Err("ca down".to_string()) };
        assert_eq!(renew_once(&p, from, fail).await, RETRY_AFTER_FAILURE);
        assert!(!p.exists());
        let good = || async { Ok(issued()) };
        assert_eq!(renew_once(&p, from, good).await, CHECK_EVERY);
        let before = std::fs::read(&p).unwrap();
        // Not due: the issuer is not called at all.
        let never = || async { panic!("not due") };
        assert_eq!(renew_once(&p, from, never).await, CHECK_EVERY);
        // Due and failing: the old certificate stays.
        let late = from + 80 * 86_400;
        assert_eq!(renew_once(&p, late, fail).await, RETRY_AFTER_FAILURE);
        assert_eq!(std::fs::read(&p).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn renews_when_a_third_is_left_and_when_there_is_nothing_usable() {
        let dir = std::env::temp_dir().join(format!("sa-cert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("wildcard.pem");
        const DAY: i64 = 86_400;
        let from = 1_893_456_000; // 2030-01-01T00:00:00Z
        assert!(needs_renewal(&p, from), "nothing stored");
        store(&p, &issued()).unwrap();
        store(&p, &issued()).unwrap(); // replacing works
        assert!(!needs_renewal(&p, from + 59 * DAY));
        assert!(needs_renewal(&p, from + 60 * DAY));
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("PRIVATE KEY") && text.contains("BEGIN CERTIFICATE"));
        std::fs::write(&p, "garbage").unwrap();
        assert!(needs_renewal(&p, from));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
