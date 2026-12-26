//! Programs of the AI that run on the device of whoever looks: games, simulations, 3D, sound and whatever else a web page
//! can be.
//!
//! Nobody has read such a program, and what it shows can come from an email or a website. So it runs in a web engine, in
//! a page that is alone in the world. This crate makes that page and decides what it may do. It doesn't run anything:
//! `hub-browser` does that with an installed browser, and `hub-webview` with the engine of Windows.
//!
//! What keeps a program in, from the inside to the outside. Each of these would be enough for almost everything:
//!
//! - The page belongs to no website ([`policy`]: `sandbox`), so there is nothing to remember, no other page to talk to,
//!   and no window to open.
//! - It may load nothing but what is written into it and what [`ADDRESS`] has ([`policy`]). Whoever runs it answers for
//!   that address and refuses every other one.
//! - The engine has no way to the internet or to devices at home: every connection has to go through a proxy that leads
//!   nowhere. That also holds for what a policy forgets.
//! - Calls between browsers, which go around such a proxy, are off in the engine, and the page has no way to start one
//!   ([`FIRST`]).
//! - Camera, microphone, place, clipboard and everything else that asks people for permission is off ([`PERMISSIONS`]).
//!
//! The only way out is [`Said`], and there is little to say. A program can't make up what it does outside: it can only
//! name one of the acts that it was given, and the app does that the same way as if somebody had pressed a button.

mod imports;

use std::collections::BTreeMap;

use hub_design::{Rgba, Scheme};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use imports::{Import, imports};

/// Where the page is, as far as it knows. No network has such an address.
pub const ADDRESS: &str = "https://program.invalid/";
/// Below this are libraries, by [`Import::name`] with its version.
pub const LIBRARIES: &str = "https://program.invalid/library/";
/// Below this are the files of [`FONTS`].
pub const LETTERS: &str = "https://program.invalid/letters/";
/// Below this are photos and files of the family that it was given, by their ids.
pub const FILES: &str = "https://program.invalid/files/";
/// The font of the app, by weight.
pub const FONTS: [(u16, &str); 4] =
    [(400, "Inter-Regular.ttf"), (500, "Inter-Medium.ttf"), (600, "Inter-SemiBold.ttf"), (700, "Inter-Bold.ttf")];

/// The header `Permissions-Policy` of the page.
pub const PERMISSIONS: &str = "accelerometer=(), ambient-light-sensor=(), attribution-reporting=(), bluetooth=(), \
    browsing-topics=(), camera=(), clipboard-read=(), clipboard-write=(), compute-pressure=(), display-capture=(), \
    encrypted-media=(), geolocation=(), gyroscope=(), hid=(), idle-detection=(), keyboard-map=(), local-fonts=(), \
    magnetometer=(), microphone=(), midi=(), otp-credentials=(), payment=(), picture-in-picture=(), \
    publickey-credentials-get=(), screen-wake-lock=(), serial=(), storage-access=(), usb=(), window-management=(), \
    xr-spatial-tracking=()";

/// The header `Content-Security-Policy` of the page.
pub fn policy() -> String {
    // `eval` and WebAssembly are fine: code that a program makes can do no more than the program.
    format!(
        "sandbox allow-scripts allow-pointer-lock; default-src 'none'; \
         script-src 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' blob: data: {LIBRARIES}; \
         style-src 'unsafe-inline'; img-src blob: data: {FILES}; media-src blob: data: {FILES}; \
         font-src data: {LETTERS}; worker-src blob: data:; connect-src blob: data: {FILES}; form-action 'none'; \
         base-uri 'none'; webrtc 'block'"
    )
}

/// Runs first in the page and in every frame that it makes. Calls between browsers look for ways around a proxy, and no
/// policy that browsers know keeps them in.
pub const FIRST: &str = "for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'WebTransport']) \
    delete globalThis[name];";

