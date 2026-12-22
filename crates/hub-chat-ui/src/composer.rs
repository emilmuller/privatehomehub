//! Where people write to the AI.

use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui_kit::base::motion::transition;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    BoxShadow, ClipboardEntry, ClipboardItem, Context, EventEmitter, Focusable, Image, PathPromptOptions, Pixels, Role,
    SharedString, Subscription, Window, div, img, linear_color_stop, linear_gradient, px, white,
};
use hub_client::protocol::ai::Content;
use hub_ui::{ActiveStyle, Button, Icon, glass, glow};

use crate::{look, motion::quick, transcript::WIDTH};

pub struct Composer {
    text: gpui_kit::Entity<TextareaState>,
    pictures: Vec<Arc<Image>>,
    /// The AI is busy, so the button stops it as long as nothing is written.
    pub is_working: bool,
    /// The AI asked something, and what is written here is the answer.
    pub is_answering: bool,
    hint: SharedString,
    _typing: Subscription,
}

pub enum Said {
    Send(Vec<Content>),
    Stop,
}

impl EventEmitter<Said> for Composer {}

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(25.);

/// What the largest models accept. Pictures beyond that would be refused after a long wait.
const LARGEST_PICTURE: usize = 5_000_000;

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true));
        let typing = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::PressEnter { .. } => {}
            _ => cx.notify(),
        });
        Self {
            text,
            pictures: Vec::new(),
            is_working: false,
            is_answering: false,
            hint: SharedString::default(),
            _typing: typing,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    fn is_empty(&self, cx: &Context<Self>) -> bool {
        self.pictures.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        let words = self.text.read(cx).value().trim().to_owned();
        let pictures = std::mem::take(&mut self.pictures).into_iter().map(|picture| Content::Image {
            media_type: picture.format.mime_type().into(),
            data: STANDARD.encode(&picture.bytes),
        });
        let words = (!words.is_empty()).then_some(Content::Text { text: words });
        cx.emit(Said::Send(pictures.chain(words).collect()));
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        cx.notify();
    }

    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut found = false;
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry
                && image.bytes.len() <= LARGEST_PICTURE
            {
                self.pictures.push(Arc::new(image.clone()));
                found = true;
            }
        }
        if found {
            cx.notify();
        }
        found
    }

    fn choose_pictures(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let read = cx.background_executor().spawn(async move {
                let read = paths.into_iter().filter_map(|path| {
                    let kind = path.extension()?.to_str()?.to_lowercase();
                    let kind = if kind == "jpg" { "jpeg".to_owned() } else { kind };
                    let format = gpui_kit::ImageFormat::from_mime_type(&format!("image/{kind}"))?;
                    let bytes = std::fs::read(path).ok().filter(|bytes| bytes.len() <= LARGEST_PICTURE)?;
                    Some(Arc::new(Image::from_bytes(format, bytes)))
                });
                read.collect::<Vec<_>>()
            });
            let pictures = read.await;
            let _ = this.update(cx, |this, cx| {
                this.pictures.extend(pictures);
                cx.notify();
            });
        })
        .detach();
    }

    fn button(&self, is_empty: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let stops = self.is_working && is_empty;
        let is_ready = stops || !is_empty;
        let strength = transition("ready", if is_ready { 1.0_f32 } else { 0. }, quick(), window, cx);
        let square = transition("stops", if stops { 1.0_f32 } else { 0. }, quick(), window, cx);
        let name = if stops { "Stop" } else { "Send" };
        div()
            .id("send")
            .role(Role::Button)
            .aria_label(name)
            .relative()
            .flex_none()
            .size(px(38.))
            .m(px(1.))
            .rounded_full()
            .bg(style.colors.subtle_hover)
            .when(is_ready, |this| {
                this.cursor_pointer().hover(|this| this.opacity(0.9)).active(|this| this.opacity(0.75)).on_click(
                    cx.listener(
                        move |this, _, window, cx| {
                            if stops { cx.emit(Said::Stop) } else { this.send(window, cx) }
                        },
                    ),
                )
            })
            .child(div().absolute().inset_0().rounded_full().opacity(strength).bg(linear_gradient(
                135.,
                linear_color_stop(glow::amber(), -0.1),
                linear_color_stop(glow::rose(), 0.85),
            )))
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().opacity(1. - square).child(
                    Icon::Up.size(px(17.)).text_color(if is_ready { white() } else { style.colors.text_disabled }),
                ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(square)
                    .child(div().size(px(11.)).rounded(px(3.)).bg(white())),
            )
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui_kit::App) -> gpui_kit::FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.is_empty(cx);
        let focused = self.text.focus_handle(cx).is_focused(window);
        let lit = transition("lit", if focused { 1.0_f32 } else { 0. }, quick(), window, cx);
        let hint: SharedString = match (self.is_answering, self.is_working) {
            (true, _) => "Your answer".into(),
            (_, true) => "Add something, or change its course".into(),
            _ => "Ask anything, or say what you want done".into(),
        };
        if self.hint != hint {
            self.hint = hint.clone();
            self.text.update(cx, |text, cx| text.set_placeholder(hint, window, cx));
        }

        let pictures = self.pictures.iter().enumerate().map(|(index, picture)| {
            div()
                .relative()
                .size(px(72.))
                .rounded(px(12.))
                .overflow_hidden()
                .child(img(picture.clone()).size_full().object_fit(gpui_kit::ObjectFit::Cover).rounded(px(12.)))
                .child(
                    div()
                        .id(("remove", index))
                        .role(Role::Button)
                        .aria_label("Remove this picture")
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(gpui_kit::black().opacity(0.6))
                        .text_color(white())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pictures.remove(index);
                            cx.notify();
                        }))
                        .child(Icon::Close.size(px(10.))),
                )
        });
        let pictures: Vec<_> = pictures.collect();
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message to the AI")
            .on_paste(move |item, _, cx| this.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false))
            .px(px(0.))
            .py(px(0.))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style));

        div()
            .id("composer")
            .relative()
            .w_full()
            .max_w(px(WIDTH + 24.))
            .rounded(RADIUS)
            .child(glass(RADIUS))
            .child(
                div().absolute().inset_0().rounded(RADIUS).border_1().border_color(c.glow_border).opacity(lit).shadow(
                    vec![
                        BoxShadow::new(px(0.), px(0.), c.glow.opacity(if style.dark { 0.5 } else { 0.16 }))
                            .blur_radius(px(26.)),
                    ],
                ),
            )
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(5.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .when(!pictures.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(8.)).pt(px(7.)).px(px(7.)).children(pictures))
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .child(
                        div().flex().items_center().h(px(40.)).pl(px(2.)).text_color(c.text_secondary).child(
                            Button::icon_only("attach", Icon::Attach, "Add pictures")
                                .on_click(cx.listener(|this, _, _, cx| this.choose_pictures(cx))),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(text))
                    .child(self.button(is_empty, window, cx)),
            )
    }
}
