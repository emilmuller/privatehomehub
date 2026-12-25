//! How a color of a design looks in a theme.
//!
//! A design says `slate-500` or `emerald-100`, the way models are used to, and means words that matter less or a green
//! breath behind something. So greys become the ones of the theme, tints become dark in the dark, and words are always
//! easy to read on whatever is behind them. Where a design has made a colorful surface of its own, its colors stay as they
//! are, because they were chosen for each other.

use hub_protocol::design::{Fill, Hue, Ink, Node, Paint, Role, Tone};

/// Red, green, blue and how opaque, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub [f32; 4]);

impl Rgba {
    pub const fn solid(r: f32, g: f32, b: f32) -> Self {
        Self([r, g, b, 1.])
    }

    pub fn hex(color: u32) -> Self {
        let part = |shift: u32| (color >> shift & 0xff) as f32 / 255.;
        Self::solid(part(16), part(8), part(0))
    }

    pub fn faded(self, opacity: f32) -> Self {
        let [r, g, b, a] = self.0;
        Self([r, g, b, a * opacity])
    }

    /// What it looks like on something solid.
    pub fn over(self, back: Self) -> Self {
        let ([r, g, b, a], [x, y, z, _]) = (self.0, back.0);
        let mix = |front: f32, back: f32| front * a + back * (1. - a);
        Self::solid(mix(r, x), mix(g, y), mix(b, z))
    }

    fn toward(self, other: Self, amount: f32) -> Self {
        let mut mixed = self.0;
        for (part, other) in mixed.iter_mut().zip(other.0).take(3) {
            *part += (other - *part) * amount;
        }
        Self(mixed)
    }

    fn is_colorful(self) -> bool {
        let [r, g, b, _] = self.0;
        r.max(g).max(b) - r.min(g).min(b) > 0.25
    }

    pub fn luminance(self) -> f32 {
        let line = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let [r, g, b, _] = self.0;
        0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
    }

    /// How well one reads on the other, from 1 to 21.
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The same color, as much darker or lighter as it takes to be read on the other one.
    pub fn legible(self, on: Self, least: f32) -> Self {
        // Whichever of the two there is more room for.
        let is_light = on.luminance() > 0.18;
        let end = if is_light { Self::solid(0., 0., 0.) } else { Self::solid(1., 1., 1.) };
        let steps = (0..=20).map(|step| self.toward(end, step as f32 / 20.));
        steps.into_iter().find(|color| color.contrast(on) >= least).unwrap_or(end)
    }
}

impl std::fmt::Display for Rgba {
    /// The way CSS and SVG write it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b, a] = self.0;
        let whole = |part: f32| (part.clamp(0., 1.) * 255.).round() as u8;
        write!(f, "rgba({},{},{},{:.3})", whole(r), whole(g), whole(b), a.clamp(0., 1.))
    }
}

/// The colors of a theme that a design can use.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub dark: bool,
    pub text: Rgba,
    pub quiet: Rgba,
    pub faint: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub accent_text: Rgba,
    pub selected: Rgba,
    /// Solid, because words have to be read on it.
    pub page: Rgba,
    pub card: Rgba,
    pub subtle: Rgba,
    pub track: Rgba,
    pub line: Rgba,
    pub critical: Rgba,
}

impl Scheme {
    /// How the app looks before anybody has chosen anything, for pictures that the AI looks at.
    pub fn usual(dark: bool) -> Self {
        let ink = |opacity: f32| if dark { Rgba([1., 1., 1., opacity]) } else { Rgba([0., 0., 0., opacity]) };
        let either = |light: u32, night: u32| Rgba::hex(if dark { night } else { light });
        Self {
            dark,
            text: ink(if dark { 1. } else { 0.9 }),
            quiet: ink(if dark { 0.78 } else { 0.62 }),
            faint: ink(if dark { 0.56 } else { 0.55 }),
            accent: either(0x005fb8, 0x60cdff),
            on_accent: either(0xffffff, 0x000000),
            accent_text: either(0x003e92, 0x99ebff),
            selected: either(0x005fb8, 0x60cdff).faded(if dark { 0.18 } else { 0.1 }),
            page: either(0xfafbfc, 0x2b2b2b),
            card: either(0xffffff, 0x353535),
            subtle: ink(if dark { 0.06 } else { 0.04 }),
            track: ink(if dark { 0.12 } else { 0.08 }),
            line: ink(if dark { 0.12 } else { 0.1 }),
            critical: either(0xb3261e, 0xff99a4),
        }
    }

