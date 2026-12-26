//! Everything about one computer: who can use it, in which folders the assistant works there and how freely, what it does
//! there right now, and what the computer can do. It has a window of its own, so that the page behind it stays as it is.

use std::io;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Loaded, faces, visible_to};
use hub_client::protocol::{
    Audience,
    ai::{
        Freedom,
        computers::{Ask, ChosenFolder, KnownComputer, UsedNow},
    },
};
use hub_local::Folders;
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Choice, FormGroup, Icon, Kind, Notice, Picked, StyledText, Tone,
    close_dialog, dialog_buttons, dialog_content, form_row, form_words, menu, open_one_beside, pt, smooth, switch,
};
use hub_views::{
    chat::first_name,
    conversations::{FREEDOMS, freedom_in_words, programs_in_short},
};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::{EVERY_CHAT, SHARE, WHO, act, name_of, offered, offers, open_to, state, why_only_its_owner};
use crate::{
    assistant::Assistant,
    hands::{self, Hands},
    page,
};

/// Opens the window with everything about a computer.
pub fn open(computer: Uuid, name: SharedString, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Details::new(computer, window, cx));
    open_one_beside(format!("computer-{computer}"), name, px(560.), make, window, cx);
}

struct Details {
    id: Uuid,
    assistant: Entity<Assistant>,
    /// How it was when its folders were asked for.
    known: Option<KnownComputer>,
    folders: Loaded<Vec<ChosenFolder>>,
    trouble: Option<SharedString>,
}

