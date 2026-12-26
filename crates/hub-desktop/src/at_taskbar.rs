//! The field on the taskbar of Windows that opens [the assistant](crate::assistant_panel) over whatever program somebody
//! uses. It is there while somebody is signed in. Everyone who uses this computer has it or not.

use std::{fs, io, path::PathBuf};

use gpui_kit::{App, BorrowAppContext, Global, Subscription};
use hub_app::Account;
use hub_chat_ui::{at_field, when_at_field};
use hub_ui::{Effects, FieldDeed, FieldLook, TaskbarField, effects_anywhere, when_effects_change};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::{assistant_panel, floating::Stand, quick_add};

/// What a click with the right button offers, and what it does.
const MENU: [(&str, fn(&mut App)); 3] = [
    ("Open assistant", |cx| hub_chat_ui::begin(None, cx)),
    ("Quick add", quick_add::open),
    ("Hide from taskbar", |cx| turn(false, cx)),
];

/// What this computer keeps of it.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    assistant: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self { assistant: true }
    }
}

pub struct AtTaskbar {
    pub is_on: bool,
    field: Option<TaskbarField>,
    look: Option<FieldLook>,
    /// Changes the look with the effects of the app.
    _effects: Subscription,
    tell: UnboundedSender<FieldDeed>,
}

impl Global for AtTaskbar {}

/// Whether the taskbar of this system can have it.
pub fn is_possible() -> bool {
    TaskbarField::is_possible()
}

pub fn init(cx: &mut App) {
    let (tell, mut told) = unbounded_channel();
    let kept: Kept = file().and_then(|file| serde_json::from_slice(&fs::read(file).ok()?).ok()).unwrap_or_default();
    let _effects = when_effects_change(show, cx);
    cx.set_global(AtTaskbar { is_on: kept.assistant, field: None, look: None, _effects, tell });
    cx.spawn(async move |cx| {
        while let Some(deed) = told.recv().await {
            cx.update(|cx| match deed {
                FieldDeed::Clicked(place, pressed) => assistant_panel::open_at(Stand::At { place, pressed }, cx),
                FieldDeed::Chosen(entry) => {
                    if let Some((_, does)) = MENU.get(entry) {
                        does(cx);
                    }
                }
            });
        }
    })
    .detach();
}

/// Somebody is in.
pub fn start(cx: &mut App) {
    if is_possible() {
        when_at_field(show, cx);
        show(cx);
    }
}

/// Nobody is in any more.
pub fn stop(cx: &mut App) {
    let here = cx.global_mut::<AtTaskbar>();
    (here.field, here.look) = (None, None);
}

pub fn turn(on: bool, cx: &mut App) {
    cx.update_global::<AtTaskbar, _>(|here, _| here.is_on = on);
    if on {
        show(cx)
    } else {
        stop(cx)
    }
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(&Kept { assistant: on })?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "whether the assistant is on the taskbar could not be saved");
    }
}

/// Puts it there, or lets it say what is going on now.
fn show(cx: &mut App) {
    if !is_possible() || !cx.global::<AtTaskbar>().is_on || !Account::is_in(cx) {
        return;
    }
    let says = at_field(cx);
    let look = FieldLook {
        words: says.words.into(),
        mood: says.mood,
        // Every picture of it is work for the processor.
        is_still: cx.reduce_motion() || effects_anywhere(cx) != Effects::All,
        calls: says.waits,
    };
    let painter = cx.svg_renderer();
    let here = cx.global_mut::<AtTaskbar>();
    if here.look.as_ref() == Some(&look) {
        return;
    }
    here.look = Some(look.clone());
    match &here.field {
        Some(field) => field.set(look),
        None => {
            let tell = here.tell.clone();
            let menu = MENU.iter().map(|(name, _)| (*name).to_owned()).collect();
            let does = move |deed| {
                let _ = tell.send(deed);
            };
            here.field = TaskbarField::show(look, menu, painter, does);
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(hub_app::folder()?.join("taskbar.json"))
}
