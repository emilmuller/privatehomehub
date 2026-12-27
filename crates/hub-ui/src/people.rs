use std::{rc::Rc, sync::LazyLock};

use gpui_kit::component::{Selectable, tooltip::Tooltip};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, ObjectFit, Pixels, Role, SharedString, Window, div, img,
    linear_color_stop, linear_gradient, px, rgb, size, transparent_black, white,
};
use hub_colors::Hue;
use uuid::Uuid;

use crate::{
    ActiveStyle, Icon, Picture, StyledText,
    button::OnClick,
    colors::legible,
    faces::{CIRCLE, Face, Faces, LOGO, Wanted, whole_face},
    focus::KeyboardFocus,
    motion::{Lights, hovered},
    progress_ring_on,
    travel::{Travels, travels},
};

/// A person as a circle: the picture they chose, or else a colour with their initials. The same name always gets the
/// same colour.
#[derive(Clone, IntoElement)]
pub struct Avatar {
    name: SharedString,
    person: Option<Uuid>,
    /// The logo of the company they write for, in case there is no picture of them.
    logo: Option<Uuid>,
    /// Shown instead of whatever is known.
    face: Option<Face>,
    size: Pixels,
    round: f32,
}

/// How wide the face of somebody is at least. A smaller one only shows that there is somebody, but not who. Where there is no
/// room for it, a row gets higher, or shows fewer faces and how many more there are.
pub const LEAST_FACE: Pixels = px(28.);

/// How round a group is, as a share of its width, which tells it apart from a person at a glance.
pub const GROUP: f32 = 0.34;
/// The same for an organization, such as a school. It is as round as a logo.
pub const ORGANIZATION: f32 = LOGO;

impl Avatar {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), person: None, logo: None, face: None, size: px(32.), round: CIRCLE }
    }

    /// Whose picture it is. Without this it shows initials, which is also right for people from other homes.
    pub fn of(mut self, person: impl Into<Option<Uuid>>) -> Self {
        self.person = person.into();
        self
    }

    /// The logo of a company, which it shows if nobody has chosen a picture.
    pub fn logo(mut self, logo: impl Into<Option<Uuid>>) -> Self {
        self.logo = logo.into();
        self
    }

    /// With a picture that is not known everywhere yet, such as one that somebody is choosing.
    pub fn showing(mut self, face: Face) -> Self {
        self.face = Some(face);
        self
    }

    /// Never smaller than [`LEAST_FACE`].
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size.max(LEAST_FACE);
        self
    }

    /// It goes along from one page to the next, see [`travels`](crate::travels). Only for signing in, where somebody
    /// clicks their picture and nothing else stays on the screen.
    pub fn travels(self) -> Travels {
        let id = self.person.map_or_else(|| ElementId::Name(self.name.clone()), ElementId::Uuid);
        travels(id, size(self.size, self.size), |size, _, _| self.size(size.width))
    }

    /// For something other than a person, such as a [`GROUP`] or an [`ORGANIZATION`].
    pub fn round(mut self, round: f32) -> Self {
        self.round = round;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let pixels = self.size.as_f32() * window.scale_factor();
        let known = |id: Option<Uuid>| id.and_then(|id| whole_face(id, cx));
        let shown = self.face.or_else(|| known(self.person)).or_else(|| known(self.logo));
        let round = shown.as_ref().filter(|_| self.round == CIRCLE).map_or(self.round, Face::round);
        let radius = self.size * round;
        if shown.is_none() {
            self.person.into_iter().for_each(|person| Faces::want(Wanted::Face(person), cx));
            self.logo.into_iter().for_each(|logo| Faces::want(Wanted::Logo(logo), cx));
        }
        if let Some(face) = shown.map(|face| face.at(pixels)) {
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
            // The name stands beside it, or is what the whole is called.
            .aria_hidden()
            .child(initials(&self.name))
    }
}

/// From this size on, there is room for a color around an emoji.
const TILE: Pixels = px(26.);

/// An emoji that stands for a group, on a colour that belongs to the name. A small one stands alone, as large as it can
/// be: on a colour, nobody could tell what it is.
pub fn emoji_face(emoji: &str, name: &str, size: Pixels) -> AnyElement {
    let picture = Picture::as_sent(emoji);
    if size >= TILE {
        return EmojiTile { picture, colors: colors_of(name), size }.into_any_element();
    }
    let place = div().flex().flex_none().items_center().justify_center().size(size);
    place.child(picture.size(size * 0.9)).into_any_element()
}

#[derive(IntoElement)]
struct EmojiTile {
    picture: Picture,
    colors: (Hsla, Hsla),
    size: Pixels,
}

impl RenderOnce for EmojiTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // It is as quiet as this on any ground, also on the blue of a selected row.
        let page = cx.style().colors.page.alpha(1.);
        let quiet = |color: Hsla| page.blend(color.opacity(0.6));
        let (light, deep) = self.colors;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .rounded(self.size * GROUP)
            .bg(linear_gradient(145., linear_color_stop(quiet(light), 0.), linear_color_stop(quiet(deep), 1.)))
            .border_1()
            .border_color(light.opacity(0.4))
            .child(self.picture.size(self.size * 0.56))
    }
}

/// A group without a picture, on a colour that belongs to its name. A small one stands alone, as an icon does.
pub fn group_tile(name: &str, size: Pixels) -> AnyElement {
    if size < LEAST_FACE {
        return Icon::Named("group").size(size).flex_none().into_any_element();
    }
    on_its_color(name, 145., size, size * GROUP).child(Icon::Named("group").size(size * 0.6).plain()).into_any_element()
}

