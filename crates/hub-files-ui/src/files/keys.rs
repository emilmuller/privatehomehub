//! What the keys do.

use std::{
    rc::Rc,
    time::Duration,
};

use gpui_kit::{Action, App, Context, KeyBinding, KeyBindingContextPredicate, KeyDownEvent, Window, actions};
use hub_tasks::Instant;
use hub_ui::give_up_lasso;
use hub_views::files::{deeds::Deed, places::Where};

use super::Explorer;

pub const CONTEXT: &str = "Files";

// The app uses some of these keys for something else. In the files they do what people know from their computer.
actions!(files, [MakeFolder, LookHuge, LookLarge, LookSmall, LookDetails]);

/// Every page calls this, and the first one is enough.
pub fn init(cx: &mut App) {
    struct Bound;
    impl gpui_kit::Global for Bound {}
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    let mac = cfg!(target_os = "macos");
    let looks: [Box<dyn Action>; 4] =
        [Box::new(LookHuge), Box::new(LookLarge), Box::new(LookSmall), Box::new(LookDetails)];
    let mut keys = vec![(if mac { "cmd-shift-n" } else { "ctrl-shift-n" }.to_owned(), MakeFolder.boxed_clone())];
    for (look, (digit, sign)) in looks.into_iter().zip([("1", "!"), ("2", "@"), ("3", "#"), ("4", "$")]) {
        keys.push((format!("{}-{digit}", if mac { "cmd-shift" } else { "ctrl-shift" }), look.boxed_clone()));
        // Linux only tells which sign is on the key.
        if cfg!(target_os = "linux") {
            keys.push((format!("ctrl-{sign}"), look));
        }
    }
    let context: Rc<_> = KeyBindingContextPredicate::parse(CONTEXT).expect("a word").into();
    // Where the digits are depends on the keyboard.
    let bound = keys.into_iter().filter_map(|(keys, action)| {
        KeyBinding::load(&keys, action, Some(context.clone()), true, None, cx)
            .inspect_err(|error| tracing::warn!("No shortcut {keys}: {error}"))
            .ok()
    });
    let bound: Vec<_> = bound.collect();
    cx.bind_keys(bound);
}

/// A shortcut the way it is written on this system.
pub fn keys(windows: &str) -> String {
    if cfg!(target_os = "macos") {
        let signs = [("Ctrl+", "⌘"), ("Shift+", "⇧"), ("Alt+", "⌥"), ("Enter", "↩"), ("Delete", "⌫")];
        signs.iter().fold(windows.to_owned(), |keys, (name, sign)| keys.replace(name, sign))
    } else {
        windows.to_owned()
    }
}

