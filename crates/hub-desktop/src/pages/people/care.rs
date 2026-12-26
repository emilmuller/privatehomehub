//! What can be changed about somebody by whoever decides that, behind the three dots beside their name: everybody for
//! themselves, and for a child whoever looks after it. The owner of the hub says here who the administrators are, and
//! administrators whose account ends.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Account, did_not_work, failure, online, words::and};
use hub_client::protocol::{AccountRemoved, PersonSummary, Role, clean_name};
use hub_ui::{ActiveStyle, Button, Icon, Notice, Picked, StyledText, Sure, Tone, flyout, options, smooth, wide};
use jiff::Timestamp;
use uuid::Uuid;

use super::{
    first_name,
    one_line::{OneLine, Saved},
};

/// Whether the one who uses this app decides for somebody. Nobody but the people named for it does for a child that has an
/// account.
pub fn decides_for(person: &PersonSummary, cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let is_carer = person.carers.contains(&me.person.id);
    person.person.id == me.person.id || is_carer || (person.account.is_none() && me.role.is_in_charge())
}

/// Whether the one who uses this app says what somebody may do on the hub.
fn decides_role_of(person: &PersonSummary, cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let role = person.account.as_ref().map(|account| account.role);
    me.role == Role::Owner && matches!(role, Some(Role::Member | Role::Administrator))
}

/// Whether the one who uses this app can remove the account of somebody. Nobody removes the owner, and only the owner an
/// administrator.
fn removes_account_of(person: &PersonSummary, cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let role = person.account.as_ref().map(|account| account.role);
    person.person.id != me.person.id
        && match role {
            Some(Role::Member | Role::Child) => me.role.is_in_charge(),
            Some(Role::Administrator) => me.role == Role::Owner,
            Some(Role::Owner) | None => false,
        }
}

/// Whether the one who uses this app can delete the removed account of somebody for good, which takes some time.
fn deletes_account_of(person: &PersonSummary, cx: &App) -> bool {
    let is_time = |removed: &AccountRemoved| removed.can_be_deleted_from() <= Timestamp::now();
    cx.global::<Account>().me.role.is_in_charge() && person.removed.as_ref().is_some_and(is_time)
}

/// Whether there is something behind the three dots.
pub fn is_offered(person: &PersonSummary, cx: &App) -> bool {
    decides_for(person, cx)
        || decides_role_of(person, cx)
        || removes_account_of(person, cx)
        || deletes_account_of(person, cx)
}

/// Such as “Looked after by you and Alice”.
pub fn looked_after_by(person: &PersonSummary, people: &[PersonSummary], cx: &App) -> Option<String> {
    let me = cx.global::<Account>().me.person.id;
    let carers = people.iter().filter(|other| person.carers.contains(&other.person.id));
    let (mine, others): (Vec<_>, Vec<_>) = carers.partition(|other| other.person.id == me);
    let others = others.iter().map(|other| first_name(&other.person.name));
    Some(format!("Managed by {}", and(mine.iter().map(|_| "you").chain(others))?))
}

/// Asks for the day somebody was born.
pub fn birthday(person: Uuid, window: &mut Window, cx: &mut Context<OneLine>) -> OneLine {
    let save = move |text: String, cx: &mut App| {
        let session = Account::session(cx);
        let call = online(cx, async move { session.write_birthday(person, text).await });
        cx.spawn(async move |cx| match call.await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(NO_DAY.into()),
            Err(error) => Err(cx.update(|cx| failure(&error, cx))),
        })
    };
    OneLine::new("Birthday", A_DAY, save, window, cx)
}

pub const A_DAY: &str = "3 May 2014";
pub const NO_DAY: &str = "Enter the full date, such as 3 May 2014.";

fn name(person: Uuid, window: &mut Window, cx: &mut Context<OneLine>) -> OneLine {
    let save = move |text: String, cx: &mut App| {
        let name = match clean_name(&text) {
            Ok(name) => name,
            Err(error) => return Task::ready(Err(format!("A name {error}.").into())),
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.rename_person(person, &name).await });
        cx.spawn(async move |cx| match call.await {
            Ok(()) => Ok(()),
            Err(error) => Err(cx.update(|cx| failure(&error, cx))),
        })
    };
    OneLine::new("Name", "", save, window, cx)
}

/// What there is to change. The sheet has the place for the first three, and the others are asked in a window of their own.
#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    Name,
    Birthday,
    Carers,
    /// Becomes this from now on.
    Role(Role),
    RemoveAccount,
    RestoreAccount,
    DeleteAccount,
    Remove,
}

impl Change {
    /// Those that take something away stand on their own.
    fn is_removal(self) -> bool {
        matches!(self, Self::RemoveAccount | Self::DeleteAccount | Self::Remove)
    }
}

pub struct Care {
    person: Uuid,
    name: Entity<OneLine>,
    birthday: Entity<OneLine>,
    is_open: bool,
    change: Option<Change>,
    busy: bool,
    trouble: Option<SharedString>,
    _saved: [Subscription; 2],
}

