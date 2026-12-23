use std::{borrow::Cow, collections::HashMap, sync::Arc};

use gpui_kit::{
    AnyElement, App, AssetSource, Global, Hsla, IntoElement, Pixels, Refineable, RenderImage, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, div, img, prelude::*, px, svg,
};
use hub_icons::Layer;

use crate::{ActiveStyle, Style};

/// Icons by meaning. `hub-icons` draws them, and says which are things in full color and which are actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Add,
    Album,
    Apart,
    Archive,
    Attach,
    Back,
    Bell,
    Book,
    Cake,
    Calendar,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    Chip,
    Clock,
    Close,
    Cloud,
    Comment,
    Compose,
    Copy,
    Delete,
    Devices,
    Disk,
    Download,
    Edit,
    Error,
    Eye,
    File,
    Folder,
    Forward,
    Globe,
    Heart,
    History,
    Home,
    Idea,
    Info,
    Key,
    Laptop,
    Link,
    Lock,
    Loved,
    Moon,
    More,
    MoreUpDown,
    Notes,
    Panel,
    People,
    Person,
    PersonAdd,
    Phone,
    Photos,
    Place,
    Play,
    Power,
    Refresh,
    Repeat,
    Reply,
    Search,
    Send,
    Server,
    Settings,
    Shield,
    SignOut,
    Smile,
    Sparkle,
    Success,
    Table,
    Undo,
    Up,
    Upload,
    Video,
    Warning,
    Window,
    /// Any other, by its name in `hub-icons`. For names that are only known while the app runs there is [`Icon::named`].
    Named(&'static str),
}

impl Icon {
    #[cfg(test)]
    const ALL: &[Self] = &[
        Self::Add,
        Self::Album,
        Self::Apart,
        Self::Archive,
        Self::Attach,
        Self::Back,
        Self::Bell,
        Self::Book,
        Self::Cake,
        Self::Calendar,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronUp,
        Self::Chip,
        Self::Clock,
        Self::Close,
        Self::Cloud,
        Self::Comment,
        Self::Compose,
        Self::Copy,
        Self::Delete,
        Self::Devices,
        Self::Disk,
        Self::Download,
        Self::Edit,
        Self::Error,
        Self::Eye,
        Self::File,
        Self::Folder,
        Self::Forward,
        Self::Globe,
        Self::Heart,
        Self::History,
        Self::Home,
        Self::Idea,
        Self::Info,
        Self::Key,
        Self::Laptop,
        Self::Link,
        Self::Lock,
        Self::Loved,
        Self::Moon,
        Self::More,
        Self::MoreUpDown,
        Self::Notes,
        Self::Panel,
        Self::People,
        Self::Person,
        Self::PersonAdd,
        Self::Phone,
        Self::Photos,
        Self::Place,
        Self::Play,
        Self::Power,
        Self::Refresh,
        Self::Repeat,
        Self::Reply,
        Self::Search,
        Self::Send,
        Self::Up,
        Self::Server,
        Self::Settings,
        Self::Shield,
        Self::SignOut,
        Self::Smile,
        Self::Sparkle,
        Self::Success,
        Self::Table,
        Self::Undo,
        Self::Upload,
        Self::Video,
        Self::Window,
        Self::Warning,
    ];

