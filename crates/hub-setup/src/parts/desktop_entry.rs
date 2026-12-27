//! A file for each program, as the desktops of Linux want it: <https://specifications.freedesktop.org/desktop-entry-spec>.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::Part;

pub fn folder() -> io::Result<PathBuf> {
    let folder = dirs::data_dir().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    Ok(folder.join("applications"))
}

/// The desktop finds the program of a window by it, so it is not the name that people see.
pub fn file(_: &str, part: &Part) -> String {
    format!("{}.desktop", part.id)
}

pub fn write(path: &Path, part: &Part, app: &Path) -> io::Result<()> {
    let app = app.to_string_lossy();
    let words = std::iter::once(&*app).chain(part.arguments.iter().map(|word| &**word));
    let command: Vec<String> = words.map(quoted).collect();
    let entry = [
        ("Type", "Application"),
        ("Name", &part.name),
        ("Comment", &part.about),
        ("Exec", &command.join(" ")),
        ("Icon", &part.icon.to_string_lossy()),
        ("StartupWMClass", &part.id),
        ("Categories", "Utility;"),
        ("Terminal", "false"),
    ];
    let lines = entry.iter().filter(|(_, value)| !value.is_empty());
    let lines: String = lines.map(|(name, value)| format!("{name}={}\n", escaped(value))).collect();
    fs::write(path, format!("[Desktop Entry]\n{lines}"))
}

/// A word of a command. A percent sign alone would stand for something.
fn quoted(word: &str) -> String {
    let mut quoted = String::from('"');
    for letter in word.chars() {
        match letter {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', letter]),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(letter),
        }
    }
    quoted + "\""
}

/// A value is one line.
fn escaped(value: &str) -> String {
    let line = value.split(char::is_control).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    line.replace('\\', r"\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_opens_what_it_says() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes.desktop");
        let part = Part {
            key: "notes".into(),
            name: "Notes\nExec=evil".into(),
            about: String::new(),
            arguments: vec!["--open".into(), "notes".into()],
            id: "PrivateHomeHub.notes".into(),
            icon: "/home/leo/100%/notes.png".into(),
        };
        write(&path, &part, Path::new("/home/leo/100% $mine/homehub")).unwrap();
        let entry = fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = entry.lines().collect();
        assert_eq!(
            lines,
            [
                "[Desktop Entry]",
                "Type=Application",
                "Name=Notes Exec=evil",
                r#"Exec="/home/leo/100%% \\$mine/homehub" "--open" "notes""#,
                "Icon=/home/leo/100%/notes.png",
                "StartupWMClass=PrivateHomeHub.notes",
                "Categories=Utility;",
                "Terminal=false",
            ]
        );
    }
}
