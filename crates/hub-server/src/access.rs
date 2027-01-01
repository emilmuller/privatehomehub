//! Who can see something and where it is kept, for anything in the hub, whichever part of it that is from.

use std::collections::HashSet;

use axum::{Json, Router, extract::State, routing::post};
use futures::{StreamExt, TryStreamExt};
use hub_changes::Viewer;
use hub_index::{HomeSource, Key, Reader, Thing};
use hub_protocol::{
    Audience,
    access::{
        Access, Added, AppMay, AssistantMay, Kept, KeptIn, SeenByLink, SeenElsewhere, SharedAs, Standing, Through,
        Unasked,
    },
    apps::{self, ConnectedApp},
    homes::{FILES, Sharing},
    search::Named,
};
use hub_web::{ApiError, SignedIn};

use crate::app::App;

/// Nobody has more in front of them.
const MOST: usize = 500;
/// As many are looked up at the same time.
const AT_ONCE: usize = 8;

/// What the changes call a page, too.
const PAGE: &str = "page";
const AUTOMATION: &str = "automation";

pub fn router() -> Router<App> {
    Router::new().route("/access", post(access)).route("/access/now", post(standing))
}

/// How these are right now, for a list that says of each who can see it.
async fn standing(
    State(app): State<App>,
    me: SignedIn,
    Json(mut which): Json<Vec<Named>>,
) -> Result<Json<Vec<Standing>>, ApiError> {
    which.truncate(MOST);
    let keys: Vec<_> = which.iter().map(|one| Key::new(one.source.clone(), one.id)).collect();
    let found = find(&app, &me, &keys).await?;
    let seen: Vec<_> = found.iter().map(|(_, thing)| thing.key.clone()).collect();
    let attached = app.attachments.count(&Reader::from(&me), &seen).await?;
    let is_only_here = app.homes.connected().is_empty() && app.homes.with_links().await?.is_empty();
    let standing = found.into_iter().map(async |(audience, thing)| {
        let attachments = attached.get(&thing.key).copied().unwrap_or_default();
        let which = Named { source: thing.key.source.into_owned(), id: thing.key.id };
        let outside = if is_only_here { Outside::default() } else { outside(&app, &me, &which).await? };
        let mut homes: Vec<_> = outside.homes.into_iter().map(|seen| seen.with.home).collect();
        homes.sort();
        homes.dedup();
        let by_link = !outside.links.is_empty();
        Ok::<_, ApiError>(Standing { which, name: thing.title, audience, homes, by_link, attachments })
    });
    Ok(Json(futures::stream::iter(standing).buffered(AT_ONCE).try_collect().await?))
}

/// What there is to know of these for this person. Pages and automations are not in the index, because their programs are
/// nothing to search for.
async fn find(app: &App, me: &SignedIn, keys: &[Key]) -> Result<Vec<(Audience, Thing)>, ApiError> {
    let mut found = app.index.standing(&Reader::from(me), keys).await.map_err(ApiError::internal)?;
    let known: HashSet<_> = found.iter().map(|(_, thing)| thing.key.id).collect();
    let left = keys.iter().filter(|key| key.source == HomeSource::NAME && !known.contains(&key.id));
    let left: Vec<_> = left.map(|key| key.id).collect();
    let pages = app.screens.named(me.into(), &left).await?.into_iter().map(|page| (PAGE, page));
    let automations = app.automations.named(me.user_id, me.person_id, &left).await?.into_iter();
    found.extend(pages.chain(automations.map(|one| (AUTOMATION, one))).map(|(kind, (audience, id, name))| {
        let thing = Thing {
            key: Key::new(HomeSource::NAME, id),
            version: 0,
            kind: kind.into(),
            title: name,
            within: String::new(),
            parts: vec![],
            at: None,
            labels: vec![],
            with: vec![],
        };
        (audience, thing)
    }));
    Ok(found)
}

/// Who can see something outside of this home.
#[derive(Default)]
struct Outside {
    /// Under which name people share it with them.
    shared_as: Option<SharedAs>,
    homes: Vec<SeenElsewhere>,
    links: Vec<SeenByLink>,
}

