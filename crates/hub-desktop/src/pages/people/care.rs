//! What can be changed about somebody by whoever decides that, behind the three dots beside their name: everybody for
//! themselves, and for a child whoever looks after it. The owner of the hub says here who the administrators are, and
//! administrators whose account ends.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Account, failure, online, words::listed};
use hub_calendar_ui::set_birthday;
use hub_client::{
    Error,
    protocol::{AccountRemoved, PersonSummary, Role, clean_name},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Notice, Picked, StyledText, Tone, flyout, options, smooth, wide};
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
    let names: Vec<_> = mine.iter().map(|_| "you").chain(others).collect();
    (!names.is_empty()).then(|| format!("Managed by {}", listed(&names)))
}

/// Asks for the day somebody was born.
pub fn birthday(person: Uuid, window: &mut Window, cx: &mut Context<OneLine>) -> OneLine {
    let save = move |text: String, cx: &mut App| {
        let call = online(cx, set_birthday(Account::session(cx), person, text));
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

/// What the sheet asks, after its list of what there is to change.
#[derive(Clone, Copy, PartialEq)]
enum Change {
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

    fn turn_to(&mut self, change: Change, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.change = Some(change);
        match change {
            Change::Name => self.name.update(cx, |line, cx| line.start(name, window, cx)),
            Change::Birthday => self.birthday.update(cx, |line, cx| line.start("", window, cx)),
            Change::Carers
            | Change::Role(_)
            | Change::RemoveAccount
            | Change::RestoreAccount
            | Change::DeleteAccount
            | Change::Remove => {}
        }
        cx.notify();
    }

    /// Somebody looks after them from now on, or does not any more.
    fn turn_carer(&mut self, carer: Uuid, mut carers: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        match carers.iter().position(|other| *other == carer) {
            Some(place) => drop(carers.remove(place)),
            None => carers.push(carer),
        }
        let (session, person) = (Account::session(cx), self.person);
        self.tell(async move { session.look_after(person, carers).await }, |_, _| {}, window, cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.is_open = false;
        cx.notify();
    }

    /// Asks this right away, without the list before it.
    pub fn ask_to_restore(&mut self, cx: &mut Context<Self>) {
        (self.is_open, self.change, self.trouble) = (true, Some(Change::RestoreAccount), None);
        cx.notify();
    }

    fn change_role(&mut self, role: Role, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell_and_close(async move { session.change_role(person, role).await }, window, cx);
    }

    fn remove_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell_and_close(async move { session.remove_account(person).await }, window, cx);
    }

    fn restore_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell_and_close(async move { session.restore_account(person).await }, window, cx);
    }

    fn delete_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell_and_close(async move { session.delete_account(person).await }, window, cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        let close = |window: &mut Window, _: &mut App| window.remove_window();
        self.tell(async move { session.remove_person(person).await }, close, window, cx);
    }

    fn tell_and_close(
        &mut self,
        call: impl Future<Output = Result<(), Error>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let close = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close(cx));
        };
        self.tell(call, close, window, cx);
    }

    fn tell(
        &mut self,
        call: impl Future<Output = Result<(), Error>> + Send + 'static,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let call = online(cx, call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    // It may change this very sheet.
                    Ok(()) => window.defer(cx, then),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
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
        let turn = move |index: usize, window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.turn_carer(ids[index], carers.clone(), window, cx));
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

    /// A question with its answers. `yes` is the button that does it.
    fn question(this: &Entity<Self>, title: String, words: String, yes: Button, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let keep = this.clone();
        let keep = Button::cancel("keep").on_click(move |_, _, cx| keep.update(cx, |this, cx| this.close(cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_strong(&style).child(title))
            .child(div().text_body(&style).child(words))
            .child(div().flex().gap(px(8.)).child(yes).child(keep))
    }

    /// A button that does something with this sheet.
    fn does(
        this: &Entity<Self>,
        words: impl Into<SharedString>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &App,
    ) -> Button {
        let (busy, this) = (this.read(cx).busy, this.clone());
        Button::new("yes", words)
            .busy(busy)
            .on_click(move |_, window, cx| this.update(cx, |this, cx| does(this, window, cx)))
    }

    fn ask_role(this: &Entity<Self>, person: &PersonSummary, to: Role, cx: &App) -> impl IntoElement + use<> {
        let name = first_name(&person.person.name);
        let (title, words, yes) = match to {
            Role::Administrator => (
                format!("Make {name} an administrator?"),
                "Administrators can invite and remove people, and change the hub's settings, backups, updates and \
                 connections. They can't see private data of others.",
                "Make administrator",
            ),
            _ => (
                format!("Remove {name} as administrator?"),
                "The account and everything in it stays. Only the settings of the hub can't be changed any more.",
                "Remove as administrator",
            ),
        };
        let yes = Self::does(this, yes, move |this, window, cx| this.change_role(to, window, cx), cx).primary();
        Self::question(this, title, words.to_owned(), yes, cx)
    }

    fn ask_remove_account(this: &Entity<Self>, person: &PersonSummary, cx: &App) -> impl IntoElement + use<> {
        let name = first_name(&person.person.name);
        let words = format!(
            "{name} is signed out on every device and can't sign in again. Apps that {name} connected stop working. \
             Nothing is deleted. An administrator can restore the account at any time, or delete it permanently after 30 \
             days."
        );
        let yes = Self::does(this, "Remove account", Self::remove_account, cx).kind(Kind::Danger);
        Self::question(this, format!("Remove the account of {name}?"), words, yes, cx)
    }

    fn ask_restore_account(this: &Entity<Self>, person: &PersonSummary, cx: &App) -> impl IntoElement + use<> {
        let name = first_name(&person.person.name);
        let username = person.removed.as_ref().map(|account| account.username.as_str()).unwrap_or_default();
        let words = format!("{name} can sign in again as “{username}” with the same password.");
        let yes = Self::does(this, "Restore account", Self::restore_account, cx).primary();
        Self::question(this, format!("Restore the account of {name}?"), words, yes, cx)
    }

    fn ask_delete_account(this: &Entity<Self>, person: &PersonSummary, cx: &App) -> impl IntoElement + use<> {
        let name = first_name(&person.person.name);
        let words = format!(
            "This deletes everything that only {name} can see on this hub, such as private events, files, emails, chats and \
             connected accounts. What {name} shared with others stays. Existing backups keep a copy for up to a year. You \
             can't undo this."
        );
        let yes = Self::does(this, "Delete permanently", Self::delete_account, cx).kind(Kind::Danger);
        Self::question(this, format!("Delete the account of {name} permanently?"), words, yes, cx)
    }

    fn ask_remove(this: &Entity<Self>, person: &PersonSummary, cx: &App) -> impl IntoElement + use<> {
        let name = first_name(&person.person.name);
        let words = format!(
            "This deletes the picture and birthday of {name} and removes them from photo tags. The photos and events \
             stay."
        );
        let yes = Self::does(this, format!("Remove {name}"), Self::remove, cx).kind(Kind::Danger);
        Self::question(this, format!("Remove {name}?"), words, yes, cx)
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
                None => {
                    let (sheet, changes, name) = (sheet.clone(), changes.clone(), person.person.name.clone());
                    let turn = move |index: usize, window: &mut Window, cx: &mut App| {
                        sheet.update(cx, |this, cx| this.turn_to(changes[index], &name, window, cx));
                    };
                    options(&rows, turn, cx).into_any_element()
                }
                Some(Change::Name) => sheet.read(cx).name.clone().into_any_element(),
                Some(Change::Birthday) => sheet.read(cx).birthday.clone().into_any_element(),
                Some(Change::Carers) => Self::ask_carers(&sheet, &person, &people, cx).into_any_element(),
                Some(Change::Role(to)) => Self::ask_role(&sheet, &person, *to, cx).into_any_element(),
                Some(Change::RemoveAccount) => Self::ask_remove_account(&sheet, &person, cx).into_any_element(),
                Some(Change::RestoreAccount) => Self::ask_restore_account(&sheet, &person, cx).into_any_element(),
                Some(Change::DeleteAccount) => Self::ask_delete_account(&sheet, &person, cx).into_any_element(),
                Some(Change::Remove) => Self::ask_remove(&sheet, &person, cx).into_any_element(),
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
        let label = if is_me { "Edit your profile".to_owned() } else { format!("Edit {name}") };
        let trigger = Button::icon_only("care", Icon::More, label);
        let changed = this.clone();
        flyout("care-sheet", trigger, Anchor::TopLeft, content, cx).open(this.read(cx).is_open).on_open_change(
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
