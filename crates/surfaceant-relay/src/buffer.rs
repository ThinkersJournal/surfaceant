// SPDX-License-Identifier: MIT OR Apache-2.0

//! `buffer.db`: the disposable store of events waiting for their client
//! (`docs/DESIGN-VPS-EDGE.md` 1.2 and 2). It holds payloads, so it is never backed up or
//! replicated, deleted rows are overwritten (`secure_delete`) and the sweeper truncates the WAL.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use surfaceant_logic::Limits;
use surfaceant_proto::Event;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    channel_id  TEXT NOT NULL,
    seq         INTEGER NOT NULL,
    delivery_id TEXT NOT NULL,
    received_ms INTEGER NOT NULL,
    method      TEXT NOT NULL,
    path_suffix TEXT NOT NULL,
    query       TEXT NOT NULL,
    headers     TEXT NOT NULL,
    body        BLOB NOT NULL,
    size        INTEGER NOT NULL,
    PRIMARY KEY (channel_id, seq),
    UNIQUE (channel_id, delivery_id)
);
CREATE INDEX IF NOT EXISTS events_age ON events (received_ms);
CREATE TABLE IF NOT EXISTS channel_state (
    channel_id TEXT PRIMARY KEY,
    last_seq   INTEGER NOT NULL,
    dropped    INTEGER NOT NULL DEFAULT 0
);
";

/// One request to store.
pub struct NewEvent<'a> {
    pub delivery_id: &'a str,
    pub method: &'a str,
    pub path_suffix: &'a str,
    pub query: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

/// The open `buffer.db`.
pub struct Buffer(Connection);

