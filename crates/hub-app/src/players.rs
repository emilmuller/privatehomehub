//! Has TVs and speakers at home show and play what is in the hub, from wherever somebody sees it.
//!
//! The hub does all of it, so it goes on when the app is closed. Anybody at home sees in the app what plays where, and can
//! go on or stop it.

use gpui_kit::{App, Context, Entity, Global, SharedString, Task, Window};
use hub_client::protocol::house::{ChangePlaying, PLAYING, Play, Playing};
use hub_ui::{Icon, Picked, open_menu};
use uuid::Uuid;

use crate::{Account, AskHub, Loaded, failure, keep, online, say_here};

/// As many as the hub takes at once.
const MOST: usize = 2000;

/// One that could play something now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub id: Uuid,
    pub name: SharedString,
    /// Such as `image`, see [`DeviceDetails::plays`](hub_client::protocol::house::DeviceDetails::plays).
    pub plays: Vec<String>,
    pub is_tv: bool,
}

/// Those at home, as far as the app knows them. [`follow_players`] has it look.
#[derive(Default)]
pub struct Players(pub Vec<Player>);

impl Global for Players {}

/// Keeps [`Players`] up to date from then on. The smart home sets this.
pub struct FollowPlayers(pub fn(&mut App));

impl Global for FollowPlayers {}

pub fn follow_players(cx: &mut App) {
    if let Some(FollowPlayers(follow)) = cx.try_global::<FollowPlayers>() {
        follow(cx);
    }
}

/// Those that can play everything of these kinds.
pub fn players_for(kinds: &[&str], cx: &App) -> Vec<Player> {
    let Some(Players(all)) = cx.try_global::<Players>() else { return Vec::new() };
    let can = |one: &&Player| !kinds.is_empty() && kinds.iter().all(|kind| one.plays.iter().any(|plays| plays == kind));
    all.iter().filter(can).cloned().collect()
}

/// What the button is called that starts it: with the name of the device if there is only one.
pub fn play_words(players: &[Player]) -> SharedString {
    match players {
        [one] if one.is_tv => format!("Show on {}", one.name).into(),
        [one] => format!("Play on {}", one.name).into(),
        all if all.iter().any(|one| one.is_tv) => "Show on TV".into(),
        _ => "Play on speaker".into(),
    }
}

/// Asks which one it should be, unless there is only one.
pub fn choose_player(
    players: Vec<Player>,
    window: &mut Window,
    cx: &mut App,
    then: impl Fn(Player, &mut Window, &mut App) + 'static,
) {
    if let [only] = players.as_slice() {
        return then(only.clone(), window, cx);
    }
    let icon = |one: &Player| Icon::Named(if one.is_tv { "tv" } else { "speaker" });
    let options = players.iter().map(|one| Picked::from(one.name.clone()).icon(icon(one))).collect();
    let pick = move |picked: usize, window: &mut Window, cx: &mut App| then(players[picked].clone(), window, cx);
    open_menu(window.mouse_position(), options, pick, window, cx);
}

/// What plays where right now.
pub struct NowPlaying {
    all: Loaded<Vec<Playing>>,
    /// Shows every photo that somebody opens in this app, until somebody stops that.
    mirror: Option<Player>,
    /// The photo that it shows next. Whoever goes through them quickly only sees the last one there.
    next: Option<Uuid>,
    shows: Option<Task<()>>,
}

