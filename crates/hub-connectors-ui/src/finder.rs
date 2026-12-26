//! Finds a server from whatever somebody types or pastes: the name of a service, a link, the configuration for another
//! program or a command. What it finds shows right away, without a button in between.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Account, Loaded, failure, online};
use hub_client::protocol::connectors::Offer;
use hub_ui::{
    ActiveStyle, Card, Icon, LongField, Reachable, StyledText, Tile, heading, letter_tile, progress_ring, smooth,
};

use crate::look::{sentence, site};

/// Somebody is still typing.
const PAUSE: Duration = Duration::from_millis(250);

pub struct Finder {
    text: Entity<TextareaState>,
    /// The best known ones, for whoever has not typed anything.
    known: Loaded<Vec<Offer>>,
    found: Option<Found>,
    /// What is looked for now. Nobody wants the answer any more once this is gone.
    looking: Option<Task<()>>,
    _listens: Subscription,
}

struct Found {
    /// What somebody has typed for this.
    text: String,
    offers: Result<Vec<Offer>, SharedString>,
}

/// Somebody has chosen this one.
pub struct Chosen(pub Box<Offer>);

impl EventEmitter<Chosen> for Finder {}

impl Finder {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 10)
                .submit_on_enter(true)
                .placeholder("Name, link, configuration or command")
        });
        let listens = cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.look(window, cx),
            InputEvent::PressEnter { shift: false, .. } => this.take_only_one(cx),
            _ => cx.notify(),
        });
        let known = |this: &mut Self| &mut this.known;
        let session = Account::session(cx);
        Loaded::fetch(cx, known, async move { session.look_for_connectors("").await });
        Self { text, known: Loaded::Loading, found: None, looking: None, _listens: listens }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        (self.found, self.looking) = (None, None);
        cx.notify();
    }

    fn typed(&self, cx: &Context<Self>) -> String {
        self.text.read(cx).value().trim().to_owned()
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed(cx);
        if text.is_empty() {
            (self.found, self.looking) = (None, None);
        } else if self.found.as_ref().is_none_or(|found| found.text != text) {
            let session = Account::session(cx);
            self.looking = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let words = text.clone();
                let call =
                    this.update(cx, |_, cx| online(cx, async move { session.look_for_connectors(&words).await }));
                let Ok(call) = call else { return };
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    let offers = answer.map_err(|error| failure(&error, cx));
                    this.found = Some(Found { text, offers });
                    this.looking = None;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// What Enter does, where there is nothing to choose.
    fn take_only_one(&mut self, cx: &mut Context<Self>) {
        let is_new = self.looking.is_none();
        if let Some(Found { offers: Ok(offers), .. }) = self.found.as_ref().filter(|_| is_new)
            && let [offer] = &offers[..]
            && offer.refused.is_none()
        {
            cx.emit(Chosen(Box::new(offer.clone())));
        }
    }

    /// One of those that everybody knows, as a tile.
    fn tile(&self, index: usize, offer: &Offer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chosen = offer.clone();
        let pick = cx.listener(move |_, _, _, cx| cx.emit(Chosen(Box::new(chosen.clone()))));
        let style = cx.style();
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(offer.name.clone()))
            .child(div().text_caption(&style).truncate().children(offer.about.clone()));
        let inside = div().flex().items_center().gap(px(12.)).child(letter_tile(&offer.name, px(36.), cx)).child(words);
        div().flex_1().min_w(px(240.)).child(Tile::new(("known", index), offer.name.clone(), pick).child(inside))
    }

    /// One that was found, with where it goes and whose it is.
    fn row(&self, index: usize, offer: &Offer, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let place = site(&offer.place);
        let place = match &offer.publisher {
            Some(publisher) if *publisher != place => format!("{place}, published by {publisher}"),
            _ => place,
        };
        let about = offer.about.clone().filter(|_| offer.refused.is_none());
        let refused = offer.refused.as_deref().map(sentence);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(offer.name.clone()))
            .children(about.map(|about| div().text_note(&style).line_clamp(2).child(about)))
            .child(div().text_caption(&style).truncate().child(place))
            .children(refused.map(|why| div().text_caption(&style).text_color(c.waiting_text).child(why)));
        let row = div()
            .id(("found", index))
            .flex()
            .items_center()
            .gap(px(14.))
            .min_h(px(56.))
            .px(px(16.))
            .py(px(10.))
            .when(index > 0, |this| this.border_t_1().border_color(c.divider))
            .child(letter_tile(&offer.name, px(36.), cx))
            .child(words);
        if offer.refused.is_some() {
            return row.into_any_element();
        }
        let chosen = offer.clone();
        row.child(Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Chosen(Box::new(chosen.clone())))))
            .into_any_element()
    }

    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = |words: SharedString, cx: &Context<Self>| {
            let style = cx.style();
            div().px(px(2.)).text_note(&style).child(words).into_any_element()
        };
        let Some(found) = &self.found else {
            if self.looking.is_some() {
                let ring = progress_ring("looking", px(22.), cx);
                return div().flex().justify_center().py(px(20.)).child(ring).into_any_element();
            }
            let known = self.known.ready().cloned().unwrap_or_default();
            let tiles: Vec<_> = known.iter().enumerate().map(|(index, offer)| self.tile(index, offer, cx)).collect();
            let tiles = div().flex().flex_wrap().gap(px(2.)).p(px(6.)).children(tiles);
            return Card::new().flush().child(tiles).into_any_element();
        };
        match &found.offers {
            Err(why) => quiet(why.clone(), cx),
            Ok(offers) if offers.is_empty() => {
                quiet("No results. If the service has an MCP server, paste its link here.".into(), cx)
            }
            Ok(offers) => {
                let offers = offers.clone();
                let rows: Vec<_> = offers.iter().enumerate().map(|(index, offer)| self.row(index, offer, cx)).collect();
                Card::new().flush().children(rows).into_any_element()
            }
        }
    }
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = "Search for a service, or paste what the instructions of an MCP server say: a link, a configuration \
                     for another app or a command.";
        let results = self.results(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Add connector", words, cx))
            .child(LongField::new(&self.text, "").grows())
            .child(smooth("results").children(Some(results)))
    }
}
