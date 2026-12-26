//! Days without a time, because the library only cares about those.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Days since the first of January in the year 1.
    fn number(self) -> i64 {
        let years: i64 = (1..self.year).map(|year| if is_leap(year) { 366 } else { 365 }).sum();
        let months: i64 = (1..self.month).map(|month| i64::from(length(self.year, month))).sum();
        years + months + i64::from(self.day) - 1
    }

    /// How many days `later` is after this one. Negative when it is before.
    pub fn until(self, later: Day) -> i64 {
        later.number() - self.number()
    }
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 || year % 100 != 0
}

fn length(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
