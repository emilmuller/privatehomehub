//! What the history says about a stretch of time.

use jiff::{SignedDuration, Timestamp};

use crate::{
    History, HistoryError, Kind, Moment, Reading, Series,
    pack::{At, Sums},
    store::{Piece, moment},
};

/// One column of a graph.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Column {
    /// Nothing if there was no number in all this time.
    pub numbers: Option<Numbers>,
    /// For which share of the column there was a number, from 0 to 1.
    pub known: f64,
    /// How many values came in this time. For something that happens, this is the graph.
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Numbers {
    pub lowest: f64,
    pub highest: f64,
    /// By how long each number held. For yes and no, it is the share of the time with yes.
    pub average: f64,
}

struct Graph {
    from: i64,
    to: i64,
    /// Nobody knows yet what comes after this.
    end: i64,
    columns: Vec<(Sums, u32)>,
    /// The column that was needed last, with where it begins and ends. The next value is almost always in it as well.
    near: (usize, i64, i64),
}

impl Graph {
    fn column(&mut self, at: i64) -> usize {
        if !(self.near.1..self.near.2).contains(&at) {
            let column = self.find(at);
            self.near = (column, self.begin(column), self.begin(column + 1));
        }
        self.near.0
    }

    fn find(&self, at: i64) -> usize {
        let part = i128::from(at - self.from) * self.columns.len() as i128 / i128::from(self.to - self.from);
        (part as usize).min(self.columns.len() - 1)
    }

    /// Where a column begins, and so where the one before it ends.
    fn begin(&self, column: usize) -> i64 {
        let (part, columns) = (column as i128 * i128::from(self.to - self.from), self.columns.len() as i128);
        self.from + ((part + columns - 1) / columns) as i64
    }

    /// Something was so from one time until another.
    fn hold(&mut self, (from, reading): &At, to: i64) {
        let (mut from, to) = ((*from).max(self.from), to.min(self.end));
        let Some(number) = reading.as_number() else { return };
        while from < to {
            let column = self.column(from);
            let until = self.near.2.min(to);
            if let Some((sums, _)) = self.columns.get_mut(column) {
                sums.add(Some(number), until - from);
            }
            from = until;
        }
    }

    fn count(&mut self, at: i64, more: u32) {
        if (self.from..self.end).contains(&at) {
            let column = self.column(at);
            if let Some((_, count)) = self.columns.get_mut(column) {
                *count += more;
            }
        }
    }
}

impl History {
    /// Everything between two times in so many columns of the same width. What was so before that holds until the first
    /// value.
    pub fn graph(
        &self,
        series: &Series,
        from: Timestamp,
        to: Timestamp,
        columns: usize,
    ) -> Result<Vec<Column>, HistoryError> {
        let (from, to) = (from.as_millisecond(), to.as_millisecond());
        if columns == 0 || to <= from {
            return Ok(Vec::new());
        }
        let end = to.min(Timestamp::now().as_millisecond());
        let mut graph = Graph { from, to, end, columns: vec![(Sums::default(), 0); columns], near: (0, 0, 0) };
        let holds = series.kind != Kind::Happens;
        let found = self.pieces(series, from, end)?;
        let mut before: Option<At> = None;
        for piece in &found.pieces {
            let opened;
            let moments = match piece {
                Piece::Open(moments) => moments,
                Piece::Packed { first, summary } => {
                    let is_inside = *first >= from && summary.last.0 < end;
                    if is_inside && graph.column(*first) == graph.column(summary.last.0) {
                        if let Some(before) = before.take().filter(|_| holds) {
                            graph.hold(&before, *first);
                        }
                        let column = graph.column(*first);
                        if let Some((sums, _)) = graph.columns.get_mut(column).filter(|_| holds) {
                            sums.merge(&summary.sums);
                        }
                        graph.count(*first, summary.count);
                        before = Some(summary.last.clone());
                        continue;
                    }
                    opened = found.open(*first)?;
                    &opened
                }
            };
            let (Some(first), Some(last)) = (moments.first(), moments.last()) else { continue };
            if let Some(before) = before.take().filter(|_| holds) {
                graph.hold(&before, first.0);
            }
            if holds {
                for pair in moments.windows(2) {
                    if let [one, next] = pair {
                        graph.hold(one, next.0);
                    }
                }
            }
            for (at, _) in moments {
                graph.count(*at, 1);
            }
            before = Some(last.clone());
        }
        if let Some(before) = before.filter(|_| holds) {
            graph.hold(&before, end);
        }
        let widths: Vec<i64> = (0..columns).map(|column| graph.begin(column + 1) - graph.begin(column)).collect();
        let columns = graph.columns.into_iter().zip(widths).map(|((sums, count), width)| Column {
            numbers: (sums.known > 0).then(|| Numbers {
                lowest: sums.lowest,
                highest: sums.highest,
                average: sums.area / sums.known as f64,
            }),
            known: sums.known as f64 / width.max(1) as f64,
            count,
        });
        Ok(columns.collect())
    }

    /// What was last known, also if the device has been gone since then.
    pub fn last_known(&self, series: &Series) -> Result<Option<Moment>, HistoryError> {
        let mut last = self.latest(series);
        while let Some(moment) = last.take_if(|last| last.reading == Reading::Silence) {
            let before = moment.at.checked_sub(SignedDuration::from_millis(1));
            last = before.ok().map(|before| self.at(series, before)).transpose()?.flatten();
        }
        Ok(last)
    }

    /// What was so at this time.
    pub fn at(&self, series: &Series, at: Timestamp) -> Result<Option<Moment>, HistoryError> {
        let at = at.as_millisecond();
        let found = self.pieces(series, at, at)?;
        let mut latest = None;
        for piece in &found.pieces {
            match piece {
                Piece::Packed { first, .. } if *first > at => break,
                Piece::Packed { summary, .. } if summary.last.0 <= at => latest = Some(summary.last.clone()),
                Piece::Packed { first, .. } => latest = last_until(found.open(*first)?, at).or(latest),
                Piece::Open(moments) => latest = last_until(moments.clone(), at).or(latest),
            }
        }
        Ok(latest.map(moment))
    }

    /// The values that came between two times, the earliest first, and not more than `most` of them.
    pub fn moments(
        &self,
        series: &Series,
        from: Timestamp,
        to: Timestamp,
        most: usize,
    ) -> Result<Vec<Moment>, HistoryError> {
        let (from, to) = (from.as_millisecond(), to.as_millisecond());
        let found = self.pieces(series, from, to)?;
        let mut said = Vec::new();
        for piece in &found.pieces {
            let moments = match piece {
                Piece::Packed { summary, .. } if summary.last.0 < from => continue,
                Piece::Packed { first, .. } => found.open(*first)?,
                Piece::Open(moments) => moments.clone(),
            };
            said.extend(moments.into_iter().filter(|(at, _)| (from..to).contains(at)).map(moment));
            if said.len() >= most {
                said.truncate(most);
                break;
            }
        }
        Ok(said)
    }
}

fn last_until(moments: Vec<At>, at: i64) -> Option<At> {
    moments.into_iter().take_while(|(time, _)| *time <= at).last()
}
