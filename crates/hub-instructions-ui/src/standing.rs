//! What keeps happening because of an instruction, right below it, and on the page with all instructions also what keeps
//! happening without one. See [`Standings`].

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Role, Stateful, Window, div, px};
use hub_app::{AccessChip, Fact, Loaded, Standing, StandingKind, Standings, ThereFor};
use hub_client::protocol::Audience;
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Reachable, StyledText, heading_with, in_order, leads_to, row, smooth,
};

/// What is there for this, and what is there for that. It has no height if there is nothing.
pub fn below(why: ThereFor, all: &Standings, cx: &App) -> AnyElement {
    let key = match why {
        ThereFor::Instruction(line) => (line.at.page, line.at.line),
        ThereFor::Standing(id) => (id, 0),
    };
    let lines = all.there_for(why).into_iter().map(|(kind, one)| {
        let own = below(ThereFor::Standing(one.id), all, cx);
        div().child(line(kind, one, cx)).child(div().pl(px(22.)).child(own)).into_any_element()
    });
    smooth(("there-for", key.0.as_u64_pair().1 ^ u64::from(key.1)))
        .children(lines.collect::<Vec<_>>())
        .into_any_element()
}

fn line(kind: StandingKind, one: &Standing, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let (id, number) = (one.id, one.id.as_u64_pair().1);
    let sign = div().flex_none().child(one.state.sign(one.icon, ("standing-sign", number), px(14.), cx));
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .gap(px(6.))
        .text_caption(&style)
        .child(div().flex_none().max_w_1_2().truncate().text_color(c.text).child(one.title.clone()))
        .child(div().flex_1().min_w_0().truncate().child(one.about.clone()));
    div()
        .id(("standing", number))
        .role(Role::Button)
        .aria_label(format!("{}. {}", one.title, one.about))
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(26.))
        // Its words begin right below those of the instruction.
        .mx(px(-6.))
        .px(px(6.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .reachable(cx)
        .on_click(move |_, _, cx| (kind.open)(id, cx))
        .child(sign)
        .child(words)
}

/// What keeps happening without an instruction, each kind in a part of its own. All of it is only for whoever set it up.
pub fn on_their_own(all: &Standings, cx: &App) -> Vec<AnyElement> {
    let part = |(at, (kind, own)): (usize, (StandingKind, Loaded<Vec<Standing>>))| {
        let rows = own.show(cx, |own| {
            if own.is_empty() {
                let nothing = div().px(CARD_EDGE).py(px(12.)).text_note(&cx.style()).child(kind.none);
                return Card::new().flush().child(nothing).into_any_element();
            }
            let rows = own.iter().enumerate().map(|(index, one)| {
                let (id, number) = (one.id, one.id.as_u64_pair().1);
                let sign = one.state.sign(one.icon, ("own-sign", number), px(20.), cx);
                let line = row(sign, one.title.clone(), one.about.clone(), vec![], index == 0, cx);
                let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| (kind.open)(id, cx);
                let line = leads_to(line, ("open-standing", number), one.title.clone(), open, cx);
                let below = below(ThereFor::Standing(id), all, cx);
                (id, div().child(line).child(div().pl(CARD_EDGE + px(34.)).pr(CARD_EDGE).child(below)))
            });
            Card::new().flush().child(in_order(("standing", at), px(0.), rows)).into_any_element()
        });
        let open_all = Button::new(("open-all", at), "Open all").small().on_click(move |_, _, cx| (kind.open_all)(cx));
        let sign = AccessChip::for_all_of(("standing-seen", at), Audience::Private, [Fact::in_the_database()], cx);
        let head = heading_with(kind.name, Some(sign), kind.about, cx).flex_1().min_w_0();
        let head = div().flex().items_end().gap(px(12.)).child(head);
        div().flex().flex_col().gap(px(10.)).pt(px(12.)).child(head.child(open_all)).child(rows).into_any_element()
    };
    all.on_their_own().into_iter().enumerate().map(part).collect()
}
