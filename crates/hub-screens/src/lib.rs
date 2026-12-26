//! Screens that the AI makes for whatever a home wants to keep track of.
//!
//! A screen is a small program that says what is to be seen and what people can do there. It is kept as a row in the
//! database it is about, so a screen in the home database is there for everybody the moment it is saved, goes back
//! with a restore point, and moves with a backup.
//!
//! **Privacy.** A shared screen only reaches the home database, whoever looks at it. Otherwise somebody's AI could
//! make one that shows it what others keep to themselves. A private screen belongs to one person or to a circle, is kept in
//! their private database and can change only that.

mod allowed;
mod arrange;
mod brings;
mod check;
mod dates;
mod elements;
mod for_home;
mod guest;
mod handed;
mod heal;
mod homes;
mod libraries;
mod moving;
mod noticing;
mod on_calendar;
mod on_page;
mod outline;
mod routes;
mod rules;
mod run;
mod showing;
mod things;
mod uses;
mod versions;

pub use allowed::{
    OnThePage, Personal, Programs, elements as allowed_elements, hand_back, has_programs, is_short_enough,
    key as permission, programs, start as permissions_on, words as about_permission,
};
pub use brings::{Brings, Every, Rules};
pub use elements::{Acting, Element, acting_in, is_element, is_tag, sharing, uses};
pub use guest::{Brought, FromElsewhere, Guest, bring, welcome};
pub use heal::{Broken, OnPage, Watch};
pub use homes::{SeenPage, between_homes};
pub use hub_design::{is_icon, no_icon};
pub use libraries::bring_libraries;
pub use on_page::{Asked, OnWiki, PageFor};
pub use outline::outline;
pub use routes::router;
use run::On;
pub use run::{Attempt, Elsewhere, Reach, Result as Ran, Task, Viewer, run};
pub use things::Things;
pub use uses::{Asked as AskedOfApp, Found, Use, Uses};
pub use versions::{
    Change, Maker, ONLY_ADMINISTRATORS_REPLACE, Row, Version, code_of, furnish, history, list, remove, save, undo,
};

use std::sync::{Arc, LazyLock, OnceLock};

