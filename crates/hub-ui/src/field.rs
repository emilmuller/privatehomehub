use gpui_kit::component::input::{Input, InputContentType, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClickEvent, Context, Div, ElementId, Entity, Focusable, FontWeight, Pixels, SharedString, TextRun,
    Window, canvas, div, font, px, relative, transparent_black,
};

use crate::{
    ActiveStyle, Icon, OnGlass, Style, StyledText,
    button::Button,
    focus::field_ring,
    form::{form_block, is_in_group, line_of_form},
    glass::capsule,
    motion::Late,
    page::CARD_EDGE,
    smooth,
    style::Letters,
};

/// A text field with its label, and a hint or an error under it.
#[derive(Clone, IntoElement)]
pub struct Field {
    state: Entity<InputState>,
    label: SharedString,
    hint: Option<SharedString>,
    error: Option<SharedString>,
    icon: Option<Icon>,
    content_type: Option<InputContentType>,
    password: bool,
    disabled: bool,
    bare: bool,
    large: bool,
    in_toolbar: bool,
    on_photo: Option<SharedString>,
}

impl Field {
    pub fn new(state: &Entity<InputState>, label: impl Into<SharedString>) -> Self {
        Self {
            state: state.clone(),
            label: label.into(),
            hint: None,
            error: None,
            icon: None,
            content_type: None,
            password: false,
            disabled: false,
            bare: false,
            large: false,
            in_toolbar: false,
            on_photo: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Whether somebody searches in it, see [`is_searching`].
    pub(crate) fn is_in_use(&self, window: &Window, cx: &App) -> bool {
        is_searching(&self.state, window, cx)
    }

    /// What leads to this field where it has no room.
    pub(crate) fn behind_button(self) -> Button {
        let icon = self.icon.unwrap_or(Icon::Search);
        let begin = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            self.state.update(cx, |state, cx| state.focus(window, cx));
        };
        Button::icon_only("search", icon, self.label).on_click(begin)
    }

    /// Slim and without its label, which only a screen reader still says. For where a placeholder is enough.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// As high as a large button, for one that stands beside it.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// For the search on a [`Toolbar`](crate::Toolbar). It floats there like the tools beside it.
    pub fn in_toolbar(mut self) -> Self {
        self.in_toolbar = true;
        self.bare()
    }

    /// For a page that is dark by day too, because it shows a photo. `placeholder` stands there while it is empty, in place
    /// of that of the state, which has the colour for other pages.
    pub fn on_photo(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.on_photo = Some(placeholder.into());
        self
    }

    /// Shown instead of the hint.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn content_type(mut self, content_type: InputContentType) -> Self {
        self.content_type = Some(content_type);
        self
    }

