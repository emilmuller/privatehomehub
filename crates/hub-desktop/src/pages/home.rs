use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Window, div, px};
use hub_app::{Account, HomeLocation, Section, go_to};
use hub_client::protocol::Role;
use hub_ui::{ActiveStyle, Icon, StyledText, Tile, motion::Rise, outlook};
use jiff::ZonedDateTime;

use crate::{locate, shell::SECTIONS};

pub const HOME: Section =
    Section::new("home", "Home", Icon::Home, |window, cx| cx.new(|cx| Home::new(window, cx)).into());

/// Where you land: the house, a warm welcome, and the one thing to know about everything else.
pub struct Home {
    glances: Vec<(Section, AnyView)>,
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
        Self { glances }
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

    fn tile(&self, turn: usize, (section, view): &(Section, AnyView), cx: &Context<Self>) -> impl IntoElement {
        let (id, name) = (section.id, section.name);
        place(
            turn,
            Tile::new(id, format!("Open {name}"), move |_, _, cx| go_to(id, cx))
                .child(tile_name(section.icon, name, cx))
                .child(view.clone()),
        )
    }

    /// The hub works without it, but much of what it says about the day only fits once it knows.
    fn asks_where(&self, turn: usize, cx: &Context<Self>) -> Option<impl IntoElement> {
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
fn place(turn: usize, tile: Tile) -> impl IntoElement {
    div().flex().flex_1().min_w(px(232.)).child(tile).rise(("tile", turn), turn + 2)
}

fn tile_name(icon: Icon, name: &'static str, cx: &App) -> impl IntoElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .pb(px(16.))
        .child(icon.size(px(17.)).text_color(style.colors.accent_text))
        .child(div().text_strong(&style).child(name))
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles: Vec<_> = self.glances.iter().enumerate().map(|(i, glance)| self.tile(i, glance, cx)).collect();
        let asks = self.asks_where(tiles.len(), cx);
        div().id("home").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .justify_between()
                .min_h_full()
                .gap(px(40.))
                .px(px(32.))
                .pt(px(24.))
                .pb(px(32.))
                .child(self.greeting(cx))
                .child(div().flex().flex_wrap().gap(px(16.)).children(tiles).children(asks)),
        )
    }
}
