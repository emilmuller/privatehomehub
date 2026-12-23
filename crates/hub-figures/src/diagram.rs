use merman::{
    OperationControl, RenderOutput, RenderRequest, Renderer, SvgRequest,
    svg::{SvgEnvironment, SvgPipeline},
    theme::{Appearance, ThemeCompiler, ThemeSelection},
};
use serde_json::json;

use crate::Figure;

/// The colours and letters of the app that shows a diagram. Colours are written such as `#1a1a1a`, without holes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Look {
    pub is_dark: bool,
    /// The first of these that there is.
    pub fonts: Vec<String>,
    pub mono_font: String,
    /// In pixels.
    pub size: u16,
    /// What it lies on. It is not painted.
    pub ground: String,
    pub text: String,
    pub quiet_text: String,
    pub box_fill: String,
    pub group_fill: String,
    /// For what stands out, such as a question that somebody has to answer.
    pub strong_fill: String,
    pub edge: String,
    pub arrow: String,
    pub guide: String,
    /// For things that have to be told apart.
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Series {
    pub line: String,
    pub fill: String,
}

impl Look {
    fn theme(&self) -> Result<ThemeSelection, String> {
        let lines: Vec<&str> = self.series.iter().map(|one| one.line.as_str()).collect();
        let fills: Vec<&str> = self.series.iter().map(|one| one.fill.as_str()).collect();
        let document = json!({
            "schema_version": 2,
            "extends": "studio",
            "typography": {
                "sans": self.fonts.iter().map(String::as_str).chain(["sans-serif"]).collect::<Vec<_>>(),
                "mono": [self.mono_font, "monospace"],
                "body_family": "sans",
                "title_family": "sans",
                "code_family": "sans",
                "base_size_px": self.size,
                "title_weight": 600,
                "label_weight": 400,
            },
            "form": { "radius": 8 },
            "roles": {
                "canvas": self.ground,
                "surface.node": self.box_fill,
                "surface.container": self.group_fill,
                "surface.callout": self.group_fill,
                "surface.emphasis": self.strong_fill,
                "stroke.border": self.edge,
                "stroke.connector": self.arrow,
                "stroke.guide": self.guide,
                "text.primary": self.text,
                "text.muted": self.quiet_text,
                "text.title": self.text,
                "text.callout": self.text,
                "text.on_emphasis": self.text,
            },
            "appearances": { if self.is_dark { "dark" } else { "light" }: { "data": { "ink": lines, "fill": fills } } },
        });
        let appearance = if self.is_dark { Appearance::Dark } else { Appearance::Light };
        let theme = ThemeCompiler::new()
            .compile_json(document.to_string().as_bytes(), Some(appearance))
            .map_err(|error| error.to_string())?;
        Ok(ThemeSelection::compiled(theme))
    }
}

/// Words of a diagram, as an SVG would name how they look.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    pub text: &'a str,
    pub family: &'a str,
    pub size: f32,
    pub weight: &'a str,
    pub style: &'a str,
}

