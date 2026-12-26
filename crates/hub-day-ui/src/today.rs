//! What there is to know about the day, for everything on the screen that shows some of it.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{App, Context, Entity, SharedString, Task};
use hub_app::{Account, Loaded, can_undo, failure, gone, keep, on_any_change, online};
use hub_calendar_ui::{Everybody, next_for_everybody};
use hub_client::protocol::{
    Person,
    day::{Brief, Day},
    notices::{Does, Notice, Press, PressNotice, TakeBack, Thing, WantNotices, Weight},
    weather::Forecast,
};
use hub_ui::{
    daylight::{Daylight, Days},
    region,
};
use jiff::{ZonedDateTime, civil::Date};

/// Several things often change together, and they are fetched once.
const SOON: Duration = Duration::from_millis(400);
/// For the mark that says now.
const TICK: Duration = Duration::from_secs(20);
/// Some things become true because time goes by, such as that a chore is late. So many ticks until the hub is asked.
const LOOK_AGAIN: u32 = 15;

/// The kind of what the assistant suggests, which waits for a yes.
pub const SUGGESTION: &str = "assistant:suggestion";
/// What the hub says as well once it knows.
const IS_AT_IT: &str = "The assistant is working on it";

pub struct Today {
    day: Option<Day>,
    /// The words on the screen. They stay for as long as they are true.
    brief: Brief,
    /// Better words for the same, until nobody is reading the others.
    better: Option<Brief>,
    pub(crate) everybody: Entity<Everybody>,
    forecast: Loaded<Option<Forecast>>,
    light: Days,
    /// What somebody has just settled or waved off, and from which answer on the hub knows it.
    settled: HashMap<String, Option<u64>>,
    /// Those of them that the assistant does something about now, and what that is.
    begun: HashMap<String, SharedString>,
    /// What went wrong with a notice.
    trouble: Option<(String, SharedString)>,
    asked: u64,
    answered: u64,
    _clock: Task<()>,
}

