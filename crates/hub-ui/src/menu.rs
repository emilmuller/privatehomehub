use std::rc::Rc;

use gpui_kit::component::{Selectable, popover::Popover};
use gpui_kit::prelude::{FluentBuilder, *};
use gpui_kit::{Anchor, App, ElementId, Role, SharedString, Window, div, px};

use crate::{ActiveStyle, Avatar, Icon, StyledText};

/// One thing to do in a [`menu`].
pub struct MenuItem {
    front: Front,
    label: SharedString,
    note: Option<SharedString>,
    divided: bool,
    on_click: Rc<dyn Fn(&mut Window, &mut App)>,
}

enum Front {
    Icon(Icon),
    /// The name of a person, for their portrait.
    Person(SharedString),
}

impl FluentBuilder for MenuItem {}

impl MenuItem {
    pub fn new(icon: Icon, label: impl Into<SharedString>, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::with(Front::Icon(icon), label.into(), on_click)
    }

    /// With the portrait of a person in front.
    pub fn person(name: impl Into<SharedString>, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let name = name.into();
        Self::with(Front::Person(name.clone()), name, on_click)
    }

    fn with(front: Front, label: SharedString, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { front, label, note: None, divided: false, on_click: Rc::new(on_click) }
    }

    /// Small words under it.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// With a line above it.
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }
}

/// A list of things to do that opens next to what was clicked. `trigger` is usually a [`Button`](crate::Button).
pub fn menu(
    id: impl Into<ElementId>,
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    items: Vec<MenuItem>,
) -> Popover {
    Popover::new(id).trigger(trigger).anchor(anchor).rounded(px(16.)).p(px(5.)).content(move |_, _, cx| {
        let style = cx.style();
        let c = &style.colors;
        let popover = cx.entity();
        let rows = items.iter().enumerate().map(|(index, item)| {
            let (popover, on_click) = (popover.clone(), item.on_click.clone());
            let front = match &item.front {
                Front::Icon(icon) => icon.size(px(17.)).text_color(c.text_secondary).into_any_element(),
                Front::Person(name) => Avatar::new(name.clone()).size(px(28.)).into_any_element(),
            };
            div()
                .id(("item", index))
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(11.))
                .min_h(style.metrics.control_height + px(4.))
                .px(px(10.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .text_body(&style)
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .when(item.divided, |this| {
                    this.mt(px(9.))
                        .child(div().absolute().top(px(-5.)).left(px(6.)).right(px(6.)).h(px(1.)).bg(c.divider))
                })
                .on_click(move |_, window, cx| {
                    popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                    on_click(window, cx);
                })
                .child(div().flex().flex_none().justify_center().w(px(28.)).child(front))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(item.label.clone()))
                        .children(item.note.clone().map(|note| div().truncate().text_caption(&style).child(note))),
                )
        });
        div().flex().flex_col().min_w(px(230.)).max_w(px(320.)).children(rows.collect::<Vec<_>>())
    })
}
