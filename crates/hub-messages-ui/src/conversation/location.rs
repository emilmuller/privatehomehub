//! Somebody shares where they are: a small map in the chat, and how long it goes on.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, FontWeight, Role, SharedString, StyleRefinement, div, px};
use hub_app::HomeAssistant;
use hub_chat_ui::bubble::{self, Side};
use hub_client::messenger::{Address, Body, ChatView, MemberRole, Message, Sharing};
use hub_map_ui::{LABEL, MapEvent, MapView};
use hub_position::Problem;
use hub_ui::{ActiveStyle, AssistantIcon, Button, Icon, Link, Picked, StyledText, flyout, high, menu, on_photo};
use hub_views::chat::first_name;
use jiff::{Timestamp, ZonedDateTime};

use super::{Conversation, number};
use crate::{
    how_long::{Done, HowLong, To},
    places::Places,
    whereabouts::{Somebody, left, show_on_map},
};

const WIDTH: f32 = 320.;
const HEIGHT: f32 = 176.;

impl Conversation {
    pub(super) fn has_live_locations(&self) -> bool {
        let now = Timestamp::now();
        let bodies = self.rows.iter().filter_map(|row| Some(&row.message()?.body));
        bodies.into_iter().any(|body| matches!(body, Body::Location { sharing, .. } if !sharing.is_over(now)))
    }