/// Of two people [`together`], each is this large as a share of both.
const OF_TWO: f32 = 0.66;

/// Whether both of two people [`together`] can be recognized.
pub fn has_room_for_two(size: Pixels) -> bool {
    size * OF_TWO >= LEAST_FACE
}

/// Two people in the place of one, the first in front, where it [has room for them](has_room_for_two). `behind` is the
/// colour they stand on.
pub fn together(first: Avatar, second: Avatar, size: Pixels, behind: Hsla) -> impl IntoElement {
    let small = size * OF_TWO;
    let front = div().p(px(1.5)).rounded_full().bg(behind).child(first.size(small));
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(div().absolute().top_0().right_0().child(second.size(small)))
        .child(front.absolute().left(px(-1.)).bottom(px(-1.)))
}

/// The picture of somebody that can be changed. The small camera on its edge says so.
#[derive(IntoElement)]
pub struct Changeable {
    id: ElementId,
    label: SharedString,
    icon: Icon,
    face: AnyElement,
    size: Pixels,
    round: f32,
    on_click: OnClick,
}

impl Changeable {
    /// `label` says what a click does.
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
        Self { id: id.into(), label: label.into(), icon: Icon::Named("camera"), face, size, round: CIRCLE, on_click }
    }

    /// Instead of the camera, where a click changes more than the picture.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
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
        let c = &style.colors;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let is_hovered = *hovered.read(cx);
        let (size, radius, on_click) = (self.size, self.size * self.round, self.on_click);
        let over = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius)
            .child(self.icon.size(size * 0.42).text_color(gpui_kit::white()))
            .bg(gpui_kit::black().opacity(0.5))
            .when(!is_hovered, |this| this.opacity(0.));
        // On a circle, the corner of the square around it is not on the edge of the picture.
        let small = (size * 0.3).clamp(px(20.), px(30.));
        let away = size * (self.round * 0.293) - small * 0.5;
        let sign = div()
            .absolute()
            .right(away.max(px(-4.)))
            .bottom(away.max(px(-4.)))
            .size(small)
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(c.flyout)
            .border_1()
            .border_color(c.edge)
            .shadow_sm()
            .child(self.icon.size(small * 0.62).text_color(c.text_secondary))
            .when(is_hovered, |this| this.opacity(0.));
        let words = self.label.clone();
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label)
            .relative()
            .flex_none()
            .size(size)
            .rounded(radius)
            .track_focus(&focus.handle)
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(self.face)
            .child(over)
            .child(sign)
            .children(focus.ring(radius, &style))
    }
}

/// The colours of the system, light and deep, so that white reads well on all of them. Yellow is not one of them, because
/// it would have to be brown for that.
static PORTRAITS: LazyLock<[(Hsla, Hsla); 12]> = LazyLock::new(|| {
    const HUES: [Hue; 12] = [
        Hue::Red,
        Hue::Orange,
        Hue::Green,
        Hue::Mint,
        Hue::Teal,
        Hue::Cyan,
        Hue::Blue,
        Hue::Indigo,
        Hue::Purple,
        Hue::Pink,
        Hue::Brown,
        Hue::Gray,
    ];
    HUES.map(|hue| {
        let color = rgb(hue.fill(false)).into();
        (legible(color, white(), 3.7), legible(color, white(), 5.2))
    })
});

/// A home as a small sign with a house on it, in a colour of its own.
pub fn home_sign(name: &str, size: Pixels) -> impl IntoElement + use<> {
    on_its_color(name, 150., size, size * 0.3).child(Icon::Home.size(size * 0.5).plain())
}

/// A tile for something white, in the colour of a name.
fn on_its_color(name: &str, turned: f32, size: Pixels, radius: Pixels) -> Div {
    let (light, deep) = colors_of(name);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(radius)
        .bg(linear_gradient(turned, linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .text_color(white())
}

/// The two colours that stand for a name, light and deep. The same name always gets the same ones.
pub fn colors_of(name: &str) -> (Hsla, Hsla) {
    PORTRAITS[portrait(name)]
}

fn portrait(name: &str) -> usize {
    // FNV-1a, because it spreads short names well.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    hash as usize % PORTRAITS.len()
}

pub(crate) fn initials(name: &str) -> String {
    // What is short for a title, such as Dr., is not part of the name.
    let is_title = |word: &&str| word.find('.').is_some_and(|dot| dot > 1 && dot == word.len() - 1);
    let titles = name.split_whitespace().take_while(is_title).count();
    let titles = if titles < name.split_whitespace().count() { titles } else { 0 };
    let mut words = name.split_whitespace().skip(titles).filter_map(|word| word.chars().next());
    let first = words.next();
    let last = words.last();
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
        let halo = div().absolute().inset(px(-3.)).rounded_full().border_2().border_color(if lit {
            glow
        } else {
            transparent_black()
        });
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
        const HIGH: Pixels = px(36.);
        let style = cx.style();
        let radius = HIGH / 2.;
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
            .h(HIGH)
            .map(|this| if self.is_named { this.gap(px(8.)).pl(px(5.)).pr(px(14.)) } else { this.w(HIGH) })
            .rounded(radius)
            .track_focus(&focus.handle)
            .child(Avatar::new(self.name.clone()).of(self.person).size(LEAST_FACE))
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
        assert_eq!(
            (initials("Dr. Ingrid Moe"), initials("J. R. Berg"), initials("Dr.")),
            ("IM".into(), "JB".into(), "D".into())
        );
    }
}
