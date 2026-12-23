//! What can be changed about somebody by whoever decides that, behind the three dots beside their name: everybody for
//! themselves, and for a child whoever looks after it.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Account, failure, online};
use hub_calendar_ui::set_birthday;
use hub_client::{
    Error,
    protocol::{PersonSummary, Role, clean_name},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Notice, Picked, StyledText, Tone, flyout, options, smooth};
use uuid::Uuid;

use super::{
    first_name,
    one_line::{OneLine, Saved},
};

/// Whether the one who uses this app decides for somebody.
pub fn decides_for(person: &PersonSummary, cx: &App) -> bool {
    let me = &cx.global::<Account>().me;
    let looks_after = me.role == Role::Owner || person.carers.contains(&me.person.id);
    person.person.id == me.person.id || (person.account.is_none() && looks_after)
}

/// Such as “Looked after by you and Alice”.
pub fn looked_after_by(person: &PersonSummary, people: &[PersonSummary], cx: &App) -> Option<String> {
    let me = cx.global::<Account>().me.person.id;
    let carers = people.iter().filter(|other| person.carers.contains(&other.person.id));
    let (mine, others): (Vec<_>, Vec<_>) = carers.partition(|other| other.person.id == me);
    let names = mine.iter().map(|_| "you").chain(others.iter().map(|other| first_name(&other.person.name)));
    let names: Vec<_> = names.collect();
    let (last, before) = names.split_last()?;
    let names = if before.is_empty() { (*last).to_owned() } else { format!("{} and {last}", before.join(", ")) };
    Some(format!("Looked after by {names}"))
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
    OneLine::new("Born on", A_DAY, save, window, cx)
}

pub const A_DAY: &str = "3 May 2014";
pub const NO_DAY: &str = "Write the whole date, with the year, such as 3 May 2014.";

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
    Remove,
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
            Change::Carers | Change::Remove => {}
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
        self.tell(async move { session.look_after(person, carers).await }, |_| {}, window, cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.person);
        self.tell(async move { session.remove_person(person).await }, Window::remove_window, window, cx);
    }

    fn tell(
        &mut self,
        call: impl Future<Output = Result<(), Error>> + Send + 'static,
        then: impl FnOnce(&mut Window) + 'static,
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
                    Ok(()) => then(window),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Everybody with an account can look after somebody.
    fn ask_carers(this: &Entity<Self>, person: &PersonSummary, people: &[PersonSummary], cx: &App) -> impl IntoElement {
        let style = cx.style();
        let name = first_name(&person.person.name);
        let can: Vec<_> = people.iter().filter(|other| other.account.is_some()).collect();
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
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_strong(&style).child(format!("Who looks after {name}?")))
            .child(options(&rows, turn, cx))
            .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(format!(
                "They can change the name, picture and birthday of {name}, until {name} has an account. Whoever runs the \
                 hub always can."
            )))
    }

    fn ask_remove(this: &Entity<Self>, person: &PersonSummary, busy: bool, cx: &App) -> impl IntoElement {
        let style = cx.style();
        let name = first_name(&person.person.name);
        let (keep, remove) = (this.clone(), this.clone());
        let keep = Button::new("keep", "Cancel").on_click(move |_, _, cx| {
            keep.update(cx, |this, cx| {
                this.is_open = false;
                cx.notify();
            });
        });
        let remove = Button::new("remove", format!("Remove {name}"))
            .kind(Kind::Danger)
            .busy(busy)
            .on_click(move |_, window, cx| remove.update(cx, |this, cx| this.remove(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_strong(&style).child(format!("Remove {name}?")))
            .child(div().text_body(&style).child(format!(
                "The picture and the birthday of {name} go, and photos do not say any more that {name} is on them. The \
                 photos and events themselves stay."
            )))
            .child(div().flex().gap(px(8.)).child(remove).child(keep))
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
        let whose = |mine: &str, theirs: String| if is_me { mine.to_owned() } else { theirs };
        let can = [
            (true, Change::Name, Icon::Edit, whose("Change your name", "Change the name".into())),
            (
                has_birthday,
                Change::Birthday,
                Icon::Named("birthday"),
                whose("Change your birthday", "Change the birthday".into()),
            ),
            (!is_me, Change::Carers, Icon::Heart, format!("Who looks after {name}")),
            (!is_me, Change::Remove, Icon::Delete, format!("Remove {name}")),
        ];
        let can: Vec<_> = can.into_iter().filter(|(can, ..)| *can).collect();
        let rows: Vec<_> = can
            .iter()
            .map(|(_, change, icon, words)| {
                let row = Picked::from(words.clone()).icon(*icon);
                if *change == Change::Remove { row.divided() } else { row }
            })
            .collect();
        let changes: Vec<_> = can.iter().map(|(_, change, ..)| *change).collect();
        let sheet = this.clone();
        let content = move |_: &mut Window, cx: &mut App| {
            let Self { change, busy, trouble, .. } = sheet.read(cx);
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
                Some(Change::Remove) => Self::ask_remove(&sheet, &person, *busy, cx).into_any_element(),
            };
            let trouble = trouble.clone().map(|words| Notice::new(Tone::Critical, words));
            div()
                .w(px(if change.is_some() { 320. } else { 200. }))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(smooth("asks").child(asks))
                .child(smooth("trouble").in_gap(px(12.)).children(trouble))
        };
        let label =
            if is_me { "Change something about you".to_owned() } else { format!("Change something about {name}") };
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
