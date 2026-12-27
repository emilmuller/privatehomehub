//! Everybody who shares where they are, for the page with the map, and what stays in sight for as long as somebody does it themselves.

use std::{ops::Deref, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, Role, SharedString,
    Subscription, Task, Window, div, px,
};
use hub_app::{Deed, Front, Hit, HomeLocation, Live, LiveAbout, Says, end_live, every_minute, keep, show_live};
use hub_client::messenger::{Address, Message, Position, Sharing};
use hub_map_ui::{Looks, Marker, Names, Spot, Wish};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, ListKeys, OnGlass, Reachable, StyledText, glass, high, region, smooth,
};
use hub_views::{
    chat::first_name,
    locations::{self, Sharer, last_end},
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    chats::Chats,
    page::show_chat,
    places::{Places, Steady},
};

/// One person who shares where they are, as this app shows them.
#[derive(Clone, PartialEq)]
pub struct Somebody(Sharer);

impl Deref for Somebody {
    type Target = Sharer;

    fn deref(&self) -> &Sharer {
        &self.0
    }
}

impl Somebody {
    pub fn new(message: &Message, sharing: &Sharing, position: Option<Position>) -> Self {
        Self(Sharer::new(message, sharing, position))
    }

    /// Everybody whom whoever is signed in can see now. They come first themselves.
    pub fn all(cx: &mut App) -> Vec<Self> {
        let (chats, places) = (Chats::of(cx), Places::of(cx));
        let (view, places) = (chats.read(cx).view(), places.read(cx));
        Sharer::all(view, Timestamp::now(), |share| places.position(share)).into_iter().map(Self).collect()
    }

    /// Opens the chat where they share it.
    pub fn write(&self, cx: &mut App) {
        show_chat(self.sharing[0].chat, cx);
    }

    /// Ends it in every chat. Only for whoever is signed in.
    pub fn stop(&self, cx: &mut App) {
        let chats = Chats::of(cx);
        self.sharing.iter().for_each(|sharing| chats.read(cx).stop_sharing_location(sharing));
    }

    /// What the list and the map call them.
    pub fn called(&self) -> SharedString {
        self.0.called().to_owned().into()
    }

    /// How long it still goes on.
    pub fn left(&self) -> SharedString {
        self.0.left(&ZonedDateTime::now(), region()).into()
    }

    /// On the map.
    pub fn marker(&self) -> Option<Marker> {
        let (position, spot) = (self.position?, self.spot()?);
        let name = self.name.clone().into();
        Some(Marker {
            id: self.address.mark(),
            spot,
            accuracy: position.accuracy,
            heading: position.heading,
            looks: Looks::Person { person: self.person, name, words: self.called() },
            is_old: self.is_old(Timestamp::now()),
        })
    }

    /// Where they are, the way people say it.
    pub fn words(&self, cx: &mut App) -> SharedString {
        let (home, names) = (home(cx), Names::of(cx));
        let name_of = |spot, unsure| names.update(cx, |names, cx| names.name(spot, unsure, cx)).map(String::from);
        self.0.words(home, name_of, &ZonedDateTime::now(), region()).into()
    }
}

fn home(cx: &App) -> Option<Spot> {
    HomeLocation::get(cx).map(|home| Spot { latitude: home.latitude, longitude: home.longitude })
}

/// How long all of this still goes on, in few words.
pub fn left(shared: &[Sharing]) -> SharedString {
    locations::left(last_end(shared), &ZonedDateTime::now(), region()).into()
}

/// Shows the map, with somebody in its middle.
pub fn show_on_map(who: Option<Address>, cx: &mut App) {
    let wish = who.map_or(Wish::Everyone, |who| Wish::Somebody(who.mark()));
    hub_map_ui::show_on_map(wish, cx);
}

/// For the search for everything.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let all = Somebody::all(cx);
    let mut hits = Vec::new();
    for somebody in all.into_iter().filter(|somebody| somebody.name.to_lowercase().contains(words)) {
        let address = somebody.address;
        let title = format!("{}'s location", first_name(&somebody.name));
        hits.push(Hit::new(Icon::Place, title, somebody.words(cx), move |_, cx| show_on_map(Some(address), cx)));
    }
    Task::ready(hits)
}

/// Everybody who shares where they are, one below the other, for the page with the map.
pub struct Sharers {
    keys: ListKeys,
    people: Vec<Somebody>,
    /// By their marker.
    selected: Option<Uuid>,
    _changes: [Subscription; 4],
}

/// What somebody does with a person in the list. They are named by their marker.
pub enum OnSharer {
    Selected(Uuid),
    /// A right click, at this point of the window.
    Asked(Uuid, Point<Pixels>),
}

impl EventEmitter<OnSharer> for Sharers {}

impl Sharers {
    pub fn new(keys: ListKeys, cx: &mut Context<Self>) -> Self {
        let (chats, places, names) = (Chats::of(cx), Places::of(cx), Names::of(cx));
        let changes = [
            cx.observe(&chats, |this, _, cx| this.arrange(cx)),
            cx.observe(&places, |this, _, cx| this.arrange(cx)),
            cx.observe_global::<HomeLocation>(Self::arrange),
            // Places have names once their part of the map is there.
            cx.observe(&names, |_, _, cx| cx.notify()),
        ];
        let people = Somebody::all(cx);
        Self { keys, people, selected: None, _changes: changes }
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        self.people = Somebody::all(cx);
        cx.notify();
    }

    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    pub fn markers(&self) -> impl Iterator<Item = Marker> {
        self.people.iter().filter_map(Somebody::marker)
    }

