//! Voice messages that somebody listens to. Only one plays at a time, wherever it was sent, and what came from the hub is
//! kept in memory only.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::{App, Context, Entity, SharedString, Task};
use hub_app::{Account, failure, keep, online};
use hub_calls_ui::voice::{self, Playing, VoiceFile, VoicePlayer, trouble_in_words};
use hub_client::{Error, messenger::Attachment};
use uuid::Uuid;

/// How many stay in memory. A minute takes about 250 KB.
const MOST: usize = 60;
const SPEEDS: [f32; 3] = [1., 1.5, 2.];
/// Into how many steps the bars are divided that show how far it is. More would only be more work.
const STEPS: f32 = 240.;

/// The voice messages of whoever is signed in.
pub struct Voices {
    kept: HashMap<Uuid, Voice>,
    /// The latest last.
    order: Vec<Uuid>,
    loading: HashSet<Uuid>,
    /// What should play as soon as it is there.
    wanted: Option<Uuid>,
    now: Option<Now>,
    /// Where somebody stopped, from 0 to 1, for those that they did not hear to the end.
    places: HashMap<Uuid, f32>,
    speed: f32,
    trouble: Option<(Uuid, SharedString)>,
}

struct Voice {
    file: Arc<VoiceFile>,
    waves: Arc<[u8]>,
}

struct Now {
    id: Uuid,
    _player: VoicePlayer,
    _hears: Task<()>,
}

/// How one voice message is at the moment.
pub struct Voicing {
    pub is_loading: bool,
    pub is_playing: bool,
    /// How much of it was heard, from 0 to 1. `None` when it did not begin.
    pub share: Option<f32>,
    /// How long it is. `None` when nobody knows yet.
    pub seconds: Option<f32>,
    pub waves: Option<Arc<[u8]>>,
    pub speed: f32,
    pub trouble: Option<SharedString>,
}

impl Voices {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self {
            kept: HashMap::new(),
            order: Vec::new(),
            loading: HashSet::new(),
            wanted: None,
            now: None,
            places: HashMap::new(),
            speed: SPEEDS[0],
            trouble: None,
        })
    }

    pub fn voicing(&self, file: &Attachment) -> Voicing {
        let kept = self.kept.get(&file.id);
        let waves = kept.map(|voice| voice.waves.clone());
        Voicing {
            is_loading: self.wanted == Some(file.id),
            is_playing: self.is_playing(file.id),
            share: self.places.get(&file.id).copied(),
            seconds: kept.map(|voice| voice.file.seconds()).or(file.seconds.map(|seconds| seconds as f32)),
            waves: waves.or_else(|| file.waves.as_ref().map(|waves| waves.0.as_slice().into())),
            speed: self.speed,
            trouble: self.trouble.as_ref().filter(|(id, _)| *id == file.id).map(|(_, words)| words.clone()),
        }
    }

    fn is_playing(&self, id: Uuid) -> bool {
        self.now.as_ref().is_some_and(|now| now.id == id)
    }

    /// Plays, or stops where it is.
    pub fn play_or_pause(&mut self, chat: Uuid, file: &Attachment, cx: &mut Context<Self>) {
        if self.is_playing(file.id) || self.wanted == Some(file.id) {
            (self.now, self.wanted) = (None, None);
            return cx.notify();
        }
        self.play(chat, file, cx);
    }

    /// Plays from there on, from 0 to 1.
    pub fn play_from(&mut self, chat: Uuid, file: &Attachment, share: f32, cx: &mut Context<Self>) {
        self.places.insert(file.id, share.clamp(0., 1.));
        self.play(chat, file, cx);
    }

    /// The next speed, for all of them.
    pub fn faster(&mut self, cx: &mut Context<Self>) {
        let next = SPEEDS.iter().position(|speed| *speed == self.speed).map_or(0, |now| (now + 1) % SPEEDS.len());
        self.speed = SPEEDS[next];
        if let Some(now) = self.now.take() {
            self.begin(now.id, cx);
        }
        cx.notify();
    }

    fn play(&mut self, chat: Uuid, file: &Attachment, cx: &mut Context<Self>) {
        (self.now, self.trouble, self.wanted) = (None, None, None);
        let id = file.id;
        if self.kept.contains_key(&id) {
            return self.begin(id, cx);
        }
        self.wanted = Some(id);
        cx.notify();
        if !self.loading.insert(id) {
            return;
        }
        let (session, sent) = (Account::session(cx), file.into());
        let answer = online(cx, async move {
            let bytes = session.chat_file(chat, &sent).await?;
            let opened = tokio::task::spawn_blocking(move || {
                let file = VoiceFile::open(bytes)?;
                Some(Voice { waves: file.waves().into(), file: Arc::new(file) })
            });
            Ok::<_, Error>(opened.await.unwrap_or(None))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.loading.remove(&id);
                let is_wanted = this.wanted.take_if(|wanted| *wanted == id).is_some();
                match answer {
                    Ok(Some(voice)) => {
                        this.keep(id, voice);
                        if is_wanted {
                            this.begin(id, cx);
                        }
                    }
                    Ok(None) => this.trouble = Some((id, "Can't play this file".into())),
                    Err(error) => this.trouble = Some((id, failure(&error, cx))),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn keep(&mut self, id: Uuid, voice: Voice) {
        self.kept.insert(id, voice);
        self.order.push(id);
        if self.order.len() > MOST {
            self.kept.remove(&self.order.remove(0));
        }
    }

    fn begin(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(voice) = self.kept.get(&id) else { return };
        let (file, seconds) = (voice.file.clone(), voice.file.seconds());
        let from = self.places.get(&id).copied().unwrap_or_default() * seconds;
        let player = voice::play(file, from, self.speed);
        let mut now = player.now();
        let hears = cx.spawn(async move |this, cx| {
            loop {
                let playing = *now.borrow_and_update();
                let is_heard = this.update(cx, |this, cx| this.hear(id, seconds, playing, cx));
                if is_heard.is_err() || matches!(playing, Playing::Over(_)) || now.changed().await.is_err() {
                    return;
                }
            }
        });
        self.now = Some(Now { id, _player: player, _hears: hears });
        cx.notify();
    }

    fn hear(&mut self, id: Uuid, seconds: f32, playing: Playing, cx: &mut Context<Self>) {
        match playing {
            Playing::At(at) => {
                let share = (at / seconds).clamp(0., 1.);
                let before = self.places.insert(id, share);
                let step = |share: f32| (share * STEPS) as usize;
                if before.map(step) != Some(step(share)) {
                    cx.notify();
                }
            }
            Playing::Over(trouble) => {
                self.now = None;
                match trouble {
                    Some(trouble) => self.trouble = Some((id, trouble_in_words(trouble))),
                    // The next time it begins where it begins.
                    None => drop(self.places.remove(&id)),
                }
                cx.notify();
            }
        }
    }
}
