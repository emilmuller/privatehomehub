//! The chats of whoever is signed in. They keep up with the hub for as long as somebody is, wherever in the app they
//! are.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{Stream, StreamExt, stream};
use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{About, Account, Nudge, follow, keep, nudge, nudge_all, online, set_badge, shown_in, take_back};
use hub_chat_ui::Assistant;
use hub_client::{
    Chats as Client, Error, Session,
    messenger::{
        Address, Body, ChatKind, ChatView, Content, Error as ChatError, MemberRole, MemberView, Message, View, Wish,
    },
    protocol::chats::Writing,
};
use uuid::Uuid;

use crate::{
    MESSAGES,
    faces::others,
    page,
    rows::{Writer, first_name, in_short},
};

/// How long the chats take to catch up once the hub answers. Whatever comes until then was said earlier, and the numbers
/// on the left are enough for it.
const CATCH_UP: Duration = Duration::from_secs(3);

pub struct Chats {
    client: Option<Client>,
    view: View,
    writing: HashMap<Writing, Instant>,
    /// Since when the hub answers.
    online_since: Option<Instant>,
    /// The newest message in each chat that somebody was told about in the corner of the screen.
    told: HashMap<Uuid, i64>,
    /// Whether the chats are here as they were the last time.
    knows: bool,
    /// Chats with something in them that came in while this computer was off or had no connection.
    missed: HashSet<Uuid>,
    trouble: Option<SharedString>,
}

enum News {
    View(View),
    Writing(HashMap<Writing, Instant>),
}

impl Chats {
    /// The ones of whoever is signed in. Observe them to draw again when something changes.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        let assistant = Assistant::listening(cx);
        cx.observe(&assistant, |this, _, cx| this.count(cx)).detach();
        let opened = online(cx, open(session.clone()));
        cx.spawn(async move |this, cx| {
            let client = match opened.await {
                Ok(client) => client,
                Err(error) => {
                    let words = cx.update(|cx| match &error {
                        Error::Protocol => "Another window of this app has them open. Close it and try again.".into(),
                        error => hub_app::failure(error, cx),
                    });
                    return this.update(cx, |this, cx| {
                        this.trouble = Some(words);
                        cx.notify();
                    });
                }
            };
            let mut news = cx.update(|cx| follow(cx, keep_up(session, client.clone())));
            this.update(cx, |this, _| this.client = Some(client))?;
            while let Some(news) = news.recv().await {
                this.update(cx, |this, cx| this.hear(news, cx))?;
            }
            Ok(())
        })
        .detach();
        Self {
            client: None,
            view: View::default(),
            writing: HashMap::new(),
            online_since: None,
            told: HashMap::new(),
            knows: false,
            missed: HashSet::new(),
            trouble: None,
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::View(view) => {
                match view.online {
                    true => drop(self.online_since.get_or_insert_with(Instant::now)),
                    false => self.online_since = None,
                }
                view.chats.iter().for_each(|chat| self.tell_about(chat, cx));
                self.view = view;
                self.knows = true;
                self.count(cx);
            }
            News::Writing(writing) => {
                self.writing = writing;
                if let Some(last) = self.writing.values().max() {
                    // Nobody says that they have stopped.
                    let rest = last.saturating_duration_since(Instant::now()) + Duration::from_millis(50);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(rest).await;
                        this.update(cx, |_, cx| cx.notify())
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    /// The assistant is one of the chats, also in how much is new.
    fn count(&self, cx: &mut Context<Self>) {
        let assistant = Assistant::listening(cx).read(cx).unread();
        set_badge(MESSAGES.id, self.view.unread() + assistant, cx);
    }

    /// Says what is new while the app is behind other windows or there is no time to look.
    fn tell_about(&mut self, chat: &Arc<ChatView>, cx: &mut Context<Self>) {
        let id = format!("chat-{}", chat.id);
        if chat.unread == 0 {
            // Read, maybe on another device.
            if self.told.contains_key(&chat.id) {
                cx.defer(move |cx| take_back(&id, cx));
            }
            return;
        }
        let Some(last) = newest(chat) else { return };
        let Some(number) = last.number.filter(|number| self.told.get(&chat.id).is_none_or(|told| told < number)) else {
            return;
        };
        self.told.insert(chat.id, number);
        let is_news = self.online_since.is_some_and(|since| since.elapsed() > CATCH_UP);
        // Whoever looks at the app sees it there.
        if number <= chat.read || sees(chat.id, cx) {
            return;
        }
        if is_news {
            let news = in_the_corner(chat, last);
            return cx.defer(move |cx| nudge(news, cx));
        }
        // What was on this computer already is nothing that anybody missed.
        if !self.knows {
            return;
        }
        if self.missed.is_empty() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CATCH_UP).await;
                this.update(cx, |this, cx| this.tell_missed(cx))
            })
            .detach();
        }
        self.missed.insert(chat.id);
    }

    /// Somebody who has no window of the app open does not see the numbers either, so they are told once, about all of it
    /// together.
    fn tell_missed(&mut self, cx: &mut Context<Self>) {
        let missed = std::mem::take(&mut self.missed);
        if !cx.windows().is_empty() {
            return;
        }
        let chats = self.view.chats.iter().filter(|chat| missed.contains(&chat.id) && chat.unread > 0);
        let news: Vec<_> = chats.filter_map(|chat| Some(in_the_corner(chat, newest(chat)?))).collect();
        cx.defer(move |cx| nudge_all(news, cx));
    }

    // Looking

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn is_open(&self) -> bool {
        self.client.is_some()
    }

    pub fn trouble(&self) -> Option<SharedString> {
        self.trouble.clone()
    }

    pub fn me(&self) -> Option<Address> {
        self.client.as_ref().map(Client::me)
    }

    pub fn writers(&self, chat: &ChatView) -> Vec<Writer> {
        let now = Instant::now();
        let accounts = self.writing.iter().filter(|(writing, until)| writing.chat == chat.id && **until > now);
        let accounts: Vec<Uuid> = accounts.map(|(writing, _)| writing.account).collect();
        let members = chat.members.iter().filter(|member| !member.is_me && accounts.contains(&member.address.account));
        let writer = |member: &MemberView| Writer {
            person: member.person,
            name: member.name.clone(),
            is_ai: member.role == MemberRole::Ai,
        };
        members.map(writer).collect()
    }

    pub fn safety_number(&self, account: Uuid) -> Option<String> {
        self.client.as_ref()?.safety_number(account)
    }

    // Doing

    fn act<T>(&self, act: impl FnOnce(&Client) -> Result<T, ChatError>) -> Option<T> {
        match act(self.client.as_ref()?) {
            Ok(done) => Some(done),
            Err(error) => {
                tracing::warn!(%error, "the chats did not do that");
                None
            }
        }
    }

    pub fn start(&self, others: &[Uuid], title: &str, emoji: &str, with_ai: bool) -> Option<Uuid> {
        let kind = if others.len() == 1 && title.is_empty() { ChatKind::Direct } else { ChatKind::Group };
        self.act(|client| client.start(kind, title, emoji, others, with_ai))
    }

    pub fn say(&self, chat: Uuid, content: impl Into<Content>) {
        self.act(|client| client.say(chat, content));
    }

    pub fn change(&self, chat: Uuid, wish: Wish) {
        self.act(|client| client.change(chat, wish));
    }

    pub fn deal_with_failed(&self, message: Uuid, again: bool) {
        self.act(|client| client.deal_with_failed(message, again));
    }

    pub fn read(&self, chat: Uuid, number: i64) {
        self.act(|client| client.read(chat, number));
    }

    /// May be called with every key.
    pub fn tell_writing(&self, chat: Uuid, cx: &App) {
        if let Some(client) = self.client.clone() {
            online(cx, async move { client.tell_writing(chat).await }).detach();
        }
    }
}

