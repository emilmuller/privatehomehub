//! What can be done with a page, from the list and from the page itself.

use gpui_kit::{App, SharedString, Window};
use hub_app::{Account, ToShare, can_undo, did_not_work, gone, online, open_tab, open_window, share};
use hub_client::{
    Error, Session,
    protocol::{
        homes,
        wiki::{SaveWikiPage, WikiCard},
    },
};
use hub_ui::{AskName, Icon, Picked, shortcut};

use crate::{
    change::{unchanged, undo},
    page::Here,
    thing_at,
};

/// For the three dots over a page, and for a right click on it in the list.
pub fn deeds(card: &WikiCard) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    let options = vec![
        Picked::from("Open in new tab").icon(Icon::Named("tab-add")),
        Picked::from("Open in new window").icon(Icon::Apart),
        Picked::from("Share").icon(Icon::Named("share")).divided(),
        Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")),
        Picked::from("Use in every conversation").icon(Icon::Named("pin")).chosen(card.always),
        Picked::from("Delete").icon(Icon::Delete).keys(shortcut("Delete")).divided(),
    ];
    let card = card.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => open_tab(thing(&card), window, cx),
        1 => open_window(thing(&card), cx),
        2 => share(ToShare::new(homes::WIKI, card.id, card.name.clone()), window, cx),
        3 => rename(&card, window, cx),
        4 => {
            let always = !card.always;
            change(&card, move |page| page.always = always, cx);
        }
        _ => remove(&card, cx),
    };
    (options, run)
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

pub fn change(card: &WikiCard, change: impl FnOnce(&mut SaveWikiPage) + Send + 'static, cx: &mut App) {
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

pub fn rename(card: &WikiCard, window: &mut Window, cx: &mut App) {
    let known = card.clone();
    let save = move |name: String, cx: &mut App| {
        let known = known.clone();
        hub_app::ask_hub(move |session| save(session, known, move |page| page.name = name), cx)
    };
    let then = |(before, after): (SaveWikiPage, SaveWikiPage), _: &mut Window, cx: &mut App| {
        can_undo(move |session| undo(session, before, after), cx);
    };
    AskName::new("Rename page", "Name", "Rename").now(card.name.clone()).ask(save, then, window, cx);
}

pub fn remove(card: &WikiCard, cx: &mut App) {
    let (session, of, id) = (Account::session(cx), card.of, card.id);
    let answer = online(cx, async move {
        let version = session.wiki_page(of, id).await?.version;
        session.remove_wiki_page(of, id).await?;
        Ok(version)
    });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(version) => {
                let back = async move |session: Session| session.go_back_in_wiki(of, id, version).await.map(drop);
                gone("Page deleted", back, cx);
            }
            Err(error) => did_not_work("The page wasn't deleted.", &error, cx),
        });
    })
    .detach();
}
