//! Finds a server or a skill from whatever somebody types or pastes: a name, a link, the configuration for another
//! program or a command. What it finds shows right away, without a button in between.
//!
//! Whoever pastes a link may not know which of the two is behind it, so both pages where this is take both.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Task, Window, div, px};
use hub_app::{
    Account, Loaded, did_not_work, failure, online,
    words::{capital, listed, many},
};
use hub_client::{
    Error, Session,
    protocol::{
        connectors::Offer,
        skills::{FoundSkills, Lead, Package},
    },
};
use hub_ui::{
    ActiveStyle, Card, Icon, LongField, Reachable, StyledText, Tile, edges, heading, letter_tile, plate, progress_ring,
    smooth,
};

use crate::{
    add::add,
    look::{address, sentence, site},
    package::review,
};

/// Somebody is still typing.
const PAUSE: Duration = Duration::from_millis(250);

/// What somebody is on this page for. The others only show if the text leads there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum For {
    Connectors,
    Skills,
}

pub struct Finder {
    is_for: For,
    text: Entity<TextareaState>,
    /// The best known ones, for whoever has not typed anything.
    known: Loaded<Vec<Hit>>,
    found: Option<Found>,
    /// What is looked for now. Nobody wants the answer any more once this is gone.
    looking: Option<Task<()>>,
    /// The hub is opening one of the skills in the list.
    opening: Option<Opening>,
    _listens: Subscription,
}

struct Found {
    /// What somebody has typed for this.
    text: String,
    hits: Result<Vec<Hit>, SharedString>,
}

struct Opening {
    link: String,
    _task: Task<()>,
}

/// Something that was found.
#[derive(Clone)]
pub enum Hit {
    Server(Box<Offer>),
    Package(Box<Package>),
    /// Skills that nobody has opened yet.
    Lead(Lead),
}

/// Somebody has chosen this one.
pub struct Chosen(pub Hit);

impl EventEmitter<Chosen> for Finder {}

