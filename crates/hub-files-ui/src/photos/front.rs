//! What is at the top of an album, of a day some years ago and of somebody in the photos. It is the picture that somebody
//! clicked, only larger, and it flies from the one place to the other.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, Hsla, MouseButton, Pixels, Role, SharedString, Size, Window, div, px,
    relative, size, white,
};
use hub_client::protocol::{Face, FaceIn, WallPhoto};
use hub_ui::{
    ActiveStyle, Avatar, Icon, Reachable, StyledText, Travels,
    motion::{mix, spring},
    pt, travels,
};
use uuid::Uuid;

use super::{Card, EDGE, Photos, Showing, album_card, album_menu};
use crate::{
    cover::{photo, portrait, shade},
    pictures::Pictures,
};

/// How high the words on a card are, and those at the top of what it opens.
const TITLE: (f32, f32) = (15., 34.);
const TEXT: (f32, f32) = (12., 14.5);
/// How far the words are from the edge.
const INSIDE: (f32, f32) = (18., 28.);
/// The cover is as high as a card, or up to this.
const COVER: (f32, f32) = (190., 340.);
/// And no more than this part of what is in view, so that there are photos below it.
const OF_VIEW: f32 = 0.44;
/// How much slower than everything else the photo on a cover scrolls.
const SLOWER: f32 = 0.3;
/// Somebody among the others, and at the top of their photos.
pub(super) const RING: f32 = 112.;
const HEAD: f32 = 160.;

impl Showing {
    /// What a card that opens this has in common with the top of it.
    fn key(&self) -> Option<ElementId> {
        match self {
            Self::Album(album) => Some(ElementId::Uuid(*album)),
            Self::Memory(year) => Some(("memory", usize::from(year.unsigned_abs())).into()),
            _ => None,
        }
    }
}

/// A cover with words on it, which get larger with it.
struct Poster {
    title: SharedString,
    text: SharedString,
    cover: Option<WallPhoto>,
    /// How much larger the photo is than its frame.
    zoom: f32,
    pictures: Entity<Pictures>,
}

impl Poster {
    fn draw(self, size: Size<Pixels>, window: &mut Window, cx: &mut App) -> gpui_kit::Div {
        let style = cx.style();
        let radius = style.metrics.card_radius;
        let (low, high) = COVER;
        let share = ((size.height.as_f32() - low) / (high - low)).clamp(0., 1.);
        let between = |(small, large): (f32, f32)| mix(small, large, share);
        let inside = px(between(INSIDE));
        let sign = self.cover.is_none().then(|| {
            let sign = Icon::Album.size(px(32.)).text_color(style.colors.text_tertiary);
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(28.)).child(sign)
        });
        let cover = self.cover.map(|cover| photo(&cover, share > 0., radius, self.zoom, &self.pictures, window, cx));
        let text =
            div().text_caption(&style).text_as_large_as(pt(between(TEXT))).text_color(Hsla { a: 0.86, ..white() });
        let title = div().text_strong(&style).text_as_large_as(pt(between(TITLE))).text_color(white());
        div().relative().size_full().children(sign).children(cover).child(shade(radius, 0.72)).child(
            div()
                .absolute()
                .left(inside)
                .right(inside)
                .bottom(inside * 0.78)
                .child(text.truncate().child(self.text))
                .child(title.truncate().child(self.title)),
        )
    }

    fn whole(self, key: Option<ElementId>) -> Travels {
        let whole = Size { width: relative(1.), height: relative(1.) };
        let key = key.unwrap_or_else(|| "poster".into());
        travels(key, whole, move |size, window, cx| self.draw(size, window, cx))
    }
}

/// The face of somebody, cut out of a photo, or their picture where there is no photo of them.
#[derive(IntoElement)]
pub(super) struct InPhotos {
    of: Option<(WallPhoto, Option<Face>)>,
    avatar: Avatar,
    pictures: Entity<Pictures>,
}

impl RenderOnce for InPhotos {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let round = px(RING / 2.);
        let face = match &self.of {
            Some((of, Some(face))) => portrait(of, *face, round, &self.pictures, window, cx),
            Some((of, None)) => photo(of, false, round, 1., &self.pictures, window, cx),
            None => self.avatar.into_any_element(),
        };
        div().relative().flex_none().size(px(RING)).child(face)
    }
}

