use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, BoxShadow, ClickEvent, ElementId, FontWeight, Hsla, Pixels, Role, SharedString, Window, div,
    linear_color_stop, linear_gradient, px, rgb, transparent_black,
};

use crate::{
    ActiveStyle, Icon, StyledText,
    button::OnClick,
    focus::KeyboardFocus,
    motion::{Warm, blend, hovered},
    nav_is_narrow, progress_ring_on,
};

/// A person as a coloured circle with initials. The same name always gets the same colour.
#[derive(IntoElement)]
pub struct Avatar {
    name: SharedString,
    size: Pixels,
}

impl Avatar {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), size: px(32.) }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let (light, deep) = colors_of(&self.name);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .rounded_full()
            .bg(linear_gradient(145., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
            .shadow(vec![BoxShadow::new(px(0.), px(1.), gpui_kit::white().opacity(0.35)).inset()])
            .font_family(style.text_font.clone())
            .text_size(self.size * 0.38)
            .line_height(self.size)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(gpui_kit::white())
            .child(initials(&self.name))
    }
}

/// Colours that look good together, light and deep.
const PORTRAITS: [(u32, u32); 12] = [
    (0xf5bd85, 0xd66f58),
    (0x93ccba, 0x3b8c86),
    (0xc9abe9, 0x7a60c2),
    (0xa2bff2, 0x4f6fc7),
    (0xf3abbb, 0xc25a7b),
    (0xecd487, 0xb9832b),
    (0xb1d594, 0x558a45),
    (0x95d5ea, 0x3480a8),
    (0xf0a08c, 0xb34a4f),
    (0xd3b69c, 0x8c6247),
    (0xe3a6dc, 0x9a4e9d),
    (0xa7b4c9, 0x56678a),
];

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

fn initials(name: &str) -> String {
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
    note: Option<SharedString>,
    locked: bool,
    busy: bool,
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

    /// An empty place for whoever is not here yet.
    pub fn empty(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::with(id, Who::Somebody(label.into()), on_click)
    }

    fn with(
        id: impl Into<ElementId>,
        who: Who,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let on_click = Rc::new(on_click);
        Self { id: id.into(), who, note: None, locked: false, busy: false, on_click, on_remove: None }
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

impl RenderOnce for Portrait {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const FACE: Pixels = px(76.);
        const BADGE: Pixels = px(26.);
        let style = cx.style();
        let c = style.colors.clone();
        let radius = style.metrics.card_radius;
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let lit = *hovered.read(cx) || self.busy;
        let removes = self.on_remove.is_some();
        let on_click = self.on_remove.unwrap_or(self.on_click);

        let (name, spoken, face) = match self.who {
            Who::Person(name, call) => {
                let spoken = if removes { format!("Remove {name}").into() } else { name.clone() };
                (call, spoken, Avatar::new(name).size(FACE).into_any_element())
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
                .border_color(c.card_border)
                .child(icon.size(px(13.)).text_color(color))
        };
        // Lamplight behind the face of whoever the pointer is over.
        let glow = c.accent;
        let halo = div().absolute().inset(px(-3.)).rounded_full().border_2().warm(&self.id, lit, move |this, light| {
            this.border_color(blend(transparent_black(), glow, light)).shadow(vec![
                BoxShadow::new(px(0.), px(6.), glow.opacity(0.35 * light)).blur_radius(px(26.)).spread_radius(px(1.)),
            ])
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
            .cursor_pointer()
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
            .children(self.note.map(|note| div().max_w_full().truncate().text_caption(&style).child(note)))
            .children(focus.ring(radius, &style))
    }
}

/// Who is here, as something to click for more.
#[derive(IntoElement)]
pub struct Profile {
    id: ElementId,
    name: SharedString,
    note: SharedString,
    open: bool,
}

impl Profile {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, note: impl Into<SharedString>) -> Self {
        Self { id: id.into(), name: name.into(), note: note.into(), open: false }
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
        let hovered = hovered(&self.id, window, cx);
        let lit = self.open || *hovered.read(cx);
        let over = style.colors.subtle_hover;
        let narrow = nav_is_narrow(window);
        div()
            .id(self.id.clone())
            .role(Role::Button)
            .aria_label(self.name.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(11.))
            .w_full()
            .p(if narrow { px(5.) } else { px(8.) })
            .rounded(radius)
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .child(Avatar::new(self.name.clone()).size(px(36.)))
            .when(!narrow, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).font_weight(FontWeight::SEMIBOLD).truncate().child(self.name))
                        .child(div().text_caption(&style).truncate().child(self.note)),
                )
                .child(Icon::MoreUpDown.size(px(15.)).text_color(style.colors.text_secondary))
            })
            .children(focus.ring(radius, &style))
            .warm(&self.id, lit, move |this, light| this.bg(blend(transparent_black(), over, light)))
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
