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
    /// Windows reads these as devices, whatever comes after a dot.
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];

    let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    let name: String = name.chars().map(|c| if is_bad(c) { '_' } else { c }).collect();
    let name = name.trim_matches(['.', ' ']);
    let first = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let (word, number) = first.split_at(first.floor_char_boundary(3));
    let is_device = match DEVICES.iter().position(|device| *device == word) {
        Some(at) if at < 4 => number.is_empty(),
        Some(_) => matches!(number.as_bytes(), [b'1'..=b'9']),
        None => false,
    };
    if is_device { format!("_{name}") } else { name.into() }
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
        ] {
            assert_eq!(file_name(name), file);
        }
    }

    #[test]
    fn names_are_tidied() {
        assert_eq!(clean_name("  Emil \n Müller "), Ok("Emil Müller".into()));
        assert_eq!(clean_name(" \t "), Err(NameError::NameLength));
    }
}
