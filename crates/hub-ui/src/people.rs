use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Hsla, ObjectFit, Pixels, Role, SharedString, Window, div, img,
    linear_color_stop, linear_gradient, px, rgb, size, transparent_black, white,
};
use uuid::Uuid;

use crate::{
    ActiveStyle, Icon, Picture, StyledText,
    button::OnClick,
    faces::{Face, face},
    focus::KeyboardFocus,
    motion::{Lights, Warm, blend, hovered},
    progress_ring_on,
    travel::{Travels, travels},
};

/// A person as a circle: the picture they chose, or else a colour with their initials. The same name always gets the
/// same colour.
#[derive(Clone, IntoElement)]
pub struct Avatar {
    name: SharedString,
    person: Option<Uuid>,
    /// Shown instead of whatever is known.
    face: Option<Face>,
    size: Pixels,
    round: f32,
}

/// How round everything about a person is, as a share of its width: a circle.
const CIRCLE: f32 = 0.5;
/// The same for a group, which tells it apart from a person at a glance.
pub const GROUP: f32 = 0.34;

impl Avatar {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), person: None, face: None, size: px(32.), round: CIRCLE }
    }

    /// Whose picture it is. Without this it shows initials, which is also right for people from other homes.
    pub fn of(mut self, person: impl Into<Option<Uuid>>) -> Self {
        self.person = person.into();
        self
    }

    /// With a picture that is not known everywhere yet, such as one that somebody is choosing.
    pub fn showing(mut self, face: Face) -> Self {
        self.face = Some(face);
        self
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// It goes along from one page to the next, see [`travels`](crate::travels). For somebody whose page opens with a click
    /// on their picture, or on what is around it.
    pub fn travels(self) -> Travels {
        let id = self.person.map_or_else(|| ElementId::Name(self.name.clone()), ElementId::Uuid);
        travels(id, size(self.size, self.size), |size, _, _| self.size(size.width))
    }

    /// For something other than a person, such as a [`GROUP`].
    pub fn round(mut self, round: f32) -> Self {
        self.round = round;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let pixels = self.size.as_f32() * window.scale_factor();
        let radius = self.size * self.round;
        let shown = self.face.map(|face| face.at(pixels));
        if let Some(face) = shown.or_else(|| face(self.person?, pixels, cx)) {
            // A picture can be as light or as dark as what is behind it.
            let edge =
                div().absolute().inset_0().rounded(radius).border_1().border_color(style.colors.text.opacity(0.1));
            let face = img(face).size_full().rounded(radius).object_fit(ObjectFit::Cover);
            return div().relative().flex_none().size(self.size).child(face).child(edge);
        }
        let (light, deep) = colors_of(&self.name);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .rounded(radius)
            .bg(linear_gradient(145., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
            .font_family(style.text_font.clone())
            .text_as_sign(0.38, self.size)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(gpui_kit::white())
            .child(initials(&self.name))
    }
}

/// From this size on, there is room for a color around an emoji.
const TILE: Pixels = px(26.);

/// An emoji that stands for a group, on a colour that belongs to the name. A small one stands alone, as large as it can
/// be: on a colour, nobody could tell what it is.
pub fn emoji_face(emoji: &str, name: &str, size: Pixels) -> AnyElement {
    let place = div().flex().flex_none().items_center().justify_center().size(size);
    if size < TILE {
        return place.child(Picture::as_sent(emoji).size(size * 0.9)).into_any_element();
    }
    let (light, deep) = colors_of(name);
    place
        .rounded(size * GROUP)
        .bg(linear_gradient(
            145.,
            linear_color_stop(light.opacity(0.55), 0.),
            linear_color_stop(deep.opacity(0.55), 1.),
        ))
        .border_1()
        .border_color(light.opacity(0.4))
        .child(Picture::as_sent(emoji).size(size * 0.56))
        .into_any_element()
}

/// Two people in the place of one, the first in front. `behind` is the colour they stand on.
pub fn together(first: Avatar, second: Avatar, size: Pixels, behind: Hsla) -> impl IntoElement {
    let small = size * 0.66;
    let front = div().p(px(1.5)).rounded_full().bg(behind).child(first.size(small));
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(div().absolute().top_0().right_0().child(second.size(small)))
        .child(front.absolute().left(px(-1.)).bottom(px(-1.)))
}

/// The picture of somebody that can be changed. A pencil appears on it when the pointer comes near.
#[derive(IntoElement)]
pub struct Changeable {
    id: ElementId,
    label: SharedString,
    face: AnyElement,
    size: Pixels,
    round: f32,
    on_click: OnClick,
}

impl Changeable {
    /// `label` says what a click does, for those who cannot see it.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        avatar: Avatar,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (size, round) = (avatar.size, avatar.round);
        Self::around(id, label, avatar, size, on_click).round(round)
    }

    /// The same for a picture that is not an [`Avatar`], and is `size` wide.
    pub fn around(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        face: impl IntoElement,
        size: Pixels,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (face, on_click) = (face.into_any_element(), Rc::new(on_click));
        Self { id: id.into(), label: label.into(), face, size, round: CIRCLE, on_click }
    }

    /// As round as what it is around.
    pub fn round(mut self, round: f32) -> Self {
        self.round = round;
        self
    }
}

impl RenderOnce for Changeable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let is_hovered = *hovered.read(cx);
        let (size, radius, on_click) = (self.size, self.size * self.round, self.on_click);
        let pencil = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius)
            .child(Icon::Edit.size(size * 0.42).text_color(gpui_kit::white()))
            .warm(&self.id, is_hovered, |this, light| this.bg(gpui_kit::black().opacity(0.5 * light)).opacity(light));
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label)
            .relative()
            .flex_none()
            .size(size)
            .rounded(radius)
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(self.face)
            .child(pencil)
            .children(focus.ring(radius, &style))
    }
}

