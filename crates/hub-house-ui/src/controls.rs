//! Everything that one device can do, in a small window beside the page. What it shows depends only on what the device
//! says it understands, so it fits devices that nobody has thought of yet.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Hsla, MouseDownEvent, SharedString, Window, div, hsla, px, rgb};
use hub_app::{
    Account, Loaded, NowPlaying, weather_icon,
    words::{ago, since, time},
};
use hub_client::protocol::{
    house::{AUTOMATIC, Command, Device, DeviceKind, PRESS},
    weather::Forecast,
};
use hub_colors::Hue;
use hub_ui::{
    ActiveStyle, Button, Choice, FormGroup, Icon, Kind, Notice, Picked, Segmented, Slider, Style, StyledText, Swatch,
    Swatches, Tone, close_dialog, form_block, open_beside, region, smooth, switch,
};
use hub_views::{
    house::{self, parts as parts_of, remote::has_remote, step},
    weather::{Clock, Now},
};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{
    add, air, appliance,
    arrange::named,
    automations::AllAutomations,
    cover,
    details::find_cause,
    dial::Dial,
    from_hub, heating,
    history::{History, Place},
    page, parts, phone_remote,
    remote::{self, Remote},
    signs,
    state::{House, act},
    tile::{MenuOn, maker, menu},
    upcoming::upcoming,
};

/// A device that hasn't answered for this long may not be there any more.
const LONG_GONE: SignedDuration = SignedDuration::from_hours(30 * 24);
/// Colors that lamps look good in.
const COLORS: [Hue; 8] = [Hue::Red, Hue::Orange, Hue::Yellow, Hue::Green, Hue::Cyan, Hue::Blue, Hue::Purple, Hue::Pink];
/// More of them than this need a list.
const SIDE_BY_SIDE: usize = 4;

pub fn open(device: &Device, window: &mut Window, cx: &mut App) {
    let id = device.id;
    open_beside(
        device.name.clone(),
        px(384.),
        move |window, cx| cx.new(|cx| Controls::new(id, window, cx)),
        window,
        cx,
    );
}

struct Controls {
    id: Uuid,
    house: Entity<House>,
    /// What was measured, for a device that has more to say.
    history: Option<Entity<History>>,
    /// For a TV that has one.
    remote: Option<Entity<Remote>>,
    /// The weather, beside what heats or cools.
    forecast: Loaded<Option<Forecast>>,
}

impl Controls {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe_in(&house, window, |this, house, window, cx| {
            if house.read(cx).is_removed_here(this.id) {
                return close_dialog(window, cx);
            }
            if let Some(history) = &this.history {
                history.update(cx, |history, cx| history.renew(cx));
            }
            cx.notify();
        })
        .detach();
        let playing = NowPlaying::of(cx);
        cx.observe(&playing, |_, _, cx| cx.notify()).detach();
        let device = house.read(cx).device(id);
        if device.as_ref().is_some_and(|device| device.kind == DeviceKind::Climate) {
            let forecast = Account::session(cx);
            Loaded::fetch(cx, |this| &mut this.forecast, async move { forecast.forecast(None).await });
        }
        let has_remote = device.as_ref().is_some_and(|device| device.can(PRESS));
        let remote = has_remote.then(|| cx.new(|cx| Remote::new(id, window, cx)));
        let graph = device.and_then(|device| device.details.graph);
        let history = graph.map(|key| cx.new(|cx| History::new(id, key, Place::Beside, cx)));
        Self { id, house, history, remote, forecast: Loaded::Loading }
    }
}

/// `#rrggbb`, the way plugins want it.
fn code(color: Hsla) -> String {
    let color = color.to_rgb();
    let [r, g, b] = [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The weather right now and what comes, for whoever wonders how much to heat.
fn outside(forecast: &Forecast, style: &Style) -> Option<AnyElement> {
    let zone = TimeZone::get(&forecast.time_zone).unwrap_or_else(|_| TimeZone::system());
    let now = Now::of(forecast, Timestamp::now(), Clock { zone: &zone, region: region() })?;
    let words = [Some(now.said), now.today].into_iter().flatten().collect::<Vec<_>>().join(". ");
    let line = div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(weather_icon(now.sky, now.is_night).size(px(24.)).painted())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_body(style).child(format!("Outside {}", now.degrees)))
                .child(div().text_caption(style).child(words)),
        );
    Some(form_block().child(line).into_any_element())
}

