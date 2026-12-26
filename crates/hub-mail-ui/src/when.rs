//! Moments that people often mean: for what comes back, what goes out later, and until when there should be an answer.

use std::rc::Rc;

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_ui::{
    ActiveStyle, Button, DateField, Icon, Picked, StyledText, close_dialog, date_state, dialog_buttons, open_dialog,
    region,
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub name: &'static str,
    pub at: DateTime,
}

fn next(day: Date, weekday: Weekday) -> Date {
    day.series(1.day()).skip(1).find(|day| day.weekday() == weekday).unwrap_or(day)
}

/// When a conversation could come back.
pub fn to_come_back(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let mut moments = vec![];
    // Who is awake at night means the day that begins with the next morning.
    if now.hour() < 5 {
        moments.push(Moment { name: "This morning", at: today.at(8, 0, 0, 0) });
    }
    if (5..19).contains(&now.hour()) {
        let hour = if now.minute() < 30 { now.hour() + 3 } else { now.hour() + 4 };
        moments.push(Moment { name: "Later today", at: today.at(hour, 0, 0, 0) });
    }
    let tomorrow = today.saturating_add(1.day());
    moments.push(Moment { name: "Tomorrow", at: tomorrow.at(8, 0, 0, 0) });
    let saturday = next(today, Weekday::Saturday);
    let is_weekend = matches!(today.weekday(), Weekday::Saturday | Weekday::Sunday);
    if !is_weekend && saturday != tomorrow {
        moments.push(Moment { name: "This weekend", at: saturday.at(9, 0, 0, 0) });
    }
    let monday = next(today, Weekday::Monday);
    if monday != tomorrow {
        moments.push(Moment { name: "Next week", at: monday.at(8, 0, 0, 0) });
    }
    moments.push(Moment { name: "In a month", at: today.saturating_add(1.month()).at(8, 0, 0, 0) });
    moments
}

/// When a mail could go out.
pub fn to_send(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let tomorrow = today.saturating_add(1.day());
    let monday = next(today, Weekday::Monday);
    let mut moments = vec![];
    match now.hour() {
        ..7 => moments.push(Moment { name: "This morning", at: today.at(8, 0, 0, 0) }),
        7..12 => moments.push(Moment { name: "This afternoon", at: today.at(13, 0, 0, 0) }),
        _ => {}
    }
    moments.push(Moment { name: "Tomorrow morning", at: tomorrow.at(8, 0, 0, 0) });
    moments.push(Moment { name: "Tomorrow afternoon", at: tomorrow.at(13, 0, 0, 0) });
    if monday != tomorrow {
        moments.push(Moment { name: "Monday morning", at: monday.at(8, 0, 0, 0) });
    }
    moments
}

/// Until when somebody should have answered a mail that leaves at `sent`.
pub fn to_hear_back(sent: DateTime) -> Vec<Moment> {
    [("In 1 day", 1), ("In 3 days", 3), ("In 1 week", 7), ("In 2 weeks", 14)]
        .map(|(name, days)| Moment { name, at: sent.date().saturating_add(days.days()).at(8, 0, 0, 0) })
        .into()
}

pub fn now() -> DateTime {
    TimeZone::system().to_datetime(Timestamp::now())
}

pub fn timestamp(at: DateTime) -> Option<Timestamp> {
    TimeZone::system().to_timestamp(at).ok()
}

/// Such as `Today 18:00`, `Tomorrow 08:00`, `Sat 09:00` or `3 Mar 08:00`.
pub fn said(at: DateTime, now: DateTime) -> String {
    let (day, today) = (at.date(), now.date());
    let time = region().time(at.time());
    if day == today {
        format!("Today {time}")
    } else if day == today.saturating_add(1.day()) {
        format!("Tomorrow {time}")
    } else if day > today && day < today.saturating_add(7.days()) {
        format!("{} {time}", day.strftime("%a"))
    } else if day.year() == today.year() {
        format!("{} {time}", day.strftime("%-d %b"))
    } else {
        format!("{} {time}", day.strftime("%-d %b %Y"))
    }
}

pub fn said_of(at: Timestamp) -> String {
    said(TimeZone::system().to_datetime(at), now())
}

