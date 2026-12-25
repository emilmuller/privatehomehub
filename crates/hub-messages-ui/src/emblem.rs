//! Choosing what stands for a group: a photo, an emoji, or nothing but the people in it.

use bytes::Bytes;
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, Pixels, SharedString, Subscription, Window, div, px};
use hub_client::messenger::Emblem;
use hub_files_ui::choose_photo;
use hub_ui::{Avatar, Button, Changeable, EmojiPicker, Face, GROUP, Icon, Kind, PickedEmoji, flyout};
use uuid::Uuid;

use crate::{
    chats::Chats,
    faces::{emblem, several},
};

const SIZE: Pixels = px(92.);

/// What a group shows, while somebody decides.
#[derive(Clone)]
enum Shown {
    Members,
    Emoji(SharedString),
    /// The photo that this chat has.
    Kept(Uuid),
    /// Another one, as a JPEG, that only this device has yet.
    New(Bytes, Face),
}

/// Observe it to draw it again.
pub struct EmblemChoice {
    shown: Shown,
    is_changed: bool,
    /// While somebody looks for an emoji.
    picker: Option<(Entity<EmojiPicker>, Subscription)>,
}

impl EmblemChoice {
    /// For a new group.
    pub fn emoji(emoji: &'static str) -> Self {
        Self { shown: Shown::Emoji(emoji.into()), is_changed: true, picker: None }
    }

    /// For a group that has one.
    pub fn of(chat: Uuid, emblem: &Emblem) -> Self {
        let shown = match emblem {
            Emblem::Members => Shown::Members,
            Emblem::Emoji(emoji) => Shown::Emoji(emoji.clone().into()),
            Emblem::Photo(_) => Shown::Kept(chat),
        };
        Self { shown, is_changed: false, picker: None }
    }

    /// The emoji that was chosen, or an empty text.
    pub fn as_emoji(&self) -> &str {
        if let Shown::Emoji(emoji) = &self.shown { emoji } else { "" }
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.shown = shown;
        self.is_changed = true;
        self.picker = None;
        cx.notify();
    }

    fn offer_emoji(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = is_open.then(|| {
            let picker = cx.new(|cx| EmojiPicker::new(window, cx));
            let picked = cx.subscribe(&picker, |this, _, PickedEmoji(emoji), cx| {
                this.show(Shown::Emoji((*emoji).into()), cx);
            });
            (picker, picked)
        });
        cx.notify();
    }

    fn draw_shown(&self, title: &str, people: &[(String, Option<Uuid>)], size: Pixels, cx: &App) -> AnyElement {
        let photo = || Avatar::new(title.to_owned()).size(size).round(GROUP);
        match &self.shown {
            Shown::Members => several(people, title, size, cx),
            Shown::Emoji(emoji) => emblem(emoji, title, size),
            Shown::Kept(chat) => photo().of(*chat).into_any_element(),
            Shown::New(_, face) => photo().showing(face.clone()).into_any_element(),
        }
    }
}

/// Has a chat show what was chosen, if that is something else than before.
pub fn save_emblem(choice: &Entity<EmblemChoice>, chat: Uuid, chats: &Entity<Chats>, cx: &mut App) {
    let choice = choice.read(cx);
    if !choice.is_changed {
        return;
    }
    let shown = choice.shown.clone();
    chats.update(cx, |chats, cx| match shown {
        Shown::Members => chats.show_emblem(chat, Emblem::Members, cx),
        Shown::Emoji(emoji) => chats.show_emblem(chat, Emblem::Emoji(emoji.into()), cx),
        Shown::New(jpeg, face) => chats.show_photo(chat, jpeg, face, cx),
        Shown::Kept(_) => {}
    });
}

/// What a group called `title` shows, next to its `name` and with the ways to change it. `people` are the others in it.
pub fn choose_emblem(
    choice: &Entity<EmblemChoice>,
    title: &str,
    people: Vec<(String, Option<Uuid>)>,
    name: impl IntoElement,
    cx: &mut App,
) -> AnyElement {
    let now = choice.read(cx);
    let title: SharedString = title.to_owned().into();
    let shown = now.draw_shown(&title, &people, SIZE, cx);
    let is_circle = matches!(now.shown, Shown::Members);
    let picker = now.picker.as_ref().map(|(picker, _)| picker.clone());
    let is_open = picker.is_some();
    let ask = {
        let choice = choice.clone();
        move |window: &mut Window, cx: &mut App| {
            let (before, chosen) = (choice.clone(), choice.clone());
            let (title, people) = (title.clone(), people.clone());
            let now = move |size: Pixels, cx: &App| before.read(cx).draw_shown(&title, &people, size, cx);
            let take = move |jpeg: Vec<u8>, cx: &mut App| match Face::new(&jpeg) {
                Ok(face) => chosen.update(cx, |choice, cx| choice.show(Shown::New(jpeg.into(), face), cx)),
                Err(error) => tracing::warn!(%error, "a photo that was just made cannot be read"),
            };
            choose_photo("Group picture", GROUP, now, take, window, cx);
        }
    };
    let tile = {
        let ask = ask.clone();
        let tile = Changeable::around("emblem", "Choose photo", shown, SIZE, move |_, window, cx| ask(window, cx));
        if is_circle { tile } else { tile.round(GROUP) }
    };
    let photo = Button::new("photo", "Choose photo").icon(Icon::Photos).on_click(move |_, window, cx| ask(window, cx));
    let emoji = {
        let choice = choice.clone();
        flyout(
            "emoji",
            Button::new("emoji-button", "Emoji").icon(Icon::Smile),
            Anchor::TopLeft,
            move |_, _| div().children(picker.clone()),
            cx,
        )
        .open(is_open)
        .on_open_change(move |is_open: &bool, window, cx| {
            choice.update(cx, |choice, cx| choice.offer_emoji(*is_open, window, cx));
        })
    };
    let remove = (!is_circle).then(|| {
        let choice = choice.clone();
        Button::new("remove", "Remove")
            .kind(Kind::Subtle)
            .on_click(move |_, _, cx| choice.update(cx, |choice, cx| choice.show(Shown::Members, cx)))
    });
    let ways = div().flex().flex_wrap().gap(px(8.)).child(photo).child(emoji).children(remove);
    let beside = div().flex_1().min_w_0().flex().flex_col().gap(px(10.)).child(name).child(ways);
    div().flex().items_center().gap(px(18.)).child(tile).child(beside).into_any_element()
}
