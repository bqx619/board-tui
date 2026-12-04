//! The live feed as a stream of items, whatever carries it (SSE, long-poll, a simulation).

use crate::model::BoardEvent;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum LiveItem {
    Event(Box<BoardEvent>),
    /// The feed's cursor moved past events the read skipped: keep it to resume from.
    Cursor(String),
    State(LiveState),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveState {
    Connecting,
    Live,
    /// Lost the connection; trying again after `in_ms`.
    Retrying { attempt: u32, in_ms: u64, reason: String },
    /// Given up: the board refused the feed (an expired token, say).
    Offline(String),
}

/// Exponential backoff with jitter: 0.5s, 1s, 2s … capped at 30s.
#[derive(Clone, Debug, Default)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
    pub fn attempt(&self) -> u32 {
        self.attempt
    }
    pub fn next_delay(&mut self) -> Duration {
        let base = 500u64.saturating_mul(1 << self.attempt.min(6)).min(30_000);
        self.attempt = self.attempt.saturating_add(1);
        let jitter = u64::from(crate::ids::random_bytes::<2>()[0]) * base / 512; // up to +50%
        Duration::from_millis((base + jitter).min(30_000))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_grows_and_caps() {
        let mut b = Backoff::default();
        let first = b.next_delay();
        assert!(first >= Duration::from_millis(500) && first <= Duration::from_millis(750));
        for _ in 0..20 {
            assert!(b.next_delay() <= Duration::from_secs(30));
        }
        b.reset();
        assert!(b.next_delay() <= Duration::from_millis(750));
    }
}
