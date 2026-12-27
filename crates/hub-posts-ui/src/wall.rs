//! The wall on the page: all notes in the order in which they came, each as large as it needs to be read in passing.
//!
//! They glide to their new places when one comes or goes. A new one is there from the moment that somebody adds it, also
//! while its photo is still on its way to the hub.

use std::collections::HashSet;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FontWeight, Pixels, Role, SharedString,
    Size, Subscription, Window, black, div, px, relative, size, white,
};
use hub_app::{AccessChip, Fact, OnDesktop, is_on_desktop, show_on_desktop, show_on_desktop_words, tint::Tint};
use hub_client::protocol::{Audience, DAYS_NOTES_ARE_KEPT, Post};
use hub_day_ui::{Today, offered_about};
use hub_files_ui::{Shelf, Shot};
use hub_ui::{
    ActiveStyle, Button, Icon, KeyboardFocus, Kind, Link, PAGE_EDGE, Picked, Reachable, RightClickMenu, StyledText,
    high, page_width, progress_ring_on, region, settling, smooth, wide,
};
use hub_views::{
    notes::{in_full, pack, span},
    today::SUGGESTION,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    alone::{self, thing_of},
    composer::Composer,
    feed::WIDTH,
    history,
    note::{Foot, Place, is_long, paper, paper_with},
    notes::Notes,
    outbox::{Outbox, State},
    outcomes::Outcomes,
};

const GAP: Pixels = px(12.);
const RADIUS: Pixels = px(18.);
/// How high each of them is, for [`high`].
const HEIGHT: f32 = 148.;
/// With less than this for each, there are fewer columns, for [`wide`].
const LEAST: f32 = 170.;
/// How high the button is with what the assistant offers, for [`high`].
const OFFER: f32 = 26.;
/// So many rows are in view, and the others behind a click.
const ROWS: usize = 3;

pub struct WallView {
    notes: Entity<Notes>,
    outbox: Entity<Outbox>,
    /// Knows what the assistant offers to do about them.
    today: Entity<Today>,
    /// Knows what the hub made of them by itself.
    outcomes: Entity<Outcomes>,
    shelf: Shelf,
    /// Those that came since somebody last looked. Marked until they come back the next time.
    new: HashSet<Uuid>,
    /// Every note that the hub has had since the page is there. What it has no more is gone, although it was added here a
    /// moment ago.
    seen: HashSet<Uuid>,
    shows_all: bool,
    _changes: [Subscription; 4],
}

/// Somebody wants to do something in the field above.
pub enum Wants {
    /// Write a note.
    New,
    /// Write one differently that could not be added.
    Again(Uuid),
}

impl EventEmitter<Wants> for WallView {}

/// One of them, and what happens with it for as long as the hub does not have it.
struct Hanging {
    post: Post,
    shots: Vec<Shot>,
    leaves: Option<State>,
}

