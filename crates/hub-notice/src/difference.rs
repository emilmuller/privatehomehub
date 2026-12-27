//! What changes would lead to that nobody has made yet.

use std::collections::HashMap;

use futures::future::join_all;
use hub_home::Preview;
use hub_protocol::notices::Notice;
use jiff::{ToSpan, civil::Date};
use tokio::sync::Semaphore;

use crate::{Asked, Lookout, Notices, Result, look, named, order};

/// Changes on more days than this, far from each other, are not all looked into.
const MOST_SPANS: usize = 6;
/// So many days between two changes are looked at as well, because that is one question instead of two.
const CLOSE: i32 = 7;
/// So many parts are asked at the same time.
const AT_ONCE: usize = 4;

/// What would be different for one person.
#[derive(Debug, Clone, Default)]
pub struct Difference {
    /// What would be the matter, and is not now. The most important comes first.
    pub new: Vec<Notice>,
    /// What is the matter now, and would not be any more.
    pub settled: Vec<Notice>,
    /// Some part could not say, so there may be more.
    pub is_incomplete: bool,
}

impl Notices {
    /// Asks every part twice, once as things are and once as if the changes had been made. `days` are those on which
    /// something changes, as far ahead as they may be.
    pub async fn difference(&self, asked: &Asked, preview: &Preview, days: &[Date]) -> Result<Difference> {
        let spans = spans(asked.today(), days);
        let lookouts = self.lookouts();
        // Everybody at home shares the connections to the database, so not all of them ask at the same time.
        let turns = Semaphore::new(AT_ONCE);
        let looks = lookouts.iter().map(async |lookout| {
            let _turn = turns.acquire().await;
            let (now, then) = futures::join!(
                everything(&**lookout, asked, &spans),
                preview.shows(everything(&**lookout, asked, &spans))
            );
            now.and_then(|now| Ok((now, then?))).inspect_err(|error| {
                tracing::warn!("{} cannot say what a change would lead to: {error}", lookout.id());
            })
        });
        let (looks, store) = futures::join!(join_all(looks), self.store(asked.user));
        let known = store?.known().await?;

        let mut difference = Difference::default();
        for look in looks {
            let Ok((mut now, mut then)) = look else {
                difference.is_incomplete = true;
                continue;
            };
            now.retain(|_, notice| known.wants(notice));
            then.retain(|_, notice| known.wants(notice));
            // The same matter in other words is new, such as when it is about another time of the day.
            let is_new = |notice: &Notice| {
                now.get(&notice.id).is_none_or(|now| (&now.title, &now.text) != (&notice.title, &notice.text))
            };
            difference.new.extend(then.values().filter(|notice| is_new(notice)).cloned());
            difference.settled.extend(now.into_values().filter(|notice| !then.contains_key(&notice.id)));
        }
        difference.new = order::arrange(difference.new, &known, asked.now);
        difference.settled = order::arrange(difference.settled, &known, asked.now);
        Ok(difference)
    }
}

/// All that one part has to say, by its id.
async fn everything(
    lookout: &dyn Lookout,
    asked: &Asked,
    spans: &[(Date, Date)],
) -> Result<HashMap<String, Notice>, String> {
    let ahead = async |(from, until): &(Date, Date)| lookout.look_ahead(asked, *from, *until).await;
    let (near, ahead) = futures::join!(look(lookout, asked), join_all(spans.iter().map(ahead)));
    let mut all = near?;
    for ahead in ahead {
        all.extend(named(lookout.id(), ahead?));
    }
    Ok(all.into_iter().map(|notice| (notice.id.clone(), notice)).collect())
}

/// The days around those that change, from the first to the last of each span.
fn spans(today: Date, days: &[Date]) -> Vec<(Date, Date)> {
    let mut days: Vec<Date> = days.iter().copied().filter(|day| *day >= today).collect();
    days.sort_unstable();
    let mut spans: Vec<(Date, Date)> = Vec::new();
    for day in days {
        // Something can last until the next day, or have begun the day before.
        let (from, until) = (day.saturating_sub(1.day()).max(today), day.saturating_add(1.day()));
        match spans.last_mut() {
            Some((_, last)) if (from - *last).get_days() <= CLOSE => *last = until,
            _ => spans.push((from, until)),
        }
    }
    spans.truncate(MOST_SPANS);
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_that_are_close_are_looked_at_together() {
        let day = |text: &str| text.parse::<Date>().unwrap();
        let today = day("2026-12-25");
        let changed = ["2027-03-10", "2026-12-20", "2026-12-25", "2027-03-03", "2026-12-26"].map(day);
        let expected = [("2026-12-25", "2026-12-27"), ("2027-03-02", "2027-03-11")];
        assert_eq!(spans(today, &changed), expected.map(|(from, until)| (day(from), day(until))));
        assert!(spans(today, &[day("2025-01-01")]).is_empty());
    }
}
