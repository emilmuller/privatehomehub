use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, DragMoveEvent, Entity, Pixels, SharedString, Window, WindowId, div, px,
};
use hub_app::{
    Account, HomePeople, Loaded, Section, arrange, arrangement, can_undo, failure, on_arrangement, online, seen_by,
    words::ago,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        customize::{Arrangement, Customization, CustomizationState, Customize, PageChange},
    },
};
use hub_elements_ui::{Half, Screens, ask_for_change, ask_to_remove};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, NameForm, Notice, ON_OFF, Picked, Segmented, StyledText, Tone, ask_name,
    close_dialog, high, menu, on_off, page, row,
};
use uuid::Uuid;

use crate::{
    dock::put,
    sections::{Is, Place, arranged_places},
};

pub const CUSTOMIZE: Section = Section::new("customize", "Customize", Icon::Named("adjust"), |window, cx| {
    cx.new(|cx| Customizing::new(window, cx)).into()
})
.setting();

const LINE: Pixels = px(46.);
/// How many changes there are to see before somebody asks for more.
const FEW: usize = 8;

/// The pages of the app and everything that was changed about it. What the AI can do here people can do as well.
struct Customizing {
    wish: Entity<InputState>,
    /// Whether it is about everyone or only about whoever is signed in.
    for_everyone: bool,
    /// How the pages are for everyone. Only administrators need to know.
    of_everyone: Loaded<Arrangement>,
    /// What an administrator has just changed for everyone, until the hub says the same.
    just_now: Arrangement,
    changes: Loaded<Vec<Customization>>,
    shows_all: bool,
    /// Those that the hub is undoing or restoring.
    busy: HashSet<Uuid>,
    /// The page that somebody drags, and what is pinned while they do.
    dragged: Option<(SharedString, Vec<String>)>,
    trouble: Option<SharedString>,
}

/// A page on its way to another place in the list.
struct Dragged {
    key: SharedString,
    name: SharedString,
    icon: Icon,
    /// Where that began. Every window draws what is dragged, but it belongs in this list.
    window: Option<WindowId>,
}

/// Where a page goes.
#[derive(Clone, Copy)]
enum To<'a> {
    /// To where another one is on Home.
    Where(&'a str),
    /// To the end of what is pinned.
    Home,
    /// To those that are not on Home.
    Others,
}

/// What is pinned once a page has gone there.
fn moved(now: &Arrangement, key: &str, to: To) -> Vec<String> {
    let mut pins: Vec<String> = now.pinned().into_iter().map(str::to_owned).collect();
    match to {
        To::Where(there) => put(&mut pins, key, there),
        To::Home => {
            pins.retain(|pin| pin != key);
            pins.push(key.to_owned());
        }
        // It is there already.
        To::Others if now.is_hidden(key) => {}
        To::Others => pins.retain(|pin| pin != key),
    }
    pins
}

/// What has to change for that. Somebody who puts a page on Home wants to see it there.
fn pinning(now: &Arrangement, key: &str, pins: &[String]) -> Arrangement {
    let mut changes = now.pinning(pins);
    if now.is_hidden(key) && *now.pinned() != *pins {
        changes.pages.entry(key.to_owned()).or_default().hidden = Some(false);
    }
    changes
}

impl Customizing {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hint = "For example: add a packing list, or show who drives on each event";
        let wish = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&wish, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.ask(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let topics = &["customizations", "screens"];
        Loaded::follow(
            cx,
            topics,
            |this: &mut Self| &mut this.changes,
            |session| async move { session.customizations().await },
        );
        Loaded::follow(
            cx,
            topics,
            |this: &mut Self| {
                this.just_now = Arrangement::default();
                &mut this.of_everyone
            },
            |session| async move { session.arrangement_of_everyone().await },
        );
        on_arrangement(cx, |this: &mut Self, cx| {
            this.just_now = Arrangement::default();
            cx.notify();
        });
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Self {
            wish,
            for_everyone: false,
            of_everyone: Loaded::Loading,
            just_now: Arrangement::default(),
            changes: Loaded::Loading,
            shows_all: false,
            busy: HashSet::new(),
            dragged: None,
            trouble: None,
        }
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.wish.read(cx).value().trim().to_owned();
        if !wish.is_empty() {
            self.wish.update(cx, |state, cx| state.set_value("", window, cx));
            hub_chat_ui::ask(format!("Change this app: {wish}"), cx);
        }
    }

    /// How the pages are for those whom this is about.
    fn now(&self, cx: &App) -> Arrangement {
        if !self.for_everyone {
            return arrangement(cx).clone();
        }
        let mut now = self.of_everyone.ready().cloned().unwrap_or_default();
        now.then(self.just_now.clone());
        now
    }

