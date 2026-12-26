//! Private chats and calls aren't in the browser yet, and a video meeting is both. People find out here that they need
//! the app for it.

use gpui_kit::prelude::*;
use gpui_kit::{App, SharedString, Task, Window, div};
use hub_ui::{ActiveStyle, StyledText};
use uuid::Uuid;

/// Whether somebody can add a meeting to an event.
pub fn can_plan() -> bool {
    false
}

pub fn can_join(_: Uuid, _: &App) -> bool {
    false
}

pub fn meet(_: Uuid, _: bool, _: &mut App) {}

pub fn plan_meeting(_: &str, _: &str, _: Option<&[Uuid]>, _: &App) -> Option<Uuid> {
    None
}

/// The chat of the meeting keeps its name and its people until somebody changes the event in the app.
pub fn change_meeting(_: Uuid, _: &str, _: &str, _: Option<&[Uuid]>, _: &App) {}

pub fn meeting_link(_: Uuid, _: bool, _: &mut App) -> Task<Result<String, SharedString>> {
    Task::ready(Err("Open the event in the app to send the meeting link.".into()))
}

#[derive(IntoElement)]
pub struct MeetingLink;

impl MeetingLink {
    #[expect(clippy::unnecessary_wraps, reason = "in the app it depends on who is in the chat")]
    pub fn planned(_: Uuid, _: &App) -> Option<Self> {
        Some(Self)
    }
}

impl RenderOnce for MeetingLink {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        div().text_caption(&style).text_color(style.colors.text_secondary).child("Open the event in the app to join.")
    }
}
