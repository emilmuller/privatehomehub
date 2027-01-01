//! The computers that the assistant can work on, in the settings: this one, the others of this person, those that somebody
//! else shares with them, and how another one is added. On a computer without the app, a small helper stands in for it.
//!
//! Each has a line that says how it is and who can use it. Everything else is in a window of its own, see `details`.

mod connect;
mod details;

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Task, Window, div, px};
use hub_app::{
    AccessChip, Account, Fact, HomePeople, Loaded, Section, Seen, ask_device_name, ask_to_sign_out, did_not_work,
    keep_in, on_change, online, words::ago,
};
use hub_client::protocol::{
    Audience,
    ai::computers::KnownComputer,
    arrival::{ARRIVING, ArrivingComputer},
};
use hub_ui::{
    ActiveStyle, Button, Card, Copyable, Icon, Notice, Picked, Reachable, Sure, Tone, in_order, menu, page, row,
    row_icon, section, smooth,
};
use hub_views::{chat::first_name, conversations::system_name};
use uuid::Uuid;

use crate::{assistant::Assistant, hands};

pub const COMPUTERS: Section =
    Section::new("ai-computers", "Computers", Icon::Laptop, |window, cx| Computers::of(window, cx).into())
        .seen(Seen::Each)
        .setting();

const WHO: &str = "Can be used by";

/// What somebody can turn on, only on the computer itself.
#[derive(Clone, Copy)]
pub enum Use {
    InEveryChat,
    FromOtherDevices,
}

impl Use {
    const fn name(self) -> &'static str {
        match self {
            Self::InEveryChat => "Use in every chat",
            Self::FromOtherDevices => "Use from my other devices",
        }
    }
}

/// A helper that was closed again leaves without a word.
const LOOKS_AGAIN: Duration = Duration::from_secs(20);

struct Computers {
    assistant: Entity<Assistant>,
    arriving: Loaded<Vec<ArrivingComputer>>,
    _looks: Task<()>,
}

impl Computers {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| Self::new(cx))
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        cx.observe(&assistant, |_, _, cx| cx.notify()).detach();
        on_change(cx, &[ARRIVING], |this, cx| this.load(cx));
        let looks = cx.spawn(async move |this, cx| {
            loop {
                let told = this.update(cx, |this: &mut Self, cx| this.load(cx));
                if told.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOKS_AGAIN).await;
            }
        });
        Self { assistant, arriving: Loaded::Loading, _looks: looks }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let arriving = async move { session.arriving_computers().await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.arriving, arriving);
    }

    /// The computers of this person, this one first, or those that others share with them.
    fn list(&self, title: &'static str, words: &'static str, lent: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let here = hands::here(cx);
        let known = self.assistant.read(cx).computers().ready()?;
        // Their own stay here to be managed, even while the same one is only on for somebody who shares it.
        let own: Vec<_> = known.iter().filter(|computer| computer.lent_by.is_none()).cloned().collect();
        let all = KnownComputer::each_once(if lent { known } else { &own }, |id| id == here);
        let all: Vec<_> = all.into_iter().filter(|computer| computer.lent_by.is_some() == lent).collect();
        let last = all.len().checked_sub(1)?;
        let rows = all.iter().enumerate();
        let rows = rows.map(|(index, computer)| (computer.id, line(computer, index == 0, index == last, cx)));
        let rows = in_order(if lent { "lent" } else { "own" }, px(0.), rows);
        Some(section(title, words, cx).child(Card::new().flush().child(rows)).into_any_element())
    }

    /// Those that ask for it on the network right now, and how others get to ask.
    fn arriving(&self, cx: &mut Context<Self>) -> AnyElement {
        let arriving = self.arriving.ready().map(Vec::as_slice).unwrap_or_default();
        let rows = arriving.iter().enumerate().map(|(index, computer)| {
            let one = computer.clone();
            let connect = Button::new(("connect", index), "Connect")
                .primary()
                .on_click(cx.listener(move |_, _, window, cx| connect::connect(&one, window, cx)));
            let front = row_icon(Icon::Laptop, cx);
            let words = format!("{}, ready to connect", system_name(&computer.platform));
            row(front, computer.name.clone(), words, vec![connect.into_any_element()], index == 0, cx)
        });
        let rows = rows.collect::<Vec<_>>();
        let command = hub_release::helper_command();
        let words = match (&command, rows.is_empty()) {
            (None, true) => "Sign in to the app on another computer, and it appears here.",
            (None, false) => "Found on your network.",
            (Some(_), true) => {
                "On Windows, sign in to the app there. On a Mac or Linux computer, run this command in the terminal, and \
                 the computer appears here."
            }
            (Some(_), false) => "Found on your network. To add another Mac or Linux computer, run this command there.",
        };
        let command = command.map(|command| Card::new().flush().child(Copyable::new("helper", "Command", command)));
        let rows = (!rows.is_empty()).then(|| Card::new().flush().children(rows));
        let all = section("Add a computer", words, cx);
        all.child(smooth("found").children(rows)).children(command).into_any_element()
    }
}