impl Finder {
    pub fn new(is_for: For, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true).placeholder(match is_for {
                For::Connectors => "Name, link, configuration or command",
                For::Skills => "Word, link, command or the text of a skill",
            })
        });
        let listens = cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.look(window, cx),
            InputEvent::PressEnter { shift: false, .. } => this.take_only_one(window, cx),
            _ => cx.notify(),
        });
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.known, search(session, is_for, String::new()));
        Self { is_for, text, known: Loaded::Loading, found: None, looking: None, opening: None, _listens: listens }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        (self.found, self.looking, self.opening) = (None, None, None);
        cx.notify();
    }

    fn typed(&self, cx: &Context<Self>) -> String {
        self.text.read(cx).value().trim().to_owned()
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed(cx);
        self.opening = None;
        if text.is_empty() {
            (self.found, self.looking) = (None, None);
        } else if self.found.as_ref().is_none_or(|found| found.text != text) {
            let (session, is_for) = (Account::session(cx), self.is_for);
            self.looking = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let words = text.clone();
                let Ok(call) = this.update(cx, |_, cx| online(cx, search(session, is_for, words))) else { return };
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    let hits = answer.map_err(|error| failure(&error, cx));
                    this.found = Some(Found { text, hits });
                    this.looking = None;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// What Enter does, where there is nothing to choose.
    fn take_only_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_new = self.looking.is_none();
        if let Some(Found { hits: Ok(hits), .. }) = self.found.as_ref().filter(|_| is_new)
            && let [hit] = &hits[..]
        {
            self.choose(hit.clone(), window, cx);
        }
    }

    fn choose(&mut self, hit: Hit, window: &mut Window, cx: &mut Context<Self>) {
        match hit {
            Hit::Server(offer) if offer.refused.is_some() => {}
            Hit::Lead(lead) => self.open(lead, window, cx),
            hit => cx.emit(Chosen(hit)),
        }
    }

    /// Has the hub download what is behind it, because nobody can choose what they have not seen.
    fn open(&mut self, lead: Lead, window: &mut Window, cx: &mut Context<Self>) {
        let (session, link) = (Account::session(cx), lead.link.clone());
        let answer = online(cx, async move { session.look_for_skills(&link).await });
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.opening = None;
                match answer {
                    Ok(FoundSkills { package: Some(package), .. }) => cx.emit(Chosen(Hit::Package(Box::new(package)))),
                    Ok(_) => this.found = Some(Found { text: String::new(), hits: Ok(Vec::new()) }),
                    Err(error) => did_not_work("The skills weren't opened.", &error, cx),
                }
                cx.notify();
            });
        });
        self.opening = Some(Opening { link: lead.link, _task: task });
        cx.notify();
    }

    fn is_opening(&self, hit: &Hit) -> bool {
        matches!((hit, &self.opening), (Hit::Lead(lead), Some(opening)) if opening.link == lead.link)
    }

    /// One of those that many people know, as a tile.
    fn tile(&self, index: usize, hit: &Hit, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chosen = hit.clone();
        let pick = cx.listener(move |this, _, window, cx| this.choose(chosen.clone(), window, cx));
        let style = cx.style();
        let Look { name, about, .. } = Look::of(hit);
        let front = match self.is_opening(hit) {
            true => progress_ring(("opening", index), px(36.), cx).into_any_element(),
            false => letter_tile(&name, px(36.), cx).into_any_element(),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(name.clone()))
            .child(div().text_caption(&style).line_clamp(2).children(about));
        let inside = div().flex().items_center().gap(px(12.)).child(front).child(words);
        div().flex_1().min_w(px(240.)).child(Tile::new(("known", index), name, pick).child(inside))
    }

    /// One that was found, with where it is from.
    fn row(&self, index: usize, is_last: bool, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Look { name, about, place, refused } = Look::of(hit);
        let front = match (hit, self.is_opening(hit)) {
            (_, true) => progress_ring(("opening", index), px(36.), cx).into_any_element(),
            (Hit::Server(_), false) => letter_tile(&name, px(36.), cx).into_any_element(),
            _ => plate(Icon::Idea.size(px(20.)).text_color(c.accent_text), c.subtle_hover).into_any_element(),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(name))
            .children(about.filter(|_| refused.is_none()).map(|it| div().text_note(&style).line_clamp(2).child(it)))
            .child(div().text_caption(&style).truncate().child(place))
            .children(refused.clone().map(|why| div().text_caption(&style).text_color(c.waiting_text).child(why)));
        let row = div()
            .id(("found", index))
            .map(|this| edges(this, index == 0, is_last, &style))
            .flex()
            .items_center()
            .gap(px(14.))
            .min_h(px(56.))
            .px(px(16.))
            .py(px(10.))
            .when(index > 0, |this| this.border_t_1().border_color(c.divider))
            .child(front)
            .child(words);
        if refused.is_some() {
            return row.into_any_element();
        }
        let chosen = hit.clone();
        row.child(Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, window, cx| this.choose(chosen.clone(), window, cx)))
            .into_any_element()
    }

    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = |words: SharedString, cx: &Context<Self>| {
            let style = cx.style();
            div().px(px(2.)).text_note(&style).child(words).into_any_element()
        };
        let Some(found) = &self.found else {
            if self.looking.is_some() {
                let ring = progress_ring("looking", px(22.), cx);
                return div().flex().justify_center().py(px(20.)).child(ring).into_any_element();
            }
            let known = self.known.ready().cloned().unwrap_or_default();
            let tiles: Vec<_> = known.iter().enumerate().map(|(index, hit)| self.tile(index, hit, cx)).collect();
            let tiles = div().flex().flex_wrap().gap(px(2.)).p(px(6.)).children(tiles);
            return Card::new().flush().child(tiles).into_any_element();
        };
        match &found.hits {
            Err(why) => quiet(why.clone(), cx),
            Ok(hits) if hits.is_empty() => {
                let words = match self.is_for {
                    For::Connectors => "No results. If the service has an MCP server, paste its link here.",
                    For::Skills => "No results. Paste a link to the skill or its repository here.",
                };
                quiet(words.into(), cx)
            }
            Ok(hits) => {
                let hits = hits.clone();
                let rows: Vec<_> = hits
                    .iter()
                    .enumerate()
                    .map(|(index, hit)| self.row(index, index + 1 == hits.len(), hit, cx))
                    .collect();
                Card::new().flush().children(rows).into_any_element()
            }
        }
    }
}

/// Goes on with what somebody has chosen, in a dialog of its own.
pub fn choose<T>(finder: &Entity<Finder>, chosen: &Chosen, window: &mut Window, cx: &mut Context<T>) {
    let Chosen(hit) = chosen;
    let hit = hit.clone();
    finder.update(cx, |finder, cx| finder.clear(window, cx));
    // The dialog reads the window, so it opens when this update is over.
    window.defer(cx, move |window, cx| match hit {
        Hit::Server(offer) => add(*offer, window, cx),
        Hit::Package(package) => review(*package, window, cx),
        Hit::Lead(_) => {}
    });
}

