use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError},
};

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    BULLET_FONT, DocumentConfig, FontContext, LocalName, NodeData, NodeId, QualName, UserAgentStylesheet, ns,
};
use blitz_html::HtmlDocument;
use blitz_traits::{
    net::{NetHandler, NetProvider, Request},
    shell::{ColorScheme, Viewport},
};
use bytes::Bytes;
use kurbo::Rect;
use peniko::Blob;

use crate::{Link, Look, Over, PIECE, Paper, Piece, Said, dark::Dark};

/// Nobody writes an email with more than this in it.
const MOST_NODES: usize = 60_000;
/// Nor with as much inside each other. A browser has less room for that, and nobody can ask it for more.
const DEEPEST: usize = if cfg!(target_family = "wasm") { 200 } else { 600 };
/// How high the window is that a page believes to be in, in points.
const WINDOW: f32 = 800.;
/// The highest page, in points.
const HIGHEST: f32 = 60_000.;
/// The most that a page may be made smaller to fit.
const SMALLEST: f32 = 0.4;
/// How much more than what somebody sees is drawn, in points, so that it is there before they scroll to it.
const AHEAD: f32 = 700.;

/// How much of words that are cut short has to be there, in sizes of their letters.
const SHORTEST: f64 = 2.;

/// How far away a piece has to be to go, in pieces.
const FAR: u32 = 6;

/// What a page looks like if it does not say so.
const PLAIN: &str = "
    body { margin: 20px; font-family: 'SF Pro Text', '.AppleSystemUIFont', Inter, sans-serif; font-size: 16px; line-height: 1.5; }
    img { max-width: 100%; }
    td, th { font-size: inherit; line-height: inherit; }
    /* The engine leaves out the room around words within a line, and most buttons in mails are such words. */
    a[style*='padding'], span[style*='padding'] { display: inline-block; }
    [data-clear] body { margin: 0; }
    [data-folded] [data-earlier] { display: none !important; }
";

/// The most that the text of a page is made larger, to be as large as other text.
const LARGEST: f32 = 1.75;

static ADDED: OnceLock<&[&[u8]]> = OnceLock::new();

/// Adds fonts that are not installed on the computer. It counts for all pages if it is called before the first one opens.
pub fn add_fonts(fonts: &'static [&'static [u8]]) {
    let _ = ADDED.set(fonts);
}

/// All fonts that a page can use. Looking for those of the computer takes a while, so every page gets a copy of these.
static FONTS: LazyLock<Mutex<FontContext>> =
    LazyLock::new(|| Mutex::new(with_fonts(FontContext::new(), ADDED.get().copied().unwrap_or_default())));

fn with_fonts(mut fonts: FontContext, added: &[&'static [u8]]) -> FontContext {
    // The engine draws the dots of lists with the first one.
    for font in [BULLET_FONT].iter().chain(added) {
        fonts.collection.register_fonts(Blob::new(Arc::new(*font)), None);
    }
    fonts
}

/// Looks for the fonts now, so that the first page doesn't have to wait for that.
pub fn get_ready() {
    // Whoever draws a page finds out if there is no thread to be had. A browser has none, and no fonts to look for.
    let _ = std::thread::Builder::new().name("fonts".into()).spawn(|| {
        LazyLock::force(&FONTS);
    });
}

/// What a page on [`Paper::Clear`] looks like for whoever reads it. A line may be so long, in points of the page.
fn as_read(line: f32, font: Option<&str>, [red, green, blue]: [u8; 3]) -> String {
    let font = font.map(|name| {
        let name: String =
            name.chars().filter(|letter| !matches!(letter, '"' | '\\') && !letter.is_control()).collect();
        // Code stays in a font in which all letters are as wide.
        let words = "body, body *:not(code, code *, pre, pre *, kbd, samp, tt)";
        format!("{words} {{ font-family: \"{name}\", sans-serif !important; }}")
    });
    let links = format!("a[href] {{ color: rgb({red}, {green}, {blue}); }}");
    format!("body {{ max-width: {line}px; }} {links} {}", font.unwrap_or_default())
}

/// Hands out the pictures that somebody gave to the page, now or later. There is no way from here into the internet.
#[derive(Default)]
struct Pictures(Mutex<HashMap<u32, Place>>);

enum Place {
    Here(Option<Bytes>),
    Wanted(Vec<Box<dyn NetHandler>>),
}

fn number_of(address: &str) -> Option<u32> {
    address.strip_prefix("picture:")?.parse().ok()
}

impl Pictures {
    fn places(&self) -> MutexGuard<'_, HashMap<u32, Place>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, number: u32, content: Option<Bytes>) {
        let before = self.places().insert(number, Place::Here(content.clone()));
        if let Some(Place::Wanted(wanted)) = before {
            wanted.into_iter().for_each(|handler| hand_over(number, content.clone(), handler));
        }
    }
}

