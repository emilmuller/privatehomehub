//! Finds what to connect from whatever somebody types or pastes: the name of a service, an email address, a link, the
//! configuration for another program or a command. What it finds shows right away, without a button in between.
//!
//! Whoever pastes a link may not know what is behind it, so it takes everything: accounts, plugins and apps, which other
//! parts of the app know (see [`AnyConnected`]), and the servers and skills that the hub finds.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Subscription, Task,
    Window, div, px,
};
use hub_app::{
    Account, AnyConnected, IsFor, Loaded, Suits, ToConnect, did_not_work, failure, online,
    words::{capital, listed, many, sentence},
};
use hub_client::{
    Error, Session,
    protocol::{
        connectors::Offer,
        skills::{FoundSkills, Lead, Package},
    },
};
use hub_ui::{
    ActiveStyle, CARD_EDGE, Card, Icon, LineAbove, LongField, Reachable, StyledText, Tile, edges, intro, letter_tile,
    plate, progress_ring, smooth,
};

use crate::{
    add::add,
    look::{address, site},
    package::review,
};

/// Somebody is still typing.
const PAUSE: Duration = Duration::from_millis(250);

/// How large the sign of each is.
const SIGN: f32 = 36.;

/// What somebody is looking for. The others only show if the text leads there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// Anything that the hub can be connected with.
    Connections,
    Skills,
}

pub struct Finder {
    is_for: For,
    /// What the other parts of the app know to connect.
    others: Vec<AnyConnected>,
    text: Entity<TextareaState>,
    /// The best known ones, for whoever has not typed anything.
    known: Loaded<Vec<Found>>,
    answer: Option<Answer>,
    /// What is looked for now. Nobody wants the answer any more once this is gone.
    looking: Option<Task<()>>,
    /// The hub is opening one of the skills in the list.
    opening: Option<Opening>,
    _listens: Subscription,
}

/// What the hub found.
struct Answer {
    /// What somebody has typed for this.
    text: String,
    hits: Result<Vec<Found>, SharedString>,
}

struct Opening {
    link: String,
    _task: Task<()>,
}

/// Something that somebody can choose.
#[derive(Clone)]
pub enum Hit {
    /// What another part of the app knows.
    Other(ToConnect),
    Found(Found),
}

/// Something that the hub found.
#[derive(Clone)]
pub enum Found {
    Server(Box<Offer>),
    Package(Box<Package>),
    /// Skills that nobody has opened yet.
    Lead(Lead),
}

/// Somebody has chosen this one.
pub struct Chosen(pub Hit);

impl EventEmitter<Chosen> for Finder {}

impl Finder {
    pub fn for_connections(others: Vec<AnyConnected>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        for one in &others {
            one.follow(cx);
        }
        Self::new(For::Connections, others, window, cx)
    }

    pub(crate) fn for_skills(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(For::Skills, Vec::new(), window, cx)
    }

    fn new(is_for: For, others: Vec<AnyConnected>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true).placeholder(match is_for {
                For::Connections => "Name, address, link or code",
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
        Self {
            is_for,
            others,
            text,
            known: Loaded::Loading,
            answer: None,
            looking: None,
            opening: None,
            _listens: listens,
        }
    }

    /// Where somebody types.
    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.text.read(cx).focus_handle(cx)
    }

    /// What the other parts of the app know for the words that are there now.
    fn suits(&self, cx: &App) -> Suits {
        AnyConnected::suits(&self.others, self.text.read(cx).value().trim(), cx)
    }