use futures::future::try_join_all;
use hub_home::{Asking, Home, HomeError, Journal, PrivateHomes};
use hub_homes::{Homes, HomesError};
use hub_libraries::Libraries;
use hub_live::Live;
use hub_plugins::Plugins;
use hub_protocol::{
    Audience, ProblemCode, customize,
    screens::{Agreed, Dated, Doing, Glances, Keep, Look, Screen, Subject, Touch, Twin, Widget},
};
use hub_web::ApiError;
use jiff::{civil::Date, tz::TimeZone};
use serde_json::{Map, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

/// How the AI learns to build them.
pub static GUIDE: LazyLock<String> = LazyLock::new(|| {
    let spots = customize::SPOTS.iter().map(|spot| format!("- `{}`: {}.", spot.id, spot.about));
    let pages = customize::PAGES.iter().map(|page| format!("{} ({})", page.id, page.name));
    let guide = include_str!("guide.md").replace("{spots}", &spots.collect::<Vec<_>>().join("\n"));
    let guide = guide.replace("{pages}", &pages.collect::<Vec<_>>().join(", "));
    format!("{guide}\n{PARTS}\n## Your own design\n{DESIGNING}")
});

/// What a program can use. This is all it takes for something small.
pub const PARTS: &str = include_str!("parts.md");

/// How a program designs something of its own, for the AI.
pub const DESIGNING: &str = include_str!("designing.md");

/// How it writes one that runs on the device, for the AI.
pub const PROGRAMMING: &str = include_str!("programs.md");

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error("This screen doesn't exist")]
    NotFound,
    /// The program does not work. The text says why.
    #[error("{0}")]
    Broken(String),
    /// What somebody did there works, but not what is to be seen after it. So nothing has changed.
    #[error("{0}")]
    Unshown(String),
    /// It ran into the limits. The program may be fine and the computer busy.
    #[error("{0}")]
    Slow(String),
    /// The program did not do it, and says why in words for people.
    #[error("{0}")]
    Refused(String),
    /// Somebody else has to decide that, says this in words for people.
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Home(#[from] HomeError),
    #[error("{0}")]
    Database(#[from] sqlx::Error),
    /// Something with another home.
    #[error("{0}")]
    Homes(#[from] HomesError),
}

/// Whoever looks for one of theirs finds it in a list of this length. The rest is on the page.
const MOST_WIDGETS: usize = 50;

fn most_people_first(audience: Audience) -> u8 {
    match audience {
        Audience::Home => 0,
        Audience::Circle(_) => 1,
        Audience::Private => 2,
    }
}

/// Whether people take these for the same name.
fn is_same(one: &str, other: &str) -> bool {
    one.trim().to_lowercase() == other.trim().to_lowercase()
}

/// Whether it defines a function with this name, such as the one that fills the calendar.
fn defines(code: &str, name: &str) -> bool {
    [format!("function {name}("), format!("const {name} "), format!("{name} =")]
        .iter()
        .any(|start| code.contains(start))
}

/// Whether what a program shows can be another thing a moment later. What an element in it reads counts as well.
pub fn is_live(code: &str) -> bool {
    let is_element = |rest: &str| {
        let tag = rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or_default();
        is_tag(tag)
    };
    code.contains("sql") || code.contains("element(") || code.split('<').skip(1).any(is_element)
}

/// A screen that is there from the first day.
struct First {
    name: &'static str,
    icon: &'static str,
    about: &'static str,
    tables: &'static str,
    code: &'static str,
}

const TO_DO: First = First {
    name: "To-do",
    icon: "chores",
    about: "Tasks, shopping and packing lists",
    tables: include_str!("to_do.sql"),
    code: include_str!("to_do.js"),
};

/// The lists that are there from the first day.
const FIRST_LISTS: &str = "with made as (
        insert into entities (kind, name, created_at)
        select 'list', name, now() + place * interval '1 ms' from unnest($1::text[]) with ordinality first (name, place)
        returning id, name
    ) insert into to_do_lists (id, kind) select id, case name when 'Shopping' then 'shopping' else 'tasks' end from made";

/// A screen that every home had once, and that is a part of [`TO_DO`] now.
struct Former {
    name: &'static str,
    /// How its tables begin.
    tables: &'static str,
    /// Moves what is in them, and puts them away without losing anything.
    moves: &'static str,
}

const FORMER: [Former; 2] = [
    Former { name: "Chores", tables: "chores", moves: include_str!("chores_moves.sql") },
    Former { name: "Packing", tables: "packing_", moves: include_str!("packing_moves.sql") },
];

/// Why there is a version that came with the hub.
const BEGINNING: &str = "Included from the start";
const BETTER: &str = "Replaced by the version from a hub update";

/// What every home has from the first day, and every person for themselves. It belongs to them and the AI, who may change
/// it or throw it out like any other screen. Then it stays the way they want it. As long as nobody did, it gets better
/// with every version of the hub.
pub async fn move_in(home: &Home, whose: Audience) -> Result<(), ScreenError> {
    furnish(home).await?;
    let lists: &[&str] = match whose {
        Audience::Home => &["Chores", "Shopping"],
        Audience::Private => &["Tasks"],
        // Whoever is in it has the page already, and needs another one only for a list that they share.
        Audience::Circle(_) if !has_lists(home).await? => return Ok(()),
        Audience::Circle(_) => &[],
    };
    let First { name, icon, about, tables, code } = TO_DO;
    let mut connection = home.connection().await?;
    let query = "select exists (select 1 from screens where name = $1)";
    let is_known: bool = sqlx::query_scalar(query).bind(name).fetch_one(&mut *connection).await?;
    let (screen, why) = if is_known {
        let query = "select screen, (icon, about, code) <> ($2, $3, $4) from (
                select distinct on (screen) * from screens where screen is not null order by screen, id desc
            ) newest where name = $1 and not removed and from_hub";
        let query = sqlx::query_as(query).bind(name).bind(icon).bind(about).bind(code);
        let Some((there, is_older)) = query.fetch_optional(&mut *connection).await? else { return Ok(()) };
        let mut tx = connection.begin().await?;
        if is_older {
            sqlx::raw_sql(tables).execute(&mut *tx).await?;
        }
        // One can have stayed because something else used its tables, and that can be gone by now.
        take_over(&mut tx, Some(there)).await?;
        tx.commit().await?;
        if !is_older {
            return Ok(home.announce_new_tables(&mut connection).await?);
        }
        (there, BETTER)
    } else {
        let mut tx = connection.begin().await?;
        sqlx::raw_sql(tables).execute(&mut *tx).await?;
        sqlx::query(FIRST_LISTS).bind(lists).execute(&mut *tx).await?;
        let former = take_over(&mut tx, None).await?;
        tx.commit().await?;
        // It keeps its place in the app and its calendar.
        former.map_or((Uuid::now_v7(), BEGINNING), |former| (former, BETTER))
    };
    home.announce_new_tables(&mut connection).await?;
    drop(connection);
    let rules = Some(Rules { when: vec!["to_dos".into()], every: Some(Every::Day) });
    let brings = Brings { page: true, glance: true, calendar: true, plans: true, notices: true, ..Brings::default() };
    let brings = Brings { widget: true, rules, everything: Some("My tasks".into()), ..brings };
    let change =
        Change { screen, name, icon, about, code, why, brings: Some(&brings), from_hub: true, ..Change::default() };
    save(home, &change).await?;
    Ok(())
}

