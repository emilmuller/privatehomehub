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

/// Around the list, with the field to search in it.
pub const KEYS: &str = "MailList";
/// The same without what somebody types in that field, where a letter is a letter.
const NOT_TYPING: &str = "MailList && !Input";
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
    let (here, not_typing) = (Some(KEYS), Some(NOT_TYPING));
    vec![
        KeyBinding::new("down", Next, here),
        KeyBinding::new("j", Next, not_typing),
        KeyBinding::new("up", Before, here),
        KeyBinding::new("k", Before, not_typing),
        KeyBinding::new("e", Archive, not_typing),
        KeyBinding::new("delete", Trash, not_typing),
        KeyBinding::new("backspace", Trash, not_typing),
        KeyBinding::new("shift-delete", Erase, not_typing),
        KeyBinding::new("enter", Begin, here),
        KeyBinding::new("!", Spam, not_typing),
        KeyBinding::new("r", Answer, not_typing),
        KeyBinding::new("a", AnswerAll, not_typing),
        KeyBinding::new("f", PassOn, not_typing),
        KeyBinding::new("s", Flag, not_typing),
        KeyBinding::new("u", Unread, not_typing),
        KeyBinding::new("b", Snooze, not_typing),
        KeyBinding::new("m", Mute, not_typing),
        KeyBinding::new("l", PutLabel, not_typing),
        KeyBinding::new("v", MoveTo, not_typing),
        KeyBinding::new("x", Choose, not_typing),
        KeyBinding::new(main_key!("a"), ChooseAll, not_typing),
        KeyBinding::new("/", Seek, not_typing),
        KeyBinding::new("c", Write, not_typing),
        KeyBinding::new("escape", LetGo, here),
        KeyBinding::new("g i", GoInbox, not_typing),
        KeyBinding::new("g s", GoFlagged, not_typing),
        KeyBinding::new("g b", GoSnoozed, not_typing),
        KeyBinding::new("g d", GoDrafts, not_typing),
        KeyBinding::new("g t", GoSent, not_typing),
        KeyBinding::new("?", ShowKeys, not_typing),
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
    use std::slice::from_ref;

    use gpui_kit::KeyContext;

    #[test]
    fn all_keys_are_ones_that_exist() {
        // One that does not would stop the app when somebody opens the page.
        assert!(super::all().len() > 30);
    }

    #[test]
    fn letters_can_be_typed_in_the_search() {
        let [list, field] = [super::KEYS, "Input"].map(|name| KeyContext::parse(name).unwrap());
        for key in super::all() {
            let is_written = matches!(key.keystrokes(), [first, ..] if first.inner().key.chars().count() == 1);
            let applies = |at: &[KeyContext]| key.predicate().is_some_and(|around| around.eval(at));
            if is_written && applies(from_ref(&list)) {
                assert!(!applies(&[list.clone(), field.clone()]), "{key:?}");
            }
        }
    }
}
