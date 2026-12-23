//! The icon by the clock on Windows. With it the app goes on without a window, so that reminders and messages still come.
//! On a Mac the Dock does the same. On Linux not every desktop has a place for it, so there the app ends with its last
//! window.

use gpui_kit::{App, QuitMode};

#[cfg(target_os = "windows")]
pub fn init(cx: &mut App) {
    match windows::show(cx) {
        Ok(()) => cx.set_quit_mode(QuitMode::Explicit),
        Err(error) => tracing::warn!(%error, "there is no icon by the clock"),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn init(cx: &mut App) {
    cx.set_quit_mode(if cfg!(target_os = "macos") { QuitMode::Explicit } else { QuitMode::LastWindowClosed });
}

#[cfg(target_os = "windows")]
mod windows {
    use std::{rc::Rc, sync::Arc, time::Duration};

    use gpui_kit::{App, Global};
    use hub_app::{Account, Nudge, nudge};
    use hub_ui::Icon;
    use tokio::sync::mpsc;
    use tray_icon::{
        MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };

    use crate::{NAME, commands, desk, look, search};

    /// The icon goes away with this.
    struct Tray {
        _icon: TrayIcon,
    }

    impl Global for Tray {}

    enum Asked {
        Open,
        Search,
        Settings,
        Quit,
    }

    pub fn show(cx: &mut App) -> Result<(), Box<dyn std::error::Error>> {
        let item = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
        let menu = Menu::with_items(&[
            &item("open", "Open"),
            &item("search", "Search everything"),
            &item("settings", "Settings"),
            &PredefinedMenuItem::separator(),
            &item("quit", "Close completely"),
        ])?;
        let icon = TrayIconBuilder::new()
            .with_tooltip(NAME)
            // The same as the program itself has, see `app.rc`.
            .with_icon(tray_icon::Icon::from_resource(1, None)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        cx.set_global(Tray { _icon: icon });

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
                "search" => Asked::Search,
                "settings" => Asked::Settings,
                "quit" => Asked::Quit,
                _ => Asked::Open,
            });
        })));
        cx.spawn(async move |cx| {
            while let Some(asked) = said.recv().await {
                cx.update(|cx| match asked {
                    Asked::Search => search::open(cx),
                    Asked::Settings if Account::is_in(cx) => desk::open_settings(None, cx),
                    Asked::Open | Asked::Settings => desk::show_home(cx),
                    Asked::Quit => commands::quit(cx),
                });
            }
        })
        .detach();

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() && Account::is_in(cx) && look::says_it_stays(cx) {
                nudge(
                    Nudge {
                        id: "still-here".into(),
                        icon: Icon::Bell,
                        color: None,
                        title: "Still here, by the clock".into(),
                        words: Rc::new(|| "Reminders and messages keep coming.".into()),
                        stays: Duration::from_secs(12),
                        open: Rc::new(desk::show_home),
                        or: Some(("Close completely".into(), Rc::new(commands::quit))),
                    },
                    cx,
                );
            }
        })
        .detach();
        Ok(())
    }
}
