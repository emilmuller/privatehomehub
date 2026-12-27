//! Sends files that the hub has to a chat, by email or to the assistant, from wherever somebody sees them.
//!
//! [`share`](crate::share) is about who can see something where it is. This is for whoever wants to give somebody a photo
//! now. Nothing is sent before they have seen it in the chat or the email.

use gpui_kit::{App, Global};

use crate::DraggedFiles;

/// Asks where they should go. The app sets this, if it can.
pub struct SendFiles(pub fn(DraggedFiles, &mut App));

impl Global for SendFiles {}

pub fn can_send_files(cx: &App) -> bool {
    cx.has_global::<SendFiles>()
}

/// Asks where these should go. Folders stay behind.
pub fn send_files(files: DraggedFiles, cx: &mut App) {
    if let Some(SendFiles(ask)) = cx.try_global::<SendFiles>() {
        ask(files, cx);
    }
}
