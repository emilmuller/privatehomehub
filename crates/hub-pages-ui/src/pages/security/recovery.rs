//! How somebody gets back in when they have lost their password or their devices: a code that they keep, and people who can
//! give them one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, ElementId, Entity, SharedString, WeakEntity, Window, div, px};
use hub_app::{
    Account, AskHub, Loaded, failure,
    words::{ago, explain, until},
};
use hub_client::{
    Error, Session,
    protocol::{
        PersonSummary, Role,
        recovery::{CONTACT_DAYS, RECOVERY, Recovery, RecoveryContact, RecoveryFrom, RecoveryRequest},
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Choice, FormGroup, Icon, LEAST_FACE, Notice, Picked, StyledText, Sure, Tone,
    close_dialog, dialog_buttons, in_order, open_dialog, row, row_icon, section_with, smooth,
};
use uuid::Uuid;

use crate::{
    confirm::{Without, confirm_first, confirm_or},
    recovery_code::{show_code_for, show_own_code},
};

/// Whether this device can change any of it. What is done on a computer that others use too should not outlast it.
const CAN_CHANGE: bool = !cfg!(target_family = "wasm");

pub(super) struct Recoveries {
    known: Loaded<Known>,
    /// Makes a code, which takes a moment.
    busy: bool,
    trouble: Option<SharedString>,
}

#[derive(Clone, PartialEq)]
struct Known {
    recovery: Recovery,
    people: Vec<PersonSummary>,
}

impl Known {
    async fn load(session: Session) -> Result<Self, Error> {
        let (recovery, people) = tokio::try_join!(session.recovery(), session.people())?;
        Ok(Self { recovery, people })
    }

    fn name(&self, person: Uuid) -> SharedString {
        let known = self.people.iter().find(|other| other.person.id == person);
        known.map_or("Someone".into(), |known| known.person.name.clone().into())
    }

    /// Whoever can be chosen and is not yet. A child cannot.
    fn others(&self, cx: &App) -> Vec<Other> {
        let me = cx.global::<Account>().me.person.id;
        let others = self.people.iter().filter(|other| {
            other.person.id != me && self.recovery.contacts.iter().all(|contact| contact.person != other.person.id)
        });
        let can = others.filter_map(|other| {
            let role = other.account.as_ref()?.role;
            (role != Role::Child).then(|| Other {
                person: other.person.id,
                name: other.person.name.clone().into(),
                is_owner: role == Role::Owner,
            })
        });
        can.collect()
    }
}

#[derive(Clone)]
struct Other {
    person: Uuid,
    name: SharedString,
    is_owner: bool,
}

/// Their picture, in line with the icons of the other rows.
fn face(person: Uuid, name: &SharedString) -> Div {
    let picture = Avatar::new(name.clone()).of(person).size(LEAST_FACE);
    div().w(px(24.)).flex_none().flex().justify_center().child(div().flex_none().child(picture))
}

fn days(days: u16) -> String {
    if days == 1 { "1 day".into() } else { format!("{days} days") }
}

impl Recoveries {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &[RECOVERY, "accounts"], |this: &mut Self| &mut this.known, Known::load);
        Self { known: Loaded::Loading, busy: false, trouble: None }
    }

    /// Whether there is a code that somebody else may have.
    pub(super) fn is_urgent(&self) -> bool {
        self.known.ready().is_some_and(|known| !known.recovery.requests.is_empty())
    }

    fn tell(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.ask(call, |this, answer, cx| {
            this.trouble = answer.err().map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Makes something, and then goes on with it in this window.
    fn make<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        show: impl FnOnce(T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        cx.ask_in(window, call, |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(made) => show(made, window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = async move { session.new_recovery_code().await };
        self.make(call, |code, window, cx| show_own_code(code, window, cx), window, cx);
    }

    fn ask_to_create(&mut self, replaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        let create = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let go_on = |this: WeakEntity<Self>| {
                move |window: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.create(window, cx));
                }
            };
            let without = Without {
                title: "The code works after 24 hours",
                text: "Until then, you're notified on all your devices and can deny it, in case someone else is using \
                       this one.",
                button: "Create code",
                act: Box::new(go_on(cx.weak_entity())),
            };
            this.trouble = None;
            confirm_or("create a recovery code", go_on(cx.weak_entity()), Some(without), window, cx);
        };
        if !replaces {
            return create(self, window, cx);
        }
        let then = Sure::then(create, window, cx);
        let words = "Your current code stops working as soon as you have the new one.";
        Sure::ask("Create a new recovery code?", words, "Create code", "Cancel", then, window, cx);
    }

    /// The code that they keep.
    fn code(&self, known: &Known, cx: &mut Context<Self>) -> AnyElement {
        let made_at = known.recovery.code;
        let words = match made_at {
            Some(at) => format!("Created {}. You can use it once instead of your password.", ago(at)),
            None => "Opens your account if you forget your password. Keep it on paper.".into(),
        };
        let has_one = made_at.is_some();
        let create = CAN_CHANGE.then(|| {
            Button::new("create-code", if has_one { "Create new code" } else { "Create code" })
                .busy(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| this.ask_to_create(has_one, window, cx)))
                .into_any_element()
        });
        row(row_icon(Icon::Key, cx), "Recovery code", words, create.into_iter().collect(), true, cx).into_any_element()
    }

    /// A code that somebody else may have.
    fn request(&self, known: &Known, request: &RecoveryRequest, cx: &mut Context<Self>) -> AnyElement {
        let title = match &request.from {
            RecoveryFrom::Contact { person } => {
                format!("{} created a recovery code for your account", known.name(*person))
            }
            RecoveryFrom::Device { name } => format!("A recovery code was created on “{name}”"),
            RecoveryFrom::Hub => "A recovery code was created on the hub's computer".into(),
            RecoveryFrom::Unknown => "Someone created a recovery code for your account".into(),
        };
        let words = match request.opens_at {
            Some(at) => {
                format!("It works from {}, and then opens your account. If you don't need it, deny it.", until(at))
            }
            None => "It works now and opens your account. If you don't need it, deny it.".into(),
        };
        let id = request.id;
        let deny = Button::new(SharedString::from(format!("deny-{id}")), "Deny").primary().on_click(cx.listener(
            move |this, _, _, cx| {
                let session = Account::session(cx);
                this.tell(async move { session.deny_recovery(id).await }, cx);
            },
        ));
        row(row_icon(Icon::Warning, cx), title, words, vec![deny.into_any_element()], false, cx).into_any_element()
    }

    fn remove(&self, person: Uuid, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            let _ =
                this.update(cx, |this, cx| this.tell(async move { session.remove_recovery_contact(person).await }, cx));
        };
        let title = format!("Remove {name} as a recovery contact?");
        Sure::lose(title, "They won't be able to help you sign in anymore.", "Remove", act, window, cx);
    }

    /// Somebody whom I trust.
    fn contact(&self, known: &Known, contact: &RecoveryContact, cx: &mut Context<Self>) -> AnyElement {
        let (person, name) = (contact.person, known.name(contact.person));
        let words = format!("Can create a recovery code for you, which works after {}.", days(contact.days));
        let removes = name.clone();
        let remove = CAN_CHANGE.then(|| {
            Button::new(SharedString::from(format!("remove-{person}")), "Remove")
                .on_click(cx.listener(move |this, _, window, cx| this.remove(person, &removes, window, cx)))
                .into_any_element()
        });
        let front = face(person, &name);
        row(front, name, words, remove.into_iter().collect(), false, cx).into_any_element()
    }

    fn ask_to_give(&self, whom: &RecoveryContact, name: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let words = format!(
            "Only do this if {name} asks you in person or on a call. The code works after {}. {name} is notified and can \
             deny it until then.",
            days(whom.days)
        );
        let title = format!("Create a recovery code for {name}?");
        let (whom, name) = (whom.clone(), name.clone());
        let then = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let (session, whom, name) = (Account::session(cx), whom.clone(), name.clone());
            let call = async move { session.give_recovery_code(&whom).await };
            let show = move |code: hub_client::NewCode, window: &mut Window, cx: &mut Context<Self>| {
                let from = code.opens_at.map_or_else(|| "now".into(), |at| format!("from {}", until(at)));
                let words = format!(
                    "Give it to {name} in person or on a call. It works {from}, under “Forgot your password?”. You can't \
                     view it again after you close this."
                );
                show_code_for(&name, code, words, window, cx);
            };
            this.make(call, show, window, cx);
        };
        Sure::ask(title, words, "Create code", "Cancel", Sure::then(then, window, cx), window, cx);
    }

    /// Somebody who trusts me.
    fn chosen_by(&self, known: &Known, by: &RecoveryContact, cx: &mut Context<Self>) -> AnyElement {
        let (person, name) = (by.person, known.name(by.person));
        let (whom, asks) = (by.clone(), name.clone());
        let give = Button::new(SharedString::from(format!("give-{person}")), "Create code")
            .busy(self.busy)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_to_give(&whom, &asks, window, cx)));
        let (words, actions) = match &by.given {
            None => {
                let words = "You're their recovery contact. If they can't sign in, create a code for them.".into();
                (words, vec![give.into_any_element()])
            }
            Some(given) => {
                let words = match given.opens_at {
                    Some(at) => format!("The code you created works from {}.", until(at)),
                    None => "The code you created works now.".into(),
                };
                let id = given.id;
                let cancel = Button::new(SharedString::from(format!("cancel-{person}")), "Cancel code").on_click(
                    cx.listener(move |this, _, _, cx| {
                        let session = Account::session(cx);
                        this.tell(async move { session.deny_recovery(id).await }, cx);
                    }),
                );
                (words, vec![cancel.into_any_element()])
            }
        };
        let front = face(person, &name);
        row(front, name, words, if CAN_CHANGE { actions } else { vec![] }, false, cx).into_any_element()
    }

    fn add(others: Vec<Other>) -> Button {
        Button::new("add-recovery-contact", "Add contact").icon(Icon::Add).on_click(move |_, window, cx| {
            let others = others.clone();
            let open = move |window: &mut Window, cx: &mut App| {
                open_dialog("Add recovery contact", px(440.), move |_, cx| cx.new(|_| Add::new(others)), window, cx);
            };
            confirm_first("add a recovery contact", open, window, cx);
        })
    }
}

