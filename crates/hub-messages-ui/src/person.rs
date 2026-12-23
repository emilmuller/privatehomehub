//! Where one person is, for everything in the app that is about them.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_client::messenger::Sharing;
use hub_map_ui::{MapEvent, MapView, Pieces};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, flyout};
use uuid::Uuid;

use crate::{
    chats::Chats,
    how_long::{Done, HowLong, To},
    page::{account_of, direct},
    rows::first_name,
    whereabouts::{Somebody, show_on_map},
};

/// Where somebody is, in as few words as possible, if they share it with whoever is signed in.
pub fn where_is(person: Uuid, cx: &mut App) -> Option<SharedString> {
    let chats = Chats::of(cx);
    let all = Somebody::all(chats.read(cx));
    let somebody = all.into_iter().find(|somebody| somebody.person == Some(person))?;
    let words = somebody.words(cx);
    Some(words.split([',', '·']).next().unwrap_or(&words).trim().to_owned().into())
}

/// Draws a view again when [`where_is`] may say something else.
pub fn follow_where_people_are<V: 'static>(cx: &mut Context<V>) {
    let (chats, pieces) = (Chats::of(cx), Pieces::of(cx));
    cx.observe(&chats, |_, _, cx| cx.notify()).detach();
    cx.observe(&pieces, |_, _, cx| cx.notify()).detach();
}

/// A small map with somebody on it, and what the place is called. Draws nothing while they do not share it.
pub struct WhereIs {
    person: Uuid,
    chats: Entity<Chats>,
    map: Entity<MapView>,
    somebody: Option<Somebody>,
    _changes: [Subscription; 3],
}

impl WhereIs {
    pub fn new(person: Uuid, cx: &mut Context<Self>) -> Self {
        let (chats, pieces) = (Chats::of(cx), Pieces::of(cx));
        let map = cx.new(|cx| MapView::new(cx).still().rounded(px(16.)));
        let changes = [
            cx.observe(&chats, |this, _, cx| this.arrange(cx)),
            cx.observe(&pieces, |_, _, cx| cx.notify()),
            cx.subscribe(&map, |this, _, event, cx| {
                if matches!(event, MapEvent::Opened) {
                    show_on_map(this.somebody.as_ref().map(|somebody| somebody.account), cx);
                }
            }),
        ];
        let mut this = Self { person, chats, map, somebody: None, _changes: changes };
        this.arrange(cx);
        this
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let all = Somebody::all(self.chats.read(cx));
        self.somebody = all.into_iter().find(|somebody| somebody.person == Some(self.person));
        let marker = self.somebody.as_ref().and_then(Somebody::marker);
        self.map.update(cx, |map, cx| map.set_markers(marker.into_iter().collect(), cx));
        cx.notify();
    }
}

impl Render for WhereIs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(somebody) = self.somebody.clone() else { return div() };
        let style = cx.style();
        let title = match somebody.is_me {
            true => "Where you are".to_owned(),
            false => format!("Where {} is", first_name(&somebody.name)),
        };
        let words = somebody.words(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(div().flex_none().text_strong(&style).child(title))
                    .child(div().min_w_0().truncate().text_caption(&style).child(words)),
            )
            .when(somebody.position.is_some(), |this| this.child(div().w_full().h(px(190.)).child(self.map.clone())))
    }
}

/// Lets whoever is signed in share where they are with one person, and stop it again.
pub struct ShareWith {
    person: Uuid,
    chats: Entity<Chats>,
    asks: Option<Entity<HowLong>>,
    _changes: Subscription,
}

impl ShareWith {
    pub fn new(person: Uuid, cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        let changes = cx.observe(&chats, |_, _, cx| cx.notify());
        Self { person, chats, asks: None, _changes: changes }
    }

    fn ask(&mut self, account: Uuid, is_open: bool, cx: &mut Context<Self>) {
        let chats = self.chats.clone();
        let contact = chats.read(cx).view().contacts.iter().find(|contact| contact.account == account);
        let name = contact.map(|contact| first_name(&contact.name).to_owned()).unwrap_or_default().into();
        self.asks = is_open.then(|| {
            let asks = cx.new(|cx| HowLong::new(To::One { account, name }, None, chats, cx));
            cx.subscribe(&asks, |this, _, Done, cx| {
                this.asks = None;
                cx.notify();
            })
            .detach();
            asks
        });
        cx.notify();
    }
}

impl Render for ShareWith {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account_of(self.person, cx) else { return div() };
        let chats = self.chats.read(cx);
        let chat = direct(chats, account);
        let shared: Vec<Sharing> =
            chats.shared_by_me().into_iter().filter(|sharing| Some(sharing.chat) == chat).collect();
        if !shared.is_empty() {
            let stop = Button::new("stop-sharing", "Stop sharing where you are").icon(Icon::Close);
            return div().child(stop.on_click(cx.listener(move |this, _, _, cx| {
                shared.iter().for_each(|sharing| this.chats.read(cx).stop_sharing_location(sharing));
            })));
        }
        let asks = self.asks.clone();
        let button = Button::new("share-where", "Share where you are").icon(Icon::Named("place"));
        div().child(
            flyout("share-where-flyout", button, Anchor::TopLeft, move |_, _| div().children(asks.clone()), cx)
                .open(self.asks.is_some())
                .on_open_change(cx.listener(move |this, is_open: &bool, _, cx| this.ask(account, *is_open, cx))),
        )
    }
}