/// The same in the middle of a sentence, such as `tomorrow 08:00`.
pub fn until(at: Timestamp) -> String {
    said_of(at).replacen("Today", "today", 1).replacen("Tomorrow", "tomorrow", 1)
}

/// The moments for a menu, each with its time at the end of the line, and one more to pick any other.
pub fn options(title: &'static str, moments: &[Moment], now: DateTime) -> Vec<Picked> {
    let ones = moments.iter().map(|moment| Picked::from(moment.name).icon(Icon::Clock).keys(said(moment.at, now)));
    let other = Picked::from("Choose date and time").icon(Icon::Calendar).divided();
    let mut all: Vec<_> = ones.chain([other]).collect();
    all[0] = all[0].clone().heading(title);
    all
}

type OnMoment = Rc<dyn Fn(Timestamp, &mut Window, &mut App)>;

/// Does something with the entry of [`options`] that was picked, or asks for a moment first.
pub fn picked(
    moments: &[Moment],
    index: usize,
    title: &'static str,
    button: &'static str,
    then: impl Fn(Timestamp, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    match moments.get(index).map(|moment| timestamp(moment.at)) {
        Some(Some(at)) => then(at, window, cx),
        Some(None) => {}
        None => ask(title, button, Rc::new(then), window, cx),
    }
}

fn ask(title: &'static str, button: &'static str, then: OnMoment, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx: &mut Context<Asks>| {
            let when = date_state(true, window, cx);
            let tomorrow = now().date().saturating_add(1.day()).at(8, 0, 0, 0);
            when.update(cx, |when, cx| when.set_date_time(tomorrow, window, cx));
            cx.observe(&when, |_, _, cx| cx.notify()).detach();
            Asks { when, button, then }
        })
    };
    open_dialog(title, px(400.), make, window, cx);
}

/// Asks for any moment that is still to come.
struct Asks {
    when: Entity<DatePickerState>,
    button: &'static str,
    then: OnMoment,
}

impl Asks {
    fn at(&self, cx: &App) -> Option<Timestamp> {
        let at = timestamp(self.when.read(cx).date_time().start()?)?;
        (at > Timestamp::now()).then_some(at)
    }
}

impl Render for Asks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let at = self.at(cx);
        let words: Option<SharedString> = at.is_none().then(|| "Choose a time in the future.".into());
        let note = words
            .map(|words| div().pt(px(6.)).text_caption(&style).text_color(style.colors.text_secondary).child(words));
        let go = cx.listener(|this, _, window, cx| {
            if let Some(at) = this.at(cx) {
                close_dialog(window, cx);
                (this.then.clone())(at, window, cx);
            }
        });
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().child(DateField::new(&self.when, "Date and time")).children(note))
            .child(dialog_buttons(
                Button::new("moment", self.button)
                    .primary()
                    .needs(at.is_none().then_some("Select a date and time"))
                    .on_click(go),
                Button::new("no-moment", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn names(moments: &[Moment]) -> Vec<&'static str> {
        moments.iter().map(|moment| moment.name).collect()
    }

    #[test]
    fn moments_fit_the_time_of_the_week() {
        // A Wednesday.
        let day = date(2026, 12, 23);
        let morning = to_come_back(day.at(9, 40, 0, 0));
        assert_eq!(names(&morning), ["Later today", "Tomorrow", "This weekend", "Next week", "In a month"]);
        assert_eq!(morning[0].at, day.at(13, 0, 0, 0));
        assert_eq!(morning[2].at, date(2026, 12, 26).at(9, 0, 0, 0));
        assert_eq!(names(&to_come_back(day.at(22, 0, 0, 0)))[0], "Tomorrow");
        assert_eq!(names(&to_come_back(day.at(1, 0, 0, 0)))[0], "This morning");
        // On Friday, tomorrow is the weekend, and on Sunday tomorrow is the next week.
        assert_eq!(names(&to_come_back(date(2026, 12, 25).at(20, 0, 0, 0))), ["Tomorrow", "Next week", "In a month"]);
        assert_eq!(names(&to_come_back(date(2026, 12, 27).at(20, 0, 0, 0))), ["Tomorrow", "In a month"]);
        for hour in 0..24 {
            let now = day.at(hour, 59, 0, 0);
            assert!(to_come_back(now).iter().chain(&to_send(now)).all(|moment| moment.at > now), "{hour}");
        }
    }
}