    fn typed(&self, cx: &Context<Self>) -> String {
        self.text.read(cx).value().trim().to_owned()
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed(cx);
        self.opening = None;
        // An email address or the code of an app is nobody's business on the internet.
        if text.is_empty() || !self.suits(cx).meant.is_empty() {
            (self.answer, self.looking) = (None, None);
        } else if self.answer.as_ref().is_none_or(|answer| answer.text != text) {
            // What was wrong with the last text says nothing about this one.
            self.answer.take_if(|answer| answer.hits.is_err());
            let (session, is_for) = (Account::session(cx), self.is_for);
            self.looking = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let words = text.clone();
                let Ok(call) = this.update(cx, |_, cx| online(cx, search(session, is_for, words))) else { return };
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    let hits = answer.map_err(|error| failure(&error, cx));
                    this.answer = Some(Answer { text, hits });
                    this.looking = None;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// What Enter does, where there is nothing to choose.
    fn take_only_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.looking.is_some() || self.typed(cx).is_empty() {
            return;
        }
        let Suits { meant, named, otherwise: _ } = self.suits(cx);
        let found = self.answer.as_ref().and_then(|answer| answer.hits.as_ref().ok()).cloned().unwrap_or_default();
        let hits = meant.into_iter().chain(named).map(Hit::Other).chain(found.into_iter().map(Hit::Found));
        let hits: Vec<_> = hits.collect();
        if let [hit] = &hits[..] {
            self.choose(hit.clone(), window, cx);
        }
    }

    fn choose(&mut self, hit: Hit, window: &mut Window, cx: &mut Context<Self>) {
        match hit {
            Hit::Found(Found::Server(offer)) if offer.refused.is_some() => {}
            Hit::Found(Found::Lead(lead)) => self.open(lead, window, cx),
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
                    Ok(FoundSkills { package: Some(package), .. }) => {
                        cx.emit(Chosen(Hit::Found(Found::Package(Box::new(package)))));
                    }
                    Ok(_) => this.answer = Some(Answer { text: String::new(), hits: Ok(Vec::new()) }),
                    Err(error) => did_not_work("The skills weren't opened.", &error, cx),
                }
                cx.notify();
            });
        });
        self.opening = Some(Opening { link: lead.link, _task: task });
        cx.notify();
    }

    fn is_opening(&self, hit: &Hit) -> bool {
        matches!((hit, &self.opening), (Hit::Found(Found::Lead(lead)), Some(opening)) if opening.link == lead.link)
    }

    /// One of those that many people know, as a tile.
    fn tile(&self, index: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let chosen = hit.clone();
        let pick = cx.listener(move |this, _, window, cx| this.choose(chosen.clone(), window, cx));
        let style = cx.style();
        let Look { name, about, .. } = Look::of(hit);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(name.clone()))
            .child(div().text_caption(&style).line_clamp(2).text_ellipsis().children(about));
        let inside = div().flex().items_center().gap(px(12.)).child(self.sign(index, hit, cx)).child(words);
        Tile::new(("known", index), name, pick).child(inside).into_any_element()
    }

    fn sign(&self, index: usize, hit: &Hit, cx: &App) -> AnyElement {
        if self.is_opening(hit) {
            return progress_ring(("opening", index), px(SIGN), cx).into_any_element();
        }
        let c = &cx.style().colors;
        match hit {
            Hit::Other(one) => (one.sign)(px(SIGN), cx),
            Hit::Found(Found::Server(offer)) => letter_tile(&offer.name, px(SIGN), cx).into_any_element(),
            Hit::Found(Found::Package(_) | Found::Lead(_)) => {
                plate(Icon::Idea.size(px(20.)).text_color(c.text), c.subtle_hover).into_any_element()
            }
        }
    }

    /// What there is for whoever has not typed anything, by what it is for.
    fn to_choose_from(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut groups: Vec<(&'static str, Option<IsFor>, Vec<Hit>)> = Vec::new();
        for one in self.others.iter().flat_map(|others| others.to_connect(cx)) {
            match groups.last_mut().filter(|(kind, ..)| *kind == one.kind) {
                Some((.., hits)) => hits.push(Hit::Other(one)),
                None => groups.push((one.kind, Some(one.is_for), vec![Hit::Other(one)])),
            }
        }
        if let Some(known) = self.known.ready().filter(|known| !known.is_empty()) {
            let (title, who) = match self.is_for {
                For::Connections => (SERVICES, Some(USED_BY)),
                For::Skills => ("", None),
            };
            groups.push((title, who, known.iter().cloned().map(Hit::Found).collect()));
        }
        let mut index = 0;
        let groups = groups.into_iter().map(|(title, who, hits)| {
            let heading = (!title.is_empty()).then(|| heading(title, who, cx));
            let tiles = hits.iter().map(|hit| {
                index += 1;
                self.tile(index, hit, cx)
            });
            let tiles: Vec<_> = tiles.collect();
            // The only one has all of the room for what it says.
            let columns = tiles.len().min(2) as u16;
            let tiles = div().grid().grid_cols(columns).gap(px(2.)).p(px(6.)).children(tiles);
            div().flex().flex_col().gap(px(8.)).children(heading).child(Card::new().flush().child(tiles))
        });
        let groups: Vec<_> = groups.collect();
        div().flex().flex_col().gap(px(18.)).children(groups).into_any_element()
    }

    /// One that was found, with where it is from.
    fn row(&self, index: usize, is_first: bool, is_last: bool, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Look { name, about, place, refused } = Look::of(hit);
        let front = self.sign(index, hit, cx);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(name))
            .children(
                about
                    .filter(|_| refused.is_none())
                    .map(|it| div().text_note(&style).line_clamp(2).text_ellipsis().child(it)),
            )
            .child(match hit {
                Hit::Other(one) => {
                    let icon = one.is_for.icon().size(px(12.)).flex_none();
                    let who = div().min_w_0().truncate().child(one.is_for.words(cx));
                    div().flex().items_center().gap(px(5.)).text_caption(&style).child(icon).child(who)
                }
                _ => div().text_caption(&style).truncate().child(place),
            })
            .children(refused.clone().map(|why| div().text_caption(&style).text_color(c.waiting_text).child(why)));
        let row = div()
            .id(("found", index))
            .map(|this| edges(this, is_first, is_last, &style))
            .flex()
            .items_center()
            .gap(px(14.))
            .min_h(px(56.))
            .px(CARD_EDGE)
            .py(px(10.))
            .when(!is_first, |this| this.line_above(&style))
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
        if self.typed(cx).is_empty() {
            return self.to_choose_from(cx);
        }
        let Suits { meant, named, otherwise } = self.suits(cx);
        let is_looking = self.looking.is_some();
        let is_clear = !meant.is_empty();
        let known: Vec<_> = meant.into_iter().chain(named).map(Hit::Other).collect();
        let (found, trouble) = match self.answer.as_ref().map(|answer| &answer.hits) {
            Some(Ok(found)) => (found.iter().cloned().map(Hit::Found).collect(), None),
            Some(Err(why)) => (Vec::new(), Some(why.clone())),
            None => (Vec::new(), None),
        };
        let otherwise = if is_clear || is_looking { Vec::new() } else { otherwise };
        let otherwise: Vec<_> = otherwise.into_iter().map(Hit::Other).collect();
        let is_nothing = known.is_empty() && found.is_empty() && otherwise.is_empty() && !is_looking;
        let words = trouble.or(is_nothing.then(|| match self.is_for {
            For::Connections => "No results. If the service has an MCP server, paste its link here.".into(),
            For::Skills => "No results. Paste a link to the skill or its repository here.".into(),
        }));
        // Anybody can offer a connector for a service, so nobody should take one for the account itself.
        let is_apart = self.is_for == For::Connections && !(known.is_empty() && otherwise.is_empty());
        let title = (is_apart && !found.is_empty()).then(|| heading(SERVICES, Some(USED_BY), cx));
        let mut index = 0;
        let mut card = |hits: Vec<Hit>, cx: &mut Context<Self>| {
            let last = hits.len();
            let rows = hits.iter().enumerate().map(|(at, hit)| {
                index += 1;
                self.row(index, at == 0, at + 1 == last, hit, cx)
            });
            let rows: Vec<_> = rows.collect();
            (!rows.is_empty()).then(|| Card::new().flush().children(rows))
        };
        let (known, found, otherwise) = (card(known, cx), card(found, cx), card(otherwise, cx));
        let ring = is_looking.then(|| {
            let ring = progress_ring("looking", px(22.), cx);
            div().flex().justify_center().py(px(12.)).child(ring)
        });
        let words = words.map(|words| div().px(CARD_EDGE).text_note(&cx.style()).child(words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(known)
            .children(title)
            .children(found)
            .children(otherwise)
            .children(ring)
            .children(words)
            .into_any_element()
    }
}

/// The heading of the connectors, and who has something from them.
const SERVICES: &str = "Services for your assistant";
const USED_BY: IsFor = IsFor::Chosen("You choose who can use them");

/// Stands above those of one kind, with who has something from them at the other end.
fn heading(title: &'static str, who: Option<IsFor>, cx: &App) -> Div {
    let style = cx.style();
    let who = who.map(|who| {
        let icon = who.icon().size(px(12.)).flex_none();
        div().flex().items_center().gap(px(5.)).text_caption(&style).child(icon).child(who.words(cx))
    });
    let title = div().text_strong(&style).child(title);
    div().flex().items_center().justify_between().gap(px(12.)).px(CARD_EDGE).child(title).children(who)
}

impl Hit {
    /// Goes on with it, in a dialog of its own.
    pub fn connect(self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Other(one) => (one.connect)(window, cx),
            Self::Found(Found::Server(offer)) => add(*offer, window, cx),
            Self::Found(Found::Package(package)) => review(*package, window, cx),
            Self::Found(Found::Lead(_)) => {}
        }
    }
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
            Hit::Other(one) => Self {
                name: one.name.to_string(),
                about: Some(one.about.to_string()),
                place: one.kind.to_owned(),
                refused: None,
            },
            Hit::Found(Found::Server(offer)) => {
                let place = site(&offer.place);
                let place = match &offer.publisher {
                    Some(publisher) if *publisher != place => format!("{place}, published by {publisher}"),
                    _ => place,
                };
                let refused = offer.refused.as_deref().map(sentence);
                Self { name: offer.name.clone(), about: offer.about.clone(), place, refused }
            }
            Hit::Found(Found::Package(package)) => {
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
            Hit::Found(Found::Lead(lead)) => {
                let kind = if lead.is_collection { "Collection of skills" } else { "Skill" };
                let place = format!("{kind}, published by {}", lead.publisher);
                Self { name: lead.name.clone(), about: Some(lead.about.clone()), place, refused: None }
            }
        }
    }
}

