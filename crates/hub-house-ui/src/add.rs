//! Adding a new device with the code that is printed on it, sharing one with another app, and removing one.
//!
//! The hub does the talking. A new device has no network yet, so this computer lends the hub its Bluetooth. That goes on
//! when somebody closes the window, and whoever opens it again sees how far it is.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, Hsla, SharedString, Window, canvas, div, fill, point, px, size,
};
use hub_app::{Account, AskHub, CONNECTIONS, Loaded, failure, go_to, keep, online, online_aside, say_here, words};
use hub_client::{
    Session,
    protocol::{
        Role,
        house::{ADDING, AddDevice, Adding, ChangeDevice, Device, DeviceKind, Invitation, Stage, Wifi},
    },
};
use hub_ui::{
    ActiveStyle, Button, Cheer, CopyButton, Field, FormGroup, FormOption, Icon, Link, Notice, StyledText, Sure, Tone,
    cheer, close_dialog, close_dialog_then, dialog_buttons, dialog_content, open_dialog, open_one_beside,
    progress_ring, smooth,
};
use hub_views::house::{
    self, AddStep, CodeKind, StepState, add_steps, added, grouped, kind_of_code, new_device, room_in_name,
};
use uuid::Uuid;

use crate::{
    appliance,
    arrange::{choice_of_room, may_arrange},
    automations::AllAutomations,
    nearby::{self, Added as AddedNearby, Nearby},
    remote,
    scan::{Scanned, Scanner, has_camera},
    signs,
    state::House,
};

const WIDTH: f32 = 440.;
/// Usually a device is found within a few seconds.
const LONG: Duration = Duration::from_secs(12);

/// Whether whoever is signed in may add and remove devices.
pub fn may_add(cx: &App) -> bool {
    cx.global::<Account>().me.role != Role::Child
}

/// The device that is being added from this computer.
struct Adds {
    adding: Loaded<Option<Adding>>,
    own: Option<Own>,
    /// The hub hasn't answered yet.
    is_asked: bool,
    trouble: Option<SharedString>,
}

/// One that was begun here.
struct Own {
    id: Uuid,
    code: String,
    /// Why this computer can't lend its Bluetooth.
    deaf: Option<SharedString>,
    takes_long: bool,
}

