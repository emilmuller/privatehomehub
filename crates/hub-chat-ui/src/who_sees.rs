//! Who can see something that the assistant is about to save, for when it can't tell. A click on the right people is the
//! answer, and the one it would choose comes first.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Div, Pixels, SharedString, Window, div, px};
use hub_app::{ask_for_whom, name_of_chosen, seen_by, seen_by_icon, seen_by_means, seen_by_picture};
use hub_client::protocol::{Audience, ai::Viewers};
use hub_ui::{ActiveStyle, Button, Icon, Kind, StyledText};

use crate::transcript::asks::choice_row;

/// How large the picture of a group is, so that two of the people in it can be recognized.
const SIGN: Pixels = px(44.);

pub type OnPick = Rc<dyn Fn(Viewers, &mut Window, &mut App)>;

/// The people to choose from, and a way to anybody else.
pub fn who_sees(choices: &[Viewers], on_pick: OnPick, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let has_others = choices.len() > 1;
    let rows = choices.iter().enumerate().map(|(index, viewers)| {
        let (audience, name, note) = match viewers {
            Viewers::Audience(audience) => (*audience, seen_by(*audience, cx), seen_by_means(*audience, cx)),
            Viewers::Chosen(chosen) => {
                (Audience::Private, name_of_chosen(chosen, cx), "Hidden from everyone else.".into())
            }
        };
        let sign = match viewers {
            Viewers::Audience(Audience::Circle(_)) => seen_by_picture(audience, SIGN, cx),
            Viewers::Audience(_) => seen_by_icon(audience).size(px(16.)).into_any_element(),
            Viewers::Chosen(_) => Icon::Named("group").size(px(16.)).into_any_element(),
        };
        let is_best = index == 0 && has_others;
        let (viewers, on_pick) = (viewers.clone(), on_pick.clone());
        choice_row(("viewers", index), name.clone(), &style)
            .py(px(8.))
            .on_click(move |_, window, cx| on_pick(viewers.clone(), window, cx))
            // The icons take as much room, so that all the names begin at the same place.
            .child(div().w(SIGN).flex().flex_none().justify_center().text_color(c.text_secondary).child(sign))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).child(name))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(note)),
            )
            .children(is_best.then(|| {
                div()
                    .flex_none()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded_full()
                    .bg(c.accent.opacity(0.12))
                    .text_caption(&style)
                    .text_color(c.accent_text)
                    .child(SharedString::from("Suggested"))
            }))
    });
    let rows: Vec<_> = rows.collect();
    let others = Button::new("other-viewers", "Other people and groups").kind(Kind::Subtle).opens_menu().on_click(
        move |event: &ClickEvent, window, cx| {
            let on_pick = on_pick.clone();
            let pick = move |audience, window: &mut Window, cx: &mut App| {
                on_pick(Viewers::Audience(audience), window, cx);
            };
            ask_for_whom(event.position(), None, pick, window, cx);
        },
    );
    div().flex().flex_col().gap(px(8.)).children(rows).child(div().flex().child(others))
}
