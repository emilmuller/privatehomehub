//! Forms as in the settings: rows on a ground of their own, with what each is about at its left and what it is set to at
//! its right. They are read from top to bottom like a list, and take half of the height of fields with labels above them.
//!
//! - [`FormGroup`] is the ground. A [`Field`](crate::Field), [`LongField`](crate::LongField), [`Choice`](crate::Choice),
//!   [`DateField`](crate::DateField) or [`switch`](crate::switch) notices that it is in one and draws itself as a row.
//! - [`Labeled`] and [`form_row`] are the rows for everything else, [`form_name`] is the one for a name with an icon, and
//!   [`form_block`] the place for what needs the whole width.
//! - [`FormOption`] is a row to click as a whole: one of several to choose from, one to tick, or a way to go on.
//! - [`form_item`] is a row for somebody or something with a picture, and what can be done with it at its end.
//!
//! A question with only one field, such as a new name, has no group. The field stands there on its own.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Pixels, Role, SharedString, Toggled, Window, canvas, div, fill, point,
    px, relative, size,
};

use crate::{
    ActiveStyle, Field, Icon, Style, StyledText, frame::Says, glass::paper, high, in_order, page::CARD_EDGE,
    tick::check_box,
};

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
    sign: Option<AnyElement>,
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

    /// Right after the title, for something small that holds for all of it, such as who can see it.
    pub fn sign(mut self, sign: impl IntoElement) -> Self {
        self.sign = Some(sign.into_any_element());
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

    /// Rows that come and go while somebody looks at them, each with a key that nothing else in the group has. The others
    /// glide to their new places, see [`in_order`].
    pub fn in_order<K: Into<ElementId>, E: IntoElement>(
        self,
        id: impl Into<ElementId>,
        rows: impl IntoIterator<Item = (K, E)>,
    ) -> Self {
        let rows = rows.into_iter().enumerate();
        let rows = rows.map(|(at, (key, row))| (key, below_line(at > 0, row.into_any_element())));
        self.child(in_order(id, px(0.), rows))
    }
}

impl ParentElement for FormGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

/// A row with the line between it and the one before. A row that is not there at the moment has no line either.
fn below_line(has_line: bool, row: AnyElement) -> Div {
    let line = canvas(
        |_, _, _| {},
        |at, (), window, cx| {
            if at.size.height > px(1.) {
                let from = point(at.left() + CARD_EDGE, at.top());
                let line_at = gpui_kit::Bounds::new(from, size(at.size.width - CARD_EDGE * 2., px(1.)));
                window.paint_quad(fill(line_at, cx.style().colors.divider.opacity(0.5)));
            }
        },
    );
    div().relative().w_full().children(has_line.then(|| line.absolute().inset_0())).child(row)
}

impl RenderOnce for FormGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let rows = self.rows.into_iter().enumerate().map(|(at, row)| below_line(at > 0 || self.in_card, row));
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
                let title = div().min_w_0().text_strong(&style).child(title);
                let title =
                    div().flex().flex_1().min_w_0().items_center().gap(px(10.)).child(title).children(self.sign);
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

/// How large the picture of somebody is in a row of a [`FormGroup`].
pub const FORM_PICTURE: Pixels = px(30.);

/// What somebody reads in a row with a picture: a title, and below it what helps to know which one it is.
fn title_and_text(title: SharedString, text: Option<SharedString>, style: &Style) -> Div {
    let title = div().text_body(style).truncate().child(title);
    let text = text.filter(|text| !text.is_empty()).map(|text| div().text_caption(style).child(text));
    div().flex_1().min_w_0().child(title).children(text)
}

/// A row of a [`FormGroup`] for somebody or something in a list: the picture, usually [`FORM_PICTURE`] large, the name and a
/// few words below it. What can be done with it goes in as children, and stands at the end.
pub fn form_item(
    picture: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let style = cx.style();
    let words = title_and_text(title.into(), Some(text.into()), &style);
    div()
        .flex()
        .items_center()
        .w_full()
        .min_h(high(44.))
        .gap(px(12.))
        .px(CARD_EDGE)
        .py(px(6.))
        .child(picture)
        .child(words)
}

type Clicked = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// What stands at an end of a [`FormOption`], and says what a click on it does.
#[derive(Clone, Copy)]
enum Mark {
    /// It leads further.
    Further,
    /// It is the only one in the group, or another one is.
    Chosen(bool),
    /// It is one of those in the group, or not.
    Ticked(bool),
}

/// A row of a [`FormGroup`] that is clicked as a whole. It is one of several to choose from when it says whether it is
/// [`chosen`](Self::chosen) or [`ticked`](Self::ticked), and leads further when it doesn't.
#[derive(IntoElement)]
pub struct FormOption {
    id: ElementId,
    title: SharedString,
    text: Option<SharedString>,
    picture: Option<AnyElement>,
    end: Vec<AnyElement>,
    mark: Mark,
    is_faint: bool,
    is_settled: bool,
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
            mark: Mark::Further,
            is_faint: false,
            is_settled: false,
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
        self.mark = Mark::Chosen(is_chosen);
        self
    }

    /// Any number of those in the group are.
    pub fn ticked(mut self, is_ticked: bool) -> Self {
        self.mark = Mark::Ticked(is_ticked);
        self
    }

    /// One that somebody can't change here, because it follows from something else. What stands at its end says from what.
    pub fn settled(mut self) -> Self {
        self.is_settled = true;
        self
    }

    /// For one that can be picked although something about it isn't ready yet, which its [`text`](Self::text) says.
    pub fn faint(mut self, is_faint: bool) -> Self {
        self.is_faint = is_faint;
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
        let words = title_and_text(self.title.clone(), self.text, &style);
        let (role, front) = match self.mark {
            Mark::Further => (Role::Button, None),
            Mark::Chosen(is_on) => (Role::RadioButton, Some(radio(is_on, &style))),
            Mark::Ticked(is_on) => {
                let mark = check_box(is_on, &style).when(self.is_settled, |it| it.opacity(0.4));
                (Role::CheckBox, Some(mark))
            }
        };
        let further = front.is_none().then(|| Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary));
        let row = div()
            .id(self.id)
            .role(role)
            .aria_label(self.title)
            .map(|this| match self.mark {
                Mark::Further => this,
                Mark::Chosen(is_on) => this.aria_selected(is_on),
                Mark::Ticked(is_on) => this.aria_toggled(if is_on { Toggled::True } else { Toggled::False }),
            })
            .flex()
            .items_center()
            .min_h(high(34.))
            .gap(px(12.))
            .px(px(10.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .when(!self.is_settled, |this| {
                this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed))
            })
            .children(front)
            .children(
                self.picture.map(|picture| div().flex_none().when(self.is_faint, |it| it.opacity(0.5)).child(picture)),
            )
            .child(words.when(self.is_faint, |it| it.opacity(0.6)))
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