impl Adds {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: Session| async move { session.adding().await };
            Loaded::follow(cx, &[ADDING], |this: &mut Self| &mut this.adding, fetch);
            Self { adding: Loaded::Loading, own: None, is_asked: false, trouble: None }
        })
    }

    /// What there is to see: the one that was begun here, or one that somebody else is adding right now.
    fn now(&self) -> Option<&Adding> {
        let adding = self.adding.ready()?.as_ref()?;
        (self.own.as_ref().is_some_and(|own| own.id == adding.id) || !adding.stage.is_over()).then_some(adding)
    }

    fn begin(&mut self, code: String, wifi: Option<Wifi>, cx: &mut Context<Self>) {
        if self.is_asked {
            return;
        }
        (self.is_asked, self.trouble) = (true, None);
        cx.notify();
        let session = Account::session(cx);
        let new = AddDevice { code: code.clone(), wifi };
        cx.ask(async move { session.add_device(&new).await }, move |this, answer, cx| {
            this.is_asked = false;
            match answer {
                Ok(adding) => {
                    this.own = Some(Own { id: adding.id, code, deaf: None, takes_long: false });
                    this.lend(adding.id, cx);
                    this.adding = Loaded::Ready(Some(adding));
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    /// The hub uses the Bluetooth of this computer until it is done.
    fn lend(&self, id: Uuid, cx: &mut Context<Self>) {
        let lent = online_aside(cx, lend(Account::session(cx), id));
        cx.spawn(async move |this, cx| match lent.await {
            Err(words) => this.update(cx, |this, cx| this.change(id, |own| own.deaf = Some(words.into()), cx)),
            Ok(()) => Ok(()),
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LONG).await;
            this.update(cx, |this, cx| this.change(id, |own| own.takes_long = true, cx))
        })
        .detach();
    }

    fn change(&mut self, id: Uuid, change: impl FnOnce(&mut Own), cx: &mut Context<Self>) {
        if let Some(own) = self.own.as_mut().filter(|own| own.id == id) {
            change(own);
            cx.notify();
        }
    }

    /// Asks for a code again. What was going on stops.
    fn leave(&mut self, cx: &mut Context<Self>) {
        let is_over = self.now().is_none_or(|adding| adding.stage.is_over());
        (self.own, self.trouble) = (None, None);
        cx.notify();
        if is_over {
            return;
        }
        self.adding = Loaded::Ready(None);
        let session = Account::session(cx);
        cx.ask(async move { session.stop_adding().await }, |this, answer, cx| {
            if let Err(error) = answer {
                this.trouble = Some(failure(&error, cx));
                cx.notify();
            }
        })
        .detach();
    }
}

/// Does what the hub wants to do over Bluetooth, or says why this computer can't.
#[cfg(any(windows, target_os = "linux"))]
async fn lend(session: Session, id: Uuid) -> Result<(), String> {
    use hub_client::protocol::house::{AirHeard, AirReport, AirTasks};

    struct Way(Session, Uuid);

    impl hub_bluetooth::Hub for Way {
        async fn tasks(&self, from: u64) -> Option<AirTasks> {
            self.0.air_tasks(self.1, from).await.ok()
        }

        async fn heard(&self, report: AirReport) -> bool {
            self.0.air_heard(self.1, &report).await.is_ok()
        }
    }

    match hub_bluetooth::open().await {
        Ok(bluetooth) => {
            bluetooth.lend(&Way(session, id)).await;
            Ok(())
        }
        Err(deaf) => {
            let heard = vec![AirHeard::Deaf { problem: deaf.to_string() }];
            _ = session.air_heard(id, &AirReport { first: 0, heard }).await;
            Err(deaf.to_string())
        }
    }
}

/// A browser has none for this. On a Mac, the app would have to say what it needs it for before it starts.
#[cfg(not(any(windows, target_os = "linux")))]
async fn lend(_: Session, _: Uuid) -> Result<(), String> {
    Err("This version of the app can't use Bluetooth".into())
}

/// Opens the window for a new device, or the one that is open already. The device can go into a room.
pub fn open(room: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(room, window, cx));
    open_one_beside("add-device", "Add device", px(WIDTH), make, window, cx);
}

struct Form {
    adds: Entity<Adds>,
    /// Whether there is one. None until that is known.
    has_camera: Option<bool>,
    scanner: Option<Entity<Scanner>>,
    /// The camera has read something that isn't the code of a device.
    is_other_code: Option<CodeKind>,
    code: Entity<InputState>,
    wifi: [Entity<InputState>; 2],
    /// The new devices and what they are called. There can be more than one in one case.
    names: Vec<(Uuid, String, Entity<InputState>)>,
    nearby: Entity<Nearby>,
    /// A TV or speaker that was added here, by its id in the smart home.
    player: Option<Uuid>,
    /// Where the new devices go, unless the hub still knows the room of one that was here before.
    room: Option<Uuid>,
    is_room_chosen: bool,
}

/// What the window is about at the moment.
enum Page {
    Code,
    Going(Adding),
    Wifi(Adding),
    Failed(Adding),
    Added(Adding),
    Player(Uuid),
}

impl Form {
    fn new(room: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let adds = Adds::of(cx);
        cx.observe(&adds, |_, _, cx| cx.notify()).detach();
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        // What was added the last time is over once its window is closed.
        adds.update(cx, |adds, cx| {
            if adds.now().is_some_and(|adding| adding.stage.is_over()) {
                adds.leave(cx);
            }
        });
        let looks = cx.background_executor().spawn(async { has_camera() });
        cx.spawn(async move |this, cx| {
            let has_camera = looks.await;
            this.update(cx, |this: &mut Self, cx| {
                this.has_camera = Some(has_camera);
                cx.notify();
            })
        })
        .detach();
        let nearby = cx.new(Nearby::new);
        cx.observe(&nearby, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&nearby, |this, _, AddedNearby(inside), cx| {
            this.scanner = None;
            this.player = Some(*inside);
            cx.notify();
        })
        .detach();
        let mut field = |hint: &'static str, is_secret: bool, send: fn(&mut Self, &mut Context<Self>)| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(is_secret));
            cx.subscribe_in(&field, window, move |this, _, event, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    send(this, cx);
                }
            })
            .detach();
            field
        };
        let code = field("1234-567-8901", false, Self::send_code);
        let wifi = [field("", false, Self::send_wifi), field("", true, Self::send_wifi)];
        code.update(cx, |code, cx| code.focus(window, cx));
        Self {
            adds,
            has_camera: None,
            scanner: None,
            is_other_code: None,
            code,
            wifi,
            names: Vec::new(),
            nearby,
            player: None,
            room,
            is_room_chosen: false,
        }
    }

    fn page(&self, cx: &App) -> Page {
        if let Some(inside) = self.player {
            return Page::Player(inside);
        }
        match self.adds.read(cx).now().cloned() {
            None => Page::Code,
            Some(adding) if adding.stage == Stage::Added => Page::Added(adding),
            Some(adding) if adding.stage == Stage::Failed && adding.needs_wifi => Page::Wifi(adding),
            Some(adding) if adding.stage == Stage::Failed => Page::Failed(adding),
            Some(adding) => Page::Going(adding),
        }
    }

    fn send_code(&mut self, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        if !code.is_empty() {
            self.begin(code, cx);
        }
    }

    fn begin(&mut self, code: String, cx: &mut Context<Self>) {
        // The camera goes off.
        self.scanner = None;
        self.adds.update(cx, |adds, cx| adds.begin(code, None, cx));
    }

    fn send_wifi(&mut self, cx: &mut Context<Self>) {
        let [name, password] = [0, 1].map(|field| self.wifi[field].read(cx).value().to_string());
        let code = self.adds.read(cx).own.as_ref().map(|own| own.code.clone());
        if let Some(code) = code.filter(|_| !name.is_empty()) {
            self.adds.update(cx, |adds, cx| adds.begin(code, Some(Wifi { name, password }), cx));
        }
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let scanner = cx.new(Scanner::new);
        cx.subscribe(&scanner, |this, _, Scanned(code), cx| match kind_of_code(code) {
            CodeKind::Matter if this.scanner.is_some() => this.begin(code.clone(), cx),
            CodeKind::Matter => {}
            other => {
                this.is_other_code = Some(other);
                cx.notify();
            }
        })
        .detach();
        self.scanner = Some(scanner);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.names.clear();
        // The next one is probably in the same room, unless its name says otherwise.
        self.is_room_chosen = false;
        (self.is_other_code, self.player) = (None, None);
        self.adds.update(cx, |adds, cx| adds.leave(cx));
    }

    /// Where the camera shows what it sees, or the button that turns it on.
    fn camera(&self, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let place = div().w_full().h(px((WIDTH - 44.) * 9. / 16.));
        if let Some(scanner) = &self.scanner {
            return Some(place.child(scanner.clone()));
        }
        let turn_on = Button::new("scan", "Scan QR code").icon(Icon::Named("camera")).primary();
        let place = place
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .rounded(px(12.))
            .bg(style.colors.subtle_hover)
            .child(Icon::Named("qr-code").size(px(44.)).text_color(style.colors.text_secondary))
            .child(turn_on.on_click(cx.listener(|this, _, _, cx| this.scan(cx))));
        (self.has_camera == Some(true)).then_some(place)
    }

    fn ask_code(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let secondary =
            |words: SharedString| div().text_body(&style).text_color(style.colors.text_secondary).child(words);
        let (is_asked, trouble) = {
            let adds = self.adds.read(cx);
            (adds.is_asked, adds.trouble.clone())
        };
        let other = self.is_other_code.filter(|_| self.scanner.is_some()).map(|kind| match kind {
            CodeKind::HomeKit => "This QR code is for HomeKit. Look for one with the Matter logo.",
            _ => "This QR code isn't for Matter. Look for the one with the Matter logo.",
        });
        let trouble = trouble.or(other.map(Into::into));
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let plugins = is_in_charge.then(|| {
            Link::new("plugins", "Connect it with a plugin", |_, window, cx| {
                close_dialog(window, cx);
                go_to(CONNECTIONS, cx);
            })
        });
        let has_camera = self.has_camera == Some(true);
        let first = match has_camera {
            true => {
                "Hold the QR code of the device in front of the camera. It's on the device, on its box or in its manual."
            }
            false => {
                "Enter the setup code of the device. It's next to the QR code on the device, on its box or in its manual."
            }
        };
        let field = Field::new(&self.code, if has_camera { "Or enter the setup code" } else { "Setup code" })
            .disabled(is_asked)
            .hint("Is the device in another app already? Share it from there to get a new code.");
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(nearby::list(&self.nearby, cx))
            .child(secondary(first.into()))
            .children(self.camera(cx))
            .child(FormGroup::new().child(field))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(6.))
                    .text_caption(&style)
                    .child("TVs and speakers appear here while they're on. No Matter logo on it?")
                    .children(plugins)
                    .when(!is_in_charge, |this| this.child("An administrator can connect it with a plugin.")),
            );
        let is_empty = self.code.read(cx).value().trim().is_empty();
        page(content, window, cx).child(told(trouble.map(|words| Notice::new(Tone::Caution, words)))).child(
            dialog_buttons(
                Button::new("add", "Continue")
                    .primary()
                    .disabled(is_empty)
                    .busy(is_asked)
                    .on_click(cx.listener(|this, _, _, cx| this.send_code(cx))),
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }

    /// How far it is.
    fn going(&mut self, adding: &Adding, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let steps = add_steps(adding.stage).map(|step| step_line(step, cx));
        let (deaf, takes_long, is_own) = match &self.adds.read(cx).own {
            Some(own) if own.id == adding.id => (own.deaf.clone(), own.takes_long, true),
            _ => (None, false, false),
        };
        let hint = match (adding.stage, deaf) {
            (Stage::Looks, Some(why)) => {
                let words = "New devices are found with Bluetooth. One that is in your network already is still found.";
                Some(Notice::new(Tone::Caution, why).text(words))
            }
            (Stage::Looks, None) if takes_long => {
                let words = "Keep it close to this computer. Turn it off and on again: most devices can only be added \
                             for a few minutes after that. If it was used before, reset it first.";
                Some(Notice::new(Tone::Info, "Still looking for the device").text(words))
            }
            _ => None,
        };
        let network = adding.network.as_ref().filter(|_| adding.stage >= Stage::Connects);
        let network = network.map(|network| div().text_caption(&style).child(format!("Network: {network}")));
        let whose = (!is_own).then(|| div().text_caption(&style).child("Someone else at home is adding this device."));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_subtitle(&style).child(new_device(adding)))
            .child(div().flex().flex_col().gap(px(12.)).children(steps))
            .children(network)
            .children(whose);
        page(content, window, cx).child(told(hint)).child(dialog_buttons(
            Button::new("close", "Hide").on_click(|_, window, cx| close_dialog(window, cx)),
            Button::new("stop", "Cancel").on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
            None,
            cx,
        ))
    }

    fn ask_wifi(&mut self, adding: &Adding, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let is_asked = self.adds.read(cx).is_asked;
        let [name, password] = &self.wifi;
        let fields = FormGroup::new()
            .child(Field::new(name, "Wi-Fi network").disabled(is_asked))
            .child(Field::new(password, "Password").password().disabled(is_asked));
        let why = adding.problem.clone().unwrap_or_else(|| "This device needs a Wi-Fi network".into());
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_subtitle(&style).child(new_device(adding)))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(format!("{why}.")))
            .child(fields)
            .child(div().text_caption(&style).child("The hub saves the password encrypted, for the next device."));
        let is_empty = name.read(cx).value().is_empty();
        page(content, window, cx).child(dialog_buttons(
            Button::new("add", "Continue")
                .primary()
                .disabled(is_empty)
                .busy(is_asked)
                .on_click(cx.listener(|this, _, _, cx| this.send_wifi(cx))),
            Button::new("leave", "Cancel").on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
            None,
            cx,
        ))
    }

    fn failed(&mut self, adding: &Adding, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let why = adding.problem.clone().unwrap_or_default();
        let (code, is_asked) = {
            let adds = self.adds.read(cx);
            (adds.own.as_ref().map(|own| own.code.clone()), adds.is_asked)
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_subtitle(&style).child(new_device(adding)))
            .child(Notice::new(Tone::Critical, "Couldn't add the device").text(format!("{why}.")));
        let again = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            if let Some(code) = code.clone() {
                this.begin(code, cx);
            }
        });
        page(content, window, cx).child(dialog_buttons(
            Button::new("again", "Try again").primary().busy(is_asked).on_click(again),
            Button::new("leave", "Use another code").on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
            None,
            cx,
        ))
    }

    /// The parts of the device that is new now.
    fn made(inside: Option<Uuid>, cx: &mut App) -> Vec<Device> {
        let mut all = House::of(cx).read(cx).devices().unwrap_or_default();
        all.retain(|device| device.details.inside.is_some() && device.details.inside == inside);
        all
    }

    /// A TV may still ask whether this home can control it.
    fn player(&mut self, inside: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let made = Self::made(Some(inside), cx);
        let needs_permission = made.iter().any(|one| one.details.needs_permission);
        let trouble = made.first().and_then(|one| House::of(cx).read(cx).trouble(one.id));
        let notice = made.first().and_then(|one| remote::permission(one, window, cx));
        let notice = notice.map(|notice| {
            let trouble = trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
            div().flex().flex_col().gap(px(12.)).child(notice).children(trouble).into_any_element()
        });
        let words = match needs_permission {
            true => "It has to allow the connection",
            false => "Connected with your network",
        };
        self.named(made, ("Device added".into(), words.into()), notice, window, cx)
    }

    fn added(&mut self, adding: &Adding, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, words) = added(adding);
        let made = Self::made(adding.device, cx);
        self.named(made, (title.into(), words), None, window, cx)
    }

    /// Asks what the new device is called, and where it is.
    fn named(
        &mut self,
        made: Vec<Device>,
        (title, words): (String, String),
        notice: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let switch = made.iter().find(|one| one.kind == DeviceKind::Switch && appliance::can_show_as(one, cx)).cloned();
        for device in made {
            if self.names.iter().all(|(id, ..)| *id != device.id) {
                let name = device.name.clone();
                let field = cx.new(|cx| InputState::new(window, cx).default_value(name.clone()));
                cx.subscribe_in(&field, window, |this, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save(cx);
                        close_dialog(window, cx);
                    }
                })
                .detach();
                if self.names.is_empty() {
                    field.update(cx, |field, cx| field.focus(window, cx));
                }
                self.names.push((device.id, device.name, field));
            }
        }
        let fields = self.names.iter().enumerate().map(|(index, (.., field))| {
            let label = if self.names.len() > 1 { format!("Name {}", index + 1) } else { "Name".to_owned() };
            Field::new(field, label)
        });
        let this = cx.weak_entity();
        let pick = move |room: Option<Uuid>, _: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| {
                (this.room, this.is_room_chosen) = (room, true);
                cx.notify();
            });
        };
        let layout = may_arrange(cx).then(|| House::of(cx).read(cx).layout());
        let room = layout.and_then(|layout| choice_of_room(&layout, self.room(cx), pick));
        let heading = it_worked(title, words, cx);
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(heading)
            .children(notice)
            .when(!self.names.is_empty(), |this| this.child(FormGroup::new().children(fields).children(room)))
            .children(switch.map(|switch| FormGroup::new().child(self.show_as(switch, cx))));
        page(content, window, cx).child(dialog_buttons(
            Button::new("done", "Done").primary().on_click(cx.listener(|this, _, window, cx| {
                this.save(cx);
                close_dialog(window, cx);
            })),
            Button::new("next", "Add another device").on_click(cx.listener(|this, _, window, cx| {
                this.save(cx);
                this.code.update(cx, |code, cx| code.set_value("", window, cx));
                this.leave(cx);
            })),
            None,
            cx,
        ))
    }

    /// Nobody adds a plug for its own sake.
    fn show_as(&self, switch: Device, cx: &mut Context<Self>) -> FormOption {
        FormOption::new("show-as", "Show as lamp or appliance")
            .text("For a lamp, heater or fan that it turns on and off")
            .picture(signs::named("floor-lamp").size(px(28.)).painted())
            .on_click(cx.listener(move |this, _, window, cx| {
                let mut switch = switch.clone();
                if let Some((.., field)) = this.names.iter().find(|(id, ..)| *id == switch.id) {
                    switch.name = field.read(cx).value().trim().to_owned();
                }
                let room = this.room(cx);
                this.save(cx);
                close_dialog_then(window, cx, move |window, cx| {
                    appliance::open_new(Some(&switch), room, window, cx);
                });
            }))
    }

    /// Where the new devices are once this is saved.
    fn room(&self, cx: &mut App) -> Option<Uuid> {
        let house = House::of(cx).read(cx);
        let now = || self.names.iter().find_map(|(id, ..)| house.device(*id)?.room_id);
        let named = || self.names.iter().find_map(|(_, name, _)| room_in_name(name, &house.layout().rooms));
        let room = if self.is_room_chosen { self.room } else { now().or_else(named).or(self.room) };
        // Somebody can remove it in the meantime.
        room.filter(|id| house.layout().room(*id).is_some())
    }

    /// Ctrl+Z undoes all of it at once.
    fn save(&mut self, cx: &mut Context<Self>) {
        let (room, may_move) = (self.room(cx), may_arrange(cx));
        let house = House::of(cx);
        let mut changes = Vec::new();
        for (id, before, field) in std::mem::take(&mut self.names) {
            let name = field.read(cx).value().trim().to_owned();
            let mut change = ChangeDevice::default();
            if !name.is_empty() && name != before {
                change.name = Some(name);
            }
            let house = house.read(cx);
            if may_move && house.device(id).is_some_and(|device| device.room_id != room) {
                change.room_id = room;
                change.room = Some(room.and_then(|id| Some(house.layout().room(id)?.name.clone())).unwrap_or_default());
            }
            if change != ChangeDevice::default() {
                changes.push((id, change));
            }
        }
        if !changes.is_empty() {
            house.update(cx, |house, cx| house.change_all(changes, cx));
        }
    }
}

