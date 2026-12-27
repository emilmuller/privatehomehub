//! Formatting while somebody writes: the words look like it at once, and buttons and keys do what others type.

use std::ops::Range;

use gpui_kit::component::input::{InputState, TextDecoration};
use gpui_kit::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle};
use hub_format::{Edit, Format, Look, go_on, link, link_at, looks};
use hub_ui::{Asked, Field, FormGroup, close_dialog, dialog_buttons, open_dialog};

use super::*;
use crate::keys::{MakeBold, MakeBullets, MakeItalic, MakeLink, MakeNumbers, MakeQuote, MakeStruck, WRITING};

/// What the bar offers, with the keys that do the same.
const BAR: [(Format, Icon, &str); 6] = [
    (Format::Bold, Icon::Named("bold"), "Bold (Ctrl+B)"),
    (Format::Italic, Icon::Named("italic"), "Italic (Ctrl+I)"),
    (Format::Struck, Icon::Named("strikethrough"), "Strikethrough (Ctrl+Shift+X)"),
    (Format::Bullets, Icon::Named("list"), "Bulleted list (Ctrl+Shift+8)"),
    (Format::Numbers, Icon::Named("list-numbered"), "Numbered list (Ctrl+Shift+7)"),
    (Format::Quote, Icon::Named("quote"), "Quote (Ctrl+Shift+9)"),
];

impl Composer {
    /// Makes the words look like what their signs say.
    pub(super) fn draw_formats(&self, cx: &mut Context<Self>) {
        let c = cx.style().colors.clone();
        let text = self.text.read(cx).value();
        let shown = |look: Look| HighlightStyle {
            color: match look {
                Look { sign: true, block: false, .. } => Some(c.on_pane(c.text_disabled)),
                Look { link: true, .. } | Look { block: true, .. } => Some(c.accent_text),
                Look { quote: true, .. } => Some(c.on_pane(c.text_secondary)),
                _ => None,
            },
            font_weight: look.bold.then_some(FontWeight::BOLD),
            font_style: look.italic.then_some(FontStyle::Italic),
            strikethrough: (look.struck && !look.sign)
                .then(|| StrikethroughStyle { thickness: px(1.), color: Some(c.text_secondary) }),
            underline: (look.link && !look.sign).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(c.accent_text),
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        let all = looks(&text).into_iter().map(|piece| TextDecoration::new(piece.range, shown(piece.look))).collect();
        self.text.update(cx, |state, cx| state.set_decorations(all, cx));
    }

    /// Whether another button of the bar is on now.
    pub(super) fn look_at_selection(&mut self, cx: &mut Context<Self>) {
        let state = self.text.read(cx);
        let (text, selected) = (state.value(), state.selected_range());
        let on = BAR.map(|(format, ..)| self.shows_formats && format.is_on(&text, &selected));
        if on != self.formats_on {
            self.formats_on = on;
            cx.notify();
        }
    }

    fn put_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |state, cx| {
            state.set_selected_range(edit.range, cx);
            state.replace(edit.text, window, cx);
            state.set_selected_range(edit.selected, cx);
            state.focus(window, cx);
        });
    }

    pub(super) fn format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.text.read(cx);
        let edit = format.apply(&state.value(), state.selected_range());
        self.put_edit(edit, window, cx);
        self.look_at_selection(cx);
    }

    /// Somebody began a new line, which may be the next one of a list.
    pub(super) fn go_on_with_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.text.read(cx);
        if let Some(edit) = go_on(&state.value(), state.selected_range().start) {
            self.put_edit(edit, window, cx);
        }
    }

    fn ask_for_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.text.read(cx);
        let (text, selected) = (state.value(), state.selected_range());
        let known = link_at(&text, selected.start).filter(|link| selected.end <= link.range.end);
        let (range, words, address) = match known {
            Some(link) => {
                let words = if link.words == link.address { String::new() } else { link.words };
                (link.range, words, link.address)
            }
            None => (selected.clone(), text[selected].to_owned(), String::new()),
        };
        LinkForm::open(cx.entity(), range, words, address, window, cx);
    }

    pub(super) fn format_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_formats {
            return None;
        }
        let buttons = BAR.iter().zip(self.formats_on).enumerate().map(|(index, ((format, icon, name), on))| {
            let format = *format;
            Button::icon_only(("format", index), *icon, shortcut(name))
                .selected(on)
                .on_click(cx.listener(move |this, _, window, cx| this.format(format, window, cx)))
        });
        let buttons: Vec<_> = buttons.collect();
        let link = Button::icon_only("format-link", Icon::Named("link"), shortcut("Link (Ctrl+K)"))
            .on_click(cx.listener(|this, _, window, cx| this.ask_for_link(window, cx)));
        Some(div().flex().items_center().gap(px(2.)).children(buttons).child(link).into_any_element())
    }

    /// The keys that work while somebody writes the text.
    pub(super) fn with_format_keys(&self, text: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        // The words begin exactly below those of the subject.
        div()
            .ml(px(-10.))
            .key_context(WRITING)
            .on_action(cx.listener(|this, _: &MakeBold, window, cx| this.format(Format::Bold, window, cx)))
            .on_action(cx.listener(|this, _: &MakeItalic, window, cx| this.format(Format::Italic, window, cx)))
            .on_action(cx.listener(|this, _: &MakeStruck, window, cx| this.format(Format::Struck, window, cx)))
            .on_action(cx.listener(|this, _: &MakeBullets, window, cx| this.format(Format::Bullets, window, cx)))
            .on_action(cx.listener(|this, _: &MakeNumbers, window, cx| this.format(Format::Numbers, window, cx)))
            .on_action(cx.listener(|this, _: &MakeQuote, window, cx| this.format(Format::Quote, window, cx)))
            .on_action(cx.listener(|this, _: &MakeLink, window, cx| this.ask_for_link(window, cx)))
            .child(text)
            .into_any_element()
    }
}

struct LinkForm {
    composer: Entity<Composer>,
    /// What it takes the place of.
    range: Range<usize>,
    words: Entity<InputState>,
    address: Entity<InputState>,
}

impl LinkForm {
    fn open(
        composer: Entity<Composer>,
        range: Range<usize>,
        words: String,
        address: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = if address.is_empty() { "Add link" } else { "Edit link" };
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| {
                let mut field = |example: &'static str, value: String| {
                    let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
                    state.update(cx, |state, cx| state.set_value(value, window, cx));
                    cx.subscribe_in(&state, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                        InputEvent::PressEnter { .. } => this.put(window, cx),
                        _ => cx.notify(),
                    })
                    .detach();
                    state
                };
                let address = field("Paste or type a link", address);
                let words = field("Optional", words);
                Self { composer, range, words, address }
            });
            let focus = form.read(cx).address.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog(title, px(440.), make, window, cx);
    }

    fn put(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (words, address) = (self.words.read(cx).value(), self.address.read(cx).value());
        if address.trim().is_empty() {
            return;
        }
        let edit = link(self.range.clone(), &words, &address);
        close_dialog(window, cx);
        self.composer.update(cx, |composer, cx| composer.put_edit(edit, window, cx));
    }
}

impl Render for LinkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_ready = !self.address.read(cx).value().trim().is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.address, "Link"))
                    .child(Field::new(&self.words, "Text to show")),
            )
            .child(dialog_buttons(
                Button::new("put-link", "Save")
                    .primary()
                    .needs((!is_ready).then_some("Enter a link"))
                    .on_click(cx.listener(|this, _, window, cx| this.put(window, cx))),
                Button::cancel("no-link").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
