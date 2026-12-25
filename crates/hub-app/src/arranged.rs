//! How this home, and this person, want the pages of the app: what they are called, which ones are pinned to Home, and
//! which ones are not there. The hub says so, and every window follows at once.

use gpui_kit::{App, Context, Global, SharedString};
use hub_client::protocol::customize::{Arrangement, Customize, PageChange};
use hub_ui::Icon;

use crate::{Account, Loaded, Section, can_undo, did_not_work, gone, keep, online};

/// How it is now. Nothing until the hub has said so, or cannot be asked.
#[derive(Default, PartialEq)]
struct Arranged(Option<Arrangement>);

impl Global for Arranged {}

/// What the hub said last, and what somebody has changed since then. The app shows that at once.
#[derive(Default)]
struct Changing {
    known: Option<Arrangement>,
    on_the_way: Vec<(usize, Arrangement)>,
    count: usize,
}

impl Global for Changing {}

fn update(cx: &mut App, change: impl FnOnce(&mut Changing)) {
    let changing = cx.default_global::<Changing>();
    change(changing);
    let mut now = changing.known.clone();
    for (_, change) in &changing.on_the_way {
        now.get_or_insert_default().then(change.clone());
    }
    let now = Arranged(now);
    if cx.try_global::<Arranged>() != Some(&now) {
        cx.set_global(now);
    }
}

struct Follows(Loaded<Arrangement>);

/// Follows it for as long as somebody is signed in.
pub fn follow_arrangement(cx: &mut App) {
    keep(cx, |cx: &mut Context<Follows>| {
        Loaded::follow(
            cx,
            // Programs can stand in for a page, which has their name then.
            &["customizations", "screens"],
            |this: &mut Follows| &mut this.0,
            |session| async move { session.arrangement().await },
        );
        cx.observe_self(|this, cx| match &this.0 {
            Loaded::Loading => {}
            Loaded::Ready(known) => {
                let known = known.clone();
                update(cx, |changing| changing.known = Some(known));
            }
            Loaded::Failed(_) => update(cx, |changing| {
                changing.known.get_or_insert_default();
            }),
        })
        .detach();
        Follows(Loaded::Loading)
    });
}

/// How the pages are for whoever is signed in. As usual until the hub has said otherwise.
pub fn arrangement(cx: &App) -> &Arrangement {
    static USUAL: std::sync::LazyLock<Arrangement> = std::sync::LazyLock::new(Arrangement::default);
    cx.try_global::<Arranged>().and_then(|arranged| arranged.0.as_ref()).unwrap_or(&USUAL)
}

/// Whether that is known by now.
pub fn is_arranged(cx: &App) -> bool {
    cx.try_global::<Arranged>().is_some_and(|arranged| arranged.0.is_some())
}

/// Calls `then` when somebody changed it.
pub fn on_arrangement<V: 'static>(cx: &mut Context<V>, then: impl Fn(&mut V, &mut Context<V>) + 'static) {
    cx.observe_global::<Arranged>(then).detach();
}

/// The same for something that is not a view.
pub fn when_arranged(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<Arranged>(then).detach();
}

pub(crate) fn forget(cx: &mut App) {
    update(cx, |changing| {
        changing.known = None;
        changing.on_the_way.clear();
    });
}

/// Changes something about the pages for whoever is signed in. Ctrl+Z undoes it.
pub fn arrange(changes: Arrangement, cx: &mut App) {
    change(changes, None, cx);
}

/// Hides a page from whoever is signed in, and lets them undo it.
///
/// `key` is the id of the section, or what [`SCREEN`](hub_client::protocol::customize::SCREEN) says for a screen.
pub fn hide_page(key: SharedString, name: SharedString, cx: &mut App) {
    let page = PageChange { hidden: Some(true), ..Default::default() };
    let changes = Arrangement { pages: [(key.into(), page)].into(), ..Default::default() };
    change(changes, Some(format!("{name} is hidden").into()), cx);
}

/// `words` say that something is gone, for what somebody may want back.
fn change(changes: Arrangement, words: Option<SharedString>, cx: &mut App) {
    if changes == Arrangement::default() {
        return;
    }
    let mut number = 0;
    update(cx, |changing| {
        changing.count += 1;
        number = changing.count;
        changing.on_the_way.push((number, changes.clone()));
    });
    let session = Account::session(cx);
    let wanted = Customize { changes, ..Default::default() };
    let answer = online(cx, async move { (session.customize(&wanted).await, wanted.changes) });
    cx.spawn(async move |cx| {
        let (answer, changes) = answer.await;
        cx.update(|cx| {
            let is_done = answer.is_ok();
            update(cx, |changing| {
                // Somebody else may be signed in by now.
                let before = changing.on_the_way.len();
                changing.on_the_way.retain(|(other, _)| *other != number);
                if is_done && changing.on_the_way.len() < before {
                    changing.known.get_or_insert_default().then(changes);
                }
            });
            match answer {
                Ok(done) => {
                    let back =
                        move |session: hub_client::Session| async move { session.undo_customization(done.id).await };
                    match words {
                        Some(words) => gone(words, back, cx),
                        None => can_undo(back, cx),
                    }
                }
                Err(error) => did_not_work("Couldn't save the change.", &error, cx),
            }
        });
    })
    .detach();
}

impl Section {
    /// What it is called here.
    pub fn name_here(&self, cx: &App) -> SharedString {
        arrangement(cx).name(self.id).map_or(self.name.into(), |name| name.to_owned().into())
    }

    pub fn icon_here(&self, cx: &App) -> Icon {
        arrangement(cx).icon(self.id).and_then(Icon::named).unwrap_or(self.icon)
    }
}
