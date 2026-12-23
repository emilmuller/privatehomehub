use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::{color::Color, math_style::MathStyle};

use crate::Figure;

/// Keeps strokes and slanted letters from being cut off at the edge.
const ROOM: f64 = 1.;

/// Draws a formula. `is_apart` is for one that has lines of its own, which gets more room than one in a sentence.
/// `size` is that of the text around it, and `ink` its colour, such as `#1a1a1a`.
pub fn formula(source: &str, is_apart: bool, size: f32, ink: &str) -> Result<Figure, String> {
    let nodes = ratex_parser::parser::parse(source).map_err(|error| error.to_string())?;
    let style = if is_apart { MathStyle::Display } else { MathStyle::Text };
    let color = Color::from_hex(ink).unwrap_or(Color::BLACK);
    let laid = layout(&nodes, &LayoutOptions { style, color, ..LayoutOptions::default() });
    validate_layout(&laid).map_err(|error| error.to_string())?;
    let list = to_display_list(&laid);
    // The letters of formulas look smaller than those of the apps.
    let em = f64::from(size) * 1.12;
    let options = SvgOptions { font_size: em, padding: ROOM, embed_glyphs: true, ..SvgOptions::default() };
    let pixels = |ems: f64| (ems * em + 2. * ROOM) as f32;
    Ok(Figure {
        svg: render_to_svg(&list, &options),
        width: pixels(list.width),
        height: pixels(list.height + list.depth),
        baseline: (list.height * em + ROOM) as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_stand_on_the_line_of_the_text() {
        let flat = formula("x", false, 15., "#000000").unwrap();
        let deep = formula(r"\frac{a}{b}", false, 15., "#000000").unwrap();
        assert!(flat.height - flat.baseline < 2., "{flat:?}");
        assert!(deep.height - deep.baseline > 4.);
        assert!(deep.svg.contains("<path") && !deep.svg.contains("<text"), "it carries its own letters");
        assert!(formula(r"\frac{a}{b}", true, 15., "#000000").unwrap().height > deep.height);
    }

    #[test]
    fn what_people_and_ais_write_is_understood() {
        for source in [
            r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
            r"\begin{aligned} a &= b + c \\ &= d \end{aligned}",
            r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
            r"f(x) = \begin{cases} 1 & \text{if } x > 0 \\ 0 & \text{otherwise} \end{cases}",
            r"\ce{2H2 + O2 -> 2H2O}",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"1\,250 \text{ kr} \times 12 = 15\,000 \text{ kr}",
        ] {
            formula(source, true, 15., "#ffffff").unwrap_or_else(|error| panic!("{source}: {error}"));
        }
        assert!(formula(r"\frac{a}{", true, 15., "#000000").is_err());
    }
}