/// What the controls do with what somebody sets: [`act`], or only keep it, such as for a scene.
pub type Acts = Rc<dyn Fn(&Device, Command, &mut Window, &mut App)>;

/// The device does it right away.
pub fn at_once() -> Acts {
    Rc::new(act)
}

fn sends(
    device: &Device,
    acts: &Acts,
    command: impl Fn(f32) -> Command + 'static,
) -> impl Fn(f32, &mut Window, &mut App) + 'static {
    let (device, acts) = (device.clone(), acts.clone());
    move |share, window, cx| acts(&device, command(share), window, cx)
}

/// How bright, how loud or how far open. None for what somebody has to say yes to at every step, which is no way to drag.
pub fn level(device: &Device, acts: &Acts, style: &Style) -> Option<Slider> {
    if !device.can("level") || device.is_careful("level") {
        return None;
    }
    let share = device.level.filter(|_| device.is_on == Some(true) || device.kind == DeviceKind::Media).unwrap_or(0.);
    let to = |share: f32| Command::to("level", f64::from((share * 100.).round()));
    let line = Slider::new("level", house::level(device.kind), share as f32 / 100., sends(device, acts, to));
    let line = line.words(format!("{}%", share.round()));
    Some(if device.kind == DeviceKind::Light { line.color(signs::tint(device, style)) } else { line })
}

/// How bright, how warm and which color.
pub fn light(device: &Device, acts: &Acts) -> Vec<AnyElement> {
    let details = &device.details;
    let mut parts = Vec::new();
    let (warmest, coolest) = (details.warmest.unwrap_or(2000.), details.coolest.unwrap_or(6500.));
    if device.can("warmth") && coolest > warmest {
        let share = details.warmth.map_or(0.3, |warmth| (warmth - warmest) / (coolest - warmest)) as f32;
        let colors =
            (0..=4).map(|part| signs::white_of(warmest + (coolest - warmest) * f64::from(part) / 4.)).collect();
        // Nobody sees a difference of less than fifty.
        let to = move |share: f32| {
            let kelvin = warmest + (coolest - warmest) * f64::from(share);
            Command::to("warmth", ((kelvin / 50.).round() * 50.).clamp(warmest, coolest))
        };
        let warmth = Slider::new("warmth", "Color temperature", share, sends(device, acts, to)).between(colors);
        let warmth = match details.warmth {
            Some(kelvin) => warmth.words(format!("{} K", hub_app::words::count(kelvin.round() as u64))),
            None => warmth,
        };
        parts.push(warmth.into_any_element());
    }
    if device.can("color") {
        let hue = details.color.as_ref().map(|_| signs::glow(device).h);
        let rainbow = (0..=12).map(|part| hsla(part as f32 / 12., 0.9, 0.62, 1.)).collect();
        let to = |share: f32| Command::to("color", code(hsla(share.min(0.999), 1., 0.6, 1.)));
        parts.push(
            Slider::new("color", "Color", hue.unwrap_or(0.), sends(device, acts, to))
                .between(rainbow)
                .into_any_element(),
        );
        let now = details.color.as_deref().and_then(Hue::written);
        let selected = COLORS.iter().position(|hue| Some(*hue) == now);
        let dots = COLORS.map(|hue| Swatch { color: rgb(hue.fill(false)).into(), name: hue.name().into(), icon: None });
        let (of, acts) = (device.clone(), acts.clone());
        let dots = Swatches::new("colors", "Color", dots.into(), selected, move |index, window, cx| {
            acts(&of, Command::to("color", COLORS[index].hex()), window, cx);
        });
        parts.push(dots.into_any_element());
    }
    parts
}

