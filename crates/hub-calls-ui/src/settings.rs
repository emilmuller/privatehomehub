//! What calls use on this computer, to choose and to try out. Nothing here turns on the microphone or the camera until
//! somebody asks for it.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, Hsla, Subscription, Task, Window, canvas, div, fill, point, px, size,
};
use hub_app::{For, Section, Seen, awaited, on_awaited};
use hub_calls::{Devices, SoundTest, Testing, Trouble};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Choice, Icon, Link, Notice, StyledText, Tone, on_off, page, row, smooth,
};

use crate::{
    Calls, Now, chosen,
    devices::{Connected, Offer, Part, system_settings, trouble_in_words},
    effects::{EFFECTS, in_words, open_effects},
    mirror::Mirror,
    share::SOUND,
};

pub const CALL_SETTINGS: Section =
    Section::new("calls", "Calls", Icon::Named("call"), |window, cx| cx.new(|cx| CallSettings::new(window, cx)).into())
        .seen(Seen::App)
        .setting()
        .parts(&[
            hub_app::Part::of("Microphone", Icon::Named("call")).also("mic, nobody hears me, mikrofon"),
            hub_app::Part::of("Speakers", Icon::Named("call"))
                .also("headset, headphones, volume, i hear nothing, høyttaler"),
            hub_app::Part::of("Camera", Icon::Named("call")).also("webcam, nobody sees me, kamera"),
            hub_app::Part::of("Noise cancellation", Icon::Named("call")),
            hub_app::Part::of(SOUND, Icon::Named("call")),
        ]);

/// How often to look whether somebody connected something.
const LOOK: Duration = Duration::from_secs(2);

struct CallSettings {
    /// Nothing until calls are ready, or if this computer cannot make any.
    calls: Option<Entity<Calls>>,
    /// Draws the page again when something changes in them.
    _follow: Option<Subscription>,
    /// What somebody chose earlier, for as long as calls are not ready.
    chosen: Devices,
    /// Nothing until the first look is over.
    connected: Option<Connected>,
    test: Option<Test>,
    /// There while they try out the camera.
    mirror: Option<Entity<Mirror>>,
    /// What came out of the last test.
    result: Option<(Part, Trouble)>,
    /// The microphone was on for a while and there was nobody to hear.
    was_silent: bool,
}

struct Test {
    part: Part,
    sound: SoundTest,
    now: Testing,
    /// How loud it was so far.
    levels: Vec<f32>,
    _follow: Task<()>,
}