    /// Adds the button that shows what was typed. The state must be made with `masked(true)`.
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Whether all that is written in `state` can be seen in the row of a form, where `room` keeps how wide the field there is.
fn is_all_seen(state: &InputState, room: Option<Pixels>, letters: Letters, window: &Window, cx: &App) -> bool {
    // Until it has been drawn once.
    const USUAL: Pixels = px(200.);
    let (text, style) = (state.value(), cx.style());
    if text.contains('\n') {
        return false;
    }
    let run = TextRun { len: text.len(), font: font(style.text_font.clone()), ..Default::default() };
    let written = window.text_system().shape_line(text, letters.size, &[run], None).width;
    // The caret needs a little as well.
    written + px(4.) < room.unwrap_or(USUAL)
}

/// Said below a password while somebody types it, because nobody sees that all of it is in capitals.
fn caps_lock(state: &Entity<InputState>, window: &Window, cx: &App) -> Option<Div> {
    let is_on = state.focus_handle(cx).is_focused(window) && window.capslock().on;
    let style = cx.style();
    is_on.then(|| {
        div()
            .flex()
            .gap(px(6.))
            .text_caption(&style)
            .text_color(style.colors.waiting_text)
            .child(Icon::Warning.size(px(14.)).mt(px(1.)))
            .child(div().flex_1().min_w_0().child("Caps Lock is on"))
    })
}

impl Field {
    /// As a row of a form. What is written there stands at its end, or at its beginning if nothing says what it is. More
    /// than there is room for begins at the left too, so that somebody sees how it begins.
    fn in_a_row(self, window: &mut Window, cx: &mut App) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let has_label = !self.bare && !self.label.is_empty();
        let letters = if self.large { style.metrics.subtitle } else { style.metrics.body };
        let room = window.use_keyed_state(("field-room", self.state.entity_id()), cx, |_, _| None::<Pixels>);
        let is_at_end = has_label && is_all_seen(self.state.read(cx), *room.read(cx), letters, window, cx);
        let measure = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            if *room.read(cx) != Some(bounds.size.width) {
                room.update(cx, |room, cx| {
                    *room = Some(bounds.size.width);
                    cx.notify();
                });
            }
        };
        let measure = has_label.then(|| canvas(measure, |_, (), _, _| {}).absolute().inset_0());
        let input = Input::new(&self.state)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label(self.label.clone())
            .readonly(self.disabled)
            .when(self.password, |this| this.mask_toggle())
            .when_some(self.content_type, |this, kind| this.content_type(kind))
            .when(is_at_end, |this| this.text_right())
            .when(self.large, |this| this.font_weight(FontWeight::SEMIBOLD))
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(letters);
        let state = self.state.clone();
        let capitals = self.password.then(|| caps_lock(&self.state, window, cx)).flatten();
        // One with a label says by that what it is for.
        let icon = self.icon.filter(|icon| self.bare || *icon == Icon::Search);
        let words = match (self.error, self.hint) {
            (Some(error), _) => Some(div().text_color(c.critical).child(error)),
            (None, hint) => hint.map(|hint| div().child(hint)),
        };
        let words = words.into_iter().chain(capitals).reduce(|above, below| div().child(above).child(below));
        let words = words.map(|words| form_block().pt(px(0.)).mt(px(-3.)).text_caption(&style).child(words));
        div()
            .w_full()
            .when(self.password, |this| this.on_modifiers_changed(|_, window, _| window.refresh()))
            .child(
                line_of_form(&style)
                    .id(("field", self.state.entity_id()))
                    .when(self.disabled, |this| this.opacity(0.45))
                    .on_click(move |_, window, cx| state.update(cx, |state, cx| state.focus(window, cx)))
                    .children(icon.map(|icon| icon.size(px(16.)).text_color(c.text_secondary)))
                    .children(has_label.then(|| div().flex_none().max_w(relative(0.6)).child(self.label)))
                    .child(div().relative().flex_1().min_w_0().children(measure).child(input)),
            )
            .child(smooth(("field-words", self.state.entity_id())).children(words))
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if is_in_group(window) {
            // An empty row would not say where to click.
            let is_blank = self.state.read(cx).presentation().placeholder().is_empty();
            if is_blank && !self.bare && !self.label.is_empty() {
                self.state.update(cx, |state, cx| state.set_placeholder("Required", window, cx));
            }
            return self.in_a_row(window, cx);
        }
        let mut style = Style::clone(&cx.style());
        if self.on_photo.is_some() {
            style.colors = style.colors.on_photo();
        }
        let placeholder = self.on_photo.filter(|_| self.state.read(cx).value().is_empty());
        let c = &style.colors;
        let focused = self.state.focus_handle(cx).is_focused(window);
        let capitals = self.password.then(|| caps_lock(&self.state, window, cx)).flatten();
        let failed = self.error.is_some();
        let height = match () {
            () if self.in_toolbar => style.metrics.tool_height,
            () if self.bare && !self.large => style.metrics.control_height,
            () => style.metrics.control_height + px(4.),
        };
        // Whoever has found something wants to see everything again.
        let is_search = self.icon == Some(Icon::Search);
        // A place to search is round at both ends, so that it is told from a field of a form.
        let radius = if is_search || self.in_toolbar { height / 2. } else { style.metrics.control_radius };
        if is_search {
            self.state.update(cx, |state, _| state.set_clean_on_escape(true));
        }
        let state = self.state.clone();
        let id = ElementId::from(("field", self.state.entity_id()));
        let line = if failed { c.critical } else { c.accent };
        let on_glass = (is_search || self.in_toolbar) && !style.on_glass;
        let (rest, lit) = match on_glass {
            // The glass is its ground.
            true => ((transparent_black(), transparent_black()), (transparent_black(), line)),
            false => ((c.field, c.field_edge), (c.field_focused, line)),
        };

        let input = Input::new(&self.state)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label(self.label.clone())
            .readonly(self.disabled)
            .cleanable(is_search)
            .when(self.password, |this| this.mask_toggle())
            .when_some(self.content_type, |this, kind| this.content_type(kind))
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(style.metrics.body);

