//! What somebody pays when a book comes back late.

use crate::Day;

/// Øre for each day.
const A_DAY: i64 = 200;
/// Nobody pays more than a new book costs.
const MOST: i64 = 30_000;

/// Nothing for a book that is back in time.
pub fn fee(due: Day, back: Day) -> i64 {
    (due.until(back).max(0) * A_DAY).min(MOST)
}