    fn role(&self, role: Role) -> Rgba {
        match role {
            Role::Text => self.text,
            Role::Quiet => self.quiet,
            Role::Faint => self.faint,
            Role::Accent => self.accent,
            Role::OnAccent => self.on_accent,
            Role::AccentText => self.accent_text,
            Role::Selected => self.selected,
            Role::Page => self.page,
            Role::Card => self.card,
            Role::Subtle => self.subtle,
            Role::Track => self.track,
            Role::Line => self.line,
            Role::Critical => self.critical,
        }
    }
}

/// What a color is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Words,
    /// Words that are so large that they need less to be read, and icons.
    LargeWords,
    Back,
    Line,
    Shape,
}

/// What is behind something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    /// As it looks in the end, and solid.
    pub color: Rgba,
    /// Whether the design has given it a color of its own, instead of one of the theme.
    pub own: bool,
    /// There is a photo or something else that nobody knows the colors of, so what the design says has to be right.
    pub unknown: bool,
}

impl Surface {
    pub fn theme(color: Rgba) -> Self {
        Self { color, own: false, unknown: false }
    }

    /// A photo, which is taken to be rather dark.
    pub fn photo() -> Self {
        Self { color: Rgba::hex(0x505050), own: true, unknown: true }
    }
}

/// The darkest shade of a tint. In the dark those are only a breath of the color.
const TINT: u16 = 200;

impl Scheme {
    /// The color as it is painted.
    pub fn paint(&self, ink: Ink, for_: Use, on: &Surface) -> Rgba {
        let color = self.look(ink, for_, on).faded(ink.opacity);
        let least = match for_ {
            // A photo is never calm enough for words that are only half there.
            Use::Words | Use::LargeWords if on.unknown => return color.faded((0.95 / color.0[3].max(0.01)).max(1.)),
            _ if on.unknown => return color,
            Use::Words if matches!(ink.tone, Tone::Role(Role::Faint)) => 3.9,
            Use::Words if is_faint(ink) => 3.6,
            Use::Words => 4.5,
            Use::LargeWords => 3.,
            _ => return color,
        };
        let seen = color.over(on.color);
        if seen.contrast(on.color) >= least {
            return color;
        }
        if !on.own || seen.is_colorful() {
            return seen.legible(on.color, least);
        }
        // Black and white stay what they are, and only get as strong as they have to be. White on a strong color reads
        // better than its contrast says.
        let [r, g, b, opacity] = color.0;
        let stronger = (1..=10).map(|step| Rgba([r, g, b, opacity + (1. - opacity) * step as f32 / 10.]));
        let enough = |color: &Rgba| {
            let is_white = color.0[3] > 0.99 && color.luminance() > 0.85;
            let least = match for_ {
                Use::LargeWords if is_white => 2.4,
                _ if is_white => 3.,
                _ => least,
            };
            color.over(on.color).contrast(on.color) >= least
        };
        // The other one instead of something in between, which would look dirty.
        let other = Rgba::hex(if on.color.luminance() < 0.18 { 0xffffff } else { 0 }).faded(0.9);
        stronger.into_iter().find(enough).unwrap_or(other)
    }

    /// What a shape in a drawing looks like to what is on it.
    pub(crate) fn shape(&self, ink: Ink, on: &Surface) -> Surface {
        let (color, own) = self.area(ink, Use::Shape, on);
        Surface { color, own, unknown: on.unknown && ink.opacity < 0.8 }
    }

    /// The color of an area as it looks in the end, and whether it is one of the design and not of the theme.
    fn area(&self, ink: Ink, for_: Use, on: &Surface) -> (Rgba, bool) {
        let own = match ink.tone {
            // Only as much of the color as is there.
            _ if ink.opacity < 0.35 => on.own,
            Tone::Exact(_) => true,
            Tone::White => on.own || for_ == Use::Shape,
            Tone::Black => true,
            Tone::Hue(Hue::Gray, shade) => on.own || shade >= 500,
            Tone::Hue(_, shade) => on.own || shade > TINT,
            Tone::Role(Role::Accent) => true,
            Tone::Role(_) | Tone::Same => on.own,
        };
        (self.paint(ink, for_, on).over(on.color), own)
    }