/// How something that was found looks, whatever it is.
struct Look {
    name: String,
    about: Option<String>,
    /// What it is and where it is from.
    place: String,
    refused: Option<String>,
}

impl Look {
    fn of(hit: &Hit) -> Self {
        match hit {
            Hit::Server(offer) => {
                let place = site(&offer.place);
                let place = match &offer.publisher {
                    Some(publisher) if *publisher != place => format!("{place}, published by {publisher}"),
                    _ => place,
                };
                let refused = offer.refused.as_deref().map(sentence);
                Self { name: offer.name.clone(), about: offer.about.clone(), place, refused }
            }
            Hit::Package(package) => {
                let kinds = [
                    (package.skills.len(), "skill", "skills"),
                    (package.instructions.len(), "file with instructions", "files with instructions"),
                    (package.servers.len(), "connector", "connectors"),
                ];
                let kinds = kinds.into_iter().filter(|(count, ..)| *count > 0);
                let has = listed(kinds.map(|(how_many, one, more)| many(how_many, one, more)));
                let of_one = package.skills.first().filter(|_| package.skills.len() == 1).map(|one| one.about.clone());
                let place = match &package.publisher {
                    Some(publisher) => format!("{}, published by {publisher}", capital(&has)),
                    None => capital(&has),
                };
                let about = package.about.clone().or(of_one);
                Self { name: package.name.clone(), about, place, refused: None }
            }
            Hit::Lead(lead) => {
                let kind = if lead.is_collection { "Collection of skills" } else { "Skill" };
                let place = format!("{kind}, published by {}", lead.publisher);
                Self { name: lead.name.clone(), about: Some(lead.about.clone()), place, refused: None }
            }
        }
    }
}

/// They become pages of the wiki, which can't take them yet.
const CAN_ADD_SKILLS: bool = false;

/// Everything that this text leads to. Without any text, what many people know.
async fn search(session: Session, is_for: For, text: String) -> Result<Vec<Hit>, Error> {
    // Only a link or something longer can lead to the other kind. A word would find too much.
    let is_word = !text.contains(['/', ':', '{', '\n']);
    let servers = async {
        if is_word && is_for != For::Connectors { Ok(Vec::new()) } else { session.look_for_connectors(&text).await }
    };
    let skills = async {
        let is_wanted = CAN_ADD_SKILLS && (!is_word || is_for == For::Skills);
        if is_wanted { session.look_for_skills(&text).await } else { Ok(FoundSkills::default()) }
    };
    let (servers, skills) = futures::join!(servers, skills);
    // One that fails only matters if the other one has found nothing either.
    let is_nothing = match (&servers, &skills) {
        (Ok(_), Ok(_)) => false,
        (Ok(servers), Err(_)) => servers.is_empty(),
        (Err(_), Ok(skills)) => skills.package.is_none() && skills.leads.is_empty(),
        (Err(_), Err(_)) => true,
    };
    if is_nothing {
        let (servers, skills) = (servers.err(), skills.err());
        let error = if is_for == For::Connectors { servers.or(skills) } else { skills.or(servers) };
        return error.map_or(Ok(Vec::new()), Err);
    }
    // The link of a website could be a server or not. If there are skills, that is what somebody has copied it for.
    let has_package = skills.as_ref().is_ok_and(|found| found.package.is_some());
    let is_link = |offer: &Offer| address(&offer.place).trim_end_matches('/') == text.trim_end_matches('/');
    let servers = servers.unwrap_or_default().into_iter().filter(|offer| !(has_package && is_link(offer)));
    let servers = servers.map(|offer| Hit::Server(Box::new(offer)));
    let FoundSkills { package, leads } = skills.unwrap_or_default();
    let skills =
        package.map(|package| Hit::Package(Box::new(package))).into_iter().chain(leads.into_iter().map(Hit::Lead));
    Ok(match is_for {
        For::Connectors => servers.chain(skills).collect(),
        For::Skills => skills.chain(servers).collect(),
    })
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, words) = match self.is_for {
            For::Connectors => (
                "Add connector",
                "Search for a service, or paste what the instructions of an MCP server say: a link, a configuration for \
                 another app or a command.",
            ),
            For::Skills => (
                "Add skill",
                "Search in known collections, or paste a link to a skill, a repository or a website. Files such as \
                 CLAUDE.md and AGENTS.md work too.",
            ),
        };
        let results = self.results(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading(title, words, cx))
            .child(LongField::new(&self.text, "").grows())
            .child(smooth("results").children(Some(results)))
    }
}
