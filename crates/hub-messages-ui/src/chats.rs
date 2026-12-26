//! The chats of whoever is signed in. They keep up with the hub for as long as somebody is, wherever in the app they
//! are.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{Stream, StreamExt, stream};
use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{
    About, Account, Nudge, Or, Says, follow, is_home, keep, nudge, nudge_all, online, own_folder, run_with, set_badges,
    shown_in, take_back, window_used_last,
};
use hub_calls_ui::Calls;
use hub_client::{
    Chats as Client, Error, Session,
    messenger::{
        Address, Body, ChatKind, ChatView, Content, Error as ChatError, Message, Position, Sharing, View, Wish,
    },
    protocol::{
        Circle, HubKey,
        chats::{ChatOptions, Writing},
        notices::{Thing, ThingKind},
    },
};
use hub_position::{Found, Problem};
use hub_views::chat::{self, Writer, in_short, others, writer_of};
use jiff::Timestamp;
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use crate::{MESSAGES, group::show_pictures, group_photos::GroupPhotos, page, places::Places};

/// After this it asks the system again where it is, when it did not say.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// How long the chats take to catch up once the hub answers. Whatever comes until then was said earlier, and the numbers
/// on the left are enough for it.
const CATCH_UP: Duration = Duration::from_secs(3);

pub struct Chats {
    client: Option<Client>,
    /// Keeps calls going, and lets this device ring.
    _calls: Option<Entity<Calls>>,
    /// Where people talk at the moment, and how many.
    talking: Vec<(Uuid, usize)>,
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
    /// The assistants that this home is asked for, each by its chat and its home.
    asked: HashSet<(Uuid, HubKey)>,
    trouble: Option<SharedString>,
    /// What somebody has said before the chats were open.
    waiting: Vec<(Uuid, String)>,
    pub(crate) photos: GroupPhotos,
}

enum News {
    /// The chats changed. Whoever hears of it looks at how they are by then.
    View,
    Writing(HashMap<Writing, Instant>),
    Positions(HashMap<Uuid, Position>),
    Lost(Option<Problem>),
}

