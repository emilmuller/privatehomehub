//! Whom somebody trusts with a copy of their things in an emergency, and who trusts them.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, Entity, SharedString, WeakEntity, Window, div, px};
use hub_app::{
    Account, AskHub, Loaded, failure,
    words::{day, explain},
};
use hub_client::{
    Error, Session,
    protocol::{
        PersonSummary, Role,
        emergency::{EMERGENCY, EmergencyAccess, EmergencyContact, EmergencyState, WAITING_DAYS},
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Choice, FormGroup, Icon, Notice, Picked, StyledText, Sure, Tone, close_dialog,
    dialog_buttons, in_order, open_dialog, row, section_with, smooth,
};
use uuid::Uuid;

use crate::confirm::confirm_first;

/// What is suggested: long enough to come back from a holiday.
const USUAL: u16 = 14;

pub(super) struct Emergency {
    known: Loaded<Known>,
    trouble: Option<SharedString>,
}

#[derive(Clone, PartialEq)]
struct Known {
    access: EmergencyAccess,
    people: Vec<PersonSummary>,
}

impl Known {
    async fn load(session: Session) -> Result<Self, Error> {
        let (access, people) = tokio::try_join!(session.emergency_access(), session.people())?;
        Ok(Self { access, people })
    }

    fn name(&self, person: Uuid) -> SharedString {
        let known = self.people.iter().find(|other| other.person.id == person);
        known.map_or("Someone".into(), |known| known.person.name.clone().into())
    }

    /// Whoever can be chosen and is not yet. A child cannot.
    fn others(&self, cx: &App) -> Vec<(Uuid, SharedString)> {
        let me = cx.global::<Account>().me.person.id;
        let can = |other: &&PersonSummary| {
            other.person.id != me
                && other.account.as_ref().is_some_and(|account| account.role != Role::Child)
                && self.access.contacts.iter().all(|contact| contact.person != other.person.id)
        };
        self.people.iter().filter(can).map(|other| (other.person.id, other.person.name.clone().into())).collect()
    }
}

fn days(days: u16) -> String {
    format!("{days} days")
}

impl Emergency {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &[EMERGENCY, "accounts"], |this: &mut Self| &mut this.known, Known::load);
        Self { known: Loaded::Loading, trouble: None }
    }

    /// Whether somebody wants access to what is theirs, or they have access to what is somebody else's.
    pub(super) fn is_urgent(&self) -> bool {
        self.known.ready().is_some_and(|known| {
            known.access.contacts.iter().any(|one| one.state != EmergencyState::Off)
                || known.access.chosen_by.iter().any(|one| one.state == EmergencyState::Open)
        })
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

    fn remove(&self, person: Uuid, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            let _ = this
                .update(cx, |this, cx| this.tell(async move { session.remove_emergency_contact(person).await }, cx));
        };
        let title = format!("Remove {name} as an emergency contact?");
        Sure::lose(title, "They won't be able to request access anymore.", "Remove", act, window, cx);
    }

    fn request(&self, contact: &EmergencyContact, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (this, person) = (cx.weak_entity(), contact.person);
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            let _ = this
                .update(cx, |this, cx| this.tell(async move { session.request_emergency_access(person).await }, cx));
        };
        let words = format!(
            "{name} is notified and can deny it. If they don't, you can export their private files, photos, calendars, \
             contacts and wiki after {}.",
            days(contact.days)
        );
        Sure::ask(format!("Request access to {name}'s data?"), words, "Request access", "Cancel", act, window, cx);
    }

    /// Somebody whom I trust.
    fn contact(&self, known: &Known, contact: &EmergencyContact, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let (person, name) = (contact.person, known.name(contact.person));
        let deny = |label: &'static str, cx: &mut Context<Self>| {
            Button::new(SharedString::from(format!("deny-{person}")), label)
                .primary()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let session = Account::session(cx);
                    this.tell(async move { session.deny_emergency_access(person).await }, cx);
                }))
                .into_any_element()
        };
        let mut actions = Vec::new();
        let words = match contact.state {
            EmergencyState::Off => {
                let id = SharedString::from(format!("days-{person}"));
                let options = WAITING_DAYS.map(|count| Picked::from(days(count))).to_vec();
                let this = cx.weak_entity();
                let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                    let (session, days) = (Account::session(cx), WAITING_DAYS[index]);
                    let call = async move { session.choose_emergency_contact(person, days).await };
                    let _ = this.update(cx, |this, cx| this.tell(call, cx));
                };
                let selected = WAITING_DAYS.iter().position(|count| *count == contact.days);
                actions.push(Choice::new(id, options, selected).width(px(110.)).on_pick(pick).into_any_element());
                let terms = format!("Can get access {} after requesting it, unless you deny it.", days(contact.days));
                match contact.exported_at {
                    Some(at) => format!("Exported your private data on {}. {terms}", day(at)),
                    None => terms,
                }
            }
            EmergencyState::Requested { opens_at } => {
                actions.push(deny("Deny", cx));
                format!("Requested access. They get it on {} unless you deny it.", day(opens_at))
            }
            EmergencyState::Open => {
                actions.push(deny("End access", cx));
                match contact.exported_at {
                    Some(at) => format!("Has access. Exported your private data on {}.", day(at)),
                    None => "Has access and can export your private data.".into(),
                }
            }
        };
        let removes = name.clone();
        let remove = Button::new(SharedString::from(format!("remove-{person}")), "Remove")
            .on_click(cx.listener(move |this, _, window, cx| this.remove(person, &removes, window, cx)));
        actions.push(remove.into_any_element());
        row(Avatar::new(name.clone()).of(person).size(px(32.)), name, words, actions, first, cx).into_any_element()
    }

    /// Somebody who trusts me.
    fn chosen_by(&self, known: &Known, by: &EmergencyContact, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let (person, name) = (by.person, known.name(by.person));
        let (contact, asks) = (by.clone(), name.clone());
        let (words, action) = match by.state {
            EmergencyState::Off => {
                let request = Button::new(SharedString::from(format!("request-{person}")), "Request access")
                    .on_click(cx.listener(move |this, _, window, cx| this.request(&contact, &asks, window, cx)));
                (format!("You're their emergency contact. Waiting time: {}.", days(by.days)), Some(request))
            }
            EmergencyState::Requested { opens_at } => {
                let cancel = Button::new(SharedString::from(format!("cancel-{person}")), "Cancel request").on_click(
                    cx.listener(move |this, _, _, cx| {
                        let session = Account::session(cx);
                        this.tell(async move { session.cancel_emergency_access(person).await }, cx);
                    }),
                );
                (format!("You get access on {} unless they deny it.", day(opens_at)), Some(cancel))
            }
            #[cfg(target_family = "wasm")]
            EmergencyState::Open => (
                "You can export their private files, photos, calendars, contacts and wiki in the app on a computer."
                    .into(),
                None,
            ),
            #[cfg(not(target_family = "wasm"))]
            EmergencyState::Open => {
                let export = Button::new(SharedString::from(format!("export-{person}")), "Export")
                    .primary()
                    .icon(Icon::Download)
                    .on_click(move |_, window, cx| hub_export_ui::ask_for(person, asks.clone(), window, cx));
                let words = "You can export their private files, photos, calendars, contacts and wiki. They're notified when you do.";
                (words.into(), Some(export))
            }
        };
        let front = Avatar::new(name.clone()).of(person).size(px(32.));
        let actions = action.into_iter().map(IntoElement::into_any_element).collect();
        row(front, name, words, actions, first, cx).into_any_element()
    }
}

