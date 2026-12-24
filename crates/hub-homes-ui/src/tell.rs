use std::{collections::HashMap, rc::Rc};

use gpui_kit::Context;
use hub_app::{About, Account, Loaded, Nudge, Says, go_to, line, nudge};
use hub_client::protocol::{
    Role,
    homes::{HomeState, Homes},
};
use uuid::Uuid;

use crate::{OTHER_HOMES, TOPICS};

/// Tells whoever runs the hub that another home has accepted an invitation, or has ended the connection. Both happen
/// far away, and often long after the page was closed.
pub struct Tell {
    homes: Loaded<Homes>,
    /// What was known last, and whether the connection had ended.
    known: Option<HashMap<Uuid, bool>>,
}

impl Tell {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.homes, |session| async move { session.homes().await });
        cx.observe_self(Self::notice).detach();
        Self { homes: Loaded::Loading, known: None }
    }

    fn notice(&mut self, cx: &mut Context<Self>) {
        let Some(homes) = self.homes.ready() else { return };
        let has_ended = |state: &HomeState| matches!(state, HomeState::Ended { .. });
        let now: HashMap<_, _> = homes.homes.iter().map(|home| (home.id, has_ended(&home.state))).collect();
        let Some(before) = self.known.replace(now) else { return };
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
