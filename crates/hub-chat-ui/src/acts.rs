//! What a step did on the way to its result: in one line while it runs, and all of it for whoever opens the step.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Image, ImageFormat, ObjectFit, RenderImage, SharedString, Window, div, img,
    px,
};
use hub_app::{Account, online};
use hub_client::protocol::ai::{
    Made,
    record::{Act, Did, Kept, Record, WebPage},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, StyledText, dialog_content, open_beside};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    code::Code,
    links::open_link,
    look,
    made::price,
    model_input::{self, Of},
    preview::for_screen,
    talk::{Step, StepKind, StepState, in_the_past},
};

/// What a search shows before somebody wants all of it.
const FIRST_PAGES: usize = 4;

/// How large pictures of pages are next to what was done there, in the shape of the assistant's browser.
const STILL: (f32, f32) = (150., 105.);

// In words

/// What a step does or did, such as `Searching for “butterfly price”`. Nothing for what only a newer app knows.
pub fn words(act: &Act) -> Option<SharedString> {
    let does = match &act.did {
        Did::Asked { by, .. } => format!("Asking {}", by.name),
        Did::Thought { .. } => return Some(if act.took.is_some() { "Thought process" } else { "Thinking" }.into()),
        Did::Searched { queries, .. } if queries.is_empty() => "Searching the web".into(),
        Did::Searched { queries, .. } => {
            let queries: Vec<String> = queries.iter().map(|query| format!("“{query}”")).collect();
            format!("Searching for {}", list(&queries))
        }
        Did::Opened { page, .. } if page.title.is_empty() => format!("Opening {}", address(page)),
        Did::Opened { page, .. } => format!("Opening “{}”", page.title),
        Did::LookedFor { text, page } => format!("Looking for “{text}” on {}", page.site()),
        Did::Used { what, .. } => what.clone(),
        Did::Ran { .. } => "Running code".into(),
        Did::Unknown => return None,
    };
    let did = in_the_past(&does).filter(|_| act.took.is_some());
    Some(did.unwrap_or(does).into())
}

/// What goes on in a step at this moment.
pub fn now(record: &Record) -> Option<SharedString> {
    let act = record.acts.last()?;
    match &act.did {
        Did::Searched { pages, .. } if act.took.is_some() && !pages.is_empty() => Some(found(pages)),
        Did::Searched { with, .. } => Some(format!("{} · {with} web search", words(act)?).into()),
        // The end of it says what it is about right now.
        Did::Thought { text } if act.took.is_none() => last_line(text).or_else(|| words(act)),
        _ => words(act),
    }
}

/// `Found 9 pages on bugaboo.com, prisjakt.no and 3 other sites`.
fn found(pages: &[WebPage]) -> SharedString {
    const NAMED: usize = 3;
    let mut sites: Vec<String> = Vec::new();
    for page in pages {
        if !sites.iter().any(|site| site == page.site()) {
            sites.push(page.site().to_owned());
        }
    }
    if sites.len() > NAMED + 1 {
        let more = sites.len() - NAMED;
        sites.truncate(NAMED);
        sites.push(format!("{more} other sites"));
    }
    format!("Found {} on {}", counted(pages.len(), "page"), list(&sites)).into()
}

pub fn last_line(text: &str) -> Option<SharedString> {
    let line = text.lines().rev().map(|line| line.trim().trim_matches(['*', '#']).trim()).find(|line| !line.is_empty());
    line.map(|line| line.to_owned().into())
}

/// How long some steps took, how many pages they saw, and how many more there are than the one that is named.
pub fn facts(steps: &[&Step]) -> Option<SharedString> {
    let more = steps.len().saturating_sub(1);
    let more = (more > 0).then(|| format!("+ {}", counted(more, "more step")));
    let mut pages: Vec<String> = steps.iter().flat_map(|step| step.record.pages()).map(|page| page.address).collect();
    pages.sort();
    pages.dedup();
    let pages = (pages.len() > 1).then(|| counted(pages.len(), "page"));
    let took: u64 = steps.iter().filter_map(|step| step.record.milliseconds).sum();
    let took = (took >= 1000).then(|| time(took));
    let all: Vec<String> = [more, pages, took].into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join(" · ").into())
}