/// What is above the buttons of the window.
fn page(content: impl IntoElement, window: &Window, cx: &App) -> Div {
    div().flex().flex_col().gap(px(12.)).child(dialog_content(content, window, cx))
}

fn told(notice: Option<Notice>) -> impl IntoElement {
    smooth("told").in_gap(px(12.)).children(notice)
}

fn step_line(step: AddStep, cx: &App) -> Div {
    const SIGN: gpui_kit::Pixels = px(20.);
    let style = cx.style();
    let c = &style.colors;
    let sign = div().flex().flex_none().items_center().justify_center().size(SIGN);
    let sign: AnyElement = match step.state {
        StepState::Done => sign.child(Icon::Check.size(px(16.)).text_color(c.added)).into_any_element(),
        StepState::Now => sign.child(progress_ring("now", px(18.), cx)).into_any_element(),
        StepState::Next => {
            sign.child(div().size(px(6.)).rounded_full().bg(c.text_tertiary.opacity(0.5))).into_any_element()
        }
    };
    let words = div().text_body(&style).child(step.words);
    let words = if step.state == StepState::Next { words.text_color(c.text_tertiary) } else { words };
    div().flex().items_center().gap(px(12.)).child(sign).child(words)
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.page(cx) {
            Page::Code => self.ask_code(window, cx),
            Page::Going(adding) => self.going(&adding, window, cx),
            Page::Wifi(adding) => self.ask_wifi(&adding, window, cx),
            Page::Failed(adding) => self.failed(&adding, window, cx),
            Page::Added(adding) => self.added(&adding, window, cx),
            Page::Player(inside) => self.player(inside, window, cx),
        }
    }
}

