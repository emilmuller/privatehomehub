use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Window, div, px};
use hub_app::{Account, Section, go_to};
use hub_ui::{ActiveStyle, Icon, StyledText, Tile, motion::Rise, outlook};
use jiff::ZonedDateTime;

use crate::shell::SECTIONS;

pub const HOME: Section =
    Section::new("home", "Home", Icon::Home, |window, cx| cx.new(|cx| Home::new(window, cx)).into());

/// Where you land: the house, a warm welcome, and the one thing to know about everything else.
pub struct Home {
    glances: Vec<(Section, AnyView)>,
}

impl Home {
    fn new(window: &mut Window, cx: &mut App) -> Self {
        let sections = SECTIONS.iter().filter(|section| section.is_for_me(cx)).copied().collect::<Vec<_>>();
        let glances = sections
            .into_iter()
            .filter_map(|section| section.glance.map(|glance| (section, glance(window, cx))))
            .collect();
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
        let style = cx.style();
        let (id, name) = (section.id, section.name);
        div()
            .flex()
            .flex_1()
            .min_w(px(232.))
            .child(
                Tile::new(id, format!("Open {name}"), move |_, _, cx| go_to(id, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .pb(px(16.))
                            .child(section.icon.size(px(17.)).text_color(style.colors.accent_text))
                            .child(div().text_strong(&style).child(name)),
                    )
                    .child(view.clone()),
            )
            .rise(("tile", turn), turn + 2)
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles: Vec<_> = self.glances.iter().enumerate().map(|(i, glance)| self.tile(i, glance, cx)).collect();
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
                .child(div().flex().flex_wrap().gap(px(16.)).children(tiles)),
        )
    }
}