/// All headers of the page.
pub fn headers() -> [(&'static str, String); 6] {
    [
        ("Content-Type", "text/html; charset=utf-8".into()),
        ("Content-Security-Policy", policy()),
        ("Permissions-Policy", PERMISSIONS.into()),
        ("Referrer-Policy", "no-referrer".into()),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Cache-Control", "no-store".into()),
    ]
}

/// Whether there can be anything for the page at this address.
pub fn is_ours(address: &str) -> bool {
    [LIBRARIES, LETTERS, FILES].iter().any(|place| address.starts_with(place))
}

/// The headers of a file next to the page. To the browser, the page is a stranger to its own address.
pub fn headers_of_file(address: &str, file: &[u8]) -> [(&'static str, String); 4] {
    let kind = if address.starts_with(LETTERS) {
        "font/ttf"
    } else if address.starts_with(FILES) {
        kind_of(file)
    } else {
        "text/javascript; charset=utf-8"
    };
    [
        ("Content-Type", kind.into()),
        ("Access-Control-Allow-Origin", "*".into()),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Cache-Control", "no-store".into()),
    ]
}

/// What browsers call a file with this in it, of those that they show or play.
fn kind_of(file: &[u8]) -> &'static str {
    let has = |at: usize, bytes: &[u8]| file.get(at..).is_some_and(|rest| rest.starts_with(bytes));
    let begins = &file[..file.len().min(400)];
    match () {
        () if has(0, b"\xff\xd8\xff") => "image/jpeg",
        () if has(0, b"\x89PNG") => "image/png",
        () if has(0, b"GIF8") => "image/gif",
        () if has(0, b"RIFF") && has(8, b"WEBP") => "image/webp",
        () if has(0, b"RIFF") && has(8, b"WAVE") => "audio/wav",
        () if has(4, b"ftypavif") => "image/avif",
        () if has(4, b"ftypM4A") => "audio/mp4",
        () if has(4, b"ftyp") => "video/mp4",
        () if has(0, b"\x1a\x45\xdf\xa3") => "video/webm",
        () if has(0, b"OggS") => "audio/ogg",
        () if has(0, b"fLaC") => "audio/flac",
        () if has(0, b"ID3") || file.first() == Some(&0xff) && file.get(1).is_some_and(|byte| byte & 0xe0 == 0xe0) => {
            "audio/mpeg"
        }
        () if begins.windows(4).any(|word| word == b"<svg") => "image/svg+xml",
        () => "application/octet-stream",
    }
}

/// What a program finds when it begins.
#[derive(Debug, Clone, Default)]
pub struct Begin {
    /// The HTML of the program, with its scripts and styles in it.
    pub page: String,
    pub data: Value,
    /// What it kept the last time.
    pub kept: Value,
    /// The names of what it can do outside.
    pub acts: Vec<String>,
    /// Where each library is that it imports, below [`LIBRARIES`].
    pub libraries: BTreeMap<String, String>,
    /// The ids of the photos and files that it was given, which it finds below [`FILES`].
    pub files: Vec<String>,
    pub theme: Theme,
    /// It has no height of its own, and says how tall it is with [`Said::Tall`].
    pub is_tall: bool,
}

/// How the app looks right now, so that a program can look the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub dark: bool,
    /// Whoever looks wants no animations.
    pub still: bool,
    /// How large text is, in points.
    pub size: f32,
    /// By name, such as `text` and `accent`, as CSS writes them.
    pub colors: BTreeMap<String, String>,
}

impl Theme {
    /// The colors have the names that they have in designs, such as `bg-card`.
    pub fn new(scheme: &Scheme, size: f32, still: bool) -> Self {
        // What is behind the page is not there for it, so it has to be solid.
        let ground = scheme.card.over(scheme.page);
        let solid = |color: Rgba| color.over(ground);
        let colors = [
            ("text", scheme.text),
            ("quiet", scheme.quiet),
            ("faint", scheme.faint),
            ("accent", scheme.accent),
            ("on-accent", scheme.on_accent),
            ("accent-text", scheme.accent_text),
            ("selected", scheme.selected),
            ("page", scheme.page),
            // What it lies on, which a program may change for itself.
            ("ground", ground),
            ("card", ground),
            ("subtle", scheme.subtle),
            ("track", scheme.track),
            ("line", scheme.line),
            ("critical", scheme.critical),
        ];
        let colors = colors.map(|(name, color)| (name.to_owned(), written_out(solid(color)))).into();
        Self { dark: scheme.dark, still, size, colors }
    }

    fn css(&self) -> String {
        let colors = self.colors.iter().filter(|(_, color)| is_color(color));
        let colors: String = colors.map(|(name, color)| format!("--{name}:{color};")).collect();
        let (scheme, hover) = if self.dark { ("dark", "--hover:1.15;") } else { ("light", "") };
        format!(":root{{color-scheme:{scheme};font-size:{}px;{hover}{colors}}}", self.size)
    }
}

