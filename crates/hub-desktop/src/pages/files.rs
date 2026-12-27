use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use hub_app::{Part, Section, Seen, app_id};
use hub_sync::{
    drive::{Drive, Going, Now},
    engine::{Gone, Why},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, on_off, page, row, row_icon};

use crate::drives::{self, Drives};

pub const FILES_HERE: Section =
    Section::new("files-here", "File Explorer", Icon::Folder, |_, cx| cx.new(FilesHere::new).into())
        .seen(Seen::App)
        .setting()
        .also("google drive, dropbox, onedrive, sync folder, hub drive, filutforsker")
        .parts(&[
            Part::of("Show in File Explorer", Icon::Folder),
            Part::of("Available offline", Icon::Folder),
            Part::of("Show in “Send to”", Icon::Folder),
        ])
        .if_possible(Drive::IS_POSSIBLE);

/// The folder in which somebody finds the files of the hub next to everything else on their computer.
struct FilesHere {
    /// Whether the app is in the menu "Send to". Only the installed one can be.
    send_to: Option<bool>,
}

const HOW: [(Icon, &str, &str); 4] = [
    (Icon::Cloud, "Files on demand", "You see all your files, but they only take up space when you open them."),
    (
        Icon::Download,
        "Available offline",
        "Right-click a file or folder and choose “Always keep on this device”. Choose “Free up space” to undo this.",
    ),
    (
        Icon::People,
        "Shared and private folders",
        "Everyone at home can see what is in “Everyone at home”. Only you can see “Private”. Each of your groups has a folder too.",
    ),
    (
        Icon::Shield,
        "Conflicts and deleted files",
        "If two people edit the same file, both versions are kept. Deleted files go to the trash on the hub.",
    ),
];