fn hand_over(number: u32, content: Option<Bytes>, handler: Box<dyn NetHandler>) {
    let address = format!("picture:{number}");
    match content {
        Some(content) => handler.bytes(address, content),
        None => handler.error(address, "there is nothing to see".into()),
    }
}

impl NetProvider for Pictures {
    fn fetch(&self, _: usize, request: Request, handler: Box<dyn NetHandler>) {
        let address = request.url.to_string();
        let Some(number) = number_of(&address) else {
            return handler.error(address, "pages reach nowhere".into());
        };
        let mut places = self.places();
        match places.entry(number).or_insert_with(|| Place::Wanted(vec![])) {
            Place::Wanted(wanted) => wanted.push(handler),
            Place::Here(content) => {
                let content = content.clone();
                drop(places);
                hand_over(number, content, handler);
            }
        }
    }
}

/// A page, laid out for a width.
pub struct Drawing {
    document: HtmlDocument,
    pictures: Arc<Pictures>,
    look: Option<Look>,
    /// How much larger it is for whoever reads it, or how much smaller so that all of it fits.
    zoom: f32,
    /// How large most of its letters are, once somebody had to know.
    usual: Option<(f32, f32)>,
    /// See [`as_read`].
    as_read: Option<(String, UserAgentStylesheet)>,
    height: f32,
    /// Something changed that can make it look different.
    is_old: bool,
    /// The pieces that are there as the page looks now.
    drawn: HashSet<u32>,
    renderer: Option<(u32, u32, VelloCpuImageRenderer)>,
    dark: Dark,
}