/// What it should reach: a dial for how warm it is, and a line with steps for any other number.
fn target(device: &Device, cx: &App) -> Option<AnyElement> {
    let target = device.target.filter(|_| device.can("target"))?;
    let unit = device.unit.as_deref();
    let style = cx.style();
    let details = &device.details;
    let limits = details.least.zip(details.most).filter(|(least, most)| most > least);
    let stepper = |name: &'static str, icon: &'static str, words: &'static str, turns: f64| {
        let of = device.clone();
        Button::icon_only(name, Icon::Named(icon), words)
            .large()
            .on_click(move |_, window, cx| act(&of, step(&of, turns), window, cx))
    };
    let (less, more) = (stepper("less", "minus", "Decrease", -1.), stepper("more", "add", "Increase", 1.));
    let big = house::measure(target, unit, region());
    // The nearest step to wherever somebody points.
    let nearest = {
        let of = device.clone();
        move |value: f64| step(&Device { target: Some(value), ..of.clone() }, 0.)
    };
    if let (DeviceKind::Climate, Some((least, most))) = (device.kind, limits) {
        let of = device.clone();
        let dial = Dial {
            id: "dial".into(),
            least,
            most,
            target,
            value: device.value,
            color: if device.is_on == Some(false) { style.colors.text_tertiary } else { signs::tint(device, &style) },
            big: big.into(),
            small: device
                .value
                .map(|value| format!("{} now", house::measure(value, unit, region())))
                .unwrap_or_default()
                .into(),
            on_turn: Rc::new(move |value, window, cx| {
                let command = nearest(value);
                if command.to.as_f64() != of.target {
                    act(&of, command, window, cx);
                }
            }),
        };
        let steps = div().flex().gap(px(16.)).mt(px(-34.)).child(less).child(more);
        return Some(div().flex().flex_col().items_center().child(dial).child(steps).into_any_element());
    }
    let line = limits.map(|(least, most)| {
        let share = ((target - least) / (most - least)) as f32;
        let to = move |share: f32| nearest(least + (most - least) * f64::from(share));
        Slider::new("target", "Set to", share, sends(device, &at_once(), to)).words(big.clone())
    });
    let number = line.is_none().then(|| div().text_title(&style).child(big));
    let row = div().flex().items_end().gap(px(10.)).child(less);
    let middle = div().flex_1().min_w_0().children(line).children(number);
    Some(row.child(middle).child(more).into_any_element())
}

/// The number that somebody can set, between two buttons for a step down and up.
pub fn stepper(device: &Device, acts: &Acts, cx: &App) -> Option<Div> {
    let target = device.target.filter(|_| device.can("target") && !device.is_careful("target"))?;
    let button = |key: &str, icon: &'static str, words: &'static str, turns: f64| {
        let (of, acts) = (device.clone(), acts.clone());
        Button::icon_only(named(key, device.id), Icon::Named(icon), words)
            .kind(Kind::Subtle)
            .on_click(move |_, window, cx| acts(&of, step(&of, turns), window, cx))
    };
    let words = house::measure(target, device.unit.as_deref(), region());
    let number = div().text_strong(&cx.style()).child(words);
    let (less, more) = (button("less", "minus", "Decrease", -1.), button("more", "add", "Increase", 1.));
    Some(div().flex().items_center().child(less).child(number).child(more))
}

/// Which of its modes it is in, and a list of all of them to pick another one.
pub fn mode(device: &Device, acts: &Acts) -> Option<Choice> {
    let (names, now, pick) = modes_of(device, acts)?;
    let options = names.into_iter().map(Picked::from).collect();
    Some(
        Choice::new(SharedString::from(format!("mode {}", device.id)), options, now)
            .placeholder("Choose")
            .on_pick(pick),
    )
}

type Modes<Pick> = (Vec<SharedString>, Option<usize>, Pick);