impl Render for Computers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = match self.assistant.read(cx).computers() {
            Loaded::Failed(why) => Some(Notice::new(Tone::Critical, why.clone())),
            _ => None,
        };
        let yours = "Work continues on them when you close the app on your other devices.";
        let lent = "Your assistant can use these too. Your files there are separate from everyone else's.";
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(smooth("trouble").in_gap(px(10.)).children(trouble))
            .children(self.list("Your computers", yours, false, cx))
            .child(smooth("lent").in_gap(px(10.)).children(self.list("Shared with you", lent, true, cx)))
            .child(self.arriving(cx));
        page("computers", "Computers", "Where the assistant can create files and run programs for you.", body, cx)
    }
}

/// One computer: how it is, who can use it, and what can be done with it. A click opens everything about it.
fn line(computer: &KnownComputer, is_first: bool, is_last: bool, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (id, name) = (computer.id, SharedString::from(&computer.name));
    let key = |what: &str| SharedString::from(format!("{what}-{id}"));
    let by = computer.lent_by.map(|by| format!("Shared by {}", name_of(by, cx)));
    let here = (id == hands::here(cx)).then(|| "This computer".to_owned());
    let words = here.into_iter().chain(by).chain([state(computer)]).chain(in_use(computer, cx));
    let words = words.collect::<Vec<_>>().join(" · ");
    let who = computer.lent_by.is_none().then(|| {
        let chip = AccessChip::for_all_of(key("who"), computer.open_to, facts(computer), cx).can(WHO);
        let known = computer.clone();
        let chip = match why_only_its_owner(&known, cx) {
            Some(_) => chip,
            None => chip.on_change(move |to, _, cx| open_to(&known, to, cx)),
        };
        chip.plain().into_any_element()
    });
    let known = computer.clone();
    let more = Button::icon_only(key("more"), Icon::More, format!("More options for {name}"));
    let more = (!offered(computer, cx).is_empty()).then(|| {
        menu(key("menu"), more, Anchor::TopRight, offers(computer, cx), move |index, window, cx| {
            act(&known, index, window, cx);
        })
    });
    // What is in the row has clicks of its own.
    let actions = div()
        .id(key("actions"))
        .flex()
        .items_center()
        .gap(px(8.))
        .children(who)
        .children(more)
        .on_click(|_, _, cx: &mut App| cx.stop_propagation());
    let color = if computer.is_on { c.text_secondary } else { c.text_tertiary };
    let radius = style.metrics.card_radius;
    div()
        .id(key("computer"))
        .when(is_first, |this| this.rounded_t(radius))
        .when(is_last, |this| this.rounded_b(radius))
        .hover(|this| this.bg(c.subtle_hover))
        .as_button(name.clone(), cx)
        .on_click({
            let name = name.clone();
            move |_, window, cx| details::open(id, name.clone(), window, cx)
        })
        .child(row(
            row_icon(Icon::Laptop, cx).text_color(color),
            name,
            words,
            vec![actions.into_any_element()],
            is_first,
            cx,
        ))
        .into_any_element()
}

/// Whether it is on, or since when it isn't.
fn state(computer: &KnownComputer) -> String {
    match computer.is_on {
        true => "Online".into(),
        false => format!("Offline, last seen {}", ago(computer.last_seen_at)),
    }
}

/// Such as “In use by you and Anna”.
fn in_use(computer: &KnownComputer, cx: &App) -> Option<String> {
    let mut who = Vec::new();
    for used in &computer.used_now {
        let name = used.person.map_or_else(|| "you".into(), |person| first_name(&name_of(person, cx)).to_owned());
        if !who.contains(&name) {
            who.push(name);
        }
    }
    let last = who.pop()?;
    let others = who.join(", ");
    Some(if others.is_empty() { format!("In use by {last}") } else { format!("In use by {others} and {last}") })
}

fn name_of(person: Uuid, cx: &App) -> String {
    HomePeople::name(person, cx).unwrap_or("someone").to_owned()
}