impl Chats {
    /// The ones of whoever is signed in. Observe them to draw again when something changes.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let (session, news) = (Account::session(cx), Account::news(cx));
        let folder = own_folder(cx).unwrap_or_else(std::env::temp_dir).join("chats");
        let opened = online(cx, open(session, folder));
        let keeps_up = cx.spawn(async move |this, cx| {
            let client = match opened.await {
                Ok(client) => client,
                Err(error) => {
                    let words = cx.update(|cx| match &error {
                        Error::Protocol => {
                            "Your chats are open in another window of this app. Close it and try again.".into()
                        }
                        error => hub_app::failure(error, cx),
                    });
                    return this.update(cx, |this, cx| {
                        this.trouble = Some(words);
                        cx.notify();
                    });
                }
            };
            let mut news = cx.update(|cx| follow(cx, keep_up(news, client.clone())));
            this.update(cx, |this, cx| {
                this._calls = Calls::listen(client.clone(), cx);
                if let Some(calls) = &this._calls {
                    cx.observe(calls, |this: &mut Self, calls, cx| {
                        let talking = calls.read(cx).everywhere(cx);
                        if this.talking != talking {
                            this.talking = talking;
                            cx.notify();
                        }
                    })
                    .detach();
                }
                this.client = Some(client);
                for (chat, words) in std::mem::take(&mut this.waiting) {
                    this.say(chat, words.as_str());
                }
            })?;
            while let Some(news) = news.recv().await {
                this.update(cx, |this, cx| this.hear(news, cx))?;
            }
            Ok(())
        });
        // The file with the chats is closed when somebody signs out, so that they can open it when they come back.
        run_with(keeps_up, cx);
        Self {
            client: None,
            _calls: None,
            talking: Vec::new(),
            view: View::default(),
            writing: HashMap::new(),
            online_since: None,
            told: HashMap::new(),
            knows: false,
            missed: HashSet::new(),
            asked: HashSet::new(),
            trouble: None,
            waiting: Vec::new(),
            photos: GroupPhotos::default(),
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::View => {
                let Some(client) = &self.client else { return };
                let view = client.view().borrow().clone();
                match view.online {
                    true => drop(self.online_since.get_or_insert_with(Instant::now)),
                    false => self.online_since = None,
                }
                view.chats.iter().for_each(|chat| self.tell_about(chat, cx));
                self.tell_asked(&view, cx);
                self.view = view;
                self.knows = true;
                self.show_group_photos(cx);
                show_pictures(&self.view, cx);
                if self.view.sharing(Timestamp::now()).next().is_some() {
                    Places::of(cx).update(cx, |places, cx| places.tick(cx));
                }
                self.count(cx);
            }
            // Whoever shows them hears of it there.
            News::Positions(positions) => {
                return Places::of(cx).update(cx, |places, cx| places.hear(positions, cx));
            }
            News::Lost(problem) => return Places::of(cx).update(cx, |places, cx| places.set_lost(problem, cx)),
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

    fn count(&self, cx: &mut Context<Self>) {
        let each = self.view.unread_in_each().map(|(chat, unread)| (Some(page::window_of(chat)), unread));
        set_badges(MESSAGES.id, each, cx);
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
        if number <= chat.read || chat.options.is_muted(Timestamp::now()) || sees(chat.id, cx) {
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

    /// Others wait for the answer to this, and it is no message that would come up by itself.
    fn tell_asked(&mut self, view: &View, cx: &mut Context<Self>) {
        let is_news = self.online_since.is_some_and(|since| since.elapsed() > CATCH_UP);
        let mut asked = HashSet::new();
        for chat in view.chats.iter().filter(|chat| !chat.gone) {
            for (home, words) in chat::asked(chat) {
                asked.insert((chat.id, home));
                let is_new = is_news && !self.asked.contains(&(chat.id, home));
                if is_new && !chat.options.is_muted(Timestamp::now()) && !sees(chat.id, cx) {
                    let open = chat.id;
                    let news = Nudge {
                        id: id_of_request(chat.id, home),
                        about: About::Messages,
                        says: Says::from(chat.title.clone(), words, "New request"),
                        open: Rc::new(move |cx| page::show_chat(open, cx)),
                        or: None,
                        thing: Some(Thing::new(ThingKind::Conversation, open)),
                    };
                    cx.defer(move |cx| nudge(news, cx));
                }
            }
        }
        for (chat, home) in self.asked.difference(&asked) {
            let id = id_of_request(*chat, *home);
            cx.defer(move |cx| take_back(&id, cx));
        }
        self.asked = asked;
    }

    /// Somebody who has no window of the app open does not see the numbers either, so they are told once, about all of it
    /// together.
    fn tell_missed(&mut self, cx: &mut Context<Self>) {
        let missed = std::mem::take(&mut self.missed);
        if window_used_last(cx).is_some() {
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

    /// Whether what was said while this computer was off may still be on its way.
    pub fn is_catching_up(&self) -> bool {
        self.online_since.is_none_or(|since| since.elapsed() < CATCH_UP)
    }

    pub fn trouble(&self) -> Option<SharedString> {
        self.trouble.clone()
    }

    pub fn me(&self) -> Option<Address> {
        self.client.as_ref().map(Client::me)
    }

    pub fn writers(&self, chat: &ChatView) -> Vec<Writer> {
        let now = Instant::now();
        let who = self.writing.iter().filter(|(writing, until)| writing.chat == chat.id && **until > now);
        let who: Vec<Address> = who.map(|(writing, _)| writing.address).collect();
        let members = chat.members.iter().filter(|member| !member.is_me && who.contains(&member.address));
        members.map(Writer::from).collect()
    }

    /// What this person shares at the moment, from any device.
    pub fn shared_by_me(&self) -> Vec<Sharing> {
        let me = self.me();
        let all = self.view.sharing(Timestamp::now()).map(|(_, _, sharing)| sharing);
        all.filter(|sharing| Some(sharing.from) == me).cloned().collect()
    }

    pub fn safety_number(&self, who: Address) -> Option<String> {
        self.client.as_ref()?.safety_number(who)
    }

    // Doing

    pub(crate) fn client(&self) -> Option<Client> {
        self.client.clone()
    }

    fn act<T>(&self, act: impl FnOnce(&Client) -> Result<T, ChatError>) -> Option<T> {
        match act(self.client.as_ref()?) {
            Ok(done) => Some(done),
            Err(error) => {
                tracing::warn!(%error, "the chats did not do that");
                None
            }
        }
    }

    /// The chat with one other person.
    pub fn start(&mut self, who: Address, with_ai: bool, cx: &mut Context<Self>) -> Option<Uuid> {
        self.begin(|client| client.start(ChatKind::Direct, "", "", &[who], with_ai), cx)
    }

    /// A chat for a call, also with nobody else yet.
    pub fn start_meeting(&mut self, others: &[Address], title: &str, cx: &mut Context<Self>) -> Option<Uuid> {
        self.begin(|client| client.start(ChatKind::Group, title, "🎥", others, false), cx)
    }

    /// The chat of a group at home. If it is there already, nothing changes. `guests` are from other homes.
    pub fn start_group(
        &mut self,
        group: &Circle,
        emoji: &str,
        guests: &[Address],
        with_ai: bool,
        cx: &mut Context<Self>,
    ) -> Option<Uuid> {
        self.begin(|client| client.start_group(group, emoji, guests, with_ai), cx)
    }

    /// Whoever starts a chat goes there at once, so it is in the view before anybody hears of it.
    fn begin(
        &mut self,
        start: impl FnOnce(&Client) -> Result<Uuid, ChatError>,
        cx: &mut Context<Self>,
    ) -> Option<Uuid> {
        let chat = self.act(start)?;
        self.hear(News::View, cx);
        Some(chat)
    }

    pub fn say(&self, chat: Uuid, content: impl Into<Content>) {
        self.act(|client| client.say(chat, content));
    }

    /// The same for whoever may not have waited until the chats are open, such as with a reply in a notification.
    pub fn say_once_open(&mut self, chat: Uuid, words: String) {
        match self.client {
            Some(_) => self.say(chat, words.as_str()),
            None => self.waiting.push((chat, words)),
        }
    }

    pub fn change(&self, chat: Uuid, wish: Wish) {
        self.act(|client| client.change(chat, wish));
    }

    pub fn deal_with_failed(&self, message: Uuid, again: bool) {
        self.act(|client| client.deal_with_failed(message, again));
    }

    /// Pins a chat or mutes it, on all devices of this person.
    pub fn set_options(&self, chat: Uuid, options: ChatOptions) {
        self.act(|client| client.set_options(chat, options));
    }

    pub fn read(&self, chat: Uuid, number: i64) {
        self.act(|client| client.read(chat, number));
    }

    pub fn share_location(&self, chat: Uuid, until: Option<Timestamp>, with_ai: bool) {
        self.act(|client| client.share_location(chat, until, with_ai));
    }

    pub fn share_location_until(&self, sharing: &Sharing, until: Option<Timestamp>) {
        self.act(|client| client.share_location_until(sharing.chat, sharing.id, until));
    }

    pub fn share_location_with(&self, sharing: &Sharing, people: &[Address]) {
        self.act(|client| client.share_location_with(sharing.chat, sharing.id, people));
    }

    pub fn share_location_with_ai(&self, sharing: &Sharing, with_ai: bool) {
        self.act(|client| client.share_location_with_ai(sharing.chat, sharing.id, with_ai));
    }

    pub fn stop_sharing_location(&self, sharing: &Sharing) {
        self.act(|client| client.stop_sharing_location(sharing.chat, sharing.id));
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
    // Home and the main windows have the numbers.
    let Some(shown) = shown_in(window.window_id(), cx) else { return is_home(window.window_id(), cx) };
    page::is_whole(&shown) || shown == page::window_of(chat)
}

/// The last thing that somebody else said.
fn newest(chat: &ChatView) -> Option<&Message> {
    let is_said = |message: &&Message| !message.is_mine && !matches!(message.body, Body::Event(_) | Body::TakenBack);
    chat.messages.iter().rfind(is_said)
}

fn id_of_request(chat: Uuid, home: HubKey) -> SharedString {
    format!("assistant-{chat}-{home}").into()
}

fn in_the_corner(chat: &ChatView, last: &Message) -> Nudge {
    let who = writer_of(last);
    let title = match others(chat).count() {
        2.. => format!("{who} · {}", chat.title),
        _ if last.is_ai => who,
        _ => last.name.clone(),
    };
    let (id, number) = (chat.id, last.number);
    let reply = move |words: String, cx: &mut App| {
        let chats = Chats::of(cx);
        let chats = chats.read(cx);
        chats.say(id, words.as_str());
        // Whoever answers has read it.
        if let Some(number) = number {
            chats.read(id, number);
        }
    };
    Nudge {
        id: format!("chat-{id}").into(),
        about: About::Messages,
        says: Says::from(title, in_short(last), "New message"),
        open: Rc::new(move |cx| page::show_chat(id, cx)),
        or: Some(Or::Reply(Rc::new(reply))),
        thing: Some(Thing::new(ThingKind::Conversation, id)),
    }
}

async fn open(session: Session, folder: PathBuf) -> Result<Client, Error> {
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
fn keep_up(news: Option<hub_client::News>, client: Client) -> impl Stream<Item = News> + Send + 'static {
    let views = changes(client.view()).map(|_| News::View);
    let writing = changes(client.writing()).map(News::Writing);
    let positions = changes(client.positions()).map(News::Positions);
    let lost = say_where(client.clone()).map(News::Lost);
    let work = async move {
        // There is none when somebody has just left, and then this ends, too.
        if let Some(news) = news {
            news.keep_up(&client).await;
        }
    };
    let work = stream::once(work).filter_map(async |()| None);
    stream::select(stream::select(stream::select(views, writing), stream::select(positions, lost)), work)
}

/// Tells the chats where this device is, for as long as somebody shares that from here and not a moment longer. Says why
/// when it cannot.
fn say_where(client: Client) -> impl Stream<Item = Option<Problem>> + Send + 'static {
    let looking: Option<UnboundedReceiver<Found>> = None;
    let start = (client.view(), client, looking, None);
    stream::unfold(start, async |(mut view, client, mut looking, before)| {
        loop {
            let now = Timestamp::now();
            let ends: Vec<Option<Timestamp>> = {
                let view = view.borrow_and_update();
                let from_here = view.sharing(now).filter(|(_, _, sharing)| sharing.is_from_here);
                from_here.map(|(_, _, sharing)| sharing.until).collect()
            };
            if ends.is_empty() {
                looking = None;
                if before.is_some() {
                    return Some((None, (view, client, looking, None)));
                }
                view.changed().await.ok()?;
                continue;
            }
            let found = looking.get_or_insert_with(hub_position::follow);
            let end = ends.into_iter().flatten().min();
            let rest = end.map_or(Duration::MAX, |end| end.duration_since(now).unsigned_abs());
            let problem = tokio::select! {
                changed = view.changed() => {
                    changed.ok()?;
                    continue;
                }
                () = tokio::time::sleep(rest) => continue,
                place = found.recv() => match place {
                    Some(Ok(position)) => {
                        client.be_at(position);
                        None
                    }
                    Some(Err(problem)) => Some(problem),
                    // It gave up, and has said why. Somebody may allow it in the meantime.
                    None => {
                        looking = None;
                        tokio::time::sleep(LOOK_AGAIN).await;
                        continue;
                    }
                },
            };
            if problem != before {
                return Some((problem, (view, client, looking, problem)));
            }
        }
    })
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