async fn has_lists(home: &Home) -> Result<bool, ScreenError> {
    let mut connection = home.connection().await?;
    let query = "select to_regclass('public.to_do_lists') is not null";
    if !sqlx::query_scalar::<_, bool>(query).fetch_one(&mut *connection).await? {
        return Ok(false);
    }
    Ok(sqlx::query_scalar("select exists (select from to_do_lists)").fetch_one(&mut *connection).await?)
}

/// Moves what was on the former screens, unless somebody has changed one of them or uses its tables for something else.
/// Then that one stays as it is. Returns the place of the new screen: the one that it has already, or else that of the
/// first of them.
async fn take_over(connection: &mut PgConnection, there: Option<Uuid>) -> Result<Option<Uuid>, ScreenError> {
    let all: Vec<(Uuid, String, String, bool)> = sqlx::query_as(
        "select screen, name, code, from_hub from (
            select distinct on (screen) * from screens where screen is not null order by screen, id desc
         ) newest where not removed",
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut place = there;
    for (screen, name, _, from_hub) in &all {
        let Some(former) = FORMER.iter().find(|former| *from_hub && former.name == name) else { continue };
        let mut others = all.iter().filter(|(other, ..)| other != screen && Some(*other) != there);
        let is_used = others.any(|(_, _, code, _)| code.contains(former.tables));
        if is_used {
            continue;
        }
        sqlx::raw_sql(former.moves).execute(&mut *connection).await?;
        // Nobody can go back to these, because their tables are somewhere else now.
        sqlx::query("update screens set broken = 'Its lists are part of To-do now' where screen = $1")
            .bind(screen)
            .execute(&mut *connection)
            .await?;
        if place.is_none() {
            place = Some(*screen);
            continue;
        }
        sqlx::query(
            "insert into screens (screen, name, icon, about, code, why, from_hub, removed, broken)
             select screen, name, icon, about, code, $2, true, true, broken from screens
             where screen = $1 order by id desc limit 1",
        )
        .bind(screen)
        .bind(BETTER)
        .execute(&mut *connection)
        .await?;
    }
    Ok(place)
}

