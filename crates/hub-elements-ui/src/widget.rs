//! A widget on the desktop that a program brings, such as a shopping list: what there is, things to tick off, and a field
//! for one more. Everything else happens on the page, which a click opens.

use std::rc::Rc;

use gpui_kit::component::input::Escape;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Entity, FocusHandle, MouseButton, Pixels, SharedString, Size, Subscription, Window, div,
    px,
};
use hub_client::protocol::screens::{Form, Part, Widget};
use hub_ui::{Button, HomeTile, Icon, Kind, motion::Appears, tile_icon, tile_name};

use crate::{
    form::{FormView, Place},
    go_to_screen_at, icon,
    live::{Live, OnWidget, Program, Room},
    own,
};

pub struct ProgramWidget {
    about: Widget,
    live: Entity<Live>,
    /// What adds something.
    form: Option<Entity<FormView>>,
    /// Around its field.
    field: FocusHandle,
    is_open: bool,
    /// Somebody clicks elsewhere, also in another window.
    leaves: Option<Subscription>,
}

fn place_of(about: &Widget, room: Size<Pixels>) -> OnWidget {
    let (screen, state) = (about.screen, about.open.clone());
    let open = Rc::new(move |cx: &mut App| go_to_screen_at(screen, state.clone(), cx));
    OnWidget { id: about.id.clone(), room, open }
}

/// What adds something to what is there.
fn form_of(live: &Live) -> Option<&Form> {
    live.parts().iter().find_map(|part| match part {
        Part::Form(form) => Some(form),
        _ => None,
    })
}

/// How many things are left to tick off.
fn left(live: &Live) -> usize {
    let items = live.parts().iter().filter_map(|part| match part {
        Part::List { items, .. } => Some(items),
        _ => None,
    });
    let open = items.flatten().filter(|item| item.checked == Some(false)).count();
    open.saturating_sub(live.ticked.values().filter(|on| **on).count())
}

impl ProgramWidget {
    pub fn new(about: Widget, room: Size<Pixels>, cx: &mut Context<Self>) -> Self {
        let screen = about.screen;
        let program = Program {
            name: format!("The widget “{}”", about.name).into(),
            room: Room::Widget,
            on: None,
            widget: Some(place_of(&about, room)),
            is_live: true,
            touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(screen, &touch).await })),
            ask: Rc::new(own::press),
        };
        let live = cx.new(|cx| Live::new(program, cx));
        cx.observe(&live, |_, _, cx| cx.notify()).detach();
        Self { about, live, form: None, field: cx.focus_handle(), is_open: false, leaves: None }
    }

    /// The hub says something else about it now, such as another name, or it got another size.
    pub fn set(&mut self, about: &Widget, room: Size<Pixels>, cx: &mut Context<Self>) {
        let is_same = self.live.read(cx).widget().is_some_and(|widget| widget.room == room);
        if is_same && self.about == *about {
            return;
        }
        self.about = about.clone();
        let place = place_of(about, room);
        self.live.update(cx, |live, cx| live.set_widget(place, cx));
        cx.notify();
    }

    fn open_page(&self, cx: &mut App) {
        go_to_screen_at(self.about.screen, self.about.open.clone(), cx);
    }

    /// Keeps the form as it is on the hub, with what somebody has typed.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.live.read(cx);
        let mut form = form_of(live).filter(|form| FormView::fits_in_a_line(form)).cloned();
        if live.widget().is_some_and(OnWidget::is_narrow)
            && let Some(Some(hint)) =
                form.as_mut().map(|form| form.fields.first_mut().and_then(|it| it.placeholder.as_mut()))
            && let Some(at) = hint.find(',')
        {
            // How somebody can add several at once has no room there.
            hint.truncate(at);
        }
        let Some(form) = form else {
            // It stays until the hub says that there is none.
            if !self.live.read(cx).parts().is_empty() {
                self.form = None;
            }
            return;
        };
        match &self.form {
            Some(view) => view.update(cx, |view, cx| view.update(&form, window, cx)),
            None => {
                let live = self.live.downgrade();
                self.form = Some(cx.new(|cx| FormView::new(form, Place::Widget, live, window, cx)));
            }
        }
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_none() {
            return self.open_page(cx);
        }
        self.is_open = true;
        self.take_keys(window, cx);
        self.live.read(cx).scroll_to_end();
        cx.notify();
    }

    /// A widget never takes the keys by itself.
    fn take_keys(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.activate_window();
        if let Some(focus) = self.form.as_ref().and_then(|form| form.read(cx).focus(cx)) {
            window.focus(&focus, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = false;
        self.form = None;
        if self.field.contains_focused(window, cx) {
            window.blur(cx);
        }
        cx.notify();
    }
}

impl Render for ProgramWidget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(window, cx);
        if self.leaves.is_none() {
            self.leaves = Some(cx.on_focus_out(&self.field, window, |this, _, window, cx| {
                // What somebody has begun to write stays until they come back.
                if this.is_open && this.form.as_ref().is_none_or(|form| form.read(cx).is_untouched(cx)) {
                    this.close(window, cx);
                }
            }));
        }
        let live = self.live.read(cx);
        let (left, form) = (left(live), form_of(live));
        let add = form.map(|form| {
            let hint = form.fields.first().and_then(|field| field.placeholder.clone());
            let words = hint.or_else(|| form.button.clone()).unwrap_or_else(|| "Add".into());
            Button::icon_only("add", Icon::Add, words).small().kind(Kind::Subtle)
        });
        let add = add.filter(|_| !self.is_open || self.form.is_none()).map(|add| {
            add.on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.write(window, cx);
            }))
        });
        let count = (left > 0).then(|| div().child(left.to_string()));
        let more = div().flex().flex_none().items_center().gap(px(2.)).children(count);
        // The button is larger than the line it stands in, and ends where everything else does.
        let more = more.children(add.map(|add| div().my(px(-6.)).mr(px(-6.)).child(add)));
        let form = self.form.clone().filter(|_| self.is_open).map(|form| {
            div()
                .id("one-more")
                .track_focus(&self.field)
                .flex_none()
                .cursor_text()
                .child(form.clone())
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.take_keys(window, cx);
                    }),
                )
                .appears("one-more")
        });
        let name = SharedString::from(self.about.name.clone());
        let said = if left > 0 { format!("{name}. {left}") } else { name.to_string() };
        let open = cx.listener(|this, _: &ClickEvent, _, cx| this.open_page(cx));
        let tile = HomeTile::new("program", said, open).child(tile_name(name, Some(more.into_any_element()), cx));
        // The first thing on a list comes where somebody writes it.
        let is_first = form.is_some() && live.is_empty_widget();
        let is_waiting = is_first || live.parts().is_empty() && !live.has_failed();
        let sign = live.has_failed().then(|| {
            let sign = tile_icon(icon(&self.about.icon), px(28.), cx);
            div().flex().flex_1().items_center().justify_center().opacity(0.5).child(sign)
        });
        let lines = div().flex().flex_col().min_h_0().when(form.is_none(), |this| this.flex_1());
        let lines = lines.when(!is_waiting, |this| this.child(self.live.clone()));
        tile.children(sign).child(lines).children(form)
    }
}
