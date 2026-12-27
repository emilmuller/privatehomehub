use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("must be 2 to 32 characters")]
    UsernameLength,
    #[error("can only contain letters, numbers, dots, dashes and underscores")]
    UsernameCharacters,
    #[error("must be 1 to 80 characters")]
    NameLength,
}

/// Brings a username to the one form it is stored and compared in, so `Emil` and `emil` are the same account.
pub fn normalize_username(text: &str) -> Result<String, NameError> {
    let name = text.trim().nfkc().collect::<String>().to_lowercase();
    if !(2..=32).contains(&name.chars().count()) {
        return Err(NameError::UsernameLength);
    }
    if !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err(NameError::UsernameCharacters);
    }
    Ok(name)
}

/// Tidies the display name of a person, hub or device.
pub fn clean_name(text: &str) -> Result<String, NameError> {
    let name =
        text.nfc().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if (1..=80).contains(&name.chars().count()) { Ok(name) } else { Err(NameError::NameLength) }
}

/// A name as every system can store it in a folder. Names come from other people, so they must not lead anywhere or mean
/// something to the system either. Empty if nothing is left.
pub fn file_name(name: &str) -> String {
    let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    let name: String = name.chars().map(|c| if is_bad(c) { '_' } else { c }).collect();
    let name = name.trim_matches(['.', ' ']);
    if is_device(name) { format!("_{name}") } else { name.into() }
}

/// The same for a name that has to be there.
pub fn safe_name(name: &str) -> String {
    let name = file_name(name);
    if name.is_empty() { "File".into() } else { name }
}

/// Whether Windows takes a file with this name for a device, which it does whatever comes after a dot.
pub fn is_device(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    match first.split_at(first.floor_char_boundary(3)) {
        ("con" | "prn" | "aux" | "nul", number) => number.is_empty(),
        ("com" | "lpt", number) => matches!(number, "¹" | "²" | "³") || matches!(number.as_bytes(), [b'0'..=b'9']),
        _ => false,
    }
}

/// The name of a file without its ending, and the ending with its dot. A folder has none.
pub fn split_name(name: &str, is_folder: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !is_folder => name.split_at(dot),
        _ => (name, ""),
    }
}

/// What a file is called after somebody typed a new name for it. If they left out the ending, it keeps the one it has,
/// because without it no program knows what kind of file it is. Who takes away only the ending wants that.
pub fn renamed(old: &str, new: &str) -> String {
    let (stem, ending) = split_name(old, false);
    let is_ending = |ending: &str| {
        let ending = ending.trim_start_matches('.');
        ending.chars().all(char::is_alphanumeric) && ending.chars().any(char::is_alphabetic)
    };
    let has_one = is_ending(split_name(new, false).1);
    if has_one || new == stem || !is_ending(ending) { new.to_owned() } else { format!("{new}{ending}") }
}

/// `Letter.pdf`, `Letter (2).pdf`, `Letter (3).pdf` and so on.
pub fn numbered(name: &str, is_folder: bool) -> impl Iterator<Item = String> + use<> {
    /// As long as file systems allow. A very long name gives up its end for the number.
    const LONGEST: usize = 255;

    let (stem, ending) = split_name(name, is_folder);
    let (stem, ending) = (stem.to_owned(), ending.to_owned());
    std::iter::once(name.to_owned()).chain((2..).map(move |number| {
        let number = format!(" ({number}){ending}");
        let room = LONGEST.saturating_sub(number.len());
        stem[..stem.floor_char_boundary(room)].trim_end().to_owned() + &number
    }))
}

/// The first of these names that is not taken, so that nothing is written over.
pub fn free_name(name: &str, is_folder: bool, is_taken: impl Fn(&str) -> bool) -> String {
    numbered(name, is_folder).find(|name| !is_taken(name)).expect("numbers never end")
}

/// Makes a password typed on one system match the same password typed on another. A Mac and a Windows PC can encode
/// letters such as `ü` differently.
pub fn normalize_password(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.nfc().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_ignore_case_and_encoding() {
        assert_eq!(normalize_username(" Mu\u{308}ller "), Ok("müller".into()));
        assert_eq!(normalize_username("a"), Err(NameError::UsernameLength));
        assert_eq!(normalize_username("emil muller"), Err(NameError::UsernameCharacters));
    }

    #[test]
    fn passwords_match_across_systems() {
        assert_eq!(*normalize_password("Mu\u{308}ller"), *normalize_password("Müller"));
    }

    #[test]
    fn names_of_files_lead_nowhere() {
        for (name, file) in [
            ("../../etc/passwd", "_.._etc_passwd"),
            ("note.txt:hidden", "note.txt_hidden"),
            (" Å: what? ", "Å_ what_"),
            ("..", ""),
            ("Con.txt", "_Con.txt"),
            ("LPT1", "_LPT1"),
            ("Conny.txt", "Conny.txt"),
            ("Com", "Com"),
            ("com¹", "_com¹"),
        ] {
            assert_eq!(file_name(name), file);
        }
    }

    #[test]
    fn a_new_name_keeps_the_ending() {
        for (old, new, called) in [
            ("New note.md", "Letter to the school", "Letter to the school.md"),
            ("New note.md", "Letter.txt", "Letter.txt"),
            ("New note.md", "Dr. Moe", "Dr. Moe.md"),
            ("New note.md", "Version 2.0", "Version 2.0.md"),
            ("Makefile.txt", "Makefile", "Makefile"),
            ("Makefile", "Build", "Build"),
            (".env", "env", "env"),
        ] {
            assert_eq!(renamed(old, new), called);
        }
    }

    #[test]
    fn a_copy_gets_a_number() {
        let free = |name: &str, is_folder| {
            let taken = ["letter.pdf", "letter (2).pdf", "v1.2", ".env"];
            free_name(name, is_folder, |name| taken.contains(&&*name.to_lowercase()))
        };
        assert_eq!(free("Other.pdf", false), "Other.pdf");
        assert_eq!(free("Letter.pdf", false), "Letter (3).pdf");
        assert_eq!(free("v1.2", true), "v1.2 (2)");
        assert_eq!(free(".env", false), ".env (2)");
        assert_eq!(numbered("a.b.pdf", false).nth(1).unwrap(), "a.b (2).pdf");
        let copy = numbered(&format!("{}.txt", "ä".repeat(125)), false).nth(1).unwrap();
        assert!(copy.len() <= 255 && copy.ends_with("ä (2).txt"));
    }

    #[test]
    fn names_are_tidied() {
        assert_eq!(clean_name("  Emil \n Müller "), Ok("Emil Müller".into()));
        assert_eq!(clean_name(" \t "), Err(NameError::NameLength));
    }

    #[test]
    fn names_lead_nowhere() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_name("note.txt:hidden"), "note.txt_hidden");
        assert_eq!(safe_name(".."), "File");
    }
}
