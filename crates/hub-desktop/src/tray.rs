//! The icon by the clock on Windows. With it the app goes on without a window, so that reminders and messages still come.
//! On a Mac the Dock does the same. On Linux not every desktop has a place for it, so there the app ends with its last
//! window.

use gpui_kit::{App, QuitMode};

#[cfg(target_os = "windows")]
pub fn init(cx: &mut App) {
    let show = |cx: &mut App| {
        let shown = windows::show(cx).inspect_err(|error| tracing::warn!(%error, "there is no icon by the clock"));
        if shown.is_ok() {
            cx.set_quit_mode(QuitMode::Explicit);
        }
        shown.is_ok()
    };
    if show(cx) {
        return;
    }
    // Right after somebody signed in to the computer, there may be no taskbar yet.
    cx.spawn(async move |cx| {
        for _ in 0..12 {
            cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
            if cx.update(show) {
                return;
            }
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
pub fn init(cx: &mut App) {
    cx.set_quit_mode(QuitMode::Explicit);
}

/// A window that is on its way counts too. Somebody who picks an app in the search closes the search with that, and there
/// may be no other window at that moment.
#[cfg(target_os = "linux")]
pub fn init(cx: &mut App) {
    /// How long whatever closed a window has to ask for the next one.
    const MOMENT: std::time::Duration = std::time::Duration::from_millis(500);
    cx.set_quit_mode(QuitMode::Explicit);
    cx.on_window_closed(|cx, _| {
        if !cx.windows().is_empty() {
            return;
        }
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(MOMENT).await;
                if !cx.update(|cx| hub_app::is_opening(cx) || crate::desk::is_opening_home(cx)) {
                    break;
                }
            }
            cx.update(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            });
        })
        .detach();
    })
    .detach();
}

#[cfg(target_os = "windows")]
mod windows {
    use std::{rc::Rc, sync::Arc};

    use gpui_kit::{App, Global};
    use hub_app::{About, Account, Badges, Nudge, Or, Says, nudge, take_back, when_badges, when_none_is_left};
    use hub_ui::clock_icon;
    use tokio::sync::mpsc;
    use tray_icon::{
        MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, accelerator::Accelerator},
    };

    use crate::{
        NAME, anywhere::Anywhere, assistant_panel, commands, desk, look, quick_add, search, sections::SETTINGS,
        single::Ask, start_by_itself,
    };

    /// The icon goes away with this.
    struct Tray {
        icon: TrayIcon,
        /// The line of the menu that says which keys do the same.
        quick_add: MenuItem,
        /// How many new things it speaks of.
        new: usize,
    }

    impl Global for Tray {}

    enum Asked {
        Open,
        QuickAdd,
        Assistant,
        Search,
        Widgets,
        Settings,
        Quit,
    }

    pub fn show(cx: &mut App) -> Result<(), Box<dyn std::error::Error>> {
        let item = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
        let quick = item("quick-add", "Quick add");
        let menu = Menu::with_items(&[
            &item("open", "Open"),
            &quick,
            &item("assistant", "Ask the assistant"),
            &item("search", "Search"),
            &item("widgets", hub_widgets_ui::WIDGETS.name),
            &item("settings", "Settings"),
            &PredefinedMenuItem::separator(),
            &item("quit", "Quit"),
        ])?;
        let icon = TrayIconBuilder::new()
            .with_tooltip(NAME)
            // The same as the program itself has, see `build.rs`.
            .with_icon(tray_icon::Icon::from_resource(1, None)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        cx.set_global(Tray { icon, quick_add: quick, new: 0 });
        cx.observe_global::<Anywhere>(say_keys).detach();
        say_keys(cx);
        when_badges(say_what_is_new, cx);
        say_what_is_new(cx);

        // Both come in the middle of what Windows is doing with the app, so they have to wait for their turn.
        let (say, mut said) = mpsc::unbounded_channel();
        let clicked = say.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let is_click = matches!(
                event,
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
            );
            if is_click {
                let _ = clicked.send(Asked::Open);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = say.send(match event.id.as_ref() {
                "quick-add" => Asked::QuickAdd,
                "assistant" => Asked::Assistant,
                "search" => Asked::Search,
                "widgets" => Asked::Widgets,
                "settings" => Asked::Settings,
                "quit" => Asked::Quit,
                _ => Asked::Open,
            });
        })));
        cx.spawn(async move |cx| {
            while let Some(asked) = said.recv().await {
                cx.update(|cx| match asked {
                    Asked::QuickAdd => quick_add::open(cx),
                    Asked::Assistant => assistant_panel::open(cx),
                    Asked::Search => search::open(cx),
                    Asked::Widgets => desk::does(Ask::Thing(hub_widgets_ui::WIDGETS.id.into()), cx),
                    Asked::Settings => desk::does(Ask::Thing(SETTINGS.into()), cx),
                    Asked::Open => desk::open_hub(cx),
                    Asked::Quit => commands::quit(cx),
                });
            }
        })
        .detach();

        when_none_is_left(
            |cx| {
                if Account::is_in(cx) && look::says_it_stays(cx) {
                    let starts = start_by_itself::is_possible() && start_by_itself::is_on();
                    let words = if starts {
                        "You'll keep getting messages and reminders. It also starts with Windows, which you can turn off \
                         in Settings > Notifications."
                    } else {
                        "You'll keep getting messages and reminders."
                    };
                    nudge(
                        Nudge {
                            id: "still-here".into(),
                            about: About::App,
                            says: Says::openly("Still running in the system tray", words),
                            open: Rc::new(desk::open_hub),
                            or: Some(Or::Press("Quit".into(), Rc::new(commands::quit))),
                            thing: None,
                        },
                        cx,
                    );
                    // It is right on top of the icon that it is about, and of no use later.
                    cx.spawn(async |cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
                        cx.update(|cx| take_back("still-here", cx));
                    })
                    .detach();
                }
            },
            cx,
        );
        Ok(())
    }

    /// Shows in the menu which keys open quick add from everywhere.
    fn say_keys(cx: &mut App) {
        let anywhere = cx.global::<Anywhere>();
        let keys = anywhere.works().then(|| Accelerator::new(anywhere.keys.mods, anywhere.keys.key));
        if let Err(error) = cx.global::<Tray>().quick_add.set_accelerator(keys) {
            tracing::warn!(%error, "the menu by the clock cannot say the shortcut");
        }
    }

    /// A dot, for when no window is open that says it, and how much there is for whoever points at it.
    fn say_what_is_new(cx: &mut App) {
        let new = cx.try_global::<Badges>().map_or(0, |badges| badges.all().map(|(_, count)| count).sum());
        let before = cx.global::<Tray>().new;
        if new == before {
            return;
        }
        let picture = ((new > 0) != (before > 0)).then(|| clock_icon(new > 0, cx)).flatten();
        let tray = cx.global_mut::<Tray>();
        tray.new = new;
        let picture = picture.map(|(picture, side)| tray_icon::Icon::from_rgba(picture, side, side));
        let icon = picture.map_or(Ok(()), |icon| match icon {
            Ok(icon) => tray.icon.set_icon(Some(icon)).map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        });
        let words = if new > 0 { format!("{NAME}, {new} new") } else { NAME.into() };
        if let Err(error) = icon.and_then(|()| tray.icon.set_tooltip(Some(words)).map_err(|error| error.to_string())) {
            tracing::warn!(error, "the icon by the clock does not say what is new");
        }
    }
}
