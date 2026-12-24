//! The map with everybody who shares where they are, and what stays in sight for as long as somebody does it themselves.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, Role, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Hit, HomeLocation, go_to_and, keep_in, words};
use hub_client::messenger::{Address, Message, Position, Sharing};
use hub_map_ui::{Looks, MapEvent, MapView, Marker, Pieces, SURE, Spot};
use hub_ui::{ActiveStyle, Avatar, Button, Icon, StyledText, Toolbar, glass, page_width, screen, side_heading, smooth};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    MAP,
    chats::Chats,
    how_long::end,
    page::show_chat,
    places::{Places, Steady},
    rows::first_name,
    share_where::ShareWhere,
};

/// Somebody who has not been heard of for so long may be somewhere else by now.
const OLD: Duration = Duration::from_secs(3 * 60);
/// In metres. Closer than that they are at home.
const AT_HOME: f64 = 70.;
/// In metres a second. Slower than that nobody is on their way.
const ON_THE_WAY: f64 = 2.5;

/// One person who shares where they are.
#[derive(Clone)]
pub struct Somebody {
    pub address: Address,
    pub person: Option<Uuid>,
    pub name: SharedString,
    pub is_me: bool,
    pub position: Option<Position>,
    /// In every chat where they do. The one with the newest position comes first.
    pub sharing: Vec<Sharing>,
}

impl Somebody {
    pub fn new(message: &Message, sharing: &Sharing, position: Option<Position>) -> Self {
        Self {
            address: sharing.from,
            person: message.person,
            name: message.name.clone().into(),
            is_me: message.is_mine,
            position,
            sharing: vec![sharing.clone()],
        }
    }

    /// Everybody whom whoever is signed in can see now. They come first themselves.
    pub fn all(cx: &mut App) -> Vec<Self> {
        let (chats, places) = (Chats::of(cx), Places::of(cx));
        let (chats, places) = (chats.read(cx), places.read(cx));
        let mut all: Vec<Self> = Vec::new();
        for (_, message, sharing) in chats.view().sharing(Timestamp::now()).filter(|(_, _, sharing)| sharing.can_see) {
            let new = Self::new(message, sharing, places.position(sharing.id));
            let Some(known) = all.iter_mut().find(|known| known.address == new.address) else {
                all.push(new);
                continue;
            };
            if new.position.map(|position| position.at) > known.position.map(|position| position.at) {
                known.position = new.position;
                known.sharing.splice(0..0, new.sharing);
            } else {
                known.sharing.extend(new.sharing);
            }
        }
        all.sort_by_key(|somebody| (!somebody.is_me, somebody.name.to_lowercase()));
        all
    }

    fn spot(&self) -> Option<Spot> {
        self.position.map(|position| Spot { latitude: position.latitude, longitude: position.longitude })
    }

    fn is_old(&self) -> bool {
        self.position.is_some_and(|position| Timestamp::now().duration_since(position.at).unsigned_abs() > OLD)
    }

    /// On the map.
    pub fn marker(&self) -> Option<Marker> {
        let (position, spot) = (self.position?, self.spot()?);
        let words = if self.is_me { "You".into() } else { first_name(&self.name).to_owned().into() };
        Some(Marker {
            id: self.address.mark(),
            spot,
            accuracy: position.accuracy,
            heading: position.heading,
            looks: Looks::Person { person: self.person, name: self.name.clone(), words },
            is_old: self.is_old(),
        })
    }

    /// Where they are, the way people say it.
    pub fn words(&self, cx: &mut App) -> SharedString {
        let (Some(position), Some(spot)) = (self.position, self.spot()) else {
            return "Waiting for location…".into();
        };
        let home =
            home(cx).is_some_and(|home| home.distance(spot) < AT_HOME + position.accuracy.unwrap_or(0.).min(100.));
        // Computers often only know it from the Wi-Fi around them.
        let unsure = position.accuracy.unwrap_or(0.);
        let place = match home {
            true if unsure < SURE => Some("At home".into()),
            true => Some("Near home".into()),
            false => Pieces::of(cx).update(cx, |pieces, cx| pieces.name(spot, unsure, cx)),
        };
        let speed = position.speed.filter(|speed| *speed > ON_THE_WAY && !self.is_old());
        let more = match speed {
            Some(speed) => Some(format!("{:.0} km/h", speed * 3.6)),
            None => self.is_old().then(|| format!("updated {}", words::ago(position.at))),
        };
        let within = (unsure >= SURE).then(|| match unsure {
            ..950. => format!("accurate to {:.0} m", (unsure / 100.).ceil() * 100.),
            _ => format!("accurate to {:.0} km", (unsure / 1000.).ceil()),
        });
        let parts: Vec<String> = place.map(String::from).into_iter().chain(within).chain(more).collect();
        match parts.is_empty() {
            // The map still looks up what the place is called.
            true => "Live".into(),
            false => words::capital(&parts.join(" · ")).into(),
        }
    }

