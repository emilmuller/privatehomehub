//! Sends a copy of a page to another home. People see what is in it before it leaves, and what of it is private.

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, go_to, online};
use hub_client::protocol::{
    add_ons::{SendAddOn, Sendable},
    features::{PrivateKind, PrivateWord},
    homes::HOMES,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, LongField, Notice, Picked, StyledText, Tone, close_dialog, dialog_buttons,
    dialog_content, open_dialog, smooth,
};
use uuid::Uuid;

use crate::parts::{code, libraries, permissions, saves, trouble};

pub fn send(screen: Uuid, name: &str, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Send::new(screen, window, cx));
    open_dialog(format!("Send a copy of “{name}”"), px(540.), make, window, cx);
}

struct Send {
    screen: Uuid,
    ready: Loaded<Sendable>,
    to: Option<Uuid>,
    note: Entity<TextareaState>,
    busy: bool,
    is_sent: bool,
    trouble: Option<SharedString>,
}

impl Send {
    fn new(screen: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Whoever changes the page meanwhile changes what would be sent.
        Loaded::follow(
            cx,
            &["screens", HOMES],
            |this: &mut Self| &mut this.ready,
            move |session| async move { session.sendable_add_on(screen).await },
        );
        let note = cx.new(|cx| TextareaState::new(window, cx));
        Self { screen, ready: Loaded::Loading, to: None, note, busy: false, is_sent: false, trouble: None }
    }

    /// The only one that can take it, if nobody has chosen another.
    fn to(&self, ready: &Sendable) -> Option<Uuid> {
        let mut all = ready.to.iter().filter(|home| home.can_take_it);
        self.to.or_else(|| all.next().filter(|_| all.next().is_none()).map(|home| home.id))
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ready) = self.ready.ready() else { return };
        let Some(home) = self.to(ready).filter(|_| !self.busy) else { return };
        let note = self.note.read(cx).value().trim().to_owned();
        let this = SendAddOn { screen: self.screen, home, note, mark: ready.mark.clone() };
        (self.busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let sent = online(cx, async move { session.send_add_on(&this).await });
        cx.spawn_in(window, async move |this, cx| {
            let sent = sent.await;
            _ = this.update(cx, |this, cx| {
                this.busy = false;
                match sent {
                    Ok(()) => this.is_sent = true,
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn warning(private: &[PrivateWord]) -> Option<Notice> {
        let what = |private: &PrivateWord| match private.is {
            PrivateKind::Name => format!("{}, the name of someone at home", private.word),
            PrivateKind::Address => format!("{}, a part of your address", private.word),
            PrivateKind::Email => format!("{}, an email address", private.word),
            PrivateKind::Phone => format!("{}, a phone number", private.word),
        };
        let list: Vec<String> = private.iter().map(what).collect();
        (!list.is_empty()).then(|| Notice::new(Tone::Caution, "The page has private details").text(list.join("\n")))
    }
}

impl Render for Send {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let ready = match &self.ready {
            Loaded::Ready(ready) => ready.clone(),
            Loaded::Failed(words) => {
                // Some pages cannot be sent, and the hub says why.
                let close = Button::cancel("close").on_click(|_, window, cx| close_dialog(window, cx));
                let why = Notice::new(Tone::Caution, "This page can't be sent").text(words.clone());
                return div().flex().flex_col().gap(px(16.)).child(why).child(dialog_buttons(close, div(), None, cx));
            }
            Loaded::Loading => return div().child(self.ready.show(cx, |_| div().into_any_element())),
        };
        let to = self.to(&ready);
        let name_of = |id: Uuid| ready.to.iter().find(|home| home.id == id).map(|home| home.name.clone());
        if self.is_sent {
            let name = to.and_then(name_of).unwrap_or_default();
            let words =
                format!("{name} can try it and decide whether to add it. If they're offline, they get it later.");
            let close = Button::new("close", "Close").primary().on_click(|_, window, cx| close_dialog(window, cx));
            let sent = Notice::new(Tone::Success, "Sent").text(words);
            return div().flex().flex_col().gap(px(16.)).child(sent).child(dialog_buttons(close, div(), None, cx));
        }
        if ready.to.is_empty() {
            let connect = Button::new("connect", "Connect a home").primary().on_click(|_, window, cx| {
                close_dialog(window, cx);
                go_to("homes", cx);
            });
            let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
            let words = "To send a page, connect your home with another one first.";
            let words = div().text_body(&style).child(words);
            return div().flex().flex_col().gap(px(16.)).child(words).child(dialog_buttons(connect, cancel, None, cx));
        }

        let options = ready.to.iter().map(|home| {
            let option = Picked::from(home.name.clone()).icon(Icon::Named("homes"));
            if home.can_take_it { option } else { option.note("Needs a newer version of the hub") }
        });
        let ids: Vec<Uuid> = ready.to.iter().map(|home| home.id).collect();
        let chosen = to.and_then(|to| ids.iter().position(|id| *id == to));
        let this = cx.weak_entity();
        let choose =
            Choice::new("to", options.collect(), chosen).label("To").placeholder("Choose a home").in_form().on_pick(
                move |index, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        this.to = Some(ids[index]);
                        cx.notify();
                    });
                },
            );
        let about = "They get the page without anything that is saved on it.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_note(&style).child(about))
            .child(choose)
            .child(LongField::new(&self.note, "Message (optional)").height(px(72.)))
            .children(Self::warning(&ready.private))
            .child(permissions(&ready.contents.needs, &style))
            .children(saves(&ready.contents, &style))
            .children(libraries(&ready.contents, &style))
            .child(code(&ready.contents, &style));
        let can_take_it = to.is_some_and(|to| ready.to.iter().any(|home| home.id == to && home.can_take_it));
        let missing = match (to, can_take_it) {
            (None, _) => Some("Choose a home"),
            (_, false) => Some("This home needs a newer version of the hub"),
            _ => None,
        };
        let go = Button::new("send", "Send")
            .primary()
            .needs(missing)
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.go(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble(self.trouble.clone())))
            .child(dialog_buttons(go, cancel, None, cx))
    }
}
