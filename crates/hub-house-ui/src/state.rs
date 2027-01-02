//! All devices in the house, for every window that shows some of them, the way they are about to be: see [`Wishes`].

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use futures::future::join_all;
use gpui_kit::{App, Context, Entity, SharedString, Window};
use hub_app::{
    Account, AskHub, Loaded, Player, Players, can_undo, failure, keep, moments::until, on_change, online,
};
use hub_client::{
    Session,
    protocol::house::{
        AUTOMATIONS, AUTOMATIONS_NOW, ChangeDevice, Command, Device, FLOORS, HOUSE, HomeScene, Layout, ROOMS, Room,
        RoomHeating, UseDevice, WeekSchedule,
    },
};
use hub_ui::Sure;
use hub_views::house::{self, SETTLES, ToSend, Wishes, back, question, with_ids};
use uuid::Uuid;

/// How long words about something that did not work stay.
const COMPLAINS: Duration = Duration::from_secs(7);

pub struct House {
    all: Loaded<Vec<Device>>,
    /// The floors and rooms. A hub before 0.5.0 doesn't have them.
    layout: Loaded<Layout>,
    /// The rooms that keep a temperature. An older hub doesn't know of that.
    heating: Loaded<Vec<RoomHeating>>,
    /// The scenes that people have made here. An older hub can't keep any.
    scenes: Loaded<Vec<HomeScene>>,
    /// What happens every week. An older hub can't keep any of it.
    schedules: Loaded<Vec<WeekSchedule>>,
    wishes: Wishes,
    trouble: HashMap<Uuid, SharedString>,
    /// What only private automations have, and which one it is. Known for as long as somebody looks at it.
    own: HashMap<Uuid, (Uuid, Device)>,
    /// What this person has removed. Its windows close by themselves.
    removed: HashSet<Uuid>,
}

