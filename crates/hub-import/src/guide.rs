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
        brings: "Photos and videos with their dates, places, captions, favorites and albums",
        steps: &[
            "Open Google Takeout and sign in. Only Google Photos is selected there.",
            "Choose \"Next step\", then .zip and the largest size, and create the export.",
            "Google sends an email when it is ready. That can take hours, or a day or two.",
            "Download all parts, and choose them here together. There is no need to unpack them.",
        ],
        link: Some("https://takeout.google.com/settings/takeout/custom/photos"),
        // Since 31 March 2025, apps can only read what they added themselves (photoslibrary.readonly is gone).
        note: "Google no longer lets other apps read your whole library, so this is the only way to get everything.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "google-calendar",
        name: "Google Calendar",
        brings: "All your calendars with every event",
        steps: &[
            "Open the settings of Google Calendar in a browser, on a computer.",
            "Choose \"Import & export\", then \"Export\".",
            "Choose the downloaded file here. There is no need to unpack it.",
        ],
        link: Some("https://calendar.google.com/calendar/u/0/r/settings/export"),
        note: "It only has calendars that you can change. Others can be followed by their address, under Calendar.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "whatsapp",
        name: "WhatsApp",
        brings: "Chats with their photos, videos and voice messages",
        steps: &[
            "Open the chat on your phone and tap its name.",
            "Choose \"Export chat\". On Android it is in the menu with three dots, under \"More\".",
            "Include the media, and save the file or send it to yourself.",
            "Do this for each chat you want to keep, and choose the files here together.",
        ],
        link: None,
        note: "WhatsApp only gives out the newest messages: about 10,000 with media, or 40,000 without. Export a long \
               chat both ways, and the two become one here. If somebody in a chat has turned on advanced chat privacy, \
               it cannot be exported.",
        checked: date(2026, 12, 23),
    },
    Guide {
        id: "files",
        name: "Anything else",
        brings: "Photos and videos in folders or zip files, and calendar files (.ics)",
        steps: &["Choose the files or folders here."],
        link: None,
        note: "Albums, captions and chats of other services are not read yet.",
        checked: date(2026, 12, 23),
    },
];
