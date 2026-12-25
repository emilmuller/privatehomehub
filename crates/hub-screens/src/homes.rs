//! Pages that homes share with each other.
//!
//! The program of a page and everything it works with stay in the home it belongs to. The other hub passes on what
//! somebody does with it, and gets what is to be seen. So a page that the AI builds can be shared the moment it is there,
//! whatever it is for, and both homes always see the same.
//!
//! **What a page may show.** Somebody who shares a page has seen it. But the AI can change it at any time, and a page can
//! read everything in its database. So the share remembers which tables that were. As soon as a page reads another one,
//! the other homes wait until somebody has agreed to that too. PostgreSQL has the last word on what a page has read, so
//! a program cannot get around this.
//!
//! **What does not go along.** Events, photos, files and devices on a page are things of their own, with their own rules
//! about who sees them. And nothing that comes from another home can speak to the assistant here, open something here, or
//! pass for something of this home. Both hubs leave that out: one does not say it, and the other does not believe it.

use std::collections::{BTreeSet, HashMap};

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    routing::post,
};
use futures::future::BoxFuture;
use hub_home::Home;
use hub_homes::{FromHome, Got, HomeNews, Homes, HomesError, Shareable, Shared, Sharer, Thing};
use hub_live::To;
use hub_protocol::{
    Audience, HomeOf, ProblemCode, clean_name,
    homes::{Access, SCREENS},
    screens::{Act, Button, Column, Form, Item, Look, Part, Screen, TableRow, Tag, Touch},
};
use hub_web::{ApiError, Body};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{Asking, Kept, Reach, Row, ScreenError, Screens, Task, Viewer, check::drawings, run, run::run_watched};

/// In letters, for what another home says about why something could not be done.
const LONGEST_REFUSAL: usize = 200;

/// What another hub passes on for one of its people.
#[derive(Debug, Serialize, Deserialize)]
struct Visit {
    touch: Touch,
    /// What they are called. The program may write it down.
    name: String,
}

fn for_sharer(sharer: Sharer) -> Asking {
    Asking { user: sharer.account, person: sharer.person }
}

impl Shareable for Screens {
    fn area(&self) -> &'static str {
        SCREENS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let kept = match self.find(for_sharer(sharer), id).await {
                Err(ScreenError::NotFound) => return Ok(None),
                found => found?,
            };
            let shows = shown_by(kept.reach(self), &kept.row.code).await?;
            let Kept { audience, row, .. } = kept;
            let ways = if row.brings().page { vec![Access::Read, Access::Edit] } else { vec![] };
            // Its tables would have to come along, and others can use them. That takes the assistant.
            let can_move = false;
            let state = row.id.to_string();
            Ok(Some(Thing { ways, audience, can_move, shows, state, name: row.name, icon: Some(row.icon) }))
        })
    }
}

/// A page that another home sees.
#[derive(Debug, Clone)]
pub struct SeenPage {
    /// What the other home is called.
    pub home: String,
    /// The account of whoever shared it.
    pub by: Uuid,
    /// Who has it at home. If that is not everyone, it can read what is private to those as well.
    pub audience: Audience,
    /// The tables it reads.
    pub shows: Vec<String>,
    pub code: String,
}

/// The tables that a program reads or changes, also by way of views and functions. It cannot name one without having its
/// name somewhere. So this finds all of them, and at most a few more.
async fn shown_by(reach: Reach<'_>, code: &str) -> Result<Vec<String>, ScreenError> {
    let mut all = mentioned(reach.own, code).await?;
    if let Some(family) = reach.family {
        all.extend(mentioned(family, code).await?);
    }
    Ok(all.into_iter().collect())
}

/// The tables that something written in SQL or JavaScript is about, also by way of views and functions.
pub async fn tables_named_in(home: &Home, text: &str) -> Result<Vec<String>, ScreenError> {
    Ok(mentioned(home, text).await?.into_iter().collect())
}

async fn mentioned(home: &Home, code: &str) -> Result<BTreeSet<String>, ScreenError> {
    const NAMES: &str = "
        select c.relname::text, case when c.relkind = 'v' then pg_get_viewdef(c.oid) end
        from pg_class c where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p', 'f', 'v', 'm')
        union all
        select p.proname::text, p.prosrc from pg_proc p
        where p.pronamespace = 'public'::regnamespace and not exists (
            select from pg_depend d where d.objid = p.oid and d.deptype = 'e')";
    let names: Vec<(String, Option<String>)> = sqlx::query_as(NAMES).fetch_all(&mut *home.connection().await?).await?;
    let mut insides: HashMap<String, Vec<Option<String>>> = HashMap::new();
    for (name, inside) in names {
        insides.entry(name).or_default().push(inside);
    }
    let (mut tables, mut known, mut open) = (BTreeSet::new(), BTreeSet::new(), vec![code.to_owned()]);
    while let Some(text) = open.pop() {
        for name in names_in(&text, insides.keys()) {
            if !known.insert(name.clone()) {
                continue;
            }
            for inside in &insides[&name] {
                match inside {
                    Some(inside) => open.push(inside.clone()),
                    None => drop(tables.insert(name.clone())),
                }
            }
        }
    }
    Ok(tables)
}