impl Today {
    /// The one that all windows share.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let everybody = next_for_everybody(cx);
        cx.observe(&everybody, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &["weather", "places"],
            |this: &mut Self| &mut this.forecast,
            |session| async move { session.forecast(None).await },
        );
        // Every part of the hub can notice something, so nobody can say what it depends on.
        on_any_change(cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SOON).await;
                if let Ok(load) = this.update(cx, |this, cx| this.load(cx)) {
                    load.await;
                }
            })
        });
        let clock = cx.spawn(async move |this, cx| {
            let mut ticks = 0;
            loop {
                cx.background_executor().timer(TICK).await;
                ticks += 1;
                let there = this.update(cx, |this, cx| {
                    if ticks % LOOK_AGAIN == 0 {
                        this.load(cx).detach();
                    }
                    cx.notify();
                });
                if there.is_err() {
                    return;
                }
            }
        });
        let mut today = Self {
            day: None,
            brief: Brief::default(),
            better: None,
            everybody,
            forecast: Loaded::Loading,
            light: Days::default(),
            settled: HashMap::new(),
            begun: HashMap::new(),
            trouble: None,
            asked: 0,
            answered: 0,
            _clock: clock,
        };
        today.load(cx).detach();
        today
    }

    fn load(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.asked += 1;
        let number = self.asked;
        let session = Account::session(cx);
        let clock_24 = region().clock_24;
        let answer = online(cx, async move { session.day(clock_24).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, what was there stays. The next change or the clock asks again.
            let Ok(day) = answer.await else { return };
            let _ = this.update(cx, |this, cx| this.take(number, day, cx));
        })
    }

    fn take(&mut self, number: u64, day: Day, cx: &mut Context<Self>) {
        // Answers can overtake each other.
        if number < self.answered {
            return;
        }
        self.answered = number;
        self.settled.retain(|_, known_from| known_from.is_none_or(|from| number < from));
        self.begun.retain(|id, _| self.settled.contains_key(id));
        if day.brief.facts != self.brief.facts || self.brief.pieces.is_empty() {
            (self.brief, self.better) = (day.brief.clone(), None);
        } else if day.brief.pieces != self.brief.pieces {
            self.better = Some(day.brief.clone());
            if cx.active_window().is_none() {
                self.improve(cx);
            }
        }
        self.day = Some(day);
        cx.notify();
    }

    /// Takes the better words, at a moment when nobody is reading: they come back to the window, or have left it.
    pub fn improve(&mut self, cx: &mut Context<Self>) {
        if let Some(better) = self.better.take() {
            self.brief = better;
            cx.notify();
        }
    }

    /// Whether the hub has said what is on today.
    pub fn has_day(&self) -> bool {
        self.day.is_some()
    }

    pub fn brief(&self) -> &Brief {
        &self.brief
    }

    /// The day that matters now: today, or tomorrow when nothing is left of today.
    pub fn date(&self) -> Date {
        let today = ZonedDateTime::now().date();
        // A tablet on the wall can stay on for weeks, and the answer may be from yesterday.
        self.day.as_ref().map_or(today, |day| day.date.max(today))
    }

    /// What is on for them.
    pub fn everybody(&self) -> &Entity<Everybody> {
        &self.everybody
    }

    /// Everybody at home, whoever is signed in first.
    pub fn people(&self, cx: &App) -> Vec<Person> {
        self.everybody.read(cx).people(cx)
    }

    pub fn forecast(&self) -> Option<&Forecast> {
        self.forecast.ready()?.as_ref()
    }

    pub fn light(&self, day: Date, cx: &App) -> Rc<Daylight> {
        self.light.on(day, ZonedDateTime::now().time_zone(), cx)
    }

    /// Whether the hub has said how the day is.
    pub fn is_here(&self) -> bool {
        self.day.is_some()
    }

    /// Everything that is the matter, the most important first.
    pub fn notices(&self) -> Vec<Notice> {
        let all = self.day.iter().flat_map(|day| &day.notices);
        all.filter(|notice| !self.settled.contains_key(&notice.id)).cloned().collect()
    }

    /// The same for the place that they are about. What somebody has just said yes to stays there, and says that it is
    /// being done.
    pub fn notices_about(&self, thing: &Thing) -> Vec<Notice> {
        let all = self.day.iter().flat_map(|day| &day.notices);
        let its = all.filter(|notice| notice.about.as_ref() == Some(thing));
        let now = |notice: &Notice| match (self.begun.get(&notice.id), self.settled.contains_key(&notice.id)) {
            (Some(what), true) => {
                Some(Notice { title: what.to_string(), text: IS_AT_IT.into(), presses: vec![], ..notice.clone() })
            }
            (None, true) => None,
            (_, false) => Some(notice.clone()),
        };
        its.filter_map(now).collect()
    }

    /// The same without what is private, because anybody in the room can read what is on Home.
    pub fn for_all_eyes(&self) -> Vec<Notice> {
        self.notices().into_iter().filter(|notice| !notice.private).collect()
    }

    /// How many private ones there are.
    pub fn private(&self) -> usize {
        self.notices().iter().filter(|notice| notice.private).count()
    }

    /// Whether one of them is worth more than a look.
    pub fn is_private_urgent(&self) -> bool {
        self.notices().iter().any(|notice| notice.private && notice.weight > Weight::Note)
    }

    pub fn trouble(&self, notice: &str) -> Option<SharedString> {
        self.trouble.as_ref().filter(|(id, _)| id == notice).map(|(_, words)| words.clone())
    }

    /// Does what a button says.
    pub fn press(&mut self, notice: &Notice, press: &Press, cx: &mut Context<Self>) {
        let id = notice.id.clone();
        let with = match &press.does {
            Does::Touch(with) => Some(with.clone()),
            Does::Write { to, text } => {
                let (to, text) = (*to, text.clone());
                cx.defer(move |cx| hub_messages_ui::begin_message(to, text, cx));
                None
            }
            Does::Ask(words) => {
                let words = words.clone();
                cx.defer(move |cx| hub_chat_ui::ask(words, cx));
                None
            }
        };
        let is_settled = with.is_some();
        let session = Account::session(cx);
        let wish = PressNotice { id: id.clone(), with };
        if !is_settled {
            // The hub only remembers that it was of use, and nobody waits for that.
            return online(cx, async move { session.press_notice(&wish).await }).detach();
        }
        let answer = online(cx, async move { session.press_notice(&wish).await });
        if notice.kind == SUGGESTION {
            self.begun.insert(id.clone(), press.label.clone().into());
        }
        self.settle(id.clone(), cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(done) => {
                    if let Some(with) = done.back {
                        let back = TakeBack { id: id.clone(), with };
                        let undo =
                            move |session: hub_client::Session| async move { session.take_back_press(&back).await };
                        match done.said {
                            Some(said) => gone(said, undo, cx),
                            None => can_undo(undo, cx),
                        }
                    }
                    this.is_known(&id, cx);
                }
                Err(error) => this.failed(id, &error, cx),
            });
        })
        .detach();
    }

    /// Takes a notice off the list.
    pub fn wave_off(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        let id = notice.id.clone();
        let call = {
            let (session, id) = (Account::session(cx), id.clone());
            online(cx, async move { session.wave_off_notice(&id).await })
        };
        let back = {
            let id = id.clone();
            move |session: hub_client::Session| async move { session.bring_back_notice(&id).await }
        };
        self.put_away(id, "Dismissed", back, call, cx);
    }

    /// The same for everything of its kind, from now on.
    pub fn never_again(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        let want = |wanted| WantNotices {
            kind: notice.kind.clone(),
            wanted,
            because: (!wanted).then(|| notice.title.clone()),
        };
        let (no, yes) = (want(false), want(true));
        let session = Account::session(cx);
        let call = online(cx, async move { session.want_notices(&no).await });
        let back = move |session: hub_client::Session| async move { session.want_notices(&yes).await };
        self.put_away(notice.id.clone(), "You won't be notified about this again", back, call, cx);
    }

    fn put_away<F>(
        &mut self,
        id: String,
        words: &'static str,
        back: impl FnOnce(hub_client::Session) -> F + 'static,
        call: Task<Result<(), hub_client::Error>>,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<(), hub_client::Error>> + Send + 'static,
    {
        self.settle(id.clone(), cx);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    gone(words, back, cx);
                    this.is_known(&id, cx);
                }
                Err(error) => this.failed(id, &error, cx),
            });
        })
        .detach();
    }

    /// It is gone from the screen before the hub has answered.
    fn settle(&mut self, id: String, cx: &mut Context<Self>) {
        self.trouble = None;
        self.settled.insert(id, None);
        cx.notify();
    }

    fn is_known(&mut self, id: &str, cx: &mut Context<Self>) {
        self.load(cx).detach();
        if let Some(known_from) = self.settled.get_mut(id) {
            *known_from = Some(self.asked);
        }
    }

    fn failed(&mut self, id: String, error: &hub_client::Error, cx: &mut Context<Self>) {
        let words = failure(error, cx);
        self.settled.remove(&id);
        self.begun.remove(&id);
        self.trouble = Some((id, words));
        cx.notify();
    }
}