/// As CSS writes it, and as three.js and others read it.
fn written_out(color: Rgba) -> String {
    let [r, g, b, _] = color.0.map(|part| (part * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn is_color(text: &str) -> bool {
    text.chars().all(|letter| letter.is_ascii_alphanumeric() || " #(),.%/".contains(letter))
}

/// Something the page is told while it runs, with [`Tell::script`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "tell", rename_all = "snake_case")]
pub enum Tell {
    Data {
        data: Value,
        /// Where its photos and files are now, see [`addresses`].
        files: Vec<String>,
    },
    Theme {
        theme: Theme,
        css: String,
    },
    /// What came of an act, by the number that the page gave it.
    Done {
        number: u64,
        ok: bool,
        said: Option<String>,
    },
    /// Asks whether it is still there. It answers with [`Said::Here`].
    Ask {
        number: u64,
    },
}

impl Tell {
    pub fn theme(theme: Theme) -> Self {
        Self::Theme { css: theme.css(), theme }
    }

    /// JavaScript for the page.
    pub fn script(&self) -> String {
        format!("__hear({})", written(self))
    }
}

/// Something the page says. All of it can be a lie, so nothing here may be taken for the word of a person.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
pub enum Said {
    /// It has begun.
    Ready,
    /// It wants to do one of the acts that it was given.
    Act {
        number: u64,
        name: String,
        #[serde(default)]
        values: Map<String, Value>,
    },
    /// What it wants to find again the next time.
    Keep {
        value: Value,
    },
    /// Something in it does not work.
    Broke {
        problem: String,
    },
    /// A line for whoever writes it.
    Note {
        text: String,
    },
    /// How tall everything in it is, in points.
    Tall {
        height: f32,
    },
    Here {
        number: u64,
    },
    /// What the pointer is over.
    Under(Under),
}

/// What the pointer is over in a page.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Under {
    /// As CSS calls it, such as `pointer`.
    pub cursor: String,
    /// Whether something there can be scrolled further up.
    pub up: bool,
    pub down: bool,
    /// Whether the page does something of its own with the wheel, such as coming closer to a scene.
    pub turns: bool,
}

/// Longer than this is nothing that a program has to say.
const LONGEST: usize = 256 * 1024;

impl Said {
    /// Nothing if a page says something that makes no sense.
    pub fn read(text: &str) -> Option<Self> {
        if text.len() > LONGEST { None } else { serde_json::from_str(text).ok() }
    }
}

/// JSON that can stand inside of a script in HTML.
fn written(value: &impl Serialize) -> String {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "null".into());
    // Only texts can have these in them. The last two end a line in older JavaScript.
    text.replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

/// Where a program finds these photos and files.
pub fn addresses<T: std::fmt::Display>(files: &[T]) -> Vec<String> {
    files.iter().map(|id| format!("{FILES}{id}")).collect()
}

/// The whole page.
pub fn document(begin: &Begin) -> String {
    let imports: BTreeMap<_, _> =
        begin.libraries.iter().map(|(name, place)| (name, format!("{LIBRARIES}{place}"))).collect();
    let (style, theme, bridge) = (include_str!("page.css"), begin.theme.css(), include_str!("bridge.js").trim());
    // How many lines there are above the program.
    let above: usize = [style, &theme, bridge].iter().map(|text| text.matches('\n').count()).sum();
    let begins = json!({
        "data": begin.data, "files": addresses(&begin.files), "kept": begin.kept, "acts": begin.acts,
        "theme": begin.theme, "above": above,
    });
    let faces: String = FONTS
        .iter()
        .map(|(weight, file)| {
            format!("@font-face{{font-family:Inter;font-weight:{weight};src:url({LETTERS}{file});font-display:block}}")
        })
        .collect();
    // An import map only counts before the first script that imports something.
    format!(
        "<!doctype html><html{}><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1,user-scalable=no\">\
         <style>{faces}{style}</style><style id=\"__theme\">{theme}</style>\
         <script type=\"importmap\">{}</script>\
         <script>({bridge})({})</script></head><body>{}</body></html>",
        if begin.is_tall { " class=\"as-tall-as-needed\"" } else { "" },
        written(&json!({ "imports": imports })),
        written(&begins),
        begin.page,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_cannot_leave_its_script() {
        let begin = Begin { data: json!("</script><script>alert(1)</script>"), ..Begin::default() };
        let page = document(&begin);
        assert!(!page.contains("alert(1)</script>"), "{page}");
        assert!(page.contains(r"\u003c/script>\u003cscript>alert(1)"));
    }

    #[test]
    fn a_page_can_only_say_what_there_is_to_say() {
        let said = Said::read(r#"{"say":"act","number":1,"name":"save","values":{"score":3}}"#);
        assert!(matches!(said, Some(Said::Act { name, .. }) if name == "save"));
        assert_eq!(Said::read(r#"{"say":"open","address":"https://example.com"}"#), None);
        assert_eq!(Said::read("not even JSON"), None);
    }

    #[test]
    fn a_file_is_what_is_in_it() {
        let files: [(&[u8], &str); 5] = [
            (b"\xff\xd8\xff\xe0", "image/jpeg"),
            (b"\0\0\0\x20ftypisom", "video/mp4"),
            (b"\xff\xfb\x90", "audio/mpeg"),
            (b"<?xml version=\"1.0\"?><svg>", "image/svg+xml"),
            (b"lat,lon", "application/octet-stream"),
        ];
        for (file, kind) in files {
            assert_eq!(kind_of(file), kind);
        }
    }

    #[test]
    fn colors_are_solid() {
        let theme = Theme::new(&Scheme::usual(false), 14., false);
        for (name, color) in &theme.colors {
            assert!(color.len() == 7 && is_color(color), "{name} is {color}");
        }
    }

    #[test]
    fn colors_are_only_colors() {
        let colors = [("text", "#123456"), ("card", "red;} body{background:url(x)")];
        let colors = colors.map(|(name, color)| (name.to_owned(), color.to_owned())).into();
        assert_eq!(
            Theme { size: 14., colors, ..Theme::default() }.css(),
            ":root{color-scheme:light;font-size:14px;--text:#123456;}"
        );
    }
}