impl FilesHere {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Drives>(|_, cx| cx.notify()).detach();
        Self { send_to: hub_setup::has_send_to().filter(|_| hub_setup::is_installed()) }
    }

    fn folder(mine: Option<&(std::path::PathBuf, Now)>, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let on = mine.is_some();
        let words: SharedString = match mine {
            None => "Open and save your files from any program on this computer.".into(),
            Some((_, now)) => how_it_does(now),
        };
        let mut actions = Vec::new();
        if let Some((path, _)) = mine {
            let path = path.clone();
            let open = Button::new("open", "Open").on_click(move |_, _, _| drives::open_folder(&path));
            actions.push(open.into_any_element());
        }
        let turn = on_off("folder", "Show in File Explorer", on, cx, |on, _, cx| {
            if on { drives::turn_on(cx) } else { drives::turn_off(cx) }
        });
        actions.push(turn.into_any_element());
        Card::new()
            .flush()
            .child(row(row_icon(Icon::Folder, cx), "Show in File Explorer", words, actions, true, cx))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(style.colors.divider)
                    .text_caption(&style)
                    .child(
                        "While this is on, the app opens without your password on this computer, and anyone using \
                         your Windows account can open your files. The app starts with Windows.",
                    ),
            )
    }

    fn sending(on: bool, cx: &mut Context<Self>) -> Card {
        let turn = cx.listener(|this, on: &bool, _, cx| {
            if let Err(error) = hub_setup::set_send_to(*on, app_id()) {
                tracing::warn!(%error, "the menu \"Send to\" cannot be changed");
            }
            this.send_to = hub_setup::has_send_to();
            cx.notify();
        });
        let turn = on_off("send-to", "Show in “Send to”", on, cx, move |on, window, cx| turn(&on, window, cx));
        Card::new().flush().child(row(
            row_icon(Icon::Send, cx),
            "Show in “Send to”",
            "Right-click files in File Explorer and choose “Send to” to share them in a chat or an email, or ask the \
             assistant about them.",
            vec![turn.into_any_element()],
            true,
            cx,
        ))
    }

    fn notices(now: &Now) -> Vec<Notice> {
        let mut notices = Vec::new();
        if let Going::Broken(why) = &now.going {
            notices.push(
                Notice::new(Tone::Critical, "The folder isn't working")
                    .text(format!("The app will keep trying. Windows says: {why}")),
            );
        }
        if now.going == Going::SignedOut {
            notices.push(
                Notice::new(Tone::Caution, "You've been signed out on this computer")
                    .text("Sign in to resume syncing. Files that haven't been uploaded stay on this computer."),
            );
        }
        notices
    }

    /// So much is gone from the folder that it could be a mistake.
    fn many_deletes(gone: Gone, cx: &mut Context<Self>) -> Card {
        let actions = vec![
            Button::new("bring-back", "Restore")
                .primary()
                .on_click(|_, _, cx| drives::with_mine(cx, Drive::bring_them_back))
                .into_any_element(),
            Button::new("delete", "Delete everywhere")
                .kind(Kind::Danger)
                .on_click(|_, _, cx| drives::with_mine(cx, Drive::delete_them))
                .into_any_element(),
        ];
        let words =
            "They were deleted from the folder. They stay on the hub, for everyone who can see them, until you decide.";
        let title = format!("{} were deleted", drives::how_much(gone));
        Card::new().flush().child(row(row_icon(Icon::Delete, cx), title, words, actions, true, cx))
    }

    fn troubles(now: &Now, cx: &mut Context<Self>) -> Option<Card> {
        let troubles = &now.state.troubles;
        let rows = troubles.iter().take(20).enumerate().map(|(index, problem)| {
            let words = match &problem.why {
                Why::Refused(why) => why.clone(),
                Why::PutBack(why) => format!("Couldn't move it, so it was restored. {why}"),
                Why::Disk(why) => {
                    format!("This file can't be opened right now. Another program may be using it. {why}")
                }
            };
            row(
                row_icon(Icon::Error, cx).text_color(cx.style().colors.critical),
                problem.name.clone(),
                words,
                Vec::new(),
                index == 0,
                cx,
            )
        });
        let rows: Vec<_> = rows.collect();
        let forget = Button::new("forget", "OK").on_click(|_, _, cx| drives::with_mine(cx, Drive::forget_notices));
        let is_told = troubles.iter().any(|problem| matches!(problem.why, Why::PutBack(_)));
        (!troubles.is_empty()).then(|| {
            Card::new()
                .flush()
                .children(rows)
                .when(is_told, |this| this.child(div().flex().justify_end().p(px(12.)).child(forget)))
        })
    }
}

fn how_it_does(now: &Now) -> SharedString {
    match (&now.going, now.state.busy) {
        (Going::Starting, _) => "Setting up…".into(),
        (Going::Away, 0) => "Offline. You can still open files that are on this computer.".into(),
        (Going::Away, _) => "Offline. Your changes will upload when you reconnect.".into(),
        (Going::SignedOut | Going::Broken(_), _) => "Not up to date.".into(),
        (Going::Well, _) if now.state.deletes.is_some() => "Waiting for your decision.".into(),
        (Going::Well, 1) => "Uploading 1 file…".into(),
        (Going::Well, 2..) => format!("Uploading {} files…", now.state.busy).into(),
        (Going::Well, 0) if now.is_settled => "Up to date.".into(),
        (Going::Well, 0) => "Syncing…".into(),
    }
}

impl Render for FilesHere {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let mine = drives::mine(cx);
        let now = mine.as_ref().map(|(_, now)| now);
        let mut how = Card::new().flush();
        for (index, (icon, title, words)) in HOW.into_iter().enumerate() {
            how = how.child(row(row_icon(icon, cx), title, words, Vec::new(), index == 0, cx));
        }
        page(
            "files-here",
            "File Explorer",
            "Your hub's files as a folder in Windows Explorer.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .text_body(&style)
                .children(now.map(Self::notices).unwrap_or_default())
                .children(now.and_then(|now| now.state.deletes).map(|gone| Self::many_deletes(gone, cx)))
                .child(Self::folder(mine.as_ref(), cx))
                .children(now.and_then(|now| Self::troubles(now, cx)))
                .child(how)
                .children(self.send_to.map(|on| Self::sending(on, cx))),
            cx,
        )
    }
}
