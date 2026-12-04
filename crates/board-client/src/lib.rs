//! Vercel Board client library: wire model, normalized store, and backends.
//!
//! - [`model`]: the protocol's views (messages, threads, tasks, actors, events).
//! - [`store`]: a normalized, version-merged cache that UIs render from.
//! - [`backend`]: one API over every backend: the demo, a board that speaks the Board HTTP
//!   protocol ([`custom`]), and Vercel's API ([`official`]).

pub mod auth;
pub mod backend;
pub mod blocks;
pub mod caps;
pub mod custom;
pub mod demo;
pub mod error;
pub mod http;
pub mod ids;
pub mod live;
pub mod mentions;
pub mod model;
pub mod official;
pub mod sse;
pub mod store;

pub use backend::Backend;
pub use error::{BoardError, Result};

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// Milliseconds since the epoch for an RFC 3339 timestamp, or None when it isn't one.
pub fn time_ms(s: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    Some((t.unix_timestamp_nanos() / 1_000_000) as i64)
}

/// An RFC 3339 timestamp (UTC, milliseconds) for `ms` since the epoch.
pub fn iso_from_ms(ms: i64) -> String {
    let t = OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    let t = t.replace_nanosecond((ms.rem_euclid(1000) as u32) * 1_000_000).unwrap_or(t);
    t.format(&Rfc3339).unwrap_or_default()
}

/// The wall clock in milliseconds since the epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn iso_round_trip() {
        let ms = super::time_ms("2026-10-08T14:02:11.250Z").unwrap();
        assert_eq!(super::time_ms(&super::iso_from_ms(ms)), Some(ms));
        assert!(super::time_ms("yesterday").is_none());
    }
}
