//! Diagrams and formulas in a text. Any text can have them, whoever wrote it: see [`with_figures`].

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, OnceLock},
    time::Duration,
};

use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    TextView, TextViewState,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Global, Hsla, ObjectFit, Pixels, RenderImage, Rgba, SharedString, SvgTextFont,
    Task, Window, base, canvas, div, img, px,
};
use hub_app::{Awaited, For, awaited, on_awaited};
use hub_client::protocol::screens::Color;
use hub_extras::{APART, Extra};
pub use hub_figures::ready;
use hub_figures::{DRAWER, Figure, Look, Series, Words, drawn_by, formula, is_formula};
use hub_ui::{ActiveStyle, Button, Icon, Reachable as _, Style, StyledText};
use markdown::mdast;

use crate::{
    larger::{self, Larger},
    links::{open_link, safe, safe_links},
    look,
    paint::paint,
};

/// No diagram is higher than this in the middle of a text. It can be opened to see more.
const HIGHEST: f32 = 560.;
/// As wide as texts usually are, until it is known.
const USUAL: f32 = 660.;
/// How long to wait for the rest of a diagram that is being written.
const PATIENCE: Duration = Duration::from_secs(3);

/// Draws the diagrams and formulas in this text, and leaves only [`safe_links`]. The text itself should have gone through
/// [`ready`].
pub fn with_figures(text: TextView) -> TextView {
    safe_links(text).markdown_extensions(figures())
}

/// The same on a ground in the color of the app, where `ink` is the color of words. Links, code and lines go with that,
/// because their usual colors would be lost there.
pub(crate) fn on_color(text: &Entity<TextViewState>, ink: Hsla, style: &Style) -> base::TextView {
    base::TextView::new(text)
        .link(safe)
        .on_link_click(|address, event, _, cx| open_link(address, event, cx))
        .markdown_extensions(figures())
        .style(look::on_color(style, ink))
}

fn figures() -> MarkdownExtensions {
    static ALL: OnceLock<MarkdownExtensions> = OnceLock::new();
    ALL.get_or_init(|| MarkdownExtensions::default().plugin(Formulas).plugin(Apart).plugin(Diagrams)).clone()
}

/// Formulas in the middle of a sentence.
struct Formulas;

impl MarkdownPlugin for Formulas {
    fn name(&self) -> &str {
        "formula"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::InlineMath(math) = node else { return None };
        let after = cx.source().get(math.position.as_ref()?.end.offset..).unwrap_or_default();
        let source = SharedString::from(math.value.clone());
        is_formula(&source, after).then(|| MarkdownNode::new("formula", source.clone()).accessibility_label(source))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        SharedString::from(node.as_text().to_owned())
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        around: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let source = node.data::<SharedString>()?;
        let shown = written(source, false, around.font_size(), around.text_style().color, window, cx)?;
        let Figure { width, height, baseline, .. } = *shown.figure;
        Some(InlineElement::new(img(shown.picture).w(px(width)).h(px(height))).with_baseline(px(baseline)))
    }
}

/// Formulas on lines of their own.
struct Apart;

impl MarkdownPlugin for Apart {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "formula-apart"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Math(math) = node else { return None };
        let source = SharedString::from(math.value.trim().to_owned());
        let whole = cx.node_source(node).unwrap_or_default().to_owned();
        Some(MarkdownNode::new(self.name().to_owned(), source.clone()).text(source).markdown(whole))
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let source = node.data::<SharedString>().cloned().unwrap_or_default();
        let style = cx.style();
        if source.is_empty() {
            return div().into_any_element();
        }
        let size = style.metrics.reading.size + px(2.);
        let Some(shown) = written(&source, true, size, style.colors.text, window, cx) else {
            return plain(&source, &style).into_any_element();
        };
        let at = node.source_range().map_or(0, |range| range.start);
        let larger = Larger { title: "Formula", source, figure: shown.figure.clone(), ground: ground(&style) };
        framed(("formula", at).into(), larger, Some(shown.picture), &style).py(px(6.)).into_any_element()
    }
}

struct Diagrams;

/// What stands in the text about a diagram.
struct Written {
    source: SharedString,
    /// Not while it is still being written.
    is_whole: bool,
}