/// How long something runs already. Nothing in the first moment, because most things are over by then.
pub fn running(since: Option<Timestamp>) -> Option<SharedString> {
    let seconds = Timestamp::now().duration_since(since?).as_secs();
    (seconds >= 2).then(|| time(seconds as u64 * 1000).into())
}

pub fn time(milliseconds: u64) -> String {
    let seconds = milliseconds as f64 / 1000.;
    match () {
        () if milliseconds < 100 => "< 0.1 s".into(),
        // Whole ones while it counts, so that nothing flickers.
        () if milliseconds.is_multiple_of(1000) && seconds < 90. => format!("{seconds:.0} s"),
        () if seconds < 10. => format!("{seconds:.1} s"),
        () if seconds < 90. => format!("{seconds:.0} s"),
        () if seconds < 3600. => format!("{:.0} min {:02.0} s", (seconds / 60.).floor(), (seconds % 60.).floor()),
        () => format!("{:.0} h {:.0} min", (seconds / 3600.).floor(), (seconds % 3600. / 60.).floor()),
    }
}

/// `a, b and c`.
fn list(all: &[String]) -> String {
    match all {
        [before @ .., last] if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        all => all.concat(),
    }
}

pub fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// The address the way browsers show it.
fn address(page: &WebPage) -> String {
    let rest = page.address.split_once("://").map_or(page.address.as_str(), |(_, rest)| rest);
    rest.trim_start_matches("www.").trim_end_matches('/').to_owned()
}

/// Each time that the step asked a model for something.
pub fn made(record: &Record) -> Vec<Made> {
    let made = record.acts.iter().filter_map(|act| match &act.did {
        Did::Asked { made, .. } => made.clone(),
        _ => None,
    });
    made.collect()
}

/// Whether the hub has hidden a password or a key in it.
pub fn hides(step: &Step) -> bool {
    const HIDDEN: &str = "(hidden)";
    let pages = |page: &WebPage| page.address.contains(HIDDEN) || page.quotes.iter().any(|text| text.contains(HIDDEN));
    let acts = |act: &Act| match &act.did {
        Did::Thought { text } | Did::Used { what: text, .. } | Did::Ran { program: text } => text.contains(HIDDEN),
        Did::Searched { queries, pages: found, .. } => {
            queries.iter().any(|text| text.contains(HIDDEN)) || found.iter().any(pages)
        }
        Did::Opened { page, .. } | Did::LookedFor { page, .. } => pages(page),
        Did::Asked { .. } | Did::Unknown => false,
    };
    step.output.contains(HIDDEN) || step.input.contains(HIDDEN) || step.record.acts.iter().any(acts)
}

// Drawn

/// The pictures of pages that were in view, so that each is only loaded once.
pub struct Stills(HashMap<Uuid, Option<Still>>);

#[derive(Clone)]
struct Still {
    small: Arc<RenderImage>,
    whole: Arc<Image>,
}

impl Stills {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for still in this.0.drain().filter_map(|(_, still)| still) {
                cx.drop_image(still.small, None);
            }
        })
        .detach();
        Self(HashMap::new())
    }

    /// The picture, as soon as it is there.
    fn get(this: &Entity<Self>, of: Of, kept: &Kept, window: &Window, cx: &mut App) -> Option<Still> {
        if let Some(known) = this.read(cx).0.get(&kept.id) {
            return known.clone();
        }
        let (id, format) = (kept.id, ImageFormat::from_mime_type(&kept.media_type)?);
        let wide = Some(px(STILL.0) * window.scale_factor());
        this.update(cx, |this, cx: &mut Context<Self>| {
            this.0.insert(id, None);
            let ai = Account::session(cx).ai();
            let answer = online(cx, async move { of.kept(&ai, id).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                let read = async move {
                    let bytes = answer.ok()?;
                    let small = for_screen(&bytes, wide)?;
                    Some(Still { small, whole: Arc::new(Image::from_bytes(format, bytes)) })
                };
                let still = cx.background_executor().spawn(read).await;
                this.update(cx, |this, cx| {
                    match still {
                        Some(still) => drop(this.0.insert(id, Some(still))),
                        // The next time somebody looks it is asked for again.
                        None => drop(this.0.remove(&id)),
                    }
                    cx.notify();
                })
            })
            .detach();
        });
        None
    }
}

