use std::rc::Rc;

use crate::{ActiveStyle, Icon, Platform, Style, StyledText, focus::KeyboardFocus, region};
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::time_field::{HourCycle, TimePrecision};
use gpui_kit::component::{Selectable, Sizable, Size};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, Entity, Hsla, Pixels, Role, SharedString, StyleRefinement,
    Window, div, px, transparent_black,
};

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Something small that floats next to what opened it and goes away with a click elsewhere or with Escape.
///
/// `trigger` is usually a [`Button`](crate::Button). `content` is drawn again every time, so it should not create
/// entities.
pub fn flyout<E: IntoElement>(
    id: impl Into<ElementId>,
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    content: impl Fn(&mut Window, &mut App) -> E + 'static,
    cx: &App,
) -> Popover {
    let style = cx.style();
    Popover::new(id)
        .trigger(trigger)
        .anchor(anchor)
        .rounded(style.metrics.card_radius)
        .p(px(12.))
        .content(move |_, window, cx| content(window, cx))
}

/// One of several things, from a list that opens under it.
#[derive(IntoElement)]
pub struct Choice {
    id: ElementId,
    label: Option<SharedString>,
    options: Vec<Picked>,
    selected: Option<usize>,
    placeholder: SharedString,
    width: Option<Pixels>,
    on_pick: Option<OnPick>,
}

/// One entry of a [`Choice`].
#[derive(Clone)]
pub struct Picked {
    text: SharedString,
    color: Option<Hsla>,
    divided: bool,
}

impl<T: Into<SharedString>> From<T> for Picked {
    fn from(text: T) -> Self {
        Self { text: text.into(), color: None, divided: false }
    }
}

impl Picked {
    /// With a dot in front.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// With a line above it.
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }
}

impl Choice {
    pub fn new(id: impl Into<ElementId>, options: Vec<Picked>, selected: Option<usize>) -> Self {
        Self { id: id.into(), label: None, options, selected, placeholder: "".into(), width: None, on_pick: None }
    }

    /// Shown above it, like the label of a [`Field`](crate::Field).
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Shown while nothing in the list is picked.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn on_pick(mut self, on_pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(on_pick));
        self
    }
}

fn dot(color: Hsla) -> impl IntoElement {
    div().flex_none().size(px(10.)).rounded_full().bg(color)
}

impl RenderOnce for Choice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let picked = self.selected.and_then(|index| self.options.get(index)).cloned();
        let shown = Shown {
            id: (self.id.clone(), "shown").into(),
            name: self.label.clone().unwrap_or_default(),
            text: picked.as_ref().map_or(self.placeholder, |picked| picked.text.clone()),
            color: picked.and_then(|picked| picked.color),
            open: false,
        };
        let (options, selected, on_pick) = (Rc::new(self.options), self.selected, self.on_pick);
        let list = Popover::new(self.id)
            .trigger(shown)
            .trigger_style(StyleRefinement::default().w_full())
            .rounded(style.metrics.card_radius)
            .p(px(4.))
            .content(move |_, _, cx| {
                let style = cx.style();
                let popover = cx.entity();
                let rows = options.iter().enumerate().map(|(index, option)| {
                    let (popover, on_pick) = (popover.clone(), on_pick.clone());
                    menu_row(("option", index), option, selected == Some(index), &style)
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                            if let Some(on_pick) = &on_pick {
                                on_pick(index, window, cx);
                            }
                        })
                        .into_any_element()
                });
                div()
                    .id("options")
                    .flex()
                    .flex_col()
                    .min_w(px(200.))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .children(rows.collect::<Vec<_>>())
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .map(|this| match self.width {
                Some(width) => this.w(width).flex_none(),
                None => this.w_full(),
            })
            .children(self.label.map(|label| div().text_body(&style).child(label)))
            .child(list)
    }
}

