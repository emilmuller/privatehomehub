//! A change that breaks a program is rolled back automatically.
//!
//! The hub tries a program before it saves it, but what the family writes later can still trip it up. Whoever looks at it
//! then sees the version before, and somebody who can do something about it finds a notice with what was wrong.
//!
//! Something somebody does is one step with what they see after it, so nothing of it has happened when that fails. If the
//! action itself fails, that may be because of what they typed, and is no reason to go back.

use hub_home::{Home, Preview};
use hub_notice::Asked;
use hub_protocol::notices::{Does, Notice, Press, Thing, ThingKind, Weight};
use serde_json::{Map, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    Guest, Ran, Reach, Row, ScreenError, Task, Viewer,
    on_calendar::emoji,
    on_page::{self, still_shows},
    run,
    run::still_works,
    versions::{self, RESTORED, before, go_back, mark},
};

/// Shows something of a program. If that does not work and it did before the last change, the version before is back.
pub(crate) async fn show(
    reach: Reach<'_>,
    row: &Row,
    viewer: &Viewer,
    state: &Map<String, Value>,
    task: impl Fn() -> Task,
) -> Result<Ran, ScreenError> {
    // Whoever knows already what it gets to says so.
    let guest = if reach.guest.is_none() { Guest::of(&reach, row).await? } else { None };
    let reach = Reach { guest: guest.as_ref().or(reach.guest), ..reach };
    let attempt = async |code: &str| run(reach, code, viewer, state.clone(), task()).await;
    let is_done_by_someone = matches!(task(), Task::Act(_) | Task::Add(_, Some(_)) | Task::Widget(_, Some(_)));
    let blames_program = |error: &ScreenError| match error {
        ScreenError::Broken(_) => !is_done_by_someone,
        ScreenError::Unshown(_) => true,
        _ => false,
    };
    let problem = match attempt(&row.code).await {
        // If it is known to be broken, it has been through this before, and there was nothing to go back to. And what
        // somebody only previews has not happened.
        Err(error) if row.broken.is_none() && Preview::now().is_none() && blames_program(&error) => error,
        other => return other,
    };
    // Somebody may have been changing the tables at that very moment.
    match attempt(&row.code).await {
        Err(error) if blames_program(&error) => {}
        other => return other,
    }
    let words = problem.to_string();
    for earlier in before(reach.own, row).await? {
        if let Ok(ran) = attempt(&earlier.code).await {
            if go_back(reach.own, row, &words, &earlier).await? {
                tracing::warn!("The screen {} is back to an earlier version: {problem}", row.name);
            }
            return Ok(ran);
        }
    }
    // It may only be one tab of it, or one event.
    if state.is_empty() && !is_done_by_someone {
        mark(reach.own, row.id, &words).await?;
    }
    tracing::warn!("The screen {} does not work: {words}", row.name);
    Err(problem)
}

/// What a page of the wiki shows from a database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnPage {
    /// What the page is called.
    pub page: String,
    pub asked: on_page::Asked,
}

/// Something that a change to the tables would break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Broken {
    /// A screen, by its name, with what would be wrong.
    Screen(String, String),
    /// A page of the wiki.
    Page(String, String),
}

/// Finds the programs that a change to the tables would break, before it is final. Remembers which ones work when it
/// begins, because a change is not to blame for the others.
pub struct Watch {
    screens: Vec<Row>,
    pages: Vec<OnPage>,
}

impl Watch {
    /// `connection` is the one that makes the change, in its transaction. `pages` show something of this database.
    pub async fn begin(
        connection: &mut PgConnection,
        reach: Reach<'_>,
        viewer: &Viewer,
        pages: Vec<OnPage>,
    ) -> Result<Self, ScreenError> {
        let mut watch = Self { screens: Vec::new(), pages: Vec::new() };
        for row in versions::list_in(connection).await? {
            // What another home has made cannot run on this connection, which can do more than it may.
            if row.add_on().is_some() {
                continue;
            }
            if still_works(connection, reach, &row.code, viewer).await.is_ok() {
                watch.screens.push(row);
            }
        }
        for page in pages {
            if still_shows(connection, reach, &page.asked, viewer).await.is_ok() {
                watch.pages.push(page);
            }
        }
        Ok(watch)
    }

