use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, Context, ElementId, Entity, Pixels, SharedString, Window, div, px,
};
use hub_app::{Account, HomeLocation, Loaded, Section, go_to, go_to_screen};
use hub_client::protocol::{PersonSummary, Role};
use hub_screens_ui::Screens;
use hub_ui::{ActiveStyle, Icon, StyledText, Tile, Toolbar, motion::Rise, outlook, page_width};
use jiff::ZonedDateTime;

use super::people::{PEOPLE, TOPICS};
use crate::{locate, shell::SECTIONS};

pub const HOME: Section =
    Section::new("home", "Home", Icon::Home, |window, cx| cx.new(|cx| Home::new(window, cx)).into());

/// Between the tiles and the edges.
const EDGE: Pixels = px(28.);
const GAP: Pixels = px(12.);
/// What a tile needs to say something.
const TILE: Pixels = px(200.);

/// Where you land: the house, a warm welcome, and the one thing to know about everything else.
pub struct Home {
    glances: Vec<(Section, AnyView)>,
    screens: Entity<Screens>,
    people: Loaded<Vec<PersonSummary>>,
}

impl Home {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sections =
            SECTIONS.iter().filter(|section| !section.setting && section.is_for_me(cx)).copied().collect::<Vec<_>>();
        let glances = sections
            .into_iter()
            .filter_map(|section| section.glance.map(|glance| (section, glance(window, cx))))
            .collect();
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Self { glances, screens, people: Loaded::Loading }
    }

    fn greeting(&self, cx: &Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let name = &cx.global::<Account>().me.person.name;
        let first_name = name.split_whitespace().next().unwrap_or(name);
        let greeting = match now.hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let today = now.strftime("%A %-d %B").to_string();
        let words = match outlook(cx) {
            Some(outlook) => format!("{today}. {outlook}"),
            None => today,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_display(&style).child(format!("{greeting}, {first_name}")).rise("greeting", 0))
            .child(div().text_body(&style).text_size(px(16.)).child(words).rise("today", 2))
    }

    fn tile(&self, turn: usize, (section, view): &(Section, AnyView), cx: &Context<Self>) -> AnyElement {
        let (id, name) = (section.id, section.name);
        place(
            turn,
            Tile::new(id, format!("Open {name}"), move |_, _, cx| go_to(id, cx))
                .child(tile_name(section.icon, name, cx))
                .child(view.clone()),
        )
    }

    /// Small things to know or to do. There may be many of them, so they leave the house in view.
    fn notes(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        let mut notes = Vec::new();
        // The hub works without it, but much of what it says about the day only fits once it knows.
        let nobody_said = *cx.global::<HomeLocation>() == HomeLocation::Nowhere;
        if nobody_said && cx.global::<Account>().me.role == Role::Owner {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            notes.push(note("locate", Icon::Place, "Where is home?", "For the sun and the holidays", ask, cx));
        }
        if self.people.ready().is_some_and(|people| people.len() == 1) {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            notes.push(note("invite", Icon::PersonAdd, "Invite the others", "Only you so far", invite, cx));
        }
        // The one thing to know about each screen that the AI made, if it has one.
        for (screen, glance) in self.screens.read(cx).glances() {
            let id = screen.id;
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
            let icon = hub_screens_ui::icon(&screen.icon);
            let (big, small) = (glance.big.clone(), glance.small.clone());
            notes.push(note(("screen", id.as_u64_pair().1), icon, big, small, open, cx));
        }
        // Next to the roof. In a low window they only get one row.
        let beside = window.viewport_size().height > px(700.);
        let notes: Vec<_> = notes
            .into_iter()
            .enumerate()
            .map(|(turn, note)| div().child(note).rise(("note", turn), turn + 3))
            .collect();
        (!notes.is_empty())
            .then(|| div().flex().flex_wrap().gap(px(10.)).when(beside, |this| this.max_w(px(420.))).children(notes))
    }
}

fn note(
    id: impl Into<ElementId>,
    icon: Icon,
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Tile {
    let style = cx.style();
    let (big, small) = (big.into(), small.into());
    Tile::new(id, format!("{big}. {small}"), on_click)
        .slim()
        .child(icon.size(px(16.)).flex_none().text_color(style.colors.accent_text))
        .child(div().text_strong(&style).whitespace_nowrap().child(big))
        .child(div().max_w(px(180.)).text_caption(&style).truncate().child(small))
}

/// Where a tile stands, and when it appears.
fn place(turn: usize, tile: Tile) -> AnyElement {
    div().flex().flex_1().min_w_0().child(tile).rise(("tile", turn), turn + 2).into_any_element()
}

/// Puts the tiles in as few rows as they fit in, with about the same number in each.
fn rows(tiles: Vec<AnyElement>, width: Pixels) -> impl IntoElement {
    let fit = ((width + GAP) / (TILE + GAP)).max(1.) as usize;
    let columns = tiles.len().div_ceil(tiles.len().div_ceil(fit).max(1)).max(1);
    let mut tiles = tiles.into_iter().peekable();
    let mut rows = Vec::new();
    while tiles.peek().is_some() {
        rows.push(div().flex().gap(GAP).children(tiles.by_ref().take(columns)));
    }
    div().flex().flex_col().gap(GAP).children(rows)
}

fn tile_name(icon: Icon, name: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .pb(px(16.))
        .child(icon.size(px(17.)).text_color(style.colors.accent_text))
        .child(div().text_strong(&style).truncate().child(name.into()))
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles: Vec<_> = self.glances.iter().enumerate().map(|(i, glance)| self.tile(i, glance, cx)).collect();
        let width = page_width(window, cx) - EDGE * 2.;
        let body = div().id("home").flex_1().min_h_0().w_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .justify_between()
                .min_h_full()
                .gap(px(40.))
                .px(EDGE)
                .pt(px(14.))
                .pb(EDGE)
                .child(div().flex().flex_col().gap(px(22.)).child(self.greeting(cx)).children(self.notes(window, cx)))
                .child(rows(tiles, width)),
        );
        // The sky goes on behind the title bar.
        div().size_full().flex().flex_col().child(Toolbar::new("").bare()).child(body)
    }
}