/// Where a step stands, and what people do there.
pub struct Place<'a> {
    /// Not the same for any two of them.
    pub key: SharedString,
    /// Where the hub finds what was put aside.
    pub of: Option<Of>,
    pub stills: &'a Entity<Stills>,
    /// Whether all pages of the search with this number are in view, and what changes that.
    pub shows_all: &'a dyn Fn(usize) -> bool,
    pub show_all: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

/// All of it, first to last.
pub fn draw(record: &Record, place: &Place<'_>, window: &Window, cx: &mut App) -> Vec<AnyElement> {
    let acts = record.acts.iter().enumerate();
    acts.filter_map(|(at, act)| Some(one(at, act, words(act)?, place, window, cx))).collect()
}

fn one(at: usize, act: &Act, words: SharedString, place: &Place<'_>, window: &Window, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let id = |what: &str| SharedString::from(format!("{}-{what}-{at}", place.key));
    let icon = match &act.did {
        Did::Asked { .. } => Icon::Chip,
        Did::Thought { .. } => Icon::Idea,
        Did::Searched { .. } | Did::LookedFor { .. } => Icon::Search,
        Did::Opened { .. } => Icon::Globe,
        Did::Used { .. } => Icon::Named("window"),
        Did::Ran { .. } | Did::Unknown => Icon::Named("code"),
    };
    let mut facts: Vec<String> = Vec::new();
    match &act.did {
        Did::Asked { made: Some(made), .. } if made.dollars > 0. => facts.push(price(made.dollars)),
        Did::Searched { with, pages, .. } => {
            facts.push(format!("{with} web search"));
            facts.extend((!pages.is_empty()).then(|| counted(pages.len(), "result")));
        }
        _ => {}
    }
    facts.extend(act.took.map(time));
    let caption = |words: SharedString| div().text_caption(&style).text_color(c.text_tertiary).child(words);

    let mut below: Vec<AnyElement> = Vec::new();
    match &act.did {
        Did::Asked { request: Some(kept), .. } => below.extend(place.of.map(|of| {
            let kept = kept.id;
            let open = move |_: &_, window: &mut Window, cx: &mut App| model_input::open_kept(of, kept, window, cx);
            let show = Button::new(id("request"), "Show model input").small().kind(Kind::Subtle).on_click(open);
            div().flex().ml(px(-8.)).child(show).into_any_element()
        })),
        Did::Thought { text } => {
            let text = text.trim().to_owned();
            below.push(div().text_caption(&style).text_color(c.text_secondary).child(text).into_any_element());
        }
        Did::Searched { pages, .. } => {
            // Those that the answer is based on say the most.
            let (used, rest): (Vec<_>, Vec<_>) = pages.iter().partition(|page| !page.quotes.is_empty());
            let first = used.len().max(FIRST_PAGES);
            let all: Vec<&WebPage> = used.into_iter().chain(rest).collect();
            // One that is left is as short as the button.
            let shows_all = (place.shows_all)(at) || all.len() <= first + 1;
            let shown = if shows_all { all.len() } else { first };
            let lines = all[..shown].iter().enumerate();
            let lines = lines.map(|(number, page)| draw_page((id("page"), number), page, cx));
            below.extend((shown > 0).then(|| {
                div().flex().flex_col().gap(px(10.)).py(px(3.)).children(lines.collect::<Vec<_>>()).into_any_element()
            }));
            if !shows_all {
                let (show_all, more) = (place.show_all.clone(), all.len() - shown);
                let button = Button::new(id("more"), format!("Show {}", counted(more, "more result")))
                    .small()
                    .kind(Kind::Subtle)
                    .on_click(move |_, window, cx| show_all(at, window, cx));
                below.push(div().flex().ml(px(-8.)).child(button).into_any_element());
            }
        }
        Did::Opened { page, .. } | Did::LookedFor { page, .. } => {
            below.push(draw_address(id("address"), page, cx).into_any_element());
        }
        Did::Used { page, .. } if !page.address.is_empty() => {
            below.push(draw_address(id("address"), page, cx).into_any_element());
        }
        Did::Ran { program } => {
            let program = Code::of(program).draw(id("program"), cx);
            below.push(look::exact(&style).child(program).into_any_element());
        }
        _ => {}
    }
    let problem =
        act.problem.clone().map(|problem| div().text_caption(&style).text_color(c.waiting_text).child(problem));
    let still = match &act.did {
        Did::Opened { picture, .. } | Did::Used { picture, .. } => picture.as_ref().zip(place.of),
        _ => None,
    };
    let still = still.map(|(kept, of)| draw_still(id("still"), words.clone(), of, kept, place.stills, window, cx));
    let is_running = act.took.is_none();
    div()
        .flex()
        .gap(px(10.))
        .w_full()
        .child(div().flex_none().pt(px(2.)).child(icon.size(px(12.)).text_color(c.text_tertiary)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap_x(px(8.))
                        .child(
                            div()
                                .text_caption(&style)
                                .text_color(if is_running { c.text } else { c.text_secondary })
                                .child(words),
                        )
                        .children((!facts.is_empty()).then(|| caption(facts.join(" · ").into()))),
                )
                .children(below)
                .children(problem),
        )
        .children(still)
        .into_any_element()
}