impl MarkdownPlugin for Diagrams {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "diagram"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Code(code) = node else { return None };
        if !code.lang.as_ref()?.eq_ignore_ascii_case("mermaid") {
            return None;
        }
        let whole = cx.node_source(node).unwrap_or_default();
        let is_whole = whole.lines().count() > 1
            && whole.lines().last().is_some_and(|last| last.trim().len() >= 3)
            && whole.trim_end().ends_with(['`', '~']);
        let source = SharedString::from(code.value.clone());
        Some(
            MarkdownNode::new("diagram", Written { source: source.clone(), is_whole })
                .text(source)
                .markdown(whole.to_owned())
                .accessibility_label("Diagram"),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(written) = node.data::<Written>() else { return div().into_any_element() };
        let at = node.source_range().map_or(0, |range| range.start);
        let state = window.use_keyed_state(("diagram", at), cx, |_, cx| {
            on_awaited(cx);
            Diagram::default()
        });
        let look = look(&cx.style());
        let scale = window.scale_factor();
        state.update(cx, |this, cx| this.tell(written, look, scale, cx));
        let drawn = state.read(cx).draw(at, awaited(For::Diagrams, cx), &cx.style());
        let measure = canvas(
            move |bounds, window, cx| {
                window.defer(cx, move |_, cx| {
                    state.update(cx, |this, cx| this.fit(bounds.size.width, cx));
                });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        div().relative().w_full().child(measure).child(drawn).into_any_element()
    }
}

#[derive(Clone)]
struct Shown {
    figure: Arc<Figure>,
    picture: Arc<RenderImage>,
    /// Pixels of the screen for each of the figure.
    scale: f32,
}

/// A diagram in a text. It is drawn beside everything else, and again while it is being written.
#[derive(Default)]
struct Diagram {
    source: SharedString,
    is_whole: bool,
    look: Option<Look>,
    scale: f32,
    width: Option<Pixels>,
    shown: Option<Shown>,
    /// It is as good as it gets, and there is nothing to see.
    is_lost: bool,
    is_busy: bool,
    is_old: bool,
    _task: Option<Task<()>>,
}

impl Diagram {
    fn tell(&mut self, written: &Written, look: Look, scale: f32, cx: &mut Context<Self>) {
        let is_same = self.source == written.source
            && self.is_whole == written.is_whole
            && self.look.as_ref() == Some(&look)
            && self.scale == scale;
        if is_same {
            return;
        }
        self.source = written.source.clone();
        self.is_whole = written.is_whole;
        self.look = Some(look);
        self.scale = scale;
        self.is_lost = false;
        self.make(cx);
    }

    fn fit(&mut self, width: Pixels, cx: &mut Context<Self>) {
        // Not before it has a place.
        if width > px(1.) && self.width != Some(width) {
            self.width = Some(width);
            if let Some(shown) = &self.shown
                && (self.detail(&shown.figure) / shown.scale - 1.).abs() > 0.02
            {
                self.make(cx);
            }
        }
    }

    fn detail(&self, figure: &Figure) -> f32 {
        let room = f32::from(self.width.unwrap_or(px(USUAL)));
        (room / figure.width).min(HIGHEST / figure.height).min(1.) * self.scale
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.look.clone() else { return };
        let key = (self.source.clone(), look.clone());
        if let Some(known) = cx.default_global::<Known>().diagrams.get(&key).cloned() {
            let is_sharp = (self.detail(&known.figure) / known.scale - 1.).abs() <= 0.02;
            self.shown = Some(known);
            if is_sharp {
                return;
            }
        }
        if self.is_busy {
            self.is_old = true;
            return;
        }
        self.is_busy = true;
        self.is_old = false;
        let known = self.shown.as_ref().map(|shown| shown.figure.clone());
        let known = known.filter(|_| cx.global::<Known>().diagrams.contains_key(&key));
        let (renderer, letters) = (cx.svg_renderer(), cx.svg_renderer());
        let source = self.source.clone();
        let drawn = cx.background_spawn(async move {
            match known {
                Some(figure) => Ok(figure),
                None => {
                    let width = move |words: Words<'_>| {
                        let face = SvgTextFont {
                            family: &words.family,
                            size: words.size,
                            weight: &words.weight,
                            style: &words.style,
                        };
                        letters.measure_text_width(&words.text, &face).ok()
                    };
                    let figure = if APART {
                        let program = Extra::DIAGRAMS.get_sometime().await.program(DRAWER);
                        program.map_err(|error| error.to_string()).and_then(|it| drawn_by(&it, &source, &look, width))
                    } else {
                        hub_diagrams::diagram(&source, &look, width)
                    };
                    figure.map(Arc::new)
                }
            }
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let drawn = match drawn.await {
                Ok(figure) => {
                    let Ok(scale) = this.read_with(cx, |this, _| this.detail(&figure)) else { return };
                    let picture = cx.background_spawn(pictured(renderer, figure.clone(), scale)).await;
                    picture.map(|picture| Shown { figure, picture, scale })
                }
                Err(error) => Err(error),
            };
            let Ok(waits) = this.update(cx, |this, cx| {
                this.is_busy = false;
                match drawn {
                    Ok(shown) => {
                        remember(&mut cx.default_global::<Known>().diagrams, key, shown.clone(), 40);
                        this.shown = Some(shown);
                    }
                    Err(error) if this.is_whole && !this.is_old => {
                        tracing::debug!(error, "a diagram cannot be drawn");
                        this.is_lost = true;
                        this.shown = None;
                    }
                    // The rest of it is on its way.
                    Err(_) => {}
                }
                cx.notify();
                if this.is_old {
                    this.make(cx);
                    return false;
                }
                !this.is_whole
            }) else {
                return;
            };
            if waits {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |this, cx| {
                    this.is_lost = this.shown.is_none();
                    cx.notify();
                });
            }
        }));
    }

    fn draw(&self, at: usize, awaited: Option<Awaited>, style: &Style) -> AnyElement {
        match &self.shown {
            Some(Shown { figure, picture, .. }) => {
                let larger = Larger {
                    title: "Diagram",
                    source: self.source.clone(),
                    figure: figure.clone(),
                    ground: ground(style),
                };
                framed(("diagram-frame", at).into(), larger, Some(picture.clone()), style).py(px(8.)).into_any_element()
            }
            None if self.is_lost => plain(&self.source, style).into_any_element(),
            // It can still be read.
            None if awaited.as_ref().is_some_and(|awaited| awaited.failed) => {
                let words = awaited.map(|awaited| div().text_caption(style).child(awaited.words));
                let source = plain(&self.source, style);
                div().w_full().flex().flex_col().gap(px(6.)).child(source).children(words).into_any_element()
            }
            None => div()
                .w_full()
                .h(px(120.))
                .rounded(px(14.))
                .border_1()
                .border_color(style.colors.control_border)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_caption(style)
                        .text_color(style.colors.text_tertiary)
                        .child(awaited.map_or("Drawing a diagram…".into(), |awaited| awaited.words)),
                )
                .into_any_element(),
        }
    }
}