impl Details {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        cx.observe_in(&assistant, window, |this, _, window, cx| this.look(window, cx)).detach();
        let known = assistant.read(cx).computer(id).cloned();
        let mut this = Self { id, assistant, known, folders: Loaded::Loading, trouble: None };
        this.load_folders(cx);
        this
    }

    fn is_here(&self, cx: &App) -> bool {
        self.id == hands::here(cx)
    }

    /// Somebody may change it anywhere else, or remove it.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let assistant = self.assistant.read(cx);
        let now = assistant.computer(self.id).cloned();
        if now.is_none() && assistant.computers().ready().is_some() {
            return close_dialog(window, cx);
        }
        if now != self.known {
            self.known = now;
            self.load_folders(cx);
        }
        cx.notify();
    }

    fn load_folders(&mut self, cx: &mut Context<Self>) {
        // What was there before stays in view.
        if !self.known.as_ref().is_some_and(|known| known.is_on) && !self.is_here(cx) {
            return;
        }
        let folders = hands::ask::<Vec<ChosenFolder>>(self.id, Ask::ChosenFolders, cx);
        cx.spawn(async move |this, cx| {
            let folders = folders.await;
            this.update(cx, |this, cx| {
                this.folders = folders.map_or_else(Loaded::Failed, Loaded::Ready);
                cx.notify();
            })
        })
        .detach();
    }

    /// Asks the computer for something that changes its folders, and shows what came of it.
    fn ask<T: DeserializeOwned + Send + 'static>(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.trouble = None;
        let done = hands::ask::<T>(self.id, ask, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.trouble = done.err();
                this.load_folders(cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = hands::pick_folder(self.id, window, cx);
        cx.spawn(async move |this, cx| {
            let Some(folder) = picked.await else { return };
            let _ = this.update(cx, |this, cx| this.ask::<Freedom>(Ask::UseFolder { folder, freedom: None }, cx));
        })
        .detach();
    }

    fn set(&mut self, folder: &str, freedom: Freedom, cx: &mut Context<Self>) {
        if let Some(known) = self.folders.ready_mut().and_then(|all| all.iter_mut().find(|one| one.folder == folder)) {
            known.freedom = freedom;
        }
        self.ask::<Freedom>(Ask::UseFolder { folder: folder.into(), freedom: Some(freedom) }, cx);
    }

    fn forget(&mut self, folder: String, cx: &mut Context<Self>) {
        if let Some(all) = self.folders.ready_mut() {
            all.retain(|one| one.folder != folder);
        }
        self.ask::<()>(Ask::ForgetFolder { folder }, cx);
    }

    /// Only for somebody who sits at this computer.
    fn change(&mut self, act: impl FnOnce(&Folders) -> io::Result<()>, cx: &mut Context<Self>) {
        let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
        let trouble = act(&folders).err();
        self.trouble = trouble.map(|error| format!("Couldn't save this setting: {error}").into());
        cx.notify();
    }

    // What there is to see

    /// Its name is above, in the title of the window.
    fn head(&self, computer: &KnownComputer, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let color = if computer.is_on { c.accent_text } else { c.text_tertiary };
        let here = self.is_here(cx).then(|| "This computer".to_owned());
        let system = Some(computer.about.system.clone()).filter(|system| !system.is_empty());
        let words = here.into_iter().chain(system).collect::<Vec<_>>().join(" · ");
        let sign = div()
            .size(px(44.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(11.))
            .bg(color.opacity(0.12))
            .child(Icon::Laptop.size(px(24.)).text_color(color));
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(sign)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).text_as_large_as(pt(16.)).truncate().child(state(computer)))
                    .child(div().text_caption(&style).child(words)),
            )
            .into_any_element()
    }

    /// Who can use it, and what that means for everybody.
    fn sharing(&self, computer: &KnownComputer, cx: &App) -> AnyElement {
        if let Some(by) = computer.lent_by {
            let who = name_of(by, cx);
            let short = first_name(&who);
            let words = format!(
                "Your assistant works there in a separate space. It can't get to {short}'s files, and programs only run in \
                 a sandbox. {short} owns the computer and can open what is saved in your space, so your assistant asks \
                 before it saves something private there."
            );
            let who = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(Avatar::new(who.clone()).of(Some(by)).size(px(20.)))
                .child(who);
            return FormGroup::new()
                .child(div().w_full().child(form_row("Shared by", who, cx)).child(form_words(words, cx)))
                .into_any_element();
        }
        if let Some(why) = why_only_its_owner(computer, cx) {
            let row = form_row(WHO, "Only you", cx);
            return FormGroup::new().child(div().w_full().child(row).child(form_words(why, cx))).into_any_element();
        }
        let known = computer.clone();
        let choice = visible_to("open-to", computer.open_to, cx, move |to, _, cx| open_to(&known, to, cx)).label(WHO);
        let runs = match (computer.about.has_sandbox_for_commands, computer.about.has_sandbox) {
            (true, _) => "Programs they run stay in a sandbox.",
            (false, true) => {
                "They can run Python there, but no other programs, because this computer has no sandbox for them."
            }
            (false, false) => "They can't run programs there, because this computer has no sandbox for them.",
        };
        let words = match computer.open_to {
            Audience::Private => "Only your assistant can work on this computer.".to_owned(),
            _ => format!(
                "Everyone gets a separate space for their files, and nobody can get to yours. {runs} You see who uses \
                 it, and you can open the files in their spaces."
            ),
        };
        let people = faces(computer.open_to, 22., cx.style().colors.card, cx)
            .map(|faces| div().flex().px(CARD_EDGE).pb(px(9.)).child(faces));
        FormGroup::new()
            .child(div().w_full().child(choice).child(form_words(words, cx)).children(people))
            .into_any_element()
    }

    /// When the assistant works there by itself. That can only be changed on the computer itself.
    fn use_of_it(&self, computer: &KnownComputer, cx: &mut Context<Self>) -> Option<AnyElement> {
        if computer.lent_by.is_some() {
            return None;
        }
        let every_chat_words = "Creates files and runs Python in any chat, in a separate folder for each. The \
                                assistant asks before it runs a command that changes something.";
        let share_words = "Lets you select folders on this computer from any device you're signed in to, and the \
                           assistant work in them.";
        let row =
            |row: AnyElement, words: &'static str, cx: &App| div().w_full().child(row).child(form_words(words, cx));
        let (every_chat, share) = match self.is_here(cx) {
            true => {
                let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
                let this = cx.weak_entity();
                let every_chat = switch("every-chat", EVERY_CHAT, folders.is_for_every_chat(), cx, move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| this.change(|folders| folders.let_every_chat(on), cx));
                });
                let this = cx.weak_entity();
                let share = switch("share", SHARE, folders.is_shared(), cx, move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| this.change(|folders| folders.share(on), cx));
                });
                (every_chat.into_any_element(), share.into_any_element())
            }
            false => {
                let on_off = |on: bool| if on { "On" } else { "Off" };
                let every_chat = form_row(EVERY_CHAT, on_off(computer.about.is_for_every_chat), cx);
                (
                    every_chat.into_any_element(),
                    form_row(SHARE, on_off(computer.about.is_shared), cx).into_any_element(),
                )
            }
        };
        let note = (!self.is_here(cx) && !computer.is_helper).then_some("You can change these on that computer.");
        let group = FormGroup::new().title("Availability").child(row(every_chat, every_chat_words, cx)).child(row(
            share,
            share_words,
            cx,
        ));
        Some(match note {
            Some(note) => group.note(note).into_any_element(),
            None => group.into_any_element(),
        })
    }

    /// The folders that somebody has chosen, with how freely the assistant works in each.
    fn folders(&self, computer: &KnownComputer, cx: &mut Context<Self>) -> AnyElement {
        let is_on = computer.is_on || self.is_here(cx);
        let may_choose = is_on && (self.is_here(cx) || computer.about.is_shared);
        let rows = match &self.folders {
            _ if !is_on => vec![note("You can see its folders when it's on.", cx)],
            Loaded::Loading => vec![note("Loading…", cx)],
            Loaded::Failed(why) => vec![note(why.clone(), cx)],
            Loaded::Ready(all) if all.is_empty() => vec![note("No folders selected.", cx)],
            Loaded::Ready(all) => {
                let all = all.clone();
                all.iter().enumerate().map(|(at, one)| self.folder(at, one, computer, may_choose, cx)).collect()
            }
        };
        let add = may_choose.then(|| {
            Button::new("add-folder", "Add folder")
                .small()
                .icon(Icon::Named("folder-add"))
                .on_click(cx.listener(|this, _, window, cx| this.add_folder(window, cx)))
        });
        let words = "Your assistant can also work in these, besides the folder it creates for each chat.";
        let group = FormGroup::new().title("Folders").note(words).children(rows);
        match add {
            Some(add) => group.aside(add).into_any_element(),
            None => group.into_any_element(),
        }
    }

    fn folder(
        &self,
        at: usize,
        one: &ChosenFolder,
        computer: &KnownComputer,
        may_choose: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let has_sandbox = computer.about.has_sandbox_for_commands;
        // How far it goes on the computer of somebody else is up to them.
        let lent = computer.lent_by.is_some();
        let all: Vec<_> = FREEDOMS.into_iter().filter(|one| !lent || *one != Freedom::Everything).collect();
        let options = all.iter().map(|freedom| {
            let (name, note) = freedom_in_words(*freedom, has_sandbox);
            Picked::from(name).note(note)
        });
        let now = all.iter().position(|freedom| *freedom == one.freedom);
        let how = may_choose.then(|| {
            let (this, folder, all) = (cx.weak_entity(), one.folder.clone(), all.clone());
            Choice::new(("freedom", at), options.collect(), now).on_pick(move |picked, _, cx| {
                let _ = this.update(cx, |this, cx| this.set(&folder, all[picked], cx));
            })
        });
        let folder = one.folder.clone();
        let remove = Button::icon_only(("forget", at), Icon::Close, "Remove from this list")
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _, _, cx| this.forget(folder.clone(), cx)));
        div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(12.))
            .px(CARD_EDGE)
            .py(px(7.))
            .child(Icon::Folder.size(px(18.)).flex_none().text_color(style.colors.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(hands::name(&one.folder)))
                    .child(
                        div()
                            .text_caption(&style)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .child(SharedString::from(&one.folder)),
                    ),
            )
            .children(how)
            .child(remove)
            .into_any_element()
    }

    /// What it is used for right now. Of others, people only see who it is.
    fn used(&self, computer: &KnownComputer, cx: &App) -> Option<AnyElement> {
        if computer.used_now.is_empty() {
            return None;
        }
        let rows = computer.used_now.iter().enumerate().map(|(at, used)| used_row(at, used, cx));
        Some(FormGroup::new().title("In use now").children(rows.collect::<Vec<_>>()).into_any_element())
    }

    fn about(&self, computer: &KnownComputer, cx: &App) -> Option<AnyElement> {
        let about = &computer.about;
        let sandbox = match (about.has_sandbox_for_commands, about.has_sandbox) {
            (true, _) => "Python and commands",
            (false, true) => "Python only",
            (false, false) => "Not available",
        };
        let programs = programs_in_short(&about.programs);
        let rows = [
            ("Hardware", about.strength().unwrap_or_default()),
            ("Programs", programs),
            ("Sandbox", sandbox.to_owned()),
        ];
        // One that never was on hasn't said anything.
        if about.system.is_empty() {
            return None;
        }
        let rows = rows.into_iter().filter(|(_, value)| !value.is_empty());
        let rows = rows.map(|(name, value)| form_row(name, div().text_right().child(value), cx));
        Some(FormGroup::new().title("About this computer").children(rows.collect::<Vec<_>>()).into_any_element())
    }

    fn buttons(&self, computer: &KnownComputer, cx: &mut Context<Self>) -> AnyElement {
        let menu = (!offered(computer, cx).is_empty()).then(|| {
            let more = Button::new("more", "More").kind(Kind::Subtle).opens_menu();
            let known = computer.clone();
            menu("more-menu", more, Anchor::BottomLeft, offers(computer, cx), move |index, window, cx| {
                act(&known, index, window, cx);
            })
            .into_any_element()
        });
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        dialog_buttons(done, div(), menu, cx).into_any_element()
    }
}

