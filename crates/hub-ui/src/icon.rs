use std::borrow::Cow;

use gpui_kit::{
    App, AssetSource, IntoElement, Pixels, Refineable, RenderOnce, SharedString, StyleRefinement, Styled, Window,
    assets::AllAssets, px, svg,
};

/// Icons by meaning, drawn by Lucide. [`Assets`] gives them thinner lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Add,
    Back,
    Bell,
    Cake,
    Calendar,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    Clock,
    Close,
    Copy,
    Delete,
    Devices,
    Download,
    Edit,
    Error,
    Eye,
    Forward,
    Globe,
    History,
    Home,
    Info,
    Key,
    Laptop,
    Link,
    Lock,
    Moon,
    More,
    Notes,
    People,
    Person,
    Phone,
    Photos,
    Place,
    Refresh,
    Repeat,
    Search,
    Server,
    Shield,
    SignOut,
    Sparkle,
    Success,
    Undo,
    Upload,
    Warning,
}

impl Icon {
    fn lucide(self) -> &'static str {
        match self {
            Self::Add => "plus",
            Self::Back => "arrow-left",
            Self::Bell => "bell",
            Self::Cake => "cake",
            Self::Calendar => "calendar-days",
            Self::Check => "check",
            Self::ChevronDown => "chevron-down",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronRight => "chevron-right",
            Self::ChevronUp => "chevron-up",
            Self::Clock => "clock",
            Self::Close => "x",
            Self::Copy => "copy",
            Self::Delete => "trash",
            Self::Devices => "monitor-smartphone",
            Self::Download => "download",
            Self::Edit => "pencil",
            Self::Error => "circle-x",
            Self::Eye => "eye",
            Self::Forward => "arrow-right",
            Self::Globe => "globe",
            Self::History => "rotate-ccw-clock",
            Self::Home => "house",
            Self::Info => "info",
            Self::Key => "key-round",
            Self::Laptop => "laptop",
            Self::Link => "link",
            Self::Lock => "lock",
            Self::Moon => "moon",
            Self::More => "ellipsis",
            Self::Notes => "text-align-start",
            Self::People => "users",
            Self::Person => "user-round",
            Self::Phone => "smartphone",
            Self::Photos => "images",
            Self::Place => "map-pin",
            Self::Refresh => "refresh-cw",
            Self::Repeat => "repeat",
            Self::Search => "search",
            Self::Server => "server",
            Self::Shield => "shield-check",
            Self::SignOut => "log-out",
            Self::Sparkle => "sparkles",
            Self::Success => "circle-check",
            Self::Undo => "undo-2",
            Self::Upload => "upload",
            Self::Warning => "triangle-alert",
        }
    }

    pub fn size(self, size: Pixels) -> SizedIcon {
        SizedIcon { icon: self, size, style: StyleRefinement::default() }
    }
}

impl IntoElement for Icon {
    type Element = <SizedIcon as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.size(px(16.)).into_element()
    }
}

#[derive(IntoElement)]
pub struct SizedIcon {
    icon: Icon,
    size: Pixels,
    style: StyleRefinement,
}

impl Styled for SizedIcon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SizedIcon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let color = self.style.text.color.unwrap_or_else(|| window.text_style().color);
        let mut icon = svg().path(format!("icons/{}.svg", self.icon.lucide())).flex_none();
        icon.style().refine(&self.style);
        icon.size(self.size).text_color(color)
    }
}

/// Everything that is drawn from a file.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let file = AllAssets.load(path)?;
        if !path.starts_with("icons/") {
            return Ok(file);
        }
        // Lucide draws with lines of 2. Thinner ones go better with the rest.
        Ok(file.map(|svg| match str::from_utf8(&svg) {
            Ok(svg) => Cow::Owned(svg.replace(r#"stroke-width="2""#, r#"stroke-width="1.6""#).into_bytes()),
            Err(_) => svg,
        }))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

/// The app's own icon.
pub fn logo(size: Pixels) -> impl IntoElement {
    use std::sync::{Arc, LazyLock};

    use gpui_kit::{Image, ImageFormat, img};

    static LOGO: LazyLock<Arc<Image>> =
        LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("icon.svg").to_vec())));
    img(LOGO.clone()).flex_none().size(size)
}