    /// For icons that are chosen while the app runs, also by other words than their name. None if nobody has drawn it.
    pub fn named(name: &str) -> Option<Self> {
        hub_icons::find(name).map(Self::Named)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Album => "album",
            Self::Apart => "apart",
            Self::Archive => "archive",
            Self::Attach => "attach",
            Self::Back => "back",
            Self::Bell => "bell",
            Self::Book => "book",
            Self::Cake => "cake",
            Self::Calendar => "calendar",
            Self::Check => "check",
            Self::ChevronDown => "chevron-down",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronRight => "chevron-right",
            Self::ChevronUp => "chevron-up",
            Self::Chip => "chip",
            Self::Clock => "recent",
            Self::Close => "close",
            Self::Cloud => "cloud",
            Self::Comment => "comment",
            Self::Compose => "compose",
            Self::Copy => "copy",
            Self::Delete => "delete",
            Self::Devices => "devices",
            Self::Disk => "disk",
            Self::Download => "download",
            Self::Edit => "edit",
            Self::Error => "error",
            Self::Eye => "eye",
            Self::File => "file",
            Self::Folder => "folder",
            Self::Forward => "forward",
            Self::Globe => "globe",
            Self::Heart => "heart-line",
            Self::History => "history",
            Self::Home => "home",
            Self::Idea => "idea",
            Self::Info => "info",
            Self::Key => "key",
            Self::Laptop => "laptop",
            Self::Link => "link",
            Self::Lock => "lock",
            Self::Loved => "heart",
            Self::Moon => "moon",
            Self::More => "more",
            Self::MoreUpDown => "more-up-down",
            Self::Notes => "notes",
            Self::Panel => "panel",
            Self::People => "people",
            Self::Person => "person",
            Self::PersonAdd => "person-add",
            Self::Phone => "phone",
            Self::Photos => "photos",
            Self::Place => "place",
            Self::Play => "play",
            Self::Power => "power",
            Self::Refresh => "refresh",
            Self::Repeat => "repeat",
            Self::Reply => "reply",
            Self::Search => "search",
            Self::Send => "send",
            Self::Up => "up",
            Self::Server => "server",
            Self::Settings => "settings",
            Self::Shield => "shield",
            Self::SignOut => "sign-out",
            Self::Smile => "smile",
            Self::Sparkle => "assistant",
            Self::Success => "success",
            Self::Table => "table",
            Self::Undo => "undo",
            Self::Upload => "upload",
            Self::Video => "video",
            Self::Window => "window",
            Self::Warning => "warning",
            Self::Named(name) => name,
        }
    }

    /// Icons are drawn for exactly this size. Those next to words are 16, and 12, 20, 24, 32 and 40 are there for other
    /// places. With only these, all icons in the app belong together.
    pub fn size(self, size: Pixels) -> SizedIcon {
        SizedIcon { icon: self, size, plain: false, style: StyleRefinement::default() }
    }
}

impl IntoElement for Icon {
    type Element = <SizedIcon as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.size(px(16.)).into_element()
    }
}

/// Things show their own colors, and actions take the color of the text with a detail in the accent color. On a ground
/// that has a color itself, both are drawn in the color of the text alone.
#[derive(IntoElement)]
pub struct SizedIcon {
    icon: Icon,
    size: Pixels,
    plain: bool,
    style: StyleRefinement,
}

impl SizedIcon {
    /// Only in the color of the text, wherever it is. For icons on a photo, where nothing tells them what is behind them.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
}

impl Styled for SizedIcon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// How an icon is colored.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    /// In the colors of the thing.
    Own,
    /// Lines in the color of the text, details in this one.
    Two(Hsla),
    One,
}

impl Look {
    /// `ink` is the color of the text there, which tells what kind of place it is.
    fn of(is_thing: bool, ink: Hsla, style: &Style) -> Self {
        let c = &style.colors;
        // Text on the ground of the window is dark by day and light by night. Any other is on something with a color.
        let is_on_ground = if style.dark { ink.l > 0.4 } else { ink.l < 0.8 };
        let is_enabled = ink != c.text_disabled && ink.a > 0.3;
        let is_quiet = ink.s < 0.3 || ink == c.accent_text;
        match is_thing {
            _ if !is_on_ground || !is_enabled => Self::One,
            true => Self::Own,
            false if is_quiet => Self::Two(c.accent_text),
            false => Self::One,
        }
    }
}

impl RenderOnce for SizedIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { icon, size, plain, mut style } = self;
        let ink = style.text.color.take().unwrap_or_else(|| window.text_style().color);
        let scale = window.scale_factor();
        let pixels = (f32::from(size) * scale).round() as u32;
        let (name, is_thing) = (icon.name(), hub_icons::is_thing(icon.name()));
        let look = if plain { Look::One } else { Look::of(is_thing, ink, &cx.style()) };
        // Exactly as many pixels as it was drawn for, even where the size would end between two.
        let exact = px(pixels as f32 / scale);
        let part = |layer, color| {
            svg().path(path(name, pixels, layer)).absolute().inset_0().size(exact).text_color(color).into_any_element()
        };
        let parts: Vec<AnyElement> = match look {
            _ if pixels == 0 => Vec::new(),
            Look::Own => painted(name, pixels, || hub_icons::svg(name, pixels, Layer::Colors), cx)
                .map(|image| img(image).size(exact).into_any_element())
                .into_iter()
                .collect(),
            Look::Two(accent) => vec![part(Layer::Ink, ink), part(Layer::Accent, accent)],
            Look::One => vec![part(Layer::Shape, ink)],
        };
        let mut place = div().flex_none().relative();
        place.style().refine(&style);
        place.size(size).children(parts)
    }
}

