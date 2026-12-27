//! The shortcut that opens [the search](crate::search) from every program, for as long as the app runs. Everyone who
//! uses this computer has the same one.

use std::{fs, io, path::PathBuf};

use global_hotkey::{
    Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use gpui_kit::{App, BorrowAppContext, Global, Keystroke};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::unbounded_channel;

use crate::{desk, single::Ask};

/// H is for the hub. On many keyboards Ctrl and Alt together are AltGr, and with most other letters that writes a sign
/// that people need, such as ń in Poland or ñ on an international keyboard. With H it writes nothing anywhere.
const USUAL: (Modifiers, Code) = (Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyH);

/// What this computer keeps of it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    on: bool,
    /// As [`HotKey`] writes itself, such as `control+alt+KeyH`.
    keys: String,
}

impl Default for Kept {
    fn default() -> Self {
        Self { on: true, keys: usual().to_string() }
    }
}

/// Why it does not work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trouble {
    /// Another program has it, or the system itself.
    Taken,
    Failed,
}

pub struct Anywhere {
    /// Asks the system. Nothing where no program can have such a shortcut.
    system: Option<GlobalHotKeyManager>,
    pub keys: HotKey,
    pub is_on: bool,
    /// The system tells us about the keys right now.
    is_held: bool,
    pub trouble: Option<Trouble>,
}

impl Global for Anywhere {}

/// Whether the system lets programs have such a shortcut. Wayland leaves it to the settings of the desktop.
pub fn is_possible() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|display| display.is_empty())
}

pub fn init(cx: &mut App) {
    let kept: Kept = load();
    let new =
        || GlobalHotKeyManager::new().inspect_err(|error| tracing::warn!(%error, "there are no global shortcuts"));
    let system = is_possible().then(new).and_then(Result::ok);
    let keys = kept.keys.parse().unwrap_or_else(|_| usual());
    let mut anywhere = Anywhere { system, keys, is_on: kept.on, is_held: false, trouble: None };
    anywhere.hold();
    cx.set_global(anywhere);

    // It comes in the middle of what the system is doing with the app, so it has to wait for its turn.
    let (say, mut said) = unbounded_channel();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            let _ = say.send(());
        }
    }));
    cx.spawn(async move |cx| {
        while said.recv().await.is_some() {
            cx.update(|cx| desk::does(Ask::Search, cx));
        }
    })
    .detach();
}

impl Anywhere {
    /// Asks the system for the keys, or gives them back.
    fn hold(&mut self) {
        let Some(system) = &self.system else { return };
        if std::mem::take(&mut self.is_held)
            && let Err(error) = system.unregister(self.keys)
        {
            tracing::warn!(%error, "a global shortcut could not be given back");
        }
        self.trouble = None;
        if self.is_on {
            match system.register(self.keys) {
                Ok(()) => self.is_held = true,
                Err(error) => {
                    tracing::warn!(%error, keys = %self.keys, "the shortcut for the search does not work");
                    let is_taken = matches!(error, Error::AlreadyRegistered(_));
                    self.trouble = Some(if is_taken { Trouble::Taken } else { Trouble::Failed });
                }
            }
        }
    }

    fn let_go(&mut self) {
        let is_on = std::mem::take(&mut self.is_on);
        self.hold();
        self.is_on = is_on;
    }

    /// Whether somebody can press the keys now, and it opens.
    pub fn works(&self) -> bool {
        self.is_held
    }
}

pub fn turn(on: bool, cx: &mut App) {
    cx.update_global::<Anywhere, _>(|anywhere, _| {
        anywhere.is_on = on;
        anywhere.hold();
        save(anywhere);
    });
}

/// Takes other keys. If the system does not let us have them, everything stays as it was.
pub fn choose(keys: HotKey, cx: &mut App) -> Result<(), Trouble> {
    cx.update_global::<Anywhere, _>(|anywhere, _| {
        let before = (anywhere.keys, anywhere.is_on);
        anywhere.let_go();
        (anywhere.keys, anywhere.is_on) = (keys, true);
        anywhere.hold();
        if let Some(trouble) = anywhere.trouble {
            (anywhere.keys, anywhere.is_on) = before;
            anywhere.hold();
            return Err(trouble);
        }
        save(anywhere);
        Ok(())
    })
}

/// While somebody chooses other keys, the ones they have now are only keys.
pub fn pause(cx: &mut App) {
    cx.update_global::<Anywhere, _>(|anywhere, _| anywhere.let_go());
}

