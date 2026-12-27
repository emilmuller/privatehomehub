//! Colors to pick from, as a row of dots like in the settings of macOS. The one that was picked has a ring around it.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, ElementId, Hsla, Pixels, Role, SharedString, Toggled, Window, div, px, transparent_black};

use crate::{ActiveStyle, Icon, focus::KeyboardFocus, legible};

/// One color to pick.
pub struct Swatch {
    pub color: Hsla,
    /// What it is called, which shows when the pointer rests on it.
    pub name: SharedString,
    /// For one that stands for more than its color.
    pub icon: Option<Icon>,
}

#[derive(IntoElement)]
pub struct Swatches {
    id: ElementId,
    label: SharedString,
    options: Vec<Swatch>,
    selected: Option<usize>,
    is_small: bool,
    on_pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

impl Swatches {
    /// `label` is what is chosen here, for those who do not see it.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: Vec<Swatch>,
        selected: impl Into<Option<usize>>,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (id, label, selected, on_pick) = (id.into(), label.into(), selected.into(), Rc::new(on_pick));
        Self { id, label, options, selected, is_small: false, on_pick }
    }

    /// For a row with other things in it.
    pub fn small(mut self) -> Self {
        self.is_small = true;
        self
    }
}

impl RenderOnce for Swatches {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Each dot, the ring around it, and what is between two of them.
        let (dot_size, ring, gap): (Pixels, Pixels, Pixels) = match self.is_small {
            true => (px(16.), px(23.), px(1.)),
            false => (px(22.), px(30.), px(4.)),
        };
        let style = cx.style();
        let edge = style.colors.text.opacity(0.12);
        let mut dots = Vec::new();
        for (index, Swatch { color, name, icon }) in self.options.into_iter().enumerate() {
            let (picked, on_pick) = (Some(index) == self.selected, self.on_pick.clone());
            let id = ElementId::from((self.id.clone(), SharedString::from(index.to_string())));
            let focus = KeyboardFocus::of(&id, window, cx);
            let dot = div().flex().items_center().justify_center().size(dot_size).rounded_full().bg(color);
            let sign = icon.map(|icon| icon.size(dot_size * 0.6).text_color(legible(gpui_kit::white(), color, 1.6)));
            let button = div()
                .id(id)
                .role(Role::RadioButton)
                .aria_label(name.clone())
                .aria_toggled(if picked { Toggled::True } else { Toggled::False })
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(ring)
                .rounded_full()
                .border(if self.is_small { px(2.) } else { px(2.5) })
                .border_color(if picked { color } else { transparent_black() })
                .cursor_pointer()
                .track_focus(&focus.handle)
                .on_click(move |_, window, cx| on_pick(index, window, cx))
                .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                .child(dot.border_1().border_color(edge).children(sign))
                .children(focus.ring(ring / 2., &style));
            dots.push(button);
        }
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(self.label)
            .flex()
            .flex_wrap()
            .gap(gap)
            // What can be seen of the first one begins where the words above it do.
            .ml((dot_size - ring) / 2.)
            .children(dots)
    }
}
