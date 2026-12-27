//! What Windows has to know about programs that somebody installs: the Start menu, and the list of apps in its settings.

use std::{fs, io, path::Path};

use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
            StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink},
        UI::WindowsAndMessaging::{
            IDCANCEL, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MB_YESNOCANCEL,
            MESSAGEBOX_STYLE, MessageBoxW,
        },
    },
    core::{HSTRING, Interface},
};
use windows_registry::{CURRENT_USER, Key};

use crate::{Answer, Opens, key, name, opens, parts::remove_parts};

const ENTRIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
/// How Windows starts programs when somebody signs in.
const STARTS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
];

/// What the app is, for lists of the system.
pub const ABOUT: &str = "The private hub for your home";
/// Says that the app has been in the menu "Send to", so that it does not come back once somebody has taken it out.
const WAS_IN_SEND_TO: &str = "WasInSendTo";
/// The same for starting with Windows.
const WAS_TO_START: &str = "WasToStart";

fn entry() -> String {
    format!(r"{ENTRIES}\{}", key())
}

/// Puts the app into the Start menu and into the list of installed apps. `id` is how the system knows it.
pub fn enter(programs: &Path, app: &Path, id: &str, opens: &[Opens]) -> io::Result<()> {
    enter_start_menu(app, id)?;
    let entry = CURRENT_USER.create(entry())?;
    let command = |rest: &str| format!("\"{}\" {rest}", app.display());
    for (name, value) in [
        ("DisplayName", name().to_owned()),
        ("DisplayIcon", app.display().to_string()),
        ("Publisher", name().to_owned()),
        ("InstallLocation", programs.display().to_string()),
        ("UninstallString", command("--uninstall")),
        ("QuietUninstallString", command("--uninstall --quiet")),
    ] {
        entry.set_string(name, value)?;
    }
    for name in ["NoModify", "NoRepair"] {
        entry.set_u32(name, 1)?;
    }
    entry.set_string("DisplayVersion", hub_release::VERSION)?;
    offer(&entry, app, id, opens)
}

/// Puts the shortcut to the app into its folder in the Start menu, where those to its parts are too. `id` is how the
/// system knows it.
pub fn enter_start_menu(app: &Path, id: &str) -> io::Result<()> {
    let folder = start_folder()?;
    fs::create_dir_all(&folder)?;
    let link = format!("{}.lnk", name());
    Shortcut { program: app, arguments: "", about: ABOUT, id, icon: None }.save(&folder.join(&link))?;
    // Earlier versions had it beside the folder.
    let _ = fs::remove_file(start_menu()?.join(link));
    Ok(())
}

/// Says what the app can open. That is different in every version.
fn offer(entry: &Key, app: &Path, id: &str, all: &[Opens]) -> io::Result<()> {
    opens::offer(app, id, all)?;
    if entry.get_u32(WAS_IN_SEND_TO).is_err() {
        opens::set_send_to(Some((app, id)))?;
        entry.set_u32(WAS_IN_SEND_TO, 1)?;
    }
    Ok(())
}

/// Whether nobody and nothing has decided yet whether Windows starts the app. From now on it counts as decided.
pub fn is_to_start_by_itself() -> io::Result<bool> {
    let entry = CURRENT_USER.options().read().write().open(entry())?;
    if entry.get_u32(WAS_TO_START).is_ok() {
        return Ok(false);
    }
    entry.set_u32(WAS_TO_START, 1)?;
    Ok(!STARTS.iter().any(|place| CURRENT_USER.open(place).is_ok_and(|place| place.get_value(name()).is_ok())))
}

/// The version of the app in that list.
pub fn installed_version() -> Option<String> {
    CURRENT_USER.open(entry()).ok()?.get_string("DisplayVersion").ok()
}

/// Says which version it is now and what that can do, if the app is in that list.
pub fn keep_entry(id: &str, opens: &[Opens]) -> io::Result<()> {
    let Ok(entry) = CURRENT_USER.options().read().write().open(entry()) else { return Ok(()) };
    let place = entry.get_string("InstallLocation").unwrap_or_default();
    let this = std::env::current_exe()?;
    // Another one, such as one that somebody builds, does not count.
    if this.parent() == Some(Path::new(&place))
        && entry.get_string("DisplayVersion").ok().as_deref() != Some(hub_release::VERSION)
    {
        // Whoever has taken it out of the Start menu does not want it back.
        let link = format!("{}.lnk", name());
        if start_menu()?.join(&link).exists() || start_folder()?.join(link).exists() {
            enter_start_menu(&this, id)?;
        }
        offer(&entry, &this, id, opens)?;
        entry.set_string("DisplayVersion", hub_release::VERSION)?;
    }
    Ok(())
}