impl Photos {
    pub(super) fn card(
        &self,
        n: usize,
        card: Card,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let hovered = window.use_keyed_state(("card", n), cx, |_, _| false);
        let lift = spring(("card-lift", n), f32::from(*hovered.read(cx)), window, cx);
        let is_ours = card.front.is_none();
        let (opens, title) = (card.opens.clone(), card.title.clone());
        let album = if let Showing::Album(id) = &opens { Some(*id).filter(|_| is_ours) } else { None };
        let poster = Poster {
            title: card.title,
            text: card.text,
            cover: card.front.or_else(|| self.photo(card.cover?).cloned()),
            zoom: mix(1., 1.05, lift),
            pictures: self.pictures.clone(),
        };
        div()
            .id(("card", n))
            .role(Role::Button)
            .aria_label(title.clone())
            .relative()
            .flex_1()
            .min_w(px(120.))
            .h(height)
            .rounded(style.metrics.card_radius)
            .bg(style.colors.control_disabled)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .when_some(album, |this, album| this.on_mouse_down(MouseButton::Right, album_menu(album, title)))
            .child(div().absolute().inset_0().child(poster.whole(opens.key())))
            .on_click(cx.listener(move |this, _, window, cx| this.go(opens.clone(), window, cx)))
            .reachable(cx)
            .into_any_element()
    }

    /// Somebody as they look in photos.
    pub(super) fn face(&self, id: Uuid, name: &str, face: Option<FaceIn>, is_at_home: bool) -> InPhotos {
        InPhotos {
            of: face.and_then(|it| Some((self.photo(it.file)?.clone(), it.face))),
            avatar: Avatar::new(name.to_owned()).of(is_at_home.then_some(id)).size(px(RING)),
            pictures: self.pictures.clone(),
        }
    }

    /// Whether there is something at the top that has the name on it.
    pub(super) fn has_front(&self) -> bool {
        match &self.showing {
            Showing::Person(_) => true,
            Showing::Album(id) => self.album(*id).is_some_and(|album| album.cover.is_some()),
            Showing::Memory(_) => self.opened().is_some_and(|card| card.cover.is_some()),
            _ => false,
        }
    }

    /// The card that leads here.
    fn opened(&self) -> Option<&Card> {
        self.memories.iter().find(|card| card.opens == self.showing)
    }

    /// The top of the place that is shown, and how high it is.
    pub(super) fn front(&self, width: f32, view: Pixels, cx: &mut Context<Self>) -> Option<(f32, AnyElement)> {
        if !self.has_front() {
            return None;
        }
        let (title, text) = self.heading(cx);
        if let Showing::Person(id) = self.showing {
            return Some((HEAD, self.head(id, title, text, cx)));
        }
        let card = match &self.showing {
            Showing::Album(id) => album_card(self.album(*id)?, cx),
            _ => self.opened()?.clone(),
        };
        let mut cover = card.front.or_else(|| self.photo(card.cover?).cloned())?;
        let (low, high) = COVER;
        let height = (view.as_f32() * OF_VIEW).min(width * 0.56).clamp(low * 0.8, high);
        // The photo stays behind a little when somebody scrolls, as far as there is more of it than its frame shows.
        let gone = -self.scroll.offset().y.as_f32();
        if let (Some(across), Some(down)) = (cover.width, cover.height)
            && across > 0
        {
            let whole = (width * down as f32 / across as f32).max(height);
            let (x, y) = cover.focus.unwrap_or((0.5, 0.45));
            cover.focus = Some((x, y - gone.clamp(0., height) * SLOWER / whole));
        }
        let poster = Poster { title, text, cover: Some(cover), zoom: 1., pictures: self.pictures.clone() };
        let poster = div().size_full().child(poster.whole(self.showing.key()));
        let place = div().h(px(height + 24.)).px(px(EDGE)).py(px(12.)).child(poster);
        Some((height + 24., place.into_any_element()))
    }

    /// The same for somebody in the photos: their face, their name, and whether they're recognized.
    fn head(&self, id: Uuid, name: SharedString, text: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let contact = self.people.ready().and_then(|all| all.contacts.iter().find(|it| it.contact == id));
        let face = match contact {
            Some(contact) => Some(contact.portrait),
            None => self.known(id).and_then(|known| known.portrait),
        };
        let recognition = self.recognition(cx).map(|recognition| div().flex().pt(px(10.)).child(recognition));
        div()
            .h(px(HEAD))
            .flex()
            .items_center()
            .gap(px(22.))
            .px(px(EDGE + 4.))
            .child(self.face(id, &name, face, contact.is_none()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().heading(&style, pt(28.)).truncate().child(name.clone()))
                    .child(div().text_note(&style).truncate().child(text))
                    .children(recognition),
            )
            .into_any_element()
    }
}