pub fn resume(cx: &mut App) {
    cx.update_global::<Anywhere, _>(|anywhere, _| anywhere.hold());
}

fn usual() -> HotKey {
    HotKey::new(Some(USUAL.0), USUAL.1)
}

/// What somebody pressed, if it can be a shortcut for the whole computer: a letter, a number, the space bar or a function
/// key, and with it so many others that no program is likely to use the same.
pub fn keys_of(pressed: &Keystroke) -> Option<HotKey> {
    let held = pressed.modifiers;
    let modifiers = [
        (held.control, Modifiers::CONTROL),
        (held.alt, Modifiers::ALT),
        (held.shift, Modifiers::SHIFT),
        (held.platform, Modifiers::META),
    ];
    let modifiers: Modifiers = modifiers.into_iter().filter(|(is_held, _)| *is_held).map(|(_, one)| one).collect();
    let key = pressed.key.to_uppercase();
    let function = key.strip_prefix('F').and_then(|number| number.parse::<u8>().ok());
    let (code, least) = match key.as_bytes() {
        [b'A'..=b'Z'] => (format!("Key{key}"), 2),
        [b'0'..=b'9'] => (format!("Digit{key}"), 2),
        b"SPACE" => ("Space".to_owned(), 2),
        _ if function.is_some_and(|number| (1..=24).contains(&number)) => (key, 1),
        _ => return None,
    };
    if modifiers.iter().count() < least || modifiers == Modifiers::SHIFT {
        return None;
    }
    Some(HotKey::new(Some(modifiers), code.parse().ok()?))
}

/// The names of the keys, as they are written on the keyboards of this system.
pub fn names(keys: HotKey) -> Vec<String> {
    let (control, alt, shift, system) = match () {
        () if cfg!(target_os = "macos") => ("⌃", "⌥", "⇧", "⌘"),
        () if cfg!(windows) => ("Ctrl", "Alt", "Shift", "Win"),
        () => ("Ctrl", "Alt", "Shift", "Super"),
    };
    let modifiers =
        [(Modifiers::META, system), (Modifiers::CONTROL, control), (Modifiers::ALT, alt), (Modifiers::SHIFT, shift)];
    let mut names: Vec<String> =
        modifiers.iter().filter(|(one, _)| keys.mods.contains(*one)).map(|(_, name)| name.to_string()).collect();
    let key = keys.key.to_string();
    names.push(key.trim_start_matches("Key").trim_start_matches("Digit").to_owned());
    names
}

/// The same as one word, such as `Ctrl+Alt+H`.
pub fn name(keys: HotKey) -> String {
    names(keys).join(if cfg!(target_os = "macos") { "" } else { "+" })
}

/// The keys that open it now, for a menu or a list.
pub fn name_now(cx: &App) -> Option<String> {
    let anywhere = cx.global::<Anywhere>();
    anywhere.works().then(|| name(anywhere.keys))
}

fn save(anywhere: &Anywhere) {
    let kept = Kept { on: anywhere.is_on, keys: anywhere.keys.to_string() };
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(&kept)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the shortcut for the search could not be saved");
    }
}

fn load() -> Kept {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
}

fn file() -> Option<PathBuf> {
    Some(hub_app::folder()?.join("search-shortcut.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(keys: &'static str) -> Option<String> {
        keys_of(&Keystroke::parse(keys).unwrap()).map(|keys| keys.to_string())
    }

    #[test]
    fn only_what_no_program_is_likely_to_use_can_be_the_shortcut() {
        assert_eq!(pressed("ctrl-alt-h"), Some(usual().to_string()));
        assert_eq!(pressed("ctrl-shift-space").as_deref(), Some("shift+control+Space"));
        assert_eq!(pressed("ctrl-f9").as_deref(), Some("control+F9"));
        // Copying, writing a capital letter, reloading a page, and keys that are not on every keyboard.
        for keys in ["ctrl-c", "shift-a", "f5", "shift-f10", "h", "ctrl-alt-å", "ctrl-alt-delete"] {
            assert_eq!(pressed(keys), None, "{keys}");
        }
    }

    #[test]
    fn what_is_kept_is_the_same_later() {
        let keys = keys_of(&Keystroke::parse("ctrl-alt-shift-7").unwrap()).unwrap();
        assert_eq!(keys.to_string().parse::<HotKey>().unwrap(), keys);
        assert!(name(keys).ends_with('7'));
    }
}
