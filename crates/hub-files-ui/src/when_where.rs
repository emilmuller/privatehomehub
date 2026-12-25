//! Saying when and where photos were taken, for scanned ones and for cameras that did not know.

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, PlacePicked, PlaceSearch, can_undo, failure, online, words};
use hub_client::{
    Session,
    protocol::{Location, PhotoFacts, WallPhoto},
};
use hub_ui::{
    ActiveStyle, Button, DateField, Kind, Notice, StyledText, Tone, close_dialog, date_state, dialog_buttons,
    open_dialog, smooth,
};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use uuid::Uuid;

struct WhenAndWhere {
    photos: Vec<(Uuid, Timestamp)>,
    /// When the earliest of them was taken, and what the field said at first.
    when: Entity<DatePickerState>,
    before: DateTime,
    place: Entity<PlaceSearch>,
    /// Somebody picked another place, or none.
    picked: Option<Option<Location>>,
    saving: bool,
    trouble: Option<SharedString>,
}

/// `place` is where the photo was taken, if there is only one and somebody knows it.
pub fn ask(photos: &[WallPhoto], place: Option<Location>, window: &mut Window, cx: &mut App) {
    let photos: Vec<_> = photos.iter().map(|photo| (photo.id, photo.taken_at)).collect();
    let Some(first) = photos.iter().map(|(_, at)| *at).min() else { return };
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx: &mut Context<WhenAndWhere>| {
            // The field knows minutes and no seconds.
            let before = TimeZone::system().to_datetime(first);
            let before = before.date().at(before.hour(), before.minute(), 0, 0);
            let when = date_state(true, window, cx);
            when.update(cx, |when, cx| when.set_date_time(before, window, cx));
            let place = cx.new(|cx| {
                let place = PlaceSearch::new("Location", "Such as Rome", place, window, cx);
                place.towns(first, cx).with_saved(window, cx)
            });
            cx.subscribe(&place, |this, _, PlacePicked(place), cx| {
                this.picked = Some(place.clone());
                cx.notify();
            })
            .detach();
            WhenAndWhere { photos, when, before, place, picked: None, saving: false, trouble: None }
        })
    };
    open_dialog("Edit date and location", px(440.), make, window, cx);
}

impl WhenAndWhere {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let when = self.when.read(cx).date_time().start().filter(|when| *when != self.before);
        let when = when.and_then(|when| TimeZone::system().to_timestamp(when).ok());
        let ids = || self.photos.iter().map(|(id, _)| *id);
        let mut facts = match when {
            Some(first) => PhotoFacts::moved(&self.photos, first),
            None => ids().map(|id| PhotoFacts { id, taken_at: None, place: None }).collect(),
        };
        if let Some(place) = &self.picked {
            let at = place.as_ref().map(|place| (place.latitude, place.longitude));
            for (fact, other) in facts.iter_mut().zip(PhotoFacts::taken_in(ids(), at)) {
                fact.place = other.place;
            }
        }
        if when.is_none() && self.picked.is_none() {
            return close_dialog(window, cx);
        }
        self.saving = true;
        let session = Account::session(cx);
        let call = online(cx, async move { session.set_facts(&facts).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok(before) => {
                        can_undo(async move |session: Session| session.set_facts(&before).await.map(drop), cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for WhenAndWhere {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let others = self.photos.len() - 1;
        let label = if others > 0 { "First photo taken" } else { "Date taken" };
        let words = match others {
            0 => None,
            1 => Some("The other photo is shifted by the same amount.".to_owned()),
            _ => Some(format!("The other {} photos are shifted by the same amount.", words::count(others as u64))),
        };
        let when = div().flex().flex_col().gap(px(6.)).child(DateField::new(&self.when, label)).children(
            words.map(|words| div().text_caption(&style).text_color(style.colors.text_secondary).child(words)),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(when)
            // As high as it gets with all that can be found, so that the buttons never move.
            .child(div().h(px(362.)).overflow_hidden().child(self.place.clone()))
            .child(
                smooth("trouble")
                    .in_gap(px(18.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(dialog_buttons(
                Button::new("save", "Save")
                    .kind(Kind::Primary)
                    .busy(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