    fn look(&self, ink: Ink, for_: Use, on: &Surface) -> Rgba {
        let is_words = matches!(for_, Use::Words | Use::LargeWords);
        match ink.tone {
            Tone::Exact(color) => Rgba::hex(color),
            Tone::Same => self.role_on(Role::Text, on),
            Tone::Role(Role::Accent) if is_words => self.role_on(Role::AccentText, on),
            Tone::Role(role) => self.role_on(role, on),
            Tone::White if for_ == Use::Back && !on.own => self.card,
            Tone::White => Rgba::hex(0xffffff),
            Tone::Black if on.own => Rgba::hex(0),
            // A shade of what is behind it.
            Tone::Black if for_ == Use::Back && ink.opacity < 0.3 => self.text,
            Tone::Black if for_ == Use::Back => Rgba::hex(0),
            Tone::Black => self.text,
            Tone::Hue(Hue::Gray, shade) if !on.own => self.gray(shade, for_),
            Tone::Hue(hue, shade) if on.own || !self.dark => Rgba::hex(shade_of(hue, shade)),
            Tone::Hue(hue, shade) => self.by_night(hue, shade, for_, on),
        }
    }

    /// On a surface of the design, the words of the theme may not be seen. Then they are black or white.
    fn role_on(&self, role: Role, on: &Surface) -> Rgba {
        if !on.own {
            return self.role(role);
        }
        let ink = Rgba::hex(if on.unknown || on.color.luminance() < 0.3 { 0xffffff } else { 0 });
        match role {
            Role::Text => ink.faded(if ink.0[0] > 0.5 { 1. } else { 0.9 }),
            Role::Quiet => ink.faded(0.8),
            Role::Faint => ink.faded(0.66),
            Role::Subtle => ink.faded(0.1),
            Role::Track => ink.faded(0.2),
            Role::Line => ink.faded(0.2),
            _ => self.role(role),
        }
    }

    fn gray(&self, shade: u16, for_: Use) -> Rgba {
        let exact = || Rgba::hex(shade_of(Hue::Gray, shade));
        match (for_, shade) {
            (Use::Words | Use::LargeWords | Use::Shape, 700..) => self.text,
            (Use::Words | Use::LargeWords | Use::Shape, 500..700) => self.quiet,
            (Use::Words | Use::LargeWords, _) => self.faint,
            (Use::Shape, 300..500) => self.text.faded(0.32),
            (Use::Back | Use::Shape, 0..=50) => self.subtle,
            (Use::Back | Use::Shape, 0..300) => self.track,
            (Use::Back, 300..500) => self.text.faded(0.28),
            (Use::Back, _) => exact(),
            (Use::Line, 0..=300) => self.line,
            (Use::Line, _) => self.text.faded(0.3),
        }
    }

    fn by_night(&self, hue: Hue, shade: u16, for_: Use, on: &Surface) -> Rgba {
        let exact = Rgba::hex(shade_of(hue, shade));
        let bright = |shade| Rgba::hex(shade_of(hue, shade));
        match for_ {
            Use::Words | Use::LargeWords => match shade {
                900.. => bright(200),
                700.. => bright(300),
                600.. => bright(400),
                _ => exact,
            },
            Use::Back | Use::Shape if shade <= TINT => bright(500).faded(match shade {
                0..=50 => 0.13,
                0..=100 => 0.2,
                _ => 0.3,
            }),
            Use::Line if shade <= 300 => bright(500).faded(0.4),
            // Dark shapes on a dark page.
            Use::Shape | Use::Line if exact.contrast(on.color) < 1.7 => bright(300),
            _ => exact,
        }
    }

    /// What is behind the things in a box that is painted like this.
    pub fn behind(&self, paint: &Paint, on: &Surface) -> Surface {
        let one = |ink: Ink| self.area(ink, Use::Back, on);
        match &paint.back {
            None => *on,
            Some(Fill::Plain(ink)) => {
                let (color, own) = one(*ink);
                Surface { color, own, unknown: on.unknown && ink.opacity < 0.8 }
            }
            Some(Fill::Line { stops, .. } | Fill::Round { stops, .. } | Fill::Around { stops, .. }) => {
                let all: Vec<_> = stops.iter().map(|stop| one(stop.ink)).collect();
                if all.is_empty() {
                    return *on;
                }
                let mut color = [0., 0., 0., 1.];
                for (part, sum) in color.iter_mut().take(3).enumerate() {
                    *sum = all.iter().map(|(color, _)| color.0[part]).sum::<f32>() / all.len() as f32;
                }
                let is_solid = stops.iter().all(|stop| stop.ink.opacity >= 0.8);
                let own = all.iter().any(|(_, own)| *own);
                Surface { color: Rgba(color), own, unknown: on.unknown && !is_solid }
            }
        }
    }
}

/// Whether the design itself says that these words do not matter much.
fn is_faint(ink: Ink) -> bool {
    ink.opacity < 0.75 || matches!(ink.tone, Tone::Hue(Hue::Gray, shade) if (300..=400).contains(&shade))
}