/// A page with its title, its address and the words on it that the answer is based on. A press opens it.
pub fn draw_page(id: (SharedString, usize), page: &WebPage, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (link, whole) = (page.address.clone(), SharedString::from(page.address.clone()));
    let title = if page.title.is_empty() { address(page) } else { page.title.clone() };
    let mut where_and_when = address(page);
    if let Some(age) = &page.age {
        where_and_when = format!("{age} · {where_and_when}");
    }
    let quotes = page.quotes.iter().map(|quote| {
        div()
            .pl(px(10.))
            .border_l_2()
            .border_color(c.selected_border)
            .text_color(c.text_secondary)
            .child(format!("“{}”", quote.trim()))
    });
    let quotes: Vec<_> = quotes.collect();
    let name = title.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .text_caption(&style)
        .child(
            div()
                .id(id)
                .role(gpui_kit::Role::Link)
                .aria_label(name)
                .flex()
                .flex_col()
                .cursor_pointer()
                .rounded(px(6.))
                .mx(px(-6.))
                .px(px(6.))
                .py(px(2.))
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(move |event, _, cx| open_link(&link, event, cx))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(div().w_full().text_color(c.accent_text).child(title))
                .child(div().w_full().truncate().text_color(c.text_tertiary).child(where_and_when)),
        )
        .children(quotes)
        .into_any_element()
}

fn draw_address(id: SharedString, page: &WebPage, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let link = page.address.clone();
    div().flex().child(
        div()
            .id(id)
            .min_w_0()
            .text_caption(&style)
            .text_color(style.colors.accent_text)
            .cursor_pointer()
            .hover(|this| this.underline())
            .on_click(move |event, _, cx| open_link(&link, event, cx))
            // All of it, in as many lines as it takes.
            .child(page.address.clone()),
    )
}