impl House {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.house().await.map(with_ids) };
            Loaded::follow(cx, &[HOUSE], |this: &mut Self| &mut this.all, fetch);
            let layout = |session: hub_client::Session| async move { session.layout().await };
            Loaded::follow(cx, &[ROOMS, FLOORS, "entities"], |this: &mut Self| &mut this.layout, layout);
            let heating = |session: hub_client::Session| async move { session.heating().await };
            let heating = Rc::new(Loaded::fetcher(|this: &mut Self| &mut this.heating, heating));
            let scenes = |session: hub_client::Session| async move { session.scenes().await };
            let scenes = Rc::new(Loaded::fetcher(|this: &mut Self| &mut this.scenes, scenes));
            let schedules = |session: hub_client::Session| async move { session.schedules().await };
            let schedules = Rc::new(Loaded::fetcher(|this: &mut Self| &mut this.schedules, schedules));
            heating(cx);
            scenes(cx);
            schedules(cx);
            let (heating_again, scenes_again, schedules_again) = (heating.clone(), scenes.clone(), schedules.clone());
            on_change(cx, &[AUTOMATIONS, ROOMS], move |_: &mut Self, cx| {
                heating(cx);
                scenes(cx);
                schedules(cx);
            });
            // While the smart home isn't running, such as right after a start, the hub can't say it.
            on_change(cx, &[AUTOMATIONS_NOW], move |this: &mut Self, cx| {
                if !this.has_heating() {
                    heating_again(cx);
                }
                if !this.has_scenes() {
                    scenes_again(cx);
                }
                if this.schedules().is_none() {
                    schedules_again(cx);
                }
            });
            cx.observe_self(Self::tell_players).detach();
            Self {
                all: Loaded::Loading,
                layout: Loaded::Loading,
                heating: Loaded::Loading,
                scenes: Loaded::Loading,
                schedules: Loaded::Loading,
                wishes: Wishes::default(),
                trouble: HashMap::new(),
                own: HashMap::new(),
                removed: HashSet::new(),
            }
        })
    }

    /// Everywhere in the app, people can show a photo on a TV.
    fn tell_players(&mut self, cx: &mut Context<Self>) {
        let Some(all) = self.all.ready() else { return };
        let player = |device: &Device| Player {
            id: device.id,
            name: device.name.clone().into(),
            plays: device.details.plays.clone(),
            is_tv: device.what.as_deref() == Some("tv"),
        };
        let can = |device: &&Device| device.reachable && !device.hidden && !device.details.plays.is_empty();
        let players: Vec<Player> = all.iter().filter(can).map(player).collect();
        if cx.try_global::<Players>().is_none_or(|before| before.0 != players) {
            cx.set_global(Players(players));
            cx.refresh_windows();
        }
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
        if let Some((_, own)) = self.own.get(&id) {
            return self.wishes.shown(std::slice::from_ref(own)).pop();
        }
        self.devices()?.into_iter().find(|device| device.id == id)
    }

    /// What a private automation has, as its page has just heard. Nothing if it isn't private.
    pub fn knows_own(&mut self, automation: Uuid, own: &[Device], cx: &mut Context<Self>) {
        let known = self.own.values().filter(|(of, _)| *of == automation).count();
        if known == own.len() && own.iter().all(|one| self.own.get(&one.id).is_some_and(|(_, known)| known == one)) {
            return;
        }
        self.own.retain(|_, (of, _)| *of != automation);
        self.own.extend(own.iter().map(|one| (one.id, (automation, one.clone()))));
        cx.notify();
    }

    /// Whether only a private automation has it. Then its page is the only place for it.
    pub fn is_own(&self, id: Uuid) -> bool {
        self.own.contains_key(&id)
    }

    /// Why the last thing that somebody wanted from it did not work.
    pub fn trouble(&self, id: Uuid) -> Option<SharedString> {
        self.trouble.get(&id).cloned()
    }

    pub fn is_removed_here(&self, id: Uuid) -> bool {
        self.removed.contains(&id)
    }

    pub fn has_removed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.removed.insert(id);
        cx.notify();
    }

    /// The floors and rooms, or the rooms that the devices are in as long as nobody knows more.
    pub fn layout(&self) -> Layout {
        self.layout.ready().cloned().unwrap_or_else(|| {
            let (all, none) = (self.all.ready().map(Vec::as_slice).unwrap_or_default(), Layout::default());
            let rooms = house::rooms(all, &none, true).into_iter();
            let rooms = rooms.filter_map(|room| Some(Room { id: room.id?, name: room.name?.into(), floor: None }));
            Layout { rooms: rooms.collect(), floors: Vec::new() }
        })
    }

    /// Whether the hub can keep the temperature of a room.
    pub fn has_heating(&self) -> bool {
        self.heating.ready().is_some()
    }

    /// What keeps the temperature of a room.
    pub fn heating(&self, room: Uuid) -> Option<&RoomHeating> {
        self.heating.ready()?.iter().find(|heating| heating.room == room)
    }

    /// The same for all rooms that have something.
    pub fn heated(&self) -> &[RoomHeating] {
        self.heating.ready().map(Vec::as_slice).unwrap_or_default()
    }

    /// The room that an automation keeps warm.
    pub fn heated_by(&self, automation: Uuid) -> Option<Uuid> {
        self.heating.ready()?.iter().find(|heating| heating.automation == automation).map(|heating| heating.room)
    }

    /// Whether the hub can keep scenes.
    pub fn has_scenes(&self) -> bool {
        self.scenes.ready().is_some()
    }

    /// The scene that this automation has.
    pub fn scene(&self, automation: Uuid) -> Option<&HomeScene> {
        self.scenes.ready()?.iter().find(|scene| scene.automation == automation)
    }

    /// What happens every week. None if the hub can't keep that.
    pub fn schedules(&self) -> Option<&[WeekSchedule]> {
        self.schedules.ready().map(Vec::as_slice)
    }

    /// What people call the room of a device.
    pub fn room_of(&self, device: &Device) -> Option<String> {
        let layout = self.layout();
        let room = device.room_id.and_then(|id| layout.room(id)).map(|room| layout.full_name(room));
        room.or_else(|| device.room.clone())
    }

    /// Whether the hub has a list of floors and rooms that people can change.
    pub fn has_layout(&self) -> bool {
        self.layout.ready().is_some()
    }

    /// Shows a change of the floors and rooms before the hub says so.
    pub fn expects(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.layout = Loaded::Ready(layout);
        cx.notify();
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
            self.send(id, first, cx);
        }
        cx.notify();
    }

    fn send(&self, id: Uuid, (command, confirmed): ToSend, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let own = self.own.get(&id).map(|(automation, _)| *automation);
        let answer = online(cx, async move {
            match own {
                Some(automation) => session.use_own_device(automation, id, &UseDevice { command, confirmed }).await,
                None => session.use_device(id, &command, confirmed).await,
            }
        });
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
            self.send(id, next, cx);
        }
        Some(turn)
    }

    /// For everybody at home.
    pub fn change(&mut self, id: Uuid, change: ChangeDevice, cx: &mut Context<Self>) {
        self.change_all(vec![(id, change)], cx);
    }

    /// The same for several devices. Ctrl+Z undoes it for all of them at once.
    pub fn change_all(&mut self, changes: Vec<(Uuid, ChangeDevice)>, cx: &mut Context<Self>) {
        let all = self.devices().unwrap_or_default();
        let session = Account::session(cx);
        let changes = changes.into_iter().map(|(id, change)| {
            let (session, back) = (session.clone(), back(&all, id, &change));
            async move { (id, session.change_device(id, &change).await, back) }
        });
        cx.ask(join_all(changes.collect::<Vec<_>>()), |this, answers, cx| {
            let mut undo = Vec::new();
            for (id, answer, back) in answers {
                match answer {
                    Ok(_) => undo.extend(back),
                    Err(error) => drop(this.trouble.insert(id, failure(&error, cx))),
                }
            }
            if !undo.is_empty() {
                can_undo(async move |session| all_back(&session, undo).await, cx);
            }
            cx.notify();
        })
        .detach();
    }
}

async fn all_back(session: &Session, devices: Vec<(Uuid, ChangeDevice)>) -> Result<(), hub_client::Error> {
    let back = devices.iter().map(|(id, change)| session.change_device(*id, change));
    join_all(back).await.into_iter().try_for_each(|answer| answer.map(drop))
}

/// Lets a device do something, after asking if it has to be on purpose.
pub fn act(device: &Device, command: Command, window: &mut Window, cx: &mut App) {
    let id = device.id;
    if !device.needs_care(&command) {
        return House::of(cx).update(cx, |house, cx| house.ask(id, command, false, cx));
    }
    let (title, yes) = question(device, &command);
    let confirmed = command.clone();
    let act = move |cx: &mut App| {
        House::of(cx).update(cx, |house, cx| house.ask(id, confirmed.clone(), true, cx));
    };
    let (title, words, yes) = match command.plans() {
        Some(plan) => (
            format!("Schedule “{yes}” for {}?", device.name),
            format!("It's scheduled for {}, and happens automatically, even if no one is there.", until(plan.at)),
            "Schedule",
        ),
        None => (title, "This happens immediately, even if someone is there.".into(), yes),
    };
    Sure::ask(title, words, yes, "Cancel", act, window, cx);
}

/// Draws a view again whenever something in the house changes.
pub fn follow_house<V: 'static>(cx: &mut Context<V>) {
    let house = House::of(cx);
    cx.observe(&house, |_, _, cx| cx.notify()).detach();
}