/// Everything that this text leads to. Without any text, what many people know.
async fn search(session: Session, is_for: For, text: String) -> Result<Vec<Found>, Error> {
    // Only a link or something longer can lead to the other kind. A word would find too much.
    let is_word = !text.contains(['/', ':', '{', '\n']);
    let servers = async {
        if is_word && is_for != For::Connections { Ok(Vec::new()) } else { session.look_for_connectors(&text).await }
    };
    let skills = async {
        let is_wanted = !is_word || is_for == For::Skills;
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
        let error = if is_for == For::Connections { servers.or(skills) } else { skills.or(servers) };
        return error.map_or(Ok(Vec::new()), Err);
    }
    // The link of a website could be a server or not. If there are skills, that is what somebody has copied it for.
    let has_package = skills.as_ref().is_ok_and(|found| found.package.is_some());
    let is_link = |offer: &Offer| address(&offer.place).trim_end_matches('/') == text.trim_end_matches('/');
    let servers = servers.unwrap_or_default().into_iter().filter(|offer| !(has_package && is_link(offer)));
    let servers = servers.map(|offer| Found::Server(Box::new(offer)));
    let FoundSkills { package, leads } = skills.unwrap_or_default();
    let skills =
        package.map(|package| Found::Package(Box::new(package))).into_iter().chain(leads.into_iter().map(Found::Lead));
    Ok(match is_for {
        For::Connections => servers.chain(skills).collect(),
        For::Skills => skills.chain(servers).collect(),
    })
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = match self.is_for {
            For::Connections => {
                "Search for a service, or enter your email address, the address of a website or the code that an app \
                 shows. You can also paste what the instructions of an MCP server say: a link, a configuration or a \
                 command."
            }
            For::Skills => {
                "Search in known collections, or paste a link to a skill, a repository or a website. Files such as \
                 CLAUDE.md and AGENTS.md work too."
            }
        };
        let results = self.results(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(intro(words, cx))
            .child(LongField::new(&self.text, "").grows())
            .child(smooth("results").children(Some(results)))
    }
}
