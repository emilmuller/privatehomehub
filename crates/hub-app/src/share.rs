//! One way to share, whatever it is.
//!
//! [`share`] asks who can see something, at home and in other homes. A new kind of thing needs nothing here: what the hub
//! offers for it is what people can choose, see `hub_homes::Shareable`.

use std::{collections::HashMap, time::Duration};

use futures::channel::oneshot;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Pixels, SharedString, Task, Window, div, px};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        access::{AboutToShare, Reach},
        homes::{
            ALBUMS, Access, CALENDARS, CONTACTS, FILES, HOMES, HomeState, Homes, OtherHome, SCREENS, Sharing, THINGS,
            WIKI,
        },
    },
};
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, Kind, Notice, Picked, Scrolls, StyledText, Tone, close_dialog, dialog_room,
    home_sign, open_dialog, smooth,
};
use uuid::Uuid;

use crate::{
    Account, Circles, HomePeople, Loaded, before_sharing, can_undo, did_not_work, failure, go_to, gone, online,
    seen_by, seen_by_icon, visible::whom_list, words::ago,
};

/// What the other homes and the headings take in the dialog, below and above the list of who sees something at home.
const BELOW: Pixels = px(210.);

/// Something that people can share, or several things of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToShare {
    /// Which part of the hub it belongs to, such as [`CALENDARS`].
    pub area: SharedString,
    /// Who sees each of them, as far as that is known. For one alone the hub says it.
    items: Vec<(String, Option<Audience>)>,
    /// What it is called, or “3 photos”.
    name: String,
    /// The start of the dialog: “Share 3 photos”.
    title: SharedString,
}

impl ToShare {
    pub fn new(area: impl Into<SharedString>, item: impl ToString, name: impl Into<SharedString>) -> Self {
        let name = name.into().to_string();
        let title = format!("Share “{name}”").into();
        Self { area: area.into(), items: vec![(item.to_string(), None)], name, title }
    }

    /// Several things at once. `what` names them together, such as “3 photos”.
    pub fn all<T: ToString>(
        area: impl Into<SharedString>,
        items: impl IntoIterator<Item = (T, Audience)>,
        what: impl std::fmt::Display,
    ) -> Self {
        let items = items.into_iter().map(|(item, audience)| (item.to_string(), Some(audience))).collect();
        Self { area: area.into(), items, name: what.to_string(), title: format!("Share {what}").into() }
    }

    /// What it is, if it is only one.
    fn only(&self) -> Option<&str> {
        match self.items.as_slice() {
            [(item, _)] => Some(item),
            _ => None,
        }
    }

    /// Who sees all of them, if that is the same for each.
    fn audience(&self) -> Option<Audience> {
        let first = self.items.first()?.1;
        first.filter(|_| self.items.iter().all(|(_, audience)| *audience == first))
    }

    /// What the assistant hears of it before others see it.
    fn about_to(&self, reach: Reach) -> AboutToShare {
        let kind = match &*self.area {
            CALENDARS => "calendar",
            ALBUMS => "album",
            FILES => "file",
            CONTACTS => "contact",
            SCREENS | WIKI => "page",
            _ => "list",
        };
        let files = match &*self.area {
            FILES => self.items.iter().filter_map(|(item, _)| item.parse().ok()).collect(),
            _ => Vec::new(),
        };
        let (text, instead) = (self.name.clone(), Vec::new());
        AboutToShare { kind: kind.into(), text, files, reach, for_some: true, for_nobody: true, instead }
    }

    /// What people should know before they share it with another home.
    fn note(&self) -> &'static str {
        match &*self.area {
            CALENDARS => "They also see events you add later.",
            ALBUMS => {
                "They also see photos you add later. Locations aren't shared. \
                 Their hub keeps small copies of photos they've viewed until you stop sharing."
            }
            FILES => {
                "They also see files you add later. Locations of photos aren't shared. \
                 Their hub keeps small copies of photos they've viewed until you stop sharing."
            }
            SCREENS => {
                "They see the page as it is and as it changes. Events, photos, files and devices on it aren't shared."
            }
            _ => "They also see what you add later.",
        }
    }
}