impl Drawing {
    /// `letters` are fonts for a page whose words have to look the same on every device.
    pub fn new(html: &str, letters: &[&'static [u8]]) -> Option<Self> {
        let pictures = Arc::new(Pictures::default());
        let config = DocumentConfig {
            viewport: Some(Viewport::new(640, WINDOW as u32, 1., ColorScheme::Light)),
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), UserAgentStylesheet::parse(PLAIN)],
            net_provider: Some(pictures.clone()),
            font_ctx: Some(match letters {
                [] => FONTS.lock().unwrap_or_else(PoisonError::into_inner).clone(),
                letters => with_fonts(FontContext::default(), letters),
            }),
            ..Default::default()
        };
        let document = HtmlDocument::from_html(html, config);
        is_sane(&document).then_some(Self {
            document,
            pictures,
            look: None,
            zoom: 1.,
            usual: None,
            as_read: None,
            height: 0.,
            is_old: true,
            drawn: HashSet::new(),
            renderer: None,
            dark: Dark::default(),
        })
    }

    pub fn picture(&mut self, number: u32, content: Option<Bytes>) {
        self.pictures.put(number, content);
        self.is_old = true;
    }

    pub fn look(&mut self, look: Look) {
        if self.look.as_ref() == Some(&look) {
            return;
        }
        let is_clear = |look: &Look| matches!(look.paper, Paper::Clear(_));
        let was = self.look.as_ref().map(|was| (is_clear(was), was.hides_earlier)).unwrap_or_default();
        self.mark("data-clear", is_clear(&look), was.0);
        self.mark("data-folded", look.hides_earlier, was.1);
        self.look = Some(look);
        self.is_old = true;
    }

    /// Says something about the whole page, for [`PLAIN`].
    fn mark(&mut self, name: &str, is_so: bool, was_so: bool) {
        let root = self.document.root_element().id;
        let name = QualName::new(None, ns!(), LocalName::from(name));
        match (is_so, was_so) {
            (true, false) => self.document.mutate().set_attribute(root, name, ""),
            (false, true) => self.document.mutate().clear_attribute(root, name),
            _ => {}
        }
    }

    fn set_width(&mut self, look: &Look) {
        let size = |points: f32| (points * look.scale).round().max(1.) as u32;
        let viewport =
            Viewport::new(size(look.width), size(WINDOW * self.zoom), look.scale * self.zoom, ColorScheme::Light);
        self.document.set_viewport(viewport);
        // What was handed over is only taken in while it is laid out, and can change how it is.
        self.document.resolve_frame(Default::default());
        self.document.resolve_frame(Default::default());
    }

    /// Makes the text of a page without paper as large as all other text, with lines that are no longer.
    fn suit(&mut self, look: &Look) {
        let mut wanted = None;
        if let Paper::Clear(_) = look.paper {
            if self.usual.is_none() {
                // How large its letters are is only known once it was laid out.
                self.set_width(look);
                self.usual = self.usual_letters();
            }
            let larger = self.usual.map_or(look.text, |(size, small)| match look.reading.font {
                // Then all of them are in the same font.
                Some(_) => look.reading.size / size,
                None => look.reading.small / small,
            });
            // Whoever wrote in large letters wanted them large.
            self.zoom = larger.clamp(look.text, look.text * LARGEST);
            let reading = &look.reading;
            wanted = Some(as_read(reading.line / self.zoom, reading.font.as_deref(), reading.link));
        }
        if wanted == self.as_read.as_ref().map(|(rules, _)| rules.clone()) {
            return;
        }
        if let Some((_, old)) = self.as_read.take() {
            self.document.remove_user_agent_stylesheet(&old);
        }
        self.as_read = wanted.map(|rules| {
            let sheet = UserAgentStylesheet::parse(&rules);
            self.document.add_user_agent_stylesheet(sheet.clone());
            (rules, sheet)
        });
    }

    /// How large most of its letters are, and how high the small ones among them, in points of the page.
    fn usual_letters(&self) -> Option<(f32, f32)> {
        let mut letters: HashMap<[u32; 2], usize> = HashMap::new();
        let mut left = vec![self.document.root_element().id];
        while let Some(id) = left.pop() {
            let Some(node) = self.document.get_node(id) else { continue };
            // Words that are not in a box of their own are in one that the page doesn't know of.
            match &*node.layout_children.borrow() {
                Some(children) => left.extend(children.iter().copied()),
                None => left.extend(node.children.iter().copied()),
            }
            let Some(words) = node.element_data().and_then(|element| element.inline_layout_data.as_ref()) else {
                continue;
            };
            for run in words.layout.lines().flat_map(|line| line.runs()) {
                let count = words.text[run.text_range()].chars().filter(|letter| !letter.is_whitespace()).count();
                // Half of the size is what most fonts have, and some do not say it.
                let small = run.font_metrics().x_height.filter(|small| *small > 0.).unwrap_or(run.font_size() / 2.);
                *letters.entry([run.font_size(), small].map(|size| (size * 100.).round() as u32)).or_default() += count;
            }
        }
        let most = letters.into_iter().filter(|(_, count)| *count > 0).max_by_key(|(size, count)| (*count, *size));
        most.map(|(size, _)| size.map(|size| (size as f32 / 100.).max(0.5)).into())
    }

    /// How large everything is together, in points of the page.
    fn extent(&self) -> (f32, f32) {
        let root = self.document.root_element();
        let size = root.final_layout().size;
        (self.right_edge(), size.height.max(root.scroll_height()))
    }

    /// How far to the right anything goes. The engine knows that for every box, but forgets it where a table is wider than
    /// the cell around it, and many emails are a table of one width in the middle of another.
    fn right_edge(&self) -> f32 {
        let mut edge = 0_f32;
        let mut left = vec![(self.document.root_element().id, 0.)];
        while let Some((id, from)) = left.pop() {
            let Some(node) = self.document.get_node(id) else { continue };
            // Words belong to the box around them. What is placed freely does not begin where the box around it does.
            let is_box = matches!(node.data, NodeData::Element(_) | NodeData::AnonymousBlock(_));
            if !is_box || node.oof_containing_block.get().is_some() {
                continue;
            }
            let layout = node.final_layout();
            let from = from + layout.location.x;
            edge = edge.max(from + layout.size.width);
            // Nobody sees what such a box cuts off.
            if !node.is_scroll_container() {
                edge = edge.max(from + node.scroll_width());
                left.extend(node.layout_children.borrow().iter().flatten().map(|child| (*child, from)));
            }
        }
        edge
    }

    /// Says how high it is if it looks different now. None if it makes no sense.
    #[expect(clippy::option_option, reason = "nothing new is not a failure")]
    pub fn lay_out(&mut self) -> Option<Option<f32>> {
        let Some(look) = self.look.clone().filter(|_| self.is_old) else { return Some(None) };
        self.zoom = look.text;
        self.suit(&look);
        self.set_width(&look);
        // Many pages are made for one width, and nobody wants to scroll to the side.
        let (width, _) = self.extent();
        if width * self.zoom > look.width + 1. {
            self.zoom = (look.width / width).max(SMALLEST);
            self.set_width(&look);
        }
        let (_, height) = self.extent();
        if !height.is_finite() {
            return None;
        }
        self.height = (height * self.zoom).clamp(1., HIGHEST);
        self.is_old = false;
        self.drawn.clear();
        self.dark.behind(look.paper);
        Some(Some(self.height))
    }

    /// Draws what is missing of what somebody sees, and of what is close to it.
    pub fn draw(&mut self, shown: &Range<f32>, say: &dyn Fn(Said)) {
        let Some(look) = self.look.clone().filter(|_| shown.end > shown.start) else { return };
        let (width, height) = ((look.width * look.scale).round() as u32, (self.height * look.scale).ceil() as u32);
        let pieces = height.div_ceil(PIECE);
        let piece_at = |y: f32| ((y * look.scale).max(0.) as u32 / PIECE).min(pieces.saturating_sub(1));
        let now = piece_at(shown.start)..=piece_at(shown.end);
        let soon = piece_at(shown.start - AHEAD)..=piece_at(shown.end + AHEAD);
        // What somebody sees comes first.
        let wanted: Vec<u32> = now.clone().chain(soon.filter(|number| !now.contains(number))).collect();
        for number in wanted {
            if self.drawn.insert(number) {
                let high = PIECE.min(height - number * PIECE);
                let mut pixels = self.pixels(&look, number * PIECE, width, high);
                // The way a graphics card wants them.
                pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
                say(Said::Piece(Piece { number, width, height: high, pixels }));
            }
        }
        let far = |number: &u32| *number + FAR < *now.start() || *number > *now.end() + FAR;
        for number in self.drawn.extract_if(|number| far(number)) {
            say(Said::Gone(number));
        }
    }

    fn pixels(&mut self, look: &Look, top: u32, width: u32, height: u32) -> Vec<u8> {
        let mut pixels = vec![];
        let scale = look.scale * self.zoom;
        let renderer = match &mut self.renderer {
            Some((w, h, renderer)) if (*w, *h) == (width, height) => renderer,
            other => &mut other.insert((width, height, VelloCpuImageRenderer::new(width, height))).2,
        };
        let above = f64::from(top) / f64::from(scale);
        self.document.set_viewport_scroll(blitz_dom::Point { x: 0., y: above });
        let (document, dark) = (&mut self.document, &mut self.dark);
        renderer.render_to_vec(
            |scene| {
                let mut paint = dark.over(scene, scale, (width, height));
                paint.paper();
                blitz_paint::paint_scene(&mut paint, document, 1., width, height, 0, 0);
            },
            &mut pixels,
        );
        self.document.set_viewport_scroll(blitz_dom::Point { x: 0., y: 0. });
        // The colours are as strong as they are opaque, and whoever shows them wants to have them apart.
        for pixel in pixels.chunks_exact_mut(4) {
            if let opaque @ 1..=254 = pixel[3] {
                pixel[..3]
                    .iter_mut()
                    .for_each(|part| *part = (u32::from(*part) * 255 / u32::from(opaque)).min(255) as u8);
            }
        }
        pixels
    }

    /// All of it that is not further down than this, in points.
    pub fn whole(&mut self, highest: f32) -> Option<(u32, u32, Vec<u8>)> {
        let look = self.look.clone()?;
        self.lay_out()?;
        let size = |points: f32| (points * look.scale).ceil() as u32;
        let (width, height) = (size(look.width), size(self.height.min(highest)));
        Some((width, height, self.pixels(&look, 0, width, height)))
    }

    /// See [`crate::unread`].
    pub fn unread(&mut self) -> Option<Vec<String>> {
        self.lay_out()?;
        let everything = Rect::new(f64::MIN, f64::MIN, f64::MAX, f64::MAX);
        let mut unread = vec![];
        let mut left = vec![(self.document.root_element().id, everything)];
        while let Some((id, mut seen)) = left.pop() {
            let Some(node) = self.document.get_node(id) else { continue };
            let Some(element) = node.element_data() else { continue };
            let Some(style) = node.primary_styles() else { continue };
            let says = |name: &str| element.attrs().iter().any(|attribute| &*attribute.name.local == name);
            if says("data-apart") {
                continue;
            }
            let (from, size) = (node.absolute_position(0., 0.), node.final_layout().size);
            let (x, y) = (f64::from(from.x), f64::from(from.y));
            let cuts = node.is_scroll_container();
            if says("data-scrolls") {
                seen = everything;
            } else if cuts {
                seen = seen.intersect(Rect::new(x, y, x + f64::from(size.width), y + f64::from(size.height)));
            }
            if let Some(words) = &element.inline_layout_data
                && !words.text.trim().is_empty()
            {
                let layout = node.final_layout();
                let (x, y) = (
                    x + f64::from(layout.border.left + layout.padding.left),
                    y + f64::from(layout.border.top + layout.padding.top),
                );
                let (mut wanted, mut shown) = (0., 0.);
                for line in words.layout.lines() {
                    let line = line.metrics();
                    let [left, right] = [line.offset, line.offset + line.advance - line.hanging_advance].map(f64::from);
                    let [top, bottom] = [line.block_min_coord, line.block_max_coord].map(f64::from);
                    let there = seen.intersect(Rect::new(x + left, y + top, x + right, y + bottom));
                    wanted += right - left;
                    // Half a line can't be read.
                    shown += if there.height() > (bottom - top) * 0.6 { there.width() } else { 0. };
                }
                // A box that shortens its own words does that on purpose, as long as one can guess what they are.
                let size = f64::from(style.get_font().slow_clone_font_size().used_size().px());
                let enough = if cuts { wanted.min(size * SHORTEST) } else { wanted * 0.9 };
                if shown < enough - 1. {
                    unread.push(words.text.split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }
            left.extend(node.children.iter().rev().map(|child| (*child, seen)));
        }
        Some(unread)
    }

    // Pointing at it

    pub fn at(&self, x: f32, y: f32) -> Over {
        let (x, y) = (x / self.zoom, y / self.zoom);
        let Some(hit) = self.document.hit(x, y) else { return Over::default() };
        let mut over = Over { link: None, is_text: hit.is_text && self.document.find_text_position(x, y).is_some() };
        let mut node = self.document.get_node(hit.node_id);
        while let Some(this) = node {
            let element = this.element_data().filter(|element| &*element.name.local == "a");
            let href = element.and_then(|link| link.attrs().iter().find(|attribute| &*attribute.name.local == "href"));
            if let Some(href) = href {
                let words = this.text_content().split_whitespace().collect::<Vec<_>>().join(" ");
                over.link = Some(Link { address: href.value.to_string(), words });
                break;
            }
            node = this.parent.and_then(|parent| self.document.get_node(parent));
        }
        over
    }

    pub fn press(&mut self, x: f32, y: f32, clicks: usize) {
        self.clear();
        let Some((node, at)) = self.document.find_text_position(x / self.zoom, y / self.zoom) else { return };
        let text = self.text_of(node);
        let (from, to) = match clicks {
            0 | 1 => (at, at),
            2 => word_at(&text, at),
            _ => (0, text.len()),
        };
        self.document.set_text_selection(node, from, node, to);
        self.drawn.clear();
    }

    fn text_of(&self, node: NodeId) -> String {
        let element = self.document.get_node(node).and_then(|node| node.element_data());
        element
            .and_then(|element| element.inline_layout_data.as_ref())
            .map(|data| data.text.clone())
            .unwrap_or_default()
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        if self.document.extend_text_selection_to_point(x / self.zoom, y / self.zoom) {
            self.drawn.clear();
        }
    }

    pub fn select_all(&mut self) {
        let mut texts = vec![];
        let mut left = vec![self.document.root_element().id];
        while let Some(id) = left.pop() {
            let length = self.text_of(id).len();
            texts.extend((length > 0).then_some((id, length)));
            let children =
                self.document.get_node(id).map(|node| node.children.iter().rev().copied().collect::<Vec<_>>());
            left.extend(children.unwrap_or_default());
        }
        if let (Some((first, _)), Some((last, end))) = (texts.first(), texts.last()) {
            self.document.set_text_selection(*first, 0, *last, *end);
            self.drawn.clear();
        }
    }

    pub fn clear(&mut self) {
        if self.document.has_text_selection() {
            self.drawn.clear();
        }
        self.document.clear_text_selection();
    }

    pub fn selected(&self) -> String {
        self.document.get_selected_text().unwrap_or_default()
    }
}

/// The word around a place.
fn word_at(text: &str, at: usize) -> (usize, usize) {
    let at = text.floor_char_boundary(at);
    let is_in_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '\'' | '’');
    let from = text[..at].char_indices().rev().take_while(|(_, c)| is_in_word(*c)).last().map_or(at, |(at, _)| at);
    let to = text[at..].find(|c| !is_in_word(c)).map_or(text.len(), |rest| at + rest);
    (from, to)
}