/// A figure in the middle of the text. A press opens it, and what else it can do shows when somebody points at it.
fn framed(id: gpui_kit::ElementId, larger: Larger, picture: Option<Arc<RenderImage>>, style: &Style) -> gpui_kit::Div {
    let Figure { width, height, .. } = *larger.figure;
    let ratio = width / height.max(1.);
    let widest = width.min(HIGHEST * ratio);
    let group = SharedString::from(format!("{id:?}"));
    let open = larger.clone();
    let tools = div()
        .absolute()
        .top(px(4.))
        .right_0()
        .opacity(0.)
        .group_hover(group.clone(), |this| this.opacity(1.))
        .flex()
        .p(px(2.))
        .rounded(px(8.))
        .bg(style.colors.flyout)
        .border_1()
        .border_color(style.colors.flyout_border)
        // A press between the buttons should not open it.
        .occlude()
        .children(larger::copies(&larger))
        .child(Button::icon_only("larger", Icon::Named("fullscreen"), "View larger").on_click({
            let larger = larger.clone();
            move |_, window, cx| larger.clone().open(window, cx)
        }));
    let frame = div()
        .id("figure")
        .hover(|this| this.opacity(0.92))
        .w_full()
        .max_w(px(widest))
        .aspect_ratio(ratio)
        .children(picture.map(|picture| img(picture).size_full().object_fit(ObjectFit::Contain)))
        .announced("View larger")
        .on_click(move |_, window, cx| open.clone().open(window, cx));
    div()
        .w_full()
        .child(div().id(id).group(group).relative().w_full().flex().justify_center().child(frame).child(tools))
}

/// The source of something that cannot be drawn.
fn plain(source: &SharedString, style: &Style) -> impl IntoElement {
    div()
        .w_full()
        .px(px(16.))
        .py(px(12.))
        .rounded(px(14.))
        .border_1()
        .border_color(style.colors.control_border)
        .bg(style.colors.field)
        .text_code(style)
        .child(source.clone())
}

type FormulaKey = (SharedString, bool, [u32; 6]);

/// What was drawn lately, so that it is there at once when somebody scrolls back.
#[derive(Default)]
struct Known {
    diagrams: HashMap<(SharedString, Look), Shown>,
    formulas: HashMap<FormulaKey, Option<Shown>>,
}

impl Global for Known {}

