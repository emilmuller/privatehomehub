//! The window where people choose their widgets: what there is at the left, and each of them as it will be on the desktop.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, Role, SharedString, Window, div, px};
use hub_app::{Part, Section, keep_in};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Icon, Kind as Look, ListKey, ListKeys, Scrolls, Side, StyledText,
    TILE_RADIUS, Toolbar, Tools, Turn, on_off, screen, side, side_title, with_list,
};

use crate::{
    face::Face,
    kinds::{Extent, Kind},
    places::GAP,
    widgets::Widgets,
};

/// How wide the list is, and under which name that is kept.
const WIDE: f32 = 220.;
const LIST: &str = "widgets";
const SHOW: &str = "Show widgets";

pub const WIDGETS: Section =
    Section::new("widgets", "Widgets", Icon::Named("large-icons"), |window, cx| Gallery::of(window, cx).into())
        .about("Your calendar, the weather and more on the desktop")
        .unlisted()
        .size(860., 760.)
        .starts(|cx| {
            Widgets::of(cx);
        })
        .parts(&[Part::of(SHOW, Icon::Named("large-icons"))]);

struct Gallery {
    widgets: Entity<Widgets>,
    kind: Kind,
    faces: HashMap<(Kind, Extent), Entity<Face>>,
    keys: ListKeys,
}

impl Gallery {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| {
            let widgets = Widgets::of(cx);
            cx.observe(&widgets, |_, _, cx| cx.notify()).detach();
            let screens = Screens::all(cx);
            cx.observe(&screens, |_, _, cx| cx.notify()).detach();
            let keys = ListKeys::new(cx);
            keys.focus(window, cx);
            Self { widgets, kind: Kind::Events, faces: HashMap::new(), keys }
        })
    }

    fn go(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.kind = kind;
        self.keys.reveal();
        cx.notify();
    }

    fn list(&self, kinds: &[(Kind, SharedString)], window: &Window, cx: &mut Context<Self>) -> Side {
        let on_key = cx.listener(|this, key: &ListKey<Kind>, window, cx| match key {
            ListKey::Select(kind) => this.go(*kind, cx),
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        });
        let items: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(index, (kind, name))| {
                let (kind, icon) = (*kind, kind.icon(cx));
                self.keys
                    .item(("kind", index), icon, name.clone(), self.kind == kind, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(kind, cx)))
            })
            .collect();
        let rows = kinds.to_vec();
        let widgets = self.widgets.clone();
        let is_on = widgets.read(cx).is_on();
        let turn = on_off("show-widgets", SHOW, is_on, cx, move |is_on, _, cx| {
            widgets.update(cx, |widgets, cx| widgets.turn(is_on, cx));
        });
        let words = div().flex_1().min_w_0().text_body(&cx.style()).child(SHOW);
        let turn = div().flex().flex_none().items_center().gap(px(8.)).px(px(18.)).py(px(14.)).child(words).child(turn);
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(side_title(WIDGETS.name, Tools::new(), window, cx))
            .child(
                self.keys
                    .over(div(), rows, Some(&self.kind), move |key, window, cx| on_key(&key, window, cx), cx)
                    .id("widget-kinds")
                    .track_scroll(self.keys.scroll())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .gap(px(1.))
                    .px(px(8.))
                    .pb(px(12.))
                    .children(items),
            )
            .child(turn);
        side(LIST, Edge::Left, WIDE, content, cx)
    }

    /// One of them in this size, as it will be, with the button that puts it on the desktop.
    fn sample(&mut self, kind: Kind, extent: Extent, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let face = self.faces.entry((kind, extent)).or_insert_with(|| cx.new(|cx| Face::new(kind, extent, cx)));
        let face = face.clone();
        let there = self.widgets.read(cx).has(kind, extent);
        let widgets = self.widgets.clone();
        let press = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            widgets.update(cx, |widgets, cx| match there {
                Some(id) => widgets.remove(id, cx),
                None => widgets.add(kind, extent, cx),
            });
        };
        let room = extent.room();
        let id = |part: &str| SharedString::from(format!("{part}-{}", extent.name()));
        // It only shows how it will look, so all of it does the same as the button.
        let cover = div()
            .id(id("cover"))
            .role(Role::Button)
            .aria_label(format!("{}. {}", extent.name(), if there.is_some() { "Remove" } else { "Add" }))
            .absolute()
            .inset_0()
            .occlude()
            .rounded(TILE_RADIUS)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .on_click(press.clone());
        let sample = div()
            .relative()
            .w(room.width)
            .h(room.height)
            .rounded(TILE_RADIUS)
            .bg(style.colors.card)
            .border_1()
            .border_color(style.colors.card_border)
            .child(face)
            .child(cover);
        let button = match there {
            Some(_) => Button::new(id("remove"), "Remove").kind(Look::Subtle),
            None => Button::new(id("add"), "Add"),
        };
        let below = div()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(4.))
            .child(div().text_note(&style).child(extent.name()))
            .child(button.small().on_click(press));
        div().flex().flex_col().flex_none().w(room.width).gap(px(8.)).child(sample).child(below).into_any_element()
    }

    fn page(&mut self, kind: Kind, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let samples: Vec<_> = kind.extents().iter().map(|extent| self.sample(kind, *extent, cx)).collect();
        let content = div().id("widget-samples").size_full().scrolls().px(px(28.)).pt(px(14.)).pb(px(32.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(div().text_note(&style).child(kind.about(cx)))
                .child(div().flex().flex_wrap().gap(GAP).children(samples)),
        );
        let name = kind.name(cx).unwrap_or_default();
        screen(Toolbar::new(name).inner(), content, cx).into_any_element()
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kinds: Vec<(Kind, SharedString)> =
            Kind::all(cx).into_iter().filter_map(|kind| Some((kind, kind.name(cx)?))).collect();
        // What the assistant made can go away while somebody looks at it.
        if !kinds.iter().any(|(kind, _)| *kind == self.kind) {
            self.kind = Kind::Events;
        }
        let turn = Turn::to("widget-kind", self.kind, window, cx);
        let page = turn.draw(|kind| self.page(*kind, cx));
        let list = self.list(&kinds, window, cx);
        with_list(list, page, AfterClick::Goes, window, cx)
    }
}
