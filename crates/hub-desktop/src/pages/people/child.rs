//! What parents can do for a child with an account: help with a lost password, sign out a lost tablet, and one day hand
//! the account over.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Task, Window, div, px};
use hub_app::{Account, Loaded, failure, go_to, online};
use hub_client::{
    Error,
    protocol::{Device, InviteCreated, PersonSummary, Role},
};
use hub_homes_ui::OTHER_HOMES;
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, Sure, Tone, row, smooth};
use uuid::Uuid;

use super::first_name;
use crate::pages::security::{ask_to_sign_out, device_row};

const GAP: gpui_kit::Pixels = px(10.);

/// Whether this is a child's account that the one who uses this app manages.
pub fn manages(person: &PersonSummary, people: &[PersonSummary], cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let is_child = person.account.as_ref().is_some_and(|account| account.role == Role::Child);
    // Without anybody else, the administrators do.
    let has_carer = people.iter().any(|other| other.account.is_some() && person.carers.contains(&other.person.id));
    is_child && (person.carers.contains(&me.person.id) || !has_carer && me.role.is_in_charge())
}

pub struct Child {
    person: Uuid,
    name: SharedString,
    devices: Loaded<Vec<Device>>,
    /// Being signed out.
    leaving: Option<Uuid>,
    /// To choose a new password with. The hub shows it only once.
    link: Option<InviteCreated>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Child {
    pub fn new(person: Uuid, name: &str, cx: &mut Context<Self>) -> Self {
        let get = move |session: hub_client::Session| async move { session.devices_of(person).await };
        Loaded::follow(cx, &["devices", "accounts"], |this: &mut Self| &mut this.devices, get);
        Self {
            person,
            name: first_name(name).to_owned().into(),
            devices: Loaded::Loading,
            leaving: None,
            link: None,
            busy: false,
            trouble: None,
        }
    }

    fn sign_out(&mut self, device: Uuid, cx: &mut Context<Self>) {
        self.leaving = Some(device);
        let (session, person) = (Account::session(cx), self.person);
        let call = async move { session.sign_out_device_of(person, device).await };
        self.tell(call, |this, ()| this.leaving = None, cx);
    }

    fn ask_new_link(&self, window: &mut Window, cx: &mut Context<Self>) {
        let name = &self.name;
        let words = format!(
            "You get a link to choose a new password with. Whoever uses it can sign in as {name}, and every device that's \
             signed in now is signed out. {name} gets a notification that you created it."
        );
        let then = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            let (session, person) = (Account::session(cx), this.person);
            this.tell(async move { session.password_link(person).await }, |this, link| this.link = Some(link), cx);
        };
        let then = Sure::then(then, window, cx);
        Sure::ask(format!("Reset the password of {name}?"), words, "Create link", "Cancel", then, window, cx);
    }

    fn ask_hand_over(&self, window: &mut Window, cx: &mut Context<Self>) {
        let name = &self.name;
        let words = format!(
            "After that, only {name} can edit the profile and decide who can contact them. Nobody can reset the password \
             from here any more. You can't undo this."
        );
        let then = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            let (session, person) = (Account::session(cx), this.person);
            this.tell(async move { session.hand_over(person).await }, |_, ()| {}, cx);
        };
        let then = Sure::then(then, window, cx);
        Sure::lose(format!("Hand the account over to {name}?"), words, "Hand over", then, window, cx);
    }

    fn tell<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        then: impl FnOnce(&mut Self, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let call: Task<_> = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                (this.busy, this.leaving) = (false, None);
                match answer {
                    Ok(answer) => then(this, answer),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let name = &self.name;
        let front = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary);
        let password = match &self.link {
            None => {
                let reset = Button::new("password", "Reset password")
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.ask_new_link(window, cx)));
                let words = format!("If {name} forgets it, create a link to choose a new one.");
                row(front(Icon::Lock), "Password", words, vec![reset.into_any_element()], true, cx)
            }
            Some(link) => {
                let link = link.link.clone();
                let copy = Button::new("copy", "Copy link").primary().icon(Icon::Copy).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(link.clone()));
                });
                let done = Button::new("done", "Done").on_click(cx.listener(|this, _, _, cx| {
                    this.link = None;
                    cx.notify();
                }));
                let words = format!(
                    "Paste it into the app on {name}'s device, and choose the new password together. It works once and \
                     expires in 24 hours."
                );
                let buttons = vec![done.into_any_element(), copy.into_any_element()];
                row(front(Icon::Link), "Your link is ready", words, buttons, true, cx)
            }
        };
        let homes = Button::new("homes", "Other homes").on_click(|_, _, cx| go_to(OTHER_HOMES.id, cx));
        let over = Button::new("over", "Hand over")
            .on_click(cx.listener(|this, _, window, cx| this.ask_hand_over(window, cx)));
        let mut rows = vec![
            password,
            row(
                front(Icon::Named("homes")),
                "Contacts in other homes",
                format!("People in other homes can only contact {name} if you allow it there."),
                vec![homes.into_any_element()],
                false,
                cx,
            ),
            row(
                front(Icon::Person),
                "Ownership",
                format!("When {name} is old enough, hand over the account so that only {name} manages it."),
                vec![over.into_any_element()],
                false,
                cx,
            ),
        ];
        match &self.devices {
            Loaded::Ready(devices) => rows.extend(devices.iter().map(|device| {
                let (id, name) = (device.id, device.name.clone());
                let button = Button::new(SharedString::from(id.to_string()), "Sign out")
                    .kind(Kind::Danger)
                    .busy(self.leaving == Some(id))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| this.sign_out(id, cx);
                        ask_to_sign_out(&name, Sure::then(then, window, cx), window, cx);
                    }));
                device_row(device, vec![button.into_any_element()], false, cx)
            })),
            waiting => rows.push(div().px(px(16.)).py(px(9.)).child(waiting.show(cx, |_| div().into_any_element()))),
        }
        rows.into_iter().map(IntoElement::into_any_element).collect()
    }
}

impl Render for Child {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = Card::new().flush().children(self.rows(cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(smooth("child").child(rows))
            .child(smooth("trouble").in_gap(GAP).children(trouble))
    }
}

/// The part of a person's page for it, made when it is needed.
pub fn part(
    slot: &mut Option<Entity<Child>>,
    person: &PersonSummary,
    people: &[PersonSummary],
    cx: &mut App,
) -> Option<Entity<Child>> {
    if !manages(person, people, cx) {
        *slot = None;
        return None;
    }
    let (id, name) = (person.person.id, person.person.name.clone());
    Some(slot.get_or_insert_with(|| cx.new(|cx| Child::new(id, &name, cx))).clone())
}
