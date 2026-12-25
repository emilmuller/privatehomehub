//! How the apps look for each person.
//!
//! The themes themselves are in `hub-themes`, and the apps draw them. This is what the hub has to do with it: it keeps
//! which one somebody chose, so that all of their devices look the same at once. It also works out when the holidays are,
//! because their days move around and an app does not know them.

mod chosen;
mod routes;

use hub_dates::{catalogue, rule_days};
use hub_home::{Home, HomeError, PrivateHomes};
use hub_themes::{Choice, Days, Holiday, When, Year, themes};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use uuid::Uuid;

use chosen::Chosen;
pub use routes::router;

#[derive(Debug, thiserror::Error)]
pub enum LookError {
    #[error("this theme does not exist")]
    NotFound,
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = LookError> = std::result::Result<T, E>;

/// How the apps look. Cheap to clone.
#[derive(Clone)]
pub struct Looks(PrivateHomes);

/// Puts the table of this feature into a private database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    home.leave_out_of_search(&[("theme_choice", &["*"])]).await?;
    home.leave_out_of_changes(&["theme_choice"]).await?;
    Chosen::open(home).await.map(drop)
}

impl Looks {
    pub fn new(private: PrivateHomes) -> Self {
        Self(private)
    }

    /// Everything that an app has to know to look right for somebody, today and for about a year.
    pub async fn of(&self, user: Uuid, today: Date, zone: &TimeZone) -> Result<Year> {
        Ok(Year { choice: self.chosen(user).await?.choice().await?, days: holidays(today, zone) })
    }

    /// When somebody last chose a theme, or turned on those of the seasons or holidays.
    pub async fn chosen_at(&self, user: Uuid) -> Result<Option<Timestamp>> {
        self.chosen(user).await?.chosen_at().await
    }

    pub async fn choose(&self, user: Uuid, choice: &Choice) -> Result<()> {
        if hub_themes::get(&choice.theme).is_none() {
            return Err(LookError::NotFound);
        }
        self.chosen(user).await?.choose(choice).await
    }

    async fn chosen(&self, user: Uuid) -> Result<Chosen> {
        Chosen::open(self.0.open(user).await?.home).await
    }
}

/// When the themes of holidays are on, from today until about a year from now. An app that does not reach the hub for a
/// while still knows.
fn holidays(today: Date, zone: &TimeZone) -> Vec<Days> {
    // One that began some days ago may still be on.
    let from = today.saturating_sub(60.days());
    let to = today.saturating_add(400.days());
    let of_theme = |theme: &'static hub_themes::Theme| {
        let Some(When::Holiday(Holiday { day, before, after })) = theme.when else { return Vec::new() };
        let Some(known) = catalogue::get(day) else { return Vec::new() };
        let length = i64::from(known.days).max(1);
        let days = |day: Date| Days {
            theme: theme.id.to_owned(),
            from: day.saturating_sub(i64::from(before).days()),
            to: day.saturating_add((length - 1 + i64::from(after)).days()),
            day,
        };
        rule_days(&known.rule, from, to, zone).into_iter().map(|found| days(found.day)).collect()
    };
    themes().iter().flat_map(of_theme).filter(|days| days.to >= today).collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn every_holiday_comes_when_it_is() {
        let days = holidays(date(2026, 12, 24), &TimeZone::UTC);
        let next = |id: &str| days.iter().find(|days| days.theme == id).unwrap_or_else(|| panic!("{id} never comes"));
        for theme in themes().iter().filter(|theme| matches!(theme.when, Some(When::Holiday(_)))) {
            next(theme.id);
        }
        let christmas = next("christmas");
        assert_eq!(
            (christmas.from, christmas.day, christmas.to),
            (date(2026, 12, 1), date(2026, 12, 25), date(2026, 12, 27))
        );
        assert_eq!(next("diwali").day, date(2027, 10, 29));
    }
}
