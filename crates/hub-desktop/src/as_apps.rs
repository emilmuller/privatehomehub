//! Every page is an app of its own on this computer: in the Start menu of Windows, in the apps folder of a Mac, and in the
//! menu of a Linux desktop. They are the pages of whoever signed in last, with the names and icons that these have here,
//! and one that the assistant makes is there a moment later.

use std::io;

use gpui_kit::{App, Global, Task};
use hub_app::{Account, app_id_of, icon_path, is_arranged, keep_icons, when_arranged, when_icon_style};
use hub_pages_ui::sections::{Is, Place, all_places};
use hub_screens_ui::Screens;
use hub_setup::{Part, keep_parts};
use hub_ui::{Icon, IconLook, IconPainter};

use crate::{NAME, remember};

/// The app itself, whose icon this is.
const WHOLE: Icon = Icon::Named("homehub");

/// What the system lists, or will in a moment.
#[derive(Default)]
struct Listed {
    parts: Vec<(Part, Icon)>,
    /// The style of their icons. The system may have a copy of each.
    look: Option<IconLook>,
    keeping: Option<Task<()>>,
}

impl Global for Listed {}

pub fn init(cx: &mut App) {
    // Only the installed one stays where it is.
    if hub_setup::is_installed() {
        cx.set_global(Listed::default());
        when_arranged(look, cx);
        when_icon_style(look, cx);
    }
}

/// Follows the pages of whoever is signed in now.
pub fn start(cx: &mut App) {
    if cx.has_global::<Listed>() {
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, cx| look(cx)).detach();
        look(cx);
    }
}

/// Sees to it that the system lists what there is.
fn look(cx: &mut App) {
    // Until all of it is known, some would go and come back.
    if !Account::is_in(cx) || !is_arranged(cx) || !Screens::all(cx).read(cx).is_known() {
        return;
    }
    // Everyone who uses this account of the computer can see what is there.
    let is_shared = remember::people().len() > 1;
    let places = all_places(cx).into_iter().filter(|place| is_app(place, is_shared));
    let parts: io::Result<Vec<_>> = whole().into_iter().chain(places.map(part)).collect();
    let parts = match parts {
        Ok(parts) => parts,
        Err(error) => return tracing::warn!(%error, "the pages cannot be apps of their own"),
    };
    let painter = IconPainter::of(cx);
    let listed = cx.global_mut::<Listed>();
    let style = Some(painter.look());
    if listed.parts == parts && listed.look == style {
        return;
    }
    listed.parts.clone_from(&parts);
    listed.look = style;
    let before = listed.keeping.take();
    let keeping = cx.background_executor().spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        let (parts, icons): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
        keep_icons(&icons, &painter);
        if let Err(error) = keep_parts(&parts) {
            tracing::warn!(%error, "the system may not list every page as an app");
        }
    });
    cx.global_mut::<Listed>().keeping = Some(keeping);
}

/// What is a part of another page has no window of its own.
fn is_app(place: &Place, is_shared: bool) -> bool {
    let is_whole = place.section().is_none_or(|section| section.within.is_none());
    is_whole && !place.is_hidden && !(place.is_private && is_shared)
}

fn part(place: Place) -> io::Result<(Part, Icon)> {
    let name = match place.is {
        // The computer has settings, too.
        Is::Settings => format!("{NAME} {}", place.name),
        Is::Ours(_) | Is::Screen(_) => place.name.into(),
    };
    let part = Part {
        name,
        about: place.about.into(),
        arguments: vec![hub_app::OPEN.into(), place.key.to_string()],
        id: app_id_of(Some(&place.key)),
        icon: icon_path(place.icon)?,
        key: place.key.into(),
    };
    Ok((part, place.icon))
}

/// The app as a whole. On Windows it is there from the moment that it is installed.
fn whole() -> Option<io::Result<(Part, Icon)>> {
    if cfg!(windows) {
        return None;
    }
    let part = |icon| Part {
        key: String::new(),
        name: NAME.into(),
        about: "The private hub for your home".into(),
        arguments: vec![],
        id: app_id_of(None),
        icon,
    };
    Some(icon_path(WHOLE).map(|icon| (part(icon), WHOLE)))
}