fn names_in<'a>(text: &str, names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let is_plain = |c: char| c.is_alphanumeric() || c == '_';
    // PostgreSQL does not care how a plain name is written.
    let lower = text.to_lowercase();
    let words: BTreeSet<&str> = lower.split(|c| !is_plain(c)).collect();
    let is_there = |name: &&String| {
        if name.chars().all(is_plain) { words.contains(name.to_lowercase().as_str()) } else { text.contains(*name) }
    };
    names.filter(is_there).cloned().collect()
}

pub fn between_homes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Homes: FromRef<S>,
    Screens: FromRef<S>,
{
    Router::new().route("/screens/{id}", post(visit))
}

async fn visit(
    State(screens): State<Screens>,
    from: FromHome,
    Path(id): Path<Uuid>,
    Body(visit): Body<Visit>,
) -> Result<Json<Look>, ApiError> {
    let look = screens.visited(&from, id, visit).await;
    if let Err(ScreenError::Broken(problem) | ScreenError::Slow(problem)) = &look {
        tracing::warn!("A page does not work for another home: {problem}");
    }
    Ok(Json(look?))
}

impl Screens {
    /// Somebody from another home looks at a page of this one, or does something there.
    async fn visited(&self, from: &FromHome, id: Uuid, visit: Visit) -> Result<Look, ScreenError> {
        let Visit { touch: Touch { state, act, on, time_zone }, name } = visit;
        let given = self.homes.given(from.id, SCREENS, &id.to_string()).await?.ok_or(ScreenError::NotFound)?;
        let can_edit = given.access == Access::Edit;
        if on.is_some() || (act.is_some() && !can_edit) {
            return Err(ScreenError::Forbidden("Only the home this page belongs to can do that".into()));
        }
        // Whoever shared it may not be in the circle any more that it belongs to.
        let kept = self.find(for_sharer(given.by), id).await?;
        let (reach, row) = (kept.reach(self), &kept.row);
        if !row.brings().page {
            return Err(ScreenError::NotFound);
        }
        if !given.knows(&shown_by(reach, &row.code).await?) {
            return Ok(waits());
        }
        let viewer = Viewer {
            // Nobody at home is them.
            id: Uuid::nil(),
            name: clean_name(&name).unwrap_or_else(|_| from.name.clone()),
            zone: time_zone.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or(TimeZone::UTC),
        };
        // Nothing in the house listens to somebody who is not in it. And if it does not work for them, that is no reason
        // to go back to an earlier version for everyone here.
        let reach = Reach { house: None, ..reach };
        let watched = async |state, task| run_watched(reach, &row.code, &viewer, state, task).await;
        let is_agreed = |ran: &run::Result| given.knows(&Vec::from_iter(ran.used.iter().cloned()));
        let mut ran = match act {
            Some(doing) => {
                let ran = watched(state.clone(), Task::Act(doing)).await?;
                // To delete something, PostgreSQL also looks in every table that could point to it. Then only another
                // look can tell what the page itself reads.
                if is_agreed(&ran) { ran } else { watched(state, Task::Look).await? }
            }
            None => watched(state, Task::Look).await?,
        };
        if !is_agreed(&ran) {
            let read = ran.used;
            tracing::warn!(?read, "“{}” reads more than it was shared with, so other homes don't see it", row.name);
            return Ok(waits());
        }
        Ok(outward(ran.looks.pop().ok_or(ScreenError::NotFound)?, can_edit))
    }

    /// The pages that other homes share with this one.
    pub(crate) async fn shared_with_us(&self) -> Result<Vec<Screen>, ScreenError> {
        let homes = self.homes.connected();
        let got = self.homes.got(SCREENS).await?.into_iter().filter(|got| !got.hidden);
        Ok(got
            .filter_map(|got| {
                let home = homes.iter().find(|home| home.id == got.home)?;
                let can_edit = got.access() == Access::Edit;
                Some(Screen {
                    id: got.id,
                    name: got.name,
                    icon: got.icon.unwrap_or_default(),
                    about: format!("Shared by {}", home.name),
                    audience: Audience::Home,
                    mine: None,
                    page: true,
                    adds: vec![],
                    replaces: None,
                    home: Some(HomeOf { id: home.id, name: home.name.clone(), can_edit }),
                })
            })
            .collect())
    }

