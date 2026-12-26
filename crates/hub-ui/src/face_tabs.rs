//! Whose things are shown, picked by their faces. A ring around each face fills with what they have done.

use std::{f32::consts::TAU, rc::Rc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, Hsla, LineCap, PathBuilder, PathStyle, Pixels, Role, SharedString,
    StrokeOptions, Window, canvas, div, point, px,
};

use crate::{
    ActiveStyle, Avatar, Cheer, Icon, StyledText, cheer,
    focus::KeyboardFocus,
    motion::{USUAL, follow},
};

const FACE: f32 = 44.;
const RING: f32 = 3.;
/// Between the face and the ring.
const AIR: f32 = 3.;
const WHOLE: f32 = FACE + 2. * (RING + AIR);
const WIDE: f32 = 76.;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub struct FaceTab {
    pub name: SharedString,
    /// Without one it stands for everybody.
    pub face: Option<Avatar>,
    /// How many things are done, and how many there are.
    pub progress: Option<(u32, u32)>,
}

#[derive(IntoElement)]
pub struct FaceTabs {
    id: ElementId,
    tabs: Vec<FaceTab>,
    selected: usize,
    on_pick: OnPick,
}

impl FaceTabs {
    pub fn new(
        id: impl Into<ElementId>,
        tabs: Vec<FaceTab>,
        selected: usize,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), tabs, selected, on_pick: Rc::new(on_pick) }
    }
}

impl RenderOnce for FaceTabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, tabs, selected, on_pick } = self;
        let tabs = tabs.into_iter().enumerate().map(|(index, tab)| {
            let tab_id = ElementId::from((id.clone(), SharedString::from(index.to_string())));
            face_tab(tab_id, index, tab, index == selected, on_pick.clone(), window, cx)
        });
        let tabs: Vec<_> = tabs.collect();
        div().id(id).role(Role::TabList).flex().flex_wrap().gap(px(2.)).ml(px(-(WIDE - WHOLE) / 2.)).children(tabs)
    }
}

fn face_tab(
    id: ElementId,
    index: usize,
    tab: FaceTab,
    is_picked: bool,
    on_pick: OnPick,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let share = tab.progress.filter(|(_, all)| *all > 0).map(|(done, all)| (done as f32 / all as f32).min(1.));
    let is_through = share.is_some_and(|share| share >= 1.);
    // It fills in front of whoever ticks something off, and there is a small reward for the last thing.
    let filled = follow((id.clone(), "filled"), share.unwrap_or(0.), USUAL, window, cx);
    let through = window.use_keyed_state((id.clone(), "through"), cx, |_, _| (is_through, 0_usize));
    let times = through.update(cx, |(was, times), _| {
        if is_through && !*was {
            *times += 1;
        }
        *was = is_through;
        *times
    });
    let color = if is_through { c.added } else { c.accent };
    let track = c.divider;
    let ring = share.map(|_| ring(filled, color, track));
    let face = match tab.face {
        Some(face) => face.size(px(FACE)).into_any_element(),
        None => div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(FACE))
            .rounded_full()
            .bg(c.subtle_hover)
            .child(Icon::People.size(px(22.)).text_color(c.accent_text))
            .into_any_element(),
    };
    let face = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size(px(WHOLE))
        .children(ring)
        .child(face)
        .children(cheer(Cheer::Sparks(c.added), times, px(WHOLE)));
    let label: SharedString = match tab.progress {
        Some((done, all)) => format!("{}, {done} of {all} done", tab.name).into(),
        None => tab.name.clone(),
    };
    let focus = KeyboardFocus::of(&id, window, cx);
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(is_picked)
        .relative()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        .w(px(WIDE))
        .pt(px(8.))
        .pb(px(7.))
        .rounded(px(14.))
        .cursor_pointer()
        .when(!is_picked, |this| this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)))
        .track_focus(&focus.handle)
        .on_click(move |_, window, cx| on_pick(index, window, cx))
        .child(face)
        .child(
            div()
                .max_w_full()
                .px(px(8.))
                .py(px(1.))
                .rounded_full()
                .truncate()
                .text_caption(&style)
                // Its name is on the accent color, like the name of a selected file. The ring keeps its colors.
                .when(is_picked, |this| {
                    this.bg(c.accent_ground).text_color(c.on_accent).font_weight(gpui_kit::FontWeight::MEDIUM)
                })
                .child(tab.name),
        )
        .children(focus.ring(px(14.), &style))
        .when(tab.progress.is_some(), |this| {
            this.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        })
        .into_any_element()
}

/// Fills clockwise from the top.
fn ring(share: f32, color: Hsla, track: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            arc(bounds, 1., track, window);
            if share > 0.005 {
                arc(bounds, share.min(1.), color, window);
            }
        },
    )
    .absolute()
    .inset_0()
}

fn arc(bounds: Bounds<Pixels>, share: f32, color: Hsla, window: &mut Window) {
    let radius = (bounds.size.width.as_f32() - RING) / 2.;
    let at = |share: f32| {
        let (y, x) = (TAU * (share - 0.25)).sin_cos();
        bounds.center() + point(px(radius * x), px(radius * y))
    };
    let steps = (share * 96.).ceil().max(1.) as usize;
    let stroke = StrokeOptions { line_width: RING, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(RING)).with_style(PathStyle::Stroke(stroke));
    path.move_to(at(0.));
    for step in 1..=steps {
        path.line_to(at(share * step as f32 / steps as f32));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
