//! What a step did on the way to its result, for whoever opens the step.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Image, ImageFormat, ObjectFit, RenderImage, Role, SharedString, Window, div,
    img, px,
};
use hub_app::{
    Account, online,
    words::{dollars, many},
};
use hub_client::protocol::ai::record::{Act, Did, Kept, Record, WebPage};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Reachable, StyledText, dialog_content, open_beside};
use hub_views::conversation::{
    acts::{address, time, words},
    code::Code,
};
use uuid::Uuid;

use crate::{
    code::draw as draw_code,
    links::open_link,
    look,
    model_input::{self, Of},
    watch::for_screen,
};

/// What a search shows before somebody wants all of it.
const FIRST_PAGES: usize = 4;

/// How large pictures of pages are next to what was done there, in the shape of the assistant's browser.
const STILL: (f32, f32) = (150., 105.);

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
    acts.filter_map(|(at, act)| Some(one(at, act, words(act)?.into(), place, window, cx))).collect()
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
        Did::Asked { made: Some(made), .. } if made.dollars > 0. => facts.push(dollars(made.dollars)),
        Did::Searched { with, pages, .. } => {
            facts.push(format!("{with} web search"));
            facts.extend((!pages.is_empty()).then(|| many(pages.len(), "result", "results")));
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
                let button = Button::new(id("more"), format!("Show {}", many(more, "more result", "more results")))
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
            let program = draw_code(&Code::of(program), id("program"), cx);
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
                .reachable(cx)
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
            .role(Role::Link)
            .aria_label(page.address.clone())
            .reachable(cx)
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
        .border_color(c.edge)
        .bg(c.subtle_hover)
        .cursor_pointer()
        .hover(|this| this.border_color(c.accent_text))
        .children(small.map(|picture| img(picture).size_full().object_fit(ObjectFit::Cover).rounded(radius)))
        .as_button(format!("View larger: {title}"), cx)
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
            .reachable(cx)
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
