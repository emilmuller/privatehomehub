//! What the name of a file says about what is in it.

/// Texts that the app shows itself, by their ending. Not those that people have better programs for, such as tables and
/// web pages.
const TEXTS: [&str; 77] = [
    "asm",
    "bash",
    "bat",
    "bib",
    "c",
    "cc",
    "cfg",
    "clj",
    "cmake",
    "cmd",
    "conf",
    "cpp",
    "cs",
    "css",
    "dart",
    "diff",
    "ex",
    "exs",
    "fish",
    "go",
    "gradle",
    "graphql",
    "h",
    "hpp",
    "hs",
    "ini",
    "java",
    "jl",
    "js",
    "json",
    "json5",
    "jsonc",
    "jsonl",
    "jsx",
    "kt",
    "kts",
    "less",
    "lock",
    "log",
    "lua",
    "m",
    "markdown",
    "md",
    "mdown",
    "mjs",
    "nix",
    "patch",
    "php",
    "pl",
    "properties",
    "proto",
    "ps1",
    "psm1",
    "py",
    "r",
    "rb",
    "rs",
    "sass",
    "scala",
    "scss",
    "sh",
    "sql",
    "srt",
    "svelte",
    "swift",
    "tex",
    "text",
    "tf",
    "toml",
    "ts",
    "tsx",
    "txt",
    "vtt",
    "vue",
    "xml",
    "yaml",
    "yml",
];
/// Without an ending, people know these by their whole name.
const NAMES: [&str; 8] = ["changelog", "copying", "dockerfile", "justfile", "license", "makefile", "notice", "readme"];

/// The ending of a name in small letters, which is empty if it has none.
pub fn ending(name: &str) -> String {
    name.rsplit_once('.').map_or("", |(_, ending)| ending).to_ascii_lowercase()
}

/// Whether a file with this name holds words, code or settings to read as they are.
pub fn is_text(name: &str) -> bool {
    // Windows leaves out dots and spaces at the end.
    let name = name.trim_end_matches(['.', ' ']);
    match name.contains('.') {
        true => TEXTS.contains(&&*ending(name)),
        false => NAMES.contains(&&*name.to_ascii_lowercase()),
    }
}

/// Whether that text is Markdown, which is nicer to read when it is laid out.
pub fn is_markdown(name: &str) -> bool {
    ["md", "markdown", "mdown"].contains(&&*ending(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_known_by_their_name() {
        for name in ["Packing list.md", "NOTES.TXT", "settings.json", "backup.sh", "README", "Makefile", "a.b.yml"] {
            assert!(is_text(name), "{name}");
        }
        for name in ["Letter.pdf", "photo.jpg", "budget.csv", "page.html", "md", "Untitled", "x.md.exe", ""] {
            assert!(!is_text(name), "{name}");
        }
        assert!(TEXTS.is_sorted());
    }
}