    /// What is pinned to Home in its order, and the others by name, also while somebody drags one of them.
    fn places(&self, cx: &mut Context<Self>) -> (Vec<Place>, Vec<Place>) {
        let mut now = self.now(cx);
        if let Some((key, pins)) = &self.dragged {
            now.then(pinning(&now, key, pins));
        }
        let pins = now.pinned();
        let all = arranged_places(&now, cx).into_iter().filter(|place| !(self.for_everyone && place.is_private));
        let at = |place: &Place| pins.iter().position(|key| *key == place.key.as_ref());
        // On Home nobody sees what is hidden, pinned or not.
        let (mut pinned, others): (Vec<_>, Vec<_>) = all.partition(|place| !place.is_hidden && at(place).is_some());
        pinned.sort_by_key(at);
        (pinned, others)
    }

    fn change(&mut self, changes: Arrangement, cx: &mut Context<Self>) {
        if changes == Arrangement::default() {
            return;
        }
        if !self.for_everyone {
            return arrange(changes, cx);
        }
        self.just_now.then(changes.clone());
        let wanted = Customize { for_everyone: true, changes, why: None };
        self.run(cx, None, async move |session| {
            let done = session.customize(&wanted).await?;
            Ok(Some(done.id))
        });
    }

    fn change_page(&mut self, key: &str, change: PageChange, cx: &mut Context<Self>) {
        self.change(Arrangement { pages: [(key.to_owned(), change)].into(), ..Default::default() }, cx);
    }

