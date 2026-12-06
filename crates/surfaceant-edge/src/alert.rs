//! Where alerts go. The edge only has the interface and the log line; a real delivery service
//! is a deployment choice and none is built.

use std::sync::Arc;

pub trait AlertSink: Send + Sync {
    /// Report one problem a person must act on. Must not block for long or panic.
    /// The message never holds key material or a token.
    fn alert(&self, source: &str, message: &str);
}

pub type Alerts = Arc<dyn AlertSink>;

/// The default: an `ALERT` line on stderr.
pub struct Stderr;

impl AlertSink for Stderr {
    fn alert(&self, source: &str, message: &str) {
        eprintln!("{source}: ALERT {message}");
    }
}

/// A fake sink for tests: keeps what it was given.
#[derive(Default)]
pub struct Recorded(std::sync::Mutex<Vec<(String, String)>>);

impl Recorded {
    pub fn taken(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl AlertSink for Recorded {
    fn alert(&self, source: &str, message: &str) {
        let mut v = self.0.lock().unwrap_or_else(|e| e.into_inner());
        v.push((source.to_owned(), message.to_owned()));
    }
}