        let glass = on_glass.then(|| capsule(radius));
        let is_lit = focused || failed;
        let (ground, edge) = if is_lit { lit } else { rest };
        let control = div()
            .id(id.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(height)
            .w_full()
            .px(px(if self.in_toolbar { 12. } else { 10. }))
            .rounded(radius)
            .when_some(glass, |this, glass| this.on_glass(glass))
            .border_1()
            .bg(ground)
            .border_color(edge)
            .text_body(&style)
            .on_click(move |_, window, cx| state.update(cx, |state, cx| state.focus(window, cx)))
            .children(self.icon.map(|icon| icon.size(px(16.)).relative().plain().text_color(c.text_secondary)))
            .child(div().relative().flex().items_center().flex_1().min_w_0().h_full().child(input).children(
                placeholder.map(|words| {
                    let words = div().truncate().text_color(c.text_tertiary).child(words);
                    div().absolute().inset_0().flex().items_center().child(words)
                }),
            ))
            .children(is_lit.then(|| field_ring("field-ring", radius, line)));

        let words = match (self.error, self.hint) {
            (Some(error), _) => Some(
                div()
                    .flex()
                    .gap(px(6.))
                    .text_caption(&style)
                    .text_color(c.critical)
                    .child(Icon::Error.size(px(14.)).mt(px(1.)))
                    .child(div().flex_1().min_w_0().child(error)),
            ),
            (None, hint) => hint.map(|hint| div().text_caption(&style).child(hint)),
        };
        let words = words.into_iter().chain(capitals);
        let words = words.reduce(|above, below| div().flex().flex_col().gap(px(3.)).child(above).child(below));

        div()
            .flex()
            .flex_col()
            .w_full()
            .when(self.password, |this| this.on_modifiers_changed(|_, window, _| window.refresh()))
            .gap(px(5.))
            .when(!self.bare && !self.label.is_empty(), |this| this.child(div().text_label(&style).child(self.label)))
            .child(match self.disabled {
                // Usually only while something is saved, which is over before anybody could read that.
                true => div().child(control).late("disabled", |this, t| this.opacity(1. - 0.55 * t)).into_any_element(),
                false => control.into_any_element(),
            })
            .child(smooth(("field-words", self.state.entity_id())).in_gap(px(5.)).children(words))
    }
}

/// Whether somebody searches in this field: they are in it, or have written something. Until then it can be a button
/// where there is little room.
pub fn is_searching(search: &Entity<InputState>, window: &Window, cx: &App) -> bool {
    let search = search.read(cx);
    search.focus_handle(cx).is_focused(window) || !search.value().is_empty()
}

/// Fills a field with words that somebody goes on writing, so they are behind the last one.
pub fn go_on_with(
    words: impl Into<SharedString>,
    field: &mut TextareaState,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) {
    field.set_value(words.into(), window, cx);
    let end = field.value().len();
    field.set_selected_range(end..end, cx);
}

/// A field for more than a line, with its label.
#[derive(IntoElement)]
pub struct LongField {
    state: Entity<TextareaState>,
    label: SharedString,
    /// None if it is as high as what is in it.
    height: Option<Pixels>,
}

impl LongField {
    pub fn new(state: &Entity<TextareaState>, label: impl Into<SharedString>) -> Self {
        Self { state: state.clone(), label: label.into(), height: Some(px(90.)) }
    }

    /// For a text that people write in peace, such as in a dialog of its own.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Begins with one line and gets higher with what is in it, as far as the `auto_grow` of its state lets it.
    pub fn grows(mut self) -> Self {
        self.height = None;
        self
    }
}

impl RenderOnce for LongField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let focused = self.state.focus_handle(cx).is_focused(window);
        let id = ElementId::from(("long-field", self.state.entity_id()));
        let (ground, edge) = if focused { (c.field_focused, c.accent) } else { (c.field, c.field_edge) };
        let radius = style.metrics.control_radius;
        let is_in_group = is_in_group(window);
        let text = Textarea::new(&self.state)
            .appearance(false)
            .map(|this| match self.height {
                Some(height) => this.h(height).px(px(0.)).py(px(0.)),
                None if is_in_group => this.px(px(0.)).py(px(0.)),
                None => this.px(px(10.)).py(px(7.)),
            })
            .letters(style.metrics.body)
            .aria_label(self.label.clone());
        if is_in_group {
            let label = (!self.label.is_empty()).then(|| form_block().pb(px(0.)).child(self.label));
            return div().w_full().text_body(&style).children(label).child(
                // It has some of the room at its sides itself.
                div().px(CARD_EDGE - px(10.)).pb(px(6.)).child(text),
            );
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(5.))
            .when(!self.label.is_empty(), |this| this.child(div().text_label(&style).child(self.label)))
            // The text has room of its own around it.
            .child(
                div()
                    .relative()
                    .rounded(radius)
                    .border_1()
                    .bg(ground)
                    .border_color(edge)
                    .child(text)
                    .children(focused.then(|| field_ring(id, radius, c.accent))),
            )
    }
}