/// What the apps use.
#[derive(Clone)]
pub struct Screens {
    family: Home,
    private: PrivateHomes,
    plugins: Plugins,
    homes: Homes,
    live: Live,
    libraries: Libraries,
    journal: Journal,
    personal: Arc<OnceLock<Arc<dyn Personal>>>,
    trials: Arc<OnceLock<Arc<dyn Trials>>>,
}

/// Pages that somebody tries out with a copy of a database, before anybody has them.
pub trait Trials: Send + Sync {
    /// The copy with this page, and those whose database it is a copy of. `None` if this person tries nothing like that.
    fn copy(&self, asking: Asking, screen: Uuid) -> Option<(Audience, Home)>;
}

/// A page with all that it is made of, for whoever sends a copy of it.
pub struct Parts {
    pub audience: Audience,
    pub home: Home,
    pub row: Row,
    /// The elements that it uses, with those who have them.
    pub elements: Vec<(Audience, Row)>,
}

/// A screen and where it is kept.
struct Kept {
    audience: Audience,
    home: Home,
    row: Row,
}

impl Kept {
    /// Whether it is the page with the same name that these people have.
    fn is_like(&self, row: &Row, audience: Option<Audience>) -> bool {
        let is_ours = row.add_on().is_none() && self.row.add_on().is_none();
        is_ours && Some(self.audience) == audience && self.row.brings().page && is_same(&self.row.name, &row.name)
    }

    fn reach<'a>(&'a self, screens: &'a Screens) -> Reach<'a> {
        screens.reach_of(self.audience, &self.home)
    }
}

impl Screens {
    pub fn new(
        family: Home,
        private: PrivateHomes,
        plugins: Plugins,
        homes: Homes,
        live: Live,
        libraries: Libraries,
        journal: Journal,
    ) -> Self {
        Self {
            family,
            private,
            plugins,
            homes,
            live,
            libraries,
            journal,
            personal: Arc::default(),
            trials: Arc::default(),
        }
    }

    /// Where the pages are that somebody tries out. For when the hub starts.
    pub fn look_for_trials_in(&self, trials: Arc<dyn Trials>) {
        let _ = self.trials.set(trials);
    }