/// Whether it is no larger and no deeper than anything that somebody would send in earnest.
fn is_sane(document: &HtmlDocument) -> bool {
    let mut count = 0;
    let mut left = vec![(document.root_element().id, 0)];
    while let Some((id, depth)) = left.pop() {
        count += 1;
        if count > MOST_NODES || depth > DEEPEST {
            return false;
        }
        let Some(node) = document.get_node(id) else { continue };
        left.extend(node.children.iter().map(|child| (*child, depth + 1)));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reading;

    const READING: Reading = Reading { size: 16., small: 8.7, line: 500., font: None, link: [200, 0, 100] };
    const LOOK: Look =
        Look { width: 600., scale: 1., text: 1., reading: READING, paper: Paper::White, hides_earlier: false };

    fn open(html: &str) -> Drawing {
        let mut drawing = Drawing::new(html, &[]).unwrap();
        drawing.look(LOOK);
        drawing.lay_out().unwrap().unwrap();
        drawing
    }

    /// The colour at a place, as red, green and blue.
    fn colour(drawing: &mut Drawing, look: &Look, x: usize, y: usize) -> [u8; 3] {
        let pixels = drawing.pixels(look, 0, 600, 200);
        let at = (y * 600 + x) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    }

    #[test]
    fn links_and_words_are_found() {
        let mut page = open(
            "<body style='margin:0'><p style='margin:0; font-size:20px'><a href='https://a.example/'>Buy it now</a></p>",
        );
        let over = page.at(12., 12.);
        assert_eq!(over.link, Some(Link { address: "https://a.example/".into(), words: "Buy it now".into() }));
        assert!(over.is_text && page.at(500., 150.).link.is_none());
        page.press(12., 12., 2);
        assert_eq!(page.selected(), "Buy");
        page.press(2., 12., 1);
        page.drag(400., 12.);
        assert_eq!(page.selected(), "Buy it now");
        page.clear();
        assert_eq!(page.selected(), "");
        let mut page = open("<p>One</p><div><p>Two <b>and</b></p><table><tr><td>three</td></tr></table></div>");
        page.select_all();
        assert_eq!(page.selected().split_whitespace().collect::<Vec<_>>(), ["One", "Two", "and", "three"]);
    }

    #[test]
    fn what_is_misplaced_in_a_table_is_drawn() {
        let mut page = open(
            "<body style='margin:0'><table>Before<tr>In a row<td>Cell</td><a href='https://a.example/'>To the sale</a></tr>
             <div>A box</div></table>After",
        );
        page.press(1., 1., 1);
        page.drag(599., page.height - 1.);
        let selected = page.selected();
        for words in ["Before", "In a row", "Cell", "To the sale", "A box", "After"] {
            assert_eq!(selected.matches(words).count(), 1, "{words} in {selected}");
        }
    }

    #[test]
    fn a_wide_page_is_made_smaller_until_it_fits() {
        let page =
            open("<body style='margin:0'><table width=1000 height=500 bgcolor=red><tr><td>Wide</td></tr></table>");
        assert!((page.zoom - 0.6).abs() < 0.01 && (page.height - 300.).abs() < 2., "{} {}", page.zoom, page.height);
    }

    #[test]
    fn larger_text_makes_all_of_it_larger_as_far_as_it_fits() {
        let html = "<body style='margin:0'><table width=400 height=100 bgcolor=red><tr><td>Narrow</td></tr></table>";
        let mut page = open(html);
        page.look(Look { text: 1.3, ..LOOK });
        page.lay_out().unwrap().unwrap();
        assert!((page.zoom - 1.3).abs() < 0.01 && (page.height - 130.).abs() < 2., "{} {}", page.zoom, page.height);
        // Twice as large would be wider than there is room for.
        page.look(Look { text: 2., ..LOOK });
        page.lay_out().unwrap().unwrap();
        assert!((page.zoom - 1.5).abs() < 0.01, "{}", page.zoom);
    }

    #[test]
    fn a_page_that_is_only_text_reads_like_all_other_text() {
        let html = "<body><div style='font-family:Arial; font-size:12px'>Most of what it says is in small letters.
            <p style='font-size:20px; margin:0'>Not this</p><div style='height:100px'></div></div>";
        let clear = Look { paper: Paper::Clear([250, 250, 252]), ..LOOK };
        let mut page = open(html);
        // With paper, it is as the sender made it.
        assert!((page.zoom - 1.).abs() < 0.01 && page.as_read.is_none());
        page.look(clear.clone());
        page.lay_out().unwrap().unwrap();
        // Its small letters are as high as those of other text, whatever stands in for Arial here.
        let (size, small) = page.usual.unwrap();
        assert!((size - 12.).abs() < 0.01 && (3. ..9.).contains(&small), "{size} {small}");
        assert!((page.zoom - READING.small / small).abs() < 0.01, "{} {small}", page.zoom);
        let body = |page: &Drawing| {
            let html = page.document.root_element();
            let body = html.children.iter().filter_map(|id| page.document.get_node(*id));
            let width = body.map(|node| node.final_layout().size.width).fold(0., f32::max);
            width * page.zoom
        };
        assert!((body(&page) - 500.).abs() < 3., "{}", body(&page));
        // A font that somebody chose counts more than the one of the sender.
        let font = Some("Literata".into());
        page.look(Look { reading: Reading { font, line: 400., ..READING }, ..clear });
        page.lay_out().unwrap().unwrap();
        assert!((body(&page) - 400.).abs() < 3., "{}", body(&page));
        assert!((page.zoom - READING.size / 12.).abs() < 0.01, "{}", page.zoom);
        // Large letters stay large.
        let mut page = open("<body><p style='font-size:30px'>Happy birthday!</p>");
        page.look(Look { paper: Paper::Clear([250, 250, 252]), ..LOOK });
        page.lay_out().unwrap().unwrap();
        assert!((page.zoom - 1.).abs() < 0.01, "{}", page.zoom);
    }

    #[test]
    fn links_among_other_text_look_like_all_links() {
        // A line in the color of the words is easier to find than the words.
        let line = "display:block; border-top:60px solid";
        let html = format!(
            "<body style='margin:0'><a href='https://a.example' style='{line}'></a>
            <a href='https://a.example' style='{line}; color:#336699'></a>"
        );
        let mut page = open(&html);
        assert_eq!(colour(&mut page, &LOOK, 100, 30), [0, 0, 238]);
        let look = Look { paper: Paper::Clear([250, 250, 252]), ..LOOK };
        page.look(look.clone());
        page.lay_out().unwrap().unwrap();
        assert_eq!(colour(&mut page, &look, 100, 30), READING.link);
        // The sender wanted this one.
        assert_eq!(colour(&mut page, &look, 100, 90), [0x33, 0x66, 0x99]);
    }

    #[test]
    fn a_table_inside_another_one_fits_as_well() {
        let html = "<body style='margin:0'><table width='100%' cellspacing=0 cellpadding=0><tr><td align=center>
            <table width=1000 height=500 bgcolor=red><tr><td>Wide</td></tr></table></td></tr></table>";
        let page = open(html);
        assert!((page.zoom - 0.6).abs() < 0.01, "{}", page.zoom);
        // What a box cuts off does not count.
        let page = open(&format!("<body style='margin:0'><div style='width:300px; overflow:hidden'>{html}</div>"));
        assert!((page.zoom - 1.).abs() < 0.01, "{}", page.zoom);
    }

    #[test]
    fn dark_paper_keeps_what_has_a_colour() {
        let html = "<body style='margin:0; background:#ffffff'><div style='height:50px; background:#f4f4f4'></div>
            <div style='height:50px; background:#3366cc'></div>";
        let mut page = open(html);
        assert_eq!(colour(&mut page, &LOOK, 300, 180), [255, 255, 255]);
        let look = Look { paper: Paper::Toned([32, 33, 36]), ..LOOK };
        page.look(look.clone());
        page.lay_out().unwrap().unwrap();
        assert_eq!(colour(&mut page, &look, 300, 180), [32, 33, 36]);
        assert_eq!(colour(&mut page, &look, 300, 75), [0x33, 0x66, 0xcc]);
        let [grey, ..] = colour(&mut page, &look, 300, 25);
        assert!((34..70).contains(&grey), "{grey}");
    }

    #[test]
    fn a_page_without_paper_shows_what_is_behind_it() {
        let html = "<body style='background:#ffffff'><div style='height:50px; background:#fff'>Hi</div>
            <div style='height:50px; background:#eeeeee'><div style='width:100px; height:50px; background:#fff'></div></div>";
        let mut page = open(html);
        let reading = Reading { line: 600., ..READING };
        let clear = Look { reading, paper: Paper::Clear([250, 250, 252]), ..LOOK };
        page.look(clear.clone());
        page.lay_out().unwrap().unwrap();
        let pixels = page.pixels(&clear, 0, 600, 200);
        let at = |x: usize, y: usize| &pixels[(y * 600 + x) * 4..][..4];
        assert_eq!((at(300, 5)[3], at(300, 150)[3]), (0, 0));
        // It begins right at the side, and white on something else stays there.
        assert_eq!((at(599, 75)[3], at(1, 75)), (255, &[250, 250, 252, 255][..]));
        assert!(at(300, 75)[0] < 245, "{:?}", at(300, 75));
    }

    #[test]
    fn earlier_parts_are_hidden_until_somebody_wants_to_see_them() {
        let html = "<body style='margin:0'><div style='height:50px'></div><div data-earlier style='height:100px; display:block'>";
        let mut page = open(html);
        let height = |page: &mut Drawing, hides_earlier: bool| {
            page.look(Look { hides_earlier, ..LOOK });
            page.lay_out().unwrap().unwrap()
        };
        assert_eq!([true, false, true].map(|hides| height(&mut page, hides)), [50., 150., 50.]);
    }

    #[test]
    fn a_link_that_looks_like_a_button_has_room_around_its_words() {
        let html =
            "<body style='margin:0'><a href='https://a.example/' style='background:#cc0000; padding:12px 20px'>Buy</a>";
        assert_eq!(colour(&mut open(html), &LOOK, 5, 5), [0xcc, 0, 0]);
    }

    #[test]
    fn what_nobody_would_send_is_not_drawn() {
        assert!(Drawing::new(&"<div>".repeat(5000), &[]).is_none());
        assert!(Drawing::new(&"<b>x</b>".repeat(MOST_NODES), &[]).is_none());
    }

    #[test]
    fn a_page_that_is_as_deep_as_it_may_be_has_enough_room() {
        let html = "<table><tr><td>".repeat(DEEPEST / 4 - 2);
        let drawn = std::thread::Builder::new().stack_size(crate::STACK).spawn(move || {
            colour(&mut open(&html), &LOOK, 1, 1);
        });
        drawn.unwrap().join().unwrap();
    }
}
