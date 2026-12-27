//! What the hub made of posts and notes by itself: what the wiki remembers of them, and what somebody has to do because of
//! them. It is there once for everything in the app that shows them, and stands below the words that it came from.

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Reference, TasksOf, can_restore, did_not_work, keep, online};
use hub_client::protocol::{
    Audience, changes::DeletedBy, homes::WIKI, notices::ThingKind, to_dos::Listed, wiki::WikiMemo,
};
use hub_ui::{ActiveStyle, Button, Icon, Nearby, StyledText, motion::Appears};
use uuid::Uuid;

use crate::alone::thing_of;

/// Posts that everyone at home sees are all that the hub reads, so everyone at home sees what it remembers of them.
const OF: Audience = Audience::Home;

/// Stands for what the wiki remembers, also in a chat.
const SIGN: Icon = Icon::Named("bookmark");

pub struct Outcomes {
    memos: Loaded<Vec<WikiMemo>>,
    /// Those that the hub was asked to delete.
    gone: HashSet<Uuid>,
    tasks: Entity<TasksOf>,
}

impl Outcomes {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.wiki_memos_from_posts().await };
            Loaded::follow(cx, &[WIKI], |this: &mut Self| &mut this.memos, fetch);
            Self { memos: Loaded::Loading, gone: HashSet::new(), tasks: TasksOf::any(ThingKind::Post, cx) }
        })
    }

    /// The first one first, as people read them. From the hub, the last one comes first.
    fn all(&self) -> impl Iterator<Item = &WikiMemo> {
        let all = self.memos.ready().map(Vec::as_slice).unwrap_or_default();
        all.iter().rev().filter(|memo| !self.gone.contains(&memo.id))
    }

    /// What came of a post, below its words.
    pub fn below_post(this: &Entity<Self>, post: Uuid, cx: &App) -> Vec<AnyElement> {
        let thing = thing_of(post);
        let is_from_it = |one: &Listed| one.about.as_ref() == Some(&thing);
        let tasks = TasksOf::lines(&this.read(cx).tasks, is_from_it, cx);
        Self::below(this, post, cx).into_iter().chain(tasks).collect()
    }

    /// What it remembers of these words, which are a comment or those of a post.
    pub fn below(this: &Entity<Self>, words: Uuid, cx: &App) -> Vec<AnyElement> {
        let memos = this.read(cx).all().filter(|memo| memo.message == Some(words));
        memos.map(|memo| line(this, memo, cx)).collect()
    }

    /// Everything that came of a post and the comments about it, for where there is only room for a sign.
    pub fn sign(&self, post: Uuid, cx: &App) -> Option<(Icon, SharedString)> {
        let memos = self.all().filter(|memo| memo.talk == Some(post)).map(|memo| memo.text.clone());
        let memos: Vec<String> = memos.collect();
        let thing = thing_of(post);
        let tasks = self.tasks.read(cx).all().iter().filter(|one| one.about.as_ref() == Some(&thing));
        let tasks: Vec<String> = tasks.map(|one| one.task.name.clone()).collect();
        let icon = if memos.is_empty() { Icon::Named("chores") } else { SIGN };
        let part =
            |name: &str, lines: Vec<String>| (!lines.is_empty()).then(|| format!("{name}: {}", lines.join("\n")));
        let words: Vec<String> = [part("Wiki", memos), part("To-do", tasks)].into_iter().flatten().collect();
        (!words.is_empty()).then(|| (icon, words.join("\n").into()))
    }

    fn forget(&mut self, memo: Uuid, cx: &mut Context<Self>) {
        // Nobody waits for the hub to see it go.
        self.gone.insert(memo);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.delete_wiki_memo(OF, memo).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(DeletedBy { change }) => can_restore("Memory deleted", change, cx),
                    Err(error) => {
                        this.gone.remove(&memo);
                        did_not_work("Couldn't delete the memory.", &error, cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

/// One fact, which leads to the wiki. It looks like a task from the same post.
fn line(this: &Entity<Outcomes>, memo: &WikiMemo, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (id, key) = (memo.id, memo.id.as_u64_pair().1);
    let group = SharedString::from(format!("memo-{id}"));
    let there =
        Reference { source: "memos".into(), id, kind: "memo".into(), part: None, at: None, audience: OF, spot: None };
    let open = there.way(cx);
    let words = div()
        .id(("memo", key))
        .flex_1()
        .min_w_0()
        .when_some(open, |this, open| {
            this.cursor_pointer().on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| open(window, cx))
        })
        .child(div().text_body(&style).child(memo.text.clone()))
        .child(div().text_caption(&style).child("Added to the wiki automatically · Everyone at home"));
    let this = this.downgrade();
    let forget = Button::icon_only(("forget", key), Icon::Close, "Delete memory").small().on_click(move |_, _, cx| {
        let _ = this.update(cx, |this, cx| this.forget(id, cx));
    });
    div()
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(12.))
        // As wide as the box in front of a task, so that the words of both begin at the same place.
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(px(20.))
                .child(SIGN.size(px(16.)).plain().text_color(c.accent_text)),
        )
        .child(words)
        .child(div().flex_none().child(Nearby::new(("memo-tools", key), group).child(forget)))
        .appears(("memo", key))
        .into_any_element()
}
