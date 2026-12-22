use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, ClickEvent, Context, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{Account, HomeLocation, Section, go_to, go_to_screen};
use hub_client::protocol::Role;
use hub_screens_ui::Screens;
use hub_ui::{ActiveStyle, Icon, StyledText, Tile, motion::Rise, nav_width, outlook};
use jiff::ZonedDateTime;

use crate::{locate, shell::SECTIONS};

pub const HOME: Section =
    Section::new("home", "Home", Icon::Home, |window, cx| cx.new(|cx| Home::new(window, cx)).into());

/// Between the tiles and the edges.
const EDGE: Pixels = px(32.);
const GAP: Pixels = px(16.);
/// What a tile needs to say something.
const TILE: Pixels = px(200.);

/// Where you land: the house, a warm welcome, and the one thing to know about everything else.
pub struct Home {
    glances: Vec<(Section, AnyView)>,
    screens: Entity<Screens>,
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
        Self { glances, screens }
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

    /// The one thing to know about each screen that the AI made, if it has one. There may be many of them, so they are
    /// small and leave the house in view.
    fn made(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        let glances = self.screens.read(cx).glances();
        if glances.is_empty() {
            return None;
        }
        let notes = glances.into_iter().enumerate().map(|(turn, (screen, glance))| {
            let id = screen.id;
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
            let note = Tile::new(("screen", id.as_u64_pair().1), format!("Open {}", screen.name), open)
                .slim()
                .child(
                    hub_screens_ui::icon(&screen.icon).size(px(16.)).flex_none().text_color(style.colors.accent_text),
                )
                .child(div().text_strong(&style).whitespace_nowrap().child(glance.big.clone()))
                .child(div().max_w(px(170.)).text_caption(&style).truncate().child(glance.small.clone()));
            div().child(note).rise(("note", turn), turn + 3)
        });
        // Next to the roof. In a low window they only get one row.
        let beside = window.viewport_size().height > px(700.);
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(10.))
                .when(beside, |this| this.max_w(px(420.)))
                .children(notes.collect::<Vec<_>>()),
        )
    }

    /// The hub works without it, but much of what it says about the day only fits once it knows.
    fn asks_where(&self, turn: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let nobody_said = *cx.global::<HomeLocation>() == HomeLocation::Nowhere;
        (nobody_said && cx.global::<Account>().me.role == Role::Owner).then(|| {
            place(
                turn,
                Tile::new("locate", "Say where home is", |_, window, cx| locate::ask(window, cx))
                    .child(tile_name(Icon::Place, "Your home", cx))
                    .child(div().text_subtitle(&style).child("Where is home?"))
                    .child(
                        div().pt(px(6.)).text_caption(&style).child("So that the sun sets here when it does outside"),
                    ),
            )
        })
    }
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
        let mut tiles: Vec<_> = self.glances.iter().enumerate().map(|(i, glance)| self.tile(i, glance, cx)).collect();
        tiles.extend(self.asks_where(tiles.len(), cx));
        let width = window.viewport_size().width - nav_width(window, cx) - EDGE * 2.;
        div().id("home").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .justify_between()
                .min_h_full()
                .gap(px(40.))
                .px(EDGE)
                .pt(px(24.))
                .pb(px(32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(22.))
                        .child(self.greeting(cx))
                        .children(self.made(window, cx)),
                )
                .child(rows(tiles, width)),
        )
    }
}