fn modes_of(device: &Device, acts: &Acts) -> Option<Modes<impl Fn(usize, &mut Window, &mut App) + 'static>> {
    let modes = &device.details.modes;
    if modes.is_empty() || !device.can("mode") {
        return None;
    }
    let names: Vec<SharedString> = modes.iter().map(|mode| house::plain(mode).into()).collect();
    let now = device.mode.as_ref().and_then(|now| modes.iter().position(|mode| mode == now));
    let (of, acts) = (device.clone(), acts.clone());
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(mode) = of.details.modes.get(index) {
            acts(&of, Command::to("mode", mode.clone()), window, cx);
        }
    };
    Some((names, now, pick))
}

fn modes(device: &Device) -> Option<AnyElement> {
    let (names, now, pick) = modes_of(device, &at_once())?;
    let letters: usize = names.iter().map(|name| name.len()).sum();
    if let (Some(now), true) = (now, names.len() <= SIDE_BY_SIDE && letters <= 24) {
        return Some(div().flex().justify_center().child(Segmented::of("mode", names, now, pick)).into_any_element());
    }
    let options = names.into_iter().map(Picked::from).collect();
    let label = match device.kind {
        DeviceKind::Media => "Source",
        DeviceKind::Setting => "Option",
        _ => "Mode",
    };
    let choice = Choice::new("mode", options, now).label(label).placeholder("Choose").in_form().on_pick(pick);
    Some(choice.into_any_element())
}

/// Says that somebody has set it by hand although an automation wants something else, or another automation has, until
/// when, and what comes then.
pub(crate) fn by_hand(device: &Device, cx: &mut App) -> Option<AnyElement> {
    let by_hand = device.details.by_hand.as_ref()?;
    let all = AllAutomations::of(cx);
    let name_of = |file: Option<&String>| all.read(cx).in_file(file?).map(|one| one.name.clone());
    let name = name_of(by_hand.automation.as_ref());
    let other = name_of(by_hand.by.as_ref().and_then(|by| by.file.as_ref()));
    let title = house::automations::by_hand(by_hand, other.as_deref(), by_hand.until.map(time).as_deref());
    let of = device.clone();
    let resume = Button::new("resume", "Resume automation")
        .on_click(move |_, window, cx| act(&of, Command::new(AUTOMATIC), window, cx));
    let words = house::automations::after_by_hand(by_hand, name.as_deref(), region());
    let notice = Notice::new(Tone::Info, title).text(words);
    Some(notice.child(div().flex().child(resume)).into_any_element())
}

/// The automations that use it, for whoever wonders why it does something. A dialog closes when one of them opens.
pub(crate) fn automations(device: &Device, is_dialog: bool, cx: &mut App) -> Option<AnyElement> {
    let (all, style) = (AllAutomations::of(cx), cx.style());
    let about: Vec<_> = all.read(cx).about(device.id).into_iter().map(|one| (one.id, one.name.clone())).collect();
    let one = move |(id, name): (Uuid, String)| {
        Button::new(SharedString::from(format!("automation {id}")), name).icon(Icon::Named("automation")).on_click(
            move |_, window, cx| {
                page::show_automation(id, cx);
                if is_dialog {
                    close_dialog(window, cx);
                }
            },
        )
    };
    (!about.is_empty()).then(|| {
        let links = div().flex().flex_wrap().gap(px(6.)).children(about.into_iter().map(one));
        let title = div().text_strong(&style).child("Automations");
        div().flex().flex_col().gap(px(8.)).child(title).child(links).into_any_element()
    })
}