    /// The names of these pages, and who can see each. Those that are gone or not for this person are missing.
    pub async fn named(&self, asking: Asking, ids: &[Uuid]) -> Result<Vec<(Audience, Uuid, String)>, ScreenError> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let all = self.all(asking).await?.into_iter().filter(|kept| ids.contains(&kept.row.screen));
        Ok(all.map(|Kept { audience, row, .. }| (audience, row.screen, row.name)).collect())
    }

    /// Everything that a page is made of, if this person can see it.
    pub async fn parts(&self, asking: Asking, screen: Uuid) -> Result<Parts, ScreenError> {
        let kept = self.find(asking, screen).await?;
        let elements = elements::used_in(kept.reach(self), &kept.row.code).await?;
        let Kept { audience, home, row } = kept;
        Ok(Parts { audience, home, row, elements })
    }

    /// Where it is kept what pages know about one person alone. For when the hub starts.
    pub fn keep_personal_in(&self, personal: Arc<dyn Personal>) {
        let _ = self.personal.set(personal);
    }

    /// Lets the programs in a page find again what they kept for this person.
    async fn hand_back(&self, asking: Asking, on: Uuid, look: &mut Look) {
        let Some(personal) = self.personal.get().filter(|_| has_programs(look)) else { return };
        match personal.kept(asking.user, asking.person, &on.to_string()).await {
            Ok(kept) => hand_back(look, kept),
            Err(error) => tracing::warn!("A program doesn't find what it kept: {error:#}"),
        }
    }

    async fn keep(&self, asking: Asking, on: Uuid, keep: Keep) -> Result<(), ScreenError> {
        is_short_enough(&keep)?;
        if let Some(personal) = self.personal.get() {
            let kept = personal.keep(asking.user, asking.person, on.to_string(), keep).await;
            kept.map_err(|error| {
                tracing::warn!("Cannot keep something for a program: {error:#}");
                ScreenError::Refused("Couldn't save this".into())
            })?;
        }
        Ok(())
    }

    /// Which elements may share what this version of a page hands them, because this person does not want to be asked
    /// again. If nobody knows, they are asked.
    async fn may_share(&self, asking: Asking, on: &Row) -> Vec<Uuid> {
        let Some(personal) = self.personal.get() else { return vec![] };
        let start = allowed::start(&on.id.to_string());
        let keys = personal.beginning_with(asking.user, asking.person, &start).await;
        allowed::elements(&keys.unwrap_or_else(|error| {
            tracing::warn!("Nobody knows what may be shared without asking: {error:#}");
            vec![]
        }))
    }

    async fn always_share(&self, asking: Asking, kept: &Kept, element: Uuid) -> Result<(), ScreenError> {
        // If the element was changed in the meantime, this is not what they said yes to.
        let words = elements::sharing(kept.reach(self), element, &kept.row.name).await?;
        let (Some(words), Some(personal)) = (words, self.personal.get()) else { return Ok(()) };
        let key = allowed::key(&kept.row.id.to_string(), element, &words);
        if let Err(error) = personal.allow(asking.user, asking.person, key).await {
            tracing::warn!("Cannot remember what may be shared without asking: {error:#}");
        }
        Ok(())
    }

    /// Every database with screens that somebody may see: their own, those of their circles and that of the family.
    async fn databases(&self, asking: Asking) -> Result<Vec<(Audience, Home)>, ScreenError> {
        Ok(self.private.everywhere(&self.family, asking.user, asking.person).await?)
    }

    /// Everything that somebody may see, by where it is kept.
    async fn all(&self, asking: Asking) -> Result<Vec<Kept>, ScreenError> {
        let databases = self.databases(asking).await?;
        let lists = try_join_all(databases.iter().map(|(_, home)| list(home))).await?;
        let all = databases.into_iter().zip(lists).flat_map(|((audience, home), rows)| {
            rows.into_iter().map(move |row| Kept { audience, home: home.clone(), row })
        });
        Ok(all.collect())
    }

    async fn list(&self, asking: Asking) -> Result<Vec<Screen>, ScreenError> {
        let kept = self.all(asking).await?.into_iter().map(|kept| kept.row.shown(kept.audience));
        let mut kept: Vec<Screen> = kept.collect();
        // The most people first.
        kept.sort_by_key(|screen| most_people_first(screen.audience));
        let mut all: Vec<Screen> = Vec::with_capacity(kept.len());
        for one in kept {
            // Two that stand in for different pages, or are none, do not share a place. Nor do two for the same people.
            let shares_place = |screen: &&mut Screen| {
                let is_ours = !screen.is_add_on && !one.is_add_on;
                let has_room =
                    is_ours && screen.page && one.page && screen.all().all(|other| other.audience != one.audience);
                has_room && screen.replaces == one.replaces && is_same(&screen.name, &one.name)
            };
            match all.iter_mut().find(shares_place) {
                Some(screen) => {
                    screen.others.push(Twin { id: one.id, audience: one.audience });
                    // Only a private one can show what all of them have.
                    screen.everything = one.everything.or(screen.everything.take());
                    screen.adds.extend(one.adds);
                }
                None => all.push(one),
            }
        }
        all.extend(self.shared_with_us().await?);
        Ok(all)
    }

    /// Where else this person has a page with this name.
    async fn elsewhere(&self, asking: Asking, name: &str) -> Result<Vec<Elsewhere>, ScreenError> {
        let all = self.all(asking).await?.into_iter();
        let others = all.filter(|one| one.audience != Audience::Private && one.row.brings().page);
        let others = others.filter(|one| one.row.add_on().is_none());
        let others: Vec<Kept> = others.filter(|one| is_same(&one.row.name, name)).collect();
        let people: Vec<_> = self.family.people().await?.into_iter().map(|person| (person.id, person.name)).collect();
        let circles = self.private.circles().of(asking.person);
        let elsewhere = others.into_iter().map(|Kept { audience, home, row }| Elsewhere {
            name: audience.label(asking.person, &people, &circles),
            audience,
            home,
            code: row.code,
        });
        Ok(elsewhere.collect())
    }

    /// What a program can read besides its own data because it shows everything that this person has in places like it.
    async fn everywhere(&self, asking: Asking, kept: &Kept) -> Result<Vec<Elsewhere>, ScreenError> {
        match kept.audience == Audience::Private && kept.row.brings().everything.is_some() {
            true => self.elsewhere(asking, &kept.row.name).await,
            false => Ok(vec![]),
        }
    }

    async fn touch(&self, asking: Asking, id: Uuid, mut touch: Touch) -> Result<Look, ScreenError> {
        if let Some(keep) = touch.keep.take() {
            // Also for a page of another home, which has no need to know it.
            return self.keep(asking, id, keep).await.map(|()| Look::default());
        }
        let mut look = self.touched(asking, id, touch).await?;
        self.hand_back(asking, id, &mut look).await;
        Ok(look)
    }

    async fn touched(&self, asking: Asking, id: Uuid, touch: Touch) -> Result<Look, ScreenError> {
        let viewer = self.viewer(asking, touch.time_zone.as_deref()).await?;
        let kept = match self.find(asking, id).await {
            // The other home has said where the libraries are.
            Err(ScreenError::NotFound) if touch.widget.is_none() => return self.visit(asking, id, touch).await,
            found => found?,
        };
        let Touch { mut state, mut act, on, widget, always, agreed, .. } = touch;
        if let Some(element) = always {
            self.always_share(asking, &kept, element).await?;
        }
        let elsewhere = self.everywhere(asking, &kept).await?;
        let is_preview = self.trials.get().is_some_and(|trials| trials.copy(asking, id).is_some());
        let uses = |of: &Kept| self.uses(asking, of, agreed.clone(), is_preview);
        let (own, row) = (uses(&kept), &kept.row);
        let reach = Reach { elsewhere: &elsewhere, uses: own.as_deref(), ..kept.reach(self) };
        let guest = Guest::of(&reach, row).await?;
        let reach = Reach { guest: guest.as_ref(), ..reach };
        let mut said = None;
        if let Some(doing) = act.take_if(|doing| doing.of.is_none() && doing.at.is_some_and(|at| at != kept.audience)) {
            // Whoever sees both screens can do it in the other one as well, and that one says what happens then.
            let there = self.all(asking).await?.into_iter().find(|other| other.is_like(row, doing.at));
            let there = there.ok_or(ScreenError::NotFound)?;
            let act = || Task::Act(doing.clone());
            let uses = uses(&there);
            let reach = Reach { uses: uses.as_deref(), ..there.reach(self) };
            let ran = heal::show(reach, &there.row, &viewer, &state, act).await?;
            if let Some(look) = ran.looks.into_iter().next() {
                if look.asks.is_some() {
                    return Ok(look);
                }
                (state, said) = (look.state, look.say);
            }
        }
        let on = match on {
            Some(subject) if row.brings().adds.contains(&subject.spot) => match thing(reach, subject).await? {
                Some(on) => Some(on),
                None => return Ok(Look::default()),
            },
            // It added something there until just now, or it cannot know the thing.
            Some(_) => return Ok(Look::default()),
            None => None,
        };
        if widget.is_some() && !row.brings().widget {
            return Ok(Look::default());
        }
        let task = || match (&on, &widget, act.clone()) {
            (Some(on), _, act) => Task::Add(on.clone(), act),
            (None, Some(widget), act) => Task::Widget(widget.clone(), act),
            (None, None, Some(doing)) => Task::Act(doing),
            (None, None, None) => Task::Look,
        };
        let mut ran = heal::show(reach, row, &viewer, &state, task).await?;
        let mut look = ran.looks.pop().ok_or(ScreenError::NotFound)?;
        look.say = look.say.or(said);
        if ran.asks {
            look.may_share = self.may_share(asking, row).await;
        }
        bring_libraries(&self.libraries, &mut look).await;
        Ok(look)
    }

    /// What a page can do with the app, for whoever uses it.
    fn uses(&self, asking: Asking, of: &Kept, agreed: Option<Agreed>, is_preview: bool) -> Option<Box<dyn Uses>> {
        let (version, name) = (of.row.id.to_string(), of.row.name.clone());
        let page = OnThePage { version, name, audience: of.audience, agreed, is_preview };
        Some(self.personal.get()?.uses(Some(asking), page))
    }

    /// The screens that put something into the calendar, for somebody with this account.
    async fn with_calendar(&self, user: Uuid, person: Uuid) -> Result<Vec<(Screen, Brings)>, ScreenError> {
        let all = self.all(Asking { user, person }).await?.into_iter().map(|kept| (kept.row.brings(), kept));
        let dated = all.filter(|(brings, _)| brings.calendar);
        Ok(dated.map(|(brings, kept)| (kept.row.shown(kept.audience), brings)).collect())
    }

    /// What a screen puts into the calendar from the first to the last day, both included, for whoever looks.
    pub async fn calendar(
        &self,
        (user, person): (Uuid, Uuid),
        screen: Uuid,
        (from, to): (Date, Date),
        zone: Option<&str>,
    ) -> Result<Vec<Dated>, ScreenError> {
        let asking = Asking { user, person };
        let kept = self.find(asking, screen).await?;
        let viewer = self.viewer(asking, zone).await?;
        Ok(heal::show(kept.reach(self), &kept.row, &viewer, &Map::new(), || Task::Calendar(from, to)).await?.dated)
    }

    /// Runs an action of a screen from outside of it, such as a tick in the calendar.
    pub async fn act(
        &self,
        (user, person): (Uuid, Uuid),
        screen: Uuid,
        doing: Doing,
        zone: Option<&str>,
    ) -> Result<Look, ScreenError> {
        let touch = Touch { act: Some(doing), time_zone: zone.map(str::to_owned), ..Touch::default() };
        let look = self.touch(Asking { user, person }, screen, touch).await?;
        match look.asks {
            Some(question) => Err(ScreenError::Refused(format!("{} Open the page to answer", question.title))),
            None => Ok(look),
        }
    }

    /// What there is to say on Home. Anybody in the room can read it there, so the private screens say nothing. Neither
    /// does one that fails.
    async fn glances(&self, asking: Asking, zone: Option<&str>) -> Result<Glances, ScreenError> {
        let viewer = self.viewer(asking, zone).await?;
        let reach = self.reach_of(Audience::Home, &self.family);
        let mut glances = Glances::new();
        for row in list(&self.family).await?.into_iter().filter(|row| row.brings().glance) {
            match heal::show(reach, &row, &viewer, &Map::new(), || Task::Glance).await {
                Ok(Ran { glance: Some(glance), .. }) => drop(glances.insert(row.screen, glance)),
                Ok(_) => {}
                Err(error) => tracing::debug!("The screen {} has no glance: {error}", row.name),
            }
        }
        Ok(glances)
    }

    /// The widgets that this person can put on the desktop: first those of everyone at home, then those of groups and their
    /// own. Whatever is wrong with one screen is no reason to leave out the others.
    async fn widgets(&self, asking: Asking, zone: Option<&str>) -> Result<Vec<Widget>, ScreenError> {
        let viewer = self.viewer(asking, zone).await?;
        let mut all: Vec<Kept> = self.all(asking).await?.into_iter().filter(|kept| kept.row.brings().widget).collect();
        all.sort_by_key(|kept| most_people_first(kept.audience));
        let mut widgets = Vec::new();
        for kept in all {
            let elsewhere = self.everywhere(asking, &kept).await?;
            let uses = self.uses(asking, &kept, None, false);
            let reach = Reach { elsewhere: &elsewhere, uses: uses.as_deref(), ..kept.reach(self) };
            let row = &kept.row;
            match heal::show(reach, row, &viewer, &Map::new(), || Task::Widgets).await {
                Ok(ran) => widgets.extend(ran.offers.into_iter().take(MOST_WIDGETS).map(|offered| Widget {
                    screen: row.screen,
                    id: offered.id,
                    name: offered.name.unwrap_or_else(|| row.name.clone()),
                    icon: offered.icon.unwrap_or_else(|| row.icon.clone()),
                    about: offered.about.unwrap_or_else(|| row.about.clone()),
                    audience: kept.audience,
                    open: offered.open,
                })),
                Err(error) => tracing::warn!("The screen {} cannot say which widgets it has: {error}", row.name),
            }
        }
        Ok(widgets)
    }

    async fn remove(&self, asking: Asking, id: Uuid) -> Result<(), ScreenError> {
        let kept = self.find(asking, id).await?;
        let by = Maker { person: Some(asking.person), assistant: false };
        remove(&kept.home, id, "Deleted in the app", by).await.map(drop)
    }

    async fn find(&self, asking: Asking, id: Uuid) -> Result<Kept, ScreenError> {
        let trial = self.trials.get().and_then(|trials| trials.copy(asking, id));
        let all = if let Some(copy) = trial { vec![copy] } else { self.databases(asking).await? };
        for (audience, home) in all {
            if let Some(row) = list(&home).await?.into_iter().find(|row| row.screen == id) {
                return Ok(Kept { audience, home, row });
            }
        }
        Err(ScreenError::NotFound)
    }

    /// What a screen gets to that is kept there. Whoever sees a private one also sees what belongs to the family.
    fn reach_of<'a>(&'a self, audience: Audience, own: &'a Home) -> Reach<'a> {
        Reach::new(audience, own, &self.family, Some(&self.plugins))
    }

    async fn viewer(&self, asking: Asking, zone: Option<&str>) -> Result<Viewer, ScreenError> {
        let name = self.family.person(asking.person).await?.map(|person| person.name).unwrap_or_default();
        let zone = zone.and_then(|zone| TimeZone::get(zone).ok()).unwrap_or(TimeZone::UTC);
        Ok(Viewer { id: asking.person, name, zone })
    }
}