/// Whether somebody looks at a window that shows this chat, or that says that there is something new.
fn sees(chat: Uuid, cx: &App) -> bool {
    let Some(window) = cx.active_window() else { return false };
    // Only the main windows have the strip with the numbers.
    let Some(shown) = shown_in(window.window_id(), cx) else { return true };
    shown == MESSAGES.id || shown == page::window_of(chat)
}

/// The last thing that somebody else said.
fn newest(chat: &ChatView) -> Option<&Message> {
    let is_said = |message: &&Message| !message.is_mine && !matches!(message.body, Body::Event(_) | Body::TakenBack);
    chat.messages.iter().rfind(is_said)
}

fn in_the_corner(chat: &ChatView, last: &Message) -> Nudge {
    let who = first_name(&last.name);
    let title = if others(chat).count() > 1 { format!("{who} · {}", chat.title) } else { last.name.clone() };
    let id = chat.id;
    Nudge {
        id: format!("chat-{id}").into(),
        about: About::Messages,
        title: title.into(),
        words: in_short(last).into(),
        open: Rc::new(move |cx| page::show_chat(id, cx)),
        or: None,
    }
}

async fn open(session: Session) -> Result<Client, Error> {
    let folder = hub_app::folder().unwrap_or_else(std::env::temp_dir).join("chats");
    let mut tries = 0;
    loop {
        match session.chats(&folder).await {
            // Whoever was signed in a moment ago may still be closing the file.
            Err(Error::Protocol) if tries < 5 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            // Working without the hub needs to know who this is, so it has to answer once.
            Err(Error::Unreachable) => tokio::time::sleep(Duration::from_secs(2)).await,
            other => return other,
        }
    }
}

/// Everything that changes. The chats only move for as long as somebody listens.
fn keep_up(session: Session, client: Client) -> impl Stream<Item = News> + Send + 'static {
    let views = changes(client.view()).map(News::View);
    let writing = changes(client.writing()).map(News::Writing);
    let work = stream::once(async move { session.keep_up(&client).await }).filter_map(async |()| None);
    stream::select(stream::select(views, writing), work)
}

fn changes<T: Clone + Send + Sync + 'static>(
    mut value: tokio::sync::watch::Receiver<T>,
) -> impl Stream<Item = T> + Send + 'static {
    value.mark_changed();
    stream::unfold(value, async |mut value| {
        value.changed().await.ok()?;
        let now = value.borrow_and_update().clone();
        Some((now, value))
    })
}