impl WallView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (notes, outbox, today, outcomes) = (Notes::of(cx), Outbox::of(cx), Today::of(cx), Outcomes::of(cx));
        let changes = [
            cx.observe(&notes, |this, notes, cx| {
                this.look(notes.read(cx).all());
                cx.notify();
            }),
            cx.observe(&outbox, |_, _, cx| cx.notify()),
            cx.observe(&today, |_, _, cx| cx.notify()),
            cx.observe(&outcomes, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            notes: notes.clone(),
            outbox,
            today,
            outcomes,
            shelf: Shelf::new(cx),
            new: HashSet::new(),
            seen: HashSet::new(),
            shows_all: false,
            _changes: changes,
        };
        this.look(notes.read(cx).all());
        this
    }

    fn look(&mut self, notes: &[Post]) {
        self.new.extend(notes.iter().filter(|note| note.is_new).map(|note| note.id));
        self.seen.extend(notes.iter().map(|note| note.id));
    }

    /// Whoever comes back knows what was new the last time.
    pub fn forget_new(&mut self, cx: &mut Context<Self>) {
        self.new.clear();
        cx.notify();
    }

    fn all(&self, cx: &App) -> Vec<Hanging> {
        let known = self.notes.read(cx).all();
        let leaving = self.outbox.read(cx).notes().filter(|leaving| !self.seen.contains(&leaving.draft.id));
        let leaving = leaving.map(|leaving| {
            let leaves = Some(leaving.state.clone()).filter(|state| !matches!(state, State::Arrived(_)));
            Hanging { post: leaving.as_post(cx), shots: leaving.draft.shots.clone(), leaves }
        });
        let known = known.iter().map(|note| {
            let shots = note.photos.iter().cloned().map(Shot::Hub).collect();
            Hanging { post: note.clone(), shots, leaves: None }
        });
        leaving.chain(known).collect()
    }

    fn one(&self, it: &Hanging, room: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = it.post.id;
        let key = id.as_u64_pair().1;
        let is_there = it.leaves.is_none();
        let place = Place { room, radius: RADIUS, from_afar: false };
        let paper = match &it.leaves {
            None => {
                let offer = self.offer(&it.post, !it.shots.is_empty(), cx);
                let foot = Foot { offer, came: self.outcomes.read(cx).sign(id, cx), ..Foot::default() };
                paper(&it.post, &it.shots, place, foot, &self.shelf, window, cx)
            }
            Some(state) => {
                let foot = self.leaving(id, state, !it.shots.is_empty(), window, cx);
                paper_with(&it.post, &it.shots, place, |_, _| foot, &self.shelf, window, cx)
            }
        };
        let focus = KeyboardFocus::of(&("note", key).into(), window, cx);
        let style = cx.style();
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| alone::open(id, cx);
        let color = it.post.note.as_ref().map(|note| note.color.as_str()).unwrap_or_default();
        let ground = Tint::of(color, &style).soft;
        let remove = Button::icon_only("remove", Icon::Close, "Remove").small().on_click(move |_, _, cx| {
            cx.stop_propagation();
            Notes::of(cx).update(cx, |notes, cx| notes.remove(id, cx));
        });
        let post = it.post.clone();
        paper
            .id(("note", key))
            .group("note")
            .role(Role::Button)
            .aria_label(in_full(&it.post, &ZonedDateTime::now(), region()))
            .rounded(RADIUS)
            .track_focus(&focus.handle)
            .when(is_there, |this| {
                this.cursor_pointer().on_click(open).right_click_menu(move |_, _| deeds(&post, true)).child(
                    div()
                        .absolute()
                        .top(px(7.))
                        .right(px(7.))
                        .rounded_full()
                        .bg(ground)
                        .opacity(0.)
                        .group_hover("note", |this| this.opacity(1.))
                        .child(remove),
                )
            })
            .when(self.new.contains(&id), |this| {
                let dot = div().absolute().top(px(-3.)).left(px(-3.)).size(px(12.)).rounded_full();
                this.child(dot.bg(style.colors.accent).border_2().border_color(style.colors.window))
            })
            .children(focus.ring(RADIUS, &style))
            .into_any_element()
    }

    /// What the assistant can do about it with one press. While it is at it and when it has done it, this says so, and the
    /// rest is behind a click on the note.
    fn offer(&self, note: &Post, is_on_photo: bool, cx: &App) -> Option<AnyElement> {
        let notice = offered_about(&self.today, &thing_of(note.id), cx).into_iter().next()?;
        let style = cx.style();
        let color = note.note.as_ref().map(|note| note.color.as_str()).unwrap_or_default();
        let tint = Tint::of(color, &style);
        let ink = if is_on_photo { white() } else { tint.text };
        let press = notice.presses.first().filter(|_| notice.kind == SUGGESTION).cloned();
        let is_done = notice.kind != SUGGESTION;
        let words = press.as_ref().map_or_else(|| notice.title.clone(), |press| press.label.clone());
        let all = SharedString::from(format!("{}\n{}", notice.title, notice.text).trim().to_owned());
        let ground = if is_on_photo { white().opacity(0.24) } else { tint.solid.opacity(0.16) };
        let id = note.id.as_u64_pair().1;
        let sign = match (&press, is_done) {
            (Some(_), _) => Icon::Assistant.size(px(13.)).plain().text_color(ink).into_any_element(),
            (None, true) => Icon::Check.size(px(13.)).plain().text_color(ink).into_any_element(),
            // One without a button is being done.
            (None, false) => progress_ring_on(("at-it", id), px(13.), ink).into_any_element(),
        };
        let pill = div()
            .id(("offer", id))
            .flex()
            .items_center()
            .gap(px(5.))
            .min_w_0()
            // What is done is no button any more, and follows the name or has its place.
            .when(is_done, |this| this.flex_1())
            .when(!is_done, |this| this.h(high(OFFER)).px(px(10.)).rounded_full().bg(ground))
            // It is higher than the line that it stands in.
            .when(!is_done, |this| this.my(px(-4.)))
            .text_color(ink)
            .child(sign)
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(words.clone()))
            .tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx));
        let Some(press) = press else { return Some(pill.into_any_element()) };
        let today = self.today.clone();
        let hover = if is_on_photo { white().opacity(0.34) } else { tint.solid.opacity(0.26) };
        let pill = pill.role(Role::Button).aria_label(words).cursor_pointer().hover(move |this| this.bg(hover));
        let pill = pill.on_click(move |_, _, cx| {
            cx.stop_propagation();
            today.update(cx, |today, cx| today.press(&notice, &press, cx));
        });
        Some(pill.into_any_element())
    }

    /// What happens with one that the hub does not have, in place of from whom it is.
    fn leaving(
        &self,
        id: Uuid,
        state: &State,
        is_on_photo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let line = |words: SharedString| {
            let line = div().text_caption(&style).truncate().child(words);
            line.when(is_on_photo, |this| this.text_color(white().opacity(0.86)))
        };
        match state {
            State::Leaves(load) => match load.share() {
                Some(share) if share < 1. => {
                    window.request_animation_frame();
                    let bar = div().h_full().w(relative(share.max(0.03))).rounded_full().bg(style.colors.accent);
                    div().h(px(4.)).w_full().rounded_full().bg(black().opacity(0.18)).child(bar).into_any_element()
                }
                _ => line("Adding".into()).into_any_element(),
            },
            State::Waits => line("Waiting for your hub".into()).into_any_element(),
            State::Failed(words) => {
                let again = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    Outbox::of(cx).update(cx, |outbox, cx| outbox.try_again(id, cx));
                };
                let edit = cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(Wants::Again(id)));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(line(format!("Couldn't add this note. {words}").into()).text_color(style.colors.critical))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(Button::new("again", "Try again").small().on_click(again))
                            .child(Button::new("edit", "Edit").small().kind(Kind::Subtle).on_click(edit)),
                    )
                    .into_any_element()
            }
            // Only what other homes would see is held.
            State::Checks | State::Held | State::Arrived(_) => div().into_any_element(),
        }
    }

    /// Hangs it where everybody at this computer sees it, as long as it isn't there.
    fn to_desktop(&self, cx: &mut Context<Self>) -> Option<Button> {
        if is_on_desktop(&OnDesktop::Wall, cx) {
            return None;
        }
        let button = Button::icon_only("wall-on-desktop", Icon::Named("computer"), show_on_desktop_words(cx));
        Some(button.kind(Kind::Subtle).on_click(cx.listener(|_, _, _, cx| {
            show_on_desktop(&OnDesktop::Wall, true, cx);
            cx.notify();
        })))
    }

    fn head(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let history = Button::icon_only("history", Icon::History, "Note history").kind(Kind::Subtle);
        let new = Button::new("new-note", "New note").icon(Icon::Add).kind(Kind::Subtle);
        let facts = [
            Fact::new(Icon::Named("homes"), "Connected homes can't see notes."),
            Fact::new(Icon::History, format!("Removed notes are in the note history for {DAYS_NOTES_ARE_KEPT} days.")),
            Fact::in_the_database(),
        ];
        let access = AccessChip::of("wall-access", Audience::Home, "", facts);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(4.))
            .child(div().text_subtitle(&style).child("Wall"))
            .when(count > 0, |this| this.child(div().text_caption(&style).child(count.to_string())))
            .child(access.plain())
            .child(div().flex_1())
            .children(self.to_desktop(cx))
            .child(history.on_click(|_, window, cx| history::open(window, cx)))
            .child(new.on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::New))))
            .into_any_element()
    }

    /// What it is for, as long as nobody uses it.
    fn empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id("first-note")
            .role(Role::Button)
            .aria_label("New note")
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .h(high(64.))
            .rounded(RADIUS)
            .border_1()
            .border_dashed()
            .border_color(c.control_border)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .reachable(cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::New)))
            .child(Icon::Named("pin").size(px(16.)).text_color(c.text_secondary))
            .child(div().text_note(&style).child("Add a note for everyone at home, such as “Back at 5”"))
            .into_any_element()
    }
}

