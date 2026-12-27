//! What can be done with a page, from the list and from the page itself.

use gpui_kit::{App, SharedString, Window};
use hub_app::{
    Account, ToShare, ask_hub, can_undo, did_not_work, gone, online, open_tab, open_window, print_when, share,
    words::many,
};
use hub_client::{
    Error, Session, WikiChange,
    protocol::{
        Audience, homes,
        wiki::{SaveWikiPage, WikiCard},
    },
};
use hub_ui::{AskName, Icon, Picked, shortcut};
use hub_views::wiki::{
    on_paper,
    subjects::Subject,
    tree::{last, with_name},
};
use uuid::Uuid;

use crate::{page::Here, thing_at};

/// For the three dots over a page, and for a right click on it in the list. What it is called and whether it is there is
/// about all of its parts, and the rest about the first one.
pub fn deeds(subject: &Subject) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    let options = vec![
        Picked::from("Open in new tab").icon(Icon::Named("tab-add")),
        Picked::from("Open in new window").icon(Icon::Apart),
        Picked::from("Share").icon(Icon::Named("share")).divided(),
        Picked::from("Print").icon(Icon::Named("printer")).keys(shortcut("Ctrl+P")),
        Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")),
        always_option(subject.main()),
        Picked::from("Delete").icon(Icon::Delete).keys(shortcut("Delete")).divided(),
    ];
    let subject = subject.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => open_tab(thing(subject.main()), window, cx),
        1 => open_window(thing(subject.main()), cx),
        2 => share_page(subject.main(), window, cx),
        3 => print_page(&subject, cx),
        4 => rename(&subject, window, cx),
        5 => toggle_always(subject.main(), cx),
        _ => remove(&subject, cx),
    };
    (options, run)
}

/// Every part of it that this person can see, below each other.
pub fn print_page(subject: &Subject, cx: &mut App) {
    let session = Account::session(cx);
    let parts: Vec<_> = subject.parts().map(|card| (card.of, card.id)).collect();
    let sheet = async move {
        let mut pages = Vec::with_capacity(parts.len());
        for (of, id) in parts {
            pages.push(session.wiki_page(of, id).await?);
        }
        Ok(on_paper(&pages))
    };
    print_when(sheet, cx);
}

/// For the three dots over a part of a page that is not the first.
pub fn part_deeds<ShowHistory: Fn(&mut Window, &mut App) + Clone>(
    card: &WikiCard,
    show_history: ShowHistory,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<ShowHistory>) {
    let options = vec![
        Picked::from("Share").icon(Icon::Named("share")),
        Picked::from("Version history").icon(Icon::History),
        always_option(card),
        Picked::from("Delete this part").icon(Icon::Delete).divided(),
    ];
    let card = card.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => share_page(&card, window, cx),
        1 => show_history(window, cx),
        2 => toggle_always(&card, cx),
        _ => remove(&Subject::alone(card.clone()), cx),
    };
    (options, run)
}

fn always_option(card: &WikiCard) -> Picked {
    Picked::from("Use in every conversation").icon(Icon::Named("pin")).chosen(card.always)
}

fn toggle_always(card: &WikiCard, cx: &mut App) {
    let always = !card.always;
    change(card, move |page| page.always = always, cx);
}

fn share_page(card: &WikiCard, window: &mut Window, cx: &mut App) {
    share(ToShare::new(homes::WIKI, card.id, card.name.clone()), window, cx);
}

/// For a right click on a folder. A folder is where its pages are and nothing by itself, so all of it is about them.
pub fn folder_deeds<New: Fn(&mut Window, &mut App)>(
    path: &str,
    inside: Vec<WikiCard>,
    new_page: New,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<New>) {
    let options = vec![
        Picked::from("New page").icon(Icon::Add),
        Picked::from("Share").icon(Icon::Named("share")).divided(),
        Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")),
    ];
    let path = path.to_owned();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => new_page(window, cx),
        1 => {
            let what = format!("“{}” ({})", last(&path), many(inside.len(), "page", "pages"));
            let pages: Vec<_> = inside.iter().map(|card| (card.id, card.of)).collect();
            share(ToShare::all(homes::WIKI, pages, what), window, cx);
        }
        _ => rename_folder(&path, inside.clone(), window, cx),
    };
    (options, run)
}

pub fn thing(card: &WikiCard) -> hub_app::Thing {
    thing_at(Here::Page(card.of, card.id), SharedString::from(card.name.clone()))
}

fn change(card: &WikiCard, change: impl Fn(&mut SaveWikiPage) + Send + Sync + 'static, cx: &mut App) {
    let (session, card) = (Account::session(cx), card.clone());
    let answer = online(cx, async move { session.change_wiki_pages(&[card], change).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(changed) => can_undo_all(changed, cx),
            Err(error) => did_not_work("The page wasn't changed.", &error, cx),
        });
    })
    .detach();
}

pub fn rename(subject: &Subject, window: &mut Window, cx: &mut App) {
    let parts: Vec<WikiCard> = subject.parts().cloned().collect();
    let save = move |name: String, cx: &mut App| {
        let parts = parts.clone();
        let change = move |page: &mut SaveWikiPage| page.name.clone_from(&name);
        ask_hub(async move |session: Session| session.change_wiki_pages(&parts, change).await, cx)
    };
    AskName::new("Rename page", "Name", "Rename").now(subject.main().name.clone()).ask(
        save,
        |changed, _, cx| can_undo_all(changed, cx),
        window,
        cx,
    );
}

/// Moves all pages that are `inside` to where the folder is with its new name.
pub fn rename_folder(path: &str, inside: Vec<WikiCard>, window: &mut Window, cx: &mut App) {
    let known = path.to_owned();
    let save = move |name: String, cx: &mut App| {
        let (known, inside) = (known.clone(), inside.clone());
        let change = move |page: &mut SaveWikiPage| page.folder = with_name(&page.folder, &known, &name);
        ask_hub(async move |session: Session| session.change_wiki_pages(&inside, change).await, cx)
    };
    AskName::new("Rename folder", "Name", "Rename").now(last(path).to_owned()).ask(
        save,
        |changed, _, cx| can_undo_all(changed, cx),
        window,
        cx,
    );
}

/// Puts all parts of a page into another folder.
pub async fn move_to(subject: Subject, folder: String, session: Session) -> Result<Vec<WikiChange>, Error> {
    let parts: Vec<WikiCard> = subject.parts().cloned().collect();
    session.change_wiki_pages(&parts, |page| page.folder.clone_from(&folder)).await
}

/// Offers to undo a change of one page.
pub fn can_undo_change(before: SaveWikiPage, after: SaveWikiPage, cx: &mut App) {
    can_undo_all(vec![WikiChange { before, after }], cx);
}

pub fn can_undo_all(changed: Vec<WikiChange>, cx: &mut App) {
    can_undo(async move |session: Session| session.undo_in_wiki(changed).await, cx);
}

pub fn remove(subject: &Subject, cx: &mut App) {
    let session = Account::session(cx);
    let parts: Vec<(Audience, Uuid)> = subject.parts().map(|card| (card.of, card.id)).collect();
    let answer = online(cx, async move { session.remove_wiki_pages(parts).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(all) => {
                gone("Page deleted", async move |session: Session| session.bring_back_wiki_pages(all).await, cx);
            }
            Err(error) => did_not_work("The page wasn't deleted.", &error, cx),
        });
    })
    .detach();
}
