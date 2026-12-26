//! Forms as in the settings: rows on a ground of their own, with what each is about at its left and what it is set to at
//! its right. They are read from top to bottom like a list, and take half of the height of fields with labels above them.
//!
//! - [`FormGroup`] is the ground. A [`Field`](crate::Field), [`LongField`](crate::LongField), [`Choice`](crate::Choice),
//!   [`DateField`](crate::DateField) or [`switch`](crate::switch) notices that it is in one and draws itself as a row.
//! - [`Labeled`] and [`form_row`] are the rows for everything else, [`form_name`] is the one for a name with an icon, and
//!   [`form_block`] the place for what needs the whole width.
//! - [`FormOption`] is a row to click as a whole: one of several to choose from, or a way to go on.
//!
//! A question with only one field, such as a new name, has no group. The field stands there on its own.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Role, SharedString, Window, canvas, div, fill, point, px, relative,
    size,
};

use crate::{ActiveStyle, Field, Icon, Style, StyledText, frame::Says, glass::paper, high, page::CARD_EDGE};

/// Said to everything in a group.
#[derive(Clone, PartialEq)]
struct InGroup;

/// Whether this is drawn in a [`FormGroup`], for something that looks different there.
pub fn is_in_group(window: &Window) -> bool {
    window.surroundings::<InGroup>().is_some()
}

/// Rows of a form that belong together. Each child is one, or several that come and go as in [`smooth`](crate::smooth).
/// A group in a group is for a part of a form that has several rows: they go on in the one around them.
#[derive(IntoElement, Default)]
pub struct FormGroup {
    title: Option<SharedString>,
    asides: Vec<AnyElement>,
    note: Option<SharedString>,
    rows: Vec<AnyElement>,
    in_card: bool,
}

impl FormGroup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Above it. Only where the rows don't say by themselves what they are for.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// At the other end of the title, for what can be done with all of it, such as a [`Link`](crate::Link) to edit it.
    pub fn aside(mut self, aside: impl IntoElement) -> Self {
        self.asides.push(aside.into_any_element());
        self
    }

    /// Below it, for what somebody should know about all of it.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Without a ground of its own, for what opens under a row of a [`Card`](crate::Card) and goes on with more rows.
    pub fn in_card(mut self) -> Self {
        self.in_card = true;
        self
    }
}

impl ParentElement for FormGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl RenderOnce for FormGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let line = style.colors.divider.opacity(0.5);
        let rows = self.rows.into_iter().enumerate().map(|(at, row)| {
            // A row that is not there at the moment has no line either.
            let above = canvas(
                |_, _, _| {},
                move |at, (), window, _| {
                    if at.size.height > px(1.) {
                        let from = point(at.left() + CARD_EDGE, at.top());
                        let line_at = gpui_kit::Bounds::new(from, size(at.size.width - CARD_EDGE * 2., px(1.)));
                        window.paint_quad(fill(line_at, line));
                    }
                },
            );
            let above = (at > 0 || self.in_card).then(|| above.absolute().inset_0());
            div().relative().w_full().children(above).child(row)
        });
        let rows = div().flex().flex_col().w_full().children(rows);
        if is_in_group(window) {
            return rows;
        }
        if self.in_card {
            return div().w_full().child(Says(InGroup, rows.into_any_element()));
        }
        let radius = style.metrics.card_radius;
        let ground = div().relative().w_full().rounded(radius).child(paper(radius));
        let beside = |words: Div| words.px(CARD_EDGE);
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(7.))
            .children(self.title.map(|title| {
                let title = div().flex_1().min_w_0().text_strong(&style).child(title);
                beside(div()).flex().items_center().gap(px(16.)).child(title).children(self.asides)
            }))
            .child(ground.child(Says(InGroup, rows.into_any_element())))
            .children(self.note.map(|note| beside(div()).text_caption(&style).child(note)))
    }
}

/// The place of a row in a [`FormGroup`], as high as all others are.
pub(crate) fn line_of_form(style: &Style) -> Div {
    div().flex().items_center().w_full().min_h(high(40.)).gap(px(14.)).px(CARD_EDGE).py(px(5.)).text_body(style)
}

/// A row of a [`FormGroup`]: what it is about, and `value` at the other end.
pub fn form_row(label: impl Into<SharedString>, value: impl IntoElement, cx: &App) -> Div {
    line_of_form(&cx.style())
        .child(div().flex_none().max_w(relative(0.6)).child(label.into()))
        .child(div().flex_1().min_w_0().flex().items_center().justify_end().child(value))
}

/// The first row of a [`FormGroup`] for something that somebody gives a name and an icon: the icon, and beside it the field
/// for the name in larger letters. The field says by its placeholder what goes there.
pub fn form_name(icon: impl IntoElement, name: Field) -> Div {
    let name = div().flex_1().min_w_0().child(name.bare().large());
    div().flex().items_center().w_full().min_h(high(46.)).pl(CARD_EDGE - px(4.)).child(icon).child(name)
}

