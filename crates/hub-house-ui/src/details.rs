//! Everything about one device of the hub's own smart home: how the hub gets along with it, each value that it has with its
//! history, what happened there, and what it is.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Loaded, could_not_load, on_change_of, words};
use hub_client::protocol::house::{ContactState, Device, Fact, HOUSE, Happened, Inside, ValueNow, inside_topic};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Notice, PAGE_EDGE, Reachable, Scrolls, StyledText, Tone, details_row,
    motion::Appears, progress_ring, region, section, section_with, wide,
};
use hub_views::house::exactly;
use uuid::Uuid;

use crate::{
    appliance, controls,
    history::{History, Place},
    network::{HasNetwork, MESH},
    page::show_network,
    state::House,
    upcoming::upcoming,
    update::{self, Updates},
};

/// The page doesn't get wider than this.
const WIDEST: f32 = 1040.;
/// With less room, everything is below each other.
const BESIDE: f32 = 760.;
/// So much of what happened last.
const EVENTS: usize = 12;

pub struct Details {
    id: Uuid,
    inside: Loaded<Inside>,
    /// The value that the graph shows, by its key.
    chosen: Option<String>,
    history: Option<Entity<History>>,
    with_technical: bool,
}

/// Asks the assistant why a device is offline.
pub(crate) fn find_cause(name: &str) -> Button {
    let words = format!("The device “{name}” is offline. Find out why and what I can do.");
    let ask = move |_: &ClickEvent, _: &mut Window, cx: &mut gpui_kit::App| hub_chat_ui::ask(words.clone(), cx);
    Button::new("why", "Find the cause with AI").icon(Icon::Assistant).kind(Kind::Subtle).on_click(ask)
}

impl Details {
    pub fn new(device: &Device, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        let updates = Updates::of(cx);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        let id = device.id;
        let fetch = Loaded::fetcher(
            |this: &mut Self| &mut this.inside,
            move |session| async move { session.inside_device(id).await },
        );
        fetch(cx);
        // Whoever has asked hears once. If that failed, a change of any device is a reason to try again.
        on_change_of(cx, vec![HOUSE.into(), inside_topic(id)], move |this: &mut Self, cx| {
            fetch(cx);
            if let Some(history) = &this.history {
                history.update(cx, |history, cx| history.renew(cx));
            }
        });
        let mut this = Self { id, inside: Loaded::Loading, chosen: None, history: None, with_technical: false };
        if let Some(key) = device.details.graph.clone() {
            this.choose(key, cx);
        }
        this
    }

    pub fn device(&self) -> Uuid {
        self.id
    }

    fn choose(&mut self, key: String, cx: &mut Context<Self>) {
        match &self.history {
            Some(history) => history.update(cx, |history, cx| history.show(&key, cx)),
            None => {
                let (id, key) = (self.id, key.clone());
                self.history = Some(cx.new(|cx| History::new(id, key, Place::Page, cx)));
            }
        }
        self.chosen = Some(key);
        cx.notify();
    }

