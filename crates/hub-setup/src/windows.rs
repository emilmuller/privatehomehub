//! What Windows has to know about programs that somebody installs: the Start menu, and the list of apps in its settings.

use std::{fs, io, path::Path};

use hub_keeper::is_tryout;
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
            StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink},
        UI::WindowsAndMessaging::{IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW},
    },
    core::{HSTRING, Interface},
};
use windows_registry::CURRENT_USER;

use crate::Answer;

const ENTRIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
/// How Windows starts programs when somebody signs in.
const STARTS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
];

/// What people see in the Start menu and in the settings.
fn name() -> &'static str {
    if is_tryout() { "Private Home Hub (test)" } else { "Private Home Hub" }
}

/// What Windows calls the hub when it starts it, and where it keeps what it knows about the programs.
fn key() -> &'static str {
    if is_tryout() { "PrivateHomeHub.Test" } else { "PrivateHomeHub" }
}

fn entry() -> String {
    format!(r"{ENTRIES}\{}", key())
}

/// Puts the app into the Start menu and into the list of installed apps. `id` is how the system knows it.
pub fn enter(programs: &Path, app: &Path, id: &str) -> io::Result<()> {
    shortcut(&start_menu()?.join(format!("{}.lnk", name())), app, id)?;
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
    Ok(())
}

/// The version of the app in that list.
pub fn installed_version() -> Option<String> {
    CURRENT_USER.open(entry()).ok()?.get_string("DisplayVersion").ok()
}

/// Says which version it is now, if the app is in that list.
pub fn keep_entry() -> io::Result<()> {
    let Ok(entry) = CURRENT_USER.options().read().write().open(entry()) else { return Ok(()) };
    let place = entry.get_string("InstallLocation").unwrap_or_default();
    let this = std::env::current_exe()?;
    // Another one, such as one that somebody builds, does not count.
    if this.parent() == Some(Path::new(&place))
        && entry.get_string("DisplayVersion").ok().as_deref() != Some(hub_release::VERSION)
    {
        entry.set_string("DisplayVersion", hub_release::VERSION)?;
    }
    Ok(())
}

/// Takes the programs away, and everything that leads to them.
pub fn take_away(programs: &Path) -> io::Result<()> {
    for link in [format!("{}.lnk", name()), format!("{} - Start the hub.lnk", name())] {
        let _ = fs::remove_file(start_menu()?.join(link));
    }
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

/// Windows remembers that a file came from the internet, and would ask about the app every time it starts.
pub fn forget_origin(file: &Path) {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = fs::remove_file(stream);
}

pub fn ask(title: &str, question: &str) -> Answer {
    // SAFETY: both texts live longer than the window.
    #[allow(unsafe_code)]
    let answer = unsafe {
        let look = MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND;
        MessageBoxW(None, &HSTRING::from(question), &HSTRING::from(title), look)
    };
    if answer == IDYES { Answer::Yes } else { Answer::No }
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

fn shortcut(link: &Path, program: &Path, id: &str) -> io::Result<()> {
    // SAFETY: these calls get text that lives longer than they take, and objects that Windows itself has just made.
    #[allow(unsafe_code)]
    unsafe {
        // It may be there already, for a program with windows.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shortcut.SetPath(&HSTRING::from(program))?;
        if let Some(folder) = program.parent() {
            shortcut.SetWorkingDirectory(&HSTRING::from(folder))?;
        }
        shortcut.SetDescription(&HSTRING::from("Your home, on your own computer"))?;
        let about: IPropertyStore = shortcut.cast()?;
        about.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(id))?;
        about.Commit()?;
        shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)?;
    }
    Ok(())
}
