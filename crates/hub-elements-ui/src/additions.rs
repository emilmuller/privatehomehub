//! What programs add to the pages of ours, such as a field on every event.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_client::protocol::screens::Subject;
use hub_ui::{Icon, Picked, RightClickMenu};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{Half, Live, Program, Room, Screens, ask_for_change, ask_to_remove, own};

/// Everything that programs add in one place, for one thing. Nothing is to be seen of it as long as there is nothing.
pub struct Additions {
    subject: Subject,
    shown: Vec<(Uuid, Entity<Live>)>,
}

/// What there is to see in addition. `spot` is one of `hub_protocol::customize::SPOTS`, or the id of a page. `day` says
/// which one of a thing that repeats.
pub fn additions(spot: &str, id: Option<Uuid>, day: Option<Date>, cx: &mut App) -> Entity<Additions> {
    let subject = Subject { spot: spot.to_owned(), id, day };
    cx.new(|cx| {
        let screens = Screens::all(cx);
        cx.observe(&screens, |this: &mut Additions, _, cx| this.follow(cx)).detach();
        let mut this = Additions { subject, shown: vec![] };
        this.follow(cx);
        this
    })
}

impl Additions {
    /// Programs come and go while somebody looks at the page.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let screens = Screens::all(cx);
        let wanted = screens.read(cx).adding_to(&self.subject.spot);
        if self.shown.iter().map(|(id, _)| *id).eq(wanted.iter().copied()) {
            return;
        }
        let mut before = std::mem::take(&mut self.shown);
        for id in wanted {
            let same = before.iter().position(|(known, _)| *known == id).map(|index| before.swap_remove(index));
            let live = same.map_or_else(|| self.live(id, cx), |(_, live)| live);
            self.shown.push((id, live));
        }
        cx.notify();
    }

    fn live(&self, id: Uuid, cx: &mut Context<Self>) -> Entity<Live> {
        let name = Screens::all(cx).read(cx).get(id).map(|screen| screen.name.clone()).unwrap_or_default();
        let program = Program {
            name: format!("The addition “{name}”").into(),
            room: Room::Added,
            on: Some(self.subject.clone()),
            widget: None,
            is_live: true,
            touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(id, &touch).await })),
            ask: Rc::new(own::press),
        };
        let live = cx.new(|cx| Live::new(program, cx));
        // Whoever draws this may leave out more than this view when there is nothing.
        cx.observe(&live, |_, _, cx| cx.notify()).detach();
        live
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.shown.iter().all(|(_, live)| live.read(cx).is_empty())
    }
}

/// What can be done with an addition, which has no name and no buttons of its own.
fn options(id: Uuid, cx: &mut App) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let screen = Screens::all(cx).read(cx).get(id).cloned();
    let half = screen.map(|screen| Half::of(&screen, id, cx));
    let name = half.as_ref().map(|half| half.name.clone()).unwrap_or_default();
    let options = vec![
        Picked::from(format!("Edit “{name}” with AI")).icon(Icon::Assistant),
        Picked::from(format!("Delete “{name}”")).icon(Icon::Delete).note("The data isn't deleted").divided(),
    ];
    let pick = move |index: usize, window: &mut Window, cx: &mut App| match (&half, index) {
        (Some(half), 0) => ask_for_change(half.clone(), window, cx),
        (Some(half), _) => ask_to_remove(half.clone(), |_, _| {}, window, cx),
        (None, _) => {}
    };
    (options, pick)
}

impl Render for Additions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let full = self.shown.iter().filter(|(_, live)| !live.read(cx).is_empty());
        let parts = full.map(|(id, live)| {
            let id = *id;
            div()
                .id(("addition", id.as_u64_pair().1))
                .w_full()
                .right_click_menu(move |_, cx| options(id, cx))
                .child(live.clone())
        });
        div().flex().flex_col().w_full().gap(px(14.)).children(parts)
    }
}
