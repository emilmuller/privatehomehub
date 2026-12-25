use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::Context;
use hub_app::{About, Account, Loaded, Nudge, Says, access_words, go_to, line, nudge};
use hub_client::protocol::{
    Role,
    homes::{ALBUMS, CALENDARS, FILES, HomeState, Homes, OtherHome, Received},
};
use uuid::Uuid;

use crate::{OTHER_HOMES, TOPICS, look::area};

/// One or several things that a home began to share.
fn shared(home: &OtherHome, new: &[&Received]) -> Nudge {
    let (title, page) = match new {
        [one] => (format!("{} shared “{}”", home.name, one.name), page_of(&one.area)),
        many => (format!("{} shared {} items", home.name, many.len()), OTHER_HOMES.id),
    };
    let words = match new {
        [one] => format!("{}, {}", area(&one.area).1, access_words(one.access).to_lowercase()),
        many => many.iter().map(|one| one.name.as_str()).collect::<Vec<_>>().join(", "),
    };
    Nudge {
        id: format!("shared-{}", new[0].id).into(),
        about: About::Homes,
        says: Says { nothing: line("Another home shared something", ""), ..Says::openly(title, words) },
        open: Rc::new(move |cx| go_to(page, cx)),
        or: None,
    }
}

/// Where things of this kind are in the app.
fn page_of(area: &str) -> &'static str {
    match area {
        CALENDARS => "calendar",
        ALBUMS => "photos",
        FILES => "files",
        _ => OTHER_HOMES.id,
    }
}

/// Tells whoever runs the hub that another home has accepted an invitation, or has ended the connection, and everyone
/// that it shares something. All of that happens far away, and often long after the page was closed.
pub struct Tell {
    homes: Loaded<Homes>,
    /// What was known last, and whether the connection had ended.
    known: Option<HashMap<Uuid, bool>>,
    /// What others shared so far.
    received: HashSet<Uuid>,
}

impl Tell {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.homes, |session| async move { session.homes().await });
        cx.observe_self(Self::notice).detach();
        Self { homes: Loaded::Loading, known: None, received: HashSet::new() }
    }

    fn notice(&mut self, cx: &mut Context<Self>) {
        let Some(homes) = self.homes.ready() else { return };
        let has_ended = |state: &HomeState| matches!(state, HomeState::Ended { .. });
        let now: HashMap<_, _> = homes.homes.iter().map(|home| (home.id, has_ended(&home.state))).collect();
        let received = homes.homes.iter().flat_map(|home| home.received.iter().map(|got| got.id)).collect();
        let received = std::mem::replace(&mut self.received, received);
        let Some(before) = self.known.replace(now) else { return };
        for home in &homes.homes {
            let new: Vec<&Received> = home.received.iter().filter(|got| !received.contains(&got.id)).collect();
            // Whoever looks at the app sees it there.
            if !new.is_empty() && cx.active_window().is_none() {
                nudge(shared(home, &new), cx);
            }
        }
        if cx.global::<Account>().me.role != Role::Owner {
            return;
        }
        let news = homes.homes.iter().filter_map(|home| {
            let (title, words, nothing) = match (before.get(&home.id), has_ended(&home.state)) {
                (None, false) => (
                    format!("{} is now connected with your home", home.name),
                    "Choose what they can see.",
                    "Another home connected",
                ),
                (Some(false), true) => (
                    format!("{} disconnected from your home", home.name),
                    "Nothing is shared with them any more.",
                    "Another home disconnected",
                ),
                _ => return None,
            };
            Some(Nudge {
                id: format!("home-{}", home.id).into(),
                about: About::Homes,
                says: Says { nothing: line(nothing, ""), ..Says::openly(title, words) },
                open: Rc::new(|cx| go_to(OTHER_HOMES.id, cx)),
                or: None,
            })
        });
        for news in news.collect::<Vec<_>>() {
            // Whoever looks at the app sees it there.
            if cx.active_window().is_none() {
                nudge(news, cx);
            }
        }
    }
}
