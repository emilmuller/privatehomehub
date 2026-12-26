//! What can be done with a page, from the list and from the page itself.

use gpui_kit::{App, SharedString, Window};
use hub_app::{Account, ToShare, can_undo, did_not_work, gone, online, open_tab, open_window, share, words::many};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, homes,
        wiki::{SaveWikiPage, WikiCard},
    },
};
use hub_ui::{AskName, Icon, Picked, shortcut};
use uuid::Uuid;

use crate::{
    change::{unchanged, undo},
    page::Here,
    subject::Subject,
    thing_at,
};

/// For the three dots over a page, and for a right click on it in the list. What it is called and whether it is there is
/// about all of its parts, and the rest about the first one.
pub fn deeds(subject: &Subject) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    let options = vec![
        Picked::from("Open in new tab").icon(Icon::Named("tab-add")),
        Picked::from("Open in new window").icon(Icon::Apart),
        Picked::from("Share").icon(Icon::Named("share")).divided(),
        Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")),
        always_option(subject.main()),
        Picked::from("Delete").icon(Icon::Delete).keys(shortcut("Delete")).divided(),
    ];
    let subject = subject.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => open_tab(thing(subject.main()), window, cx),
        1 => open_window(thing(subject.main()), cx),
        2 => share_page(subject.main(), window, cx),
        3 => rename(&subject, window, cx),
        4 => toggle_always(subject.main(), cx),
        _ => remove(&subject, cx),
    };
    (options, run)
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

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

pub fn thing(card: &WikiCard) -> hub_app::Thing {
    thing_at(Here::Page(card.of, card.id), SharedString::from(card.name.clone()))
}

/// Changes the page as it is on the hub now, which may be another than the one in the list.
async fn save(
    session: Session,
    card: WikiCard,
    change: impl FnOnce(&mut SaveWikiPage),
) -> Result<(SaveWikiPage, SaveWikiPage), Error> {
    let before = unchanged(&session.wiki_page(card.of, card.id).await?);
    let mut wanted = before.clone();
    change(&mut wanted);
    let after = session.save_wiki_page(&wanted).await?;
    Ok((before, unchanged(&after.page)))
}

fn change(card: &WikiCard, change: impl FnOnce(&mut SaveWikiPage) + Send + 'static, cx: &mut App) {
    let answer = online(cx, save(Account::session(cx), card.clone(), change));
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok((before, after)) => can_undo(move |session| undo(session, before, after), cx),
            Err(error) => did_not_work("The page wasn't changed.", &error, cx),
        });
    })
    .detach();
}

pub fn rename(subject: &Subject, window: &mut Window, cx: &mut App) {
    let parts: Vec<WikiCard> = subject.parts().cloned().collect();
    let save = move |name: String, cx: &mut App| {
        let parts = parts.clone();
        hub_app::ask_hub(move |session| save_all(session, parts, move |page| page.name.clone_from(&name)), cx)
    };
    AskName::new("Rename page", "Name", "Rename").now(subject.main().name.clone()).ask(save, can_undo_all, window, cx);
}

/// Moves all pages that are `inside` to where the folder is with its new name.
pub fn rename_folder(path: &str, inside: Vec<WikiCard>, window: &mut Window, cx: &mut App) {
    let known = path.to_owned();
    let save = move |name: String, cx: &mut App| {
        let (known, inside) = (known.clone(), inside.clone());
        let change = move |page: &mut SaveWikiPage| page.folder = with_name(&page.folder, &known, &name);
        hub_app::ask_hub(move |session| save_all(session, inside, change), cx)
    };
    AskName::new("Rename folder", "Name", "Rename").now(last(path).to_owned()).ask(save, can_undo_all, window, cx);
}

/// Puts all parts of a page into another folder.
pub async fn move_to(subject: Subject, folder: String, session: Session) -> Result<Changed, Error> {
    save_all(session, subject.parts().cloned().collect(), |page| page.folder.clone_from(&folder)).await
}

/// Pages before and after a change.
pub type Changed = Vec<(SaveWikiPage, SaveWikiPage)>;

fn can_undo_all(changed: Changed, _: &mut Window, cx: &mut App) {
    can_undo(move |session| undo_all(session, changed), cx);
}

/// All of them are changed, or none.
async fn save_all(
    session: Session,
    cards: Vec<WikiCard>,
    change: impl Fn(&mut SaveWikiPage),
) -> Result<Changed, Error> {
    let mut changed = Vec::with_capacity(cards.len());
    for card in cards {
        match save(session.clone(), card, &change).await {
            Ok(both) => changed.push(both),
            Err(error) => {
                undo_all(session, changed).await?;
                return Err(error);
            }
        }
    }
    Ok(changed)
}

pub async fn undo_all(session: Session, changed: Changed) -> Result<(), Error> {
    for (before, after) in changed {
        undo(session.clone(), before, after).await?;
    }
    Ok(())
}

/// Where something in `path` is once the folder that it is in, or one above that, has another name.
fn with_name(path: &str, folder: &str, name: &str) -> String {
    let at = folder.split('/').count() - 1;
    let parts = path.split('/').enumerate().map(|(depth, part)| if depth == at { name } else { part });
    parts.collect::<Vec<_>>().join("/")
}

pub fn remove(subject: &Subject, cx: &mut App) {
    let session = Account::session(cx);
    let parts: Vec<(Audience, Uuid)> = subject.parts().map(|card| (card.of, card.id)).collect();
    let answer = online(cx, async move {
        let mut gone = Vec::with_capacity(parts.len());
        for (of, id) in parts {
            let version = session.wiki_page(of, id).await?.version;
            session.remove_wiki_page(of, id).await?;
            gone.push((of, id, version));
        }
        Ok(gone)
    });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(all) => {
                let back = async move |session: Session| {
                    for (of, id, version) in all {
                        session.go_back_in_wiki(of, id, version).await?;
                    }
                    Ok(())
                };
                gone("Page deleted", back, cx);
            }
            Err(error) => did_not_work("The page wasn't deleted.", &error, cx),
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::with_name;

    #[test]
    fn a_folder_with_another_name_keeps_what_is_around_it() {
        assert_eq!(with_name("House", "House", "Home"), "Home");
        assert_eq!(with_name("House/Garden/Trees", "House/Garden", "Outside"), "House/Outside/Trees");
        assert_eq!(with_name("house/Garden", "House", "Home"), "Home/Garden");
    }
}
