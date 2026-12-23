//! Which calendars somebody has ticked. Everybody who uses this computer has their own, and it stays on this computer.

use std::{collections::HashMap, fs, path::PathBuf};

use gpui_kit::{App, Context, Entity};
use hub_app::{Account, keep};
use hub_client::protocol::calendar::{Calendar, CalendarContent};
use uuid::Uuid;

/// Only what somebody has decided. Everything else is as usual.
pub struct Ticks(HashMap<Uuid, bool>);

impl Ticks {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let read = || serde_json::from_slice(&fs::read(file(cx)?).ok()?).ok();
            Self(read().unwrap_or_default())
        })
    }

    pub fn is_on(&self, calendar: &Calendar) -> bool {
        self.0.get(&calendar.id).copied().unwrap_or_else(|| usually_on(calendar))
    }

    pub fn set(&mut self, calendar: Uuid, on: bool, cx: &mut Context<Self>) {
        self.0.insert(calendar, on);
        cx.notify();
        let (Some(file), Ok(json)) = (file(cx), serde_json::to_vec(&self.0)) else { return };
        let saved = fs::create_dir_all(file.parent().expect("it is in the folder of the app"));
        if let Err(error) = saved.and_then(|()| fs::write(&file, json)) {
            tracing::warn!(%error, "which calendars are ticked could not be kept");
        }
    }
}

/// Photos change how the whole calendar looks, so they wait until somebody wants them.
fn usually_on(calendar: &Calendar) -> bool {
    !matches!(&calendar.details.content, CalendarContent::Provided { by, .. } if by == "photos")
}

fn file(cx: &App) -> Option<PathBuf> {
    let user = cx.global::<Account>().me.user_id;
    Some(hub_app::folder()?.join(format!("calendars-{user}.json")))
}
