//! What `this_computer` is in a browser: nothing that the AI could work on, because a page gets to no folders and no
//! programs. No conversation works on it, so what goes on in a folder never happens here.

use std::{
    io::{self, ErrorKind},
    path::Path,
};

use gpui_kit::{AnyElement, App, Context, Div, Pixels, SharedString, Task, Window};
use hub_client::protocol::ai::{Computer, Freedom, computers::Ask};
use hub_ui::{Beside, Button};
use uuid::Uuid;

use crate::{
    computers::Use,
    page::{LEAST, Page},
};

/// Whether the AI can work on what the app runs on.
pub const IS_FOR_THE_AI: bool = false;

pub fn start(_: &mut App) {}

pub fn ask<T: 'static>(_: Ask, _: &mut App) -> Task<Result<T, SharedString>> {
    Task::ready(Err("Open the app on this computer to work with its folders.".into()))
}

pub fn with_folder(device_id: Uuid, folder: String, freedom: Freedom) -> Computer {
    Computer { device_id, name: "Another computer".into(), folder, platform: String::new(), freedom, is_own: false }
}

pub fn pick_folder(_: &'static str, _: &mut Window, _: &mut App) -> Task<Option<String>> {
    Task::ready(None)
}

pub fn show_folder(_: &Computer, _: &App) {}

pub fn names(_: &Path) -> Vec<String> {
    Vec::new()
}

pub fn is_on(_: Use, _: &mut App) -> bool {
    false
}

pub fn turn(_: Use, _: bool, _: &mut App) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// The programs of this computer can't be started from a page.
pub enum CodeEditor {}

pub fn code_editor() -> Option<&'static CodeEditor> {
    None
}

impl CodeEditor {
    pub fn name(&self) -> &'static str {
        match *self {}
    }

    pub fn open(&self, _: &Path, _: usize) -> io::Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

/// The AI opens its pages in a browser of its own.
#[derive(Default)]
pub struct Previews;

impl Page {
    pub(crate) fn follow_the_ai(&mut self, _: &mut Context<Self>) {}

    pub(crate) fn show_page(&mut self, _: String, _: &mut Context<Self>) {}

    pub(crate) fn preview_button(&self, _: &mut Context<Self>) -> Option<Button> {
        None
    }

    pub(crate) fn with_preview(
        &mut self,
        talk: AnyElement,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        Beside::new("preview", false, LEAST, LEAST, room, window, cx).lay(talk, None::<AnyElement>)
    }
}
