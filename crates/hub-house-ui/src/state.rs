//! All devices in the house, for every window that shows some of them, the way they are about to be: see [`Wishes`].

use std::{collections::HashMap, time::Duration};

use gpui_kit::{App, Context, Entity, SharedString, Window};
use hub_app::{Account, Loaded, failure, keep, online};
use hub_client::protocol::house::{ChangeDevice, Command, Device, HOUSE};
use hub_ui::Sure;
use hub_views::house::{SETTLES, ToSend, Wishes, names_of_rooms, question};
use uuid::Uuid;

/// How long words about something that did not work stay.
const COMPLAINS: Duration = Duration::from_secs(7);

pub struct House {
    all: Loaded<Vec<Device>>,
    wishes: Wishes,
    trouble: HashMap<Uuid, SharedString>,
}

impl House {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.house().await };
            Loaded::follow(cx, &[HOUSE], |this: &mut Self| &mut this.all, fetch);
            Self { all: Loaded::Loading, wishes: Wishes::default(), trouble: HashMap::new() }
        })
    }

    /// To say what is going on as long as there are none.
    pub fn loaded(&self) -> &Loaded<Vec<Device>> {
        &self.all
    }

    /// Everything there is, the way it is about to be. None until the hub has answered.
    pub fn devices(&self) -> Option<Vec<Device>> {
        Some(self.wishes.shown(self.all.ready()?))
    }

    pub fn device(&self, id: Uuid) -> Option<Device> {
        self.devices()?.into_iter().find(|device| device.id == id)
    }

    /// Why the last thing that somebody wanted from it did not work.
    pub fn trouble(&self, id: Uuid) -> Option<SharedString> {
        self.trouble.get(&id).cloned()
    }

    /// The names of all rooms, in the order of the alphabet.
    pub fn rooms(&self) -> Vec<String> {
        self.all.ready().map(|all| names_of_rooms(all)).unwrap_or_default()
    }

    /// Sets the level while somebody drags. What is between two whole percent is not worth telling anybody.
    pub fn slide(&mut self, id: Uuid, share: f32, cx: &mut Context<Self>) {
        let level = f64::from((share.clamp(0., 1.) * 100.).round());
        if self.device(id).is_some_and(|device| device.level.unwrap_or(0.) != level || device.is_on != Some(level > 0.))
        {
            self.ask(id, Command::to("level", level), false, cx);
        }
    }

    fn ask(&mut self, id: Uuid, command: Command, confirmed: bool, cx: &mut Context<Self>) {
        self.trouble.remove(&id);
        if let Some(first) = self.wishes.ask(id, command, confirmed) {
            Self::send(id, first, cx);
        }
        cx.notify();
    }

    fn send(id: Uuid, (command, confirmed): ToSend, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.use_device(id, &command, confirmed).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let turn = this.update(cx, |this, cx| this.sent(id, answer, cx))?;
            let wait = if turn.is_some() { SETTLES } else { COMPLAINS };
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                let is_done = match turn {
                    Some(turn) => this.wishes.settled(id, turn),
                    None => this.trouble.remove(&id).is_some(),
                };
                if is_done {
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Returns which turn it was, or nothing if it did not work.
    fn sent(&mut self, id: Uuid, answer: Result<(), hub_client::Error>, cx: &mut Context<Self>) -> Option<u64> {
        cx.notify();
        if let Err(error) = answer {
            self.wishes.failed(id);
            self.trouble.insert(id, failure(&error, cx));
            return None;
        }
        let (turn, next) = self.wishes.sent(id)?;
        if let Some(next) = next {
            Self::send(id, next, cx);
        }
        Some(turn)
    }

    /// For everybody at home.
    pub fn change(&mut self, id: Uuid, change: ChangeDevice, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.change_device(id, &change).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    let words = failure(&error, cx);
                    this.trouble.insert(id, words);
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

/// Lets a device do something, after asking if it has to be on purpose.
pub fn act(device: &Device, command: Command, window: &mut Window, cx: &mut App) {
    let id = device.id;
    if !device.needs_care(&command.name) {
        return House::of(cx).update(cx, |house, cx| house.ask(id, command, false, cx));
    }
    let (title, yes) = question(device, &command);
    let act = move |cx: &mut App| {
        House::of(cx).update(cx, |house, cx| house.ask(id, command.clone(), true, cx));
    };
    Sure::ask(title, "This happens immediately, even if someone is there.", yes, "Cancel", act, window, cx);
}

/// Draws a view again whenever something in the house changes.
pub fn follow_house<V: 'static>(cx: &mut Context<V>) {
    let house = House::of(cx);
    cx.observe(&house, |_, _, cx| cx.notify()).detach();
}
