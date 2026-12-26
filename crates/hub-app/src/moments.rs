//! Moments that people often mean, in a menu that also lets them choose any other: when a mail comes back, or until when a
//! note stays on the wall.

use std::rc::Rc;

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_ui::{
    ActiveStyle, Button, DateField, Icon, Picked, StyledText, close_dialog, date_state, dialog_buttons, open_dialog,
    region,
};
pub use hub_words::Moment;
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::DateTime, tz::TimeZone};

pub fn now() -> DateTime {
    TimeZone::system().to_datetime(Timestamp::now())
}

pub fn timestamp(at: DateTime) -> Option<Timestamp> {
    TimeZone::system().to_timestamp(at).ok()
}

/// Such as `Today 18:00` or `Sat 09:00`.
pub fn said_of(at: Timestamp) -> String {
    region().ahead(TimeZone::system().to_datetime(at), now())
}

/// The same in the middle of a sentence, such as `tomorrow 08:00`.
pub fn until(at: Timestamp) -> String {
    region().until(at, &ZonedDateTime::now())
}

/// The moments for a menu, each with its time at the end of the line, and one more to pick any other.
pub fn options(title: &'static str, moments: &[Moment], now: DateTime) -> Vec<Picked> {
    let ones =
        moments.iter().map(|moment| Picked::from(moment.name).icon(Icon::Clock).keys(region().ahead(moment.at, now)));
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