impl CallSettings {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The window can be there before calls are, when the app opens it again after a start.
        cx.observe_global::<Now>(|this, cx| {
            this.find_calls(cx);
            cx.notify();
        })
        .detach();
        on_awaited(cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let connected = cx.background_executor().spawn(async { Connected::now() }).await;
                let shown = this.update(cx, |this, cx| {
                    if this.connected.as_ref() != Some(&connected) {
                        this.connected = Some(connected);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                // Nobody has to look while the window is behind others.
                loop {
                    cx.background_executor().timer(LOOK).await;
                    match this.update_in(cx, |_, window, _| window.is_window_active()) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(_) => return,
                    }
                }
            }
        })
        .detach();
        let mut this = Self {
            calls: None,
            _follow: None,
            chosen: chosen::devices(),
            connected: None,
            test: None,
            mirror: None,
            result: None,
            was_silent: false,
        };
        this.find_calls(cx);
        this
    }

    fn find_calls(&mut self, cx: &mut Context<Self>) {
        (self.calls, self.mirror) = (Calls::here(cx), None);
        self._follow = self.calls.as_ref().map(|calls| cx.observe(calls, |_, _, cx| cx.notify()));
    }

    fn devices(&self, cx: &App) -> Devices {
        self.calls.as_ref().map_or_else(|| self.chosen.clone(), |calls| calls.read(cx).devices.clone())
    }

    fn change(&mut self, change: impl FnOnce(&mut Devices), cx: &mut Context<Self>) {
        (self.test, self.result, self.was_silent) = (None, None, false);
        match &self.calls {
            Some(calls) => calls.update(cx, |calls, cx| calls.use_devices(change, cx)),
            None => {
                change(&mut self.chosen);
                chosen::save_devices(&self.chosen);
            }
        }
        cx.notify();
    }

    /// Turns the microphone or the speakers on, after a click that asks for it.
    fn start(&mut self, part: Part, cx: &mut Context<Self>) {
        let Some(calls) = &self.calls else { return };
        (self.result, self.was_silent) = (None, false);
        let Calls { caller, devices, .. } = calls.read(cx);
        let sound = match part {
            Part::Microphone => caller.test_microphone(devices),
            _ => caller.test_speakers(devices),
        };
        let mut now = sound.now();
        let follow = cx.spawn(async move |this, cx| {
            while now.changed().await.is_ok() {
                let now = *now.borrow_and_update();
                if this.update(cx, |this, cx| this.follow(now, cx)).is_err() {
                    return;
                }
            }
        });
        self.test = Some(Test { part, sound, now: Testing::Starting, levels: Vec::new(), _follow: follow });
        cx.notify();
    }

    fn follow(&mut self, now: Testing, cx: &mut Context<Self>) {
        let Some(test) = &mut self.test else { return };
        match now {
            Testing::Starting => {}
            Testing::Recording { level, .. } => test.levels.push(level),
            // What was recorded is there already, and only lights up.
            Testing::Playing { level, .. } if test.part == Part::Speakers => test.levels.push(level),
            Testing::Playing { .. } => {
                self.was_silent |= matches!(test.now, Testing::Recording { heard: false, .. });
            }
            Testing::Over(trouble) => self.result = trouble.map(|trouble| (test.part, trouble)),
        }
        test.now = now;
        if matches!(now, Testing::Over(_)) {
            self.test = None;
        }
        cx.notify();
    }

    /// Turns the camera on or off, to see what it sees.
    fn look(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let caller = self.calls.as_ref().filter(|_| on).map(|calls| calls.read(cx).caller.clone());
        self.mirror = caller.map(|caller| cx.new(|cx| Mirror::new(&caller, window, cx)));
        cx.notify();
    }

    fn next(&mut self) {
        if let Some(test) = &self.test {
            test.sound.next();
        }
    }

    /// Something to choose, and to try out if it makes or hears a sound.
    fn part(&self, part: Part, devices: &Devices, first: bool, cx: &mut Context<Self>) -> Div {
        let connected = self.connected.as_ref();
        let Offer { options, ids, chosen } = connected.map(|it| it.offer(part, devices)).unwrap_or_default();
        let is_missing = connected.is_some_and(|it| it.is_missing(part, devices));
        let used = connected.and_then(|it| it.in_use(part, devices)).map(|used| used.name.clone());
        let is_none = connected.is_some() && used.is_none();
        let words = match used {
            Some(used) if is_missing => format!("Not connected. Using {used} instead."),
            Some(used) => used,
            None if is_none => match part {
                Part::Microphone => "No microphone found",
                Part::Speakers => "No speakers found",
                Part::Camera => "No camera found",
            }
            .into(),
            None => String::new(),
        };
        let pick = cx.listener(move |this, index: &usize, _, cx| {
            if let Some(id) = ids.get(*index).cloned() {
                this.change(|devices| part.choose(id, devices), cx);
            }
        });
        let choice = Choice::new(("device", part as usize), options, chosen)
            .placeholder(if is_missing { "Not connected" } else { "None" })
            .width(px(250.))
            .on_pick(move |index, window, cx| pick(&index, window, cx));
        let mut actions = Vec::new();
        if connected.is_some() && !is_none {
            actions.push(choice.into_any_element());
        }
        let is_on = match part {
            Part::Camera => self.mirror.is_some(),
            _ => self.test.as_ref().is_some_and(|test| test.part == part),
        };
        let test = Button::new(("test", part as usize), if is_on { "Stop" } else { "Test" })
            .disabled(is_none || self.calls.is_none())
            .on_click(cx.listener(move |this, _, window, cx| match part {
                Part::Camera => this.look(!is_on, window, cx),
                _ if is_on => this.next(),
                _ => this.start(part, cx),
            }));
        actions.push(div().w(px(64.)).flex().justify_end().child(test).into_any_element());
        let line = row(
            part.icon().size(px(20.)).text_color(cx.style().colors.accent_text),
            part.name(),
            words,
            actions,
            first,
            cx,
        );
        div().flex().flex_col().child(line).child(smooth(("more", part as usize)).children(self.more(part, cx)))
    }

    /// Something to turn on and off.
    fn turn(
        &self,
        (id, icon): (&'static str, Icon),
        (name, words): (&'static str, &'static str),
        on: bool,
        change: fn(&mut Devices, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        let this = cx.entity();
        let turn = move |on: bool, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.change(|devices| change(devices, on), cx));
        };
        let pick = on_off(id, name, on, cx, turn);
        row(
            icon.size(px(20.)).text_color(cx.style().colors.accent_text),
            name,
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// What a test shows and what came out of it, under the line that it belongs to.
    fn more(&self, part: Part, cx: &App) -> Option<AnyElement> {
        let style = cx.style();
        let inset = || div().px(CARD_EDGE).pb(CARD_EDGE);
        if let Some(mirror) = self.mirror.as_ref().filter(|_| part == Part::Camera) {
            let mirror = div().ml(px(34.)).max_w(px(480.)).child(mirror.clone());
            return Some(inset().child(mirror).into_any_element());
        }
        if let Some(test) = self.test.as_ref().filter(|test| test.part == part) {
            let words = match test.now {
                Testing::Recording { heard: false, .. } => "Recording. Say something.",
                Testing::Recording { .. } => "Recording. Select Stop to listen to it.",
                Testing::Playing { .. } if part == Part::Microphone => "Playing your recording",
                Testing::Playing { .. } => "Playing a test sound",
                Testing::Starting | Testing::Over(_) => "",
            };
            let played = match test.now {
                Testing::Playing { share, .. } if part == Part::Microphone => Some(share),
                _ => None,
            };
            let content = div()
                .pl(px(34.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(wave(test.levels.clone(), played, style.colors.accent, style.colors.control_border))
                .child(div().h(px(18.)).text_caption(&style).child(words));
            return Some(inset().child(content).into_any_element());
        }
        let trouble = self.result.filter(|(of, _)| *of == part).map(|(_, trouble)| trouble);
        let notice = if let Some(trouble) = trouble {
            let open = |url: &'static str| {
                Link::new("allow", "Open Windows settings", move |_, _, cx: &mut App| cx.open_url(url))
            };
            Notice::new(Tone::Critical, trouble_in_words(trouble))
                .children(system_settings(trouble).map(|url| div().flex().pt(px(4.)).child(open(url))))
        } else if self.was_silent && part == Part::Microphone {
            Notice::new(Tone::Caution, "No sound from your microphone")
                .text("Make sure that it isn't muted, or choose another one.")
        } else {
            return None;
        };
        Some(inset().child(notice).into_any_element())
    }
}

const BAR: f32 = 3.;
const GAP: f32 = 2.;

/// How loud something was, bar after bar. The newest is on the right. Once it is `played`, all of it is there at once, and
/// lights up from the left.
fn wave(levels: Vec<f32>, played: Option<f32>, lit: Hsla, dark: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let most = (bounds.size.width.as_f32() / (BAR + GAP)) as usize;
            let bars = bars(&levels, most, played.is_some());
            let empty = if played.is_some() { 0 } else { most - bars.len() };
            for n in 0..most {
                let level = n.checked_sub(empty).and_then(|n| bars.get(n)).copied().unwrap_or_default();
                let is_lit = n >= empty && played.is_none_or(|share| (n as f32 + 0.5) / most as f32 <= share);
                let high = px((bounds.size.height.as_f32() * level).max(BAR));
                let left = bounds.left() + px(n as f32 * (BAR + GAP));
                let place = Bounds::new(point(left, bounds.center().y - high / 2.), size(px(BAR), high));
                window.paint_quad(fill(place, if is_lit { lit } else { dark }).corner_radii(px(BAR / 2.)));
            }
        },
    )
    .w_full()
    .h(px(36.))
}

