//! What is in the files somebody chose, before anything happens with it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, SharedString, div, px};
use hub_app::words;
use hub_client::protocol::Audience;
use hub_import::{Chat, Choices, Data, Found, Unreadable};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Icon, Kind, Notice, Picked, StyledText, Tone, motion::Appears, row, smooth,
    switch,
};

use crate::importer::{Importer, ask};

/// With more than these, the rest is only counted.
const LISTED: usize = 6;

pub fn show(found: &Found, choices: &Choices, albums: usize, importer: &Entity<Importer>, cx: &App) -> AnyElement {
    let things = &found.things;
    if things.is_empty() {
        let importer = importer.clone();
        return div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(Notice::new(Tone::Caution, "Nothing to import").text(
                "You can import photos, videos, calendar files, exported chats and the export of another hub. \
                           Check that you selected the right files.",
            ))
            .children(unreadable(&things.unreadable))
            .children(left_out(&things.left_out))
            .child(
                div().flex().child(
                    Button::new("back", "Choose other files")
                        .primary()
                        .on_click(move |_, _, cx| importer.update(cx, |importer, cx| importer.stop(cx))),
                ),
            )
            .into_any_element();
    }
    let mut rows = Rows { importer, all: Vec::new(), cx };
    photos(found, choices, albums, &mut rows);
    for calendar in &things.calendars {
        let name = calendar.name.clone();
        rows.add(
            Icon::Calendar,
            calendar.name.clone(),
            words::many(calendar.events, "event", "events"),
            None,
            Some((
                choices.has_calendar(calendar),
                Box::new(move |choices, on| keep_or_leave(&mut choices.without_calendars, &name, on)),
            )),
        );
    }
    from_a_hub(found, choices, &mut rows);
    for chat in &things.chats {
        let title = chat.title.clone();
        let is_on = choices.has_chat(chat);
        rows.add(
            Icon::Named("messages"),
            chat.title.clone(),
            format!("{} from {}", words::many(chat.lines.len(), "message", "messages"), chat.service),
            is_on.then(|| who_am_i(chat, choices, importer)).flatten(),
            Some((is_on, Box::new(move |choices, on| keep_or_leave(&mut choices.without_chats, &title, on)))),
        );
    }
    let style = cx.style();
    let rows = rows.all;
    let nothing = is_nothing(found, choices);
    let (start, stop) = (importer.clone(), importer.clone());
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .children(missing(&found.missing_parts))
        .child(div().child(Card::new().flush().children(rows)).appears("found"))
        .children(unreadable(&things.unreadable))
        .children(left_out(&things.left_out))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    Button::new("bring", "Import")
                        .primary()
                        .large()
                        .needs(nothing.then_some("Select what to import"))
                        .on_click(move |_, _, cx| start.update(cx, |importer, cx| importer.start(cx))),
                )
                .child(Button::new("more", "Add more files").large().on_click(|_, window, cx| ask(false, window, cx)))
                .child(
                    Button::cancel("not-now")
                        .large()
                        .kind(Kind::Subtle)
                        .on_click(move |_, _, cx| stop.update(cx, |importer, cx| importer.stop(cx))),
                )
                .child(div().flex_1())
                .child(Icon::Lock.size(px(16.)).text_color(style.colors.text_secondary))
                .child(div().text_caption(&style).child("Only you can see it until you share it.")),
        )
        .into_any_element()
}

fn is_nothing(found: &Found, choices: &Choices) -> bool {
    let things = &found.things;
    (choices.without_photos || things.photos.is_empty())
        && !things.calendars.iter().any(|calendar| choices.has_calendar(calendar))
        && !things.chats.iter().any(|chat| choices.has_chat(chat))
        && !things.data.iter().any(|data| !choices.without_data.contains(&data.name))
        && (choices.without_files || things.files.is_empty())
        && (choices.without_wiki || things.wiki.is_empty())
        && (choices.without_assistant || things.assistant.is_empty())
        && (!choices.with_posts || things.posts.is_empty())
}

type Change = Box<dyn Fn(&mut Choices, bool)>;

struct Rows<'a> {
    importer: &'a Entity<Importer>,
    all: Vec<AnyElement>,
    cx: &'a App,
}

