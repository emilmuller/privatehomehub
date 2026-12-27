//! The dialog where somebody looks for a skill, from wherever the skills are. What they choose shows in the same dialog.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Offer, ask_file, failure, online};
use hub_client::protocol::skills::Package;
use hub_ui::{Asked, Button, Icon, Notice, Tone, close_dialog, dialog_buttons, dialog_content, open_dialog, smooth};

use crate::{
    add::Add,
    finder::{Chosen, Finder, Found, Hit},
    package::{Review, WIDTH},
};

/// What the hub can open.
const FILES: Offer = Offer("Skills and instructions", &["skill", "zip", "md", "mdc"]);
/// The hub takes no more than this.
const LARGEST: u64 = 64 * 1024 * 1024;

struct Start {
    finder: Entity<Finder>,
    /// What comes after that.
    next: Option<AnyView>,
    is_opening: bool,
    trouble: Option<SharedString>,
}

/// Asks where the skill is, shows it and adds it.
pub fn add_skill(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        let start = cx.new(|cx| Start::new(window, cx));
        let focus = start.read(cx).finder.read(cx).focus(cx);
        Asked::focused(start, focus)
    };
    open_dialog("Add skill", px(WIDTH), make, window, cx);
}

/// Shows one that the hub has already found, before somebody adds it.
pub fn review_skill(package: Package, window: &mut Window, cx: &mut App) {
    let make = |_: &mut Window, cx: &mut App| cx.new(|cx| Review::new(package, cx));
    open_dialog("Add skill", px(WIDTH), make, window, cx);
}

impl Start {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let finder = cx.new(|cx| Finder::for_skills(window, cx));
        cx.subscribe_in(&finder, window, |this, _, Chosen(hit): &Chosen, window, cx| match hit.clone() {
            Hit::Found(Found::Package(package)) => this.review(*package, cx),
            Hit::Found(Found::Server(offer)) => {
                this.next = Some(cx.new(|cx| Add::new(*offer, window, cx)).into());
                cx.notify();
            }
            Hit::Found(Found::Lead(_)) | Hit::Other(_) => {}
        })
        .detach();
        Self { finder, next: None, is_opening: false, trouble: None }
    }

    fn review(&mut self, package: Package, cx: &mut Context<Self>) {
        self.next = Some(cx.new(|cx| Review::new(package, cx)).into());
        cx.notify();
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        let asked = ask_file("Choose a skill", Some(FILES), window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = asked.await else { return };
            let _ = this.update(cx, |this, cx| this.open(path, cx));
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = cx.background_executor().spawn(async move {
            let is_small = std::fs::metadata(&path).is_ok_and(|about| about.len() <= LARGEST);
            is_small.then(|| std::fs::read(&path).ok()).flatten()
        });
        self.is_opening = true;
        cx.spawn(async move |this, cx| {
            let bytes = read.await;
            let call = this.update(cx, |_, cx| {
                bytes.map(|bytes| online(cx, async move { session.open_package(&name, bytes).await }))
            });
            let Ok(call) = call else { return };
            let answer = match call {
                Some(call) => Some(call.await),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.is_opening = false;
                match answer {
                    Some(Ok(package)) => this.review(package, cx),
                    Some(Err(error)) => this.trouble = Some(failure(&error, cx)),
                    None => this.trouble = Some("This file can't be opened or is too large.".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Start {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(next) = &self.next {
            return div().child(next.clone()).into_any_element();
        }
        let file = Button::new("file", "Choose file")
            .icon(Icon::Folder)
            .busy(self.is_opening)
            .on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content(self.finder.clone(), window, cx))
            .child(smooth("trouble").children(trouble))
            .child(dialog_buttons(cancel, div(), Some(file.into_any_element()), cx))
            .into_any_element()
    }
}
