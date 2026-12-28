//! The passkeys of whoever is signed in.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable, SharedString, Subscription, Window,
    component::input::{InputEvent, InputState},
    div, px,
};
use hub_app::{
    Account, Loaded, failure, online, passkeys,
    words::{ago, explain},
};
use hub_client::{
    Error, Session,
    passkey::Authenticator,
    protocol::{clean_name, passkeys::Passkey},
};
use hub_pages_ui::confirm_first;
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Field, Icon, Kind, Notice, StyledText, Sure, Tone, close_dialog, dialog_buttons,
    heading, in_order, open_dialog, row, row_icon, smooth,
};
use uuid::Uuid;

use crate::remember::{self, WayIn};

pub(super) struct Passkeys {
    passkeys: Loaded<Vec<Passkey>>,
    /// The system asks for a new one.
    creates: bool,
    removes: Option<Uuid>,
    trouble: Option<SharedString>,
}

impl Passkeys {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["passkeys"],
            |this: &mut Self| &mut this.passkeys,
            |session| async move { session.passkeys().await },
        );
        Self { passkeys: Loaded::Loading, creates: false, removes: None, trouble: None }
    }

    fn ask_to_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        let this = cx.weak_entity();
        let create = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.create(window, cx));
        };
        confirm_first("create a passkey", create, window, cx);
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keeper) = passkeys::keeper(window).filter(|_| !self.creates) else { return };
        self.creates = true;
        self.trouble = None;
        let session = Account::session(cx);
        let call = {
            let session = session.clone();
            online(cx, async move { session.add_passkey(keeper).await })
        };
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.creates = false;
                match answer {
                    Ok(_) => keep(&session, cx),
                    Err(error) if passkeys::is_cancelled(&error) => {}
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, passkey: Passkey, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let keeper = passkeys::keeper(window);
        let title = format!("Remove the passkey “{}”?", passkey.name);
        let words = "You won't be able to sign in with it. If it's on a phone or a security key, delete it there too.";
        let act = move |cx: &mut App| {
            let (passkey, keeper) = (passkey.clone(), keeper.clone());
            let _ = this.update(cx, |this, cx| this.remove_now(passkey, keeper, cx));
        };
        Sure::lose(title, words, "Remove", act, window, cx);
    }

    fn remove_now(&mut self, passkey: Passkey, keeper: Option<Arc<dyn Authenticator>>, cx: &mut Context<Self>) {
        self.removes = Some(passkey.id);
        self.trouble = None;
        let session = Account::session(cx);
        let was_here = session.passkey_here().as_ref() == Some(&passkey.credential_id);
        let call = {
            let session = session.clone();
            online(cx, async move { session.remove_passkey(&passkey, keeper).await })
        };
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.removes = None;
                match answer {
                    Ok(()) if was_here => {
                        // It takes the password until they choose something else.
                        if remember::way_in(&session) == Some(WayIn::Passkey) {
                            remember::set_way_in(&session, WayIn::Password, cx).detach();
                        } else {
                            keep(&session, cx);
                        }
                    }
                    Ok(()) => {}
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn passkey(&self, passkey: &Passkey, first: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let used = match passkey.used_at {
            Some(moment) => format!("Last used {}", ago(moment)),
            None => "Not used yet".into(),
        };
        let words = format!("Created {}. {used}.", ago(passkey.created_at));
        let (rename, remove) = (passkey.clone(), passkey.clone());
        let id = passkey.id;
        let actions = vec![
            Button::icon_only(SharedString::from(format!("rename-{id}")), Icon::Edit, "Rename")
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |_, _, window, cx| Rename::ask(&rename, window, cx)))
                .into_any_element(),
            Button::new(SharedString::from(format!("remove-{id}")), "Remove")
                .busy(self.removes == Some(id))
                .on_click(cx.listener(move |this, _, window, cx| this.remove(remove.clone(), window, cx)))
                .into_any_element(),
        ];
        let front = row_icon(Icon::Key, cx);
        row(front, passkey.name.clone(), words, actions, first, cx)
    }
}

/// Writes down which passkey is used on this computer.
fn keep(session: &Session, cx: &App) {
    if let Some(way_in) = remember::way_in(session) {
        remember::set_way_in(session, way_in, cx).detach();
    }
}

impl Render for Passkeys {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.passkeys {
            Loaded::Ready(passkeys) if passkeys.is_empty() => Card::new()
                .child(div().text_body(&cx.style()).text_color(cx.style().colors.text_secondary).child("No passkeys"))
                .into_any_element(),
            Loaded::Ready(passkeys) => {
                let rows = passkeys.iter().enumerate();
                let rows: Vec<_> = rows.map(|(at, one)| (one.id, self.passkey(one, at == 0, cx))).collect();
                Card::new().flush().child(in_order("passkeys", px(0.), rows)).into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let create = passkeys::are_possible().then(|| {
            Button::new("create", "Create a passkey")
                .icon(Icon::Add)
                .busy(self.creates)
                .on_click(cx.listener(|this, _, window, cx| this.ask_to_create(window, cx)))
        });
        let words = if passkeys::are_possible() {
            "Sign in with Windows Hello, your phone or a security key instead of your password."
        } else {
            "You can create passkeys in the app for Windows."
        };
        let heading = heading("Passkeys", words, cx).flex_1().min_w_0();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .pt(px(12.))
            .child(div().flex().items_end().gap(px(16.)).child(heading).children(create))
            .child(
                smooth("trouble")
                    .in_gap(px(10.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(list)
    }
}

/// A new name for one of them.
struct Rename {
    id: Uuid,
    name: Entity<InputState>,
    busy: bool,
    trouble: Option<SharedString>,
    _listens: Subscription,
}

impl Rename {
    fn ask(passkey: &Passkey, window: &mut Window, cx: &mut App) {
        let Passkey { id, name, .. } = passkey.clone();
        let rename = move |window: &mut Window, cx: &mut App| {
            let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
            let focus = name.focus_handle(cx);
            let rename = cx.new(|cx| {
                let listens = cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    InputEvent::Change => {
                        this.trouble = None;
                        cx.notify();
                    }
                    _ => {}
                });
                Self { id, name, busy: false, trouble: None, _listens: listens }
            });
            Asked::focused(rename, focus)
        };
        open_dialog("Rename passkey", px(400.), rename, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(name) = clean_name(&self.name.read(cx).value()) else {
            self.trouble = Some("Enter a shorter name.".into());
            return cx.notify();
        };
        self.busy = true;
        let (session, id) = (Account::session(cx), self.id);
        let call = online(cx, async move { session.rename_passkey(id, &name).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer: Result<(), Error> = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(explain(&error)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Rename {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let save = Button::new("save", "Save")
            .primary()
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(Field::new(&self.name, "Name").error(self.trouble.clone()))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
