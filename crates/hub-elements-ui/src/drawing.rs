//! Pictures made of lines and shapes. The hub has made sure that there is nothing else in them.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Hsla, ObjectFit, RenderImage, Rgba, Role, SharedString, Task, Window, div, img, px, relative};
use hub_ui::{ActiveStyle, StyledText, brought};

/// In pixels of the screen, so that it is sharp on fine ones too.
const DETAIL: f32 = 1500.;
/// The highest one is this many times as high as it is wide.
const HIGHEST: f32 = 1.4;

pub struct Drawing {
    svg: String,
    about: SharedString,
    /// The colour of its lines, which are drawn again when it changes.
    ink: Option<Hsla>,
    picture: Option<Result<Arc<RenderImage>, ()>>,
    _task: Task<()>,
}

impl Drawing {
    pub fn new(svg: &str, about: &str) -> Self {
        Self {
            svg: svg.trim().to_owned(),
            about: about.to_owned().into(),
            ink: None,
            picture: None,
            _task: Task::ready(()),
        }
    }

    fn draw(&mut self, ink: Hsla, cx: &mut Context<Self>) {
        self.ink = Some(ink);
        let (svg, renderer) = (inked(&self.svg, ink), cx.svg_renderer());
        let drawn = cx.background_spawn(async move {
            let small = renderer.render_single_frame(svg.as_bytes(), 1.)?;
            let width = small.size(0).width.0.max(1) as f32;
            renderer.render_single_frame(svg.as_bytes(), DETAIL / width).map(brought)
        });
        self._task = cx.spawn(async move |this, cx| {
            let drawn = drawn.await.map_err(|error| tracing::warn!(%error, "a drawing cannot be read"));
            let _ = this.update(cx, |this, cx| {
                if let Some(Ok(before)) = this.picture.replace(drawn) {
                    cx.drop_image(before, None);
                }
                cx.notify();
            });
        });
    }
}

/// Gives it the colour of the text around it, where it has none of its own.
fn inked(svg: &str, ink: Hsla) -> String {
    let Rgba { r, g, b, .. } = ink.into();
    let [r, g, b] = [r, g, b].map(|part| (part * 255.).round() as u8);
    let head = svg.split('>').next().unwrap_or_default();
    let mut more = String::new();
    if !head.contains(" color=") {
        more.push_str(&format!(" color=\"#{r:02x}{g:02x}{b:02x}\""));
    }
    if !head.contains(" fill=") {
        more.push_str(" fill=\"currentColor\"");
    }
    if !head.contains("xmlns=") {
        more.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    format!("<svg{more}{}", &svg[4..])
}

impl Render for Drawing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        if self.ink != Some(style.colors.text) {
            self.draw(style.colors.text, cx);
        }
        let about = self.about.clone();
        match &self.picture {
            Some(Ok(picture)) => {
                let size = picture.size(0);
                let ratio = size.width.0.max(1) as f32 / size.height.0.max(1) as f32;
                let picture = img(picture.clone()).size_full().object_fit(ObjectFit::Contain);
                // A narrow one stands in the middle instead of filling the page.
                let width = (ratio * HIGHEST).min(1.);
                let frame = div().w(relative(width)).aspect_ratio(ratio).child(picture);
                div()
                    .id("drawing")
                    .role(Role::Image)
                    .aria_label(about)
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(frame)
                    .into_any_element()
            }
            Some(Err(())) => div().text_caption(&style).child(about).into_any_element(),
            None => div().w_full().h(px(180.)).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_take_the_colour_of_the_text() {
        let drawn = inked("<svg viewBox=\"0 0 4 4\"><path d=\"M0 0\"/></svg>", gpui_kit::white());
        assert_eq!(
            drawn,
            "<svg color=\"#ffffff\" fill=\"currentColor\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\"><path d=\"M0 0\"/></svg>"
        );
        assert!(!inked("<svg fill=\"none\">", gpui_kit::white()).contains("currentColor"));
    }
}