impl Rows<'_> {
    fn add(
        &mut self,
        icon: Icon,
        name: impl Into<SharedString>,
        text: impl Into<SharedString>,
        control: Option<AnyElement>,
        choice: Option<(bool, Change)>,
    ) {
        let index = self.all.len();
        let mut controls: Vec<_> = control.into_iter().collect();
        if let Some((on, change)) = choice {
            let importer = self.importer.clone();
            let turn = move |on, _: &mut gpui_kit::Window, cx: &mut App| {
                importer.update(cx, |importer, cx| importer.choose(|choices| change(choices, on), cx));
            };
            controls.push(switch(("take", index), "", on, self.cx, turn).into_any_element());
        }
        let front = icon.size(px(24.)).text_color(self.cx.style().colors.accent_text);
        self.all.push(row(front, name, text, controls, index == 0, self.cx).into_any_element());
    }
}

fn photos(found: &Found, choices: &Choices, albums: usize, rows: &mut Rows) {
    let things = &found.things;
    if things.photos.is_empty() {
        return;
    }
    let mut text = match albums {
        0 => "Includes dates and places".to_owned(),
        _ => format!("Includes dates, places and {}", words::many(albums, "album", "albums")),
    };
    if things.in_trash > 0 {
        text += &format!(
            ". {} in the trash and won't be imported",
            match things.in_trash {
                1 => "1 is".into(),
                count => format!("{} are", words::many(count, "", "more").trim()),
            }
        );
    }
    let count = words::many(things.photos.len(), "photo or video", "photos and videos");
    let on = !choices.without_photos;
    rows.add(Icon::Photos, count, text, None, Some((on, Box::new(|choices, on| choices.without_photos = !on))));
    let has_folders = albums == 0 && found.paths.iter().any(|path| path.is_dir());
    if !has_folders {
        return;
    }
    let mut folders = None;
    if on {
        rows.add(
            Icon::Album,
            "Create an album from each folder",
            "Best for folders with names, such as Summer 2019.",
            None,
            Some((choices.folders_as_albums, Box::new(|choices, on| choices.folders_as_albums = on))),
        );
        folders = rows.all.pop();
    }
    rows.all.push(smooth("folders").children(folders).into_any_element());
}

/// What only an export of another hub has.
fn from_a_hub(found: &Found, choices: &Choices, rows: &mut Rows) {
    let things = &found.things;
    for data in &things.data {
        let is_on = !choices.without_data.contains(&data.name);
        let name = data.name.clone();
        rows.add(
            if data.audience == Audience::Home { Icon::People } else { Icon::Lock },
            format!("Lists, contacts and other data: {}", data.name),
            kinds(data),
            is_on.then(|| who_sees(data, choices, rows.importer)),
            Some((is_on, Box::new(move |choices, on| keep_or_leave(&mut choices.without_data, &name, on)))),
        );
    }
    if !things.files.is_empty() {
        rows.add(
            Icon::File,
            words::many(things.files.len(), "other file", "other files"),
            "In the same folders as before",
            None,
            Some((!choices.without_files, Box::new(|choices, on| choices.without_files = !on))),
        );
    }
    let pages: usize = things.wiki.iter().map(|wiki| wiki.count).sum();
    if pages > 0 {
        rows.add(
            Icon::Named("book"),
            "Wiki",
            words::many(pages, "page", "pages"),
            None,
            Some((!choices.without_wiki, Box::new(|choices, on| choices.without_wiki = !on))),
        );
    }
    if !things.assistant.is_empty() {
        rows.add(
            Icon::Assistant,
            words::many(things.assistant.len(), "chat with the assistant", "chats with the assistant"),
            "You can continue them here",
            None,
            Some((!choices.without_assistant, Box::new(|choices, on| choices.without_assistant = !on))),
        );
    }
    let posts: usize = things.posts.iter().map(|posts| posts.count).sum();
    if posts > 0 {
        rows.add(
            Icon::Named("posts"),
            words::many(posts, "post or note", "posts and notes"),
            "Visible to everyone at home",
            None,
            Some((choices.with_posts, Box::new(|choices, on| choices.with_posts = on))),
        );
    }
}

/// How many there are of what people know, and how many other things.
fn kinds(data: &Data) -> String {
    const KNOWN: [(&str, &str, &str); 7] = [
        ("contact", "contact", "contacts"),
        ("event", "event", "events"),
        ("calendar", "calendar", "calendars"),
        ("list", "list", "lists"),
        ("project", "project", "projects"),
        ("fact", "detail about someone", "details about people"),
        ("place", "place", "places"),
    ];
    let count = |kind: &str| data.kinds.get(kind).copied().unwrap_or_default();
    let known = KNOWN.iter().filter(|(kind, ..)| count(kind) > 0);
    let mut parts: Vec<_> = known.map(|(kind, one, more)| words::many(count(kind), one, more)).collect();
    let is_other = |kind: &str| kind != "person" && !KNOWN.iter().any(|(known, ..)| *known == kind);
    let others: usize = data.kinds.iter().filter(|(kind, _)| is_other(kind)).map(|(_, count)| count).sum();
    if others > 0 {
        parts.push(words::many(others, "other entry", "other entries"));
    }
    match parts.as_slice() {
        [] => "Settings and tables".into(),
        [one] => one.clone(),
        [parts @ .., last] => format!("{} and {last}", parts.join(", ")),
    }
}

