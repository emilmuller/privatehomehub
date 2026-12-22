//! Drawings of folders and of files that have no picture.

use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, Hsla, black, div, hsla, linear_color_stop, linear_gradient, px, white};

use crate::motion::mix;

/// How large all drawings are.
const WIDTH: f32 = 96.;
const HEIGHT: f32 = 76.;

/// A folder in the light of a lamp. `open` from 0 to 1 lets its papers look out.
pub fn folder(papers: u64, open: f32) -> Div {
    let light = |lightness: f32| hsla(36. / 360., 0.92, lightness, 1.);
    let paper = |left: f32, up: f32, shade: f32| {
        div()
            .absolute()
            .left(px(left))
            .top(px(14. - up * (0.35 + 0.65 * open)))
            .w(px(66.))
            .h(px(50.))
            .rounded(px(5.))
            .bg(hsla(0.1, 0.25, shade, 1.))
            .shadow_xs()
    };
    div()
        .relative()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        // The back with its tab.
        .child(div().absolute().left_0().top_0().w(px(40.)).h(px(20.)).rounded(px(8.)).bg(light(0.5)))
        .child(div().absolute().left_0().top(px(8.)).w_full().h(px(HEIGHT - 8.)).rounded(px(10.)).bg(light(0.5)))
        .when(papers > 1, |this| this.child(paper(20., 10., 0.86)))
        .when(papers > 0, |this| this.child(paper(11., 5., 0.97)))
        // The front leans towards whoever looks at it.
        .child(
            div()
                .absolute()
                .left(px(mix(0., -2.5, open)))
                .right(px(mix(0., -2.5, open)))
                .bottom_0()
                .h(px(mix(54., 47., open)))
                .rounded(px(10.))
                .bg(linear_gradient(180., linear_color_stop(light(0.76), 0.), linear_color_stop(light(0.61), 1.)))
                .border_t_1()
                .border_color(light(0.86))
                .shadow_sm(),
        )
}

/// A sheet of paper that says what kind of file it is.
pub fn paper(name: &str, lift: f32) -> Div {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let known = (1..=5).contains(&ending.chars().count());
    let (ending, color) = if known { (ending.to_uppercase(), color(ending)) } else { (String::new(), color("")) };
    let line = |share: f32| div().h(px(3.)).w(px(38. * share)).rounded_full().bg(Hsla { a: 0.1, ..black() });
    div().relative().w(px(WIDTH)).h(px(HEIGHT)).child(
        div()
            .absolute()
            .left(px(18.))
            .top(px(-2. - 3. * lift))
            .w(px(60.))
            .h(px(78.))
            .rounded(px(8.))
            .bg(linear_gradient(180., linear_color_stop(white(), 0.), linear_color_stop(hsla(0.6, 0.2, 0.91, 1.), 1.)))
            .shadow_md()
            .child(
                div()
                    .absolute()
                    .left(px(11.))
                    .top(px(13.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children([1., 0.8, 0.94, 0.55].map(line)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(-7.))
                    .bottom(px(10.))
                    .h(px(20.))
                    .min_w(px(34.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(color)
                    .shadow_sm()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(white())
                    .child(ending),
            ),
    )
}

fn color(ending: &str) -> Hsla {
    let (hue, saturation, lightness) = match ending.to_lowercase().as_str() {
        "pdf" => (4., 0.7, 0.54),
        "doc" | "docx" | "odt" | "rtf" | "pages" => (217., 0.72, 0.54),
        "txt" | "md" => (200., 0.35, 0.46),
        "xls" | "xlsx" | "ods" | "csv" | "numbers" => (150., 0.6, 0.36),
        "ppt" | "pptx" | "odp" | "key" => (20., 0.8, 0.52),
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" => (322., 0.6, 0.52),
        "zip" | "7z" | "rar" | "gz" | "tar" | "zst" => (42., 0.65, 0.42),
        "ics" | "gpx" | "vcf" | "kml" => (175., 0.6, 0.35),
        "html" | "css" | "js" | "ts" | "rs" | "py" | "json" | "xml" | "toml" | "yaml" => (258., 0.5, 0.56),
        _ => (225., 0.15, 0.48),
    };
    hsla(hue / 360., saturation, lightness, 1.)
}
