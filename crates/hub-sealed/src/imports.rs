//! Which libraries a program imports.

use std::collections::BTreeSet;

/// A library as a program writes it, such as `three`, `three@0.182` or `three/addons/controls/OrbitControls.js`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Import {
    /// All of it, as it stands in the program.
    pub written: String,
    /// Such as `three` or `@dimforge/rapier2d-compat`.
    pub name: String,
    pub version: Option<String>,
    /// Which file of it, without a `/` in front.
    pub file: Option<String>,
}

impl Import {
    /// Nothing if no library can be called that.
    pub fn read(written: &str) -> Option<Self> {
        let is_plain = |text: &str| {
            !text.is_empty()
                && text.len() <= 100
                && !text.starts_with('.')
                && text.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
        };
        let (scope, rest) = match written.strip_prefix('@') {
            Some(scoped) => {
                let (scope, rest) = scoped.split_once('/')?;
                (Some(scope).filter(|scope| is_plain(scope))?.into(), rest)
            }
            None => (None::<&str>, written),
        };
        let (name, file) = rest.split_once('/').map_or((rest, None), |(name, file)| (name, Some(file)));
        let (name, version) = name.split_once('@').map_or((name, None), |(name, version)| (name, Some(version)));
        let is_version = |version: &str| is_plain(version.trim_start_matches(['^', '~']));
        let is_file = |file: &str| file.split('/').all(is_plain);
        if !is_plain(name) || !version.is_none_or(is_version) || !file.is_none_or(is_file) {
            return None;
        }
        Some(Self {
            written: written.into(),
            name: scope.map_or_else(|| name.into(), |scope| format!("@{scope}/{name}")),
            version: version.map(Into::into),
            file: file.map(Into::into),
        })
    }
}

/// All that stand in `import … from "…"`, `import "…"`, `export … from "…"` and `import("…")`. Whatever a program puts
/// together only while it runs is not among them, and so it can't get that.
pub fn imports(page: &str) -> BTreeSet<Import> {
    let mut found = BTreeSet::new();
    for word in ["import", "from"] {
        for (at, _) in page.match_indices(word) {
            let is_inside =
                page[..at].chars().next_back().is_some_and(|letter| letter.is_alphanumeric() || "_$.".contains(letter));
            if is_inside {
                continue;
            }
            let after = page[at + word.len()..].trim_start();
            let after = if word == "import" { after.strip_prefix('(').unwrap_or(after).trim_start() } else { after };
            let Some(quote) = after.chars().next().filter(|letter| ['"', '\'', '`'].contains(letter)) else { continue };
            let Some((written, _)) = after[1..].split_once(quote) else { continue };
            found.extend(Import::read(written));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_are_found_however_they_are_written() {
        let page = r#"<script type="module">
            import * as THREE from "three";
            import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
            import"tone@15.1.22";
            const { World } = await import("@dimforge/rapier2d-compat@0.19");
            const text = "I come from 'far away'", other = my_import("x"), given = Array.from("abc");
            await import(`https://example.com/x.js`);
            await import("./near.js");
        </script>"#;
        let found: Vec<_> = imports(page).into_iter().collect();
        let names: Vec<_> =
            found.iter().map(|import| (&*import.name, import.version.as_deref(), import.file.as_deref())).collect();
        assert_eq!(
            names,
            [
                ("@dimforge/rapier2d-compat", Some("0.19"), None),
                ("three", None, None),
                ("three", None, Some("addons/controls/OrbitControls.js")),
                ("tone", Some("15.1.22"), None),
            ]
        );
    }

    #[test]
    fn a_name_cannot_lead_elsewhere() {
        for name in ["", "../x", "a/../b", "https://example.com", "a?b", "a b", "@x", "three@", "@/x", "a//b"] {
            assert_eq!(Import::read(name), None, "{name}");
        }
    }
}