/// What the page looked like afterwards. A press shows it as large as it was.
fn draw_still(
    id: SharedString,
    title: SharedString,
    of: Of,
    kept: &Kept,
    stills: &Entity<Stills>,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let still = Stills::get(stills, of, kept, window, cx);
    let small = still.as_ref().map(|still| still.small.clone());
    let c = cx.style().colors.clone();
    let radius = px(8.);
    div()
        .id(id)
        .flex_none()
        .w(px(STILL.0))
        .h(px(STILL.1))
        .rounded(radius)
        .overflow_hidden()
        .border_1()
        .border_color(c.card_border)
        .bg(c.subtle_hover)
        .cursor_pointer()
        .hover(|this| this.border_color(c.accent_text))
        .children(small.map(|picture| img(picture).size_full().object_fit(ObjectFit::Cover).rounded(radius)))
        .on_click(move |_, window, cx| {
            let Some(picture) = still.as_ref().map(|still| still.whole.clone()) else { return };
            let make = move |_: &mut Window, cx: &mut App| cx.new(|_| Larger(picture));
            open_beside(title.clone(), px(1080.), make, window, cx);
        })
}

struct Larger(Arc<Image>);

impl Render for Larger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = img(self.0.clone()).w_full().rounded(px(10.));
        dialog_content(picture, window, cx)
    }
}

/// Where an answer is from, as a few names that lead there.
pub fn draw_sources(key: &str, pages: &[WebPage], cx: &App) -> Option<Div> {
    const MOST: usize = 5;
    let style = cx.style();
    let c = &style.colors;
    let one = |(at, page): (usize, &WebPage)| {
        let (link, title) = (page.address.clone(), page.title.clone());
        let title = SharedString::from(if title.is_empty() { address(page) } else { title });
        // Several from one site can only be told apart by their titles.
        let is_alone = pages.iter().filter(|other| other.site() == page.site()).count() == 1;
        let name = if is_alone { page.site().to_owned().into() } else { title.clone() };
        div()
            .id(SharedString::from(format!("{key}-source-{at}")))
            .role(gpui_kit::Role::Link)
            .aria_label(title.clone())
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(24.))
            .px(px(9.))
            .rounded(px(12.))
            .bg(c.subtle_hover)
            .text_caption(&style)
            .text_color(c.text_secondary)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_pressed).text_color(c.text))
            .on_click(move |event, _, cx| open_link(&link, event, cx))
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .child(Icon::Globe.size(px(12.)))
            .child(div().max_w(px(200.)).truncate().child(name))
    };
    let more = pages.len().saturating_sub(MOST);
    let more =
        (more > 0).then(|| div().text_caption(&style).text_color(c.text_tertiary).child(format!("+ {more} more")));
    (!pages.is_empty()).then(|| {
        let shown = pages.iter().take(MOST).enumerate().map(one);
        div().flex().flex_wrap().items_center().gap(px(6.)).children(shown.collect::<Vec<_>>()).children(more)
    })
}

/// The line of some steps while they run and afterwards.
#[derive(Debug, Default, PartialEq)]
pub struct Headline {
    pub words: SharedString,
    /// Behind the words.
    pub facts: Option<SharedString>,
    /// What goes on at this moment, in a line of its own.
    pub now: Option<SharedString>,
}