impl Render for Emergency {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let known = self.known.ready().cloned();
        let list = match &known {
            Some(known) => {
                let EmergencyAccess { contacts, chosen_by } = &known.access;
                let mut rows = Vec::new();
                for contact in contacts {
                    let row = self.contact(known, contact, rows.is_empty(), cx);
                    rows.push((ElementId::from(("contact", contact.person.as_u64_pair().1)), row));
                }
                for by in chosen_by {
                    let row = self.chosen_by(known, by, rows.is_empty(), cx);
                    rows.push((ElementId::from(("chosen-by", by.person.as_u64_pair().1)), row));
                }
                match rows.is_empty() {
                    true => Card::new().child(
                        div().text_body(&style).text_color(style.colors.text_secondary).child("No emergency contacts"),
                    ),
                    false => Card::new().flush().child(in_order("contacts", px(0.), rows)),
                }
                .into_any_element()
            }
            None => self.known.show(cx, |_| div().into_any_element()),
        };
        // The account of a child is looked after by its parents already.
        let can_choose = cx.global::<Account>().me.role != Role::Child;
        let others = known.map(|known| known.others(cx)).filter(|others| can_choose && !others.is_empty());
        let add = others.map(|others| {
            let this = cx.weak_entity();
            Button::new("add-contact", "Add contact").icon(Icon::Add).on_click(move |_, window, cx| {
                let (this, others) = (this.clone(), others.clone());
                let add = move |_: &mut Window, cx: &mut App| cx.new(|_| Add::new(this, others));
                let open = move |window: &mut Window, cx: &mut App| {
                    open_dialog("Add emergency contact", px(440.), add, window, cx);
                };
                confirm_first("add an emergency contact", open, window, cx);
            })
        });
        let words = "Choose someone who can export your private data if something happens to you.";
        section_with("Emergency access", words, add, cx)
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
    page: WeakEntity<Emergency>,
    others: Vec<(Uuid, SharedString)>,
    person: usize,
    days: usize,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Add {
    fn new(page: WeakEntity<Emergency>, others: Vec<(Uuid, SharedString)>) -> Self {
        let days = WAITING_DAYS.iter().position(|days| *days == USUAL).unwrap_or_default();
        Self { page, others, person: 0, days, busy: false, trouble: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((person, _)) = self.others.get(self.person) else { return };
        (self.busy, self.trouble) = (true, None);
        let (session, person, days) = (Account::session(cx), *person, WAITING_DAYS[self.days]);
        cx.ask_in(
            window,
            async move { session.choose_emergency_contact(person, days).await },
            |this, answer, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => {
                        let _ = this.page.update(cx, |_, cx| cx.notify());
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(explain(&error)),
                }
                cx.notify();
            },
        )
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
        let people = self.others.iter().map(|(id, name)| Picked::from(name.clone()).person(*id)).collect();
        let waits = WAITING_DAYS.map(|count| Picked::from(days(count))).to_vec();
        let words = "They can request access at any time. You're notified and can deny it during the waiting time. After \
                     that, they can export your private files, photos, calendars, contacts and wiki. Emails, messages \
                     and chats with the assistant are never included.";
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
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(dialog_buttons(add, cancel, None, cx))
    }
}
