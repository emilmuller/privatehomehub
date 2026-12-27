//! What Windows opens with the app: links and files of the kinds that it knows, and whatever somebody sends to it from
//! File Explorer. The app only offers itself. Which program opens what is for people to choose, in the settings of
//! Windows, and nothing here changes that.

use std::{fs, io, path::Path};

use windows::{
    Win32::UI::Shell::{
        ASSOCF_NONE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME, ASSOCSTR_PROGID, AssocQueryStringW,
        SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify,
    },
    core::{HSTRING, PCWSTR, PWSTR},
};
use windows_registry::CURRENT_USER;

use crate::{
    HANDLE, Opener, Opens, SEND_TO, key, name,
    windows::{ABOUT, Shortcut},
};

const CLASSES: &str = r"Software\Classes";
/// Where Windows looks for programs that somebody can choose.
const REGISTERED: &str = r"Software\RegisteredApplications";
/// For links, and for files.
const LISTS: [&str; 2] = ["UrlAssociations", "FileAssociations"];

/// Stands in for a program as long as nobody has chosen one, and asks for one.
const ASKS: &str = "OpenWith.exe";

/// Where the app keeps things in the registry.
fn own() -> String {
    format!(r"Software\{}", key())
}

fn abilities() -> String {
    format!(r"{}\Capabilities", own())
}

/// What Windows calls a kind of thing that this app opens, such as `PrivateHomeHub.ics`.
fn class_of(opens: &Opens) -> String {
    format!("{}.{}", key(), opens.mark)
}

/// How Windows knows such a thing.
fn mark(opens: &Opens) -> String {
    if opens.is_file { format!(".{}", opens.mark) } else { opens.mark.to_owned() }
}

/// Tells Windows what the app can open, so that it is in the lists where people choose a program.
pub fn offer(app: &Path, id: &str, all: &[Opens]) -> io::Result<()> {
    let icon = format!("{},0", app.display());
    let about = CURRENT_USER.create(abilities())?;
    about.set_string("ApplicationName", name())?;
    about.set_string("ApplicationDescription", ABOUT)?;
    about.set_string("ApplicationIcon", &icon)?;
    for opens in all {
        let (class, mark) = (class_of(opens), mark(opens));
        about.create(LISTS[usize::from(opens.is_file)])?.set_string(&mark, &class)?;
        let entry = CURRENT_USER.create(format!(r"{CLASSES}\{class}"))?;
        entry.set_string("", opens.name)?;
        if opens.is_file {
            // For "Open with".
            CURRENT_USER.create(format!(r"{CLASSES}\{mark}\OpenWithProgids"))?.set_string(&class, "")?;
        } else {
            entry.set_string("URL Protocol", "")?;
        }
        entry.create("DefaultIcon")?.set_string("", &icon)?;
        let who = entry.create("Application")?;
        who.set_string("ApplicationName", name())?;
        who.set_string("ApplicationIcon", &icon)?;
        who.set_string("AppUserModelID", id)?;
        entry.create(r"shell\open\command")?.set_string("", format!("\"{}\" {HANDLE} \"%1\"", app.display()))?;
    }
    CURRENT_USER.create(REGISTERED)?.set_string(name(), abilities())?;
    has_changed();
    Ok(())
}

/// Takes all of that back.
pub fn withdraw() -> io::Result<()> {
    if let Ok(registered) = CURRENT_USER.options().read().write().open(REGISTERED) {
        let _ = registered.remove_value(name());
    }
    for (list, is_file) in LISTS.iter().zip([false, true]) {
        let Ok(list) = CURRENT_USER.open(format!(r"{}\{list}", abilities())) else { continue };
        for (mark, _) in list.values()? {
            let class = format!("{}.{}", key(), mark.trim_start_matches('.'));
            let _ = CURRENT_USER.remove_tree(format!(r"{CLASSES}\{class}"));
            let others = format!(r"{CLASSES}\{mark}\OpenWithProgids");
            if is_file && let Ok(others) = CURRENT_USER.options().read().write().open(others) {
                let _ = others.remove_value(&class);
            }
        }
    }
    let _ = CURRENT_USER.remove_tree(abilities());
    if is_empty(&own()).unwrap_or(false) {
        let _ = CURRENT_USER.remove_tree(own());
    }
    has_changed();
    set_send_to(None)
}

fn is_empty(place: &str) -> io::Result<bool> {
    let entry = CURRENT_USER.open(place)?;
    Ok(entry.keys()?.next().is_none() && entry.values()?.next().is_none())
}

/// Windows remembers the lists until somebody says so.
fn has_changed() {
    // SAFETY: this only says that something has changed, and hands nothing over.
    #[allow(unsafe_code)]
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

/// Which program opens such things now, if somebody or Windows has chosen one.
pub fn opener(opens: &Opens) -> Option<Opener> {
    let mark = mark(opens);
    if ask(ASSOCSTR_PROGID, &mark).is_some_and(|class| class.eq_ignore_ascii_case(&class_of(opens))) {
        return Some(Opener::ThisApp);
    }
    // Its name is a request, such as "Pick an app".
    if ask(ASSOCSTR_EXECUTABLE, &mark).is_some_and(|program| Path::new(&program).ends_with(ASKS)) {
        return None;
    }
    ask(ASSOCSTR_FRIENDLYAPPNAME, &mark).filter(|name| !name.is_empty()).map(Opener::Other)
}

fn ask(what: ASSOCSTR, mark: &str) -> Option<String> {
    let mut text = [0_u16; 512];
    let mut long = u32::try_from(text.len()).ok()?;
    // SAFETY: Windows gets room for the text and how much that is, and both live longer than the call.
    #[allow(unsafe_code)]
    let said = unsafe {
        let room = PWSTR(text.as_mut_ptr());
        AssocQueryStringW(ASSOCF_NONE, what, &HSTRING::from(mark), PCWSTR::null(), Some(room), &raw mut long)
    };
    said.ok().ok()?;
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Where the settings of Windows show what this app can open.
pub fn settings() -> String {
    format!("ms-settings:defaultapps?registeredAppUser={}", name().replace(' ', "%20"))
}

fn send_to_link() -> io::Result<std::path::PathBuf> {
    let folder = dirs::data_dir().ok_or_else(|| io::Error::other("this user has no folder for \"Send to\""))?;
    Ok(folder.join(r"Microsoft\Windows\SendTo").join(format!("{}.lnk", name())))
}

/// Whether the app is in the menu "Send to" of File Explorer.
pub fn has_send_to() -> bool {
    send_to_link().is_ok_and(|link| link.exists())
}

/// Puts the app into that menu, or takes it out.
pub fn set_send_to(app: Option<(&Path, &str)>) -> io::Result<()> {
    let link = send_to_link()?;
    match app {
        Some((program, id)) => Shortcut { program, arguments: SEND_TO, about: ABOUT, id, icon: None }.save(&link),
        None if link.exists() => fs::remove_file(link),
        None => Ok(()),
    }
}
