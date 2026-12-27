//! Finding somebody by name or email address, such as for a photo or an event: those who live here, and everybody else whom
//! whoever looks can see.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role, ScrollHandle, SharedString,
    Subscription, Window,
    component::{
        Selectable,
        input::{InputEvent, InputState, MoveDown, MoveUp},
        tooltip::Tooltip,
    },
    div, px,
};
use hub_client::protocol::{
    Audience,
    contacts::{CONTACTS, Contacts, Is},
};
use hub_ui::{ActiveStyle, Avatar, Field, Flyout, Icon, Notice, ORGANIZATION, Scrolls, StyledText, Tone, flyout, high};
use hub_views::people::{Found, Known, find};
use uuid::Uuid;

use crate::{HomePeople, Loaded, ask_hub, seen_by_icon, seen_by_whom};

/// Somebody was chosen.
pub struct WhoPicked(pub Known);

/// A field for a name, and everybody below it whom the words in it can mean. A name that nobody has can become
/// somebody new.
pub struct FindWho {
    words: Entity<InputState>,
    contacts: Loaded<Contacts>,
    /// They are there already.
    without: Vec<Uuid>,
    /// Where the others make no sense, such as an organization in a photo.
    only: Option<Is>,
    /// Where the arrow keys are.
    at: Option<usize>,
    /// Why somebody new could not be added.
    trouble: Option<SharedString>,
    /// It stands on its button, so the field would move if the list got shorter.
    keeps_height: bool,
    scroll: ScrollHandle,
    _typing: Subscription,
}

impl EventEmitter<WhoPicked> for FindWho {}

impl Focusable for FindWho {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.words.focus_handle(cx)
    }
}

impl FindWho {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search people"));
        let typing = cx.subscribe(&words, |this, _, event, cx| match event {
            InputEvent::Change => {
                (this.at, this.trouble) = (None, None);
                this.scroll.set_offset(Default::default());
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                // Without a word, somebody has to point at one first.
                let has_words = !this.words.read(cx).value().trim().is_empty();
                if let Some(at) = this.at.or(has_words.then_some(0)) {
                    this.pick(at, cx);
                }
            }
            _ => {}
        });
        Loaded::follow(
            cx,
            &[CONTACTS, "entities"],
            |this: &mut Self| &mut this.contacts,
            |session| async move { session.contacts().await },
        );
        Self {
            words,
            contacts: Loaded::Loading,
            without: Vec::new(),
            only: None,
            at: None,
            trouble: None,
            keeps_height: false,
            scroll: ScrollHandle::new(),
            _typing: typing,
        }
    }

    /// Begins anew. `without` are those who are there already.
    pub fn start(&mut self, without: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        (self.without, self.at, self.trouble) = (without, None, None);
        self.scroll.set_offset(Default::default());
        self.words.update(cx, |words, cx| words.set_value("", window, cx));
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<Found> {
        let contacts = self.contacts.ready().map(|all| all.contacts.as_slice());
        find(&self.words.read(cx).value(), HomePeople::all(cx), contacts, &self.without, self.only)
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.rows(cx).len() as isize;
        if count > 0 {
            let to = self.at.map_or(if by > 0 { 0 } else { count - 1 }, |at| (at as isize + by).rem_euclid(count));
            self.at = Some(to as usize);
            self.scroll.scroll_to_item(to as usize);
            cx.notify();
        }
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.rows(cx).into_iter().nth(index) {
            Some(Found::Known(known)) => cx.emit(WhoPicked(known)),
            Some(Found::New(new)) => {
                let contact = new.contact();
                let known = Known::from(&contact);
                let saved = ask_hub(async move |session| session.save_contact(&contact).await, cx);
                cx.spawn(async move |this, cx| {
                    let saved = saved.await;
                    let _ = this.update(cx, |this, cx| {
                        match saved {
                            Ok(()) => cx.emit(WhoPicked(known)),
                            Err(trouble) => this.trouble = Some(trouble),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            None => {}
        }
    }

    fn row(&self, index: usize, row: &Found, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (picture, name, about) = match row {
            Found::Known(known) => {
                let of = known.id;
                let picture = Avatar::new(known.name.clone()).of(of).size(px(28.));
                let picture = if known.is == Is::Organization { picture.round(ORGANIZATION) } else { picture };
                (picture.into_any_element(), SharedString::from(&known.name), SharedString::from(&known.about))
            }
            Found::New(new) => {
                let icon = if new.is == Is::Person { Icon::PersonAdd } else { Icon::Add };
                let icon = icon.size(px(18.)).text_color(c.accent_text);
                let picture = div().w(px(28.)).flex().justify_center().child(icon).into_any_element();
                (
                    picture,
                    format!("Add “{}”", new.name).into(),
                    match new.audience() {
                        Audience::Private => "Only visible to you until you share it".into(),
                        audience => format!("Visible to: {}", seen_by_whom(audience, cx)).into(),
                    },
                )
            }
        };
        let seen_by = match row {
            Found::Known(Known { contact: Some(audience), .. }) => Some(*audience),
            _ => None,
        };
        div()
            .id(("who", index))
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .min_h(high(40.))
            .px(px(8.))
            .py(px(4.))
            .rounded(style.metrics.control_radius)
            .when(self.at == Some(index), |this| this.bg(c.subtle_hover))
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx)))
            .child(picture)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(name))
                    .when(!about.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(about))),
            )
            .children(seen_by.map(|audience| {
                let words = format!("Visible to: {}", seen_by_whom(audience, cx));
                div()
                    .id(("seen-by", index))
                    .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
                    .child(seen_by_icon(audience).size(px(14.)).text_color(c.text_tertiary))
            }))
            .into_any_element()
    }
}

