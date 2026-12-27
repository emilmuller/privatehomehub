//! What stands for the parts of a conversation in this app: icons for what the assistant does, and pictures.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Weak},
};

use gpui_kit::{Image, ImageFormat};
use hub_ui::{Icon, Mood};
use hub_views::conversation::{Doing, Shot, StepKind};

/// How the icon of the assistant moves, and how many letters there are.
pub fn mood((doing, letters): (Doing, usize)) -> (Mood, usize) {
    let mood = match doing {
        Doing::Nothing => Mood::Resting,
        Doing::Listening => Mood::Listening,
        Doing::Thinking => Mood::Thinking,
        Doing::Speaking => Mood::Speaking,
    };
    (mood, letters)
}

pub fn icon_of(kind: StepKind) -> Icon {
    match kind {
        StepKind::Thinking => Icon::Idea,
        StepKind::Data => Icon::Table,
        StepKind::Web | StepKind::Browser => Icon::Globe,
        StepKind::Knowledge => Icon::Book,
        StepKind::Computer => Icon::Laptop,
        StepKind::Calendar => Icon::Calendar,
        StepKind::Time => Icon::Clock,
        StepKind::Screen => Icon::Named("layout-grid"),
        StepKind::Helper => Icon::People,
        StepKind::Showing => Icon::Named("chart"),
        StepKind::Search => Icon::Search,
        StepKind::Mail => Icon::Named("mail"),
        StepKind::Chats => Icon::Named("messages"),
        StepKind::Files => Icon::File,
        StepKind::Places => Icon::Place,
        StepKind::Devices => Icon::Named("smart-home"),
        StepKind::Plugins => Icon::Named("puzzle"),
        StepKind::Projects => Icon::Folder,
        StepKind::ToDos => Icon::Named("chores"),
        StepKind::Plan => Icon::Named("checklist"),
        StepKind::Undo => Icon::Undo,
        StepKind::Other => Icon::Named("tools"),
    }
}

/// GPUI knows a picture by its bytes and would go through all of them again for every frame.
type Pictures = HashMap<*const u8, (Weak<[u8]>, Arc<Image>)>;

thread_local! {
    static PICTURES: RefCell<Pictures> = RefCell::default();
}

/// The same one every time, for as long as the conversation has it. `None` if it is of a kind that GPUI can't draw.
pub fn picture(shot: &Shot) -> Option<Arc<Image>> {
    PICTURES.with_borrow_mut(|pictures| {
        let key = shot.bytes.as_ptr();
        let known = pictures.get(&key).filter(|(bytes, _)| bytes.strong_count() > 0);
        if let Some((_, picture)) = known {
            return Some(picture.clone());
        }
        pictures.retain(|_, (bytes, _)| bytes.strong_count() > 0);
        let format = ImageFormat::from_mime_type(&shot.media_type)?;
        let picture = Arc::new(Image::from_bytes(format, shot.bytes.to_vec()));
        pictures.insert(key, (Arc::downgrade(&shot.bytes), picture.clone()));
        Some(picture)
    })
}