    /// How the hub gets along with it, and what to do if it doesn't.
    fn contact(&self, inside: &Inside, cx: &mut Context<Self>) -> AnyElement {
        let (style, contact) = (cx.style(), &inside.contact);
        let c = &style.colors;
        let heard = contact.heard.map(|heard| format!("Last heard {}", words::ago(heard)));
        if contact.state == ContactState::Connected {
            let since = format!("Connected since {}", words::since(contact.since));
            let line = [Some(since), heard].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let device = House::of(cx).read(cx).device(self.id);
            let in_network = device.filter(|device| HasNetwork::of(cx).read(cx).has(device)).map(|device| {
                let show = Button::new("in-network", "Show in Thread network").icon(Icon::Named(MESH));
                show.kind(Kind::Subtle).on_click(move |_, _, cx| show_network(Some(device.id), cx))
            });
            return div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_none().size(px(8.)).rounded_full().bg(c.added))
                .child(div().flex_1().min_w_0().text_caption(&style).child(line))
                .children(in_network)
                .into_any_element();
        }
        let title = match contact.state {
            ContactState::Connecting => "Connecting",
            _ => "Offline",
        };
        let failed = (contact.failed > 0)
            .then(|| format!("Tried to connect {}", words::many(contact.failed as usize, "time", "times")));
        let what = match contact.state {
            ContactState::Missing if contact.problem.is_none() => {
                Some("It isn't in the network. Check that it has power, or a battery that isn't empty".to_owned())
            }
            _ => contact.problem.clone(),
        };
        let says: Vec<String> = [heard, what, failed].into_iter().flatten().map(|words| format!("{words}.")).collect();
        let find = find_cause(&inside.name);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Notice::new(Tone::Caution, title).text(says.join(" ")))
            .child(div().flex().child(find))
            .into_any_element()
    }

    /// The values of a device, by what they belong to.
    fn values(&self, inside: &Inside, cx: &mut Context<Self>) -> Div {
        let technical = inside.values.iter().filter(|value| value.is_technical).count();
        let has_parts = {
            let mut parts: Vec<u16> = inside.values.iter().map(|value| value.part).filter(|part| *part > 0).collect();
            parts.dedup();
            parts.len() > 1
        };
        let toggle = (technical > 0).then(|| {
            let words = match self.with_technical {
                true => "Hide technical values".to_owned(),
                false => format!("Show {}", words::many(technical, "technical value", "technical values")),
            };
            Button::new("technical", words).kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.with_technical = !this.with_technical;
                cx.notify();
            }))
        });
        let shown: Vec<&ValueNow> =
            inside.values.iter().filter(|value| self.with_technical || !value.is_technical).collect();
        let groups = shown.chunk_by(|one, next| (one.part, &one.group) == (next.part, &next.group));
        let groups = groups.enumerate().map(|(number, values)| {
            let style = cx.style();
            let (part, group) = (values[0].part, values[0].group.clone());
            let title = if has_parts && part > 0 { format!("{group}, part {part}") } else { group };
            let rows = values.iter().enumerate().map(|(index, value)| self.value((number, index), value, cx));
            let rows: Vec<_> = rows.collect();
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().px(px(12.)).text_caption(&style).child(title))
                .child(Card::new().flush().children([div().p(px(4.)).flex().flex_col().children(rows)]))
        });
        let groups: Vec<_> = groups.collect();
        section_with("Values", "", toggle, cx).children(groups)
    }

    fn value(&self, at: (usize, usize), value: &ValueNow, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_chosen = self.chosen.as_deref() == Some(value.key.as_str());
        let says = exactly(&value.value, value.unit.as_deref(), region());
        let key = value.key.clone();
        let is_unknown = value.value.is_null();
        div()
            .id(SharedString::from(format!("value {} {}", at.0, at.1)))
            .role(gpui_kit::Role::Button)
            .aria_label(format!("{}: {says}", value.name))
            .aria_selected(is_chosen)
            .flex()
            .items_baseline()
            .gap(px(12.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(7.))
            .map(|this| match is_chosen {
                true => this.bg(c.selected),
                false => this.hover(|this| this.bg(c.subtle_hover)),
            })
            .reachable(cx)
            .on_click(cx.listener(move |this, _, _, cx| this.choose(key.clone(), cx)))
            .child(div().flex_1().min_w_0().text_body(&style).child(value.name.clone()))
            .child(
                div()
                    .max_w(relative_half())
                    .min_w_0()
                    .text_right()
                    .text_body(&style)
                    .when(is_unknown, |this| this.text_color(c.text_tertiary))
                    .child(says),
            )
            .into_any_element()
    }

    fn events(&self, inside: &Inside, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let row = |(index, happened): (usize, &Happened)| {
            let (key, value) = (happened.key.clone(), &happened.value);
            let more = (!value.is_null() && value.as_object().is_none_or(|parts| !parts.is_empty()))
                .then(|| exactly(value, None, region()));
            div()
                .id(("event", index))
                .role(gpui_kit::Role::Button)
                .aria_label(happened.name.clone())
                .px(px(8.))
                .py(px(5.))
                .rounded(px(7.))
                .hover(|this| this.bg(style.colors.subtle_hover))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.choose(key.clone(), cx)))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(happened.name.clone()))
                        .child(div().flex_none().text_caption(&style).child(words::when(happened.at))),
                )
                .children(more.map(|more| div().text_caption(&style).child(more)))
        };
        let rows: Vec<_> = inside.happened.iter().take(EVENTS).enumerate().map(row).collect();
        let card = Card::new().flush().children([div().p(px(4.)).flex().flex_col().children(rows)]);
        (!inside.happened.is_empty()).then(|| section("Events", "", cx).child(card))
    }

    fn facts(&self, title: &'static str, facts: &[Fact], cx: &Context<Self>) -> Option<Div> {
        let style = cx.style();
        let rows = facts.iter().map(|fact| details_row(fact.name.clone(), fact.value.clone(), &style));
        (!facts.is_empty()).then(|| section(title, "", cx).child(Card::new().children(rows)))
    }
}

/// So that the name of a value always has room beside it.
fn relative_half() -> gpui_kit::DefiniteLength {
    gpui_kit::relative(0.62)
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inside = match &self.inside {
            Loaded::Ready(inside) => inside.clone(),
            Loaded::Failed(words) => {
                return could_not_load("Couldn't load this device", words.clone()).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                return div().size_full().flex().justify_center().p(px(28.)).child(ring).into_any_element();
            }
        };
        let is_wide = window.viewport_size().width > wide(BESIDE);
        let contact = self.contact(&inside, cx);
        let banner = inside.firmware.as_ref().and_then(|firmware| update::banner(self.id, firmware, cx));
        let device = House::of(cx).read(cx).device(self.id);
        let by_hand = device.as_ref().and_then(|device| controls::by_hand(device, cx));
        let belongs = device.as_ref().and_then(|device| appliance::belongs(device, false, cx));
        let upcoming = device.as_ref().and_then(|device| upcoming(device, Place::Page, cx));
        let automations = device.and_then(|device| controls::automations(&device, false, cx));
        let history = self.history.clone().map(|history| Card::new().child(history));
        let values = self.values(&inside, cx);
        // That is in a section of its own then.
        let is_said = |fact: &Fact| fact.name == "Firmware version" && inside.firmware.is_some();
        let about: Vec<Fact> = inside.about.iter().filter(|fact| !is_said(fact)).cloned().collect();
        let others = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(upcoming.map(|upcoming| Card::new().child(upcoming)))
            .children(belongs)
            .children(automations.map(|automations| Card::new().child(automations)))
            .children(self.events(&inside, cx))
            .children(inside.firmware.as_ref().map(|firmware| update::software(firmware, cx)))
            .children(self.facts("About", &about, cx))
            .children(self.facts("Connection", &inside.contact.way, cx));
        let below = match is_wide {
            true => div()
                .flex()
                .items_start()
                .gap(px(24.))
                .child(div().flex_1().min_w_0().child(values))
                .child(div().w(wide(320.)).flex_none().child(others)),
            false => div().flex().flex_col().gap(px(14.)).child(others).child(values),
        };
        let column = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .w_full()
            .max_w(px(WIDEST))
            .mx_auto()
            .child(contact)
            .children(banner)
            .children(by_hand)
            .children(history)
            .child(below)
            .appears("details");
        div().id("details").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(32.)).child(column).into_any_element()
    }
}
