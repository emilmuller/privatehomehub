//! What there is to know about the place or the person that is selected, on a card at its marker. The list beside the map
//! stays as it is. The buttons of the card and a right click offer the same, see [`Act`].

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Pixels, Point, Role, SharedString,
    WeakEntity, Window, div, px,
};
use hub_app::{ask_for_whom, for_whom};
use hub_calendar_ui::{open_event, when};
use hub_client::protocol::{Audience, SavedPlace, ShownIn};
use hub_fields_ui::{Details, add_to};
use hub_map::Spot;
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Kind, Picked, Reachable, StyledText, menu, open_menu, progress_ring, region,
    side_heading,
};
use hub_views::map::short_address;
use uuid::Uuid;

use crate::{
    page::{MapPage, Shown, home_spot},
    settings::Settings,
};

/// What can be done with what is selected.
#[derive(Clone, Copy)]
pub enum Act {
    Directions,
    Message,
    StopSharing,
    /// Asks who can see it.
    Save,
    Rename(Uuid),
    ChangeIcon(Uuid),
    /// Everywhere besides the map.
    ShowIn(Uuid, ShownIn),
    AddDetail(Uuid),
    Remove(Uuid),
    Copy,
}

/// What a menu is about. That does not have to be what is selected.
pub enum About {
    Place(Box<Shown>),
    /// By their marker.
    Person(Uuid),
}

/// Draws the card for the map, which keeps it at the marker. Every marker gets one of its own.
pub struct Card {
    page: WeakEntity<MapPage>,
    /// What it was about when it was drawn last. It still shows that while it closes.
    about: Option<About>,
    /// What people and the assistant have added to the place, if it is saved.
    details: Option<(Uuid, Entity<Details>)>,
    focus: FocusHandle,
}

impl Card {
    pub fn new(page: WeakEntity<MapPage>, cx: &mut Context<Self>) -> Self {
        Self { page, about: None, details: None, focus: cx.focus_handle() }
    }

    /// From here Tab leads to its buttons.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn details(&mut self, cx: &mut Context<Self>) -> Option<Entity<Details>> {
        let Some(About::Place(shown)) = &self.about else { return None };
        let id = shown.saved?;
        if self.details.as_ref().is_none_or(|(known, _)| *known != id) {
            let name = shown.place.name.clone();
            let details = cx.new(|cx| Details::new(id, name, cx).quiet());
            cx.observe(&details, |_, _, cx| cx.notify()).detach();
            self.details = Some((id, details));
        }
        let (_, details) = self.details.as_ref()?;
        (!details.read(cx).is_empty()).then(|| details.clone())
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, me) = (self.page.clone(), cx.entity_id());
        let is_open = page.read_with(cx, |page, _| page.is_open(me)).unwrap_or_default();
        if is_open && let Some(about) = page.read_with(cx, |page, _| page.about_shown()).ok().flatten() {
            self.about = Some(about);
        }
        let details = self.details(cx);
        let about = self.about.as_ref();
        let draw = |about| page.update(cx, |page, cx| page.card(about, is_open, details, cx)).ok().flatten();
        let content = about.and_then(draw);
        div()
            .track_focus(&self.focus)
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    let _ = page.update(cx, |page, cx| page.leave_card(window, cx));
                }
            })
            .children(content)
    }
}

fn changes(id: Uuid, saved: Option<&SavedPlace>) -> Vec<(Picked, Act)> {
    let now = saved.map(|saved| saved.shown_in).unwrap_or_default();
    // Another click takes it back.
    let shown_in = |name: &'static str, icon: Icon, what: ShownIn| {
        let is_there = now.has(what);
        let then = if is_there { now.without(what) } else { now.and(what) };
        (Picked::from(name).icon(icon).chosen(is_there), Act::ShowIn(id, then))
    };
    vec![
        (Picked::from("Rename").icon(Icon::Named("rename")), Act::Rename(id)),
        (Picked::from("Change icon").icon(Icon::Smile), Act::ChangeIcon(id)),
        (Picked::from("Add detail").icon(Icon::Add), Act::AddDetail(id)),
        shown_in("Show in Weather", Icon::Named("weather"), ShownIn::WEATHER),
        shown_in("Show in world clock", Icon::Clock, ShownIn::CLOCK),
        (Picked::from("Remove").icon(Icon::Delete), Act::Remove(id)),
    ]
}