/// Takes the programs away, and everything that leads to them.
pub fn take_away(programs: &Path) -> io::Result<()> {
    let link = format!("{}.lnk", name());
    for link in [start_folder()?.join(&link), start_menu()?.join(link)] {
        let _ = fs::remove_file(link);
    }
    remove_parts(programs)?;
    opens::withdraw()?;
    forget_names();
    for (place, names) in STARTS.iter().flat_map(|place| [name(), key()].map(|name| (place, name))) {
        if let Ok(place) = CURRENT_USER.options().read().write().open(place) {
            let _ = place.remove_value(names);
        }
    }
    let this = std::env::current_exe()?;
    for file in fs::read_dir(programs)?.flatten().map(|file| file.path()).filter(|file| *file != this) {
        hub_keeper::remove(&file)?;
    }
    let _ = CURRENT_USER.remove_tree(entry());
    if this.starts_with(programs) {
        // Windows keeps a program that runs. So this one goes as soon as it has ended.
        self_replace::self_delete_outside_path(programs)?;
    }
    // Only if nothing is in it any more.
    let _ = fs::remove_dir(programs);
    Ok(())
}

/// The app tells Windows what its parts are called and who hears about clicks, for their notifications.
fn forget_names() {
    const NAMES: &str = r"Software\Classes\AppUserModelId";
    let Ok(names) = CURRENT_USER.options().read().write().open(NAMES) else { return };
    let ours: Vec<_> = names.keys().into_iter().flatten().filter(|id| is_of(id, key())).collect();
    for id in ours {
        if let Ok(number) = names.open(&id).and_then(|name| name.get_string("CustomActivator"))
            && number.starts_with('{')
        {
            let _ = CURRENT_USER.remove_tree(format!(r"Software\Classes\CLSID\{number}"));
        }
        let _ = names.remove_tree(id);
    }
}

/// Whether this is the app that Windows knows by `key`, or a part of it. A test copy is another app.
fn is_of(id: &str, key: &str) -> bool {
    let part = id.strip_prefix(key).filter(|part| part.is_empty() || part.starts_with('.'));
    part.is_some_and(|part| part != ".Test" && !part.starts_with(".Test."))
}

/// Windows remembers that a file came from the internet, and would ask about the app every time it starts.
pub fn forget_origin(file: &Path) {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = fs::remove_file(stream);
}

pub fn ask(title: &str, question: &str) -> Answer {
    ask_with(MB_YESNO, title, question)
}

pub fn ask_or_cancel(title: &str, question: &str) -> Answer {
    ask_with(MB_YESNOCANCEL, title, question)
}

fn ask_with(answers: MESSAGEBOX_STYLE, title: &str, question: &str) -> Answer {
    // SAFETY: both texts live longer than the window.
    #[allow(unsafe_code)]
    let answer = unsafe {
        let look = answers | MB_ICONQUESTION | MB_SETFOREGROUND;
        MessageBoxW(None, &HSTRING::from(question), &HSTRING::from(title), look)
    };
    match answer {
        IDYES => Answer::Yes,
        IDCANCEL => Answer::Cancel,
        _ => Answer::No,
    }
}

pub fn tell(title: &str, words: &str) {
    // SAFETY: both texts live longer than the window.
    #[allow(unsafe_code)]
    unsafe {
        MessageBoxW(None, &HSTRING::from(words), &HSTRING::from(title), MB_ICONERROR | MB_SETFOREGROUND);
    }
}

fn start_menu() -> io::Result<std::path::PathBuf> {
    let folder = dirs::data_dir().ok_or_else(|| io::Error::other("this user has no Start menu"))?;
    Ok(folder.join(r"Microsoft\Windows\Start Menu\Programs"))
}

/// The folder in it with everything of ours.
pub fn start_folder() -> io::Result<std::path::PathBuf> {
    Ok(start_menu()?.join(name()))
}

/// What a shortcut leads to.
pub struct Shortcut<'a> {
    pub program: &'a Path,
    /// What the program starts with.
    pub arguments: &'a str,
    /// What Windows says about it to whoever points at it.
    pub about: &'a str,
    /// How Windows knows the windows that belong to it.
    pub id: &'a str,
    /// The one of the program itself if there is no other.
    pub icon: Option<&'a Path>,
}

impl Shortcut<'_> {
    pub fn save(&self, link: &Path) -> io::Result<()> {
        // SAFETY: these calls get text that lives longer than they take, and objects that Windows itself has just made.
        #[allow(unsafe_code)]
        unsafe {
            // It may be there already, for a program with windows.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(&HSTRING::from(self.program))?;
            if let Some(folder) = self.program.parent() {
                shortcut.SetWorkingDirectory(&HSTRING::from(folder))?;
            }
            shortcut.SetArguments(&HSTRING::from(self.arguments))?;
            shortcut.SetDescription(&HSTRING::from(self.about))?;
            if let Some(icon) = self.icon {
                shortcut.SetIconLocation(&HSTRING::from(icon), 0)?;
            }
            let about: IPropertyStore = shortcut.cast()?;
            about.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(self.id))?;
            about.Commit()?;
            shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::is_of;

    #[test]
    fn a_test_copy_is_another_app() {
        assert!(is_of("PrivateHomeHub", "PrivateHomeHub"));
        assert!(is_of("PrivateHomeHub.messages", "PrivateHomeHub"));
        assert!(!is_of("PrivateHomeHub.Test.messages", "PrivateHomeHub"));
        assert!(!is_of("PrivateHomeHub.Test", "PrivateHomeHub"));
        assert!(!is_of("PrivateHomeHubs", "PrivateHomeHub"));
        assert!(is_of("PrivateHomeHub.Test.messages", "PrivateHomeHub.Test"));
    }
}
