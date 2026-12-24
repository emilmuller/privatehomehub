//! What the AI does by itself for whoever is signed in: when it works, and a way to pause it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Pixels, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, failure, online,
    words::{ago, capital},
};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, AnswerWatch, Passing, PersonWatch, Schedule, ScheduleChange, Watch, When},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, Style, StyledText, Tone, row, switch};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{bubble::WIDTH, ideas::Noticed, page::Assistant};

pub const NAME: &str = "Tasks";

pub struct Jobs {
    noticed: Entity<Noticed>,
    schedules: Loaded<Vec<Schedule>>,
    /// The one that shows its details.
    opened: Option<Uuid>,
    trouble: Option<SharedString>,
}

/// Show everything that was said about this job.
pub struct ShowTopic(pub Uuid);

impl EventEmitter<ShowTopic> for Jobs {}

impl Jobs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let noticed = cx.new(Noticed::new);
        cx.subscribe(&noticed, |_, _, ShowTopic(topic), cx| cx.emit(ShowTopic(*topic))).detach();
        let mut this = Self { noticed, schedules: Loaded::Loading, opened: None, trouble: None };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::SchedulesChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    /// Somebody comes back to the list. What is next stands at the top again.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.schedules {
            all.sort_by_key(|schedule| (schedule.next_at.is_none(), schedule.next_at));
            cx.notify();
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        // While somebody looks at the list, everything stays where it is, so that no press hits what has just moved there.
        let places: Vec<Uuid> = self.schedules.ready().into_iter().flatten().map(|schedule| schedule.id).collect();
        let schedules = async move {
            let all = ai.schedules().await?;
            let mut all: Vec<Schedule> = all.into_iter().filter(|schedule| !schedule.is_over()).collect();
            all.sort_by_key(|schedule| places.iter().position(|id| *id == schedule.id).unwrap_or(places.len()));
            Ok(all)
        };
        Loaded::fetch(cx, |this: &mut Self| &mut this.schedules, schedules);
    }

    /// How many are not paused.
    pub fn running(&self) -> usize {
        self.schedules.ready().map_or(0, |all| all.iter().filter(|job| job.enabled).count())
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                if this.trouble.is_some() {
                    // What was shown ahead of the hub may not be true.
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn turn(&mut self, id: Uuid, enabled: bool, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.schedules
            && let Some(schedule) = all.iter_mut().find(|schedule| schedule.id == id)
        {
            schedule.enabled = enabled;
        }
        let ai = Account::session(cx).ai();
        let change = ScheduleChange { enabled: Some(enabled), ..Default::default() };
        self.ask(async move { ai.change_schedule(id, &change).await.map(drop) }, cx);
    }

    fn remove_schedule(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.schedules {
            all.retain(|schedule| schedule.id != id);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.remove_schedule(id).await }, cx);
    }

    fn trouble(&self) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        Some(Notice::new(Tone::Caution, "Something went wrong").text(words).into_any_element())
    }

    fn all(&self, cx: &Context<Self>) -> AnyElement {
        self.schedules.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Clock,
                    "No tasks yet",
                    "Ask for a reminder, a daily website check, or an alert when something changes.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, schedule)| self.schedule(schedule, (index, all.len()), cx));
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }

    fn schedule(&self, schedule: &Schedule, (index, count): (usize, usize), cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, conversation) = (schedule.id, schedule.conversation);
        let number = id.as_u64_pair().1;
        let is_open = self.opened == Some(id);
        let icon = if schedule.watches.is_some() { Icon::Eye } else { Icon::Clock };
        let color = if schedule.enabled { c.accent_text } else { c.text_disabled };
        let this = cx.weak_entity();
        let turn = switch(("turn", number), "", schedule.enabled, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn(id, on, cx));
        });
        // Turning it on and off does not open it.
        let turn = div().id(("around", number)).on_click(|_, _, cx| cx.stop_propagation()).child(turn);
        let line = row(
            icon.size(px(20.)).text_color(color),
            schedule.title.clone(),
            when(schedule, Timestamp::now()),
            vec![turn.into_any_element()],
            index == 0,
            cx,
        );
        let details = || {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pt(px(4.))
                .pl(px(56.))
                .pr(px(20.))
                .pb(px(18.))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .line_height(px(21.))
                        .child(schedule.instructions.clone()),
                )
                .children(schedule.problem.clone().map(|problem| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_caption(&style)
                        .child(Icon::Warning.size(px(14.)).text_color(c.waiting_text))
                        .child(div().flex_1().min_w_0().child(problem))
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new(("conversation", number), "Results")
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(ShowTopic(conversation)))),
                        )
                        .child(
                            Button::new(("remove", number), "Remove")
                                .kind(Kind::Danger)
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_schedule(id, cx))),
                        )
                        .child(div().flex_1())
                        .child(div().text_caption(&style).text_color(c.text_tertiary).child(worked(schedule))),
                )
        };
        div()
            .child(
                div()
                    .id(("schedule", number))
                    .cursor_pointer()
                    .map(|this| edges(this, index == 0, index + 1 == count && !is_open, &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.opened = (this.opened != Some(id)).then_some(id);
                        cx.notify();
                    }))
                    .child(line),
            )
            .when(is_open, |this| this.child(details()))
            .into_any_element()
    }
}