    /// Asks the hub for something. If the answer is a change, Ctrl+Z undoes it.
    fn run<F>(&mut self, cx: &mut Context<Self>, about: Option<Uuid>, call: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<Option<Uuid>, Error>> + Send + 'static,
    {
        self.trouble = None;
        self.busy.extend(about);
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Some(id) = about {
                    this.busy.remove(&id);
                }
                match answer {
                    Ok(None) => {}
                    Ok(Some(id)) => can_undo(move |session| async move { session.undo_customization(id).await }, cx),
                    Err(error) => {
                        this.just_now = Arrangement::default();
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn put(&mut self, key: &str, to: To, cx: &mut Context<Self>) {
        let now = self.now(cx);
        self.change(pinning(&now, key, &moved(&now, key, to)), cx);
    }

    fn dragged_over(&mut self, key: SharedString, to: To, cx: &mut Context<Self>) {
        let mut now = self.now(cx);
        if let Some((key, pins)) = &self.dragged {
            now.then(pinning(&now, key, pins));
        }
        let pins = moved(&now, &key, to);
        if self.dragged.as_ref().is_none_or(|(_, before)| *before != pins) {
            self.dragged = Some((key, pins));
            cx.notify();
        }
    }

    fn step(&mut self, key: &str, there: Option<&str>, cx: &mut Context<Self>) {
        if let Some(there) = there {
            self.put(key, To::Where(there), cx);
        }
    }

    fn dropped(&mut self, cx: &mut Context<Self>) {
        if let Some((key, pins)) = self.dragged.take() {
            self.change(pinning(&self.now(cx), &key, &pins), cx);
            cx.notify();
        }
    }

    fn rename(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
            let name = place.name.clone();
            let done = move |name: String, window: &mut Window, cx: &mut App| {
                let change = PageChange { name: Some(name), ..Default::default() };
                let _ = this.update(cx, |this, cx| this.change_page(&place.key, change, cx));
                close_dialog(window, cx);
            };
            NameForm::new("Name", "Rename", window, cx, done).starting_with(&name, window, cx)
        };
        ask_name("Rename page", make, window, cx);
    }

    /// `before` and `after` are the pinned pages next to it.
    fn more(
        &self,
        place: &Place,
        before: Option<SharedString>,
        after: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Clone, Copy)]
        enum Does {
            Rename,
            ResetName,
            Up,
            Down,
            Edit,
            Delete,
        }
        let screens = Screens::all(cx);
        let program = match place.is {
            Is::Screen(id) => screens.read(cx).get(id),
            Is::Ours(section) => screens.read(cx).instead_of(section.id),
            Is::Settings => None,
        };
        let program = program.map(|screen| Half::of(screen, screen.id, cx));
        let is_renamed = place.name != place.usual_name;
        let can_change = !matches!(place.is, Is::Settings);
        let mut all = Vec::new();
        if can_change {
            all.push((Does::Rename, Picked::from("Rename").icon(Icon::Edit)));
        }
        if is_renamed {
            all.push((Does::ResetName, Picked::from("Reset name").icon(Icon::Undo).note(place.usual_name.clone())));
        }
        if before.is_some() {
            all.push((Does::Up, Picked::from("Move up").icon(Icon::ChevronUp)));
        }
        if after.is_some() {
            all.push((Does::Down, Picked::from("Move down").icon(Icon::ChevronDown)));
        }
        if let Some(program) = &program {
            all.push((Does::Edit, Picked::from("Edit with AI").icon(Icon::Assistant).divided()));
            all.push(match program.replaces {
                true => (Does::Delete, Picked::from("Restore original page").icon(Icon::Undo)),
                false => (Does::Delete, Picked::from("Delete").icon(Icon::Delete).note("The data isn't deleted")),
            });
        }
        if all.is_empty() {
            return div().flex_none().size(cx.style().metrics.control_height).into_any_element();
        }
        let (does, options): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let (this, place) = (cx.weak_entity(), place.clone());
        let label = format!("Options for {}", place.name);
        let button = Button::icon_only(SharedString::from(format!("more-{}", place.key)), Icon::More, label);
        let id = SharedString::from(format!("more-menu-{}", place.key));
        menu(id, button, Anchor::TopRight, options, move |index: usize, window: &mut Window, cx: &mut App| {
            let key = place.key.clone();
            let _ = this.update(cx, |this, cx| match (does[index], &program) {
                (Does::Rename, _) => this.rename(place.clone(), window, cx),
                (Does::ResetName, _) => {
                    this.change_page(&key, PageChange { name: Some(String::new()), ..Default::default() }, cx);
                }
                (Does::Up, _) => this.step(&key, before.as_deref(), cx),
                (Does::Down, _) => this.step(&key, after.as_deref(), cx),
                (Does::Edit, Some(program)) => ask_for_change(program.clone(), window, cx),
                (Does::Delete, Some(program)) => {
                    let this = cx.weak_entity();
                    let failed = move |words: SharedString, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| {
                            this.trouble = Some(words);
                            cx.notify();
                        });
                    };
                    ask_to_remove(program.clone(), failed, window, cx);
                }
                _ => {}
            });
        })
        .into_any_element()
    }

    /// `pinned` are those on Home if this is one of them.
    fn line(&self, place: &Place, at: usize, pinned: Option<&[Place]>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let is_dragged = self.dragged.as_ref().is_some_and(|(key, _)| *key == place.key) && cx.has_active_drag();
        let key = place.key.clone();
        let turn = cx.listener(move |this, on: &bool, _, cx| {
            this.change_page(&key, PageChange { hidden: Some(!on), ..Default::default() }, cx);
        });
        let shown = !place.is_hidden;
        let id = SharedString::from(format!("shows-{}", place.key));
        let label = format!("Show {}", place.name);
        // Nobody can hide the settings, so that they always find their way back.
        let shows = match place.is {
            Is::Settings => div().flex_none().w(ON_OFF).into_any_element(),
            _ => on_off(id, label, shown, cx, move |on, window, cx| turn(&on, window, cx)).into_any_element(),
        };
        let is_pinned = pinned.is_some();
        let pin = (!place.is_hidden).then(|| {
            let (key, id) = (place.key.clone(), SharedString::from(format!("pin-{}", place.key)));
            let words = if is_pinned { "Unpin from Home" } else { "Pin to Home" };
            Button::icon_only(id, Icon::Named("pin"), words).on_click(cx.listener(move |this, _, _, cx| {
                this.put(&key, if is_pinned { To::Others } else { To::Home }, cx);
            }))
        });
        // Quieter where nothing is pinned yet, so that the two are not taken for each other.
        let pin = pin.map(|pin| div().flex_none().when(!is_pinned, |this| this.opacity(0.45)).child(pin));
        let there = is_pinned.then(|| place.key.clone());
        let next = |by: isize| Some(pinned?.get(at.checked_add_signed(by)?)?.key.clone());
        let (before, after) = (next(-1), next(1));
        let dragged = Dragged { key: place.key.clone(), name: place.name.clone(), icon: place.icon, window: None };
        let quiet = match (place.name != place.usual_name, place.is_private) {
            (true, _) => Some(place.usual_name.clone()),
            (_, true) => Some("Private".into()),
            _ => None,
        };
        div()
            .id(SharedString::from(format!("page-{}", place.key)))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(LINE)
            .pl(px(10.))
            .pr(px(10.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .when(is_dragged, |this| this.bg(c.selected))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    let to = there.as_deref().map_or(To::Others, To::Where);
                    this.dragged_over(event.drag(cx).key.clone(), to, cx);
                }
            }))
            .child(
                div()
                    .id(SharedString::from(format!("move-{}", place.key)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded(style.metrics.control_radius)
                    .cursor_grab()
                    .hover(|this| this.bg(c.subtle_hover))
                    .text_color(c.text_tertiary)
                    .child(Icon::Named("move").size(px(16.)))
                    .on_drag(dragged, |dragged, _, window, cx| {
                        let (key, name, icon) = (dragged.key.clone(), dragged.name.clone(), dragged.icon);
                        let window = Some(window.window_handle().window_id());
                        cx.new(|_| Dragged { key, name, icon, window })
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .when(place.is_hidden, |this| this.opacity(0.5))
                    .child(place.icon.size(px(24.)).painted().flex_none())
                    .child(div().text_strong(&style).truncate().child(place.name.clone()))
                    .children(
                        quiet.map(|words| {
                            div().text_caption(&style).truncate().text_color(c.text_tertiary).child(words)
                        }),
                    ),
            )
            .children(pin)
            .child(shows)
            .child(self.more(place, before, after, cx))
            .into_any_element()
    }

    /// What stands over some of the pages.
    fn caption(words: &'static str, cx: &App) -> AnyElement {
        let style = cx.style();
        let words = div().text_caption(&style).text_color(style.colors.text_secondary).child(words);
        div().px(px(16.)).pt(px(14.)).pb(px(4.)).child(words).into_any_element()
    }

    /// What is there while nothing is pinned.
    fn nothing_pinned(cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        div()
            .id("nothing-pinned")
            .flex()
            .items_center()
            .h(LINE)
            .px(px(16.))
            .text_color(style.colors.text_tertiary)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Dragged>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    this.dragged_over(event.drag(cx).key.clone(), To::Home, cx);
                }
            }))
            .child("Drag a page here to pin it to Home")
            .into_any_element()
    }

    fn pages(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (pinned, others) = self.places(cx);
        let mut lines = vec![Self::caption("Pinned to Home", cx)];
        if pinned.is_empty() {
            lines.push(Self::nothing_pinned(cx));
        }
        lines.extend(pinned.iter().enumerate().map(|(at, place)| self.line(place, at, Some(&pinned), cx)));
        lines.push(Self::caption("Other pages", cx));
        lines.extend(others.iter().enumerate().map(|(at, place)| self.line(place, at, None, cx)));
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let whose = is_in_charge.then(|| {
            let choose = cx.listener(|this, index: &usize, _, cx| {
                this.for_everyone = *index == 1;
                this.just_now = Arrangement::default();
                cx.notify();
            });
            Segmented::new(
                "whose-pages",
                &["Private", "Everyone at home"],
                self.for_everyone.into(),
                move |index, window, cx| {
                    choose(&index, window, cx);
                },
            )
        });
        let reset = Button::new("reset", "Reset")
            .icon(Icon::Undo)
            .on_click(cx.listener(|this, _, _, cx| this.change(Arrangement { reset: true, ..Default::default() }, cx)));
        let words = match self.for_everyone {
            true => "Everyone sees these changes.",
            false => "Only you see these changes.",
        };
        let front = Icon::Named("screen").size(px(24.)).text_color(cx.style().colors.text_secondary);
        let actions = whose.map(IntoElement::into_any_element).into_iter().chain([reset.into_any_element()]);
        let head = row(front, "Pages", words, actions.collect(), true, cx);
        Card::new().flush().child(head).child(
            div().id("pages").flex().flex_col().border_t_1().border_color(cx.style().colors.divider).children(lines),
        )
    }

    fn change_line(&self, change: &Customization, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let who = change.by.and_then(|person| HomePeople::name(person, cx));
        let who = match (change.by_assistant, who) {
            (true, Some(who)) => format!("Assistant, for {who}"),
            (true, None) => "Assistant".into(),
            (false, Some(who)) => who.to_owned(),
            (false, None) => "Automatic".into(),
        };
        let mut words = vec![change.title.clone(), who, ago(change.at), seen_by(change.audience, cx).to_string()];
        let is_undone = change.state == CustomizationState::Undone;
        if change.broken {
            let state = if is_undone { "Undone automatically because of an error" } else { "Has an error" };
            words.push(state.into());
        } else if is_undone {
            words.push("Undone".into());
        }
        let front = if change.by_assistant { Icon::Assistant } else { Icon::History };
        let id = change.id;
        let is_busy = self.busy.contains(&id);
        let name = |what: &str| SharedString::from(format!("{what}-{id}"));
        let button = match change.state {
            CustomizationState::Active => Button::new(name("undo"), "Undo").icon(Icon::Undo).busy(is_busy).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.run(cx, Some(id), async move |session| session.undo_customization(id).await.map(|()| None));
                }),
            ),
            _ => Button::new(name("restore"), "Restore").icon(Icon::Refresh).busy(is_busy).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.run(cx, Some(id), async move |session| session.restore_customization(id).await.map(|()| None));
                },
            )),
        };
        let front = front.size(px(20.)).text_color(style.colors.text_secondary);
        // The pages of everyone are up to administrators.
        let is_allowed = change.audience != Audience::Home
            || change.screen.is_some()
            || cx.global::<Account>().me.role.is_in_charge();
        // What has an error would only be undone again.
        let is_allowed = is_allowed && !(change.broken && is_undone);
        let actions = is_allowed.then(|| button.into_any_element()).into_iter().collect();
        row(front, change.why.clone(), words.join(" · "), actions, first, cx)
            .when(is_undone, |this| this.opacity(0.75))
            .into_any_element()
    }

    fn history(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let changes = match &self.changes {
            Loaded::Ready(changes) => changes.clone(),
            waiting => return waiting.show(cx, |_| div().into_any_element()),
        };
        if changes.is_empty() {
            let words = div().text_body(&style).text_color(style.colors.text_secondary).child("No changes yet");
            return Card::new().child(words).into_any_element();
        }
        let few = if self.shows_all { changes.len() } else { FEW };
        let lines: Vec<_> = changes
            .iter()
            .take(few)
            .enumerate()
            .map(|(index, change)| self.change_line(change, index == 0, cx))
            .collect();
        let more = (changes.len() > few).then(|| {
            let all = cx.listener(|this, _, _, cx| {
                this.shows_all = true;
                cx.notify();
            });
            let more = Button::new("all-changes", format!("Show all {}", changes.len())).small().on_click(all);
            div().flex().justify_center().py(px(8.)).border_t_1().border_color(style.colors.divider).child(more)
        });
        Card::new().flush().children(lines).children(more).into_any_element()
    }
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        if self.window != Some(window.window_handle().window_id()) {
            return div();
        }
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(38.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_lg()
            .font_family(style.text_font.clone())
            .text_strong(&style)
            .text_color(c.text)
            .child(self.icon.size(px(22.)).painted())
            .child(self.name.clone())
    }
}