/// Asks before a device leaves this home.
pub fn remove(device: &Device, window: &mut Window, cx: &mut App) {
    let (id, name) = (device.id, device.name.clone());
    let words = match device.reachable {
        _ if !device.is_matter() => "The hub can't control it any more until you add it again. Its history is kept.",
        true => "The device leaves your network and can be added again later. Its history is kept.",
        false => "It's offline, so you have to reset it before you can add it again. Its history is kept.",
    };
    let all = AllAutomations::of(cx);
    let names: Vec<&str> = all.read(cx).about(id).into_iter().map(|one| &*one.name).collect();
    let words = [Some(words.into()), house::automations::after_removal(&names)];
    let words = words.into_iter().flatten().collect::<Vec<String>>().join(" ");
    let act = move |cx: &mut App| {
        let (session, name) = (Account::session(cx), name.clone());
        let removed = online(cx, async move { session.remove_device(id).await });
        cx.spawn(async move |cx| {
            let removed = removed.await;
            cx.update(|cx| {
                if removed.is_ok() {
                    House::of(cx).update(cx, |house, cx| house.has_removed(id, cx));
                }
                let words = match removed {
                    Ok(removed) if removed.needs_reset => {
                        format!("{name} removed. It was offline, so reset it before you add it again").into()
                    }
                    Ok(_) => format!("{name} removed").into(),
                    Err(error) => failure(&error, cx),
                };
                say_here(words, cx);
            });
        })
        .detach();
    };
    Sure::lose(format!("Remove {}?", device.name), words, "Remove", act, window, cx);
}