/// The newest levels, or all of them made to fit.
fn bars(levels: &[f32], most: usize, all: bool) -> Vec<f32> {
    if !all {
        return levels[levels.len().saturating_sub(most)..].to_vec();
    }
    let at = |n: usize| n * levels.len() / most.max(1);
    let loudest = |n| levels[at(n)..at(n + 1).max(at(n) + 1).min(levels.len())].iter().copied().fold(0., f32::max);
    if levels.is_empty() { Vec::new() } else { (0..most).map(loudest).collect() }
}

impl Render for CallSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let devices = self.devices(cx);
        let clean = self.turn(
            ("noise", Icon::Named("waveform")),
            ("Noise cancellation", "Filters out everything except voices. Turn it off to play an instrument."),
            !devices.all_sound,
            |devices, on| devices.all_sound = !on,
            cx,
        );
        let screen = self.turn(
            ("screen-sound", Icon::Named("screen-share")),
            (SOUND, "When you share your screen, others also hear what your computer plays."),
            !devices.mute_screen,
            |devices, on| devices.mute_screen = !on,
            cx,
        );
        let sound = Card::new()
            .flush()
            .child(self.part(Part::Microphone, &devices, true, cx))
            .child(clean)
            .child(self.part(Part::Speakers, &devices, false, cx))
            .child(screen);
        let look = self.calls.as_ref().map_or_else(|| chosen::look(cx), |calls| calls.read(cx).look.clone());
        let choose = Button::new("effects", "Choose")
            .disabled(self.calls.is_none())
            .on_click(|_, window, cx| open_effects(window, cx));
        let effects = row(
            Icon::Named("effects").size(px(20.)).text_color(cx.style().colors.accent_text),
            EFFECTS,
            in_words(&look),
            vec![choose.into_any_element()],
            false,
            cx,
        );
        let camera = Card::new().flush().child(self.part(Part::Camera, &devices, true, cx)).child(effects);
        let style = cx.style();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_body(&style)
            .text_color(style.colors.text)
            .when(cx.try_global::<Now>().is_some_and(|now| now.0.is_none()), |this| {
                this.child(
                    Notice::new(Tone::Critical, "This computer can't make calls").text("Restart the app to try again."),
                )
            })
            .child(
                smooth("awaited")
                    .in_gap(px(16.))
                    .children(awaited(For::Calls, cx).map(|it| it.notice().into_any_element())),
            )
            .child(camera)
            .child(sound);
        page("calls", "Calls", "Choose your camera, microphone and speakers for calls on this computer.", body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::bars;

    #[test]
    fn shows_the_newest_or_everything() {
        let levels = [0.1, 0.9, 0.2, 0.3, 0.4, 0.5];
        assert_eq!(bars(&levels, 3, false), [0.3, 0.4, 0.5]);
        assert_eq!(bars(&levels, 3, true), [0.9, 0.3, 0.5]);
        assert_eq!(bars(&levels, 12, true).len(), 12);
        assert_eq!(bars(&[], 4, true).len(), 0);
    }
}