impl Care {
    pub fn new(person: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| name(person, window, cx));
        let birthday = cx.new(|cx| birthday(person, window, cx));
        let saved = [&name, &birthday].map(|line| {
            cx.subscribe(line, |this, _, _: &Saved, cx| {
                this.is_open = false;
                cx.notify();
            })
        });
        Self { person, name, birthday, is_open: false, change: None, busy: false, trouble: None, _saved: saved }
    }

    fn turn_to(&mut self, change: Change, person: &PersonSummary, window: &mut Window, cx: &mut Context<Self>) {
        let name = &person.person.name;
        match change {
            Change::Name => self.name.update(cx, |line, cx| line.start(name, window, cx)),
            Change::Birthday => self.birthday.update(cx, |line, cx| line.start("", window, cx)),
            Change::Carers => {}
            _ => {
                self.close(cx);
                return self.ask(change, person, window, cx);
            }
        }
        self.change = Some(change);
        cx.notify();
    }

    /// Somebody looks after them from now on, or does not any more.
    fn turn_carer(&mut self, carer: Uuid, mut carers: Vec<Uuid>, cx: &mut Context<Self>) {
        match carers.iter().position(|other| *other == carer) {
            Some(place) => drop(carers.remove(place)),
            None => carers.push(carer),
        }
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let (session, person) = (Account::session(cx), self.person);
        let call = online(cx, async move { session.look_after(person, carers).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.is_open = false;
        cx.notify();
    }

    /// Asks before it changes something that others notice or that somebody could miss later.
    pub fn ask(&self, change: Change, person: &PersonSummary, window: &mut Window, cx: &mut Context<Self>) {
        let name = first_name(&person.person.name);
        let (title, words, yes) = match change {
            Change::Name | Change::Birthday | Change::Carers => return,
            Change::Role(Role::Administrator) => (
                format!("Make {name} an administrator?"),
                "Administrators can invite and remove people, and change the hub's settings, backups, updates and \
                 connections. They can't see private data of others."
                    .to_owned(),
                "Make administrator",
            ),
            Change::Role(_) => (
                format!("Remove {name} as administrator?"),
                "The account and everything in it stays. Only the settings of the hub can't be changed any more."
                    .into(),
                "Remove as administrator",
            ),
            Change::RemoveAccount => (
                format!("Remove the account of {name}?"),
                format!(
                    "{name} is signed out on every device and can't sign in again. Apps that {name} connected stop \
                     working. Nothing is deleted. An administrator can restore the account at any time, or delete it \
                     permanently after 30 days."
                ),
                "Remove account",
            ),
            Change::RestoreAccount => {
                let username = person.removed.as_ref().map(|account| account.username.as_str()).unwrap_or_default();
                (
                    format!("Restore the account of {name}?"),
                    format!("{name} can sign in again as “{username}” with the same password."),
                    "Restore account",
                )
            }
            Change::DeleteAccount => (
                format!("Delete the account of {name} permanently?"),
                format!(
                    "This deletes everything that only {name} can see on this hub, such as private events, files, \
                     emails, chats and connected accounts. What {name} shared with others stays. Existing backups keep \
                     a copy for up to a year. You can't undo this."
                ),
                "Delete permanently",
            ),
            Change::Remove => (
                format!("Remove {name}?"),
                format!(
                    "This deletes the picture and birthday of {name} and removes them from photo tags. The photos and \
                     events stay."
                ),
                "Remove",
            ),
        };
        let then = Sure::then(move |this: &mut Self, window, cx| this.go_on(change, window, cx), window, cx);
        match change.is_removal() {
            true => Sure::lose(title, words, yes, then, window, cx),
            false => Sure::ask(title, words, yes, "Cancel", then, window, cx),
        }
    }

    fn go_on(&self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        let call = online(cx, async move {
            match change {
                Change::Name | Change::Birthday | Change::Carers => Ok(()),
                Change::Role(role) => session.change_role(person, role).await,
                Change::RemoveAccount => session.remove_account(person).await,
                Change::RestoreAccount => session.restore_account(person).await,
                Change::DeleteAccount => session.delete_account(person).await,
                Change::Remove => session.remove_person(person).await,
            }
        });
        cx.spawn_in(window, async move |_, cx| {
            let answer = call.await;
            cx.update(|window, cx| match answer {
                // There is nobody left to show.
                Ok(()) if change == Change::Remove => window.remove_window(),
                Ok(()) => {}
                Err(error) => did_not_work("Couldn't change this.", &error, cx),
            })
        })
        .detach();
    }

    /// Everybody with an account can look after somebody, except children.
    fn ask_carers(this: &Entity<Self>, person: &PersonSummary, people: &[PersonSummary], cx: &App) -> impl IntoElement {
        let style = cx.style();
        let name = first_name(&person.person.name);
        let is_grown_up =
            |other: &&PersonSummary| other.account.as_ref().is_some_and(|account| account.role != Role::Child);
        let can: Vec<_> = people.iter().filter(is_grown_up).collect();
        let rows: Vec<_> = can
            .iter()
            .map(|other| {
                let is_carer = person.carers.contains(&other.person.id);
                Picked::from(other.person.name.clone()).person(other.person.id).chosen(is_carer)
            })
            .collect();
        let ids: Vec<_> = can.iter().map(|other| other.person.id).collect();
        let (this, carers) = (this.clone(), person.carers.clone());
        let turn = move |index: usize, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.turn_carer(ids[index], carers.clone(), cx));
        };
        let words = match person.account {
            Some(_) => format!(
                "They can change the name, picture and birthday, reset the password, sign out devices, and decide who \
                 in other homes can contact {name}."
            ),
            None => format!(
                "They can change the name, picture and birthday until {name} has an account. Administrators always can."
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_strong(&style).child(format!("Who manages {name}?")))
            .child(options(&rows, turn, cx))
            .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(words))
    }

    /// The three dots, and the sheet that they open.
    pub fn button(
        this: &Entity<Self>,
        person: PersonSummary,
        people: Vec<PersonSummary>,
        has_birthday: bool,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let is_me = person.person.id == cx.global::<Account>().me.person.id;
        let name = first_name(&person.person.name).to_owned();
        let decides = decides_for(&person, cx);
        let role = match person.account.as_ref().map(|account| account.role) {
            Some(Role::Administrator) => {
                (Role::Member, "Remove as administrator", "Keeps the account, but can't change the hub's settings")
            }
            _ => (Role::Administrator, "Make administrator", "Can manage people, backups and settings"),
        };
        let can = [
            (decides, Change::Name, Icon::Edit, "Edit name".to_owned()),
            (decides && has_birthday, Change::Birthday, Icon::Named("birthday"), "Edit birthday".to_owned()),
            (decides && !is_me, Change::Carers, Icon::Heart, format!("Change who manages {name}")),
            (decides_role_of(&person, cx), Change::Role(role.0), Icon::Shield, role.1.to_owned()),
            (removes_account_of(&person, cx), Change::RemoveAccount, Icon::Delete, "Remove account".to_owned()),
            (
                deletes_account_of(&person, cx),
                Change::DeleteAccount,
                Icon::Delete,
                "Delete account permanently".to_owned(),
            ),
            // What is in an account is still theirs.
            (
                decides && !is_me && person.account.is_none() && person.removed.is_none(),
                Change::Remove,
                Icon::Delete,
                format!("Remove {name}"),
            ),
        ];
        let can: Vec<_> = can.into_iter().filter(|(can, ..)| *can).collect();
        let rows: Vec<_> = can
            .iter()
            .map(|(_, change, icon, words)| {
                let row = Picked::from(words.clone()).icon(*icon);
                match change {
                    Change::Role(_) => row.note(role.2),
                    Change::RemoveAccount => row.divided().note("Signs them out everywhere. Nothing is deleted"),
                    change if change.is_removal() => row.divided(),
                    _ => row,
                }
            })
            .collect();
        let changes: Vec<_> = can.iter().map(|(_, change, ..)| *change).collect();
        let sheet = this.clone();
        let content = move |_: &mut Window, cx: &mut App| {
            let Self { change, trouble, .. } = sheet.read(cx);
            let asks = match change {
                Some(Change::Name) => sheet.read(cx).name.clone().into_any_element(),
                Some(Change::Birthday) => sheet.read(cx).birthday.clone().into_any_element(),
                Some(Change::Carers) => Self::ask_carers(&sheet, &person, &people, cx).into_any_element(),
                _ => {
                    let (sheet, changes, person) = (sheet.clone(), changes.clone(), person.clone());
                    let turn = move |index: usize, window: &mut Window, cx: &mut App| {
                        sheet.update(cx, |this, cx| this.turn_to(changes[index], &person, window, cx));
                    };
                    options(&rows, turn, cx).into_any_element()
                }
            };
            let trouble = trouble.clone().map(|words| Notice::new(Tone::Critical, words));
            div()
                .w(wide(if change.is_some() { 320. } else { 280. }))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(smooth("asks").child(asks))
                .child(smooth("trouble").in_gap(px(12.)).children(trouble))
        };
        // Beside other buttons it is only the dots. Alone they would look like nothing.
        let trigger = match is_me {
            true => Button::new("care", "Edit profile").opens_menu(),
            false => Button::icon_only("care", Icon::More, format!("Edit {name}")),
        };
        let changed = this.clone();
        flyout("care-sheet", trigger, Anchor::TopCenter, content).open(this.read(cx).is_open).on_open_change(
            move |open, _, cx| {
                changed.update(cx, |this, cx| {
                    this.is_open = *open;
                    if *open {
                        (this.change, this.trouble) = (None, None);
                    }
                    cx.notify();
                });
            },
        )
    }
}