/// Shows a code with which another app can add this device as well.
pub fn share(device: &Device, window: &mut Window, cx: &mut App) {
    let id = device.id;
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Share::new(id, cx));
    open_dialog(format!("Share {}", device.name), px(360.), make, window, cx);
}

struct Share {
    invitation: Loaded<Invitation>,
}

impl Share {
    fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        cx.ask(async move { session.invite_to_device(id).await }, |this, answer, cx| {
            this.invitation = match answer {
                Ok(invitation) => Loaded::Ready(invitation),
                Err(error) => Loaded::Failed(failure(&error, cx)),
            };
            cx.notify();
        })
        .detach();
        Self { invitation: Loaded::Loading }
    }
}

/// How large the QR code is, with the white around it that cameras need.
pub const CODE: f32 = 220.;

/// Black on white in every look of the app, because many cameras can't read it the other way around.
pub fn drawn(code: &str) -> Option<impl IntoElement + use<>> {
    let code = qrcode::QrCode::new(code).ok()?;
    let (dots, inside) = (code.width(), code.to_colors());
    let paint = move |bounds: gpui_kit::Bounds<gpui_kit::Pixels>, (): (), window: &mut Window, _: &mut App| {
        // On whole pixels of the screen, or thin lines would show between the dots.
        let scale = window.scale_factor();
        let dot = (bounds.size.width.as_f32() * scale / dots as f32).floor().max(1.) / scale;
        let edge = (bounds.size.width.as_f32() - dot * dots as f32) / 2.;
        let start = bounds.origin + point(px(edge), px(edge));
        let black: Hsla = gpui_kit::black();
        for (at, _) in inside.iter().enumerate().filter(|(_, color)| **color == qrcode::Color::Dark) {
            let place = start + point(px(dot * (at % dots) as f32), px(dot * (at / dots) as f32));
            window.paint_quad(fill(gpui_kit::Bounds { origin: place, size: size(px(dot), px(dot)) }, black));
        }
    };
    let code = canvas(|_, _, _| (), paint).size(px(CODE - 40.));
    let place = div().flex().flex_none().items_center().justify_center().size(px(CODE)).rounded(px(16.));
    Some(place.bg(gpui_kit::white()).child(code))
}