/// The place in a [`FormGroup`] for what needs its whole width, such as a few people to choose from.
pub fn form_block() -> Div {
    div().w_full().px(CARD_EDGE).py(px(10.))
}

/// The place in a [`FormGroup`] for something to click that lights up by itself and keeps `10` pixels free at its sides, such
/// as a phone number to call. So what can be seen of it begins where all other rows do.
pub fn form_clickable(row: impl IntoElement) -> Div {
    div().w_full().px(CARD_EDGE - px(10.)).py(px(3.)).child(row)
}

/// Shows whether this is the chosen one of several.
fn radio(is_on: bool, style: &Style) -> Div {
    let c = &style.colors;
    let mark = div().flex().flex_none().items_center().justify_center().size(px(16.)).rounded_full();
    if is_on {
        mark.bg(c.accent_ground).child(div().size(px(6.)).rounded_full().bg(c.on_accent))
    } else {
        mark.bg(c.control_hover)
    }
}

type Clicked = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A row of a [`FormGroup`] that is clicked as a whole. It is one of several to choose from when it says whether it is
/// [`chosen`](Self::chosen), and leads further when it doesn't.
#[derive(IntoElement)]
pub struct FormOption {
    id: ElementId,
    title: SharedString,
    text: Option<SharedString>,
    picture: Option<AnyElement>,
    end: Vec<AnyElement>,
    chosen: Option<bool>,
    on_click: Option<Clicked>,
}

impl FormOption {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            text: None,
            picture: None,
            end: Vec::new(),
            chosen: None,
            on_click: None,
        }
    }

    /// Below the title, for what helps to choose.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Before the title, such as the picture of an account.
    pub fn picture(mut self, picture: impl IntoElement) -> Self {
        self.picture = Some(picture.into_any_element());
        self
    }

    pub fn icon(self, icon: Icon, cx: &App) -> Self {
        self.picture(icon.size(px(20.)).flex_none().text_color(cx.style().colors.text_secondary))
    }

    /// Only one in the group is.
    pub fn chosen(mut self, is_chosen: bool) -> Self {
        self.chosen = Some(is_chosen);
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }
}

/// What stands at its end, such as a price.
impl ParentElement for FormOption {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.end.extend(elements);
    }
}

impl RenderOnce for FormOption {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).child(self.title.clone()))
            .children(self.text.map(|text| div().text_caption(&style).child(text)));
        let further = self.chosen.is_none().then(|| Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary));
        let row = div()
            .id(self.id)
            .role(if self.chosen.is_some() { Role::RadioButton } else { Role::Button })
            .aria_label(self.title)
            .when_some(self.chosen, |this, is_chosen| this.aria_selected(is_chosen))
            .flex()
            .items_center()
            .min_h(high(34.))
            .gap(px(12.))
            .px(px(10.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .children(self.chosen.map(|is_chosen| radio(is_chosen, &style)))
            .children(self.picture)
            .child(words)
            .children(self.end)
            .children(further)
            .when_some(self.on_click, |this, on_click| this.on_click(on_click));
        form_clickable(row)
    }
}

/// Something of a form with what it is called, for everything that is no [`Field`](crate::Field): its name stands above it,
/// or at its left in a [`FormGroup`].
#[derive(IntoElement)]
pub struct Labeled {
    label: SharedString,
    value: AnyElement,
    is_wide: bool,
    aside: Option<AnyElement>,
}

impl Labeled {
    pub fn new(label: impl Into<SharedString>, value: impl IntoElement) -> Self {
        Self { label: label.into(), value: value.into_any_element(), is_wide: false, aside: None }
    }

    /// It needs the whole width, so its name stands above it in a [`FormGroup`] too.
    pub fn wide(mut self) -> Self {
        self.is_wide = true;
        self
    }

    /// Something small at the other end of the line with the name, such as a button that adds one more.
    pub fn aside(mut self, aside: impl IntoElement) -> Self {
        self.aside = Some(aside.into_any_element());
        self.wide()
    }
}

impl RenderOnce for Labeled {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let (around, label) = match is_in_group(window) {
            true if !self.is_wide => return form_row(self.label, self.value, cx),
            true => (form_block(), div().text_body(&style)),
            false => (div().w_full(), div().text_label(&style)),
        };
        // The words of a button in there end where everything else does.
        let aside = self.aside.map(|aside| div().flex_none().mr(px(-10.)).child(aside));
        let label = label.flex_1().min_w_0().child(self.label);
        let line = div().flex().items_center().child(label).children(aside);
        around.flex().flex_col().gap(px(6.)).child(line).child(self.value)
    }
}

/// Quiet words that belong to the row above them in a [`FormGroup`].
pub fn form_words(words: impl Into<SharedString>, cx: &App) -> Div {
    div().w_full().px(CARD_EDGE).pb(px(9.)).mt(px(-3.)).text_caption(&cx.style()).child(words.into())
}