impl Render for Jobs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = "How much your assistant does without being asked. Even at the highest level, it asks before writing \
                     to people outside your home, paying for something, unlocking a door or deleting something \
                     permanently.";
        let asked = "Tasks run on your hub, even when your computer is off. Results show up in your chat. To add or \
                     change a task, ask your assistant.";
        let section = |title: &'static str, words: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_subtitle(&style).child(title))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
        };
        div().id("jobs").size_full().overflow_y_scroll().child(
            div().flex().justify_center().px(px(24.)).pt(px(16.)).pb(px(48.)).child(
                div()
                    .w_full()
                    .max_w(px(WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(section("Autonomy", words))
                    .child(self.noticed.clone())
                    .child(section("Your tasks", asked).pt(px(16.)))
                    .children(self.trouble())
                    .child(self.all(cx)),
            ),
        )
    }
}

/// The light under the pointer has the corners of the card, where the row touches them.
pub fn edges<E: Styled>(row: E, is_first: bool, is_last: bool, style: &Style) -> E {
    let round = |row: E, is_there: bool, with: fn(E, Pixels) -> E| {
        if is_there { with(row, style.metrics.card_radius) } else { row }
    };
    round(round(row, is_first, |row, radius| row.rounded_t(radius)), is_last, |row, radius| row.rounded_b(radius))
}

pub fn nothing(icon: Icon, title: &'static str, text: &'static str, cx: &App) -> AnyElement {
    let style = cx.style();
    let words = div().flex().flex_col().items_center().gap(px(6.)).py(px(28.)).px(px(24.)).text_center();
    let words = words
        .child(icon.size(px(24.)).text_color(style.colors.accent_text).mb(px(6.)))
        .child(div().text_strong(&style).child(title))
        .child(div().max_w(px(460.)).text_body(&style).text_color(style.colors.text_secondary).child(text));
    Card::new().child(words).into_any_element()
}