/// What another home can do, in the words of the dialog.
pub fn access_words(access: Access) -> &'static str {
    match access {
        Access::Busy => "Can view busy times",
        Access::Read => "Can view",
        Access::Edit => "Can edit",
    }
}

/// What another home gets with it, for before somebody picks it.
fn access_means(access: Access) -> &'static str {
    match access {
        Access::Busy => "Only when you're busy, without any details",
        Access::Read => "All of it, without changing anything",
        Access::Edit => "All of it, and they can add and change things",
    }
}

/// Asks who can see something at home, which other homes can, and what those can do with it.
pub fn share(thing: ToShare, window: &mut Window, cx: &mut App) {
    if thing.items.is_empty() {
        return;
    }
    let title = thing.title.clone();
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Share::new(thing, cx));
    open_dialog(title, px(480.), make, window, cx);
}

/// Takes things that other homes share off the pages of everyone at home. `what` names them, such as “Football”.
pub fn hide_shared(ids: Vec<Uuid>, what: impl std::fmt::Display, cx: &mut App) {
    let set = async |session: Session, ids: Vec<Uuid>, hidden| {
        for id in ids {
            session.hide_received(id, hidden).await?;
        }
        Ok::<_, Error>(())
    };
    let (session, what) = (Account::session(cx), what.to_string());
    let hidden = online(cx, set(session, ids.clone(), true));
    cx.spawn(async move |cx| {
        let answer = hidden.await;
        cx.update(|cx| match answer {
            Ok(()) => gone(format!("Hid {what}"), move |session| set(session, ids, false), cx),
            Err(error) => did_not_work(&format!("Couldn't hide {what}."), &error, cx),
        });
    })
    .detach();
}

struct Share {
    thing: ToShare,
    homes: Loaded<Homes>,
    /// For one thing. Several are only shared at home from here.
    sharing: Loaded<Sharing>,
    /// Who was chosen, while the assistant has a look at whether that fits.
    checked: Option<Audience>,
    /// Whether some of those who saw it don't any more.
    was_taken_back: bool,
    /// Who at home is about to see it. Something large takes a while.
    moving: Option<Audience>,
    /// Says so, once that has taken longer than a moment.
    is_slow: Option<Task<()>>,
    says_slow: bool,
    /// What somebody has just chosen for a home, until the hub says the same.
    chosen: HashMap<Uuid, Option<Access>>,
    trouble: Option<SharedString>,
}

