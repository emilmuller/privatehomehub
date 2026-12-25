//! Recording a voice message where one would otherwise write.

use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, KeyDownEvent, ParentElement, Styled, Task, Window, canvas, div,
    fill, point, prelude::*, px, size,
};
use hub_app::words::length;
use hub_calls_ui::voice::{self, Recorder, Recording, VoiceMessage, system_settings, trouble_in_words};
use hub_client::Source;
use hub_ui::{ActiveStyle, Button, Icon, Link, StyledText, high};

use super::Composer;

/// Nobody is recorded without seeing it. After this long out of sight it ends, and waits to be sent.
const UNSEEN: Duration = Duration::from_millis(1500);
/// The bars that move past while somebody speaks, and how wide each is with the space after it.
const BARS: usize = 400;
const EACH: f32 = 5.;
/// The recorder says something 33 times a second. This many make one bar.
const TOGETHER: usize = 2;

/// Somebody records a voice message.
pub struct Speaking {
    recorder: Recorder,
    now: Recording,
    seconds: f32,
    /// How loud it was, the latest last.
    levels: Vec<f32>,
    heard: usize,
    drawn: Instant,
    _hears: Task<()>,
}

/// What to know about a voice message that goes with the next message.
#[derive(Clone)]
pub struct Voice {
    pub seconds: f32,
    pub waves: Vec<u8>,
}

impl Speaking {
    pub fn can_send(&self) -> bool {
        matches!(self.now, Recording::On { .. } | Recording::Full)
    }

    fn hear(&mut self, now: Recording) {
        self.now = now;
        if let Recording::On { seconds, level } = now {
            self.seconds = seconds;
            match self.levels.last_mut() {
                Some(last) if !self.heard.is_multiple_of(TOGETHER) => *last = last.max(level),
                _ => self.levels.push(level),
            }
            self.heard += 1;
            if self.levels.len() > 2 * BARS {
                self.levels.drain(..BARS);
            }
        }
    }
}

impl Composer {
    pub(super) fn speak(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let recorder = voice::record();
        let mut now = recorder.now();
        let hears = cx.spawn_in(window, async move |this, cx| {
            while now.changed().await.is_ok() {
                let recording = *now.borrow_and_update();
                let hear = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    let Some(speaking) = &mut this.speaking else { return };
                    speaking.hear(recording);
                    // Behind another window it goes on, because they may read something aloud.
                    if window.is_window_active() && speaking.can_send() && speaking.drawn.elapsed() > UNSEEN {
                        this.stop_speaking(false, window, cx);
                    }
                    cx.notify();
                };
                if this.update_in(cx, hear).is_err() {
                    return;
                }
            }
        });
        self.speaking = Some(Speaking {
            recorder,
            now: Recording::Starting,
            seconds: 0.,
            levels: Vec::new(),
            heard: 0,
            drawn: Instant::now(),
            _hears: hears,
        });
        window.focus(&self.speaks, cx);
        cx.notify();
    }

    /// Turns the microphone off. What was said is sent, or it waits next to the field.
    pub(super) fn stop_speaking(&mut self, leaves: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(speaking) = self.speaking.take() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let Some(message) = speaking.recorder.finish().await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let VoiceMessage { file, seconds, waves } = message;
                let source = Source::Memory { name: "Voice message.opus".into(), content: file.into() };
                this.wait_for(source, Some(Voice { seconds, waves }), window, cx);
                this.leaves_soon |= leaves;
                cx.notify();
            });
        })
        .detach();
        self.focus(window, cx);
        cx.notify();
    }

    fn discard_speaking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.speaking = None;
        self.focus(window, cx);
        cx.notify();
    }

    /// Instead of the field.
    pub(super) fn speaking(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let speaking = self.speaking.as_mut()?;
        speaking.drawn = Instant::now();
        let (now, seconds, is_on) = (speaking.now, speaking.seconds, speaking.can_send());
        let levels = speaking.levels[speaking.levels.len().saturating_sub(BARS)..].to_vec();
        let style = cx.style();
        let c = &style.colors;
        let discard = Button::icon_only("discard-voice", Icon::Delete, "Discard")
            .on_click(cx.listener(|this, _, window, cx| this.discard_speaking(window, cx)));
        let line = div()
            .id("speaking")
            .track_focus(&self.speaks)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let can_send = this.speaking.as_ref().is_some_and(Speaking::can_send);
                if event.keystroke.key == "enter" && can_send {
                    cx.stop_propagation();
                    this.stop_speaking(true, window, cx);
                }
            }))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(40.))
            .pl(px(2.))
            .child(div().text_color(c.text_secondary).child(discard));
        if let Recording::Failed(trouble) = now {
            let settings = system_settings(trouble).map(|url| {
                Link::new("allow-voice", "Open Windows settings", move |_, _, cx: &mut App| cx.open_url(url))
            });
            let words = div().flex_1().min_w_0().flex().gap(px(10.)).text_body(&style).text_color(c.critical);
            return Some(line.child(words.child(trouble_in_words(trouble)).children(settings)).into_any_element());
        }
        // It glows and fades once each second and a half.
        let glow = if cx.reduce_motion() || !is_on { 1. } else { 0.65 + 0.35 * (seconds * 4.2).cos() };
        let ink = c.accent;
        let bars = canvas(
            |_, _, _| {},
            move |room, (), window, _| {
                let fits = (room.size.width / px(EACH)) as usize;
                for (back, level) in levels.iter().rev().take(fits).enumerate() {
                    let height = (room.size.height * *level).max(px(3.));
                    let left = room.right() - px(EACH) * (back + 1) as f32;
                    let corner = point(left, room.top() + (room.size.height - height) / 2.);
                    // They fade away to the left.
                    let strength = 1. - 0.75 * back as f32 / fits.max(1) as f32;
                    let bar = fill(gpui_kit::Bounds::new(corner, size(px(3.), height)), ink.opacity(strength));
                    window.paint_quad(bar.corner_radii(px(1.5)));
                }
            },
        );
        let line = line
            .child(div().flex_none().size(px(10.)).rounded_full().bg(c.critical.opacity(glow)))
            .child(
                div()
                    .flex_none()
                    .min_w(px(44.))
                    .text_body(&style)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if seconds < 1. { "0:00".to_owned() } else { length(seconds.floor()) }),
            )
            .child(div().flex_1().min_w_0().h(px(26.)).child(bars.size_full()))
            .child(self.send_button(window, cx));
        Some(line.into_any_element())
    }
}