impl MapPage {
    fn acts(&self, about: &About, cx: &App) -> Vec<(Picked, Act)> {
        let directions = (Picked::from("Directions").icon(Icon::Named("directions")), Act::Directions);
        match about {
            About::Place(shown) => {
                let copy = if shown.place.address.is_empty() { "Copy coordinates" } else { "Copy address" };
                let save = || vec![(Picked::from("Save…").icon(Icon::Named("bookmark")), Act::Save)];
                let more = shown.saved.map_or_else(save, |id| changes(id, self.saved_place(id)));
                let copy = (Picked::from(copy).icon(Icon::Copy).divided(), Act::Copy);
                [directions].into_iter().chain(more).chain([copy]).collect()
            }
            About::Person(who) => match self.sharers.read(cx).get(*who) {
                Some(somebody) if somebody.is_me => {
                    vec![(Picked::from("Stop sharing location").icon(Icon::Close), Act::StopSharing)]
                }
                Some(_) => vec![directions, (Picked::from("Message").icon(Icon::Comment), Act::Message)],
                None => Vec::new(),
            },
        }
    }

    /// Saves the place for whoever somebody chooses.
    fn saves(&self, shown: &Shown, cx: &Context<Self>) -> impl Fn(Audience, &mut Window, &mut App) + 'static {
        let (this, shown) = (cx.weak_entity(), shown.clone());
        move |audience, _, cx| {
            let _ = this.update(cx, |this, cx| {
                // Its name may have been looked up since the menu opened.
                let now = this.shown.as_ref().filter(|now| now.spot() == shown.spot());
                let place = now.map_or_else(|| shown.place.clone(), |now| now.place.clone());
                this.save(place, audience, cx);
            });
        }
    }

    fn act(&mut self, act: Act, about: &About, window: &mut Window, cx: &mut Context<Self>) {
        match (act, about) {
            (Act::Save, About::Place(shown)) => {
                ask_for_whom(window.mouse_position(), None, self.saves(shown, cx), window, cx);
            }
            (Act::Rename(id), _) => self.rename(id, window, cx),
            (Act::ChangeIcon(id), _) => self.ask_for_icon(id, window, cx),
            (Act::ShowIn(id, shown_in), _) => self.show_in(id, shown_in, cx),
            (Act::AddDetail(id), About::Place(shown)) => add_to(id, shown.place.name.clone(), window, cx),
            (Act::Remove(id), _) => self.remove(id, cx),
            (Act::Copy, About::Place(shown)) => {
                let place = &shown.place;
                let words = match place.address.is_empty() {
                    true => format!("{:.6}, {:.6}", place.latitude, place.longitude),
                    false => place.address.clone(),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(words));
            }
            (Act::Directions, About::Place(shown)) => self.lead_outside(shown.spot(), cx),
            (_, About::Person(who)) => {
                let Some(somebody) = self.sharers.read(cx).get(*who).cloned() else { return };
                match (act, somebody.spot()) {
                    (Act::Message, _) => somebody.write(cx),
                    (Act::StopSharing, _) => somebody.stop(cx),
                    (Act::Directions, Some(spot)) => self.lead_outside(spot, cx),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn lead_outside(&self, to: Spot, cx: &mut App) {
        cx.open_url(&Settings::load(cx).directions.directions(to));
    }

    /// What a right click on something offers.
    pub(crate) fn offer(&self, about: About, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (options, acts): (Vec<_>, Vec<_>) = self.acts(&about, cx).into_iter().unzip();
        let this = cx.entity().downgrade();
        let run = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.act(acts[index], &about, window, cx));
        };
        open_menu(at, options, run, window, cx);
    }

    fn act_on_shown(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(about) = self.about_shown() {
            self.act(act, &about, window, cx);
        }
    }

    /// Without `is_open` it is closing, and only to look at.
    fn card(
        &self,
        about: &About,
        is_open: bool,
        details: Option<Entity<Details>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match about {
            About::Place(shown) => Some(self.about(shown, is_open, details, cx)),
            About::Person(who) => self.about_somebody(*who, cx),
        }
    }

    fn button(&self, id: &'static str, name: &'static str, icon: Icon, act: Act, cx: &mut Context<Self>) -> Button {
        let click = cx.listener(move |this, _, window, cx| this.act_on_shown(act, window, cx));
        Button::new(id, name).icon(icon).on_click(click)
    }

    /// The picture, the name and what is below it, and the button that closes the card.
    fn head(
        &self,
        sign: AnyElement,
        name: SharedString,
        note: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = cx.style();
        let close = Button::icon_only("close-card", Icon::Close, "Close").kind(Kind::Subtle);
        let note = note.map(|note| div().text_body(&style).text_color(style.colors.text_secondary).child(note));
        div()
            .flex()
            .items_start()
            .gap(px(11.))
            .child(sign)
            .child(
                // A single line stands beside the middle of the picture.
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(38.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(div().text_subtitle(&style).child(name))
                    .children(note),
            )
            .child(close.on_click(cx.listener(|this, _, window, cx| this.leave_card(window, cx))))
    }

    fn about_somebody(&self, who: Uuid, cx: &mut Context<Self>) -> Option<AnyElement> {
        let somebody = self.sharers.read(cx).get(who)?.clone();
        let face = Avatar::new(somebody.name.clone()).of(somebody.person).size(px(38.)).into_any_element();
        let (name, ends) = (somebody.called(), somebody.left());
        let words = somebody.words(cx);
        let style = cx.style();
        let buttons = div().flex().gap(px(8.));
        let buttons = match somebody.is_me {
            true => buttons.child(self.button("stop-sharing", "Stop sharing", Icon::Close, Act::StopSharing, cx)),
            false => buttons
                .child(
                    self.button("directions", "Directions", Icon::Named("directions"), Act::Directions, cx).primary(),
                )
                .child(self.button("message", "Message", Icon::Comment, Act::Message, cx)),
        };
        let words = div().text_body(&style).child(words);
        let card = div().flex().flex_col().gap(px(12.)).p(px(14.));
        Some(card.child(self.head(face, name, Some(ends), cx)).child(words).child(buttons).into_any_element())
    }

    fn about(
        &self,
        shown: &Shown,
        is_open: bool,
        details: Option<Entity<Details>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let place = &shown.place;
        let sign = match shown.saved {
            Some(_) if is_open => self.icon_choice.clone().into_any_element(),
            _ => shown.icon.badge(shown.color, px(38.), cx).into_any_element(),
        };
        let away = home_spot(cx).map(|home| home.distance(shown.spot())).filter(|away| *away > 30.);
        let away = away.map(|away| format!("{} from home", region().distance(away)));
        let kind = (!place.kind.is_empty()).then(|| place.kind.clone().into());
        let buttons = div()
            .flex()
            .gap(px(8.))
            .child(self.button("directions", "Directions", Icon::Named("directions"), Act::Directions, cx).primary())
            .child(self.keep(shown, cx));
        let fact = |icon: Icon, words: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(4.))
                .rounded(style.metrics.control_radius)
                .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
                .child(div().flex_1().min_w_0().text_body(&style).child(words))
        };
        let link = |id: &'static str, icon: Icon, words: SharedString, url: String| {
            fact(icon, words)
                .id(id)
                .role(Role::Link)
                .text_color(c.accent_text)
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        let website = place.website.as_ref().and_then(|url| {
            // Anybody can write anything into the data.
            let is_web = url.starts_with("https://") || url.starts_with("http://");
            is_web.then(|| link("website", Icon::Globe, short_address(url).to_owned().into(), url.clone()))
        });
        let phone = place.phone.as_ref().map(|phone| {
            let digits: String = phone.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
            link("phone", Icon::Named("phone"), phone.clone().into(), format!("tel:{digits}"))
        });
        let facts = div()
            .flex()
            .flex_col()
            .when(!place.address.is_empty(), |this| this.child(fact(Icon::Place, place.address.clone().into())))
            .children(away.map(|away| fact(Icon::Home, away.into())))
            .children(phone)
            .children(website)
            .when(shown.is_looking, |this| this.child(div().py(px(4.)).child(progress_ring("looking", px(16.), cx))));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .child(self.head(sign, place.name.clone().into(), kind, cx))
            .child(facts)
            .children(details)
            .children(self.events_there(shown, cx))
            .child(buttons)
            .into_any_element()
    }

    fn events_there(&self, shown: &Shown, cx: &mut Context<Self>) -> Option<AnyElement> {
        if shown.events.is_empty() {
            return None;
        }
        let style = cx.style();
        let lines = shown.events.iter().take(3).enumerate().map(|(number, event)| {
            let occurrence = event.clone();
            div()
                .id(("event-there", number))
                .role(Role::Button)
                .aria_label(event.title.clone())
                .px(px(10.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(style.colors.subtle_hover))
                .reachable(cx)
                .on_click(move |_, window, cx| open_event(occurrence.clone(), window, cx))
                .child(div().text_strong(&style).truncate().child(event.title.clone()))
                .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(when(&event.when)))
        });
        let lines: Vec<_> = lines.collect();
        // The rows have room of their own around their words.
        let list = div().flex().flex_col().mx(px(-10.));
        Some(list.child(side_heading("Upcoming events", cx).pt(px(0.))).children(lines).into_any_element())
    }

    /// Saves the place, or what can be done with it once it is saved.
    fn keep(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let button = |id, name| Button::new(id, name).icon(Icon::Named("bookmark")).opens_menu();
        let Some(id) = shown.saved else {
            return for_whom("save-menu", button("save-place", "Save"), cx, self.saves(shown, cx)).into_any_element();
        };
        let (options, acts): (Vec<_>, Vec<_>) = changes(id, self.saved_place(id)).into_iter().unzip();
        let this = cx.entity().downgrade();
        menu("keep-menu", button("saved", "Saved"), Anchor::TopLeft, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| this.act_on_shown(acts[index], window, cx));
        })
        .into_any_element()
    }
}