/// What was painted already. It stays, because an app only shows so many icons in so many sizes.
#[derive(Default)]
struct Painted(HashMap<(&'static str, u32), Arc<RenderImage>>);

impl Global for Painted {}

/// A thing in its own colors. It is painted at once, so that it never appears later than what is around it.
pub(crate) fn painted(
    name: &'static str,
    pixels: u32,
    draw: impl FnOnce() -> Option<String>,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx.default_global::<Painted>().0.get(&(name, pixels)) {
        return Some(image.clone());
    }
    let svg = draw()?;
    let image = match cx.svg_renderer().render_single_frame(svg.as_bytes(), 1.) {
        Ok(image) => image,
        Err(error) => {
            tracing::error!(name, %error, "an icon cannot be painted");
            return None;
        }
    };
    cx.default_global::<Painted>().0.insert((name, pixels), image.clone());
    Some(image)
}

/// Where [`Assets`] finds a part of an icon.
fn path(name: &str, pixels: u32, layer: Layer) -> SharedString {
    let layer = match layer {
        Layer::Ink => "ink",
        Layer::Accent => "accent",
        Layer::Shape | Layer::Colors => "shape",
    };
    format!("icons/{layer}/{pixels}/{name}.svg").into()
}

/// Everything that is drawn from a file. Besides the paths of [`path`] there is `icons/<name>.svg`, which the controls of
/// others ask for: an icon in one color, for any size.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        // Words in drawings are written with these. gpui asks for the two that Zed has, and gets ours.
        if path.starts_with("fonts/") {
            return Ok(Some(Cow::Borrowed(crate::style::drawn_font(path.contains("Lilex")))));
        }
        let Some(path) = path.strip_prefix("icons/").and_then(|path| path.strip_suffix(".svg")) else {
            return Ok(None);
        };
        let parts: Vec<_> = path.split('/').collect();
        let svg = match parts.as_slice() {
            [layer, pixels, name] => {
                let layer = match *layer {
                    "ink" => Layer::Ink,
                    "accent" => Layer::Accent,
                    _ => Layer::Shape,
                };
                hub_icons::svg(name, pixels.parse()?, layer)
            }
            [name] => hub_icons::svg(name, 24, Layer::Shape),
            _ => None,
        };
        Ok(svg.map(|svg| Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Ok(hub_icons::names().map(|name| format!("icons/{name}.svg").into()).collect())
    }
}

/// The app's own icon.
#[derive(IntoElement)]
struct Logo(Pixels);

impl RenderOnce for Logo {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scale = window.scale_factor();
        let pixels = (f32::from(self.0) * scale).round().max(1.) as u32;
        let image = painted("homehub", pixels, || hub_icons::svg("homehub", pixels, Layer::Colors), cx)
            .map(|image| img(image).size(px(pixels as f32 / scale)));
        div().flex_none().size(self.0).children(image)
    }
}

/// The app's own icon.
pub fn logo(size: Pixels) -> impl IntoElement {
    Logo(size)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{rgb, white};

    use super::*;
    use crate::{Platform, system::Accent};

    #[test]
    fn colors_go_by_the_ground() {
        for dark in [false, true] {
            let style = Style::new(Platform::Windows, dark, Accent::from_one(rgb(0x0067c0).into()), &[]);
            let c = &style.colors;
            for ink in [c.text, c.text_secondary, c.text_tertiary, c.accent_text] {
                assert_eq!(Look::of(true, ink, &style), Look::Own, "{ink:?}, dark: {dark}");
                assert_eq!(Look::of(false, ink, &style), Look::Two(c.accent_text), "{ink:?}, dark: {dark}");
            }
            for ink in [c.on_accent, c.text_disabled] {
                assert_eq!(Look::of(true, ink, &style), Look::One, "{ink:?}, dark: {dark}");
            }
        }
        assert_eq!(
            Look::of(true, white(), &Style::new(Platform::Windows, false, Accent::from_one(rgb(0x0067c0).into()), &[])),
            Look::One
        );
    }

    #[test]
    fn everything_has_an_icon() {
        for icon in Icon::ALL {
            assert!(hub_icons::find(icon.name()).is_some(), "nobody has drawn {icon:?}");
        }
    }
}