/// Quiet colours of the same depth, so that nobody stands out by accident. White reads well on all of them.
const PORTRAITS: [(u32, u32); 12] = [
    (0xc26a50, 0xb35c43),
    (0x3f8580, 0x357772),
    (0x7b68b3, 0x6d5aa5),
    (0x5675b8, 0x4867aa),
    (0xb4627c, 0xa5546e),
    (0x9c7a32, 0x8d6c27),
    (0x658548, 0x58773c),
    (0x3f7f9f, 0x347191),
    (0xb05a5a, 0xa14c4d),
    (0x8f7059, 0x80634d),
    (0x98609a, 0x89528b),
    (0x65738c, 0x58667e),
];

/// A home as a small sign with a house on it, in a colour of its own.
pub fn home_sign(name: &str, size: Pixels) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.3)
        .bg(linear_gradient(150., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .text_color(white())
        .child(Icon::Home.size(size * 0.5).plain())
}

/// The same, which goes along from the card of a home to its page, see [`travels`](crate::travels).
pub fn home_sign_of(home: Uuid, name: &str, wide: Pixels) -> Travels {
    let name = name.to_owned();
    travels(home, size(wide, wide), move |size, _, _| home_sign(&name, size.width))
}

/// The two colours that stand for a name, light and deep. The same name always gets the same ones.
pub fn colors_of(name: &str) -> (Hsla, Hsla) {
    let (light, deep) = PORTRAITS[portrait(name)];
    (rgb(light).into(), rgb(deep).into())
}

fn portrait(name: &str) -> usize {
    // FNV-1a, because it spreads short names well.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    hash as usize % PORTRAITS.len()
}

pub(crate) fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|word| word.chars().next());
    let first = words.next();
    let last = words.next_back();
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

/// Somebody to pick, as a big portrait with the name under it.
#[derive(IntoElement)]
pub struct Portrait {
    id: ElementId,
    who: Who,
    person: Option<Uuid>,
    travels: bool,
    note: Option<SharedString>,
    locked: bool,
    busy: bool,
    /// What a click opened is still there.
    open: bool,
    on_click: OnClick,
    on_remove: Option<OnClick>,
}

enum Who {
    /// The whole name, and what to call them.
    Person(SharedString, SharedString),
    Somebody(SharedString),
}

impl Portrait {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        call: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::with(id, Who::Person(name.into(), call.into()), on_click)
    }

    /// An empty place for whoever is not here yet, for a [`flyout`](crate::flyout) that asks who it is, or
    /// [`on_click`](Self::on_click).
    pub fn empty(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self::with(id, Who::Somebody(label.into()), |_, _, _| ())
    }

    fn with(
        id: impl Into<ElementId>,
        who: Who,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let on_click = Rc::new(on_click);
        Self {
            id: id.into(),
            who,
            person: None,
            travels: false,
            note: None,
            locked: false,
            busy: false,
            open: false,
            on_click,
            on_remove: None,
        }
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Rc::new(on_click);
        self
    }

    /// Whose picture it is, see [`Avatar::of`].
    pub fn of(mut self, person: impl Into<Option<Uuid>>) -> Self {
        self.person = person.into();
        self
    }

    /// The picture goes along to what a click opens, see [`Avatar::travels`].
    pub fn travels(mut self) -> Self {
        self.travels = true;
        self
    }

    /// Small words under the name.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Shows that it takes a password.
    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// With a cross to take this person away. A click anywhere on the portrait does it.
    pub fn on_remove(mut self, on_remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(on_remove));
        self
    }
}