impl Buffer {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let c = Connection::open(path)?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "secure_delete", "ON")?;
        c.execute_batch(SCHEMA)?;
        Ok(Self(c))
    }

    /// Store `e` for `channel`, then enforce the per-channel caps (oldest dropped first and
    /// counted). `false` if the delivery id is already buffered: nothing is stored twice.
    ///
    /// A channel's first `seq` is the current time in milliseconds, not 1. `buffer.db` is
    /// disposable: if it is lost, a client still holds its old `last_acked_seq`, and numbers
    /// restarting at 1 would be treated as already acknowledged and deleted unseen.
    pub fn store(
        &mut self,
        channel: &str,
        e: &NewEvent<'_>,
        now_ms: i64,
        lim: &Limits,
    ) -> rusqlite::Result<bool> {
        let tx = self.0.transaction()?;
        let dup: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE channel_id = ?1 AND delivery_id = ?2)",
            params![channel, e.delivery_id],
            |r| r.get(0),
        )?;
        if dup {
            return Ok(false);
        }
        let seq: i64 = tx.query_row(
            "INSERT INTO channel_state (channel_id, last_seq) VALUES (?1, ?2)
             ON CONFLICT(channel_id) DO UPDATE SET last_seq = last_seq + 1
             RETURNING last_seq",
            params![channel, now_ms],
            |r| r.get(0),
        )?;
        let headers = serde_json::to_string(e.headers).expect("strings serialise");
        tx.execute(
            "INSERT INTO events VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                channel,
                seq,
                e.delivery_id,
                now_ms,
                e.method,
                e.path_suffix,
                e.query,
                headers,
                e.body,
                e.body.len() as i64
            ],
        )?;
        let mut dropped = 0i64;
        loop {
            let (count, bytes): (i64, i64) = tx.query_row(
                "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM events WHERE channel_id = ?1",
                [channel],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if count <= lim.buffer_max_events && (bytes <= lim.buffer_max_bytes || count <= 1) {
                break;
            }
            let n = tx.execute(
                "DELETE FROM events WHERE channel_id = ?1 AND seq =
                 (SELECT MIN(seq) FROM events WHERE channel_id = ?1)",
                [channel],
            )?;
            if n == 0 {
                break;
            }
            dropped += n as i64;
        }
        if dropped > 0 {
            tx.execute(
                "UPDATE channel_state SET dropped = dropped + ?2 WHERE channel_id = ?1",
                params![channel, dropped],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// The client's `hello`: everything up to `last_acked` is done. Returns how many events
    /// were dropped by the caps since the last `welcome`, and resets that count.
    pub fn hello(&mut self, channel: &str, last_acked: i64) -> rusqlite::Result<u64> {
        let tx = self.0.transaction()?;
        tx.execute(
            "DELETE FROM events WHERE channel_id = ?1 AND seq <= ?2",
            params![channel, last_acked],
        )?;
        let dropped: i64 = tx
            .query_row(
                "SELECT dropped FROM channel_state WHERE channel_id = ?1",
                [channel],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        tx.execute(
            "UPDATE channel_state SET dropped = 0 WHERE channel_id = ?1",
            [channel],
        )?;
        tx.commit()?;
        Ok(dropped as u64)
    }

    /// Cumulative acknowledgement.
    pub fn ack(&mut self, channel: &str, seq: i64) -> rusqlite::Result<()> {
        self.0.execute(
            "DELETE FROM events WHERE channel_id = ?1 AND seq <= ?2",
            params![channel, seq],
        )?;
        Ok(())
    }

    /// Events already sent (up to `sent`) and not yet acknowledged.
    pub fn in_flight(&self, channel: &str, sent: i64) -> rusqlite::Result<i64> {
        self.0.query_row(
            "SELECT COUNT(*) FROM events WHERE channel_id = ?1 AND seq <= ?2",
            params![channel, sent],
            |r| r.get(0),
        )
    }

    /// Up to `limit` unexpired events after `after`, oldest first. `received_at` is formatted
    /// by `stamp`.
    pub fn after(
        &self,
        channel: &str,
        after: i64,
        limit: i64,
        cutoff_ms: i64,
        stamp: impl Fn(i64) -> String,
    ) -> rusqlite::Result<Vec<Event>> {
        let mut st = self.0.prepare(
            "SELECT seq, delivery_id, received_ms, method, path_suffix, query, headers, body
             FROM events WHERE channel_id = ?1 AND seq > ?2 AND received_ms >= ?3
             ORDER BY seq LIMIT ?4",
        )?;
        st.query_map(params![channel, after, cutoff_ms, limit], |r| {
            let headers: String = r.get(6)?;
            let body: Vec<u8> = r.get(7)?;
            Ok(Event {
                seq: r.get(0)?,
                delivery_id: r.get(1)?,
                received_at: stamp(r.get(2)?),
                method: r.get(3)?,
                path_suffix: r.get(4)?,
                query: r.get(5)?,
                headers: serde_json::from_str(&headers).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        6,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
                body_b64: String::new(),
            }
            .with_body(&body))
        })?
        .collect()
    }

    /// Delete events older than `cutoff_ms` and truncate the WAL so their bytes are gone.
    pub fn sweep(&self, cutoff_ms: i64) -> rusqlite::Result<usize> {
        let n = self
            .0
            .execute("DELETE FROM events WHERE received_ms < ?1", [cutoff_ms])?;
        self.0
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str) -> NewEvent<'_> {
        NewEvent {
            delivery_id: id,
            method: "POST",
            path_suffix: "",
            query: "",
            headers: &[],
            body: b"12345678",
        }
    }

    fn mem() -> Buffer {
        Buffer::open(Path::new(":memory:")).unwrap()
    }

    fn ids(b: &Buffer, channel: &str, cutoff: i64) -> Vec<String> {
        b.after(channel, 0, 100, cutoff, |_| String::new())
            .unwrap()
            .into_iter()
            .map(|e| e.delivery_id)
            .collect()
    }

    #[test]
    fn a_lost_buffer_never_reuses_a_sequence_number() {
        let lim = Limits::default();
        let mut old = mem();
        old.store("c", &ev("a"), 1_000, &lim).unwrap();
        old.store("c", &ev("b"), 1_000, &lim).unwrap();
        let last = old.after("c", 0, 9, 0, |_| String::new()).unwrap()[1].seq;
        let mut fresh = mem();
        fresh.store("c", &ev("after-loss"), 2_000, &lim).unwrap();
        fresh.hello("c", last).unwrap(); // the client still holds the old number
        assert_eq!(ids(&fresh, "c", 0), ["after-loss"], "not deleted unseen");
    }

    #[test]
    fn the_byte_cap_drops_the_oldest_and_counts_them_once() {
        let lim = Limits {
            buffer_max_bytes: 16,
            ..Limits::default()
        };
        let mut b = mem();
        for id in ["a", "b", "c", "d"] {
            b.store("c", &ev(id), 1, &lim).unwrap();
        }
        b.store("other", &ev("x"), 1, &lim).unwrap();
        assert_eq!(ids(&b, "c", 0), ["c", "d"]);
        assert_eq!(ids(&b, "other", 0), ["x"], "caps are per channel");
        assert_eq!(b.hello("c", 0).unwrap(), 2);
        assert_eq!(b.hello("c", 0).unwrap(), 0);
    }

    #[test]
    fn expired_events_are_not_sent_and_the_sweep_removes_them() {
        let lim = Limits::default();
        let mut b = mem();
        b.store("c", &ev("old"), 1_000, &lim).unwrap();
        b.store("c", &ev("new"), 5_000, &lim).unwrap();
        assert_eq!(ids(&b, "c", 2_000), ["new"], "before any sweep");
        assert_eq!(b.sweep(2_000).unwrap(), 1);
        assert_eq!(ids(&b, "c", 0), ["new"]);
    }
}