fn note(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .px(CARD_EDGE)
        .py(px(10.))
        .text_body(&style)
        .text_color(style.colors.text_secondary)
        .child(words.into())
        .into_any_element()
}

fn used_row(at: usize, used: &UsedNow, cx: &App) -> AnyElement {
    let style = cx.style();
    let line = div().id(("used", at)).flex().items_center().w_full().gap(px(10.)).px(CARD_EDGE).py(px(9.));
    let line = line.text_body(&style);
    match (used.person, used.conversation) {
        (Some(person), _) => {
            let name = name_of(person, cx);
            line.child(Avatar::new(name.clone()).of(Some(person)).size(px(20.))).child(name).into_any_element()
        }
        (None, Some(chat)) => line
            .child(Icon::Assistant.size(px(18.)).flex_none().text_color(style.colors.accent_text))
            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(&used.title)))
            .child(Button::new(("open-chat", at), "Open chat").small().on_click(move |_, _, cx| page::show(chat, cx)))
            .into_any_element(),
        (None, None) => line.child(SharedString::from(&used.title)).into_any_element(),
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(computer) = self.known.clone() else { return div().into_any_element() };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.head(&computer, cx))
            .child(self.sharing(&computer, cx))
            .child(smooth("used").in_gap(px(16.)).children(self.used(&computer, cx)))
            .child(self.folders(&computer, cx))
            .children(self.use_of_it(&computer, cx))
            .children(self.about(&computer, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(&computer, cx))
            .into_any_element()
    }
}
