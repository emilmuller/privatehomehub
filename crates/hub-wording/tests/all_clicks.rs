//! Finds what can be clicked and that no screen reader announces, or that nobody gets to with the keyboard. If this
//! fails, `as_button` in `hub-ui` is what is missing: it takes the name of what the click does. With a role of its own,
//! such as a box to tick, it is `reachable`.

use std::{fmt::Write, fs, path::Path};

/// What needs no name, although it has a click: the file, the id and why.
const WITHOUT: [(&str, &str); 15] = [
    // A row gets its role from the list that it is in.
    ("hub-atlas-ui/src/list.rs", "(\"found\", number)"),
    ("hub-pages-ui/src/pages/licenses.rs", "at"),
    ("hub-pages-ui/src/pages/people/contacts.rs", "ElementId::Uuid(id)"),
    // The keys of its list select it.
    ("hub-mail-ui/src/lines.rs", "\"choose\""),
    ("hub-pages-ui/src/pages/people/contacts.rs", "\"choose\""),
    ("hub-ui/src/chosen.rs", "(id, \"choose\")"),
    // What is in it has the role and the name.
    ("hub-repeat-ui/src/lib.rs", "\"repeat\""),
    // A button does the same.
    ("hub-calls-ui/src/window.rs", "\"call\""),
    ("hub-pages-ui/src/home/mod.rs", "\"beside\""),
    ("hub-ui/src/dialog.rs", "\"never-again-words\""),
    ("hub-ui/src/pull.rs", "id.clone()"),
    ("hub-ui/src/tick.rs", "id"),
    // Around a field, a click puts the cursor into it.
    ("hub-ui/src/code_field.rs", "(\"code\", id)"),
    ("hub-ui/src/field.rs", "id.clone()"),
    ("hub-mail-ui/src/receivers.rs", "self.label"),
];

#[test]
fn what_can_be_clicked_is_announced() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let mut report = String::new();
    for file in sources::sources(crates) {
        let name = file.strip_prefix(crates).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (at, _) in source.match_indices(".on_click(") {
            let chain = chain(&source, at);
            // What starts from one of the controls has a role already.
            if !chain.trim_start().starts_with("div()") || only_helps(&source[at..]) {
                continue;
            }
            if is_announced(chain) && is_reached(chain) {
                continue;
            }
            let id = argument(chain, ".id(").unwrap_or_default();
            if !WITHOUT.contains(&(&name, id)) {
                let line = source[..at].matches('\n').count() + 1;
                let _ = writeln!(report, "crates/{name}:{line}\n    {id}");
            }
        }
    }
    assert!(
        report.is_empty(),
        "Say what these do when they are clicked, and let people get there with Tab, with `as_button`:\n\n{report}"
    );
}

/// Whether it has a role itself.
fn is_announced(chain: &str) -> bool {
    calls_itself(chain, &[".role(", ".as_button(", ".announced("]) || chain.contains("keys.row(this")
}

/// Whether somebody without a mouse gets there, or the code says with `announced` that something else does the same.
fn is_reached(chain: &str) -> bool {
    // The rows of a list and the slots of a player have the arrow keys.
    let control = ["Role::Button", "Role::Link", "Role::CheckBox"].iter().any(|role| chain.contains(role));
    let ways = [".reachable(", ".as_button(", ".announced(", ".track_focus(", ".tab_index("];
    !control || calls_itself(chain, &ways)
}

/// Whether one of these is called on it, and not only on something inside of it.
fn calls_itself(chain: &str, calls: &[&str]) -> bool {
    let mut open = 0;
    chain.char_indices().any(|(at, letter)| {
        match letter {
            '(' | '[' | '{' => open += 1,
            ')' | ']' | '}' => open -= 1,
            _ => {}
        }
        open == 0 && calls.iter().any(|call| chain[at..].starts_with(call))
    })
}

/// Whether a click only puts the cursor into a field, or is kept from what is behind.
fn only_helps(click: &str) -> bool {
    let does = argument(click, ".on_click(").unwrap_or_default();
    let is_one = !does.contains(';') || does.matches(';').count() == 1 && does.contains(".update(");
    is_one && (does.contains("focus(window, cx)") || does.ends_with("cx.stop_propagation()"))
}

/// What is between the brackets of the first call like this.
fn argument<'a>(source: &'a str, call: &str) -> Option<&'a str> {
    let inside = &source[source.find(call)? + call.len()..];
    Some(&inside[..end(inside, false)])
}

/// All calls on the same thing, from where it is made to the last one.
fn chain(source: &str, at: usize) -> &str {
    let mut open = 0;
    let start = source[..at].char_indices().rev().find(|(at, letter)| {
        match letter {
            ')' | ']' | '}' => open += 1,
            '(' | '[' | '{' => open -= 1,
            _ => {}
        }
        let assigns = *letter == '=' && !source[..*at].ends_with(['=', '!', '<', '>']);
        open < 0 || open == 0 && (matches!(letter, ';' | ',') || assigns)
    });
    let start = start.map_or(0, |(start, letter)| start + letter.len_utf8());
    &source[start..at + end(&source[at..], true)]
}

/// Where the bracket around it closes, or what is said there ends.
fn end(source: &str, with_marks: bool) -> usize {
    let mut open = 0;
    let end = source.char_indices().find(|(_, letter)| {
        match letter {
            '(' | '[' | '{' => open += 1,
            ')' | ']' | '}' => open -= 1,
            _ => {}
        }
        open < 0 || with_marks && open == 0 && matches!(letter, ';' | ',')
    });
    end.map_or(source.len(), |(end, _)| end)
}

#[path = "sources/mod.rs"]
mod sources;
