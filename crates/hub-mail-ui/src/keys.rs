//! The keys of the page. The letters are those that people know from Gmail.

use gpui_kit::{App, Global, KeyBinding, Window, actions};
use hub_ui::{Shortcuts, main_key, show_shortcuts};

actions!(
    mail,
    [
        Next,
        Before,
        Archive,
        Trash,
        Erase,
        Begin,
        Spam,
        Answer,
        AnswerAll,
        PassOn,
        Flag,
        Unread,
        Seek,
        Write,
        LetGo,
        Snooze,
        Mute,
        PutLabel,
        MoveTo,
        Choose,
        ChooseAll,
        GoInbox,
        GoFlagged,
        GoSnoozed,
        GoDrafts,
        GoSent,
        ShowKeys,
        MakeBold,
        MakeItalic,
        MakeStruck,
        MakeBullets,
        MakeNumbers,
        MakeQuote,
        MakeLink
    ]
);

/// Around the list, and not around anything to type in: most of these are single letters.
pub const KEYS: &str = "MailList";
/// Around the text that somebody writes.
pub const WRITING: &str = "MailText";

pub fn bind(cx: &mut App) {
    struct Bound;
    impl Global for Bound {}
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    cx.bind_keys(all());
}

fn all() -> Vec<KeyBinding> {
    let here = Some(KEYS);
    vec![
        KeyBinding::new("down", Next, here),
        KeyBinding::new("j", Next, here),
        KeyBinding::new("up", Before, here),
        KeyBinding::new("k", Before, here),
        KeyBinding::new("e", Archive, here),
        KeyBinding::new("delete", Trash, here),
        KeyBinding::new("backspace", Trash, here),
        KeyBinding::new("shift-delete", Erase, here),
        KeyBinding::new("enter", Begin, here),
        KeyBinding::new("!", Spam, here),
        KeyBinding::new("r", Answer, here),
        KeyBinding::new("a", AnswerAll, here),
        KeyBinding::new("f", PassOn, here),
        KeyBinding::new("s", Flag, here),
        KeyBinding::new("u", Unread, here),
        KeyBinding::new("b", Snooze, here),
        KeyBinding::new("m", Mute, here),
        KeyBinding::new("l", PutLabel, here),
        KeyBinding::new("v", MoveTo, here),
        KeyBinding::new("x", Choose, here),
        KeyBinding::new(main_key!("a"), ChooseAll, here),
        KeyBinding::new("/", Seek, here),
        KeyBinding::new("c", Write, here),
        KeyBinding::new("escape", LetGo, here),
        KeyBinding::new("g i", GoInbox, here),
        KeyBinding::new("g s", GoFlagged, here),
        KeyBinding::new("g b", GoSnoozed, here),
        KeyBinding::new("g d", GoDrafts, here),
        KeyBinding::new("g t", GoSent, here),
        KeyBinding::new("?", ShowKeys, here),
        KeyBinding::new(main_key!("b"), MakeBold, Some(WRITING)),
        KeyBinding::new(main_key!("i"), MakeItalic, Some(WRITING)),
        KeyBinding::new(main_key!("shift-x"), MakeStruck, Some(WRITING)),
        KeyBinding::new(main_key!("shift-8"), MakeBullets, Some(WRITING)),
        KeyBinding::new(main_key!("shift-7"), MakeNumbers, Some(WRITING)),
        KeyBinding::new(main_key!("shift-9"), MakeQuote, Some(WRITING)),
        KeyBinding::new(main_key!("k"), MakeLink, Some(WRITING)),
    ]
}

type Group = (&'static str, &'static [(&'static str, &'static str)]);

const LEFT: [Group; 2] = [
    (
        "Navigation",
        &[
            ("Next email", "J"),
            ("Previous email", "K"),
            ("Search", "/"),
            ("Close", "Esc"),
            ("Go to inbox", "G I"),
            ("Go to flagged", "G S"),
            ("Go to snoozed", "G B"),
            ("Go to drafts", "G D"),
            ("Go to sent", "G T"),
        ],
    ),
    (
        "Write",
        &[
            ("New email", "C"),
            ("Reply", "R"),
            ("Reply all", "A"),
            ("Forward", "F"),
            ("Send", "Ctrl+Enter"),
            ("Bold", "Ctrl+B"),
            ("Italic", "Ctrl+I"),
            ("Link", "Ctrl+K"),
        ],
    ),
];

const RIGHT: [Group; 2] = [
    (
        "Organize",
        &[
            ("Archive", "E"),
            ("Move to trash", "Del"),
            ("Delete permanently", "Shift+Del"),
            ("Report spam", "!"),
            ("Snooze", "B"),
            ("Label", "L"),
            ("Move to folder", "V"),
            ("Mute", "M"),
        ],
    ),
    (
        "Mark and select",
        &[("Read or unread", "U"), ("Flag", "S"), ("Select", "X"), ("Select all", "Ctrl+A"), ("Undo", "Ctrl+Z")],
    ),
];

pub fn show(window: &mut Window, cx: &mut App) {
    let group = |(name, lines): &(&'static str, &[(&'static str, &str)])| Shortcuts {
        name,
        lines: lines.iter().map(|(what, keys)| ((*what).into(), (*keys).to_owned())).collect(),
    };
    show_shortcuts(LEFT.iter().map(group).collect(), RIGHT.iter().map(group).collect(), window, cx);
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_keys_are_ones_that_exist() {
        // One that does not would stop the app when somebody opens the page.
        assert!(super::all().len() > 30);
    }
}