/// Buttons for everything that is neither on nor off. Short ones have only an icon.
pub fn deeds(device: &Device, is_short: bool) -> Vec<Button> {
    if house::has_nothing_to_play(device) {
        return Vec::new();
    }
    let is_playing = device.state.as_deref() == Some("playing");
    let is_media = device.kind == DeviceKind::Media;
    let opens = if device.kind == DeviceKind::Lock { "door" } else { "up" };
    let known = [
        ("open", "Open", opens, true),
        ("stop", "Stop", "stop", true),
        ("close", "Close", "down", true),
        ("previous", "Previous", "skip-back", true),
        ("play", "Play", "play", !is_playing),
        ("pause", "Pause", "pause", is_playing || !is_media),
        ("next", "Next", "skip-next", true),
        ("start", "Start", "play", true),
        ("dock", "Return to dock", "home", true),
        ("lock", "Lock", "lock", device.is_on != Some(false)),
        ("unlock", "Unlock", "unlock", device.is_on != Some(true)),
        ("disarm", "Disarm", "unlock", device.is_on != Some(false)),
        ("run", "Run", "play", true),
    ];
    let known = known.into_iter().filter(|(name, _, _, fits)| *fits && device.can(name));
    let button = |(name, label, icon, _)| {
        let (of, icon) = (device.clone(), Icon::Named(icon));
        let button = if is_short { Button::icon_only(name, icon, label) } else { Button::new(name, label).icon(icon) };
        button.on_click(move |_, window, cx| act(&of, Command::new(name), window, cx))
    };
    known.map(button).collect()
}