/// When it works, such as `Weekdays at 07:00 · Next on Thursday at 07:00`.
fn when(schedule: &Schedule, now: Timestamp) -> String {
    let zone = TimeZone::get(&schedule.time_zone).unwrap_or(TimeZone::system());
    let looks = match (&schedule.watches, &schedule.when) {
        (Some(Watch::Happens(_)), When::EveryMinutes(_)) => "Every time it happens".into(),
        (Some(Watch::Happens(_) | Watch::Answer(_)), When::Once(at)) => format!("Until {}", soon(*at, now, &zone)),
        (Some(Watch::Home(_) | Watch::Private(_) | Watch::Person(_)), When::EveryMinutes(_))
        | (Some(_), When::EveryMinutes(..=10)) => "When it changes".into(),
        (_, when) => often(when),
    };
    let watches = schedule.watches.as_ref().map(|watch| match watch {
        Watch::WebPage(address) => {
            let host = address.split("//").nth(1).unwrap_or(address).split('/').next().unwrap_or_default();
            format!("Watches {}", host.trim_start_matches("www."))
        }
        Watch::Home(_) => "Watches shared data".into(),
        Watch::Private(_) => "Watches your private data".into(),
        Watch::Person(PersonWatch { name, place, when, .. }) => match when {
            Passing::Comes => format!("When {name} arrives at {place}"),
            Passing::Leaves => format!("When {name} leaves {place}"),
        },
        Watch::Happens(what) => format!("Waits until {}", what.trim_end_matches('.')),
        Watch::Answer(AnswerWatch { from, .. }) => format!("Waits for a reply from {from}"),
    });
    let next = if !schedule.enabled {
        Some("Paused".into())
    } else if schedule.watches.is_some() {
        None
    } else {
        schedule.next_at.map(|at| soon(at, now, &zone))
    };
    let next = match (&schedule.when, next) {
        (When::Once(_), Some(next)) => Some(capital(&next)),
        (_, Some(next)) if schedule.enabled => Some(format!("Next: {next}")),
        (_, next) => next,
    };
    [watches, Some(looks), next].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Who works on it, since when, and what that costs, such as `Last worked on it an hour ago · Haiku · $0.12 in 30 days`.
fn worked(schedule: &Schedule) -> String {
    let last = schedule.last_at.map(|at| format!("Last run {}", ago(at)));
    let cost = schedule.dollars.filter(|dollars| *dollars > 0.).map(|dollars| match dollars {
        ..0.01 => "less than $0.01 in the last 30 days".into(),
        _ => format!("${dollars:.2} in the last 30 days"),
    });
    [last, schedule.model.clone(), cost].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn soon(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (then, today) = (zone.to_datetime(at), zone.to_datetime(now).date());
    let time = hub_ui::region().time(then.time());
    let days = then.date().since(today).map_or(i32::MAX, |span| span.get_days());
    match days {
        ..=0 => format!("today at {time}"),
        1 => format!("tomorrow at {time}"),
        2..=6 => format!("on {} at {time}", then.strftime("%A")),
        _ => format!("on {} at {time}", then.strftime("%-d %B")),
    }
}

/// The usual ways to repeat something, in words. Empty when there are none for it, and for what happens only once.
fn often(when: &When) -> String {
    const DAYS: [(&str, &str); 7] = [
        ("SUN", "Sunday"),
        ("MON", "Monday"),
        ("TUE", "Tuesday"),
        ("WED", "Wednesday"),
        ("THU", "Thursday"),
        ("FRI", "Friday"),
        ("SAT", "Saturday"),
    ];
    let every = |minutes: u32| match minutes {
        1 => "Every minute".into(),
        60 => "Every hour".into(),
        1440 => "Every day".into(),
        minutes if minutes % 1440 == 0 => format!("Every {} days", minutes / 1440),
        minutes if minutes % 60 == 0 => format!("Every {} hours", minutes / 60),
        minutes => format!("Every {minutes} minutes"),
    };
    let rule = match when {
        When::Once(_) => return String::new(),
        When::EveryMinutes(minutes) => return every(*minutes),
        When::Cron(rule) => rule.to_uppercase(),
    };
    let parts: Vec<&str> = rule.split_whitespace().collect();
    let &[minute, hour, day, month, weekday] = parts.as_slice() else { return String::new() };
    if let ("*", "*", "*", "*", Some(Ok(minutes))) =
        (hour, day, month, weekday, minute.strip_prefix("*/").map(str::parse))
    {
        return every(minutes);
    }
    let (Ok(minute), "*") = (minute.parse::<i8>(), month) else { return String::new() };
    if (hour, day, weekday) == ("*", "*", "*") {
        return every(60);
    }
    let times: Option<Vec<String>> = hour
        .split(',')
        .map(|hour| Some(hub_ui::region().time(jiff::civil::Time::new(hour.parse().ok()?, minute, 0, 0).ok()?)))
        .collect();
    let Some(times) = times else { return String::new() };
    let name = |day: &str| {
        let number = day.parse::<usize>().ok().map(|day| day % 7);
        DAYS.iter()
            .enumerate()
            .find(|(index, (short, _))| number == Some(*index) || *short == day)
            .map(|(_, day)| day.1)
    };
    let days = match (day, weekday) {
        ("*", "*") => "Every day".into(),
        ("*", "1-5" | "MON-FRI") => "Every weekday".into(),
        ("*", "0,6" | "6,0" | "SAT,SUN" | "SUN,SAT" | "6-7" | "6,7") => "Every weekend".into(),
        ("*", days) => match days.split(',').map(name).collect::<Option<Vec<_>>>() {
            Some(names) => format!("Every {}", list(&names)),
            None => return String::new(),
        },
        (day, "*") if day.parse::<u8>().is_ok() => format!("On day {day} of every month"),
        _ => return String::new(),
    };
    format!("{days} at {}", list(&times))
}

/// Such as `Monday, Tuesday and Friday`.
fn list(words: &[impl AsRef<str>]) -> String {
    let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_become_words() {
        let time = |hour| hub_ui::region().time(jiff::civil::time(hour, 0, 0, 0));
        let cron = |rule: &str| often(&When::Cron(rule.into()));
        assert_eq!(cron("0 7 * * MON-FRI"), format!("Every weekday at {}", time(7)));
        assert_eq!(cron("0 8,20 * * *"), format!("Every day at {} and {}", time(8), time(20)));
        assert_eq!(cron("0 18 * * 1,thu,7"), format!("Every Monday, Thursday and Sunday at {}", time(18)));
        assert_eq!(cron("0 9 1 * *"), format!("On day 1 of every month at {}", time(9)));
        assert_eq!(cron("*/30 * * * *"), "Every 30 minutes");
        assert_eq!(cron("0 9 * 1-3 FRI#2"), "");
        assert_eq!(often(&When::EveryMinutes(180)), "Every 3 hours");
    }
}