fn remember<K: Eq + Hash, V>(all: &mut HashMap<K, V>, key: K, value: V, most: usize) {
    if all.len() >= most {
        all.clear();
    }
    all.insert(key, value);
}

/// A formula in pixels. These are small, so nobody has to wait.
fn written(
    source: &SharedString,
    is_apart: bool,
    size: Pixels,
    ink: Hsla,
    window: &Window,
    cx: &mut App,
) -> Option<Shown> {
    let (scale, size) = (window.scale_factor(), f32::from(size));
    let key = (
        source.clone(),
        is_apart,
        [scale.to_bits(), size.to_bits(), ink.h.to_bits(), ink.s.to_bits(), ink.l.to_bits(), ink.a.to_bits()],
    );
    if let Some(known) = cx.default_global::<Known>().formulas.get(&key) {
        return known.clone();
    }
    let ground = ground(&cx.style());
    let drawn = formula(source, is_apart, size, &hex(over(ink, ground))).and_then(|figure| {
        let picture = raster(&cx.svg_renderer(), &figure, scale)?;
        Ok(Shown { figure: Arc::new(figure), picture, scale })
    });
    let drawn = drawn.map_err(|error| tracing::debug!(error, "a formula cannot be drawn")).ok();
    remember(&mut cx.default_global::<Known>().formulas, key, drawn.clone(), 400);
    drawn
}

async fn pictured(
    renderer: gpui_kit::SvgRenderer,
    figure: Arc<Figure>,
    scale: f32,
) -> Result<Arc<RenderImage>, String> {
    raster(&renderer, &figure, scale)
}

/// The figure in pixels of the screen.
pub(crate) fn raster(
    renderer: &gpui_kit::SvgRenderer,
    figure: &Figure,
    scale: f32,
) -> Result<Arc<RenderImage>, String> {
    // It makes twice as many as it is asked for.
    let picture = renderer.render_single_frame(figure.svg.as_bytes(), scale / 2.);
    picture.map(hub_ui::brought).map_err(|error| error.to_string())
}

/// What texts lie on, without the glass.
fn ground(style: &Style) -> Hsla {
    over(style.colors.pane, style.colors.window)
}

/// Drawings find a font by the name of its family only, and not by that of one of its sizes.
fn fonts(style: &Style) -> Vec<String> {
    let name = style.text_font.to_string();
    let families: &[&str] = match name.as_str() {
        name if name.starts_with("Segoe") => &["Segoe UI Variable", "Segoe UI"],
        name if name.starts_with("SF") || name.starts_with('.') => &["SF Pro", "Helvetica Neue"],
        _ => &["Inter"],
    };
    let others = families.iter().map(|&family| family.to_owned()).filter(|family| *family != name);
    std::iter::once(name.clone()).chain(others).collect()
}

/// What this looks like in front of something solid.
fn over(front: Hsla, back: Hsla) -> Hsla {
    let (front, back) = (Rgba::from(front), Rgba::from(back));
    let mix = |front_part: f32, back_part: f32| front_part * front.a + back_part * (1. - front.a);
    Rgba { r: mix(front.r, back.r), g: mix(front.g, back.g), b: mix(front.b, back.b), a: 1. }.into()
}

pub(crate) fn hex(color: Hsla) -> String {
    let Rgba { r, g, b, .. } = color.into();
    let [r, g, b] = [r, g, b].map(|part| (part * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn look(style: &Style) -> Look {
    let c = &style.colors;
    let ground = ground(style);
    let solid = |color: Hsla| hex(over(color, ground));
    let breath = |color: Hsla, much: f32| hex(over(color.opacity(much), ground));
    let series =
        [Color::Blue, Color::Orange, Color::Teal, Color::Yellow, Color::Pink, Color::Green, Color::Purple, Color::Red];
    Look {
        is_dark: style.dark,
        fonts: fonts(style),
        mono_font: style.mono_font.to_string(),
        size: 14,
        ground: hex(ground),
        text: solid(c.text),
        quiet_text: solid(c.text_secondary),
        box_fill: breath(c.text, if style.dark { 0.07 } else { 0.035 }),
        group_fill: breath(c.text, if style.dark { 0.035 } else { 0.02 }),
        strong_fill: breath(c.accent, if style.dark { 0.3 } else { 0.14 }),
        edge: breath(c.text, 0.2),
        arrow: breath(c.text, 0.55),
        guide: breath(c.text, 0.13),
        series: series
            .map(|color| {
                let color = paint(color, style);
                Series { line: hex(color), fill: breath(color, if style.dark { 0.42 } else { 0.24 }) }
            })
            .to_vec(),
    }
}