impl Render for Controls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let Some(device) = self.house.read(cx).device(self.id) else {
            let words =
                if self.house.read(cx).loaded().ready().is_some() { "This device no longer exists" } else { "" };
            return div().text_body(&style).text_color(c.text_secondary).child(words);
        };
        let permission = remote::permission(&device, window, cx);
        let playing = cover::playing(&device, cx);
        let is_on = device.is_on == Some(true);
        let sign = signs::badge(&device, px(44.), &style);
        let switches = device.can("on") && device.can("off");
        let of = device.clone();
        let power = switches.then(|| {
            switch("power", "", is_on, cx, move |on, window, cx| {
                act(&of, Command::new(if on { "on" } else { "off" }), window, cx);
            })
        });
        // The dial says how warm it is.
        let has_dial = device.kind == DeviceKind::Climate && device.can("target") && device.reachable;
        // The title is beside the cover then.
        let how = match device.state.as_deref().filter(|_| has_dial || playing.is_some()) {
            Some(state) => house::plain(state),
            None => house::how(&device, region()),
        };
        let place = self.house.read(cx).room_of(&device);
        let heading = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(sign)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_strong(&style).child(match (how.is_empty(), &place) {
                        (true, Some(place)) => place.clone(),
                        _ => how,
                    }))
                    .children(place.map(|place| div().truncate().text_caption(&style).child(place))),
            )
            .children(power);
        // What belongs to it is shown here as well.
        let all = self.house.read(cx).devices().unwrap_or_default();
        let parts = parts_of(&device, &all);
        let settings = if device.reachable { parts::settings(&device, &parts, window, cx) } else { Vec::new() };
        let fault = parts::fault(&parts);
        let presets = device.reachable.then(|| parts::presets(&device, &parts, cx)).flatten();
        let (switches, facts) = (parts::switches(&device, &parts, cx), parts::facts(&device, &parts, cx));
        // A TV that is off has no volume and no source, and nothing plays there.
        let is_off = has_remote(&device) && !is_on;
        let modes = air::modes(&device, &at_once(), window, cx).or_else(|| modes(&device)).filter(|_| !is_off);
        let level = level(&device, &at_once(), &style).filter(|_| !is_off);
        let lamp = if device.kind == DeviceKind::Light { light(&device, &at_once()) } else { Vec::new() };
        let level = level.map(|level| {
            div().flex().items_center().gap(px(10.)).children(remote::mute(&device)).child(div().flex_1().child(level))
        });
        let remote = self.remote.clone().filter(|_| has_remote(&device) && is_on);
        // The remote control has the same.
        let deeds = if has_remote(&device) { Vec::new() } else { deeds(&device, false) };
        let deeds = (!deeds.is_empty()).then(|| div().flex().flex_wrap().justify_center().gap(px(8.)).children(deeds));
        let trouble = self.house.read(cx).trouble(self.id);
        let of = device.clone();
        let maker = maker(&device, cx);
        let appliance = appliance::why_offline(&device, &all);
        let offline = (!device.reachable).then(|| {
            let silent = match device.silent_since {
                Some(moment) => format!("It hasn't answered since {}.", since(moment)),
                None => "It doesn't answer.".into(),
            };
            let why = match (&device.details.made_by, appliance) {
                (_, Some(why)) => why,
                (Some(_), _) => "The automation that makes this device isn't running.".into(),
                (None, None) => format!("{silent} {}", device.help_if_offline()),
            };
            // Nobody misses it, so it may be broken, or an old entry of a device that is here under another name.
            let is_long_gone = device.silent_since.is_some_and(|since| since < Timestamp::now() - LONG_GONE);
            let can_go = is_long_gone && device.is_direct() && add::may_add(cx);
            let why = if can_go { format!("{why} If you don't have it any more, you can remove it.") } else { why };
            let gone = device.clone();
            let remove = can_go.then(|| {
                Button::new("remove", "Remove device")
                    .icon(Icon::Delete)
                    .kind(Kind::Subtle)
                    .on_click(move |_, window, cx| add::remove(&gone, window, cx))
            });
            let help = match maker {
                Some(automation) => Some(
                    Button::new("maker", "Show automation")
                        .icon(Icon::Named("automation"))
                        .kind(Kind::Subtle)
                        .on_click(move |_, window, cx| {
                            page::show_automation(automation, cx);
                            close_dialog(window, cx);
                        }),
                ),
                // Nobody has to look for the cause if nothing controls it yet.
                None => device.parts.as_ref().is_none_or(|parts| !parts.is_empty()).then(|| find_cause(&device.name)),
            };
            let words = div().text_body(&style).text_color(c.text_secondary).child(why);
            let can_do = div().flex().flex_wrap().gap(px(4.)).children(help).children(remove);
            div().flex().flex_col().gap(px(8.)).child(words).child(can_do)
        });
        let is_own = self.house.read(cx).is_own(self.id);
        // The graph says when it changed, and an offline device hasn't.
        let changed = device.reachable && self.history.is_none() && !is_own;
        let heats = heating::in_thermostat(&device, cx);
        let forecast = self.forecast.ready().and_then(Option::as_ref);
        let outside = forecast.filter(|_| device.reachable).and_then(|forecast| outside(forecast, &style));
        let details = device.details.inside.is_some().then(|| {
            Button::new("details", "Details").icon(Icon::Info).kind(Kind::Subtle).on_click(move |_, window, cx| {
                page::show_details(&of, cx);
                close_dialog(window, cx);
            })
        });
        let of = device.clone();
        let more = Button::icon_only("more", Icon::More, "More options").kind(Kind::Subtle);
        let more = div()
            .id("more-of-it")
            .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
                menu(&of, MenuOn::Page, event.position, window, cx);
            })
            .child(more);
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(heading)
            .child(
                smooth("trouble")
                    .in_gap(px(18.))
                    .children(trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words))),
            )
            .children(offline)
            .children(fault)
            .children(permission)
            .children(playing)
            .children(from_hub::now(&device, cx))
            .children(remote)
            .children(is_off.then(|| {
                let words = "Turn on the TV to use the remote control. Opening an app also turns it on.";
                div().text_body(&style).text_color(c.text_secondary).child(words)
            }))
            .children(by_hand(&device, cx))
            .children(level)
            .children(lamp)
            .children(target(&device, cx))
            .children(remote::apps(&device, &style).filter(|_| device.reachable))
            .children(modes)
            .children(settings)
            .children(presets)
            .children(heating::thermostat_says(&device, cx))
            .children(deeds)
            .children(phone_remote::button(&device, cx).map(|button| div().flex().justify_center().child(button)))
            .children(upcoming(&device, Place::Beside, cx))
            .children(heats)
            .children(switches)
            .children(self.history.clone())
            .children(facts)
            .children(outside.map(|outside| FormGroup::new().child(outside)))
            .children(appliance::belongs(&device, true, cx))
            .children(automations(&device, true, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_caption(&style)
                            .children(changed.then(|| format!("Last changed {}", ago(device.changed_at)))),
                    )
                    .children(details)
                    .children((!is_own).then_some(more)),
            )
    }
}