impl Headline {
    pub fn of(steps: &[Step]) -> Self {
        let did: Vec<&Step> = steps.iter().filter(|step| step.kind != StepKind::Thinking).collect();
        let runs = steps.iter().rev().find(|step| step.state == StepState::Running);
        let more = did.len().saturating_sub(1);
        let more = (more > 0).then(|| format!("+ {}", counted(more, "more step")));
        let joined = |all: [Option<String>; 2]| {
            let all: Vec<String> = all.into_iter().flatten().collect();
            (!all.is_empty()).then(|| all.join(" · ").into())
        };
        let thought = |step: &Step| last_line(&step.output).filter(|line| *line != step.title);
        match (runs, did.last()) {
            (Some(step), _) if step.kind != StepKind::Thinking => Self {
                words: step.words(),
                facts: joined([more, running(step.began).map(Into::into)]),
                now: now(&step.record),
            },
            // What it did last stays there while it thinks, because words that come and go only disturb.
            (Some(step), Some(last)) => {
                let now = thought(step).unwrap_or_else(|| step.title.clone());
                let now = [Some(now), running(step.began)].into_iter().flatten().collect::<Vec<_>>();
                Self { words: last.words(), facts: facts(&did), now: Some(now.join(" · ").into()) }
            }
            (Some(step), None) => Self { words: step.words(), facts: running(step.began), now: thought(step) },
            (None, Some(last)) => Self { words: last.words(), facts: facts(&did), now: None },
            (None, None) => Self { words: "Thought process".into(), ..Self::default() },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(address: &str) -> WebPage {
        WebPage { address: address.into(), ..WebPage::default() }
    }

    fn act(did: Did, took: Option<u64>) -> Act {
        Act { did, at: 0, took, problem: None }
    }

    fn search(queries: &[&str], sites: &[&str], took: Option<u64>) -> Act {
        let queries = queries.iter().map(|query| (*query).to_owned()).collect();
        let pages = sites.iter().map(|site| page(&format!("https://www.{site}/a"))).collect();
        act(Did::Searched { with: "Anthropic".into(), queries, pages }, took)
    }

    #[test]
    fn it_says_what_goes_on() {
        let says = |act: Act| words(&act).unwrap().to_string();
        assert_eq!(says(search(&[], &[], None)), "Searching the web");
        assert_eq!(says(search(&["a", "b"], &[], None)), "Searching for “a” and “b”");
        assert_eq!(says(search(&["a"], &[], Some(1))), "Searched for “a”");
        let click = |took| act(Did::Used { what: "Clicking “Buy”".into(), page: page(""), picture: None }, took);
        assert_eq!((says(click(None)), says(click(Some(3)))), ("Clicking “Buy”".into(), "Clicked “Buy”".into()));
        let opened = Did::Opened { page: page("https://www.a.example/x/"), picture: None };
        assert_eq!(says(act(opened, Some(1))), "Opened a.example/x");
        assert_eq!(words(&act(Did::Unknown, None)), None);

        let found = |sites: &[&str]| now(&Record { acts: vec![search(&["a"], sites, Some(1))], ..Record::default() });
        assert_eq!(found(&["a.no"]).unwrap(), "Found 1 page on a.no");
        assert_eq!(found(&["a.no", "a.no", "b.no"]).unwrap(), "Found 3 pages on a.no and b.no");
        let many = found(&["a.no", "b.no", "c.no", "d.no", "e.no"]).unwrap();
        assert_eq!(many, "Found 5 pages on a.no, b.no, c.no and 2 other sites");
    }

    #[test]
    fn times_are_as_exact_as_they_are_useful() {
        let all = [20, 400, 6240, 42_300, 75_000, 200_500, 7_500_000].map(time);
        assert_eq!(all, ["< 0.1 s", "0.4 s", "6.2 s", "42 s", "75 s", "3 min 20 s", "2 h 5 min"]);
    }

    #[test]
    fn the_line_says_what_goes_on_and_then_what_was_done() {
        let record = |acts| Arc::new(Record { acts, milliseconds: Some(6200), ..Record::default() });
        let mut step = Step {
            kind: StepKind::Web,
            title: "Searching the web: a".into(),
            state: StepState::Running,
            given: Arc::new(json!({})),
            record: record(vec![search(&["a b"], &[], None)]),
            ..Step::default()
        };
        let runs = Headline::of(&[step.clone()]);
        let now = "Searching for “a b” · Anthropic web search";
        assert_eq!((&*runs.words, runs.now.as_deref()), ("Searching the web: a", Some(now)));

        step.state = StepState::Done;
        step.record = record(vec![search(&["a b"], &["a.no", "b.no"], Some(1))]);
        let thinks = Step {
            kind: StepKind::Thinking,
            title: "Thinking".into(),
            state: StepState::Running,
            output: "**First**\n\nIt costs a lot.\n".into(),
            ..Step::default()
        };
        let line = Headline::of(&[step.clone(), thinks]);
        assert_eq!((&*line.words, line.facts.as_deref()), ("Searched the web: a", Some("2 pages · 6.2 s")));
        assert_eq!(line.now.as_deref(), Some("It costs a lot."));
        let done = Headline::of(&[step.clone(), step]);
        assert_eq!((done.facts.as_deref(), done.now), (Some("+ 1 more step · 2 pages · 12 s"), None));
    }
}
