//! The settings, in a window of their own: what there is to set on the left, and the one that is open next to it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Pixels, Window, div, px};
use hub_app::{InTab, Section};
use hub_ui::{
    ActiveStyle, Icon, Platform, StyledText, motion::Rise, page_bounds, side_heading, side_item, window_menu_button,
};

use crate::sections::{SETTINGS, SETTINGS_FOR};

pub const LIST: Pixels = px(212.);

pub struct Settings {
    section: &'static Section,
    page: AnyView,
    visit: usize,
}

impl Settings {
    pub fn new(section: Option<&'static Section>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = || SETTINGS_FOR.iter().flat_map(|(_, all)| *all).find(|section| section.is_for_me(cx));
        let section = section.or_else(first).expect("everybody has something to set");
        Self { section, page: (section.open)(window, cx), visit: 0 }
    }

    pub fn open(&mut self, section: &'static Section, window: &mut Window, cx: &mut Context<Self>) {
        if section.id != self.section.id {
            (self.section, self.page) = (section, (section.open)(window, cx));
            self.visit += 1;
            InTab::here(window, cx).shows(format!("{SETTINGS}:{}", section.id), "Settings", Icon::Settings, window, cx);
            cx.notify();
        }
    }

    fn line(&self, section: &'static Section, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let here = section.id == self.section.id;
        side_item(section.id, section.icon, section.name, None, here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open(section, window, cx)))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let groups = SETTINGS_FOR.iter().filter_map(|(name, all)| {
            let known: Vec<_> = all.iter().filter(|section| section.is_for_me(cx)).collect();
            let lines: Vec<_> = known.into_iter().map(|section| self.line(section, cx)).collect();
            let heading = (!lines.is_empty()).then(|| side_heading(*name, cx))?;
            Some(div().flex().flex_col().gap(px(1.)).child(heading).children(lines))
        });
        let groups: Vec<_> = groups.collect();
        let menu = window_menu_button(window, cx).filter(|_| page_bounds(window, cx).top() == px(0.));
        let mac = style.platform == Platform::MacOs;
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(LIST)
                    .h_full()
                    .bg(c.side)
                    .border_r_1()
                    .border_color(c.divider)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(style.metrics.title_bar_height)
                            .gap(px(6.))
                            .px(px(9.))
                            .child(hub_ui::drag_area())
                            .children(menu)
                            .when(!mac, |this| this.child(div().relative().text_subtitle(&style).child("Settings"))),
                    )
                    .child(
                        div()
                            .id("settings-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(8.))
                            .pb(px(12.))
                            .children(groups),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().size_full().child(self.page.clone()).rise(("setting", self.visit), 0)),
            )
    }
}