impl Render for Recoveries {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let known = self.known.ready().cloned();
        let list = match &known {
            Some(known) => {
                let Recovery { requests, contacts, chosen_by, .. } = &known.recovery;
                // What somebody has to decide in time comes first.
                let key = |what: &'static str, id: Uuid| ElementId::from((what, id.as_u64_pair().1));
                let mut rows: Vec<_> =
                    requests.iter().map(|one| (key("request", one.id), self.request(known, one, cx))).collect();
                rows.push(("code".into(), self.code(known, cx)));
                rows.extend(contacts.iter().map(|one| (key("contact", one.person), self.contact(known, one, cx))));
                rows.extend(chosen_by.iter().map(|by| (key("chosen-by", by.person), self.chosen_by(known, by, cx))));
                Card::new().flush().child(in_order("recovery", px(0.), rows)).into_any_element()
            }
            None => self.known.show(cx, |_| div().into_any_element()),
        };
        // The parents of a child help it.
        let can_choose = CAN_CHANGE && cx.global::<Account>().me.role != Role::Child;
        let others = known.map(|known| known.others(cx)).filter(|others| can_choose && !others.is_empty());
        let add = others.map(Self::add);
        let words = if can_choose {
            "Sign in even if you forget your password or lose your devices, with a code you keep or one from someone you \
             trust."
        } else {
            "Sign in even if you forget your password or lose your devices."
        };
        section_with("Account recovery", words, add, cx)
            .child(
                smooth("trouble")
                    .in_gap(px(10.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(list)
    }
}

/// Chooses somebody.
struct Add {
    others: Vec<Other>,
    person: usize,
    days: usize,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Add {
    fn new(others: Vec<Other>) -> Self {
        // The owner can get around the wait, so somebody else is the better choice.
        let person = others.iter().position(|other| !other.is_owner).unwrap_or_default();
        Self { others, person, days: 0, busy: false, trouble: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(other) = self.others.get(self.person) else { return };
        (self.busy, self.trouble) = (true, None);
        let (session, person, days) = (Account::session(cx), other.person, CONTACT_DAYS[self.days]);
        let call = async move { session.choose_recovery_contact(person, days).await };
        cx.ask_in(window, call, |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(()) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(explain(&error)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }
}

impl Render for Add {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let this: Entity<Self> = cx.entity();
        let pick = |set: fn(&mut Self, usize)| {
            let this = this.clone();
            move |index: usize, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    set(this, index);
                    cx.notify();
                });
            }
        };
        let people = self.others.iter().map(|other| Picked::from(other.name.clone()).person(other.person)).collect();
        let waits = CONTACT_DAYS.map(|count| Picked::from(days(count))).to_vec();
        let words = "If you can't sign in, ask them for a recovery code. It works after the waiting time. Until then, \
                     you're notified on all your devices and can deny it. They can't see your private data.";
        let owner = self.others.get(self.person).filter(|other| other.is_owner).map(|other| {
            let title = format!("{} runs your hub", other.name);
            Notice::new(Tone::Caution, title).text(
                "Someone with full access to the hub's computer can get around the waiting time. With what you give \
                 them as a contact, they could open your private data. If you can, choose someone else.",
            )
        });
        let add = Button::new("add", "Add")
            .primary()
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(
                        Choice::new("person", people, Some(self.person))
                            .label("Contact")
                            .on_pick(pick(|this, index| this.person = index)),
                    )
                    .child(
                        Choice::new("days", waits, Some(self.days))
                            .label("Waiting time")
                            .on_pick(pick(|this, index| this.days = index)),
                    )
                    .note("The waiting time only counts while the hub is on."),
            )
            .child(div().text_note(&style).child(words))
            .child(smooth("owner").in_gap(px(16.)).children(owner))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(dialog_buttons(add, cancel, None, cx))
    }
}