    /// Moves everybody to where they are now, and forgets the maps of those who do not share it any more.
    pub(super) fn keep_locations(&mut self, cx: &mut Context<Self>) {
        let now = Timestamp::now();
        let mut there = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            let Some((message, Body::Location { sharing, .. })) = row.message().map(|message| (message, &message.body))
            else {
                continue;
            };
            // How high it is depends on more than what the message says.
            self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(index..index + 1, cx));
            if !sharing.is_over(now) && sharing.can_see {
                there.push((message.clone(), sharing.clone()));
            }
        }
        self.maps.retain(|share, _| there.iter().any(|(_, sharing)| sharing.id == *share));
        for (message, sharing) in there {
            let Some(position) = Places::of(cx).read(cx).position(sharing.id) else { continue };
            let somebody = Somebody::new(&message, &sharing, Some(position));
            let map = self.maps.entry(sharing.id).or_insert_with(|| {
                let map = cx.new(|cx| MapView::new(cx).still().rounded(px(11.)));
                map.update(cx, |map, _| map.set_covered(0., LABEL));
                let from = sharing.from;
                cx.subscribe(&map, move |_, _, event, cx| {
                    if matches!(event, MapEvent::Opened) {
                        show_on_map(Some(from), cx);
                    }
                })
                .detach();
                map
            });
            map.update(cx, |map, cx| map.set_markers(somebody.marker().into_iter().collect(), cx));
        }
    }

    pub(super) fn location(
        &mut self,
        message: &Message,
        sharing: &Sharing,
        side: Side,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let ink = if side == Side::Mine { c.on_said } else { c.text };
        let quiet = ink.opacity(bubble::QUIET);
        let now = ZonedDateTime::now();
        let whose: SharedString = match message.is_mine {
            true => "Your live location".into(),
            false => format!("{}’s live location", first_name(&message.name)).into(),
        };
        let words = |title: SharedString, more: SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .child(div().letters(style.metrics.body).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().letters(style.metrics.caption).text_color(quiet).child(more))
        };
        let short = |icon: Icon, more: SharedString| {
            let sign = div().flex().flex_none().items_center().justify_center().size(px(36.)).rounded_full();
            div()
                .flex()
                .items_center()
                .gap(px(11.))
                .pl(px(10.))
                .pr(px(18.))
                .py(px(9.))
                .child(sign.bg(ink.opacity(0.1)).child(icon.size(px(17.)).text_color(quiet)))
                .child(words(whose.clone(), more))
                .into_any_element()
        };
        if sharing.is_over(now.timestamp()) {
            return short(Icon::Named("place"), "Live location ended".into());
        }
        if !sharing.can_see {
            let who = first_name(&message.name).to_owned();
            return short(Icon::Lock, format!("Shared before you joined. Ask {who} to share it with you.").into());
        }

        let (position, lost) = {
            let places = Places::of(cx).read(cx);
            (places.position(sharing.id), places.lost().filter(|_| sharing.is_from_here))
        };
        let somebody = Somebody::new(message, sharing, position);
        let more = match (lost, position) {
            (Some(_), None) => "Location not available".into(),
            _ => somebody.words(cx),
        };
        let map = match self.maps.get(&sharing.id) {
            // The rest of the chat stays as it is when more of the map arrives.
            Some(map) => div().size_full().child(map.clone().cached(StyleRefinement::default().size_full())),
            None => {
                let sign = Icon::Named("place").size(px(26.)).text_color(quiet);
                div()
                    .size_full()
                    .rounded(px(11.))
                    .bg(ink.opacity(0.07))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(sign)
            }
        };
        let live = div()
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .h(high(24.))
            .px(px(10.))
            .rounded_full()
            .bg(c.waiting)
            .shadow_sm()
            .text_fine(&style)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.on_waiting)
            .child(div().size(px(6.)).rounded_full().bg(c.on_waiting))
            .child(left(sharing.until, &now));
        let ai = sharing.with_ai.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .letters(style.metrics.caption)
                .text_color(quiet)
                .child(AssistantIcon::new(("location-light", number(sharing.id)), px(14.)))
                .child(format!("Also shared with {}", HomeAssistant::called(cx)))
        });
        let mine = message.is_mine.then(|| self.steer(sharing, cx));
        let trouble = lost.map(|lost| {
            let (words, can_allow) = match lost {
                Problem::NotAllowed => ("Location access is turned off in Windows.", true),
                Problem::Unknown => ("Windows can't find your location right now.", true),
                Problem::NotHere => ("Location sharing isn't supported on this system yet.", false),
            };
            div().letters(style.metrics.body).text_color(ink).child(words).when(can_allow, |this| {
                this.child(Link::new(("allow", number(sharing.id)), "Open Windows settings", |_, _, cx| {
                    cx.open_url(hub_position::SETTINGS);
                }))
            })
        });
        div()
            .id(("live-location", number(sharing.id)))
            .role(Role::Group)
            .aria_label(format!("{whose}. {more}. {}", left(sharing.until, &now)))
            .w(px(WIDTH))
            .max_w_full()
            .p(px(4.))
            .flex()
            .flex_col()
            .child(div().relative().w_full().h(px(HEIGHT)).child(map).child(live))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .px(px(11.))
                    .pt(px(9.))
                    .pb(px(7.))
                    .child(words(whose, more))
                    .children(ai)
                    .children(trouble)
                    .children(mine),
            )
            .into_any_element()
    }

    /// What somebody can do about what they share themselves.
    fn steer(&self, sharing: &Sharing, cx: &mut Context<Self>) -> AnyElement {
        let id = number(sharing.id);
        let changing = self.changing.as_ref().filter(|(share, _)| *share == sharing.id).map(|(_, asks)| asks.clone());
        let is_changing = changing.is_some();
        let ends = sharing.clone();
        let stop = Button::new(("stop-sharing", id), "Stop").on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.chats.read(cx).stop_sharing_location(&ends);
        }));
        let longer = sharing.clone();
        let time =
            flyout(("how-long", id), Button::new(("change-end", id), "Change time"), Anchor::TopCenter, move |_, _| {
                div().children(changing.clone())
            })
            .open(is_changing)
            .on_open_change(cx.listener(move |this, is_open: &bool, _, cx| {
                this.changing = is_open.then(|| {
                    let (chat, chats) = (this.id, this.chats.clone());
                    let asks = cx.new(|cx| HowLong::new(To::Chat(chat), Some(longer.clone()), chats, cx));
                    cx.subscribe(&asks, |this, _, Done, cx| {
                        this.changing = None;
                        cx.notify();
                    })
                    .detach();
                    (longer.id, asks)
                });
                cx.notify();
            }));

        let ai = match (sharing.with_ai, HomeAssistant::called(cx)) {
            (true, ai) => format!("Stop sharing with {ai}"),
            (false, ai) => format!("Share with {ai}"),
        };
        let mut options = vec![Picked::from(ai).icon(Icon::Named("assistant"))];
        let late: Vec<(Address, String)> =
            self.chat.as_ref().filter(|_| sharing.is_from_here).map_or_else(Vec::new, |chat| late(chat, sharing));
        for (_, name) in &late {
            options.push(Picked::from(format!("Share with {name}")).icon(Icon::PersonAdd));
        }
        let (chats, sharing) = (self.chats.clone(), sharing.clone());
        let more = menu(
            ("location-more", id),
            Button::icon_only(("location-more-button", id), Icon::More, "More"),
            Anchor::TopRight,
            options,
            move |picked, _, cx| match picked.checked_sub(1).and_then(|index| late.get(index)) {
                Some((who, _)) => chats.read(cx).share_location_with(&sharing, &[*who]),
                None => chats.read(cx).share_location_with_ai(&sharing, !sharing.with_ai),
            },
        );
        let tools = div().flex().items_center().gap(px(7.)).child(stop).child(time).child(div().flex_1()).child(more);
        // One's own messages have a strong colour, on which only light things can be read.
        on_photo(tools).into_any_element()
    }
}

/// Those who came into the chat after somebody began to share.
fn late(chat: &Arc<ChatView>, sharing: &Sharing) -> Vec<(Address, String)> {
    let people = chat.members.iter().filter(|member| member.role != MemberRole::Ai);
    let people = people.filter(|member| !sharing.seen_by.contains(&member.address));
    people.map(|member| (member.address, first_name(&member.name).to_owned())).collect()
}