impl Render for FindWho {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rows = self.rows(cx);
        // Headings say where those begin who do not live here.
        let first =
            |is: Is| rows.iter().position(|row| matches!(row, Found::Known(it) if it.contact.is_some() && it.is == is));
        let headings = [(first(Is::Person), "Other people"), (first(Is::Organization), "Organizations")];
        let list: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let heading = headings.iter().find(|(at, _)| *at == Some(index));
                let heading =
                    heading.map(|(_, words)| div().px(px(8.)).pt(px(8.)).pb(px(2.)).text_caption(&style).child(*words));
                // One for each, so that the arrow keys can bring it into view.
                div().flex().flex_col().flex_none().children(heading).child(self.row(index, row, cx)).into_any_element()
            })
            .collect();
        let nothing = list.is_empty().then(|| {
            let words = div().px(px(8.)).py(px(12.)).text_caption(&style);
            words.child(if self.contacts.ready().is_some() {
                "Enter a name or email address to add someone"
            } else {
                "Loading…"
            })
        });
        div()
            .w(px(288.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx);
            }))
            .child(Field::new(&self.words, "Search people").bare().icon(Icon::Search))
            .child(
                div()
                    .id("everybody")
                    .flex()
                    .flex_col()
                    .mx(px(-6.))
                    .max_h(px(300.))
                    .when(self.keeps_height, |this| this.h(px(300.)))
                    .scrolls()
                    .track_scroll(&self.scroll)
                    .children(list)
                    .children(nothing),
            )
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words)))
    }
}

type Without = Rc<dyn Fn(&App) -> Vec<Uuid>>;

/// A button or a link that opens [`FindWho`], and closes it once somebody is chosen.
pub struct AddWho {
    sheet: Rc<dyn Fn() -> Flyout>,
    without: Without,
    find: Entity<FindWho>,
    is_open: bool,
}

impl EventEmitter<WhoPicked> for AddWho {}

impl AddWho {
    /// `without` says who is there already, each time somebody opens it.
    pub fn new<T: Selectable + IntoElement + 'static>(
        button: impl Fn() -> T + 'static,
        anchor: Anchor,
        without: impl Fn(&App) -> Vec<Uuid> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let goes_up = matches!(anchor, Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight);
        let find = cx.new(|cx| FindWho { keeps_height: goes_up, ..FindWho::new(window, cx) });
        cx.subscribe(&find, |this, _, WhoPicked(known), cx| {
            this.is_open = false;
            cx.emit(WhoPicked(known.clone()));
            cx.notify();
        })
        .detach();
        let shown = find.clone();
        let sheet = move || {
            let find = shown.clone();
            flyout("find-who", button(), anchor, move |_, _| find.clone())
        };
        Self { sheet: Rc::new(sheet), without: Rc::new(without), find, is_open: false }
    }

    /// Finds and adds nothing but people, or nothing but organizations.
    pub fn only(self, is: Is, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.find.update(cx, |find, cx| {
            find.only = Some(is);
            if is == Is::Organization {
                find.words.update(cx, |words, cx| words.set_placeholder("Search organizations", window, cx));
            }
        });
        self
    }
}

impl Render for AddWho {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let change = cx.listener(|this, open: &bool, window, cx| {
            this.is_open = *open;
            if *open {
                let without = (this.without)(cx);
                this.find.update(cx, |find, cx| find.start(without, window, cx));
            }
            cx.notify();
        });
        (self.sheet)()
            .open(self.is_open)
            .track_focus(&self.find.focus_handle(cx))
            .on_open_change(move |open, window, cx| change(open, window, cx))
    }
}
