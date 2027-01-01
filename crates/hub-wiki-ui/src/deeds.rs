//! What can be done with a page, from the list and from the page itself.

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use hub_app::{
    Account, ToShare, ask_hub, ask_where_to, can_undo, did_not_work, gone, online, open_tab, open_window, print_when,
    share, words::many,
};
use hub_client::{
    Error, Session, WikiChange,
    protocol::{
        Audience, homes,
        wiki::{AppliesTo, SaveWikiPage, WikiCard},
    },
};
use hub_ui::{AskName, Icon, Picked, shortcut};
use hub_views::wiki::{
    on_paper,
    subjects::Subject,
    tree::{last, with_name},
};
use uuid::Uuid;

use crate::{guide::Told, page::Here, pictures::kind_of, thing_at};

#[derive(Clone, Copy)]
enum Deed {
    OpenTab,
    OpenWindow,
    Share,
    History,
    Download,
    Print,
    Rename,
    TurnAlways,
    Delete,
}

impl Deed {
    /// What makes sense for a page. What the assistant goes by is in its window, and people say on the page itself when a
    /// skill is used.
    fn all(card: &WikiCard) -> &'static [Self] {
        match Told::of(card) {
            None => &[
                Self::OpenTab,
                Self::OpenWindow,
                Self::Share,
                Self::History,
                Self::Print,
                Self::Rename,
                Self::TurnAlways,
                Self::Delete,
            ],
            Some(Told::Instructions) => &[Self::Share, Self::History, Self::Print, Self::Rename, Self::Delete],
            Some(Told::Skill) => &[Self::Share, Self::History, Self::Download, Self::Print, Self::Rename, Self::Delete],
        }
    }

    fn option(self, card: &WikiCard) -> Picked {
        match self {
            Self::OpenTab => Picked::from("Open in new tab").icon(Icon::Named("tab-add")),
            Self::OpenWindow => Picked::from("Open in new window").icon(Icon::Apart),
            Self::Share if Told::of(card).is_none() => Picked::from("Share").icon(Icon::Named("share")).divided(),
            Self::Share => Picked::from("Share").icon(Icon::Named("share")),
            Self::History => Picked::from("Version history").icon(Icon::History),
            Self::Download => Picked::from("Download").icon(Icon::Download),
            Self::Print => Picked::from("Print").icon(Icon::Named("printer")).keys(shortcut("Ctrl+P")),
            Self::Rename => Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")),
            Self::TurnAlways => always_option(card),
            Self::Delete => Picked::from("Delete").icon(Icon::Delete).keys(shortcut("Delete")).divided(),
        }
    }

    fn run(self, subject: &Subject, show_history: Option<&ShowHistory>, window: &mut Window, cx: &mut App) {
        let card = subject.main();
        match self {
            Self::OpenTab => open_tab(thing(card), window, cx),
            Self::OpenWindow => open_window(thing(card), cx),
            Self::Share => share_page(card, window, cx),
            Self::History => show_history.into_iter().for_each(|show| show(window, cx)),
            Self::Download => download(card, cx),
            Self::Print => print_page(subject, cx),
            Self::Rename => rename(subject, window, cx),
            Self::TurnAlways => toggle_always(card, cx),
            Self::Delete => remove(subject, cx),
        }
    }
}

/// Shows the earlier versions beside a page.
pub type ShowHistory = Rc<dyn Fn(&mut Window, &mut App)>;

/// For a right click on a page in the list. What it is called and whether it is there is about all of its parts, and the
/// rest about the first one.
pub fn deeds(subject: &Subject) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    all_deeds(subject, None)
}

/// For the three dots over a page, which has its earlier versions beside it.
pub fn deeds_on_page(
    subject: &Subject,
    show_history: ShowHistory,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    all_deeds(subject, Some(show_history))
}

fn all_deeds(
    subject: &Subject,
    show_history: Option<ShowHistory>,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<>) {
    let can_do = |deed: &Deed| !matches!(deed, Deed::History) || show_history.is_some();
    let all: Rc<[Deed]> = Deed::all(subject.main()).iter().copied().filter(can_do).collect();
    let options = all.iter().map(|deed| deed.option(subject.main())).collect();
    let subject = subject.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(deed) = all.get(index) {
            deed.run(&subject, show_history.as_ref(), window, cx);
        }
    };
    (options, run)
}

/// Saves a skill on this computer the way other programs take it: its folder with the `SKILL.md`, as a zip file.
fn download(card: &WikiCard, cx: &mut App) {
    let (session, of, page) = (Account::session(cx), card.of, card.id);
    let folder = session.clone();
    let folder = online(cx, async move { folder.skill_folder(of, page).await });
    cx.spawn(async move |cx| {
        let done = async {
            let name = format!("{}.zip", folder.await?.name);
            let Some(to) = cx.update(|cx| ask_where_to(&name, cx)).await else { return Ok(()) };
            let write = async move { Ok(hub_disk::write(to, session.skill_zip(of, page).await?).await?) };
            cx.update(|cx| online(cx, write)).await
        };
        if let Err(error) = done.await {
            cx.update(|cx| did_not_work("The skill wasn't downloaded.", &error, cx));
        }
    })
    .detach();
}

/// Decides when the assistant uses a skill.
pub fn use_skill(card: &WikiCard, applies_to: AppliesTo, cx: &mut App) {
    change(card, move |page| page.applies_to = Some(applies_to.clone()), cx);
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
        let mut sheet = on_paper(&pages);
        for page in &pages {
            for file in &page.files {
                if let Some(kind) = kind_of(&file.path) {
                    let content = session.wiki_file(page.card.of, page.card.id, &file.path, None).await?;
                    sheet = sheet.with_picture(&file.path, kind, &content);
                }
            }
        }
        Ok(sheet)
    };
    print_when(sheet, cx);
}

/// For the three dots over a part of a page that is not the first.
pub fn part_deeds<Show: Fn(&mut Window, &mut App) + Clone>(
    card: &WikiCard,
    show_history: Show,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + use<Show>) {
    let options = vec![
        Picked::from("Share").icon(Icon::Named("share")),
        Picked::from("Version history").icon(Icon::History),
        Picked::from("Delete this part").icon(Icon::Delete).divided(),
    ];
    // Instructions say themselves what they are for.
    let options = match Told::of(card) {
        None => options.into_iter().chain([always_option(card)]).collect(),
        Some(_) => options,
    };
    let card = card.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match index {
        0 => share_page(&card, window, cx),
        1 => show_history(window, cx),
        2 => remove(&Subject::alone(card.clone()), cx),
        _ => toggle_always(&card, cx),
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
