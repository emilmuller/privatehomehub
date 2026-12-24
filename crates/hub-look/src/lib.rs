//! How the apps look for each person.
//!
//! The themes themselves are descriptions, see `hub-themes`, and the apps draw them. This is what the hub has to do with
//! it: it keeps which theme somebody chose, so that all of their devices look the same at once, and the themes that were
//! made at home. It also works out when the holidays are, because their days move around and an app does not know them.

mod routes;
mod store;

use hub_dates::{catalogue, rule_days};
use hub_home::{Home, HomeError, PrivateHomes};
use hub_themes::{Choice, Days, Holiday, Theme, Themes, Unfit, When, builtin};
use jiff::{
    ToSpan,
    civil::{Date, date},
    tz::TimeZone,
};
use uuid::Uuid;

pub use routes::router;
use store::{Chosen, Made};

#[derive(Debug, thiserror::Error)]
pub enum LookError {
    #[error("this theme does not exist")]
    NotFound,
    #[error("only whoever made it and the owner can change it")]
    NotYours,
    #[error(transparent)]
    Unfit(#[from] Unfit),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = LookError> = std::result::Result<T, E>;

/// How the apps look. Cheap to clone.
#[derive(Clone)]
pub struct Looks {
    home: Home,
    private: PrivateHomes,
}

/// Who changes something.
#[derive(Debug, Clone, Copy)]
pub struct Who {
    pub person: Uuid,
    pub is_owner: bool,
}

/// Puts the table of this feature into a private database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    home.leave_out_of_search(&[("theme_choice", &["*"])]).await?;
    Chosen::open(home).await.map(drop)
}

/// The same for the database of the home.
pub async fn furnish_family(home: Home) -> Result<()> {
    home.leave_out_of_search(&[("themes", &["*"])]).await?;
    Made::open(home).await.map(drop)
}

impl Looks {
    pub fn new(home: Home, private: PrivateHomes) -> Self {
        Self { home, private }
    }

    /// Everything that an app has to know to look right for somebody, today and for about a year.
    pub async fn of(&self, user: Uuid, today: Date, zone: &TimeZone) -> Result<Themes> {
        let mut all = builtin();
        all.extend(self.made().await?.all().await?);
        let choice = self.chosen(user).await?.choice().await?;
        let days = all.iter().flat_map(|theme| days(theme, today, zone)).collect();
        Ok(Themes { all, choice, days })
    }

    pub async fn choose(&self, user: Uuid, choice: &Choice) -> Result<()> {
        if !self.exists(&choice.theme).await? {
            return Err(LookError::NotFound);
        }
        self.chosen(user).await?.choose(choice).await
    }

    /// Answers with the theme as it is kept, with its id.
    pub async fn make(&self, who: Who, theme: Theme) -> Result<Theme> {
        let theme = fit(theme)?;
        self.made().await?.add(who.person, theme).await
    }

    pub async fn change(&self, who: Who, id: Uuid, theme: Theme) -> Result<Theme> {
        let theme = fit(theme)?;
        let made = self.made().await?;
        made.check(who, id).await?;
        made.change(id, theme).await
    }

    /// Whoever chose it gets the first theme from then on.
    pub async fn delete(&self, who: Who, id: Uuid) -> Result<()> {
        let made = self.made().await?;
        made.check(who, id).await?;
        made.delete(id).await
    }

    async fn exists(&self, id: &str) -> Result<bool> {
        if builtin().iter().any(|theme| theme.id == id) {
            return Ok(true);
        }
        Ok(self.made().await?.all().await?.iter().any(|theme| theme.id == id))
    }

    async fn made(&self) -> Result<Made> {
        Made::open(self.home.clone()).await
    }

    async fn chosen(&self, user: Uuid) -> Result<Chosen> {
        Chosen::open(self.private.open(user).await?.home).await
    }
}

fn fit(theme: Theme) -> Result<Theme> {
    let theme = theme.tidied()?;
    if let Some(When::Holiday(holiday)) = &theme.when
        && holiday.every_year().is_none()
        && known(holiday).is_none()
    {
        let why = format!("“{}” is not a day that the hub knows. Use a date such as 06-23.", holiday.day);
        return Err(Unfit(why).into());
    }
    Ok(theme)
}

/// A day of the catalogue, by its id or by its name.
fn known(holiday: &Holiday) -> Option<&'static catalogue::SpecialDay> {
    catalogue::get(&holiday.day).or_else(|| catalogue::by_name(&holiday.day))
}

/// When a theme is on, from today until about a year from now. An app that does not reach the hub for a while still knows.
fn days(theme: &Theme, today: Date, zone: &TimeZone) -> Vec<Days> {
    let Some(When::Holiday(holiday)) = &theme.when else { return Vec::new() };
    let (before, after) = (i64::from(holiday.before), i64::from(holiday.after));
    // One that began some days ago may still be on.
    let from = today.saturating_sub(60.days());
    let to = today.saturating_add(400.days());
    let (starts, length): (Vec<Date>, i64) = if let Some((month, day)) = holiday.every_year() {
        let years = from.year()..=to.year();
        // In most years the 29th of February is the last day of the month.
        (years.map(|year| date(year, month, 1).with().day(day).build().unwrap_or(date(year, month, 1).last_of_month())).collect(), 1)
    } else if let Some(day) = known(holiday) {
        (rule_days(&day.rule, from, to, zone).into_iter().map(|found| found.day).collect(), i64::from(day.days).max(1))
    } else {
        return Vec::new();
    };
    starts
        .into_iter()
        .map(|day| Days {
            theme: theme.id.clone(),
            from: day.saturating_sub(before.days()),
            to: day.saturating_add((length - 1 + after).days()),
            day,
        })
        .filter(|days| days.to >= today && days.from <= to)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(id: &str, today: Date) -> Days {
        let theme = builtin().into_iter().find(|theme| theme.id == id).unwrap();
        days(&theme, today, &TimeZone::UTC).into_iter().next().unwrap()
    }

    #[test]
    fn holidays_come_when_they_are() {
        let today = date(2026, 12, 24);
        let christmas = next("christmas", today);
        assert_eq!((christmas.from, christmas.day, christmas.to), (date(2026, 12, 1), date(2026, 12, 25), date(2026, 12, 27)));
        assert_eq!(next("new-year", today).day, date(2026, 12, 31));
        assert_eq!(next("holi", today).day, date(2027, 3, 22));
        assert_eq!(next("easter", today).day, date(2027, 3, 28));
        assert_eq!(next("diwali", today).day, date(2027, 10, 29));
    }

    #[test]
    fn every_holiday_of_a_theme_is_known_and_none_hides_another_for_long() {
        for theme in builtin() {
            assert!(fit(theme.clone()).is_ok(), "{}", theme.id);
        }
    }

    #[test]
    fn a_day_of_the_family_comes_every_year() {
        let holiday = Holiday { day: "02-29".into(), before: 1, after: 0 };
        let theme = Theme { id: "leap".into(), when: Some(When::Holiday(holiday)), ..builtin().swap_remove(0) };
        let days = days(&theme, date(2027, 1, 1), &TimeZone::UTC);
        assert_eq!(days.iter().map(|days| days.day).collect::<Vec<_>>(), [date(2027, 2, 28)]);
    }

    #[test]
    fn a_day_that_nobody_knows_is_an_error() {
        let holiday = Holiday { day: "someday".into(), before: 0, after: 0 };
        let theme = Theme { when: Some(When::Holiday(holiday)), ..builtin().swap_remove(0) };
        assert!(matches!(fit(theme), Err(LookError::Unfit(_))));
    }
}
