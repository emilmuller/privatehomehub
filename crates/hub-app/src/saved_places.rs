//! The places that people saved on the map, for every field that asks for a place. So nobody has to keep a list twice.

use std::{cell::RefCell, collections::HashMap, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, ElementId, Entity, EventEmitter, Focusable, SharedString, Stateful, Window,
    anchored, div, px, size,
};
use hub_client::{
    Error, Session,
    protocol::{Location, NewPlace, PlaceShown, SavedPlace, ShowPlace, ShownIn},
};
use hub_ui::{ActiveStyle, Icon, Picture, StyledText, fitting_icon, floats, in_front, wide};

use crate::{HomePeople, Loaded, keep};

/// What changes when somebody saves a place or chooses where they see it.
pub const PLACE_TOPICS: &[&str] = &["places", "entities", "place_uses"];

/// The saved places that whoever is signed in sees in the world clock, or in Weather.
pub async fn places_in(session: Session, what: ShownIn) -> Result<Vec<SavedPlace>, Error> {
    let mut all = session.saved_places().await?;
    all.retain(|saved| saved.shown_in.has(what));
    Ok(all)
}

/// Shows somewhere on Earth there as well.
pub async fn show_in(session: Session, place: Location, what: ShownIn) -> Result<PlaceShown, Error> {
    session.show_location(&ShowPlace { place, shown_in: what }).await
}

/// Takes that back, as if nobody had done it.
pub async fn undo_show_in(session: Session, shown: PlaceShown, what: ShownIn) -> Result<(), Error> {
    let place = shown.place;
    match shown.is_new {
        true => session.remove_place(place.id).await,
        false => session.show_place(place.id, place.shown_in.without(what)).await,
    }
}

/// More would hide what the map finds.
const MOST: usize = 4;
/// A click on one of them takes the focus from the field first.
const CLICK: Duration = Duration::from_millis(250);

/// What whoever is signed in can see.
struct Saved {
    all: Loaded<Vec<SavedPlace>>,
}

impl Saved {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(
                cx,
                PLACE_TOPICS,
                |this: &mut Self| &mut this.all,
                |session| async move { session.saved_places().await },
            );
            Self { all: Loaded::Loading }
        })
    }
}

/// Those that somebody may mean who has written so much of a name. The first ones if that is nothing.
fn like(all: &[SavedPlace], words: &str) -> Vec<SavedPlace> {
    let words = words.trim().to_lowercase();
    let is_like = |saved: &&SavedPlace| {
        let (name, address) = (saved.place.name.to_lowercase(), saved.place.address.to_lowercase());
        // Whoever has written all of it needs no help.
        name != words && (name.contains(&words) || words.chars().count() > 2 && address.contains(&words))
    };
    all.iter().filter(is_like).take(MOST).cloned().collect()
}

/// Saved places below a field, while somebody writes in it.
pub struct SavedPlaces {
    words: Entity<InputState>,
    saved: Entity<Saved>,
    is_open: bool,
    floats: bool,
}

/// Somebody picked one of them.
pub struct SavedPicked(pub SavedPlace);

impl EventEmitter<SavedPicked> for SavedPlaces {}

impl SavedPlaces {
    pub fn below(words: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = Saved::of(cx);
        cx.observe(&saved, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(words, window, |this, words, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Focus | InputEvent::Change => {
                    this.is_open = words.focus_handle(cx).is_focused(window);
                }
                InputEvent::Blur => {
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(CLICK).await;
                        this.update_in(cx, |this, window, cx| {
                            this.is_open = this.words.focus_handle(cx).is_focused(window);
                            cx.notify();
                        })
                    })
                    .detach();
                }
                InputEvent::PressEnter { .. } => {}
            }
            cx.notify();
        })
        .detach();
        Self { words: words.clone(), saved, is_open: false, floats: false }
    }

    /// Over what is below the field, for a form that should not move while somebody writes.
    pub fn floating(self) -> Self {
        Self { floats: true, ..self }
    }

    fn shown(&self, cx: &App) -> Vec<SavedPlace> {
        if !self.is_open {
            return Vec::new();
        }
        let all = self.saved.read(cx).all.ready().map_or(&[][..], Vec::as_slice);
        like(all, &self.words.read(cx).value())
    }

    /// The first one, if somebody has written a part of its name.
    pub fn first(&self, cx: &App) -> Option<SavedPlace> {
        if self.words.read(cx).value().trim().is_empty() {
            return None;
        }
        self.shown(cx).into_iter().next()
    }
}