    /// When the last of what they share ends.
    fn until(&self) -> Option<Timestamp> {
        let ends: Option<Vec<Timestamp>> = self.sharing.iter().map(|sharing| sharing.until).collect();
        ends?.into_iter().max()
    }
}

fn home(cx: &App) -> Option<Spot> {
    HomeLocation::get(cx).map(|home| Spot { latitude: home.latitude, longitude: home.longitude })
}

/// How long it still goes on, in few words.
pub fn left(until: Option<Timestamp>, now: &ZonedDateTime) -> SharedString {
    let Some(until) = until else { return "Live".into() };
    let minutes = (until.duration_since(now.timestamp()).as_secs() + 59) / 60;
    match minutes {
        ..=1 => "1 min left".into(),
        2..60 => format!("{minutes} min left").into(),
        _ => format!("Until {}", end(until, now)).into(),
    }
}

/// Shows the map, with somebody in its middle.
pub fn show_on_map(who: Option<Address>, cx: &mut App) {
    let then = move |window: &mut Window, cx: &mut App| {
        Whereabouts::of(window, cx).update(cx, |this, cx| {
            this.map.update(cx, |map, cx| match who {
                Some(who) => map.lead_to(who.mark(), cx),
                None => map.show_all(cx),
            });
        });
    };
    go_to_and(MAP.id, then, cx);
}

/// For the search for everything.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let all = Somebody::all(cx);
    let mut hits = Vec::new();
    for somebody in all.into_iter().filter(|somebody| somebody.name.to_lowercase().contains(words)) {
        let address = somebody.address;
        hits.push(Hit {
            icon: Icon::Named("place"),
            color: None,
            title: format!("{}'s location", first_name(&somebody.name)).into(),
            note: somebody.words(cx),
            open: std::rc::Rc::new(move |_, cx| show_on_map(Some(address), cx)),
        });
    }
    Task::ready(hits)
}

pub struct Whereabouts {
    chats: Entity<Chats>,
    map: Entity<MapView>,
    people: Vec<Somebody>,
    share: Entity<ShareWhere>,
    _changes: [Subscription; 5],
}

impl Whereabouts {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| Self::new(cx))
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let (chats, places) = (Chats::of(cx), Places::of(cx));
        let (map, pieces) = (cx.new(MapView::new), Pieces::of(cx));
        let changes = [
            cx.observe(&chats, |this, _, cx| this.arrange(cx)),
            cx.observe(&places, |this, _, cx| this.arrange(cx)),
            cx.observe_global::<HomeLocation>(Self::arrange),
            // Places have names once their part of the map is there.
            cx.observe(&pieces, |_, _, cx| cx.notify()),
            cx.subscribe(&map, |_, map, event, cx| {
                if let MapEvent::Picked(id) = event {
                    let id = *id;
                    map.update(cx, |map, cx| map.lead_to(id, cx));
                    cx.notify();
                }
            }),
        ];
        let mut this = Self { chats, map, people: Vec::new(), share: cx.new(ShareWhere::new), _changes: changes };
        this.arrange(cx);
        this
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        self.people = Somebody::all(cx);
        let home = home(cx).map(Marker::home);
        let markers = home.into_iter().chain(self.people.iter().filter_map(Somebody::marker)).collect();
        self.map.update(cx, |map, cx| map.set_markers(markers, cx));
        cx.notify();
    }

    fn person(&self, somebody: &Somebody, now: &ZonedDateTime, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mark = somebody.address.mark();
        let id = mark.as_u64_pair().1;
        let is_led = self.map.read(cx).leading() == Some(mark);
        let name: SharedString =
            if somebody.is_me { "You".into() } else { first_name(&somebody.name).to_owned().into() };
        let words = somebody.words(cx);
        let ends = left(somebody.until(), now);
        let chat = somebody.sharing[0].chat;
        let shared = somebody.sharing.clone();
        let act = match somebody.is_me {
            true => Button::new(("stop", id), "Stop").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                shared.iter().for_each(|sharing| this.chats.read(cx).stop_sharing_location(sharing));
            })),
            false => {
                Button::icon_only(("write", id), Icon::Comment, format!("Message {name}")).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    show_chat(chat, cx);
                })
            }
        };
        let can_find = somebody.position.is_some();
        div()
            .id(("somebody", id))
            .role(Role::Button)
            .aria_label(format!("{name}. {words}"))
            .flex()
            .items_center()
            .gap(px(11.))
            .p(px(9.))
            .rounded(style.metrics.control_radius)
            .when(is_led, |this| this.bg(c.selected))
            .when(!is_led, |this| this.hover(|this| this.bg(c.subtle_hover)))
            .when(can_find, |this| {
                this.on_click(cx.listener(move |this, _, _, cx| {
                    this.map.update(cx, |map, cx| map.lead_to(mark, cx));
                    cx.notify();
                }))
            })
            .child(
                div()
                    .flex_none()
                    .when(somebody.is_old(), |this| this.opacity(0.6))
                    .child(Avatar::new(somebody.name.clone()).of(somebody.person).size(px(38.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(7.))
                            .child(div().text_strong(&style).truncate().child(name))
                            .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(ends)),
                    )
                    .child(div().text_caption(&style).truncate().child(words)),
            )
            .child(act)
            .into_any_element()
    }

    fn nobody(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .child(div().text_strong(&style).child("Nobody is sharing their location"))
            .child(
                div()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("Anyone who shares their live location with you in a chat is on this map."),
            )
            .into_any_element()
    }
}