/// What somebody can do with a note, for its menu. `is_small` says that they do not see all of it.
pub fn deeds(
    note: &Post,
    is_small: bool,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
    #[derive(Clone, Copy)]
    enum Deed {
        Open,
        Edit,
        Copy,
        Remove,
    }
    let all = [
        (is_small, Deed::Open, Picked::from("Open").icon(Icon::Apart)),
        (note.is_mine, Deed::Edit, Picked::from("Edit").icon(Icon::Edit)),
        (!note.text.is_empty(), Deed::Copy, Picked::from("Copy text").icon(Icon::Copy)),
        (true, Deed::Remove, Picked::from("Remove").icon(Icon::Close).divided()),
    ];
    let (doing, options): (Vec<Deed>, Vec<Picked>) =
        all.into_iter().filter(|(is_there, ..)| *is_there).map(|(_, deed, option)| (deed, option)).unzip();
    let note = note.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match doing[index] {
        Deed::Open => alone::open(note.id, cx),
        Deed::Edit => Composer::change(note.clone(), window, cx),
        Deed::Copy => cx.write_to_clipboard(ClipboardItem::new_string(note.text.clone())),
        Deed::Remove => Notes::of(cx).update(cx, |notes, cx| notes.remove(note.id, cx)),
    };
    (options, run)
}

