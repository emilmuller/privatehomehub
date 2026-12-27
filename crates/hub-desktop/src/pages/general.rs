use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Subscription, Window, div, px};
use hub_app::{Account, Loaded, Part, Section, Seen, go_to};
use hub_client::protocol::StartByItself;
use hub_pages_ui::pages::YOUR_HOME;
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, key_caps, on_off, page, row, row_icon, smooth,
};

use crate::{
    anywhere::{self, Anywhere, Trouble},
    at_taskbar::{self, AtTaskbar},
    menus, remember, start_by_itself,
};

pub const GENERAL: Section = Section::new("general", "General", Icon::Settings, |_, cx| cx.new(General::new).into())
    .seen(Seen::App)
    .setting()
    .parts(&[
        Part::of(SHORTCUT, Icon::Named("keyboard")),
        Part::of(ON_TASKBAR, Icon::Assistant),
        Part::of(START_WITH, Icon::Power).also("open at startup, launch automatically, autostart, starter av seg selv"),
    ]);

const SHORTCUT: &str = "Keyboard shortcut for search";
const ON_TASKBAR: &str = "Assistant on the taskbar";
const START_WITH: &str = if cfg!(windows) { "Start with Windows" } else { "Start with the computer" };

/// How people get to the app on this computer while they use other programs, and whether it starts by itself.
struct General {
    /// Whether the app starts with the computer. Nothing if it cannot do that here.
    starts: Option<bool>,
    /// Whether the hub does, which matters if it is on the same computer. Only administrators can ask.
    hub_starts: Loaded<Option<StartByItself>>,
    trouble: Option<SharedString>,
    /// While somebody presses the keys they want.
    listens: Option<Subscription>,
    /// Why the keys they pressed cannot be the shortcut.
    refused: Option<SharedString>,
}