impl Render for Whereabouts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = ZonedDateTime::now();
        let people = self.people.clone();
        let mut lines: Vec<AnyElement> = people.iter().map(|somebody| self.person(somebody, &now, cx)).collect();
        match lines.is_empty() {
            true => lines.push(self.nobody(cx)),
            false => lines.insert(0, side_heading("Sharing their location", cx).into_any_element()),
        }
        let radius = cx.style().metrics.card_radius;
        let width = (page_width(window, cx) - px(28.)).min(px(316.));
        self.map.update(cx, |map, _| map.set_covered((width + px(28.)).as_f32(), 0.));
        let list = div()
            .absolute()
            .top(px(14.))
            .left(px(14.))
            .w(width)
            .max_h(px(420.))
            .rounded(radius)
            .occlude()
            .child(glass(radius))
            .child(
                div()
                    .id("everybody")
                    .relative()
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .p(px(5.))
                    .child(smooth("lines").children(lines)),
            );
        let body = div().relative().size_full().overflow_hidden().child(self.map.clone()).child(list);
        screen(Toolbar::new(MAP.name).right(self.share.clone()), body, cx)
    }
}

/// Says that whoever is signed in shares where they are, from whichever device, and lets them stop. Draws nothing while
/// they do not. It belongs where it is always in sight.
pub struct SharingPill {
    /// What this person shares, and how long it goes on.
    shared: Steady<(Vec<Sharing>, SharedString)>,
}

impl SharingPill {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let say = |cx: &mut App| {
            let shared = Chats::of(cx).read(cx).shared_by_me();
            let ends: Option<Vec<Timestamp>> = shared.iter().map(|sharing| sharing.until).collect();
            let ends = left(ends.and_then(|ends| ends.into_iter().max()), &ZonedDateTime::now());
            (shared, ends)
        };
        Self { shared: Steady::new(say, cx) }
    }
}

impl Render for SharingPill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (shared, ends) = self.shared.get(cx).clone();
        if shared.is_empty() {
            return div();
        }
        let style = cx.style();
        let c = &style.colors;
        let me = shared[0].from;
        // It stands in a title bar, where a narrow window has little room between the title and its buttons.
        let words = match window.viewport_size().width {
            width if width < px(480.) => None,
            width if width < px(800.) => Some("Sharing".to_owned()),
            _ => Some(format!("Sharing your location · {ends}")),
        };
        let words = div()
            .id("see-sharing")
            .role(Role::Button)
            .aria_label("You're sharing your location. Show on map")
            .flex()
            .items_center()
            .gap(px(6.))
            .on_click(move |_, _, cx| show_on_map(Some(me), cx))
            .child(Icon::Named("place").size(px(13.)))
            .children(words);
        let stop = div()
            .id("stop-sharing-everywhere")
            .role(Role::Button)
            .aria_label("Stop sharing location")
            .flex()
            .items_center()
            .h(px(20.))
            .px(px(9.))
            .rounded_full()
            .bg(c.waiting)
            .text_color(c.on_waiting)
            .hover(|this| this.opacity(0.88))
            .on_click(move |_, _, cx| {
                let chats = Chats::of(cx);
                shared.iter().for_each(|sharing| chats.read(cx).stop_sharing_location(sharing));
            })
            .child("Stop");
        div().child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.))
                .h(px(26.))
                .pl(px(10.))
                .pr(px(3.))
                .rounded_full()
                // Of its own, because it may lie on a photo of any color.
                .bg(c.glass)
                .border_1()
                .border_color(c.glass_edge)
                .text_caption(&style)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.text)
                .whitespace_nowrap()
                .child(words)
                .child(stop),
        )
    }
}
