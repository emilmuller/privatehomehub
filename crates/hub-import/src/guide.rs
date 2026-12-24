//! How people get their things out of other services. The rules change, so every guide says when it was checked.

use jiff::civil::{Date, date};

/// In the words of whoever has never done it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guide {
    pub id: &'static str,
    pub name: &'static str,
    pub brings: &'static str,
    pub steps: &'static [&'static str],
    /// Where the first step happens.
    pub link: Option<&'static str>,
    /// What is good to know before.
    pub note: &'static str,
    pub checked: Date,
}

pub const GUIDES: [Guide; 4] = [
    Guide {
        id: "google-photos",
        name: "Google Photos",
        brings: "Photos and videos with their dates, locations, captions, favorites and albums",
        steps: &[
            "Open Google Takeout and sign in. Only Google Photos is selected.",
            "Select \"Next step\", then .zip and the largest size, and create the export.",
            "Google sends an email when the export is ready. This can take hours, or up to two days.",
            "Download all parts, and select them here together. You don't need to unzip them.",
        ],
        link: Some("https://takeout.google.com/settings/takeout/custom/photos"),
        // Since 31 March 2025, apps can only read what they added themselves (photoslibrary.readonly is gone).
        note: "Google no longer gives other apps access to your whole library, so this is the only way to import \
               everything.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "google-calendar",
        name: "Google Calendar",
        brings: "All your calendars and events",
        steps: &[
            "Open the settings of Google Calendar in a browser, on a computer.",
            "Choose \"Import & export\", then \"Export\".",
            "Select the downloaded file here. You don't need to unzip it.",
        ],
        link: Some("https://calendar.google.com/calendar/u/0/r/settings/export"),
        note: "The export only includes calendars that you can edit. To add others, use their address under Calendar.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "whatsapp",
        name: "WhatsApp",
        brings: "Chats with photos, videos and voice messages",
        steps: &[
            "Open the chat on your phone and tap its name.",
            "Select \"Export chat\". On Android it's in the menu with three dots, under \"More\".",
            "Include media, and save the file or send it to yourself.",
            "Repeat this for each chat, and select the files here together.",
        ],
        link: None,
        note: "WhatsApp only exports the newest messages: about 10,000 with media, or 40,000 without. Export a long \
               chat both ways, and the hub merges them. Chats with advanced chat privacy turned on can't be exported.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "files",
        name: "Other files",
        brings: "Photos and videos in folders or zip files, and calendar files (.ics)",
        steps: &["Select the files or folders here."],
        link: None,
        note: "Albums, captions and chats from other services aren't supported yet.",
        checked: date(2026, 12, 23),
    },
];
