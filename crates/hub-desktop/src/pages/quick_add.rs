use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Subscription, Window, div, px};
use hub_app::{Part, Section};
use hub_ui::{ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, key_caps, on_off, page, row, smooth};

use crate::{
    anywhere::{self, Anywhere, Trouble},
    at_taskbar::{self, AtTaskbar},
    menus,
    quick_add::open,
};

pub const QUICK_ADD: Section =
    Section::new("quick-add", "Quick access", Icon::Add, |_, cx| cx.new(QuickAddPage::new).into()).setting().parts(&[
        Part::of("Quick add", Icon::Add),
        Part::of("Keyboard shortcut", Icon::Named("keyboard")),
        Part::of("Assistant on the taskbar", Icon::Assistant),
    ]);

/// The shortcut that opens quick add from every program.
struct QuickAddPage {
    /// While somebody presses the keys they want.
    listens: Option<Subscription>,
    /// Why the keys they pressed cannot be the shortcut.
    refused: Option<SharedString>,
}

impl QuickAddPage {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Anywhere>(|_, cx| cx.notify()).detach();
        cx.observe_global::<AtTaskbar>(|_, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            if this.listens.is_some() {
                anywhere::resume(cx);
            }
        })
        .detach();
        Self { listens: None, refused: None }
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
            let turn = on_off("on", "Keyboard shortcut", is_on, cx, |on, _, cx| anywhere::turn(on, cx));
            actions.push(turn.into_any_element());
        }
        let trouble = trouble.filter(|_| !listens).map(|trouble| why(trouble, &anywhere::name(keys)));
        let trouble = self.refused.clone().or(trouble);
        let notice = trouble
            .map(|words| div().px(px(16.)).pb(px(16.)).child(Notice::new(Tone::Caution, words)).into_any_element());
        Card::new()
            .flush()
            .child(row(
                Icon::Named("keyboard").size(px(24.)),
                "Keyboard shortcut",
                "Works in every program while Private Home Hub is running.",
                actions,
                true,
                cx,
            ))
            .child(smooth("trouble").children(notice))
    }

    /// Where programs cannot have such a shortcut, the desktop can.
    fn by_hand(cx: &mut Context<Self>) -> Card {
        let program = std::env::current_exe().map_or_else(|_| "homehub".into(), |path| path.display().to_string());
        let command = format!("{program} {}", menus::QUICK_ADD);
        let copied = command.clone();
        let copy = Button::new("copy", "Copy command").on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copied.clone()));
        });
        let words = "Add a custom shortcut in the keyboard settings of your desktop. Let it run this command:";
        Card::new().flush().child(row(
            Icon::Named("keyboard").size(px(24.)),
            "Keyboard shortcut",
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

impl Render for QuickAddPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let shortcut = if anywhere::is_possible() { self.shortcut(cx) } else { Self::by_hand(cx) };
        let open = Button::new("open", "Open").on_click(|_, _, cx| open(cx));
        let what = Card::new().flush().child(row(
            Icon::Add.size(px(24.)),
            "Quick add",
            "Type an event or a task and check the date and calendar before you save it. Tab chooses the next calendar, and Enter saves.",
            vec![open.into_any_element()],
            true,
            cx,
        ));
        let taskbar = at_taskbar::is_possible().then(|| {
            let is_on = cx.global::<AtTaskbar>().is_on;
            let turn = on_off("taskbar", "Assistant on the taskbar", is_on, cx, |on, _, cx| at_taskbar::turn(on, cx));
            Card::new().flush().child(row(
                Icon::Assistant.size(px(24.)),
                "Assistant on the taskbar",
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
            .child(what)
            .child(shortcut)
            .children(taskbar);
        let words = "Add an event or ask the assistant while you use other programs.";
        page("quick-add", "Quick access", words, body, cx)
    }
}
