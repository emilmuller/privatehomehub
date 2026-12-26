//! Tells people about new posts and notes, and about what others say about them, wherever they are in the app.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity};
use hub_app::{About, Loaded, Nudge, Says, keep, line, nudge_all, nudges, set_badge, shown_in, take_back};
use hub_client::{
    Topics,
    protocol::{POSTS as CHANGED, Post, Posts},
};
use hub_talk_ui::Listener;
use uuid::Uuid;

use crate::{POSTS, alone::open, feed::show_newest, notes::Notes};

/// Nobody reads a longer list of what was missed.
const NEWEST: u32 = 10;

pub struct News {
    posts: Loaded<Posts>,
    notes: Entity<Notes>,
    /// Those that this computer has told about.
    told: HashSet<Uuid>,
    /// The notes among them, for as long as they are on the wall.
    hanging: HashSet<Uuid>,
    _said: Entity<Listener>,
}

impl News {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let fetch = |session: hub_client::Session| async move { session.posts(NEWEST).await };
        Loaded::follow(cx, &[CHANGED], |this: &mut Self| &mut this.posts, fetch);
        cx.observe_self(Self::tell).detach();
        let said = cx.new(|cx| Listener::new(Topics::Posts, POSTS.id, "post", open, cx));
        let notes = Notes::of(cx);
        cx.observe(&notes, |this, _, cx| this.tell_of_notes(cx)).detach();
        Self { posts: Loaded::Loading, notes, told: HashSet::new(), hanging: HashSet::new(), _said: said }
    }

    fn tell(&mut self, cx: &mut Context<Self>) {
        let Some(posts) = self.posts.ready().cloned() else { return };
        set_badge(POSTS.id, posts.unseen as usize, cx);
        // Somebody has seen them, here or on another device.
        for post in posts.posts.iter().filter(|post| !post.is_new) {
            forget(post.id, cx);
        }
        let new: Vec<&Post> = posts.posts.iter().filter(|post| post.is_new).collect();
        let is_in_view = is_in_view(cx);
        // The newest comes last, and so on top.
        let news = new.into_iter().rev().filter(|post| self.told.insert(post.id) && !is_in_view);
        let news = news.map(|post| {
            let id = post.id;
            let title = format!("New post from {}", post.author.name);
            Nudge {
                id: nudge_of(id).into(),
                about: About::Posts,
                says: Says {
                    everything: line(title.clone(), in_short(post)),
                    name: line(title, ""),
                    nothing: line("New post", ""),
                },
                open: Rc::new(show_newest),
                or: None,
            }
        });
        let news = news.collect();
        nudge_all(news, cx);
    }

    fn tell_of_notes(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.notes.read(cx).known().map(<[Post]>::to_vec) else { return };
        // What somebody has removed or read is no news anymore.
        let new: Vec<&Post> = notes.iter().filter(|note| note.is_new).collect();
        for note in std::mem::take(&mut self.hanging) {
            match new.iter().any(|new| new.id == note) {
                true => _ = self.hanging.insert(note),
                false => forget(note, cx),
            }
        }
        let is_in_view = is_in_view(cx);
        let mut news = Vec::new();
        for note in new.into_iter().rev() {
            if !self.told.insert(note.id) || is_in_view {
                continue;
            }
            self.hanging.insert(note.id);
            let id = note.id;
            let title = format!("New note from {}", note.author.first_name());
            news.push(Nudge {
                id: nudge_of(id).into(),
                about: About::Posts,
                says: Says {
                    everything: line(title.clone(), in_short(note)),
                    name: line(title, ""),
                    nothing: line("New note", ""),
                },
                open: Rc::new(move |cx| open(id, cx)),
                or: None,
            });
        }
        nudge_all(news, cx);
    }
}

fn forget(post: Uuid, cx: &mut App) {
    let id = nudge_of(post);
    if nudges(cx).iter().any(|nudge| *nudge == id) {
        take_back(&id, cx);
    }
}

fn nudge_of(post: Uuid) -> String {
    format!("post-{post}")
}

/// Whether somebody looks at the page with the posts.
fn is_in_view(cx: &App) -> bool {
    let front = cx.active_window().and_then(|window| shown_in(window.window_id(), cx));
    front.is_some_and(|key| key == POSTS.id)
}

pub fn in_short(post: &Post) -> String {
    let words = hub_written::in_short(&post.text);
    match post.photos.as_slice() {
        [one] if words.is_empty() => if one.video { "A video" } else { "A photo" }.into(),
        many if words.is_empty() => format!("{} photos", many.len()),
        _ => words,
    }
}
