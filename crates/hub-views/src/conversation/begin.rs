//! What a chat can begin with: things to ask for with a tap, and what goes along with a message.

/// What the largest models accept. Larger pictures go along as files.
pub const LARGEST_PICTURE: u64 = 5_000_000;

/// Something to ask for with a tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Starter {
    pub name: &'static str,
    /// What the message says then.
    pub words: &'static str,
    /// The name of an icon of `hub-icons`.
    pub icon: &'static str,
}

const fn starter(icon: &'static str, name: &'static str, words: &'static str) -> Starter {
    Starter { name, words, icon }
}

/// For a chat that belongs to no project.
pub const STARTERS: [Starter; 3] = [
    starter("table", "Make a shopping list", "Make a shopping list that everyone at home can add to"),
    starter("calendar", "Plan the weekend", "What should we do this weekend?"),
    starter("idea", "What can you do?", "What can you do for us?"),
];

/// For a project with an empty folder.
pub const STARTERS_IN_EMPTY_FOLDER: [Starter; 4] = [
    starter("globe", "Web page", "Make a beautiful web page. Ask me first what it's about and who it's for."),
    starter("play", "Game", "Make a small game that we can play here. Suggest three ideas first."),
    starter("settings", "Tool", "Make a small program that saves me time. Ask me which tasks I repeat often."),
    starter("gift", "Surprise me", "Make something small and fun that I wouldn't expect, and show it to me."),
];

/// For a project with files in its folder.
pub const STARTERS_IN_FOLDER: [Starter; 4] = [
    starter("book", "Explain this project", "Explain what this project does, how it's built and how to run it."),
    starter("play", "Run it", "Run this project, and tell me how to open it."),
    starter(
        "search",
        "Find bugs",
        "Look for bugs in this project. Show me the most important ones before you change anything.",
    ),
    starter(
        "idea",
        "Suggest improvements",
        "What would improve this project most? Suggest a few things, the best one first.",
    ),
];

/// The media type of a picture that models can look at, by its name. Everything else goes along as a file.
pub fn picture_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Whether it goes into the message itself.
pub fn is_picture(name: &str, size: u64) -> bool {
    picture_type(name).is_some() && size <= LARGEST_PICTURE
}
