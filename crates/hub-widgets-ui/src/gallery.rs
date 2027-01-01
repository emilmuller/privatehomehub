//! The window where people choose their widgets: what there is at the left, and each of them as it will be, on the desktop or
//! on Home. What the hub chooses itself, they can always or never want.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{OnDesktop, Part, Section, Seen, has_widgets, keep_in};
use hub_client::protocol::front::Wish;
use hub_day_ui::Front;
use hub_screens_ui::{Brought, Screens};
use hub_ui::{
    ActiveStyle, AfterClick, Card, Edge, Icon, ListKey, ListKeys, Scrolls, Side, StyledText, Toolbar, Tools, Turn,
    on_desktop::has_place, on_off, screen, side, side_heading, side_title, with_list,
};

use crate::{
    face::Face,
    for_you::is_there,
    kinds::{Extent, Kind},
    places::GAP,
    samples::sample,
    wanted::wanted,
    widgets::Widgets,
};

/// How wide the list is, and under which name that is kept.
const WIDE: f32 = 220.;
const LIST: &str = "widgets";
pub const SHOW_WIDGETS: &str = "Show widgets";

pub const WIDGETS: Section =
    Section::new("widgets", "Widgets", Icon::Named("large-icons"), |window, cx| Gallery::of(window, cx).into())
        .seen(Seen::App)
        .about("Your calendar, the weather and more at a glance")
        .also("desktop, gadgets, clock on the desktop, skrivebord")
        .unlisted()
        .size(860., 760.)
        .starts(|cx| {
            Widgets::of(cx);
            let is_there = |what: &OnDesktop, cx: &mut App| {
                let kind = Kind::of(what);
                if !has_place(cx) {
                    return kind.thing().is_some_and(|thing| Front::of(cx).read(cx).wish(&thing).show == Some(true));
                }
                let widgets = Widgets::of(cx).read(cx);
                widgets.is_on() && widgets.shows(&kind)
            };
            let show = |what: &OnDesktop, is_shown: bool, cx: &mut App| {
                let kind = Kind::of(what);
                if !has_place(cx) {
                    let Some(thing) = kind.thing() else { return };
                    return Front::of(cx).update(cx, |front, cx| match is_shown {
                        true => front.want(thing.clone(), Wish { show: Some(true), ..front.wish(&thing) }, cx),
                        false => front.hide(thing, cx),
                    });
                }
                Widgets::of(cx).update(cx, |widgets, cx| match is_shown {
                    true => widgets.have(kind, cx),
                    false => widgets.have_no(&kind, cx),
                });
            };
            has_widgets(is_there, show, cx);
        })
        .parts(&[Part::of(SHOW_WIDGETS, Icon::Named("large-icons"))]);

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
            widgets.update(cx, Widgets::know);
            let screens = Screens::all(cx);
            cx.observe(&screens, |_, _, cx| cx.notify()).detach();
            let brought = Brought::all(cx);
            cx.observe(&brought, |_, _, cx| cx.notify()).detach();
            let front = Front::of(cx);
            cx.observe(&front, |_, _, cx| cx.notify()).detach();
            let keys = ListKeys::new("Widgets", cx);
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
            ListKey::Select(kind) => this.go(kind.clone(), cx),
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        });
        let mut items: Vec<AnyElement> = Vec::new();
        let mut from = None;
        for (index, (kind, name)) in kinds.iter().enumerate() {
            // The lists of a program stand below its name, because each of them has only its own. So do devices.
            let group: Option<SharedString> = match kind {
                Kind::Brought { screen, .. } => {
                    Screens::all(cx).read(cx).get(*screen).map(|screen| screen.name.clone().into())
                }
                Kind::Device(_) => Some("Devices".into()),
                _ => None,
            };
            if group != from {
                items.extend(group.clone().map(|name| side_heading(name, cx).into_any_element()));
                from = group;
            }
            let (kind, icon) = (kind.clone(), kind.icon(cx));
            let item = self.keys.item(("kind", index), icon, name.clone(), self.kind == kind, cx);
            items.push(item.on_click(cx.listener(move |this, _, _, cx| this.go(kind.clone(), cx))).into_any_element());
        }
        let rows = kinds.to_vec();
        let widgets = self.widgets.clone();
        let is_on = widgets.read(cx).is_on();
        let turn = on_off("show-widgets", SHOW_WIDGETS, is_on, cx, move |is_on, _, cx| {
            widgets.update(cx, |widgets, cx| widgets.turn(is_on, cx));
        });
        let words = div().flex_1().min_w_0().text_body(&cx.style()).child(SHOW_WIDGETS);
        let turn = has_place(cx).then(|| {
            div().flex().flex_none().items_center().gap(px(8.)).px(px(18.)).py(px(14.)).child(words).child(turn)
        });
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
            .children(turn);
        side(LIST, Edge::Left, WIDE, content, cx)
    }

    /// Whether the hub may show it where it chooses: on Home, or in the widget "For you" if somebody has that.
    fn chosen(&self, kind: &Kind, cx: &mut Context<Self>) -> Option<AnyElement> {
        let has_home = !has_place(cx);
        let words = match kind {
            Kind::Attention if has_home => "Home always shows this when something needs attention.",
            Kind::ForYou => "To choose what it can show, open another widget here.",
            // It is only where somebody puts it.
            Kind::Device(_) => return None,
            _ => {
                // The day in a sentence only stands in for the others there.
                let is_possible = has_home || (*kind != Kind::Today && is_there(cx));
                let thing = kind.thing().filter(|_| is_possible)?;
                let name = if has_home { "Show on Home" } else { "Show in the For you widget" };
                return Some(Card::new().flush().child(wanted(thing, kind.icon(cx), name, cx)).into_any_element());
            }
        };
        Some(div().text_note(&cx.style()).child(words).into_any_element())
    }

    fn page(&mut self, kind: Kind, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let samples: Vec<_> = kind
            .extents(cx)
            .iter()
            .map(|extent| {
                let make = || cx.new(|cx| Face::new(kind.clone(), extent.sample(cx), cx));
                let face = self.faces.entry((kind.clone(), *extent)).or_insert_with(make);
                sample(face, &kind, *extent, extent.name().into(), cx)
            })
            .collect();
        let content = div().id("widget-samples").size_full().scrolls().px(px(28.)).pt(px(14.)).pb(px(32.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(div().text_note(&style).child(kind.about(cx)))
                .child(div().flex().flex_wrap().gap(GAP).children(samples))
                .children(self.chosen(&kind, cx)),
        );
        let name = kind.name(cx).unwrap_or_default();
        screen(Toolbar::new(name).inner(), content, cx).into_any_element()
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut kinds: Vec<(Kind, SharedString)> =
            Kind::all(cx).into_iter().filter_map(|kind| Some((kind.clone(), kind.full_name(cx)?))).collect();
        // Home itself is what the hub chose.
        kinds.retain(|(kind, _)| has_place(cx) || *kind != Kind::ForYou);
        // What the assistant made can go away while somebody looks at it.
        if !kinds.iter().any(|(kind, _)| *kind == self.kind) {
            self.kind = Kind::Events;
        }
        let turn = Turn::to("widget-kind", self.kind.clone(), window, cx);
        let page = turn.draw(|kind| self.page(kind.clone(), cx));
        let list = self.list(&kinds, window, cx);
        with_list(list, page, AfterClick::Goes, window, cx)
    }
}