/// What it means that others can use a computer, on the card behind who can.
fn facts(computer: &KnownComputer) -> Vec<Fact> {
    let mut facts = match computer.open_to {
        Audience::Private => vec![Fact::new(Icon::Assistant, "Only your assistant works on this computer.")],
        _ => vec![
            Fact::new(Icon::Assistant, "Each person's assistant works in a separate space on this computer."),
            Fact::new(Icon::Lock, "They can't see your files or chats."),
        ],
    };
    facts.push(Fact::new(
        Icon::Server,
        "Files are stored on this computer. What an assistant reads goes to its AI model.",
    ));
    facts
}

/// Why it can't be shared right now, if that is so.
fn why_only_its_owner(computer: &KnownComputer, cx: &App) -> Option<String> {
    let is_here = computer.id == hands::here(cx);
    if computer.open_to != Audience::Private {
        return None;
    }
    if !computer.about.takes_others {
        return Some("To share this computer, open the newest version of the app there.".into());
    }
    (!is_here && !computer.about.is_shared).then(|| {
        let what = Use::FromOtherDevices.name();
        format!("To share this computer, turn on “{what}” there, in Settings > Computers.")
    })
}

/// Lets other people use it, or nobody any more.
fn open_to(computer: &KnownComputer, to: Audience, cx: &mut App) {
    let (id, was) = (computer.id, computer.open_to);
    if was == to {
        return;
    }
    Assistant::listening(cx).update(cx, |assistant, cx| assistant.computer_is_open_to(id, to, cx));
    let ai = Account::session(cx).ai();
    let answer = online(cx, async move { ai.open_computer(id, to).await });
    cx.spawn(async move |cx| {
        if let Err(error) = answer.await {
            cx.update(|cx| {
                Assistant::listening(cx).update(cx, |assistant, cx| assistant.computer_is_open_to(id, was, cx));
                did_not_work("Couldn't change who can use this computer.", &error, cx);
            });
        }
    })
    .detach();
}

/// What can be done with a computer, for its three dots and a right click.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    Rename,
    StopSharing,
    SignOut,
    Remove,
}

fn offered(computer: &KnownComputer, cx: &App) -> Vec<Offer> {
    if computer.lent_by.is_some() {
        return Vec::new();
    }
    let stop = (computer.open_to != Audience::Private).then_some(Offer::StopSharing);
    // The app there is a device like any other. The helper is only for this.
    let end = match computer.is_helper {
        true => Some(Offer::Remove),
        false => (computer.id != hands::here(cx)).then_some(Offer::SignOut),
    };
    [Some(Offer::Rename), stop, end].into_iter().flatten().collect()
}

fn offers(computer: &KnownComputer, cx: &App) -> Vec<Picked> {
    let words = offered(computer, cx).into_iter().map(|offer| match offer {
        Offer::Rename => Picked::from("Rename"),
        Offer::StopSharing => Picked::from("Stop sharing"),
        Offer::SignOut => Picked::from("Sign out").divided(),
        Offer::Remove => Picked::from("Remove computer").divided(),
    });
    words.collect()
}

fn act(computer: &KnownComputer, index: usize, window: &mut Window, cx: &mut App) {
    match offered(computer, cx).get(index) {
        Some(Offer::Rename) => ask_device_name(computer.id, computer.name.clone().into(), window, cx),
        Some(Offer::StopSharing) => open_to(computer, Audience::Private, cx),
        Some(Offer::SignOut) => {
            let id = computer.id;
            ask_to_sign_out(&computer.name, move |cx| sign_out(id, "Couldn't sign out that computer.", cx), window, cx);
        }
        Some(Offer::Remove) => ask_remove(computer, window, cx),
        None => {}
    }
}

fn ask_remove(computer: &KnownComputer, window: &mut Window, cx: &mut App) {
    let id = computer.id;
    let title = format!("Remove “{}”?", computer.name);
    let words = match computer.open_to {
        Audience::Private => {
            "The assistant can no longer work there. Files and folders on that computer stay as they are."
        }
        _ => {
            "Nobody's assistant can work there anymore. Files and folders on that computer stay as they are, also those \
             of the people you share it with."
        }
    };
    let act = move |cx: &mut App| sign_out(id, "Couldn't remove this computer.", cx);
    Sure::lose(title, words, "Remove", act, window, cx);
}

fn sign_out(computer: Uuid, trouble: &'static str, cx: &mut App) {
    let session = Account::session(cx);
    let gone = online(cx, async move { session.sign_out_device(computer).await });
    cx.spawn(async move |cx| {
        if let Err(error) = gone.await {
            cx.update(|cx| did_not_work(trouble, &error, cx));
        }
    })
    .detach();
}