/// Draws a diagram. `width` measures words the way the app will draw them, so that they fit into their boxes.
pub fn diagram(
    source: &str,
    look: &Look,
    width: impl Fn(Words<'_>) -> Option<f32> + Send + Sync + 'static,
) -> Result<Figure, String> {
    let usual = look.fonts.join(", ");
    let environment = SvgEnvironment::deterministic().with_line_width_measurer(move |text, style| {
        let words = Words {
            text,
            family: style.font_family.as_deref().unwrap_or(&usual),
            size: style.font_size as f32,
            weight: style.font_weight.as_deref().unwrap_or("normal"),
            style: style.font_style.as_deref().unwrap_or("normal"),
        };
        width(words).map(f64::from)
    });
    let request = SvgRequest::default()
        .with_environment(environment)
        .with_native_theme(look.theme()?)
        .with_auto_output_profile()
        .with_export_fallback_pipeline(SvgPipeline::resvg_safe());
    let drawn = Renderer::new().render(RenderRequest::svg(source, OperationControl::new(), request));
    match drawn.map_err(|error| error.to_string())? {
        RenderOutput::Svg(Some(svg)) => sized(&clear(svg.svg())),
        _ => Err("This is not a diagram".to_owned()),
    }
}

/// Takes away what is painted behind everything, because the app has a ground of its own, often one of glass.
fn clear(svg: &str) -> String {
    let Some((before, rest)) = svg.split_once("<g class=\"merman-theme-canvas\"") else { return svg.to_owned() };
    match rest.split_once("</g>") {
        Some((_, after)) => format!("{before}{after}"),
        None => svg.to_owned(),
    }
}

/// Writes the size of the drawing in pixels at its top, where it often only says how it wants to be stretched.
fn sized(svg: &str) -> Result<Figure, String> {
    let end = svg.find('>').ok_or("It has no beginning")?;
    let (head, rest) = svg.split_at(end);
    let shape = attribute(head, "viewBox").ok_or("It has no size")?;
    let numbers: Vec<f32> = shape.split([' ', ',']).filter_map(|number| number.parse().ok()).collect();
    let [_, _, width, height] = numbers[..] else {
        return Err("It has no size".to_owned());
    };
    let mut head = head.to_owned();
    for (name, value) in [("width", width), ("height", height)] {
        if let Some(before) = attribute(&head, name) {
            head = head.replacen(&format!(" {name}=\"{before}\""), "", 1);
        }
        head.push_str(&format!(" {name}=\"{value}\""));
    }
    Ok(Figure { svg: head + rest, width, height, baseline: height })
}

fn attribute<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let start = head.find(&format!(" {name}=\""))? + name.len() + 3;
    head[start..].split('"').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        let [dark, light] = ["#202020", "#f0f0f0"].map(str::to_owned);
        Look {
            is_dark: true,
            fonts: vec!["Onest".into()],
            mono_font: "Lilex".into(),
            size: 14,
            ground: dark.clone(),
            text: light.clone(),
            quiet_text: light.clone(),
            box_fill: dark.clone(),
            group_fill: dark.clone(),
            strong_fill: dark.clone(),
            edge: light.clone(),
            arrow: light.clone(),
            guide: light.clone(),
            series: vec![Series { line: light.clone(), fill: dark.clone() }; 8],
        }
    }

    fn draw(source: &str) -> Result<Figure, String> {
        diagram(source, &look(), |words| Some(words.text.chars().count() as f32 * words.size * 0.6))
    }

    #[test]
    fn all_common_kinds_can_be_drawn() {
        for source in [
            "graph LR\n  Home --> School --> Football --> Home",
            "flowchart TD\nA[Start] --> B{Sure?}\nB -->|yes| C((Done))\nsubgraph Later\nC --> D\nend",
            "sequenceDiagram\nBob->>Hub: When?\nHub-->>Bob: At ten\nNote over Hub: Looks it up",
            "gantt\ntitle Kitchen\ndateFormat YYYY-MM-DD\nsection Before\nOrder :a1, 2026-01-05, 10d\nPaint :after a1, 4d",
            "pie title Money\n\"Food\" : 45\n\"House\" : 55",
            "mindmap\n root((Summer))\n  Italy\n   Rome\n  Home",
            "erDiagram\nPERSON ||--o{ EVENT : has",
            "classDiagram\nAnimal <|-- Cat\nAnimal : +name",
            "stateDiagram-v2\n[*] --> Off\nOff --> On : switch",
            "timeline\ntitle The house\n2015 : Bought\n2026 : Hub",
            "journey\ntitle Morning\nsection Up\nWake: 2: Bob\nCoffee: 5: Bob",
            "quadrantChart\nx-axis Easy --> Hard\ny-axis Small --> Large\nRoof: [0.8, 0.9]",
            "xychart-beta\nx-axis [a, b]\nbar [1, 2]",
        ] {
            let figure = draw(source).unwrap_or_else(|error| panic!("{source}: {error}"));
            assert!(figure.width > 20. && figure.height > 20., "{source}");
            assert!(!figure.svg.contains("foreignObject") && !figure.svg.contains("merman-theme-canvas"), "{source}");
        }
    }

    #[test]
    fn half_a_diagram_is_an_error() {
        assert!(draw("flowchart TD\nA[Sta").is_err());
        assert!(draw("Just some words").is_err());
        assert!(draw("").is_err());
    }
}