impl NowPlaying {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.playing().await };
            Loaded::follow(cx, &[PLAYING], |this: &mut Self| &mut this.all, fetch);
            Self { all: Loaded::default(), mirror: None, next: None, shows: None }
        })
    }

    pub fn on(&self, device: Uuid) -> Option<&Playing> {
        self.all.ready()?.iter().find(|one| one.device == device)
    }

    /// The one of these that plays what somebody has started in this account.
    pub fn mine<'a>(&self, players: &'a [Player]) -> Option<&'a Player> {
        players.iter().find(|one| self.on(one.id).is_some_and(|playing| playing.file.is_some()))
    }

    fn all(&mut self) -> Option<&mut Vec<Playing>> {
        if let Loaded::Ready(all) = &mut self.all { Some(all) } else { None }
    }

    fn plays(&mut self, playing: Playing) {
        if let Some(all) = self.all() {
            all.retain(|one| one.device != playing.device);
            all.push(playing);
        }
    }

    /// Has a device play these one after the other.
    pub fn play(&mut self, device: Uuid, mut play: Play, cx: &mut Context<Self>) {
        play.files.truncate(MOST);
        if self.mirror.as_ref().is_some_and(|tv| tv.id == device) {
            self.mirror = None;
        }
        let session = Account::session(cx);
        let asks = cx.ask(async move { session.play_on(device, &play).await }, |this, answer, cx| match answer {
            Ok(playing) => {
                this.plays(playing);
                cx.notify();
            }
            Err(error) => say_failure(&error, cx),
        });
        asks.detach();
    }

    /// The TV that shows what somebody looks at in this app. None once somebody has stopped that, here or elsewhere.
    pub fn mirror(&self) -> Option<&Player> {
        let is_there = |tv: &&Player| self.shows.is_some() || self.on(tv.id).is_some_and(|one| one.file.is_some());
        self.mirror.as_ref().filter(is_there)
    }

    /// Has a TV show this photo or video, and all others that somebody opens in this app after it.
    pub fn show_all_on(&mut self, tv: Player, file: Uuid, cx: &mut Context<Self>) {
        (self.mirror, self.next) = (Some(tv), Some(file));
        self.show_next(cx);
    }

    /// Somebody looks at this one now.
    pub fn look_at(&mut self, file: Uuid, cx: &mut Context<Self>) {
        let is_there = self.mirror().is_some_and(|tv| self.on(tv.id).is_some_and(|one| one.file == Some(file)));
        if self.mirror().is_some() && !(is_there && self.next.is_none()) {
            self.next = Some(file);
            self.show_next(cx);
        }
    }

    fn show_next(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.shows.is_some() {
            return;
        }
        self.shows = Some(cx.spawn(async move |this, cx| {
            loop {
                let asks = this.update(cx, |this, cx| {
                    let (tv, file) = (this.mirror.as_ref()?.id, this.next.take()?);
                    let play = Play { files: vec![file], is_paused: true, ..Play::default() };
                    let session = Account::session(cx);
                    Some(online(cx, async move { session.play_on(tv, &play).await }))
                });
                let Ok(Some(asks)) = asks else { break };
                let answer = asks.await;
                let goes_on = this.update(cx, |this, cx| {
                    match answer {
                        Ok(playing) => this.plays(playing),
                        Err(error) => {
                            (this.mirror, this.next) = (None, None);
                            say_failure(&error, cx);
                        }
                    }
                    cx.notify();
                });
                if goes_on.is_err() {
                    break;
                }
            }
            _ = this.update(cx, |this, cx| {
                this.shows = None;
                cx.notify();
            });
        }));
    }

    /// What people see changes right away.
    pub fn change(&mut self, device: Uuid, change: ChangePlaying, cx: &mut Context<Self>) {
        if let Some(one) = self.all().and_then(|all| all.iter_mut().find(|one| one.device == device)) {
            one.at = change.at.map_or(one.at, |at| at % one.count.max(1));
            one.is_paused = change.is_paused.unwrap_or(one.is_paused);
            one.seconds = change.seconds.or(one.seconds);
        }
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.change_playing(device, change).await }, done).detach();
    }

    pub fn stop(&mut self, device: Uuid, cx: &mut Context<Self>) {
        if self.mirror.as_ref().is_some_and(|tv| tv.id == device) {
            (self.mirror, self.next, self.shows) = (None, None, None);
        }
        if let Some(all) = self.all() {
            all.retain(|one| one.device != device);
        }
        cx.notify();
        let session = Account::session(cx);
        cx.ask(async move { session.stop_playing(device).await }, done).detach();
    }
}

fn done(_: &mut NowPlaying, answer: Result<(), hub_client::Error>, cx: &mut Context<NowPlaying>) {
    if let Err(error) = answer {
        say_failure(&error, cx);
    }
}

fn say_failure(error: &hub_client::Error, cx: &mut App) {
    let words = failure(error, cx);
    say_here(words, cx);
}

/// Has a device play these one after the other.
pub fn play_on(device: Uuid, play: Play, cx: &mut App) {
    NowPlaying::of(cx).update(cx, |now, cx| now.play(device, play, cx));
}