impl Share {
    fn new(thing: ToShare, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &[HOMES], |this: &mut Self| &mut this.homes, async |session| session.homes().await);
        if let Some(item) = thing.only().map(str::to_owned) {
            let area = thing.area.clone();
            Loaded::follow(
                cx,
                // A new version of a page can show more than the one that was shared.
                &[HOMES, SCREENS],
                |this: &mut Self| &mut this.sharing,
                move |session| {
                    let (area, item) = (area.clone(), item.clone());
                    async move { session.sharing(&area, &item).await }
                },
            );
        }
        // Somebody may give a group another name.
        cx.observe_global::<Circles>(|_, cx| cx.notify()).detach();
        Self {
            thing,
            homes: Loaded::Loading,
            sharing: Loaded::Loading,
            checked: None,
            was_taken_back: false,
            moving: None,
            is_slow: None,
            says_slow: false,
            chosen: HashMap::new(),
            trouble: None,
        }
    }

    /// Who at home sees it. `None` if that is not known yet, or not the same for all.
    fn audience(&self) -> Option<Audience> {
        self.checked.or(self.moving).or(self.sharing.ready().map(|sharing| sharing.audience)).or(self.thing.audience())
    }

    /// Who sees each of them now.
    fn seen(&self) -> Vec<(String, Audience)> {
        let known = self.sharing.ready().map(|sharing| sharing.audience);
        let items = self.thing.items.iter();
        items.filter_map(|(item, was)| Some((item.clone(), known.or(*was)?))).collect()
    }

    /// Somebody chose who at home sees it. If that is more than now, the assistant has a look first.
    fn choose_people(&mut self, audience: Audience, window: &mut Window, cx: &mut Context<Self>) {
        if self.moving.is_some() || self.audience() == Some(audience) {
            return;
        }
        if self.seen().iter().all(|(_, was)| audience.is_within(*was)) {
            self.checked = None;
            return self.show_to(audience, cx);
        }
        (self.checked, self.trouble) = (Some(audience), None);
        let what = self.thing.about_to(Reach { audience, homes: Vec::new() });
        self.look_first(what, window, cx, move |this, settled, cx| {
            // They can choose somebody else in the meantime.
            if this.checked != Some(audience) {
                return;
            }
            this.checked = None;
            if let Some(settled) = settled {
                this.show_to(settled.audience, cx);
            }
        });
        cx.notify();
    }

    /// Lets the assistant look at it. `go` hears who is to see it, or nothing if they went back to it.
    fn look_first(
        &mut self,
        what: AboutToShare,
        window: &mut Window,
        cx: &mut Context<Self>,
        go: impl FnOnce(&mut Self, Option<Reach>, &mut Context<Self>) + 'static,
    ) {
        let (settled, answer) = oneshot::channel();
        before_sharing(what, window, cx, move |chosen, _, _| _ = settled.send(chosen.reach));
        cx.spawn(async move |this, cx| {
            // Without a word if the question was closed.
            let settled = answer.await.ok();
            _ = this.update(cx, |this, cx| {
                go(this, settled, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets other people at home see it. Whatever does not work for some of them is still done for the others.
    fn show_to(&mut self, audience: Audience, cx: &mut Context<Self>) {
        if self.moving.is_some() || self.audience() == Some(audience) {
            return;
        }
        let before = self.seen();
        let takes_back = before.iter().any(|(_, was)| !was.is_within(audience));
        (self.moving, self.trouble, self.was_taken_back) = (Some(audience), None, false);
        self.is_slow = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            _ = this.update(cx, |this, cx| {
                this.says_slow = true;
                cx.notify();
            });
        }));
        let count = before.len();
        let (session, area) = (Account::session(cx), self.thing.area.clone());
        let answer = online(cx, show_all(session, area.clone(), before, move |_| audience));
        cx.spawn(async move |this, cx| {
            let (done, trouble) = answer.await;
            cx.update(|cx| {
                if !done.is_empty() {
                    let done = done.clone();
                    let back = async move |session: Session| {
                        let was: HashMap<String, Audience> = done.iter().cloned().collect();
                        let (_, trouble) = show_all(session, area, done, move |item| was[item]).await;
                        trouble.map_or(Ok(()), Err)
                    };
                    can_undo(back, cx);
                }
                let shown = this.update(cx, |this, cx| {
                    (this.moving, this.is_slow, this.says_slow) = (None, None, false);
                    this.was_taken_back = takes_back && !done.is_empty();
                    for (item, seen) in &mut this.thing.items {
                        if done.iter().any(|(moved, _)| moved == item) {
                            *seen = Some(audience);
                        }
                    }
                    if let Some(sharing) = this.sharing.ready_mut().filter(|_| !done.is_empty()) {
                        sharing.audience = audience;
                    }
                    this.trouble = trouble.as_ref().map(|error| match done.len() {
                        0 => failure(error, cx),
                        some => {
                            let failed = count - some;
                            format!("Couldn't change {failed} of {count}. {}", failure(error, cx)).into()
                        }
                    });
                    cx.notify();
                });
                // Nobody has to wait for it with the dialog open.
                if let (Err(_), Some(error)) = (shown, trouble) {
                    did_not_work("Couldn't change who can see it.", &error, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Somebody chose what another home can do with it. The assistant has a look before it leaves this home.
    fn choose_home(&mut self, home: Uuid, access: Option<Access>, window: &mut Window, cx: &mut Context<Self>) {
        let sharing = self.sharing.ready();
        let mut homes: Vec<Uuid> = sharing.iter().flat_map(|now| now.with.iter().map(|with| with.home)).collect();
        let audience = sharing.map_or(Audience::Home, |now| now.audience);
        if access.is_none() || homes.contains(&home) {
            return self.choose(home, access, cx);
        }
        homes.push(home);
        self.chosen.insert(home, access);
        let what = self.thing.about_to(Reach { audience, homes });
        self.look_first(what, window, cx, move |this, settled, cx| {
            // They can choose something else in the meantime.
            if this.chosen.get(&home) != Some(&access) {
                return;
            }
            match settled.is_some_and(|settled| settled.homes.contains(&home)) {
                true => this.choose(home, access, cx),
                false => _ = this.chosen.remove(&home),
            }
        });
        cx.notify();
    }

    fn choose(&mut self, home: Uuid, access: Option<Access>, cx: &mut Context<Self>) {
        self.chosen.insert(home, access);
        self.trouble = None;
        let Some(item) = self.thing.only().map(str::to_owned) else { return };
        let (session, area) = (Account::session(cx), self.thing.area.clone());
        let answer = online(cx, async move {
            match access {
                Some(access) => session.share_with_home(&area, &item, home, access).await?,
                None => session.unshare_with_home(&area, &item, home).await?,
            }
            session.sharing(&area, &item).await
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            _ = this.update(cx, |this, cx| {
                // Somebody can choose again before the hub has answered.
                if this.chosen.get(&home) == Some(&access) {
                    this.chosen.remove(&home);
                }
                match answer {
                    Ok(sharing) => this.sharing = Loaded::Ready(sharing),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn line(&self, home: &OtherHome, sharing: &Sharing, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = home.id;
        let with = sharing.with.iter().find(|with| with.home == id);
        let access = self.chosen.get(&id).copied().unwrap_or(with.map(|with| with.access));
        let more = with.filter(|with| with.shows_more && access == Some(with.access)).map(|with| with.access);
        let state = match (with, home.state) {
            (Some(with), _) if access.is_some() => {
                let by = with.by.and_then(|by| HomePeople::name(by, cx));
                Some(by.map_or_else(
                    || format!("Shared {}", ago(with.since)),
                    |by| format!("Shared by {by} {}", ago(with.since)),
                ))
            }
            _ if sharing.unsupported_by.contains(&id) => Some("Their hub doesn't support this yet".into()),
            (_, HomeState::Away { .. }) => Some("Offline".into()),
            _ => None,
        };
        let ways = sharing.ways.iter().map(|way| Picked::from(access_words(*way)).note(access_means(*way)));
        let options = std::iter::once(Picked::from("Not shared")).chain(ways);
        let selected = access.and_then(|access| sharing.ways.iter().position(|way| *way == access));
        let (this, ways) = (cx.weak_entity(), sharing.ways.clone());
        let choice = Choice::new(("access", id.as_u64_pair().1), options.collect(), {
            Some(selected.map_or(0, |index| index + 1))
        })
        .width(px(186.))
        .on_pick(move |index, window, cx| {
            let access = index.checked_sub(1).and_then(|index| ways.get(index).copied());
            _ = this.update(cx, |this, cx| this.choose_home(id, access, window, cx));
        });
        let renew = more.map(|access| {
            let words = "It now shows more. They can't see it until you share the new version.";
            let button = Button::new(("renew", id.as_u64_pair().1), "Share new version")
                .on_click(cx.listener(move |this, _, _, cx| this.choose(id, Some(access), cx)));
            let words =
                div().flex_1().min_w_0().text_caption(&style).text_color(style.colors.text_secondary).child(words);
            // In line with the name above it.
            div().flex().items_center().gap(px(12.)).pl(px(46.)).pb(px(6.)).child(words).child(button)
        });
        let name = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).truncate().child(home.name.clone()))
            .children(state.map(|state| {
                div().text_caption(&style).text_color(style.colors.text_secondary).truncate().child(state)
            }));
        let line = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(6.))
            .child(home_sign(&home.name, px(34.)))
            .child(name)
            .child(choice);
        div().flex().flex_col().child(line).children(renew).into_any_element()
    }
}

impl Share {
    /// Who at home sees it, and what that means.
    fn at_home(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let now = self.audience();
        let quiet = |words: SharedString| {
            div().text_caption(&style).text_color(style.colors.text_secondary).child(words).into_any_element()
        };
        if let Some(sharing) = self.sharing.ready().filter(|sharing| !sharing.can_move) {
            let audience = sharing.audience;
            let line = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_body(&style)
                .child(seen_by_icon(audience).size(px(16.)).text_color(style.colors.text_secondary))
                .child(seen_by(audience, cx));
            let label = div().text_label(&style).child("Visible to");
            return div().flex().flex_col().gap(px(5.)).child(label).child(line).into_any_element();
        }
        let this = cx.weak_entity();
        let homes: Vec<Uuid> = match self.sharing.ready() {
            Some(sharing) => sharing.with.iter().map(|with| with.home).collect(),
            None => Vec::new(),
        };
        let list = whom_list(now, &homes, cx, move |audience, window, cx| {
            _ = this.update(cx, |this, cx| this.choose_people(audience, window, cx));
        });
        let words: Option<SharedString> = match now {
            _ if self.says_slow => Some("This can take a while. You can close this window.".into()),
            None if self.thing.only().is_none() => Some("They don't all have the same setting.".into()),
            _ if self.was_taken_back => {
                Some("The others can't see it any more. Copies they saved stay with them.".into())
            }
            _ => None,
        };
        // Someone in many groups has a long list, and the other homes are below it.
        let room = (dialog_room(window, cx).height - BELOW).max(px(240.));
        let list = div().id("whom").max_h(room).scrolls().px(px(10.)).mx(px(-10.)).child(list);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().text_strong(&style).child("Visible to"))
            .child(list)
            .child(smooth("whom-words").in_gap(px(6.)).children(words.map(quiet)))
            .into_any_element()
    }

    /// Which other homes see it.
    fn elsewhere(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // It would only say that no other home can have it.
        if [CONTACTS, THINGS, WIKI].contains(&&*self.thing.area) {
            return None;
        }
        let style = cx.style();
        let words = |words: SharedString| {
            div().flex_1().min_w_0().text_caption(&style).text_color(style.colors.text_secondary).child(words)
        };
        let homes = self.homes.ready().map(|all| all.homes.clone());
        let homes = homes.map(|mut homes| {
            homes.retain(|home| !matches!(home.state, HomeState::Ended { .. }));
            homes
        });
        let content = match (homes, self.sharing.ready().cloned()) {
            (Some(homes), _) if homes.is_empty() => {
                let connect = Button::new("connect", "Connect a home").icon(Icon::Named("homes")).on_click({
                    |_, window, cx| {
                        close_dialog(window, cx);
                        go_to("homes", cx);
                    }
                });
                let words = words("Friends and family with their own hub can see it, too.".into());
                div().flex().items_center().gap(px(12.)).child(words).child(connect).into_any_element()
            }
            _ if self.thing.only().is_none() => match &*self.thing.area {
                FILES => {
                    words("To share these with another home, share an album or a folder.".into()).into_any_element()
                }
                _ => words("Share them one at a time with another home.".into()).into_any_element(),
            },
            (Some(_), Some(Sharing { why_not: Some(why), .. })) => words(format!("{why}.").into()).into_any_element(),
            (Some(homes), Some(sharing)) => {
                let lines: Vec<_> = homes.iter().map(|home| self.line(home, &sharing, cx)).collect();
                let lines = div().flex().flex_col().children(lines);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(lines)
                    .child(words(self.thing.note().into()))
                    .into_any_element()
            }
            // Whichever of the two is missing says so.
            (None, _) => self.homes.show(cx, |_| div().into_any_element()),
            (_, None) => self.sharing.show(cx, |_| div().into_any_element()),
        };
        let title = div().text_strong(&style).child("Other homes");
        Some(div().flex().flex_col().gap(px(8.)).child(title).child(content).into_any_element())
    }
}

/// Changes who at home sees each of these. Says with which it worked, and who saw them before.
async fn show_all(
    session: Session,
    area: SharedString,
    items: Vec<(String, Audience)>,
    to: impl Fn(&str) -> Audience + Send,
) -> (Vec<(String, Audience)>, Option<Error>) {
    let (mut done, mut trouble) = (Vec::new(), None);
    for (item, was) in items {
        match session.show_to(&area, &item, to(&item)).await {
            Ok(()) => done.push((item, was)),
            Err(error) => trouble = trouble.or(Some(error)),
        }
    }
    (done, trouble)
}

impl Render for Share {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let done = Button::new("done", "Done").kind(Kind::Primary).on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(self.at_home(window, cx))
            .children(self.elsewhere(cx))
            .child(
                smooth("trouble")
                    .in_gap(px(20.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(div().flex().justify_end().child(done))
    }
}
