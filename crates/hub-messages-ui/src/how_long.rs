//! Asks for how long somebody wants to share where they are.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, EventEmitter, FontWeight, Role, SharedString, Window, div, px};
use hub_app::HomeAssistant;
use hub_client::messenger::{Address, Sharing};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, region, switch};
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::chats::Chats;

/// In minutes. After the last one comes `until I stop it`.
const STEPS: [i64; 16] = [15, 30, 45, 60, 90, 120, 180, 240, 360, 480, 720, 1440, 2880, 4320, 7200, 10_080];
/// What most people want, one click away.
const USUAL: [(&str, usize); 4] = [("15 min", 0), ("1 hour", 3), ("8 hours", 9), ("No time limit", STEPS.len())];

/// Who gets to see it.
pub enum To {
    Chat(Uuid),
    /// Nobody but this person, in the chat of the two, which may begin with it.
    One {
        address: Address,
        name: SharedString,
    },
}

pub struct HowLong {
    to: To,
    /// One that goes on already and gets another end.
    sharing: Option<Sharing>,
    chats: Entity<Chats>,
    step: usize,
    with_ai: bool,
}

/// It was shared, or got another end.
pub struct Done;

impl EventEmitter<Done> for HowLong {}

impl HowLong {
    pub fn new(to: To, sharing: Option<Sharing>, chats: Entity<Chats>, _: &mut Context<Self>) -> Self {
        Self { to, sharing, chats, step: 3, with_ai: true }
    }

    fn until(&self) -> Option<Timestamp> {
        Some(Timestamp::now() + SignedDuration::from_mins(*STEPS.get(self.step)?))
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        let (chats, until) = (self.chats.read(cx), self.until());
        match &self.sharing {
            Some(sharing) => chats.share_location_until(sharing, until),
            None => {
                let chat = match &self.to {
                    To::Chat(chat) => Some(*chat),
                    To::One { address, .. } => chats.start(&[*address], "", "", false),
                };
                if let Some(chat) = chat {
                    chats.share_location(chat, until, self.with_ai);
                }
            }
        }
        cx.emit(Done);
    }

    fn set(&mut self, step: usize, cx: &mut Context<Self>) {
        self.step = step.min(STEPS.len());
        cx.notify();
    }
}

/// Such as `1 hour 30 minutes`.
fn length(minutes: i64) -> String {
    let some = |count: i64, one: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {one}s")),
    };
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    [some(days, "day"), some(hours, "hour"), some(minutes, "minute")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The time something ends, with its day if that is not today.
pub fn end(until: Timestamp, now: &ZonedDateTime) -> String {
    let until = until.to_zoned_datetime(now.time_zone().clone());
    let time = region().time(until.time());
    if until.date() == now.date() { time } else { format!("{} {time}", until.strftime("%A")) }
}

impl Render for HowLong {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_new = self.sharing.is_none();
        let (large, small): (SharedString, SharedString) = match (STEPS.get(self.step), self.until()) {
            (Some(minutes), Some(until)) => {
                (length(*minutes).into(), format!("Until {}", end(until, &ZonedDateTime::now())).into())
            }
            _ => ("No time limit".into(), "Until you turn it off".into()),
        };
        let usual = USUAL.iter().map(|&(name, step)| {
            let is_on = step == self.step;
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .h(px(30.))
                .rounded_full()
                .border_1()
                .border_color(if is_on { c.selected_border } else { c.control_border })
                .bg(if is_on { c.selected } else { c.control })
                .when(!is_on, |this| this.hover(|this| this.bg(c.control_hover)))
                .cursor_pointer()
                .text_caption(&style)
                .text_color(if is_on { c.text } else { c.text_secondary })
                .font_weight(FontWeight::MEDIUM)
                .on_click(cx.listener(move |this, _, _, cx| this.set(step, cx)))
                .child(name)
        });
        let this = cx.weak_entity();
        let ai = is_new.then(|| {
            let words = match (self.with_ai, &self.to) {
                (true, To::Chat(_)) => "For example, it can tell people in this chat when you'll be home.".into(),
                (true, To::One { name, .. }) => format!("For example, it can tell {name} when you'll be home."),
                (false, To::Chat(_)) => "Only the people in this chat can see your location.".into(),
                (false, To::One { name, .. }) => format!("Only {name} can see your location."),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(12.))
                .rounded(px(14.))
                .bg(c.subtle_hover)
                .child(switch(
                    "ai-knows",
                    format!("Share with {}", HomeAssistant::begins(cx)),
                    self.with_ai,
                    cx,
                    move |on, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.with_ai = on;
                            cx.notify();
                        });
                    },
                ))
                .child(div().text_caption(&style).child(words))
        });
        let can = hub_position::is_possible() || !is_new;
        let title = if is_new { "Share live location" } else { "Change end time" };
        let words: SharedString = match &self.to {
            _ if !is_new => "The others see the new end time right away.".into(),
            _ if !can => "Location sharing isn't supported on this computer yet. It works on Windows.".into(),
            To::Chat(_) => "Everyone in this chat can see your live location. You can stop at any time.".into(),
            To::One { name, .. } => format!("{name} can see your live location. You can stop at any time.").into(),
        };
        let step = self.step;
        div()
            .id("how-long")
            .w(px(300.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_strong(&style).child(title))
                    .child(div().text_caption(&style).child(words)),
            )
            .when(can, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            Button::icon_only("shorter", Icon::Named("minus"), "Less time")
                                .disabled(step == 0)
                                .on_click(cx.listener(move |this, _, _, cx| this.set(step.saturating_sub(1), cx))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(div().text_subtitle(&style).child(large.clone()))
                                .child(div().text_caption(&style).child(small)),
                        )
                        .child(
                            Button::icon_only("longer", Icon::Add, "More time")
                                .disabled(step == STEPS.len())
                                .on_click(cx.listener(move |this, _, _, cx| this.set(step + 1, cx))),
                        ),
                )
                .child(div().flex().gap(px(6.)).children(usual.collect::<Vec<_>>()))
                .children(ai)
                .child(
                    Button::new("share", if is_new { "Share" } else { "Save" })
                        .primary()
                        .wide()
                        .on_click(cx.listener(|this, _, _, cx| this.go(cx))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_said_in_whole_words() {
        assert_eq!(
            [15, 60, 90, 480, 1440, 10_080].map(length),
            ["15 minutes", "1 hour", "1 hour 30 minutes", "8 hours", "1 day", "7 days"]
        );
    }

    #[test]
    fn an_end_on_another_day_says_which() {
        let now: ZonedDateTime = "2026-12-23T22:00[Europe/Oslo]".parse().unwrap();
        let end = |hours| end(now.timestamp() + SignedDuration::from_hours(hours), &now);
        assert!(!end(1).contains("day"));
        assert!(end(3).starts_with("Thursday "));
    }
}