async fn outside(app: &App, me: &SignedIn, which: &Named) -> Result<Outside, ApiError> {
    let extent = app.homes.how_far(me.user_id, which.id).await?;
    let item = which.id.to_string();
    let (shared_as, with, link) = match extent.itself {
        Some((area, Sharing { can_move, why_stays, why_not, with, link, .. })) => {
            (Some(SharedAs { area: area.into(), item, can_move, why_stays, why_not }), with, link.on().cloned())
        }
        // Such as a post, which says itself whom it is for.
        None => (None, app.homes.shared_with(&which.source, &item).await?, None),
    };
    let mut homes: Vec<_> = with.into_iter().map(|with| SeenElsewhere { with, through: None }).collect();
    let mut links: Vec<_> = link.into_iter().map(|link| SeenByLink { link, through: None }).collect();
    for around in extent.around {
        let through = Through { area: around.area, item: around.id.to_string(), name: around.name };
        links.extend(around.link.map(|link| SeenByLink { link, through: Some(through.clone()) }));
        homes.extend(around.with.into_iter().map(|with| SeenElsewhere { with, through: Some(through.clone()) }));
    }
    Ok(Outside { shared_as, homes, links })
}

async fn access(State(app): State<App>, me: SignedIn, Json(which): Json<Named>) -> Result<Json<Access>, ApiError> {
    let key = Key::new(which.source.clone(), which.id);
    let found = find(&app, &me, std::slice::from_ref(&key)).await?;
    let (audience, thing) = found.into_iter().next().ok_or_else(ApiError::not_found)?;
    // The assistant looks with other eyes, and does not find what is hidden from it.
    let its_eyes = Reader::who_lives_here(me.user_id, me.person_id);
    // It writes most of the pages and automations, and can read each.
    let can_read = [PAGE, AUTOMATION].contains(&&*thing.kind)
        || app.index.are_there(&its_eyes, std::slice::from_ref(&key)).await.contains(&key);
    let Outside { shared_as, homes, links } = outside(&app, &me, &which).await?;
    let assistant = match app.agents.is_ready() {
        true => Some(AssistantMay {
            can_read,
            sent_to: app.agents.sends_to(me.user_id, me.person_id).await.map_err(ApiError::internal)?,
            unasked: match which.source == FILES && thing.kind == "photo" {
                true => Some(unasked(&app, &me, audience).await),
                false => None,
            },
        }),
        false => None,
    };
    let apps = app.vault.apps(me.user_id).await?.into_iter();
    let apps = apps.filter_map(|one| app_may(one, &which.source, &thing.kind, audience, can_read)).collect();
    let (place, backups) = app.backups.places();
    let place = match which.source == FILES && thing.kind != "album" && thing.kind != "folder" {
        true => KeptIn::Files { place: (!place.own).then_some(place.name) },
        false => KeptIn::Database,
    };
    Ok(Json(Access {
        added: added(&app, &me, &which).await?,
        which,
        kind: thing.kind.into_owned(),
        name: thing.title,
        within: thing.within,
        audience,
        shared_as,
        homes,
        links,
        assistant,
        apps,
        kept: Kept { place, backups },
    }))
}

/// Whether the AI looks at photos that these people can see, which it does to put them in order.
async fn unasked(app: &App, me: &SignedIn, audience: Audience) -> Unasked {
    let whose = match audience {
        Audience::Home => (None, None),
        Audience::Circle(circle) => (Some(circle), None),
        Audience::Private => (Some(me.user_id), Some((me.user_id, me.person_id))),
    };
    match app.agents.looks_at_photos(whose).await {
        Some((model, _)) => Unasked::On(model),
        None => Unasked::Off,
    }
}

/// Whether an app of theirs can read something of this kind.
fn app_may(app: ConnectedApp, source: &str, kind: &str, audience: Audience, for_the_ai: bool) -> Option<AppMay> {
    if audience != Audience::Home && !app.allowed.private {
        return None;
    }
    let area = match kind {
        _ if source == FILES => hub_files::AREA,
        "calendar" | "event" => hub_calendar::AREA,
        _ => hub_agent::AREA,
    };
    let allowed = app.allowed.areas.get(area.id).copied();
    // Whoever may use the data of the home gets to everything that the assistant does.
    let as_the_ai = app.allowed.areas.get(hub_agent::AREA.id).copied().filter(|_| for_the_ai);
    let most = allowed.max(as_the_ai)?;
    Some(AppMay { id: app.id, name: app.name, can_write: most == apps::Access::Write })
}

async fn added(app: &App, me: &SignedIn, which: &Named) -> Result<Option<Added>, ApiError> {
    if which.source == HomeSource::NAME {
        return Ok(app.history.added(Viewer::from(&**me), which.id).await?);
    }
    if which.source != FILES {
        return Ok(None);
    }
    let viewer = app.files.viewer(me.user_id, me.person_id, false).await?;
    let Ok(file) = app.files.file(&viewer, which.id).await else { return Ok(None) };
    let owner = app.vault.owners().await?.into_iter().find(|(account, _)| *account == file.uploaded_by);
    let by = match owner {
        Some((_, person)) => app.home.person(person).await?,
        None => None,
    };
    Ok(Some(Added { by, by_assistant: false, at: file.added_at }))
}
