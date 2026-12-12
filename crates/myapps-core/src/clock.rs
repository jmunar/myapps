//! The clock, once, so no app reaches for a date library of its own.
//!
//! Replaces chrono (RUSTSEC-2026-0543, unmaintained) with jiff's arithmetic and
//! the few formats these apps print. Dates are UTC.

use jiff::{ToSpan, Zoned};

/// Today as `YYYY-MM-DD`.
pub fn today() -> String {
    Zoned::now().strftime("%Y-%m-%d").to_string()
}

/// `days` days before today, as `YYYY-MM-DD` (`days_ago(0)` is today).
pub fn days_ago(days: i64) -> String {
    (Zoned::now() - days.days())
        .strftime("%Y-%m-%d")
        .to_string()
}
