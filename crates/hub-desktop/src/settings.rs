//! The settings, in a window of their own: what there is to set on the left, and the one that is open next to it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, SharedString, Window, div, px};
use hub_app::{InTab, Section};
use hub_ui::{
    ActiveStyle, Icon, ListKey, ListKeys, Platform, Scrolls, StyledText, page_bounds, side_heading, side_panel, turns,
    wide, window_menu_button,
};

use crate::sections::{SETTINGS, SETTINGS_FOR};

pub const LIST: f32 = 212.;

pub struct Settings {
    section: &'static Section,
    page: AnyView,
    keys: ListKeys,
}

impl Settings {
    pub fn new(section: Option<&'static Section>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = || SETTINGS_FOR.iter().flat_map(|(_, all)| *all).find(|section| section.is_for_me(cx));
        let section = section.or_else(first).expect("everybody has something to set");
        let keys = ListKeys::new(cx);
        keys.focus(window, cx);
        keys.reveal();
        Self { section, page: (section.open)(window, cx), keys }
    }

    pub fn open(&mut self, section: &'static Section, window: &mut Window, cx: &mut Context<Self>) {
        if section.id != self.section.id {
            (self.section, self.page) = (section, (section.open)(window, cx));
            self.keys.reveal();
            InTab::here(window, cx).shows(format!("{SETTINGS}:{}", section.id), "Settings", Icon::Settings, window, cx);
            cx.notify();
        }
    }

    fn line(&self, section: &'static Section, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let here = section.id == self.section.id;
        self.keys
            .item(section.id, section.icon, section.name, here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open(section, window, cx)))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let all = SETTINGS_FOR.iter().flat_map(|(_, all)| *all).filter(|section| section.is_for_me(cx));
        let all: Vec<(_, SharedString)> = all.map(|section| (section.id, section.name.into())).collect();
        let on_key = cx.listener(|this, key: &ListKey<&'static str>, window, cx| match key {
            ListKey::Select(id) => {
                let mut all = SETTINGS_FOR.iter().flat_map(|(_, all)| *all);
                if let Some(section) = all.find(|section| section.id == *id) {
                    this.open(section, window, cx);
                }
            }
            // On to what there is to set.
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        });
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
                div().flex_none().w(wide(LIST)).h_full().py(px(8.)).pl(px(8.)).child(side_panel(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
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
                                .when(!mac, |this| {
                                    this.child(div().relative().text_subtitle(&style).child("Settings"))
                                }),
                        )
                        .child(
                            self.keys
                                .over(
                                    div(),
                                    all,
                                    Some(&self.section.id),
                                    move |key, window, cx| on_key(&key, window, cx),
                                    cx,
                                )
                                .id("settings-list")
                                .track_scroll(self.keys.scroll())
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .scrolls()
                                .px(px(8.))
                                .pb(px(12.))
                                .children(groups),
                        ),
                )),
            )
            .child(div().flex_1().min_w_0().h_full().child(turns("setting", self.page.clone(), window, cx)))
    }
}
