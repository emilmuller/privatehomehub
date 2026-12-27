//! The page that the AI makes in a folder, which stands beside the chat.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, Pixels, Window};
use hub_ui::{Beside, Button, Icon};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::{
    pages,
    preview::{Closed, Preview},
};
use crate::{
    hands,
    page::{LEAST, Page},
};

/// How wide the page beside a chat can be.
const NARROWEST: f32 = 400.;
const WIDEST: f32 = 1100.;

#[derive(Default)]
pub struct Previews {
    /// The page that the AI makes in the open chat.
    open: Option<Entity<Preview>>,
    /// The chats whose pages the person wants to see, and an address to open there.
    shown: HashMap<Uuid, Option<String>>,
    /// Those where they have closed it, so that it does not come back by itself.
    closed: HashSet<Uuid>,
}

impl Page {
    /// Shows the pages that the AI opens, as soon as it does.
    pub(crate) fn follow_the_ai(&mut self, cx: &mut Context<Self>) {
        let mut opened = pages(cx).opened();
        cx.spawn(async move |this, cx| {
            loop {
                let conversation = match opened.recv().await {
                    Ok(conversation) => conversation,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let told = this.update(cx, |this, cx| {
                    // Somebody who has closed it knows where to find it.
                    if !this.previews.closed.contains(&conversation) {
                        this.previews.shown.entry(conversation).or_default();
                    }
                    let open = this.previews.open.as_ref().filter(|open| open.read(cx).conversation == conversation);
                    if let Some(open) = open.cloned() {
                        open.update(cx, Preview::come_back);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub(crate) fn show_page(&mut self, address: String, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id() {
            self.previews.closed.remove(&id);
            self.previews.shown.insert(id, Some(address));
            cx.notify();
        }
    }

    fn close_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id() {
            self.previews.shown.remove(&id);
            self.previews.closed.insert(id);
            cx.notify();
        }
    }

    /// Shows or closes the page, where there is one.
    pub(crate) fn preview_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let id = self.open_id()?;
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?;
        let is_shown = self.previews.shown.contains_key(&id) && !self.shows_helpers();
        let is_open = pages(cx).view(id).is_some();
        if !is_shown && !is_open && !Path::new(&computer.folder).join("index.html").is_file() {
            return None;
        }
        let name = if is_shown { "Hide preview" } else { "Show preview" };
        Some(Button::icon_only("preview", Icon::Eye, name).selected(is_shown).on_click(cx.listener(
            move |this, _, _, cx| {
                if is_shown {
                    return this.close_preview(cx);
                }
                this.hide_helpers(cx);
                this.previews.closed.remove(&id);
                this.previews.shown.insert(id, (!is_open).then(|| "index.html".into()));
                cx.notify();
            },
        )))
    }

    /// Puts the page that the AI makes beside the conversation.
    pub(crate) fn with_preview(
        &mut self,
        talk: AnyElement,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = self.open_id();
        // There is room for one of them beside the chat.
        let is_there = !self.shows_helpers();
        let shown = id.filter(|id| is_there && self.previews.shown.contains_key(id)).zip(self.computer(cx));
        if let Some((id, computer)) = &shown {
            let address = self.previews.shown.get_mut(id).and_then(Option::take);
            match self.previews.open.as_ref().filter(|open| open.read(cx).conversation == *id).cloned() {
                Some(open) => {
                    if let Some(address) = address {
                        open.update(cx, |open, cx| open.open(address, cx));
                    }
                }
                None => {
                    let folder = PathBuf::from(&computer.folder);
                    let preview = cx.new(|cx| Preview::new(*id, &folder, address, window, cx));
                    cx.subscribe(&preview, |this, _, _: &Closed, cx| this.close_preview(cx)).detach();
                    self.previews.open = Some(preview);
                }
            }
        }
        let is_resting = self.shows().is_some_and(|chat| !chat.is_working);
        if let Some(preview) = self.previews.open.clone().filter(|_| is_resting) {
            preview.update(cx, Preview::is_theirs);
        }
        // The conversation keeps what it needs, and the page gets the rest.
        let usual = (room.as_f32() - LEAST).clamp(NARROWEST, WIDEST);
        let beside = Beside::new("preview", shown.is_some(), usual, LEAST, room, window, cx);
        if !beside.is_there() && shown.is_none() {
            self.previews.open = None;
        }
        beside.lay(talk, self.previews.open.clone())
    }
}