    /// The first one that has stopped working.
    pub async fn broken(
        &self,
        connection: &mut PgConnection,
        reach: Reach<'_>,
        viewer: &Viewer,
    ) -> Result<Option<Broken>, ScreenError> {
        let there = versions::list_in(connection).await?;
        for row in self.screens.iter().filter(|row| there.iter().any(|now| now.id == row.id)) {
            match still_works(connection, reach, &row.code, viewer).await {
                Err(ScreenError::Broken(problem)) => return Ok(Some(Broken::Screen(row.name.clone(), problem))),
                // It may only be slow, and that is no reason to refuse anything.
                Err(error) => tracing::debug!("It is not clear whether {} still works: {error}", row.name),
                Ok(()) => {}
            }
        }
        for OnPage { page, asked } in &self.pages {
            match still_shows(connection, reach, asked, viewer).await {
                Err(ScreenError::Broken(problem)) => return Ok(Some(Broken::Page(page.clone(), problem))),
                Err(error) => tracing::debug!("It is not clear whether the page {page} still works: {error}"),
                Ok(()) => {}
            }
        }
        Ok(None)
    }
}

/// A program that does not work as it should, or did not until the hub went back.
#[derive(Debug, sqlx::FromRow)]
struct Troubled {
    id: Uuid,
    screen: Uuid,
    name: String,
    icon: String,
    problem: String,
    is_restored: bool,
    made_by: Option<Uuid>,
    created_at: jiff_sqlx::Timestamp,
}

/// What whoever made a program should know about it. If nobody knows who that was, everyone hears of it.
pub(crate) async fn troubles(home: &Home, asked: &Asked, private: bool) -> Result<Vec<Notice>, ScreenError> {
    let query = "select id, screen, name, icon, created_at, coalesce(broken, broken_before, '') as problem,
            broken is null as is_restored, coalesce(made_by, made_before) as made_by from (
            select distinct on (screen) *, lag(broken) over versions as broken_before,
                lag(made_by) over versions as made_before
            from screens where screen is not null window versions as (partition by screen order by id)
            order by screen, id desc
        ) newest where not removed and (broken is not null or why = $1 and created_at > now() - interval '2 days')";
    let found = sqlx::query_as(query).bind(RESTORED).fetch_all(&mut *home.connection().await?).await;
    let found: Vec<Troubled> = match found {
        Err(sqlx::Error::Database(error)) if matches!(error.code().as_deref(), Some("42P01" | "42703")) => vec![],
        other => other?,
    };
    let mine = found.into_iter().filter(|one| one.made_by.is_none_or(|person| person == asked.person));
    Ok(mine.map(|one| notice(one, private)).collect())
}

fn notice(one: Troubled, private: bool) -> Notice {
    let Troubled { id, screen, name, icon, problem, is_restored, created_at, .. } = one;
    let (title, text) = if is_restored {
        (format!("{name} was restored to an earlier version"), "The newer version had an error.")
    } else {
        (format!("{name} isn't working"), "It has an error that the assistant can fix.")
    };
    let ask = if is_restored {
        format!(
            "The newest version of “{name}” had an error, so an earlier one was restored. Fix the error and bring back what was new. The error was: {problem}"
        )
    } else {
        format!("“{name}” isn't working. Fix it. The error is: {problem}")
    };
    Notice {
        id: format!("version:{id}"),
        kind: "version".into(),
        icon: emoji(&icon).map_or("🛠️", |emoji| emoji.as_str()).into(),
        title,
        text: text.into(),
        weight: Weight::default(),
        at: Some(created_at.to_jiff()),
        people: vec![],
        private,
        about: None,
        opens: Some(Thing::new(ThingKind::Screen, screen)),
        presses: vec![Press { label: "Fix with assistant".into(), does: Does::Ask(ask) }],
    }
}