/// A saved place as an address, which begins with its name.
pub fn location_of(saved: SavedPlace) -> Location {
    let NewPlace { name, address, latitude, longitude, .. } = saved.place;
    let address = match address.as_str() {
        "" => name,
        known if known.starts_with(&name) => address,
        _ => format!("{name}, {address}"),
    };
    Location { address, latitude, longitude, country: None }
}

/// The emoji that people know a saved place by: the one that somebody chose, or else what fits its name. A name that says
/// nothing has none.
pub fn icon_of(place: &NewPlace, cx: &App) -> Option<SharedString> {
    thread_local! {
        /// Going through all emoji takes a moment, and a list asks again whenever it's drawn.
        static KNOWN: RefCell<HashMap<String, Option<SharedString>>> = RefCell::default();
    }
    if let Some(icon) = &place.icon {
        return Some(icon.clone().into());
    }
    KNOWN.with_borrow_mut(|known| {
        let guess = || fitting_icon(&place.name, &says_nothing(cx), None).map(SharedString::from);
        known.entry(place.name.clone()).or_insert_with(guess).clone()
    })
}

/// Words in the name of a place that say nothing about what it is. Rose's place is no first place.
pub fn says_nothing(cx: &App) -> Vec<&str> {
    HomePeople::all(cx).iter().map(|person| person.name.as_str()).chain(["place"]).collect()
}

/// One place in a list of them.
pub(crate) fn place_row(
    id: impl Into<ElementId>,
    icon: impl IntoElement,
    name: impl Into<SharedString>,
    address: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = style.colors.clone();
    let address: SharedString = address.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(14.))
        .py(px(8.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .on_click(on_click)
        .child(div().flex_none().text_color(c.accent_text).child(icon))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(name.into()))
                .when(!address.is_empty(), |this| this.child(div().text_caption(&style).truncate().child(address))),
        )
}

impl Render for SavedPlaces {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rows = self.shown(cx).into_iter().enumerate().map(|(index, saved)| {
            let picked = saved.clone();
            let pick = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.is_open = false;
                cx.emit(SavedPicked(picked.clone()));
                cx.notify();
            });
            let icon = match icon_of(&saved.place, cx) {
                Some(emoji) => Picture::new(&emoji).size(px(20.)).into_any_element(),
                None => Icon::Named("bookmark").size(px(20.)).into_any_element(),
            };
            place_row(("saved", index), icon, saved.place.name, saved.place.address, pick, cx)
        });
        let rows: Vec<_> = rows.collect();
        let title = div().text_caption(&style).px(px(14.)).pb(px(4.)).child("Saved places");
        if rows.is_empty() {
            return div();
        }
        let list = div().flex().flex_col().child(title).children(rows);
        if !self.floats {
            return list;
        }
        let list = floats().occlude().w(wide(340.)).p(px(5.)).pt(px(9.)).mt(px(4.)).child(list);
        let list = anchored().snap_to_window_with_margin(px(8.)).child(list);
        div().h_0().child(in_front(list, size(wide(340.), px(320.)), window))
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::{Audience, ShownIn};
    use uuid::Uuid;

    use super::*;

    #[test]
    fn finds_a_place_by_a_part_of_its_name_or_address() {
        let place = |name: &str, address: &str| SavedPlace {
            id: Uuid::nil(),
            audience: Audience::Home,
            place: NewPlace {
                name: name.into(),
                address: address.into(),
                latitude: 60.,
                longitude: 8.,
                icon: None,
                country: None,
            },
            shown_in: ShownIn::default(),
            time_zone: None,
        };
        let all = [place("Cabin", "Fjellveien 3, Geilo"), place("Sports Hall", "Cabin Road 1"), place("Oslo", "")];
        let names = |words| like(&all, words).into_iter().map(|saved| saved.place.name).collect::<Vec<_>>();
        assert_eq!(names(""), ["Cabin", "Sports Hall", "Oslo"]);
        assert_eq!(names("sport"), ["Sports Hall"]);
        assert_eq!(names("geilo"), ["Cabin"]);
        // It is written already, and could only be the other one.
        assert_eq!(names("cabin"), ["Sports Hall"]);
        let [cabin, _, oslo] = all;
        assert_eq!(location_of(cabin).address, "Cabin, Fjellveien 3, Geilo");
        assert_eq!(location_of(oslo).address, "Oslo");
    }
}
