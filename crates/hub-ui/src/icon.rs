use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use gpui_kit::{
    App, AssetSource, IntoElement, Pixels, Refineable, RenderOnce, SharedString, StyleRefinement, Styled, Window,
    assets::AllAssets, px, svg,
};

/// Icons by meaning, drawn by Lucide. [`Assets`] gives them thinner lines, and fills the ones that end in `.filled`.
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
    /// Any other, by the name that Lucide gives it. Made with [`Icon::named`].
    Named(&'static str),
}

impl Icon {
    /// For icons that are chosen while the app runs. None if nobody has drawn it.
    pub fn named(name: &str) -> Option<Self> {
        static KNOWN: LazyLock<Mutex<HashMap<String, Option<Icon>>>> = LazyLock::new(Mutex::default);
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(icon) = known.get(name) {
            return *icon;
        }
        let exists = AllAssets.load(&format!("icons/{name}.svg")).is_ok_and(|file| file.is_some());
        // There are only so many files, so this does not grow forever.
        let icon = exists.then(|| Self::Named(Box::leak(name.to_owned().into_boxed_str())));
        known.insert(name.to_owned(), icon);
        icon
    }

    fn lucide(self) -> &'static str {
        match self {
            Self::Add => "plus",
            Self::Album => "library-big",
            Self::Apart => "square-arrow-out-up-right",
            Self::Archive => "archive",
            Self::Attach => "image",
            Self::Back => "arrow-left",
            Self::Bell => "bell",
            Self::Book => "book-open",
            Self::Cake => "cake",
            Self::Calendar => "calendar-days",
            Self::Check => "check",
            Self::ChevronDown => "chevron-down",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronRight => "chevron-right",
            Self::ChevronUp => "chevron-up",
            Self::Chip => "cpu",
            Self::Clock => "clock",
            Self::Close => "x",
            Self::Cloud => "cloud",
            Self::Comment => "message-circle",
            Self::Compose => "square-pen",
            Self::Copy => "copy",
            Self::Delete => "trash",
            Self::Devices => "monitor-smartphone",
            Self::Disk => "hard-drive",
            Self::Download => "download",
            Self::Edit => "pencil",
            Self::Error => "circle-x",
            Self::Eye => "eye",
            Self::File => "file",
            Self::Folder => "folder",
            Self::Forward => "arrow-right",
            Self::Globe => "globe",
            Self::Heart => "heart",
            Self::History => "rotate-ccw-clock",
            Self::Home => "house",
            Self::Idea => "lightbulb",
            Self::Info => "info",
            Self::Key => "key-round",
            Self::Laptop => "laptop",
            Self::Link => "link",
            Self::Lock => "lock",
            Self::Loved => "heart.filled",
            Self::Moon => "moon",
            Self::More => "ellipsis",
            Self::MoreUpDown => "chevrons-up-down",
            Self::Notes => "text-align-start",
            Self::Panel => "panel-left",
            Self::People => "users",
            Self::Person => "user-round",
            Self::PersonAdd => "user-round-plus",
            Self::Phone => "smartphone",
            Self::Photos => "images",
            Self::Place => "map-pin",
            Self::Play => "play.filled",
            Self::Power => "power",
            Self::Refresh => "refresh-cw",
            Self::Repeat => "repeat",
            Self::Reply => "reply",
            Self::Search => "search",
            Self::Send => "send-horizontal",
            Self::Up => "arrow-up",
            Self::Server => "server",
            Self::Settings => "settings",
            Self::Shield => "shield-check",
            Self::SignOut => "log-out",
            Self::Smile => "face-slightly-smiling",
            Self::Sparkle => "sparkles",
            Self::Success => "circle-check",
            Self::Table => "table-2",
            Self::Undo => "undo-2",
            Self::Upload => "upload",
            Self::Video => "video",
            Self::Window => "app-window",
            Self::Warning => "triangle-alert",
            Self::Named(name) => name,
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
        let filled = path.ends_with(".filled.svg");
        let file = AllAssets.load(&path.replace(".filled.svg", ".svg"))?;
        if !path.starts_with("icons/") {
            return Ok(file);
        }
        // Lucide draws with lines of 2. Thinner ones go better with the rest.
        Ok(file.map(|svg| match str::from_utf8(&svg) {
            Ok(svg) => {
                let mut svg = svg.replace(r#"stroke-width="2""#, r#"stroke-width="1.6""#);
                if filled {
                    svg = svg.replacen(r#"fill="none""#, r#"fill="currentColor""#, 1);
                }
                Cow::Owned(svg.into_bytes())
            }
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
