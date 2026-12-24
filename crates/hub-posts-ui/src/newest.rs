//! The newest posts, as the hub has them.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::{Context, Task};
use hub_app::{Account, Loaded, on_change, online};
use hub_client::protocol::Posts;

use crate::TOPICS;

/// So many come at a time.
const SOME: u32 = 20;
/// Photos can change many times in a row, such as while the hub makes smaller ones of them.
const CALM: Duration = Duration::from_millis(1500);

pub struct Newest {
    posts: Loaded<Posts>,
    /// How many to ask for.
    count: Rc<Cell<u32>>,
    /// How many there were when somebody wanted more.
    had: usize,
    fetch: Rc<dyn Fn(&mut Context<Self>)>,
    /// Asks again in a moment.
    later: Option<Task<()>>,
    is_telling: bool,
}

impl Newest {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let count = Rc::new(Cell::new(SOME));
        let fetch = Loaded::fetcher(|this: &mut Self| &mut this.posts, {
            let count = count.clone();
            move |session| {
                let count = count.get();
                async move { session.posts(count).await }
            }
        });
        fetch(cx);
        on_change(cx, TOPICS, |this, cx| this.fetch.clone()(cx));
        on_change(cx, &["files"], |this, cx| {
            if this.later.is_none() {
                this.later = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CALM).await;
                    let _ = this.update(cx, |this, cx| {
                        this.later = None;
                        this.fetch.clone()(cx);
                    });
                }));
            }
        });
        Self { posts: Loaded::Loading, count, had: 0, fetch: Rc::new(fetch), later: None, is_telling: false }
    }

    pub fn posts(&self) -> &Loaded<Posts> {
        &self.posts
    }

    /// Gets older ones too. Can be called until they are there.
    pub fn more(&mut self, cx: &mut Context<Self>) {
        let now = self.posts.ready().map_or(0, |posts| posts.posts.len());
        if self.had != now {
            self.had = now;
            self.count.set(self.count.get() + SOME);
            self.fetch.clone()(cx);
        }
    }

    /// Tells the hub that somebody has seen them.
    pub fn seen(&mut self, cx: &mut Context<Self>) {
        if self.is_telling || self.posts.ready().is_none_or(|posts| posts.unseen == 0) {
            return;
        }
        self.is_telling = true;
        let session = Account::session(cx);
        let answer = online(cx, async move { session.saw_posts().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_telling = false;
                if let (Ok(()), Loaded::Ready(posts)) = (answer, &mut this.posts) {
                    posts.unseen = 0;
                    posts.posts.iter_mut().for_each(|post| post.is_new = false);
                }
                cx.notify();
            })
        })
        .detach();
    }
}