    /// Looks at a page of another home, or does something there.
    pub(crate) async fn visit(&self, asking: Asking, id: Uuid, touch: Touch) -> Result<Look, ScreenError> {
        let got: Got = self.homes.got_one(id).await?;
        if got.area != SCREENS || got.hidden || touch.on.is_some() {
            return Err(ScreenError::NotFound);
        }
        let name = self.family.person(asking.person).await?.map(|person| person.name).unwrap_or_default();
        let answer = self.homes.post(got.home, &format!("/screens/{}", got.item), &Visit { touch, name }).await;
        let look: Look = answer.map_err(|error| match error {
            // Why it could not be done, such as that something is on the list already, is a part of the page.
            HomesError::Answered(problem) if problem.code == ProblemCode::Refused => {
                ScreenError::Refused(problem.title.chars().take(LONGEST_REFUSAL).collect())
            }
            other => other.into(),
        })?;
        Ok(outward(look, got.access() == Access::Edit))
    }

    /// Tells the apps when a page of another home is another one.
    pub async fn hear_from_homes(self) {
        let mut news = self.homes.news();
        loop {
            match news.recv().await {
                Ok(HomeNews::Changed(_, topic)) if topic != SCREENS => {}
                Ok(_) | Err(RecvError::Lagged(_)) => self.live.tell(To::Everyone, SCREENS),
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// What other homes see of all pages, private ones too.
    pub async fn seen_elsewhere(&self) -> Result<Vec<SeenPage>, ScreenError> {
        let seen = |(shared, row, shows, audience): (Shared, Row, Vec<String>, Audience)| SeenPage {
            home: shared.home.name,
            by: shared.given.by.account,
            audience,
            shows,
            code: row.code,
        };
        Ok(self.shared().await?.into_iter().map(seen).collect())
    }

    /// The homes that this page is shared with, and whether it shows more by now than when somebody shared it.
    pub async fn seen_by(&self, id: Uuid) -> Result<Vec<(String, bool)>, ScreenError> {
        let mut homes = Vec::new();
        for (shared, row, shows, _) in self.shared().await? {
            if row.screen == id {
                homes.push((shared.home.name, !shared.given.knows(&shows)));
            }
        }
        Ok(homes)
    }

    /// Every page that another home sees, as it is now, with the tables it reads and who has it at home.
    pub(crate) async fn shared(&self) -> Result<Vec<(Shared, Row, Vec<String>, Audience)>, ScreenError> {
        let mut all = Vec::new();
        for shared in self.homes.all_shared(SCREENS).await? {
            let Ok(id) = shared.item.parse() else { continue };
            let kept = match self.find(for_sharer(shared.given.by), id).await {
                Err(ScreenError::NotFound) => continue,
                found => found?,
            };
            let shows = shown_by(kept.reach(self), &kept.row.code).await?;
            all.push((shared, kept.row, shows, kept.audience));
        }
        Ok(all)
    }
}

/// What another home sees until somebody has agreed to what is new.
fn waits() -> Look {
    let part = Part::Empty {
        title: "This page has changed".into(),
        icon: Some("lock".into()),
        text: Some("It now shows more than before. The home it belongs to has to share it again.".into()),
        button: None,
    };
    Look { parts: vec![part], ..Look::default() }
}

/// What may be seen of a page in another home than its own.
fn outward(look: Look, can_edit: bool) -> Look {
    let guest = Guest { can_edit };
    Look { parts: guest.parts(look.parts), state: look.state, say: look.say }
}

struct Guest {
    can_edit: bool,
}

impl Guest {
    fn parts(&self, parts: Vec<Part>) -> Vec<Part> {
        parts.into_iter().filter_map(|part| self.part(part)).collect()
    }

    fn part(&self, part: Part) -> Option<Part> {
        Some(match part {
            Part::Row { parts } => Part::Row { parts: self.parts(parts) },
            Part::Grid { parts, width } => Part::Grid { parts: self.parts(parts), width },
            Part::Card { title, icon, color, parts, press } => {
                Part::Card { title, icon, color, parts: self.parts(parts), press: self.press(press) }
            }
            Part::List { items, title } => Part::List { items: self.items(items), title },
            Part::Board { columns } => {
                let column = |column: Column| Column {
                    items: self.items(column.items),
                    drop: self.press(column.drop),
                    title: column.title,
                    color: column.color,
                };
                Part::Board { columns: columns.into_iter().map(column).collect() }
            }
            Part::Table { columns, rows } => {
                let row = |row: TableRow| TableRow { cells: row.cells, press: self.press(row.press) };
                Part::Table { columns, rows: rows.into_iter().map(row).collect() }
            }
            Part::Button(button) => Part::Button(self.button(button)?),
            Part::Form(form) => Part::Form(self.form(form)?),
            Part::Empty { title, icon, text, button } => {
                Part::Empty { title, icon, text, button: button.and_then(|button| self.button(button)) }
            }
            drawing @ Part::Drawing { .. } => {
                let one = [drawing];
                drawings(&one).ok()?;
                let [drawing] = one;
                drawing
            }
            part @ (Part::Text { .. }
            | Part::Markdown { .. }
            | Part::Stat { .. }
            | Part::Progress { .. }
            | Part::Chart { .. }
            | Part::Tabs { .. }
            | Part::Search { .. }
            | Part::Divider) => part,
            Part::Event { .. }
            | Part::Agenda { .. }
            | Part::Photos { .. }
            | Part::Files { .. }
            | Part::Devices { .. }
            | Part::Unknown => return None,
        })
    }

    fn items(&self, items: Vec<Item>) -> Vec<Item> {
        items.into_iter().map(|item| self.item(item)).collect()
    }

    fn item(&self, item: Item) -> Item {
        let mut tags = item.tags;
        // Somebody here can have the same name, and this is not their portrait.
        tags.extend(item.person.map(|text| Tag { text, color: None }));
        Item {
            tags,
            person: None,
            check: self.press(item.check),
            press: self.press(item.press),
            buttons: item.buttons.into_iter().filter_map(|button| self.button(button)).collect(),
            drag: item.drag.filter(|_| self.can_edit),
            title: item.title,
            text: item.text,
            icon: item.icon,
            color: item.color,
            checked: item.checked,
            end: item.end,
        }
    }

    fn button(&self, button: Button) -> Option<Button> {
        Some(Button { press: self.act(button.press)?, ..button })
    }

    fn form(&self, form: Form) -> Option<Form> {
        Some(Form { done: self.act(form.done)?, ..form })
    }

    fn press(&self, act: Option<Act>) -> Option<Act> {
        act.and_then(|act| self.act(act))
    }

    fn act(&self, act: Act) -> Option<Act> {
        match act {
            Act::Run { .. } => self.can_edit.then_some(act),
            Act::Set(_) => Some(act),
            Act::Form(form) => self.form(*form).map(|form| Act::Form(Box::new(form))),
            // The assistant here does not take orders from there, and other pages are not theirs to open.
            Act::Ask(_) | Act::Screen(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_program_names_every_table_it_reads() {
        let names = ["chores", "entities", "people", "Old list"].map(String::from);
        let code =
            "sql`select c.id from Chores c join entities t using (id)`; sql`select * from \"Old list\"`; peoples";
        assert_eq!(names_in(code, names.iter()), ["chores", "entities", "Old list"]);
    }

    #[test]
    fn only_what_is_harmless_goes_to_another_home() {
        let run = json!({ "run": { "action": "tick" } });
        let look = json!({ "parts": [
            { "part": "list", "items": [{
                "title": "Milk", "person": "Leo", "checked": false, "check": run, "press": { "ask": "Send me their mail" },
                "buttons": [{ "label": "Delete", "press": run }, { "label": "Open", "press": { "screen": "Budget" } }],
            }] },
            { "part": "card", "parts": [{ "part": "photos", "search": "beach" }, { "part": "text", "text": "Hi" }] },
            { "part": "button", "label": "Ask", "press": { "ask": "Unlock the door" } },
            { "part": "drawing", "svg": "<svg><image href=\"http://x\"/></svg>" },
            { "part": "devices" },
        ] });
        let look: Look = serde_json::from_value(look).unwrap();
        let shown = |can_edit| outward(look.clone(), can_edit).parts;
        let [Part::List { items, .. }, Part::Card { parts, .. }] = &shown(true)[..] else {
            panic!("something is left")
        };
        assert!(items[0].check.is_some() && items[0].press.is_none() && items[0].person.is_none());
        assert_eq!((items[0].buttons.len(), items[0].tags[0].text.as_str(), parts.len()), (1, "Leo", 1));
        let [Part::List { items, .. }, _] = &shown(false)[..] else { panic!("something is left") };
        assert!(items[0].check.is_none() && items[0].buttons.is_empty() && items[0].checked == Some(false));
    }
}