impl Render for Customizing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // Dropped where nothing takes it.
        if self.dragged.is_some() && !cx.has_active_drag() {
            self.dropped(cx);
        }
        let is_empty = self.wish.read(cx).value().trim().is_empty();
        let ask = Card::new().child(
            div()
                .flex()
                .items_end()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(
                    Field::new(&self.wish, "Ask your assistant to add or change something").icon(Icon::Assistant),
                ))
                .child(
                    Button::new("ask", "Ask")
                        .large()
                        .primary()
                        .disabled(is_empty)
                        .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
                ),
        );
        let heading = div().pt(px(8.)).text_subtitle(&style).child("Changes");
        let body = div()
            .id("customize-body")
            .flex()
            .flex_col()
            .gap(px(16.))
            .on_drop(cx.listener(|this, _: &Dragged, _, cx| this.dropped(cx)))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(ask)
            .child(self.pages(cx))
            .child(heading)
            .child(self.history(cx));
        page("customize", "Customize", "Pin, hide, and rename pages. Undo changes to the app.", body, cx)
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::customize::PAGES;

    use super::*;

    #[test]
    fn a_page_goes_where_somebody_drags_it() {
        let put = |now: &str, key: &str, to| {
            let mut now: Arrangement = serde_json::from_str(now).unwrap();
            now.then(pinning(&now, key, &moved(&now, key, to)));
            let pins = now.pinned().into_iter().filter(|key| !now.is_hidden(key));
            pins.map(|key| &key[..2]).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(put("{}", "mail", To::Home), "me ca ph fi po as ma");
        assert_eq!(put("{}", "mail", To::Where("photos")), "me ca ma ph fi po as");
        assert_eq!(put("{}", "messages", To::Where("photos")), "ca ph me fi po as");
        assert_eq!(put("{}", "photos", To::Others), "me ca fi po as");
        let hidden = r#"{"pages":{"photos":{"hidden":true}}}"#;
        assert_eq!(put(hidden, "photos", To::Others), "me ca fi po as");
        assert_eq!(put(hidden, "photos", To::Where("messages")), "ph me ca fi po as");
    }

    #[test]
    fn the_hub_knows_every_page_that_can_be_customized() {
        for section in crate::sections::sections().filter(|section| !section.setting && !section.unlisted) {
            assert!(PAGES.iter().any(|page| page.id == section.id && page.name == section.name), "{}", section.id);
        }
    }
}
