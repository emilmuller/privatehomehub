//! What a list can be narrowed down to with a click. The hub understands the same in the words of a search.

use hub_ui::Icon;

use crate::ENVELOPE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Filter {
    Unread,
    Flagged,
    Files,
    Week,
    Month,
    Year,
    Older,
}

impl Filter {
    pub const ALL: [Self; 7] =
        [Self::Unread, Self::Flagged, Self::Files, Self::Week, Self::Month, Self::Year, Self::Older];

    pub fn name(self) -> &'static str {
        match self {
            Self::Unread => "Unread",
            Self::Flagged => "Flagged",
            Self::Files => "Has attachments",
            Self::Week => "Last 7 days",
            Self::Month => "Last month",
            Self::Year => "Last year",
            Self::Older => "Older than a year",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Unread => ENVELOPE,
            Self::Flagged => Icon::Named("flag-it"),
            Self::Files => Icon::Attach,
            Self::Week | Self::Month | Self::Year | Self::Older => Icon::Calendar,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Unread => "is:unread",
            Self::Flagged => "is:flagged",
            Self::Files => "has:attachment",
            Self::Week => "newer_than:7d",
            Self::Month => "newer_than:1m",
            Self::Year => "newer_than:1y",
            Self::Older => "older_than:1y",
        }
    }

    /// Only one of these at a time makes sense.
    pub fn is_time(self) -> bool {
        self >= Self::Week
    }
}
