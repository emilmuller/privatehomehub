use gpui_kit::{
    App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, StyleRefinement, Styled, Window, div, px, svg,
};

use crate::ActiveStyle;

/// Icons by meaning. Windows draws them with its own icon font, the others with Lucide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Add,
    Back,
    Calendar,
    Check,
    ChevronDown,
    ChevronUp,
    Copy,
    Devices,
    Error,
    Forward,
    Globe,
    History,
    Home,
    Info,
    Key,
    Laptop,
    Link,
    Lock,
    People,
    Person,
    Phone,
    Photos,
    Refresh,
    Server,
    Shield,
    SignOut,
    Success,
    Undo,
    Warning,
}

impl Icon {
    fn lucide(self) -> &'static str {
        match self {
            Self::Add => "plus",
            Self::Back => "arrow-left",
            Self::Calendar => "calendar-days",
            Self::Check => "check",
            Self::ChevronDown => "chevron-down",
            Self::ChevronUp => "chevron-up",
            Self::Copy => "copy",
            Self::Devices => "monitor-smartphone",
            Self::Error => "circle-x",
            Self::Forward => "arrow-right",
            Self::Globe => "globe",
            Self::History => "rotate-ccw-clock",
            Self::Home => "house",
            Self::Info => "info",
            Self::Key => "key-round",
            Self::Laptop => "laptop",
            Self::Link => "link",
            Self::Lock => "lock",
            Self::People => "users",
            Self::Person => "user-round",
            Self::Phone => "smartphone",
            Self::Photos => "images",
            Self::Refresh => "refresh-cw",
            Self::Server => "server",
            Self::Shield => "shield-check",
            Self::SignOut => "log-out",
            Self::Success => "circle-check",
            Self::Undo => "undo-2",
            Self::Warning => "triangle-alert",
        }
    }

    /// The character in Segoe Fluent Icons.
    fn fluent(self) -> char {
        match self {
            Self::Add => '\u{e710}',
            Self::Back => '\u{e72b}',
            Self::Calendar => '\u{e787}',
            Self::Check => '\u{e73e}',
            Self::ChevronDown => '\u{e70d}',
            Self::ChevronUp => '\u{e70e}',
            Self::Copy => '\u{e8c8}',
            Self::Devices => '\u{e772}',
            Self::Error => '\u{ea39}',
            Self::Forward => '\u{e72a}',
            Self::Globe => '\u{e774}',
            Self::History => '\u{e81c}',
            Self::Home => '\u{e80f}',
            Self::Info => '\u{e946}',
            Self::Key => '\u{e8d7}',
            Self::Laptop => '\u{e7f8}',
            Self::Link => '\u{e71b}',
            Self::Lock => '\u{e72e}',
            Self::People => '\u{e716}',
            Self::Person => '\u{e77b}',
            Self::Phone => '\u{e8ea}',
            Self::Photos => '\u{e8b9}',
            Self::Refresh => '\u{e72c}',
            Self::Server => '\u{e977}',
            Self::Shield => '\u{ea18}',
            Self::SignOut => '\u{f3b1}',
            Self::Success => '\u{e930}',
            Self::Undo => '\u{e7a7}',
            Self::Warning => '\u{e7ba}',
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.style.text.color.unwrap_or_else(|| window.text_style().color);
        let holder = div().flex().flex_none().items_center().justify_center().size(self.size);
        match cx.style().icon_font.clone() {
            Some(font) => holder
                .font_family(font)
                .text_size(self.size)
                .line_height(self.size)
                .text_color(color)
                .child(SharedString::from(self.icon.fluent().to_string())),
            None => {
                holder.child(svg().path(format!("icons/{}.svg", self.icon.lucide())).size(self.size).text_color(color))
            }
        }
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
