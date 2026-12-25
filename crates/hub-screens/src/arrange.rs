//! Which pages the apps show, what they are called and which ones are pinned to Home.
//!
//! What an owner changes for everyone is kept in the database of the family, and what somebody changes for themselves in
//! their own. The apps get the family's changes with their own on top. Each change is a row that can be undone, and
//! nothing of our own pages is ever lost: hidden ones still work, they are only out of the way.

use std::collections::HashMap;

use hub_home::Home;
use hub_protocol::{
    Audience,
    customize::{
        ArrangedPage, Arrangement, Customization, CustomizationState, Customize, PAGES, PageChange, SCREEN, SETTINGS,
        built_in,
    },
    screens::Screen,
};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Asking, Maker, ScreenError, Screens, is_icon, no_icon, versions, versions::list};

/// What a page may be called at most, so that it fits into every menu.
const LONGEST_NAME: usize = 40;

/// The one page that a home cannot change, because it is where people find their way back.
const SETTINGS_NAME: &str = "Settings";

const ONLY_ADMINISTRATORS: &str =
    "Only administrators can change the app for everyone. You can change it for yourself.";

type Kept = (Json<Arrangement>,);

/// Everything that counts in one database, together.
async fn arrangement(home: &Home) -> Result<Arrangement, ScreenError> {
    let query = "select changes from customizations where undone_at is null order by id";
    let rows: Vec<Kept> = match sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await {
        // The AI can delete the table like any other. Then the app is as it came.
        Err(sqlx::Error::Database(error)) if matches!(error.code().as_deref(), Some("42P01" | "42703")) => vec![],
        // Written by hand or by a newer version of the hub. Better a usual menu than none.
        Err(sqlx::Error::ColumnDecode { source, .. }) => {
            tracing::warn!("The arrangement of the pages cannot be read: {source}");
            vec![]
        }
        other => other?,
    };
    let mut all = Arrangement::default();
    rows.into_iter().for_each(|(changes,)| all.then(changes.0));
    Ok(all)
}

/// A page that another one stands in for has the name and the icon of that one, unless somebody chose others.
fn call_by_stand_in(all: &mut Arrangement, screens: &[Screen]) {
    // What somebody has chosen for themselves comes first, and what is for everyone last.
    let of = |wanted: fn(Audience) -> bool| screens.iter().filter(move |screen| wanted(screen.audience));
    let mine = of(|audience| audience == Audience::Private);
    let circles = of(|audience| matches!(audience, Audience::Circle(_)));
    for screen in mine.chain(circles).chain(of(|audience| audience == Audience::Home)) {
        let Some(page) = &screen.replaces else { continue };
        let (has_name, has_icon) = (all.name(page).is_some(), all.icon(page).is_some());
        let page = all.pages.entry(page.clone()).or_default();
        if !has_name {
            page.name = Some(screen.name.clone());
        }
        if !has_icon {
            page.icon = Some(screen.icon.clone());
        }
    }
}

impl Screens {
    /// How the pages are for somebody.
    pub(crate) async fn arrangement(&self, asking: Asking) -> Result<Arrangement, ScreenError> {
        let own = self.private.open(asking.user).await?.home;
        let (mut all, mine, screens) =
            tokio::try_join!(arrangement(&self.family), arrangement(&own), self.list(asking))?;
        all.then(mine);
        call_by_stand_in(&mut all, &screens);
        Ok(all)
    }

    pub(crate) async fn arrangement_of_everyone(&self) -> Result<Arrangement, ScreenError> {
        let (mut all, rows) = tokio::try_join!(arrangement(&self.family), list(&self.family))?;
        let screens: Vec<Screen> = rows.into_iter().map(|row| row.shown(Audience::Home)).collect();
        call_by_stand_in(&mut all, &screens);
        Ok(all)
    }

    /// Every page there is for somebody. Those pinned to Home come first, in their order, and the others by name. For the
    /// AI, which cannot see the apps.
    pub(crate) async fn pages(&self, asking: Asking) -> Result<Vec<ArrangedPage>, ScreenError> {
        let (arrangement, screens) = tokio::try_join!(self.arrangement(asking), self.list(asking))?;
        let page = |key: String, name: &str, about: &str, screen| ArrangedPage {
            name: arrangement.name(&key).unwrap_or(name).to_owned(),
            about: about.to_owned(),
            screen,
            pinned: arrangement.is_pinned(&key),
            hidden: arrangement.is_hidden(&key),
            key,
        };
        let own = PAGES.iter().map(|own| page(own.id.into(), own.name, own.about, None));
        let made = screens.iter().filter(|screen| screen.page && screen.replaces.is_none());
        let made = made.map(|made| page(format!("{SCREEN}{}", made.id), &made.name, &made.about, Some(made.id)));
        let settings = page(SETTINGS.into(), SETTINGS_NAME, "appearance, notifications, the AI and the hub", None);
        let mut all: Vec<ArrangedPage> = own.chain(made).chain([settings]).collect();
        let pinned = arrangement.pinned();
        all.sort_by_cached_key(|page| {
            (pinned.iter().position(|key| *key == page.key).unwrap_or(usize::MAX), page.name.to_lowercase())
        });
        Ok(all)
    }

