use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, ElementId, Hsla, Role, SharedString, Window, div, px, transparent_black,
};

use crate::{ActiveStyle, Icon, Platform, Style, StyledText, parts::progress_ring_on};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The one thing most people came to do. Use it once per screen.
    Primary,
    #[default]
    Standard,
    /// No background until the pointer is over it.
    Subtle,
    /// For what cannot be undone.
    Danger,
}

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    name: Option<SharedString>,
    icon: Option<Icon>,
    kind: Kind,
    large: bool,
    wide: bool,
    busy: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { label: Some(label.into()), ..Self::empty(id.into()) }
    }

    /// A button with only an icon. `name` is what a screen reader says.
    pub fn icon_only(id: impl Into<ElementId>, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self { icon: Some(icon), name: Some(name.into()), kind: Kind::Subtle, ..Self::empty(id.into()) }
    }

    fn empty(id: ElementId) -> Self {
        Self {
            id,
            label: None,
            name: None,
            icon: None,
            kind: Kind::default(),
            large: false,
            wide: false,
            busy: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(Kind::Primary)
    }

    /// Taller, for the main action of a form.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// As wide as whatever it is in.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Shows that work is under way, and ignores clicks until it is done.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(listener));
        self
    }
}

/// What a button looks like at rest, under the pointer and when pressed.
struct Look {
    rest: Hsla,
    hover: Hsla,
    pressed: Hsla,
    text: Hsla,
    border: Hsla,
}

impl Look {
    fn of(kind: Kind, disabled: bool, style: &Style) -> Self {
        let c = &style.colors;
        let look = |rest, hover, pressed, text, border| Self { rest, hover, pressed, text, border };
        if disabled {
            let rest = if kind == Kind::Subtle { transparent_black() } else { c.control_disabled };
            return look(rest, rest, rest, c.text_disabled, transparent_black());
        }
        match kind {
            Kind::Primary => look(c.accent, c.accent_hover, c.accent_pressed, c.on_accent, transparent_black()),
            Kind::Standard => look(c.control, c.control_hover, c.control_pressed, c.text, c.control_border),
            Kind::Subtle => look(transparent_black(), c.subtle_hover, c.subtle_pressed, c.text, transparent_black()),
            Kind::Danger => look(c.control, c.critical_background, c.critical_background, c.critical, c.control_border),
        }
    }
}

/// The ring around whatever the keyboard is on. Two colours, so that it shows on any background.
pub(crate) fn focus_ring(style: &Style) -> Vec<BoxShadow> {
    let ring = |color, spread: f32| BoxShadow::new(px(0.), px(0.), color).spread_radius(px(spread));
    if style.platform == Platform::Windows {
        vec![ring(style.colors.focus_outer, 3.), ring(style.colors.focus_inner, 1.)]
    } else {
        vec![ring(style.colors.focus_outer, 3.)]
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let look = Look::of(self.kind, self.disabled, &style);
        let height = style.metrics.control_height + if self.large { px(6.) } else { px(0.) };
        let only_icon = self.label.is_none();
        let quiet = self.disabled || self.busy;
        let name = self.name.clone().or_else(|| self.label.clone()).unwrap_or_default();
        let raised = self.kind == Kind::Standard && !self.disabled && style.platform == Platform::Windows;

        let front: Option<AnyElement> = if self.busy {
            Some(progress_ring_on("busy", px(16.), look.text).into_any_element())
        } else {
            self.icon.map(|icon| icon.size(px(16.)).into_any_element())
        };

        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .h(height)
            .when(only_icon, |this| this.w(height))
            .when(!only_icon, |this| this.px(px(if self.large { 20. } else { 12. })))
            .when(self.wide, |this| this.w_full())
            .rounded(style.metrics.button_radius)
            .border_1()
            .border_color(look.border)
            .bg(look.rest)
            .text_body(&style)
            .text_color(look.text)
            .when(self.kind == Kind::Primary && style.platform != Platform::Windows, |this| {
                this.font_weight(gpui_kit::FontWeight::MEDIUM)
            })
            .when(raised, |this| this.shadow(vec![BoxShadow::new(px(0.), px(-1.), style.colors.control_edge).inset()]))
            .when(!self.disabled, |this| {
                this.focusable().tab_index(0).focus_visible(|this| this.shadow(focus_ring(&style)))
            })
            .when(!quiet, |this| {
                this.hover(|this| this.bg(look.hover))
                    .active(|this| this.bg(look.pressed))
                    .when_some(self.on_click, |this, on_click| {
                        this.on_click(move |event, window, cx| on_click(event, window, cx))
                    })
            })
            .children(front)
            .children(self.label)
    }
}

/// Text that does something when clicked.
pub fn link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let style = cx.style();
    let label = label.into();
    div()
        .id(id.into())
        .role(Role::Link)
        .aria_label(label.clone())
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .mx(px(-6.))
        .rounded(style.metrics.control_radius)
        .text_body(&style)
        .text_color(style.colors.accent_text)
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_visible(|this| this.shadow(focus_ring(&style)))
        .hover(|this| this.bg(style.colors.subtle_hover))
        .active(|this| this.bg(style.colors.subtle_pressed))
        .on_click(on_click)
        .child(label)
}