impl Render for WallView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.all(cx);
        let is_known = self.notes.read(cx).known().is_some();
        let width = (page_width(window, cx) - PAGE_EDGE * 2.).min(WIDTH);
        let columns = (((width + GAP) / (wide(LEAST) + GAP)).floor() as usize).max(1);
        let one = (width - GAP * (columns - 1) as f32) / columns as f32;
        let height = high(HEIGHT);
        let style = cx.style();
        let are_wide: Vec<bool> =
            all.iter().map(|it| it.shots.is_empty() && is_long(&it.post, one, height, &style)).collect();
        let places = pack(are_wide.iter().copied(), columns);
        let rows = places.iter().map(|(_, row)| row + 1).max().unwrap_or(0);
        let has_more = rows > ROWS;
        let shown = if self.shows_all { rows } else { rows.min(ROWS) };
        let spots = settling("wall", "notes", window, cx);
        let mut tiles = Vec::new();
        for ((it, is_wide), (column, row)) in all.iter().zip(are_wide).zip(places) {
            if row >= shown {
                continue;
            }
            let span = span(is_wide, columns);
            let room = size(one * span as f32 + GAP * (span - 1) as f32, height);
            let tile = self.one(it, room, window, cx);
            let (left, top) = ((one + GAP) * column as f32, (height + GAP) * row as f32);
            let place = div().absolute().left(left).top(top).w(room.width).h(room.height);
            tiles.push(place.child(spots.item(it.post.id.as_u64_pair().1, (column, row, span, columns), tile)));
        }
        let more = has_more.then(|| {
            let words = if self.shows_all { "Show less".into() } else { format!("Show all {} notes", all.len()) };
            let turn = cx.listener(|this, _: &ClickEvent, _, cx| {
                this.shows_all = !this.shows_all;
                cx.notify();
            });
            div().flex().justify_center().pt(px(10.)).child(Link::new("more", words, turn))
        });
        let has_notes = shown > 0;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(is_known, |this| this.child(self.head(all.len(), cx)))
            .when(is_known && !has_notes, |this| this.child(self.empty(cx)))
            .child(
                smooth("notes")
                    .children(has_notes.then(|| {
                        let height = (height + GAP) * shown as f32 - GAP;
                        div().relative().w(width).h(height).children(tiles)
                    }))
                    .children(more),
            )
    }
}
