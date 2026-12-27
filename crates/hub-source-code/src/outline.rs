//! What is where in a file, so that nobody has to read all of a long one.

/// Something with a name in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item<'a> {
    /// Counted from 1.
    pub line: usize,
    pub text: &'a str,
}

/// Characters of an item.
const LONGEST: usize = 120;
/// What begins something with a name, in the languages that the hub is written in. What stands in front of it, such as
/// `pub` or `async`, doesn't matter.
const BEGINNINGS: &[&str] = &[
    "fn ",
    "struct ",
    "enum ",
    "trait ",
    "impl ",
    "impl<",
    "mod ",
    "macro_rules! ",
    "function ",
    "class ",
    "def ",
    "func ",
    "create table ",
    "create function ",
    "create or replace function ",
    "create view ",
    "create trigger ",
];
const IN_FRONT: &[&str] = &[
    "pub ",
    "pub(crate) ",
    "pub(super) ",
    "async ",
    "const ",
    "unsafe ",
    "export ",
    "default ",
    "static ",
    "private ",
];

pub fn outline<'a>(path: &str, text: &'a str) -> Vec<Item<'a>> {
    let is_written = path.ends_with(".md");
    let mut items = Vec::new();
    for (nr, line) in (1..).zip(text.lines()) {
        let words = line.trim_start();
        let is_item = match is_written {
            true => words.starts_with('#') && words.trim_start_matches('#').starts_with(' '),
            // What is further in is only there for the function around it.
            false => line.len() - words.len() <= 4 && begins_something(words),
        };
        if is_item {
            let text = words.trim_end().trim_end_matches('{').trim_end();
            items.push(Item { line: nr, text: &text[..text.floor_char_boundary(LONGEST)] });
        }
    }
    items
}

fn begins_something(line: &str) -> bool {
    let mut line = line;
    while let Some(rest) = IN_FRONT.iter().find_map(|word| line.strip_prefix(word)) {
        line = rest;
    }
    BEGINNINGS.iter().any(|word| line.get(..word.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(word)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_is_where() {
        let shown =
            |path: &str, text| outline(path, text).iter().map(|item| (item.line, item.text)).collect::<Vec<_>>();
        let rust = "//! Cakes.\n\nuse std::fmt;\n\npub struct Cake {\n    size: u32,\n}\n\nimpl Cake {\n    pub(crate) async \
                    fn bake(self) {\n        fn hot() {}\n    }\n}\n";
        let items = [(5, "pub struct Cake"), (9, "impl Cake"), (10, "pub(crate) async fn bake(self)")];
        assert_eq!(shown("a/cake.rs", rust), items);
        assert_eq!(shown("a.md", "# Cakes\nof #1\n## With cream\n#no"), [(1, "# Cakes"), (3, "## With cream")]);
        assert_eq!(shown("a.js", "const size = 3;\nfunction bake(cake) {\n"), [(2, "function bake(cake)")]);
        assert_eq!(shown("a.sql", "CREATE TABLE cakes (\n    id uuid\n);"), [(1, "CREATE TABLE cakes (")]);
    }
}
