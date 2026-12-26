//! How much the AI does without being asked, in words.

use hub_protocol::ai::{Area, Autonomy};

pub const LEVELS: [Autonomy; 4] =
    [Autonomy::OnlyWhenAsked, Autonomy::Suggests, Autonomy::HelpsOut, Autonomy::WorksFreely];

pub fn name(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Only when asked",
        Autonomy::Suggests => "Suggests",
        Autonomy::HelpsOut => "Helps out",
        Autonomy::WorksFreely => "Works freely",
    }
}

pub fn about(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Does nothing until someone asks",
        Autonomy::Suggests => "Suggests one thing a day at most, and changes nothing before you accept",
        Autonomy::HelpsOut => "Adds things and fills in what's missing a few times a day, and tells you about it",
        Autonomy::WorksFreely => "Can also edit what's already there, day and night. You can undo every change",
    }
}

/// The same for what everyone at home shares.
pub fn about_shared(level: Autonomy) -> String {
    match level {
        Autonomy::OnlyWhenAsked => about(level).into(),
        _ => format!("{}. Also reads new posts and notes right away", about(level)),
    }
}

pub fn area(area: Area) -> &'static str {
    match area {
        Area::Plans => "Calendars and lists",
        Area::Files => "Files and albums",
        Area::Mail => "Email folders and drafts",
        Area::Messages => "Questions to people at home",
        Area::Devices => "Lights and devices",
    }
}