    pub(crate) async fn customize(
        &self,
        asking: Asking,
        by: Maker,
        is_administrator: bool,
        wanted: Customize,
    ) -> Result<Customization, ScreenError> {
        let Customize { for_everyone, mut changes, why } = wanted;
        if for_everyone && !is_administrator {
            return Err(ScreenError::Forbidden(ONLY_ADMINISTRATORS.into()));
        }
        let names: HashMap<String, String> = self
            .list(asking)
            .await?
            .into_iter()
            .map(|screen| (format!("{SCREEN}{}", screen.id), screen.name))
            .collect();
        let name_of = |key: &str| own_name(key).or_else(|| names.get(key).map(String::as_str));
        let is_gone = |key: &str| key.starts_with(SCREEN) && name_of(key).is_none();
        // An app may not know yet that somebody has deleted a screen.
        changes.pages.retain(|key, _| !is_gone(key));
        if let Some(order) = &mut changes.order {
            order.retain(|key| !is_gone(key));
        }
        for key in changes.pages.keys().chain(changes.order.iter().flatten()) {
            if name_of(key).is_none() {
                return Err(ScreenError::Refused(format!("There is no page called “{key}”")));
            }
        }
        for (key, page) in &mut changes.pages {
            if key == SETTINGS && (page.hidden.is_some() || page.name.is_some() || page.icon.is_some()) {
                return Err(ScreenError::Refused("Settings can be pinned to Home, but not hidden or renamed".into()));
            }
            if let Some(name) = &mut page.name {
                *name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                if name.chars().count() > LONGEST_NAME {
                    return Err(ScreenError::Refused(format!("Use a name with at most {LONGEST_NAME} characters")));
                }
            }
            if let Some(icon) = page.icon.as_deref().filter(|icon| !icon.is_empty() && !is_icon(icon)) {
                return Err(ScreenError::Refused(no_icon(icon)));
            }
        }
        changes.pages.retain(|_, page| *page != PageChange::default());
        if changes == Arrangement::default() {
            return Err(ScreenError::Refused("Nothing would change".into()));
        }
        let title = title(&changes, name_of).to_owned();
        let why = why.filter(|why| !why.trim().is_empty()).unwrap_or_else(|| in_words(&changes, name_of));

        let own;
        let home = if for_everyone {
            &self.family
        } else {
            own = self.private.open(asking.user).await?.home;
            &own
        };
        let (id, at) = match keep(home, &changes, &why, by).await {
            Err(first) => {
                tracing::debug!("Saving a customization failed, so its table is made again: {first}");
                versions::furnish(home).await?;
                keep(home, &changes, &why, by).await?
            }
            Ok(kept) => kept,
        };
        Ok(Customization {
            id,
            screen: None,
            title,
            why,
            audience: if for_everyone { Audience::Home } else { Audience::Private },
            by: by.person,
            by_assistant: by.assistant,
            at: at.to_jiff(),
            state: CustomizationState::Active,
            broken: false,
        })
    }

    /// Everything that was changed about the app for this person, the newest first: pages and programs alike.
    pub(crate) async fn customizations(&self, asking: Asking) -> Result<Vec<Customization>, ScreenError> {
        let mut all = Vec::new();
        for (whose, home) in self.databases(asking).await? {
            all.extend(arranged(&home, whose).await?);
            all.extend(versions::changes(&home, whose).await?);
        }
        all.sort_by_key(|one| std::cmp::Reverse((one.at, one.id)));
        all.truncate(MOST_CHANGES);
        Ok(all)
    }

    /// Undoes one change, or brings it back. Who may do so is whoever could have made it.
    pub(crate) async fn settle(
        &self,
        asking: Asking,
        by: Maker,
        is_administrator: bool,
        id: Uuid,
        undo: bool,
    ) -> Result<(), ScreenError> {
        for (whose, home) in self.databases(asking).await? {
            let (home, for_everyone) = (&home, whose == Audience::Home);
            if is_arranged(home, id).await? {
                if for_everyone && !is_administrator {
                    return Err(ScreenError::Forbidden(ONLY_ADMINISTRATORS.into()));
                }
                let query = "update customizations set undone_at = case when $2 then now() end
                    where id = $1 and (undone_at is null) = $2";
                sqlx::query(query).bind(id).bind(undo).execute(&mut *home.connection().await?).await?;
                return Ok(());
            }
            let done = if undo {
                versions::undo(home, id, by, is_administrator || !for_everyone).await?
            } else {
                versions::restore(home, id, by, is_administrator || !for_everyone).await?
            };
            if done {
                return Ok(());
            }
        }
        Err(ScreenError::NotFound)
    }
}

/// More than this nobody reads.
const MOST_CHANGES: usize = 200;

