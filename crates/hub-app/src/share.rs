//! One way to share, whatever it is.
//!
//! [`share`] asks who can see something and what they can do with it. A new kind of thing needs nothing here: what the
//! hub offers for it is what people can choose, see `hub_homes::Shareable`.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_client::{
    Error, Session,
    protocol::homes::{ALBUMS, Access, CALENDARS, FILES, HOMES, HomeState, Homes, OtherHome, SCREENS, Sharing},
};
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, Kind, Notice, Picked, StyledText, Tone, close_dialog, dialog_buttons, home_sign,
    open_dialog, smooth,
};
use uuid::Uuid;

use crate::{Account, HomePeople, Loaded, did_not_work, failure, go_to, gone, online, words::ago};

/// Something that people can share with other homes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToShare {
    /// Which part of the hub it belongs to, such as [`CALENDARS`].
    pub area: SharedString,
    pub item: String,
    pub name: SharedString,
}

impl ToShare {
    pub fn new(area: impl Into<SharedString>, item: impl ToString, name: impl Into<SharedString>) -> Self {
        Self { area: area.into(), item: item.to_string(), name: name.into() }
    }

    /// What people should know before they share it.
    fn note(&self) -> &'static str {
        match &*self.area {
            CALENDARS => "They also see events you add later.",
            ALBUMS => "They also see photos you add later. Locations aren't shared.",
            FILES => "They also see files you add later. Locations of photos aren't shared.",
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

/// Asks which homes can see something, and what they can do with it.
pub fn share(thing: ToShare, window: &mut Window, cx: &mut App) {
    let title = format!("Share “{}”", thing.name);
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
    sharing: Loaded<Sharing>,
    /// What somebody has just chosen, until the hub says the same.
    chosen: HashMap<Uuid, Option<Access>>,
    trouble: Option<SharedString>,
}

impl Share {
    fn new(thing: ToShare, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &[HOMES], |this: &mut Self| &mut this.homes, async |session| session.homes().await);
        let (area, item) = (thing.area.clone(), thing.item.clone());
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
        Self { thing, homes: Loaded::Loading, sharing: Loaded::Loading, chosen: HashMap::new(), trouble: None }
    }

    fn choose(&mut self, home: Uuid, access: Option<Access>, cx: &mut Context<Self>) {
        self.chosen.insert(home, access);
        self.trouble = None;
        let (session, area, item) = (Account::session(cx), self.thing.area.clone(), self.thing.item.clone());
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
            (_, HomeState::Away { .. }) => Some("Offline".into()),
            _ => None,
        };
        let options = std::iter::once("Not shared").chain(sharing.ways.iter().map(|way| access_words(*way)));
        let selected = access.and_then(|access| sharing.ways.iter().position(|way| *way == access));
        let (this, ways) = (cx.weak_entity(), sharing.ways.clone());
        let choice = Choice::new(("access", id.as_u64_pair().1), options.map(Picked::from).collect(), {
            Some(selected.map_or(0, |index| index + 1))
        })
        .width(px(186.))
        .on_pick(move |index, _, cx| {
            let access = index.checked_sub(1).and_then(|index| ways.get(index).copied());
            _ = this.update(cx, |this, cx| this.choose(id, access, cx));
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

impl Render for Share {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let homes = self.homes.ready().map(|all| all.homes.clone());
        let homes = homes.map(|mut homes| {
            homes.retain(|home| !matches!(home.state, HomeState::Ended { .. }));
            homes
        });
        let nobody = homes.as_ref().is_some_and(Vec::is_empty);
        let is_theirs = self.sharing.ready().is_some_and(|sharing| sharing.ways.is_empty());
        let words = match (nobody, is_theirs) {
            (true, _) => "Connect with another home to share with it.",
            (_, true) => "Only the home it belongs to can share this.",
            _ => self.thing.note(),
        };
        let list = match (homes, self.sharing.ready().cloned()) {
            _ if nobody || is_theirs => div().into_any_element(),
            (Some(homes), Some(sharing)) => {
                let lines: Vec<_> = homes.iter().map(|home| self.line(home, &sharing, cx)).collect();
                div().flex().flex_col().children(lines).into_any_element()
            }
            // Whichever of the two is missing says so.
            (None, _) => self.homes.show(cx, |_| div().into_any_element()),
            (_, None) => self.sharing.show(cx, |_| div().into_any_element()),
        };
        let buttons = if nobody {
            let connect = Button::new("connect", "Connect a home")
                .icon(Icon::Named("homes"))
                .kind(Kind::Primary)
                .on_click(|_, window, cx| {
                    close_dialog(window, cx);
                    go_to("homes", cx);
                });
            let not_now = Button::new("cancel", "Not now").on_click(|_, window, cx| close_dialog(window, cx));
            dialog_buttons(connect, not_now, None, cx).into_any_element()
        } else {
            let done =
                Button::new("done", "Done").kind(Kind::Primary).on_click(|_, window, cx| close_dialog(window, cx));
            div().flex().justify_end().child(done).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(list)
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(buttons)
    }
}
