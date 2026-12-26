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
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, row, smooth};
use uuid::Uuid;

use super::first_name;
use crate::pages::security::device_row;

const GAP: gpui_kit::Pixels = px(10.);

/// Whether this is a child's account that the one who uses this app manages.
pub fn manages(person: &PersonSummary, people: &[PersonSummary], cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let is_child = person.account.as_ref().is_some_and(|account| account.role == Role::Child);
    // Without anybody else, the administrators do.
    let has_carer = people.iter().any(|other| other.account.is_some() && person.carers.contains(&other.person.id));
    is_child && (person.carers.contains(&me.person.id) || !has_carer && me.role.is_in_charge())
}

#[derive(Clone, Copy, PartialEq)]
enum Asks {
    NewPassword,
    HandOver,
}

pub struct Child {
    person: Uuid,
    name: SharedString,
    devices: Loaded<Vec<Device>>,
    /// Being signed out.
    leaving: Option<Uuid>,
    asks: Option<Asks>,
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
            asks: None,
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

    fn new_link(&mut self, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell(async move { session.password_link(person).await }, |this, link| this.link = Some(link), cx);
    }

    fn hand_over(&mut self, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell(async move { session.hand_over(person).await }, |this, ()| this.asks = None, cx);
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

    fn ask(&mut self, asks: Option<Asks>, cx: &mut Context<Self>) {
        (self.asks, self.link, self.trouble) = (asks, None, None);
        cx.notify();
    }

    fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let name = &self.name;
        let front = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary);
        let password = Button::new("password", "Reset password")
            .on_click(cx.listener(|this, _, _, cx| this.ask(Some(Asks::NewPassword), cx)));
        let homes = Button::new("homes", "Other homes").on_click(|_, _, cx| go_to(OTHER_HOMES.id, cx));
        let over =
            Button::new("over", "Hand over").on_click(cx.listener(|this, _, _, cx| this.ask(Some(Asks::HandOver), cx)));
        let mut rows = vec![
            row(
                front(Icon::Lock),
                "Password",
                format!("If {name} forgets it, create a link to choose a new one."),
                vec![password.into_any_element()],
                true,
                cx,
            ),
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
                let id = device.id;
                let button = Button::new(SharedString::from(id.to_string()), "Sign out")
                    .kind(Kind::Danger)
                    .busy(self.leaving == Some(id))
                    .on_click(cx.listener(move |this, _, _, cx| this.sign_out(id, cx)));
                device_row(device, vec![button.into_any_element()], false, cx)
            })),
            waiting => rows.push(div().px(px(16.)).py(px(9.)).child(waiting.show(cx, |_| div().into_any_element()))),
        }
        rows.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// Takes the place of the rows until it is answered.
    fn question(&self, asks: Asks, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let name = &self.name;
        let (title, words, yes) = match (asks, &self.link) {
            (Asks::NewPassword, None) => (
                format!("Reset the password of {name}?"),
                format!(
                    "You get a link to choose a new password with. Whoever uses it can sign in as {name}, and every \
                     device that's signed in now is signed out. {name} gets a notification that you created it."
                ),
                Button::new("yes", "Create link").on_click(cx.listener(|this, _, _, cx| this.new_link(cx))),
            ),
            (Asks::NewPassword, Some(link)) => {
                let copied = link.link.clone();
                (
                    "Your link is ready".to_owned(),
                    format!(
                        "Paste it into the app on {name}'s device, and choose the new password together. It works \
                         once and expires in 24 hours."
                    ),
                    Button::new("yes", "Copy link").icon(Icon::Copy).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copied.clone()));
                    }),
                )
            }
            (Asks::HandOver, _) => (
                format!("Hand the account over to {name}?"),
                format!(
                    "After that, only {name} can edit the profile and decide who can contact them. Nobody can reset \
                     the password from here any more. You can't undo this."
                ),
                Button::new("yes", "Hand over").on_click(cx.listener(|this, _, _, cx| this.hand_over(cx))),
            ),
        };
        let close = if self.link.is_some() { "Done" } else { "Cancel" };
        Card::new()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().text_strong(&style).child(title))
                    .child(div().text_body(&style).child(words))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(yes.primary().busy(self.busy))
                            .child(Button::new("no", close).on_click(cx.listener(|this, _, _, cx| this.ask(None, cx)))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Child {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.asks {
            Some(asks) => self.question(asks, cx),
            None => Card::new().flush().children(self.rows(cx)).into_any_element(),
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(smooth("child").child(content))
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