impl Explorer {
    pub(super) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Somebody writes something, or looks at a photo.
        if self.viewer.is_some() || self.is_renaming(window, cx) || self.typing.is_some() {
            return;
        }
        let keys = event.keystroke.modifiers;
        let main = keys.secondary(cx);
        let key = event.keystroke.key.as_str();
        // These work wherever somebody is on the page, also in the search.
        let known = match key {
            "left" if keys.alt => {
                self.go_back(window, cx);
                true
            }
            "right" if keys.alt => {
                self.go_ahead(window, cx);
                true
            }
            "up" if keys.alt || cfg!(target_os = "macos") && main => {
                self.go_up(window, cx);
                true
            }
            "[" if cfg!(target_os = "macos") && main => {
                self.go_back(window, cx);
                true
            }
            "]" if cfg!(target_os = "macos") && main => {
                self.go_ahead(window, cx);
                true
            }
            "l" if main => {
                self.start_typing(window, cx);
                true
            }
            "d" if keys.alt => {
                self.start_typing(window, cx);
                true
            }
            "f" if main => {
                self.search.update(cx, |search, cx| search.focus(window, cx));
                true
            }
            "f3" => {
                self.search.update(cx, |search, cx| search.focus(window, cx));
                true
            }
            "f5" => {
                self.load(cx);
                true
            }
            "p" if keys.alt => {
                self.turn_aside(cx);
                true
            }
            // The tree has the other keys for itself.
            _ if self.tree_keys.is_focused(window) => main && self.on_key_in_files(event, window, cx),
            _ => self.focus.is_focused(window) && self.on_key_in_files(event, window, cx),
        };
        if known {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_key_in_files(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let keys = event.keystroke.modifiers;
        let main = keys.secondary(cx);
        let page = (self.scroll.0.borrow().base_handle.bounds().size.height.as_f32()
            / self.grid(window, cx).row_height())
        .floor()
        .max(1.) as isize;
        let columns = self.columns as isize;
        match event.keystroke.key.as_str() {
            "escape" if give_up_lasso(self, cx) => {}
            "escape" if self.is_previewing() => self.end_preview(cx),
            "escape" if self.hold_nothing(cx) => {}
            "escape" if !self.chosen.is_empty() => self.chosen.clear(),
            "enter" if keys.alt => self.act(Deed::About, &self.all_chosen(), window, cx),
            "enter" if main => self.act(Deed::Tab, &self.all_chosen(), window, cx),
            "enter" | "o" if event.keystroke.key == "enter" || main => {
                self.act(Deed::Open, &self.all_chosen(), window, cx);
            }
            "a" if main => self.chosen.choose_all(self.ids()),
            "c" if main => self.hold(&self.all_chosen(), false, cx),
            "x" if main => self.hold(&self.all_chosen(), true, cx),
            "v" if main => {
                if let Some(target) = self.folders.read(cx).target(&self.here) {
                    self.paste(target, cx);
                }
            }
            "s" if main => self.save(self.all_chosen(), window, cx),
            "delete" if keys.shift || self.here == Where::Trash => {
                self.act(Deed::Erase, &self.all_chosen(), window, cx);
            }
            "delete" => self.act(Deed::Trash, &self.all_chosen(), window, cx),
            "backspace" if cfg!(target_os = "macos") && main => {
                self.act(Deed::Trash, &self.all_chosen(), window, cx);
            }
            "backspace" if self.back.is_empty() => self.go_up(window, cx),
            "backspace" => self.go_back(window, cx),
            "f2" if self.here != Where::Trash => {
                if let [file] = self.all_chosen().as_slice() {
                    self.rename(file, window, cx);
                }
            }
            "space" if self.letters.1.elapsed() > PAUSE => self.turn_preview(window, cx),
            "left" => self.step(-1, keys.shift, cx),
            "right" => self.step(1, keys.shift, cx),
            "up" => self.step(-columns, keys.shift, cx),
            "down" => self.step(columns, keys.shift, cx),
            "pageup" => self.step(-columns * page, keys.shift, cx),
            "pagedown" => self.step(columns * page, keys.shift, cx),
            "home" => self.step(isize::MIN, keys.shift, cx),
            "end" => self.step(isize::MAX, keys.shift, cx),
            _ if keys.control || keys.alt || keys.platform => return false,
            _ => match event.keystroke.key_char.clone() {
                Some(letter) if !letter.chars().any(char::is_control) => self.jump(&letter, cx),
                _ => return false,
            },
        }
        true
    }

    /// Chooses the one that is this far from the last one, or everything on the way there.
    fn step(&mut self, by: isize, reach: bool, cx: &mut Context<Self>) {
        let ids = self.ids();
        if ids.is_empty() {
            return;
        }
        let now = self.chosen.last().and_then(|last| ids.iter().position(|id| *id == last));
        let next = match now {
            Some(now) => now.saturating_add_signed(by).min(ids.len() - 1),
            None if by == isize::MAX => ids.len() - 1,
            None => 0,
        };
        if reach {
            self.chosen.reach(next, ids);
        } else {
            self.chosen.only(ids[next]);
        }
        self.bring_into_view(next);
        self.look_aside(cx);
    }

    /// Goes to the next file whose name begins with what somebody types.
    fn jump(&mut self, letter: &str, cx: &mut Context<Self>) {
        if self.letters.1.elapsed() > PAUSE {
            self.letters.0.clear();
        }
        self.letters.0.push_str(&letter.to_lowercase());
        self.letters.1 = Instant::now();
        let typed = self.letters.0.clone();
        // The same letter again and again goes through all that begin with it.
        let mut letters = typed.chars();
        let first = letters.next();
        let same = letters.clone().count() > 0 && letters.all(|letter| Some(letter) == first);
        let wanted = if same { typed.chars().take(1).collect() } else { typed.clone() };
        let files = self.files();
        let now = self.chosen.last().and_then(|last| files.iter().position(|file| file.id == last));
        // While a word grows, the file that is chosen may still be the one.
        let start = now.map_or(0, |now| now + usize::from(same || typed.chars().count() == 1));
        let fits = |index: &usize| files[*index].name.to_lowercase().starts_with(&wanted);
        let found = (0..files.len()).map(|step| (start + step) % files.len()).find(fits);
        if let Some(found) = found {
            self.chosen.only(files[found].id);
            self.bring_into_view(found);
            self.look_aside(cx);
        }
    }
}

/// After this long, letters begin a new word.
const PAUSE: Duration = Duration::from_millis(900);
