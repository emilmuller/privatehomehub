//! A page as somebody reads it: all of its [parts](crate::reading) below each other, the one that most people can see
//! first, and around them what can be done with the page.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, Context, Entity, EventEmitter, ScrollAnchor, ScrollHandle, Subscription, Window, div, px};
use hub_client::protocol::Audience;
use hub_ui::{ActiveStyle, Beside, Button, Icon, Kind, Scrolls, Toolbar, menu, screen};
use hub_views::wiki::{subjects::Subject, tree::in_words};
use uuid::Uuid;

use crate::{
    LIST,
    deeds::deeds,
    pages::Pages,
    reading::{Leads, Reading, ShowHistory},
};

const HISTORY_WIDTH: f32 = 300.;

pub struct Whole {
    pages: Entity<Pages>,
    parts: Vec<Part>,
    scroll: ScrollHandle,
    /// The part that somebody came for, until it is in view.
    sought: Option<Uuid>,
}

struct Part {
    reading: Entity<Reading>,
    place: ScrollAnchor,
    _hears: [Subscription; 3],
}

impl EventEmitter<Leads> for Whole {}

impl Whole {
    pub fn new(of: Audience, id: Uuid, pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        cx.observe(pages, |this, _, cx| this.put_together(cx)).detach();
        let mut this = Self { pages: pages.clone(), parts: Vec::new(), scroll: ScrollHandle::new(), sought: Some(id) };
        let first = this.part(of, id, true, cx);
        this.parts.push(first);
        this.put_together(cx);
        this
    }

    fn part(&self, of: Audience, id: Uuid, is_main: bool, cx: &mut Context<Self>) -> Part {
        let reading = cx.new(|cx| Reading::new(of, id, is_main, &self.scroll, cx));
        let hears = [
            cx.observe(&reading, |_, _, cx| cx.notify()),
            cx.subscribe(&reading, |this, reading, leads: &Leads, cx| match leads {
                // The rest of the page is still there.
                Leads::Away if this.parts.len() > 1 => {
                    this.parts.retain(|part| part.reading != reading);
                    this.put_in_order(cx);
                }
                leads => cx.emit(leads.clone()),
            }),
            cx.subscribe(&reading, |this, reading, _: &ShowHistory, cx| this.toggle_history(&reading, cx)),
        ];
        Part { reading, place: ScrollAnchor::for_handle(self.scroll.clone()), _hears: hears }
    }

    /// The pages in it, as far as they are known by now.
    pub fn subject(&self, cx: &gpui_kit::App) -> Option<Subject> {
        let pages = self.pages.read(cx);
        self.parts.iter().find_map(|part| {
            let reading = part.reading.read(cx);
            pages.subject(reading.of, reading.id).cloned()
        })
    }

    /// Somebody else may have written a page about the same, or not show one any more.
    fn put_together(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.subject(cx) else { return };
        let mut before = std::mem::take(&mut self.parts);
        for card in subject.parts() {
            let is_it = |part: &Part| {
                let reading = part.reading.read(cx);
                (reading.of, reading.id) == (card.of, card.id)
            };
            let part = match before.iter().position(is_it) {
                Some(at) => before.remove(at),
                None => self.part(card.of, card.id, false, cx),
            };
            self.parts.push(part);
        }
        self.put_in_order(cx);
    }

    fn put_in_order(&self, cx: &mut Context<Self>) {
        for (at, part) in self.parts.iter().enumerate() {
            part.reading.update(cx, |reading, cx| reading.set_main(at == 0, cx));
        }
        cx.notify();
    }

    pub fn has(&self, of: Audience, id: Uuid, cx: &gpui_kit::App) -> bool {
        self.parts.iter().any(|part| (part.reading.read(cx).of, part.reading.read(cx).id) == (of, id))
    }

    /// Brings a part into view.
    pub fn seek(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.sought = Some(id);
        cx.notify();
    }

    /// There is room for the versions of one part only.
    fn toggle_history(&self, reading: &Entity<Reading>, cx: &mut Context<Self>) {
        for part in &self.parts {
            if part.reading == *reading || part.reading.read(cx).has_history() {
                part.reading.update(cx, |reading, cx| reading.toggle_history(cx));
            }
        }
    }

    fn come_into_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.sought else { return };
        // Where a part is, depends on how long those before it are.
        if !self.parts.iter().all(|part| part.reading.read(cx).page().is_some()) {
            return;
        }
        self.sought = None;
        if let Some(part) = self.parts.iter().skip(1).find(|part| part.reading.read(cx).id == id) {
            part.place.scroll_to(window, cx);
            window.on_next_frame(|window, _| window.refresh());
        }
    }

    /// What it has is about the first part, which gives the page its name. Every other part has its own above it.
    fn toolbar(&self, cx: &mut Context<Self>) -> Toolbar {
        let toolbar = Toolbar::new("").inner().places("Wiki");
        let Some(main) = self.parts.first().map(|part| part.reading.clone()) else { return toolbar };
        let Some(page) = main.read(cx).page().cloned() else { return toolbar };
        let subject = self.subject(cx).unwrap_or_else(|| Subject::alone(page.card.clone()));
        let (options, run) = deeds(&subject);
        let trigger = Button::icon_only("more", Icon::More, "More");
        let more = menu("page-menu", trigger, Anchor::TopRight, options, run);
        let of_history = main.clone();
        let history = Button::icon_only("history", Icon::History, "Version history")
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_history(&of_history, cx)));
        let is_current = main.read(cx).is_current();
        let share = Button::new("share-page", "Share")
            .icon(Icon::Named("share"))
            .kind(Kind::Subtle)
            .folds()
            .on_click(move |_, window, cx| main.update(cx, |main, cx| main.share(window, cx)));
        let folder = page.card.folder.clone();
        let edit = Button::new("edit-page", "Edit")
            .icon(Icon::Edit)
            .folds()
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::Edit(page.clone()))));
        let toolbar = if folder.is_empty() { toolbar } else { toolbar.detail(in_words(&folder)) };
        let toolbar = if is_current { toolbar.right(share).right(edit) } else { toolbar };
        toolbar.right(history).right(more)
    }
}

impl Render for Whole {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const LEAST: f32 = 480.;
        self.come_into_view(window, cx);
        let with_history =
            self.parts.iter().map(|part| &part.reading).find(|part| part.read(cx).has_history()).cloned();
        let room = hub_ui::page_width(window, cx) - px(hub_ui::list_room(LIST.0, LIST.1, window, cx));
        let beside = Beside::new("wiki-history", with_history.is_some(), HISTORY_WIDTH, LEAST, room, window, cx);
        let versions = with_history.filter(|_| beside.is_there());
        let versions = versions.map(|part| part.update(cx, |part, cx| part.versions(cx)));
        let parts = self.parts.iter().map(|part| {
            div()
                .id(("part", part.reading.entity_id()))
                .w_full()
                .anchor_scroll(Some(part.place.clone()))
                .child(part.reading.clone())
        });
        let column = div().w_full().max_w(cx.style().metrics.measure).children(parts);
        let body = div()
            .id("page")
            .size_full()
            .scrolls()
            .track_scroll(&self.scroll)
            .px(px(32.))
            .pt(px(26.))
            .pb(px(60.))
            .flex()
            .flex_col()
            .items_center()
            .child(column);
        screen(self.toolbar(cx), beside.lay(body, versions), cx)
    }
}