/// Whether a box lies behind what comes after it in the same box, because it goes to all edges or shows a photo there.
pub fn is_backdrop(node: &Node) -> bool {
    let all_edges = node.place.inset.iter().all(
        |edge| matches!(edge, Some(hub_protocol::design::Length::Points(a)) if a.at(jiff::Timestamp::UNIX_EPOCH) <= 0.),
    );
    let is_full = |length: Option<hub_protocol::design::Length>| matches!(length, Some(hub_protocol::design::Length::Share(share)) if share.at(jiff::Timestamp::UNIX_EPOCH) >= 1.);
    let is_whole = all_edges || is_full(node.place.width) && is_full(node.place.height);
    node.place.floats && is_whole || node.photo.is_some()
}

/// What is behind the next thing in a box, after one that lies behind everything. `on` is what was there before.
pub fn after(scheme: &Scheme, node: &Node, on: &Surface) -> Surface {
    let mut has_photo = false;
    node.each(&mut |node| has_photo |= node.photo.is_some());
    if has_photo { Surface::photo() } else { scheme.behind(&node.paint, on) }
}

/// The steps from 50 to 950.
const SHADES: [u16; 11] = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];

fn shade_of(hue: Hue, shade: u16) -> u32 {
    let step = SHADES.iter().position(|step| *step >= shade).unwrap_or(SHADES.len() - 1);
    palette(hue)[step]
}

