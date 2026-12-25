//! Work in a folder on this computer: the page that the AI makes there, which stands beside the chat, and things to ask
//! for in a new project.

use std::path::{Path, PathBuf};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Pixels, Window, div, px};
use hub_client::protocol::ai::Computer;
use hub_ui::{Beside, Button, Icon};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    hands::{self, Hands},
    page::{LEAST, Page},
    preview::{Closed, Preview},
};

/// How wide the page beside a chat can be.
const NARROWEST: f32 = 400.;
const WIDEST: f32 = 1100.;

impl Page {
    /// Shows the pages that the AI opens, as soon as it does.
    pub(crate) fn follow_the_ai(&mut self, cx: &mut Context<Self>) {
        let mut opened = Hands::of_the_ai(cx).read(cx).works.pages().opened();
        cx.spawn(async move |this, cx| {
            loop {
                let conversation = match opened.recv().await {
                    Ok(conversation) => conversation,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let told = this.update(cx, |this, cx| {
                    // Somebody who has closed it knows where to find it.
                    if !this.unwatched.contains(&conversation) {
                        this.previewed.entry(conversation).or_default();
                    }
                    let open = this.preview.as_ref().filter(|open| open.read(cx).conversation == conversation);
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
        if let Some(id) = self.open_id(cx) {
            self.unwatched.remove(&id);
            self.previewed.insert(id, Some(address));
            cx.notify();
        }
    }

    fn close_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id(cx) {
            self.previewed.remove(&id);
            self.unwatched.insert(id);
            cx.notify();
        }
    }

    /// Shows or closes the page, where there is one.
    pub(crate) fn preview_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let id = self.open_id(cx)?;
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?;
        let is_shown = self.previewed.contains_key(&id);
        let is_open = Hands::of_the_ai(cx).read(cx).works.pages().view(id).is_some();
        if !is_shown && !is_open && !Path::new(&computer.folder).join("index.html").is_file() {
            return None;
        }
        let name = if is_shown { "Hide preview" } else { "Show preview" };
        Some(Button::icon_only("preview", Icon::Eye, name).selected(is_shown).on_click(cx.listener(
            move |this, _, _, cx| {
                if is_shown {
                    return this.close_preview(cx);
                }
                this.unwatched.remove(&id);
                this.previewed.insert(id, (!is_open).then(|| "index.html".into()));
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
        let id = self.open_id(cx);
        let shown = id.filter(|id| self.previewed.contains_key(id)).zip(self.computer(cx));
        if let Some((id, computer)) = &shown {
            let address = self.previewed.get_mut(id).and_then(Option::take);
            match self.preview.as_ref().filter(|open| open.read(cx).conversation == *id).cloned() {
                Some(open) => {
                    if let Some(address) = address {
                        open.update(cx, |open, cx| open.open(address, cx));
                    }
                }
                None => {
                    let folder = PathBuf::from(&computer.folder);
                    let preview = cx.new(|cx| Preview::new(*id, &folder, address, window, cx));
                    cx.subscribe(&preview, |this, _, _: &Closed, cx| this.close_preview(cx)).detach();
                    self.preview = Some(preview);
                }
            }
        }
        let is_resting = self.open().is_some_and(|open| !open.read(cx).is_working());
        if let Some(preview) = self.preview.clone().filter(|_| is_resting) {
            preview.update(cx, Preview::is_theirs);
        }
        // The conversation keeps what it needs, and the page gets the rest.
        let usual = (room.as_f32() - LEAST).clamp(NARROWEST, WIDEST);
        let beside = Beside::new("preview", shown.is_some(), usual, LEAST, room, window, cx);
        if !beside.is_there() && shown.is_none() {
            self.preview = None;
        }
        beside.lay(talk, self.preview.clone(), cx)
    }

    /// Shows the folder itself.
    pub(crate) fn folder_button(&self, cx: &Context<Self>) -> Option<Button> {
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?;
        let folder = PathBuf::from(&computer.folder);
        let button = Button::icon_only("show-folder", Icon::Folder, "Show in folder");
        Some(button.on_click(move |_, _, cx| cx.open_with_system(&folder)))
    }

    /// Something to begin with, which can be said with a click.
    pub(crate) fn things_to_make(&self, computer: &Computer, cx: &mut Context<Self>) -> AnyElement {
        const NEW: [(Icon, &str, &str); 4] = [
            (Icon::Globe, "Web page", "Make a beautiful web page. Ask me first what it's about and who it's for."),
            (Icon::Play, "Game", "Make a small game that we can play on this computer. Suggest three ideas first."),
            (Icon::Settings, "Tool", "Make a small program that saves me time. Ask me which tasks I repeat often."),
            (
                Icon::Named("gift"),
                "Surprise me",
                "Make something small and fun that I wouldn't expect, and show it to me.",
            ),
        ];
        const THERE: [(Icon, &str, &str); 4] = [
            (Icon::Book, "Explain this project", "Explain what this project does, how it's built and how to run it."),
            (Icon::Play, "Run it", "Run this project on this computer, and tell me how to open it."),
            (
                Icon::Search,
                "Find bugs",
                "Look for bugs in this project. Show me the most important ones before you change anything.",
            ),
            (
                Icon::Idea,
                "Suggest improvements",
                "What would improve this project most? Suggest a few things, the best one first.",
            ),
        ];
        // Nothing was said about it, so whether there are files decides. Another computer cannot be asked for that.
        let is_new = hands::is_here(computer, cx) && is_empty(Path::new(&computer.folder));
        let ideas = if is_new { NEW } else { THERE };
        let ideas = ideas.into_iter().map(|(icon, name, words)| self.idea(icon, name, words, cx)).collect::<Vec<_>>();
        div().flex().flex_wrap().gap(px(8.)).children(ideas).into_any_element()
    }
}

fn is_empty(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut files| files.next().is_none())
}

/// A folder of its own among the documents. If there is one with that name already it is meant.
pub(crate) fn new_folder(name: &str) -> std::io::Result<PathBuf> {
    // Windows does not take these, and neither a point at the end.
    let is_bad = |letter: char| letter.is_control() || r#"<>:"/\|?*"#.contains(letter);
    let name: String = name.chars().map(|letter| if is_bad(letter) { ' ' } else { letter }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = match name.trim_matches(['.', ' ']) {
        "" => "New project",
        name => name,
    };
    let documents = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
    let folder = documents.join("Projects").join(name);
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}
