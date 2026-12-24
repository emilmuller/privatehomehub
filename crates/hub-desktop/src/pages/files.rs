use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use hub_app::Section;
use hub_sync::{
    drive::{Drive, Going, Now},
    engine::{Gone, Why},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, page, row, switch};

use crate::drives::{self, Drives};

pub const FILES_HERE: Section =
    Section::new("files-here", "Files on this computer", Icon::Folder, |_, cx| cx.new(FilesHere::new).into())
        .setting()
        .if_possible(Drive::IS_POSSIBLE);

/// The folder in which somebody finds the files of the hub next to everything else on their computer.
struct FilesHere;

const HOW: [(Icon, &str, &str); 4] = [
    (
        Icon::Cloud,
        "Files come when you open them",
        "All of them are listed, but they only take up space here once you use them.",
    ),
    (
        Icon::Download,
        "Take some with you",
        "Right-click a file or folder and choose “Always keep on this device”, and it opens without a connection too. \
         “Free up space” does the opposite.",
    ),
    (
        Icon::People,
        "Same folder, same people",
        "What you put in “For everyone” is there for the whole home. “Only me” is yours alone.",
    ),
    (
        Icon::Shield,
        "Nothing gets lost",
        "If two of you change the same file, both versions stay. What you delete is in the trash of the hub.",
    ),
];

impl FilesHere {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Drives>(|_, cx| cx.notify()).detach();
        Self
    }

    fn folder(mine: Option<&(std::path::PathBuf, Now)>, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let on = mine.is_some();
        let words: SharedString = match mine {
            None => "A folder in Explorer with everything from Files, for all your programs.".into(),
            Some((_, now)) => how_it_does(now),
        };
        let mut actions = Vec::new();
        if let Some((path, _)) = mine {
            let path = path.clone();
            let open = Button::new("open", "Open").on_click(move |_, _, _| drives::open_folder(&path));
            actions.push(open.into_any_element());
        }
        let turn = switch("folder", if on { "On" } else { "Off" }, on, cx, |on, _, cx| {
            if on { drives::turn_on(cx) } else { drives::turn_off(cx) }
        });
        actions.push(turn.into_any_element());
        Card::new()
            .flush()
            .child(row(Icon::Folder.size(px(24.)), "Your files in Explorer", words, actions, true, cx))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(style.colors.divider)
                    .text_caption(&style)
                    .child(
                        "While this is on, you get into the app without your password on this computer, and whoever \
                         uses it as you can open your files. The app starts together with the computer.",
                    ),
            )
    }

    fn notices(now: &Now) -> Vec<Notice> {
        let mut notices = Vec::new();
        if let Going::Broken(why) = &now.going {
            notices.push(
                Notice::new(Tone::Critical, "The folder doesn't work right now")
                    .text(format!("It is tried again every now and then. Windows says: {why}")),
            );
        }
        if now.going == Going::SignedOut {
            notices.push(
                Notice::new(Tone::Caution, "This computer was signed out")
                    .text("The folder goes on when you sign in again. What is only here stays here until then."),
            );
        }
        notices
    }

    /// So much is gone from the folder that it could be a mistake.
    fn many_deletes(gone: Gone, cx: &mut Context<Self>) -> Card {
        let actions = vec![
            Button::new("bring-back", "Bring them back")
                .primary()
                .on_click(|_, _, cx| drives::with_mine(cx, Drive::bring_them_back))
                .into_any_element(),
            Button::new("delete", "Delete for everybody")
                .kind(Kind::Danger)
                .on_click(|_, _, cx| drives::with_mine(cx, Drive::delete_them))
                .into_any_element(),
        ];
        let words = "They were deleted from the folder. Until you decide, they are still on the hub.";
        let title = format!("{} are gone from here", drives::how_much(gone));
        Card::new().flush().child(row(Icon::Delete.size(px(24.)), title, words, actions, true, cx))
    }

    fn troubles(now: &Now, cx: &mut Context<Self>) -> Option<Card> {
        let troubles = &now.state.troubles;
        let rows = troubles.iter().take(20).enumerate().map(|(index, problem)| {
            let words = match &problem.why {
                Why::Refused(why) => why.clone(),
                Why::PutBack(why) => format!("It is back where it was. {why}"),
                Why::Disk(why) => format!("It can't be used right now, maybe because a program has it open. {why}"),
            };
            row(Icon::Error.size(px(24.)), problem.name.clone(), words, Vec::new(), index == 0, cx)
        });
        let rows: Vec<_> = rows.collect();
        let forget = Button::new("forget", "Got it").on_click(|_, _, cx| drives::with_mine(cx, Drive::forget_notices));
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
        (Going::Starting, _) => "Getting everything ready…".into(),
        (Going::Away, 0) => "Your hub is out of reach. What is on this computer still opens.".into(),
        (Going::Away, _) => "Your hub is out of reach. Your changes are sent when it is back.".into(),
        (Going::SignedOut | Going::Broken(_), _) => "Not up to date at the moment.".into(),
        (Going::Well, _) if now.state.deletes.is_some() => "Waiting for your answer.".into(),
        (Going::Well, 1) => "Sending one file…".into(),
        (Going::Well, 2..) => format!("Sending {} files…", now.state.busy).into(),
        (Going::Well, 0) if now.is_settled => "Everything is up to date.".into(),
        (Going::Well, 0) => "Catching up…".into(),
    }
}

impl Render for FilesHere {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let mine = drives::mine(cx);
        let now = mine.as_ref().map(|(_, now)| now);
        let mut how = Card::new().flush();
        for (index, (icon, title, words)) in HOW.into_iter().enumerate() {
            how = how.child(row(icon.size(px(24.)), title, words, Vec::new(), index == 0, cx));
        }
        page(
            "files-here",
            "Files on this computer",
            "The files of your hub, as a folder like any other.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .text_body(&style)
                .children(now.map(Self::notices).unwrap_or_default())
                .children(now.and_then(|now| now.state.deletes).map(|gone| Self::many_deletes(gone, cx)))
                .child(Self::folder(mine.as_ref(), cx))
                .children(now.and_then(|now| Self::troubles(now, cx)))
                .child(how),
            cx,
        )
    }
}
