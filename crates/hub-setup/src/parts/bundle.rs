//! A small app for each part, as a Mac wants it: a folder with an icon, and a script that opens that part of the real app.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::Part;

const ICON: &str = "icon.icns";
/// What the system starts. It ends as soon as the app has heard what to open.
const START: &str = "open";

/// People can have a folder with apps of their own, and nothing in it needs an administrator.
pub fn folder() -> io::Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| io::Error::other("this user has no home folder"))?;
    Ok(home.join("Applications").join(crate::name()))
}

pub fn file(name: &str, _: &Part) -> String {
    format!("{name}.app")
}

pub fn write(path: &Path, part: &Part, app: &Path) -> io::Result<()> {
    let inside = path.join("Contents");
    for folder in ["MacOS", "Resources"] {
        fs::create_dir_all(inside.join(folder))?;
    }
    fs::copy(&part.icon, inside.join("Resources").join(ICON))?;
    let app = app.to_string_lossy();
    let words = std::iter::once(&*app).chain(part.arguments.iter().map(|word| &**word));
    let command: Vec<String> = words.map(|word| format!("'{}'", word.replace('\'', r"'\''"))).collect();
    let start = inside.join("MacOS").join(START);
    // The app goes on by itself, so that this one is not in the Dock beside it.
    fs::write(&start, format!("#!/bin/sh\n{} >/dev/null 2>&1 &\n", command.join(" ")))?;
    #[cfg(unix)]
    fs::set_permissions(&start, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    let texts = [
        ("CFBundleIdentifier", &*format!("com.privatehomehub.{}", part.id.replace('_', "-"))),
        ("CFBundleName", &part.name),
        ("CFBundleDisplayName", &part.name),
        ("CFBundleExecutable", START),
        ("CFBundleIconFile", ICON),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", hub_release::VERSION),
        ("CFBundleInfoDictionaryVersion", "6.0"),
    ];
    let texts = texts.map(|(key, text)| format!("\t<key>{key}</key>\n\t<string>{}</string>\n", escaped(text)));
    fs::write(
        inside.join("Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n{}\t<key>LSUIElement\
             </key>\n\t<true/>\n</dict>\n</plist>\n",
            texts.concat()
        ),
    )
}

fn escaped(text: &str) -> String {
    let text: String = text.chars().filter(|letter| !letter.is_control()).collect();
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn an_app_opens_its_part_of_the_real_one() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        // Stands in for the app, and writes down what it is started with.
        fs::write(place("it's me"), format!("#!/bin/sh\necho \"$@\" > '{}'\n", place("asked").display())).unwrap();
        fs::set_permissions(place("it's me"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::write(place("garden.icns"), "picture").unwrap();
        let part = Part {
            key: "garden".into(),
            name: "Garden & <shed>".into(),
            about: String::new(),
            arguments: vec!["--open".into(), "screen:7".into()],
            id: "PrivateHomeHub.screen-7".into(),
            icon: place("garden.icns"),
        };
        let app = place("Garden.app");
        write(&app, &part, &place("it's me")).unwrap();
        assert_eq!(fs::read_to_string(app.join("Contents/Resources/icon.icns")).unwrap(), "picture");
        let list = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(list.contains("<string>Garden &amp; &lt;shed&gt;</string>"), "{list}");
        Command::new(app.join("Contents/MacOS/open")).status().unwrap();
        for _ in 0..50 {
            if fs::read_to_string(place("asked")).is_ok_and(|asked| asked == "--open screen:7\n") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the app was not asked");
    }
}