/// Everything is private at first, also what others could see in the other home.
fn who_sees(data: &Data, choices: &Choices, importer: &Entity<Importer>) -> AnyElement {
    let is_shared = choices.shared_data.contains(&data.name);
    let (importer, name) = (importer.clone(), data.name.clone());
    Choice::new(
        SharedString::from(format!("who-sees-{name}")),
        vec![Picked::from("Private".to_owned()), Picked::from("Everyone at home".to_owned())],
        Some(usize::from(is_shared)),
    )
    .width(px(190.))
    .on_pick(move |index, _, cx| {
        let name = name.clone();
        importer.update(cx, |importer, cx| {
            importer.choose(|choices| keep_or_leave(&mut choices.shared_data, &name, index == 0), cx);
        });
    })
    .into_any_element()
}

/// Only asks if the export does not say it.
fn who_am_i(chat: &Chat, choices: &Choices, importer: &Entity<Importer>) -> Option<AnyElement> {
    if chat.me.is_some() || chat.people.is_empty() {
        return None;
    }
    let picked = choices.me.get(&chat.title).and_then(|me| chat.people.iter().position(|who| who == me));
    let (importer, title, people) = (importer.clone(), chat.title.clone(), chat.people.clone());
    let choice = Choice::new(
        SharedString::from(format!("me-{title}")),
        people.iter().map(|who| Picked::from(who.clone())).collect(),
        picked,
    )
    .placeholder("Which person is you?")
    .width(px(190.))
    .on_pick(move |index, _, cx| {
        let (title, name) = (title.clone(), people[index].clone());
        importer.update(cx, |importer, cx| {
            importer.choose(|choices| drop(choices.me.insert(title, name)), cx);
        });
    });
    Some(choice.into_any_element())
}

fn keep_or_leave(left: &mut std::collections::BTreeSet<String>, name: &str, on: bool) {
    match on {
        true => drop(left.remove(name)),
        false => drop(left.insert(name.into())),
    }
}

fn missing(parts: &[u32]) -> Option<AnyElement> {
    let numbers: Vec<_> = parts.iter().map(u32::to_string).collect();
    let title = match numbers.as_slice() {
        [] => return None,
        [one] => format!("Part {one} is missing"),
        [some @ .., last] => format!("Parts {} and {last} are missing", some.join(", ")),
    };
    let text = "The export has several parts. Without all of them, some photos will be missing dates and albums.";
    let add = Button::new("add-parts", "Add files").on_click(|_, window, cx| ask(false, window, cx));
    Some(Notice::new(Tone::Caution, title).text(text).child(div().flex().pt(px(6.)).child(add)).into_any_element())
}

fn unreadable(files: &[Unreadable]) -> Option<AnyElement> {
    let failed: Vec<_> = files.iter().map(|file| (file.name.clone(), file.why.clone())).collect();
    trouble("couldn't be read", &failed)
}

/// Nobody should have to wonder where something went.
fn left_out(names: &[String]) -> Option<AnyElement> {
    let such_as = match names {
        [] => return None,
        [one] => format!("{one}."),
        [one, other] => format!("{one} and {other}."),
        [one, other, ..] => format!("For example {one} and {other}."),
    };
    let title = format!("{} can't be imported here", words::many(names.len(), "file", "files"));
    let text = format!(
        "{such_as} Only photos, videos, calendars, chats and exports of another hub can be imported here. Upload \
         other files under Files."
    );
    Some(Notice::new(Tone::Info, title).text(text).into_any_element())
}

/// Names what did not work, or the first of many.
pub fn trouble(what: &str, failed: &[(String, String)]) -> Option<AnyElement> {
    if failed.is_empty() {
        return None;
    }
    let mut lines: Vec<_> =
        failed.iter().take(LISTED).map(|(name, why)| format!("{name}: {}", words::capital(why))).collect();
    if failed.len() > LISTED {
        lines.push(format!("And {} more", failed.len() - LISTED));
    }
    let title = format!("{} {what}", words::many(failed.len(), "file", "files"));
    let lines = lines.into_iter().map(|line| div().child(line));
    Some(
        Notice::new(Tone::Caution, title)
            .child(div().flex().flex_col().pt(px(4.)).children(lines.collect::<Vec<_>>()))
            .into_any_element(),
    )
}