/// Looks up what a program is asked to add something to. The app only says which one it is, and here is decided whether
/// the program may know of it: one for everyone never hears of what somebody keeps to themselves. Then it is nothing.
async fn thing(reach: Reach<'_>, Subject { spot, id, day }: Subject) -> Result<Option<On>, ScreenError> {
    let Some(kind) = customize::spot(&spot).map(|spot| spot.kind) else {
        return Ok(Some(On { spot, thing: json!({ "day": day }) }));
    };
    let own = if reach.family.is_some() { "private" } else { "home" };
    for (home, place) in std::iter::once((reach.runs_in(), own)).chain(reach.reads_in().map(|family| (family, "home")))
    {
        let query = sqlx::query_scalar("select name from entities where id = $1 and kind = $2").bind(id).bind(kind);
        let name: Option<String> = query.fetch_optional(&mut *home.connection().await?).await?;
        if let Some(name) = name {
            let thing = json!({ "id": id, "kind": kind, "name": name, "day": day, "place": place });
            return Ok(Some(On { spot, thing }));
        }
    }
    Ok(None)
}

impl From<ScreenError> for ApiError {
    fn from(error: ScreenError) -> Self {
        match error {
            ScreenError::NotFound => Self::not_found(),
            ScreenError::Broken(problem) | ScreenError::Unshown(problem) | ScreenError::Slow(problem) => {
                Self::bad_request(problem)
            }
            ScreenError::Refused(words) => Self::refused(words),
            ScreenError::Forbidden(words) => Self::new(ProblemCode::NotAllowed, words),
            ScreenError::Home(error) => Self::internal(error),
            ScreenError::Database(error) => Self::internal(error),
            ScreenError::Homes(error) => error.into(),
        }
    }
}