fn menu_row(
    id: impl Into<ElementId>,
    option: &Picked,
    selected: bool,
    style: &Style,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let c = &style.colors;
    div()
        .id(id.into())
        .role(Role::MenuItem)
        .aria_label(option.text.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .min_h(style.metrics.control_height)
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .text_body(style)
        .when(option.divided, |this| this.mt(px(9.)))
        .bg(if selected { c.subtle_hover } else { transparent_black() })
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .when(option.divided, |this| {
            this.child(div().absolute().top(px(-5.)).left_0().right_0().h(px(1.)).bg(c.divider))
        })
        .children(option.color.map(dot))
        .child(div().flex_1().child(option.text.clone()))
        .when(selected, |this| this.child(Icon::Check.size(px(14.)).text_color(c.accent_text)))
}

/// The closed state of a [`Choice`].
#[derive(IntoElement)]
struct Shown {
    id: ElementId,
    name: SharedString,
    text: SharedString,
    color: Option<Hsla>,
    open: bool,
}

impl Selectable for Shown {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Shown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let c = &style.colors;
        div()
            .id(self.id)
            .role(Role::ComboBox)
            .aria_label(self.name)
            .aria_value(self.text.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(style.metrics.control_height + px(4.))
            .px(px(11.))
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(c.control_border)
            .bg(if self.open { c.control_pressed } else { c.control })
            .hover(|this| this.bg(c.control_hover))
            .relative()
            .track_focus(&focus.handle)
            .text_body(&style)
            .children(self.color.map(dot))
            .child(div().flex_1().min_w_0().truncate().child(self.text))
            .child(Icon::ChevronDown.size(px(12.)).text_color(c.text_secondary))
            .children(focus.ring(style.metrics.control_radius, &style))
    }
}

/// A few ways to look at the same thing, side by side.
#[derive(IntoElement)]
pub struct Segmented {
    id: &'static str,
    options: &'static [&'static str],
    selected: usize,
    on_pick: OnPick,
}

impl Segmented {
    pub fn new(
        id: &'static str,
        options: &'static [&'static str],
        selected: usize,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id, options, selected, on_pick: Rc::new(on_pick) }
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.button_radius;
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (index, name) in self.options.iter().enumerate() {
            let (on_pick, picked) = (self.on_pick.clone(), index == self.selected);
            let id = ElementId::from((self.id, index));
            let focus = KeyboardFocus::of(&id, window, cx);
            let button = div()
                .id(id)
                .role(Role::Tab)
                .aria_label(*name)
                .aria_selected(picked)
                .relative()
                .flex()
                .items_center()
                .h_full()
                .px(px(14.))
                .rounded(radius - px(1.))
                .text_body(&style)
                .text_color(if picked { c.text } else { c.text_secondary })
                .when(picked, |this| {
                    let raised = if style.dark { c.control_hover } else { gpui_kit::white() };
                    this.bg(raised).when(!style.dark, |this| this.shadow_xs())
                })
                .when(!picked, |this| this.hover(|this| this.bg(c.subtle_hover)))
                .track_focus(&focus.handle)
                .on_click(move |_: &ClickEvent, window, cx| on_pick(index, window, cx))
                .child(*name)
                .children(focus.ring(radius, &style));
            buttons.push(button.into_any_element());
        }
        div()
            .id(self.id)
            .role(Role::TabList)
            .flex()
            .flex_none()
            .h(style.metrics.control_height)
            .p(px(2.))
            .gap(px(2.))
            .rounded(radius)
            .bg(c.control_disabled)
            .border_1()
            .border_color(c.control_border)
            .children(buttons)
    }
}

/// On or off, takes effect right away.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let label = label.into();
    // Windows has narrow tracks with a small thumb, the others wide ones.
    let size = if style.platform == Platform::Windows { Size::Medium } else { Size::Large };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .text_body(&style)
        .child(
            Switch::new(id)
                .checked(on)
                .color(c.accent)
                .accessibility_label(label.clone())
                .with_size(size)
                .on_change(move |on, window, cx| on_change(*on, window, cx)),
        )
        .child(label)
}

/// A day, or a day and a time, to go with [`DateField`].
pub fn date_state(with_time: bool, window: &mut Window, cx: &mut App) -> Entity<DatePickerState> {
    cx.new(|cx: &mut Context<DatePickerState>| {
        let state = DatePickerState::new(window, cx).first_day_of_week(region().first_weekday);
        if with_time {
            let (cycle, format) = if region().clock_24 {
                (HourCycle::H23, "%a %-d %b %Y, %H:%M")
            } else {
                (HourCycle::H12, "%a %-d %b %Y, %-I:%M %P")
            };
            state.time_precision(TimePrecision::Minute).hour_cycle(cycle).date_format(format)
        } else {
            state.date_format("%a %-d %B %Y")
        }
    })
}

/// A field to pick a day in. Make the state with [`date_state`].
#[derive(IntoElement)]
pub struct DateField {
    state: Entity<DatePickerState>,
    label: SharedString,
}

impl DateField {
    pub fn new(state: &Entity<DatePickerState>, label: impl Into<SharedString>) -> Self {
        Self { state: state.clone(), label: label.into() }
    }
}

impl RenderOnce for DateField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(div().text_body(&style).child(self.label.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(style.metrics.control_height + px(4.))
                    .px(px(2.))
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(c.control_border)
                    .bg(c.control)
                    .hover(|this| this.bg(c.control_hover))
                    .child(DatePicker::new(&self.state).appearance(false).accessibility_label(self.label)),
            )
    }
}