/// The palette of Tailwind, which models know by heart.
fn palette(hue: Hue) -> [u32; 11] {
    match hue {
        Hue::Gray => [
            0xf9fafb, 0xf3f4f6, 0xe5e7eb, 0xd1d5db, 0x9ca3af, 0x6b7280, 0x4b5563, 0x374151, 0x1f2937, 0x111827,
            0x030712,
        ],
        Hue::Red => [
            0xfef2f2, 0xfee2e2, 0xfecaca, 0xfca5a5, 0xf87171, 0xef4444, 0xdc2626, 0xb91c1c, 0x991b1b, 0x7f1d1d,
            0x450a0a,
        ],
        Hue::Orange => [
            0xfff7ed, 0xffedd5, 0xfed7aa, 0xfdba74, 0xfb923c, 0xf97316, 0xea580c, 0xc2410c, 0x9a3412, 0x7c2d12,
            0x431407,
        ],
        Hue::Amber => [
            0xfffbeb, 0xfef3c7, 0xfde68a, 0xfcd34d, 0xfbbf24, 0xf59e0b, 0xd97706, 0xb45309, 0x92400e, 0x78350f,
            0x451a03,
        ],
        Hue::Yellow => [
            0xfefce8, 0xfef9c3, 0xfef08a, 0xfde047, 0xfacc15, 0xeab308, 0xca8a04, 0xa16207, 0x854d0e, 0x713f12,
            0x422006,
        ],
        Hue::Lime => [
            0xf7fee7, 0xecfccb, 0xd9f99d, 0xbef264, 0xa3e635, 0x84cc16, 0x65a30d, 0x4d7c0f, 0x3f6212, 0x365314,
            0x1a2e05,
        ],
        Hue::Green => [
            0xf0fdf4, 0xdcfce7, 0xbbf7d0, 0x86efac, 0x4ade80, 0x22c55e, 0x16a34a, 0x15803d, 0x166534, 0x14532d,
            0x052e16,
        ],
        Hue::Emerald => [
            0xecfdf5, 0xd1fae5, 0xa7f3d0, 0x6ee7b7, 0x34d399, 0x10b981, 0x059669, 0x047857, 0x065f46, 0x064e3b,
            0x022c22,
        ],
        Hue::Teal => [
            0xf0fdfa, 0xccfbf1, 0x99f6e4, 0x5eead4, 0x2dd4bf, 0x14b8a6, 0x0d9488, 0x0f766e, 0x115e59, 0x134e4a,
            0x042f2e,
        ],
        Hue::Cyan => [
            0xecfeff, 0xcffafe, 0xa5f3fc, 0x67e8f9, 0x22d3ee, 0x06b6d4, 0x0891b2, 0x0e7490, 0x155e75, 0x164e63,
            0x083344,
        ],
        Hue::Sky => [
            0xf0f9ff, 0xe0f2fe, 0xbae6fd, 0x7dd3fc, 0x38bdf8, 0x0ea5e9, 0x0284c7, 0x0369a1, 0x075985, 0x0c4a6e,
            0x082f49,
        ],
        Hue::Blue => [
            0xeff6ff, 0xdbeafe, 0xbfdbfe, 0x93c5fd, 0x60a5fa, 0x3b82f6, 0x2563eb, 0x1d4ed8, 0x1e40af, 0x1e3a8a,
            0x172554,
        ],
        Hue::Indigo => [
            0xeef2ff, 0xe0e7ff, 0xc7d2fe, 0xa5b4fc, 0x818cf8, 0x6366f1, 0x4f46e5, 0x4338ca, 0x3730a3, 0x312e81,
            0x1e1b4b,
        ],
        Hue::Violet => [
            0xf5f3ff, 0xede9fe, 0xddd6fe, 0xc4b5fd, 0xa78bfa, 0x8b5cf6, 0x7c3aed, 0x6d28d9, 0x5b21b6, 0x4c1d95,
            0x2e1065,
        ],
        Hue::Purple => [
            0xfaf5ff, 0xf3e8ff, 0xe9d5ff, 0xd8b4fe, 0xc084fc, 0xa855f7, 0x9333ea, 0x7e22ce, 0x6b21a8, 0x581c87,
            0x3b0764,
        ],
        Hue::Fuchsia => [
            0xfdf4ff, 0xfae8ff, 0xf5d0fe, 0xf0abfc, 0xe879f9, 0xd946ef, 0xc026d3, 0xa21caf, 0x86198f, 0x701a75,
            0x4a044e,
        ],
        Hue::Pink => [
            0xfdf2f8, 0xfce7f3, 0xfbcfe8, 0xf9a8d4, 0xf472b6, 0xec4899, 0xdb2777, 0xbe185d, 0x9d174d, 0x831843,
            0x500724,
        ],
        Hue::Rose => [
            0xfff1f2, 0xffe4e6, 0xfecdd3, 0xfda4af, 0xfb7185, 0xf43f5e, 0xe11d48, 0xbe123c, 0x9f1239, 0x881337,
            0x4c0519,
        ],
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::design::Stop;

    use super::*;

    fn ink(name: &str) -> Ink {
        name.parse().unwrap()
    }

    fn filled(name: &str) -> Paint {
        Paint { back: Some(Fill::Plain(ink(name))), ..Paint::default() }
    }

    #[test]
    fn words_can_be_read_on_everything() {
        for dark in [false, true] {
            let scheme = Scheme::usual(dark);
            let page = Surface::theme(scheme.page);
            let backs = ["card", "accent", "white", "#ffee00", "#101010", "black"].map(str::to_owned);
            let hues = Hue::ALL.iter().flat_map(|hue| SHADES.map(|shade| format!("{}-{shade}", hue.name())));
            for back in backs.into_iter().chain(hues.clone()) {
                let on = scheme.behind(&filled(&back), &page);
                let words = ["text", "quiet", "white", "black", "#888888", "blue-100", "blue-900", "gray-500"];
                for words in words {
                    let seen = scheme.paint(ink(words), Use::Words, &on).over(on.color);
                    let is = seen.contrast(on.color);
                    let least = if seen.luminance() > 0.99 { 3. } else { 3.5 };
                    assert!(is >= least, "{words} on {back}, dark {dark}: {is}");
                }
            }
        }
    }

    #[test]
    fn tints_are_dark_in_the_dark_and_colorful_surfaces_stay() {
        let (day, night) = (Scheme::usual(false), Scheme::usual(true));
        let page = |scheme: &Scheme| Surface::theme(scheme.page);
        let tint = night.behind(&filled("emerald-100"), &page(&night));
        assert!(tint.color.luminance() < 0.1 && !tint.own);
        assert!(day.behind(&filled("emerald-100"), &page(&day)).color.luminance() > 0.7);
        for scheme in [&day, &night] {
            let own = scheme.behind(&filled("blue-600"), &page(scheme));
            assert!(own.own && scheme.paint(ink("white"), Use::Words, &own) == Rgba::hex(0xffffff));
            // Nobody said which color the words have.
            assert_eq!(scheme.paint(ink("same"), Use::Words, &own), Rgba::hex(0xffffff));
        }
        assert_eq!(night.paint(ink("white"), Use::Back, &page(&night)), night.card);
    }

    #[test]
    fn words_on_a_photo_keep_their_color_and_are_solid() {
        let scheme = Scheme::usual(false);
        let stop = |name: &str, at| Stop { ink: ink(name), at };
        let shade = Fill::Line { angle: 0., stops: vec![stop("black/70", 0.), stop("black/0", 1.)] };
        let on = scheme.behind(&Paint { back: Some(shade), ..Paint::default() }, &Surface::photo());
        assert!(on.unknown);
        assert_eq!(scheme.paint(ink("white/80"), Use::Words, &on), Rgba::hex(0xffffff).faded(0.95));
        assert_eq!(scheme.paint(ink("white/80"), Use::Back, &on).0[3], 0.8);
    }
}