impl General {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Anywhere>(|_, cx| cx.notify()).detach();
        cx.observe_global::<AtTaskbar>(|_, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            if this.listens.is_some() {
                anywhere::resume(cx);
            }
        })
        .detach();
        let Account { session, me } = cx.global::<Account>().clone();
        if me.role.is_in_charge() && session.hub().is_here() {
            Loaded::follow(
                cx,
                &["start-by-itself"],
                |this: &mut Self| &mut this.hub_starts,
                |session| async move { session.starts_by_itself().await },
            );
        }
        let starts = start_by_itself::is_possible().then(start_by_itself::is_on);
        Self { starts, hub_starts: Loaded::Loading, trouble: None, listens: None, refused: None }
    }

    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refused = None;
        anywhere::pause(cx);
        let (page, here) = (cx.weak_entity(), window.window_handle());
        // Before anything else hears of them, because in the app they may have a meaning too.
        self.listens = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == here {
                cx.stop_propagation();
                let _ = page.update(cx, |page, cx| page.press(&event.keystroke, cx));
            }
        }));
        cx.notify();
    }

    fn press(&mut self, pressed: &gpui_kit::Keystroke, cx: &mut Context<Self>) {
        if pressed.key == "escape" {
            return self.stop(cx);
        }
        let Some(keys) = anywhere::keys_of(pressed) else {
            let least = if cfg!(target_os = "macos") { "⌃, ⌥, ⇧ and ⌘" } else { "Ctrl, Alt and Shift" };
            self.refused = Some(format!("Press at least two of {least}, and a letter or a number.").into());
            return cx.notify();
        };
        match anywhere::choose(keys, cx) {
            Ok(()) => self.stop(cx),
            Err(trouble) => {
                self.refused = Some(why(trouble, &anywhere::name(keys)));
                // They are asked for another one, so the old one has to stay out of the way.
                anywhere::pause(cx);
                cx.notify();
            }
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        (self.listens, self.refused) = (None, None);
        if !cx.global::<Anywhere>().works() {
            anywhere::resume(cx);
        }
        cx.notify();
    }

    fn shortcut(&self, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let c = &style.colors;
        let Anywhere { keys, is_on, trouble, .. } = *cx.global::<Anywhere>();
        let listens = self.listens.is_some();
        let mut actions = Vec::new();
        if listens {
            let words = div().text_body(&style).text_color(c.accent_text).child("Press the new shortcut");
            actions.push(words.into_any_element());
            let stop = cx.listener(|this, _, _, cx| this.stop(cx));
            actions.push(Button::cancel("cancel").on_click(stop).into_any_element());
        } else {
            actions.push(key_caps(anywhere::names(keys), cx).into_any_element());
            let listen = cx.listener(|this, _, window, cx| this.listen(window, cx));
            actions.push(Button::new("change", "Change").on_click(listen).into_any_element());
            let turn = on_off("on", SHORTCUT, is_on, cx, |on, _, cx| anywhere::turn(on, cx));
            actions.push(turn.into_any_element());
        }
        let trouble = trouble.filter(|_| !listens).map(|trouble| why(trouble, &anywhere::name(keys)));
        let trouble = self.refused.clone().or(trouble);
        let notice = trouble
            .map(|words| div().px(px(16.)).pb(px(16.)).child(Notice::new(Tone::Caution, words)).into_any_element());
        Card::new()
            .flush()
            .child(row(
                row_icon(Icon::Named("keyboard"), cx),
                SHORTCUT,
                "Find something, add an event or a task, or ask your assistant while you use other programs.",
                actions,
                true,
                cx,
            ))
            .child(smooth("trouble").children(notice))
    }

    fn start(&mut self, on: bool, cx: &mut Context<Self>) {
        self.trouble = None;
        match start_by_itself::set(on) {
            Ok(()) => self.starts = Some(on),
            Err(error) => {
                tracing::warn!(%error, "the app cannot start by itself");
                let system = if cfg!(windows) { "Windows" } else { "the computer" };
                self.trouble = Some(format!("Couldn't change this. Check the startup settings of {system}.").into());
            }
        }
        cx.notify();
    }

    fn starting(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| this.start(*on, cx));
        let pick = on_off("starts", START_WITH, on, cx, move |on, window, cx| turn(&on, window, cx));
        let place = if cfg!(windows) { "It runs in the system tray" } else { "It runs in the Dock" };
        let about = if remember::comes_in_quietly() {
            format!("Get notifications without opening the app. {place}.")
        } else {
            format!("{place}. Notifications start once you've signed in.")
        };
        let line = row(row_icon(Icon::Power, cx), START_WITH, about, vec![pick.into_any_element()], true, cx);
        // Without its hub the app can wait as long as it likes.
        let is_alone = on && self.hub_starts.ready().copied().flatten().is_some_and(|hub| !hub.on);
        let hub = is_alone.then(|| {
            let open = Button::new("hub", "Open settings").on_click(|_, _, cx| go_to(YOUR_HOME.id, cx));
            div().px(px(16.)).pb(px(16.)).child(
                Notice::new(Tone::Info, "Your hub doesn't start with this computer")
                    .text("You won't get notifications until it runs.")
                    .child(div().pt(px(10.)).flex().child(open)),
            )
        });
        Card::new().flush().child(line).children(hub)
    }

    /// Where programs cannot have such a shortcut, the desktop can.
    fn by_hand(cx: &mut Context<Self>) -> Card {
        let program = std::env::current_exe().map_or_else(|_| "homehub".into(), |path| path.display().to_string());
        let command = format!("{program} {}", menus::SEARCH);
        let copied = command.clone();
        let copy = Button::new("copy", "Copy command").on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copied.clone()));
        });
        let words = "Add a custom shortcut in the keyboard settings of your desktop. Let it run this command:";
        Card::new().flush().child(row(
            row_icon(Icon::Named("keyboard"), cx),
            SHORTCUT,
            format!("{words} {command}"),
            vec![copy.into_any_element()],
            true,
            cx,
        ))
    }
}

fn why(trouble: Trouble, keys: &str) -> SharedString {
    match trouble {
        Trouble::Taken => format!("Another program already uses {keys}. Choose a different shortcut.").into(),
        Trouble::Failed => format!("{keys} can't be used as a shortcut here. Choose a different one.").into(),
    }
}

impl Render for General {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let shortcut = if anywhere::is_possible() { self.shortcut(cx) } else { Self::by_hand(cx) };
        let taskbar = at_taskbar::is_possible().then(|| {
            let is_on = cx.global::<AtTaskbar>().is_on;
            let turn = on_off("taskbar", ON_TASKBAR, is_on, cx, |on, _, cx| at_taskbar::turn(on, cx));
            Card::new().flush().child(row(
                row_icon(Icon::Assistant, cx),
                ON_TASKBAR,
                "Ask from any program, and get the answer above the taskbar. The field is hidden when the taskbar is full.",
                vec![turn.into_any_element()],
                true,
                cx,
            ))
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_body(&style)
            .text_color(style.colors.text)
            .child(
                smooth("start-trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(shortcut)
            .children(taskbar)
            .children(self.starts.map(|on| self.starting(on, cx)));
        page("general", "General", "How the app works on this computer.", body, cx)
    }
}