async fn keep(
    home: &Home,
    changes: &Arrangement,
    why: &str,
    by: Maker,
) -> Result<(Uuid, jiff_sqlx::Timestamp), sqlx::Error> {
    let mut connection = home.connection().await.map_err(|error| match error {
        hub_home::HomeError::Database(error) => error,
        other => sqlx::Error::Protocol(other.to_string()),
    })?;
    let query = "insert into customizations (changes, why, made_by, by_assistant) values ($1, $2, $3, $4)
        returning id, created_at";
    let query = sqlx::query_as(query).bind(Json(changes)).bind(why).bind(by.person).bind(by.assistant);
    query.fetch_one(&mut *connection).await
}

async fn is_arranged(home: &Home, id: Uuid) -> Result<bool, ScreenError> {
    let query = sqlx::query_scalar("select exists (select 1 from customizations where id = $1)").bind(id);
    match query.fetch_one(&mut *home.connection().await?).await {
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => Ok(false),
        other => Ok(other?),
    }
}

async fn arranged(home: &Home, whose: Audience) -> Result<Vec<Customization>, ScreenError> {
    #[derive(sqlx::FromRow)]
    struct Made {
        id: Uuid,
        changes: serde_json::Value,
        why: String,
        made_by: Option<Uuid>,
        by_assistant: bool,
        created_at: jiff_sqlx::Timestamp,
        is_undone: bool,
    }
    let query = "select id, changes, why, made_by, by_assistant, created_at, undone_at is not null as is_undone
        from customizations order by id desc limit 200";
    let made: Vec<Made> = match sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await {
        Err(sqlx::Error::Database(error)) if matches!(error.code().as_deref(), Some("42P01" | "42703")) => vec![],
        other => other?,
    };
    let mut has_order = false;
    let told = made.into_iter().filter_map(|made| {
        let changes: Arrangement = serde_json::from_value(made.changes).unwrap_or_default();
        // Only the last of many moves is one that can be seen. The one before it is back in the list once that is undone.
        let is_a_move = changes.order.is_some() && changes.pages.is_empty() && !changes.reset;
        if is_a_move && has_order && !made.is_undone {
            return None;
        }
        has_order |= changes.order.is_some() && !made.is_undone;
        Some(Customization {
            id: made.id,
            screen: None,
            title: title(&changes, own_name).to_owned(),
            why: made.why,
            audience: whose,
            by: made.made_by,
            by_assistant: made.by_assistant,
            at: made.created_at.to_jiff(),
            state: if made.is_undone { CustomizationState::Undone } else { CustomizationState::Active },
            broken: false,
        })
    });
    Ok(told.collect())
}

/// What one of the pages is called that every home has.
fn own_name(key: &str) -> Option<&'static str> {
    match key {
        SETTINGS => Some(SETTINGS_NAME),
        _ => built_in(key).map(|page| page.name),
    }
}

/// What a change is about.
fn title<'a>(changes: &Arrangement, name_of: impl Fn(&str) -> Option<&'a str>) -> &'a str {
    let mut pages = changes.pages.keys();
    match (pages.next(), pages.next()) {
        (Some(only), None) => name_of(only).unwrap_or("Pages"),
        (None, _) if changes.order.is_some() => "Home",
        _ => "Pages",
    }
}

/// Says what a change does, for the list of changes.
fn in_words<'a>(changes: &Arrangement, name_of: impl Fn(&str) -> Option<&'a str>) -> String {
    let mut words = Vec::new();
    if changes.reset {
        words.push("Reset the pages".to_owned());
    }
    for (key, page) in &changes.pages {
        let name = name_of(key).unwrap_or_default();
        words.extend(page.pinned.map(|pinned| match pinned {
            true => format!("Pinned {name} to Home"),
            false => format!("Unpinned {name} from Home"),
        }));
        words.extend(page.hidden.map(|hidden| format!("{} {name}", if hidden { "Hid" } else { "Showed" })));
        words.extend(page.name.as_ref().map(|new| match new.is_empty() {
            true => format!("Reset the name of {name}"),
            false => format!("Renamed {name} to {new}"),
        }));
        words.extend(page.icon.as_ref().map(|_| format!("Changed the icon of {name}")));
    }
    // A new pin comes with its place.
    if changes.order.is_some() && changes.pages.values().all(|page| page.pinned.is_none()) {
        words.push("Reordered the pinned pages".to_owned());
    }
    words.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_says_what_it_does() {
        let changes = |text| serde_json::from_str::<Arrangement>(text).unwrap();
        let hidden = changes(r#"{"pages":{"posts":{"hidden":true},"mail":{"name":"Post"}}}"#);
        assert_eq!(in_words(&hidden, own_name), "Renamed Mail to Post, Hid Posts");
        let pinned = changes(r#"{"pages":{"mail":{"pinned":true}},"order":["mail"]}"#);
        assert_eq!(in_words(&pinned, own_name), "Pinned Mail to Home");
        assert_eq!(title(&pinned, own_name), "Mail");
        let moved = changes(r#"{"order":["mail"]}"#);
        assert_eq!(in_words(&moved, own_name), "Reordered the pinned pages");
        assert_eq!(title(&moved, own_name), "Home");
        assert_eq!(in_words(&changes(r#"{"reset":true}"#), own_name), "Reset the pages");
    }
}