impl Selectable for Portrait {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Portrait {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const FACE: Pixels = px(76.);
        const BADGE: Pixels = px(26.);
        let style = cx.style();
        let c = style.colors.clone();
        let radius = style.metrics.card_radius;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let lit = *hovered.read(cx) || self.busy || self.open;
        let removes = self.on_remove.is_some();
        let on_click = self.on_remove.unwrap_or(self.on_click);

        let (name, spoken, face) = match self.who {
            Who::Person(name, call) => {
                let spoken = if removes { format!("Remove {name}").into() } else { name.clone() };
                let face = Avatar::new(name).of(self.person).size(FACE);
                let face = if self.travels { face.travels().into_any_element() } else { face.into_any_element() };
                (call, spoken, face)
            }
            Who::Somebody(label) => {
                let place = div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(FACE)
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(c.text_secondary.opacity(0.6))
                    .child(Icon::Add.size(px(24.)).text_color(c.text_secondary));
                (label.clone(), label, place.into_any_element())
            }
        };
        let badge = |icon: Icon, color: Hsla| {
            div()
                .absolute()
                .bottom(px(-2.))
                .right(px(-2.))
                .flex()
                .items_center()
                .justify_center()
                .size(BADGE)
                .rounded_full()
                .bg(c.flyout)
                .border_1()
                .border_color(c.flyout_border)
                .child(icon.size(px(12.)).text_color(color))
        };
        // A ring around the face of whoever the pointer is over.
        let glow = c.accent;
        let halo = div()
            .absolute()
            .inset(px(-3.))
            .rounded_full()
            .border_2()
            .warm(&self.id, lit, move |this, light| this.border_color(blend(transparent_black(), glow, light)));
        let busy = self.busy.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(gpui_kit::black().opacity(0.45))
                .child(progress_ring_on("busy", px(28.), gpui_kit::white()))
        });
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(spoken)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(108.))
            .pt(px(12.))
            .pb(px(10.))
            .rounded(radius)
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(
                div()
                    .relative()
                    .size(FACE)
                    .child(halo)
                    .child(face)
                    .children(busy)
                    .when(removes, |this| this.child(badge(Icon::Close, c.critical)))
                    .when(self.locked && !removes, |this| this.child(badge(Icon::Lock, c.text_secondary))),
            )
            .child(div().mt(px(12.)).max_w_full().truncate().text_strong(&style).child(name))
            // As high as a line even without a word, because the words may come later.
            .children(self.note.map(|note| div().h(px(16.)).max_w_full().truncate().text_caption(&style).child(note)))
            .children(focus.ring(radius, &style))
    }
}

/// Who is here, as something to click for more.
#[derive(IntoElement)]
pub struct Profile {
    id: ElementId,
    name: SharedString,
    person: Uuid,
    is_named: bool,
    open: bool,
}

impl Profile {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, person: Uuid) -> Self {
        Self { id: id.into(), name: name.into(), person, is_named: false, open: false }
    }

    /// With the name next to the picture, where there is room for it.
    pub fn named(mut self) -> Self {
        self.is_named = true;
        self
    }
}

impl Selectable for Profile {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Profile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let radius = style.metrics.control_radius + px(4.);
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let none = transparent_black();
        div()
            .id(self.id.clone())
            .role(Role::Button)
            .aria_label(self.name.clone())
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(px(36.))
            .map(|this| if self.is_named { this.gap(px(8.)).px(px(6.)) } else { this.w(px(36.)) })
            .rounded(radius)
            .track_focus(&focus.handle)
            .child(Avatar::new(self.name.clone()).of(self.person).size(px(26.)))
            .when(self.is_named, |this| this.child(div().text_body(&style).child(self.name.clone())))
            .children(focus.ring(radius, &style))
            .lights(self.open, [(none, none), (style.colors.subtle_hover, none)])
    }
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_come_from_the_first_and_last_name() {
        assert_eq!(initials("Emil"), "E");
        assert_eq!(initials("ada maria lovelace"), "AL");
        assert_eq!(initials("Åse Ødegård"), "ÅØ");
        assert_eq!(initials("  "), "");
    }
}
