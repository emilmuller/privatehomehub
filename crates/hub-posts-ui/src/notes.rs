//! The notes on the wall, once for everything in the app that shows them: the page, the widget and Home.

use std::rc::Rc;

use gpui_kit::{App, Context, Entity};
use hub_app::{Account, Loaded, did_not_work, gone, keep, on_change, online};
use hub_client::{
    Session,
    protocol::{Post, Wall, free_paper},
};
use uuid::Uuid;

use crate::TOPICS;

pub struct Notes {
    wall: Loaded<Wall>,
    fetch: Rc<dyn Fn(&mut Context<Self>)>,
}

impl Notes {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let call = |session: Session| async move { session.notes().await };
            let fetch = Loaded::fetcher(|this: &mut Self| &mut this.wall, call);
            fetch(cx);
            on_change(cx, TOPICS, |this: &mut Self, cx| this.fetch.clone()(cx));
            Self { wall: Loaded::Loading, fetch: Rc::new(fetch) }
        })
    }

    /// None until the hub has answered.
    pub fn known(&self) -> Option<&[Post]> {
        Some(&self.wall.ready()?.notes)
    }

    pub fn all(&self) -> &[Post] {
        self.known().unwrap_or_default()
    }

    /// The color for a new one, so that notes next to each other look different.
    pub fn free_paper(&self) -> String {
        free_paper(self.all().iter().filter_map(|note| Some(note.note.as_ref()?.color.as_str()))).into()
    }

    /// Whether there is an assistant that reads notes, and can say how long one stays.
    pub fn has_assistant(&self) -> bool {
        self.wall.ready().is_some_and(|wall| wall.has_assistant)
    }

    /// Everybody at home can do that, and undo it.
    pub fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(wall) = &mut self.wall {
            // Nobody waits for the hub to see it go.
            wall.notes.retain(|note| note.id != id);
            cx.notify();
        }
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_note(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    gone("Note removed", move |session| async move { session.put_on_wall(id).await.map(drop) }, cx)
                }
                Err(error) => {
                    did_not_work("Couldn't remove the note.", &error, cx);
                    this.fetch.clone()(cx);
                }
            });
        })
        .detach();
    }
}
