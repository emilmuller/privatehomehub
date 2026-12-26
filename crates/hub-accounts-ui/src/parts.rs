//! What there is to say about mail, calendars and models where somebody signs in.

use std::{collections::BTreeMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, EventEmitter, Global, Subscription, Task, Window};
use hub_client::{
    Error,
    protocol::accounts::{ConnectedAccount, Part},
};
use hub_ui::Icon;

/// Something that people may have to say, because the hub could not find it out.
pub struct PlaceField {
    pub label: &'static str,
    pub example: &'static str,
    pub hint: &'static str,
}

/// How to speak of a part.
pub struct About {
    /// The same as the section where people see it.
    pub name: &'static str,
    pub icon: Icon,
    /// What the hub does with it.
    pub does: &'static str,
    /// What the button is called that opens its settings.
    pub settings: &'static str,
    /// What happens when it is turned off.
    pub leaving: &'static str,
    pub places: &'static [PlaceField],
}

pub fn about(part: Part) -> &'static About {
    match part {
        Part::Mail => &About {
            name: "Mail",
            icon: Icon::Named("mail"),
            does: "Read, sort and send your email here.",
            settings: "Settings",
            leaving: "Its emails are removed from your hub. Nothing changes in the mailbox itself.",
            places: &[
                PlaceField {
                    label: "Incoming mail server",
                    example: "imap.example.com",
                    hint: "Your provider's help pages list this as the IMAP server.",
                },
                PlaceField {
                    label: "Outgoing mail server",
                    example: "smtp.example.com",
                    hint: "Your provider's help pages list this as the SMTP server.",
                },
            ],
        },
        Part::Calendars => &About {
            name: "Calendar",
            icon: Icon::Calendar,
            does: "Changes to your calendars sync both ways.",
            settings: "Choose calendars",
            leaving: "Its calendars are removed from your hub. Nothing changes in the account itself.",
            places: &[PlaceField {
                label: "Calendar server",
                example: "caldav.example.com",
                hint: "Your provider's help pages list this as the CalDAV address.",
            }],
        },
        Part::Models => &About {
            name: "Models",
            icon: Icon::Chip,
            does: "Your plan pays for what you ask the assistant.",
            settings: "Settings",
            leaving: "Its models are removed from your hub. Nothing changes in the account itself.",
            places: &[],
        },
        Part::Unknown => &About {
            name: "Other",
            icon: Icon::Server,
            does: "Update the app to see what this is.",
            settings: "Settings",
            leaving: "Nothing changes in the account itself.",
            places: &[],
        },
    }
}

/// Somebody pressed Enter in one of the fields.
pub struct Enter;

/// What people can choose about what the hub does with an account, such as which of its calendars they see here.
pub trait PartSettings: Render + EventEmitter<Enter> + Sized {
    /// Keeps what somebody chose, if that is anything new.
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Error>>;
}

type Save = Rc<dyn Fn(&mut App) -> Task<Result<(), Error>>>;
type Listen = Rc<dyn Fn(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> Subscription>;

/// The [`PartSettings`] of some part.
#[derive(Clone)]
pub struct Settings {
    pub view: AnyView,
    pub save: Save,
    /// Calls something when somebody presses Enter.
    pub on_enter: Listen,
}

impl Settings {
    fn new<V: PartSettings>(view: &Entity<V>) -> Self {
        let (saved, heard) = (view.clone(), view.clone());
        Self {
            view: view.clone().into(),
            save: Rc::new(move |cx| saved.update(cx, |view, cx| view.save(cx))),
            on_enter: Rc::new(move |then, window, cx| {
                window.subscribe(&heard, cx, move |_, _: &Enter, window, cx| then(window, cx))
            }),
        }
    }
}

type Make = Rc<dyn Fn(&ConnectedAccount, bool, &mut Window, &mut App) -> Settings>;

#[derive(Default)]
struct Offered(BTreeMap<Part, Make>);

impl Global for Offered {}

/// Says what people can choose about a part of an account. `make` also gets whether the hub has only just begun with it.
/// Call this when the section [starts](hub_app::Section::starts).
pub fn offer_part<V: PartSettings>(
    part: Part,
    make: impl Fn(&ConnectedAccount, bool, &mut Window, &mut Context<V>) -> V + 'static,
    cx: &mut App,
) {
    let make: Make =
        Rc::new(move |account, is_new, window, cx| Settings::new(&cx.new(|cx| make(account, is_new, window, cx))));
    cx.default_global::<Offered>().0.insert(part, make);
}

pub fn settings_of(
    part: Part,
    account: &ConnectedAccount,
    is_new: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Settings> {
    let make = cx.default_global::<Offered>().0.get(&part)?.clone();
    Some(make(account, is_new, window, cx))
}
