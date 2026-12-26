//! What other programs hand to the app: which section opens it, and what the system is told about that. See
//! [`Handles`].

use gpui_kit::App;
use hub_app::{Handed, HandedKind, Handles};
use hub_pages_ui::sections::sections;
use hub_setup::Opens;

use crate::{desk, send_to};

/// Everything that the app opens for other programs.
pub fn all() -> impl Iterator<Item = &'static Handles> {
    sections().flat_map(|section| section.handles)
}

/// The same for the system.
pub fn opens(handles: &Handles) -> impl Iterator<Item = Opens> + use<> {
    let name = handles.name;
    handles.kinds.iter().map(move |kind| match *kind {
        HandedKind::Link(mark) => Opens { mark, is_file: false, name },
        HandedKind::File(mark, name) => Opens { mark, is_file: true, name },
    })
}

pub fn all_opens() -> Vec<Opens> {
    all().flat_map(opens).collect()
}

/// What opens it in the app.
pub fn opener(handed: &Handed) -> Option<&'static Handles> {
    all().find(|handles| handles.kinds.iter().any(|kind| handed.is(*kind)))
}

/// Opens it in the section that it is for.
pub fn open(handed: Handed, cx: &mut App) {
    match (opener(&handed), handed) {
        (Some(handles), handed) => (handles.open)(handed, cx),
        // Somebody chose the app for something that it has no place for. They can still send it.
        (None, Handed::File(file)) => send_to::ask(vec![file], cx),
        (None, Handed::Link(_)) => desk::open_hub(cx),
    }
}