/// What was added just now.
pub fn it_worked(title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    let sign = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(44.))
        .rounded_full()
        .bg(style.colors.added.opacity(0.16))
        .child(Icon::Check.size(px(22.)).text_color(style.colors.added))
        .children(cheer(Cheer::Sparks(style.colors.added), 1, px(44.)));
    div().flex().items_center().gap(px(14.)).child(sign).child(
        div()
            .min_w_0()
            .child(div().text_subtitle(&style).child(title.into()))
            .child(div().text_caption(&style).child(words.into())),
    )
}

/// The code of a device for another app, to scan or to enter there.
pub fn code_for_another_app(invitation: &Invitation, cx: &App) -> Div {
    let style = cx.style();
    let digits = grouped(&invitation.digits);
    let row = div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(div().text_title(&style).child(digits.clone()))
        .child(CopyButton::new("digits", "Copy setup code", digits));
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(14.))
        .children(drawn(&invitation.qr))
        .child(row)
        .child(div().text_caption(&style).child(format!("Valid until {}", words::time(invitation.until))))
}

impl Render for Share {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let middle = || div().flex().flex_col().items_center().gap(px(14.));
        let content = match &self.invitation {
            Loaded::Loading => middle().justify_center().h(px(CODE)).child(progress_ring("asks", px(28.), cx)),
            Loaded::Failed(words) => {
                div().child(Notice::new(Tone::Critical, "Couldn't create a code").text(words.clone()))
            }
            Loaded::Ready(invitation) => code_for_another_app(invitation, cx),
        };
        let about = "Scan this QR code or enter the setup code in the other app, such as Google Home, Apple Home or \
                     Home Assistant. Both apps can control the device then.";
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .child(content);
        page(content, window, cx).child(dialog_buttons(
            Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx)),
            div(),
            None,
            cx,
        ))
    }
}