    /// The one whose marker has this id.
    pub fn get(&self, mark: Uuid) -> Option<&Somebody> {
        self.people.iter().find(|somebody| somebody.address.mark() == mark)
    }

    pub fn set_selected(&mut self, selected: Option<Uuid>, cx: &mut Context<Self>) {
        if self.selected != selected {
            self.selected = selected;
            cx.notify();
        }
    }

    fn person(&self, somebody: &Somebody, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mark = somebody.address.mark();
        let id = mark.as_u64_pair().1;
        let is_here = self.selected == Some(mark);
        let name = somebody.called();
        let words = somebody.words(cx);
        let ends = somebody.left();
        let them = somebody.clone();
        let act = match somebody.is_me {
            true => Button::new(("stop", id), "Stop").on_click(move |_, _, cx| {
                cx.stop_propagation();
                them.stop(cx);
            }),
            false => {
                Button::icon_only(("write", id), Icon::Comment, format!("Message {name}")).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    them.write(cx);
                })
            }
        };
        let can_find = somebody.position.is_some();
        let row = div()
            .id(("somebody", id))
            .aria_label(format!("{name}. {words}"))
            .flex()
            .items_center()
            .gap(px(11.))
            .p(px(9.))
            .when(can_find, |this| {
                this.on_click(cx.listener(move |_, _, _, cx| cx.emit(OnSharer::Selected(mark)))).on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                        cx.emit(OnSharer::Asked(mark, event.position));
                    }),
                )
            })
            .child(
                div()
                    .flex_none()
                    .when(somebody.is_old(Timestamp::now()), |this| this.opacity(0.6))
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
            .child(act);
        self.keys.row(row.aria_label(somebody.name.clone()), is_here, cx).into_any_element()
    }
}

impl Render for Sharers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let people = self.people.clone();
        let lines: Vec<AnyElement> = people.iter().map(|somebody| self.person(somebody, cx)).collect();
        smooth("lines").children(lines)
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
            let ends = left(&shared);
            (shared, ends)
        };
        Self { shared: Steady::new(say, cx) }
    }
}

/// The same for as long as Home is not open: a pill at the edge of the screen, whatever program somebody uses.
struct WhileShared {
    /// Which one is there, and what it says.
    shown: Option<(SharedString, SharedString)>,
}

/// Does so for as long as somebody is signed in.
pub(crate) fn say_while_shared(cx: &mut App) {
    keep(cx, |cx| {
        let chats = Chats::of(cx);
        cx.observe(&chats, |this: &mut WhileShared, _, cx| this.look(cx)).detach();
        // The time that is left goes on without anybody doing anything.
        cx.observe_self(WhileShared::look).detach();
        every_minute(cx);
        WhileShared { shown: None }
    });
}

impl WhileShared {
    fn look(&mut self, cx: &mut Context<Self>) {
        let shared = Chats::of(cx).read(cx).shared_by_me();
        let until = last_end(&shared);
        let now = shared.first().map(|sharing| {
            // Whoever closes it means this time, and not the next one.
            let since = until.map_or_else(|| "live".to_owned(), |until| until.to_string());
            let id = format!("sharing-{} {since}", sharing.from.mark());
            (SharedString::from(id), left(&shared))
        });
        if now == self.shown {
            return;
        }
        let before = std::mem::replace(&mut self.shown, now.clone());
        if let Some((id, _)) = before.filter(|(id, _)| now.as_ref().is_none_or(|(now, _)| now != id)) {
            end_live(&id, cx);
        }
        let Some((id, ends)) = now else { return };
        let me = shared[0].from;
        let stop = move |cx: &mut App| {
            let chats = Chats::of(cx);
            shared.iter().for_each(|sharing| chats.read(cx).stop_sharing_location(sharing));
        };
        let says = Says::openly("Sharing your location", ends.clone());
        let live = Live {
            short: ends,
            large_for: Duration::from_secs(5),
            stays: true,
            deeds: vec![Deed { name: "Stop".into(), icon: None, then: Rc::new(stop) }],
            only_without_home: true,
            ..Live::new(id, LiveAbout::Location, Front::Icon(Icon::Place), says, move |cx| show_on_map(Some(me), cx))
        };
        show_live(live, cx);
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
            .hover(|this| this.opacity(0.8))
            .reachable(cx)
            .on_click(move |_, _, cx| show_on_map(Some(me), cx))
            .child(Icon::Named("place").size(px(13.)))
            .children(words);
        let stop = div()
            .id("stop-sharing-everywhere")
            .role(Role::Button)
            .aria_label("Stop sharing location")
            .flex()
            .items_center()
            .h(high(20.))
            .px(px(9.))
            .rounded_full()
            .bg(c.waiting)
            .text_color(c.on_waiting)
            .hover(|this| this.opacity(0.88))
            .reachable(cx)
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
                .h(high(26.))
                .pl(px(10.))
                .pr(px(3.))
                .rounded_full()
                // It may lie on a photo of any color.
                .on_glass(glass(px(99.)).high(0.4))
                .text_caption(&style)
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.text)
                .whitespace_nowrap()
                .child(words)
                .child(stop),
        )
    }
}
