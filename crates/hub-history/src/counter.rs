//! What a counter says about a stretch of time, such as the one for the energy that a plug has measured.

use jiff::{SignedDuration, Timestamp};

use crate::{History, HistoryError, Moment, Series};

/// A device that was gone at the beginning has counted on. So far back, its last number is looked for.
const LOOK_BACK: SignedDuration = SignedDuration::from_hours(7 * 24);
/// Far more values than a device tells in a month.
const MOST: usize = 1_000_000;

impl History {
    /// By how much a counter went up in so many columns of the same width, and nothing where nobody knows it. Between two
    /// values it went up evenly, as far as anybody knows.
    ///
    /// A counter that suddenly says much less has begun again at nothing. One that says a little less was only rounded.
    pub fn rises(
        &self,
        series: &Series,
        from: Timestamp,
        to: Timestamp,
        columns: usize,
    ) -> Result<Vec<Option<f64>>, HistoryError> {
        let now = Timestamp::now();
        let (begin, end) = (from.as_millisecond(), to.as_millisecond());
        if columns == 0 || end <= begin {
            return Ok(Vec::new());
        }
        let is_number = |moment: &Moment| moment.reading.as_number().is_some();
        let before = match self.at(series, from)? {
            Some(moment) if !is_number(&moment) => {
                let earlier = self.moments(series, from - LOOK_BACK, from, MOST)?;
                earlier.into_iter().rfind(is_number)
            }
            other => other,
        };
        let mut all: Vec<Moment> = before.into_iter().collect();
        all.extend(self.moments(series, from, to, MOST)?);
        if to < now {
            all.extend(self.moments(series, to, now, MOST)?.into_iter().find(is_number));
        }
        let numbers = all.iter().filter_map(|moment| Some((moment.at.as_millisecond(), moment.reading.as_number()?)));
        let numbers: Vec<(i64, f64)> = numbers.collect();
        let Some((first, _)) = numbers.first() else { return Ok(vec![None; columns]) };

        let width = (end - begin) as f64 / columns as f64;
        let begins = |column: usize| begin as f64 + column as f64 * width;
        let is_known =
            |column: usize| begins(column + 1) > *first as f64 && begins(column) < now.as_millisecond() as f64;
        let mut rises: Vec<Option<f64>> = (0..columns).map(|column| is_known(column).then_some(0.)).collect();
        for pair in numbers.windows(2) {
            let [(since, was), (at, is)] = *pair else { continue };
            let rise = match is - was {
                rise if rise >= 0. => rise,
                _ if is < was / 2. => is.max(0.),
                _ => continue,
            };
            // Two values at the same time would divide by nothing.
            let (since, at) = (since as f64, (at as f64).max(since as f64 + 1.));
            let place = |time: f64| (((time - begin as f64) / width).floor().max(0.) as usize).min(columns - 1);
            if rise == 0. || at <= begin as f64 || since >= end as f64 {
                continue;
            }
            for column in place(since)..=place(at) {
                let time = at.min(begins(column + 1)) - since.max(begins(column));
                if let Some(Some(sum)) = rises.get_mut(column).filter(|_| time > 0.) {
                    *sum += rise * time / (at - since);
                }
            }
        }
        Ok(rises)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Reading};

    /// A day that is over, and how much was counted in each of its hours.
    fn hours(values: &[(f64, Reading)], from: f64, to: f64) -> Vec<Option<f64>> {
        let history = History::in_memory().unwrap();
        let series = Series { device: "plug".into(), name: "energy".into(), unit: None, kind: Kind::Holds };
        let start: Timestamp = "2026-06-01T00:00:00Z".parse().unwrap();
        let at = |hours: f64| start + SignedDuration::from_secs_f64(hours * 3600.);
        for (time, reading) in values {
            history.record(&series, at(*time), reading.clone());
        }
        let rises = history.rises(&series, at(from), at(to), (to - from) as usize).unwrap();
        rises.into_iter().map(|rise| rise.map(|rise| (rise * 1000.).round() / 1000.)).collect()
    }

    #[test]
    fn it_goes_up_evenly_between_two_values() {
        let all = [(0., Reading::Number(10.)), (2., Reading::Number(12.)), (2.5, Reading::Number(12.5))];
        assert_eq!(hours(&all, 0., 4.), [Some(1.), Some(1.), Some(0.5), Some(0.)]);
        // What was before, and what comes after, counts for the time in between.
        assert_eq!(hours(&all, 1., 2.), [Some(1.)]);
        assert_eq!(hours(&all, -2., 1.), [None, None, Some(1.)]);
    }

    #[test]
    fn a_device_that_is_gone_counts_on() {
        let all = [(0., Reading::Number(1.)), (1., Reading::Silence), (4., Reading::Number(3.))];
        assert_eq!(hours(&all, 0., 4.), [Some(0.5); 4]);
        assert_eq!(hours(&all, 2., 4.), [Some(0.5); 2]);
    }

    #[test]
    fn a_counter_can_begin_again() {
        let all = [(0., Reading::Number(50.)), (1., Reading::Number(2.)), (2., Reading::Number(3.))];
        assert_eq!(hours(&all, 0., 2.), [Some(2.), Some(1.)]);
        let rounded = [(0., Reading::Number(50.001)), (1., Reading::Number(50.)), (2., Reading::Number(51.))];
        assert_eq!(hours(&rounded, 0., 2.), [Some(0.), Some(1.)]);
    }

    #[test]
    fn nobody_knows_it_without_a_value() {
        assert_eq!(hours(&[], 0., 2.), [None, None]);
        assert_eq!(hours(&[(0., Reading::Silence)], 0., 2.), [None, None]);
    }
}
