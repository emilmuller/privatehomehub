use gpui_kit::prelude::*;
use gpui_kit::{Context, Window, div, px};
use hub_app::{Section, Seen};
use hub_setup::Opener;
use hub_ui::{ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, page, row, row_icon};

use crate::{NAME, handing};

pub const DEFAULT_APPS: Section = Section::new("default-apps", "Default apps", Icon::Link, |window, cx| {
    cx.new(|cx| DefaultApps::new(window, cx)).into()
})
.seen(Seen::App)
.setting()
.also("open links with, email links, default mail app, standardapper")
// Elsewhere there is no way to ask yet.
.if_possible(cfg!(windows));

/// Which program opens links and files that this app can open as well. The system decides that, so this page only says
/// how it is and leads there.
struct DefaultApps {
    /// In the order of the list, as soon as the system has answered. Nobody has to have chosen one.
    openers: Option<Vec<Option<Opener>>>,
}

impl DefaultApps {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Somebody who comes back from the settings of the system may have changed it.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.look(cx);
            }
        })
        .detach();
        let mut this = Self { openers: None };
        this.look(cx);
        this
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let look = || handing::all().map(|handles| hub_setup::opener(&handing::opens(handles).next()?)).collect();
        let openers = cx.background_spawn(async move { look() });
        cx.spawn(async move |this, cx| {
            let openers: Vec<_> = openers.await;
            let _ = this.update(cx, |this, cx| {
                this.openers = Some(openers);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for DefaultApps {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_installed = hub_setup::is_installed();
        let mut card = Card::new().flush();
        for (index, handles) in handing::all().enumerate() {
            let opener = self.openers.as_ref().and_then(|openers| openers.get(index));
            let is_ours = opener == Some(&Some(Opener::ThisApp));
            let now = opener.map(|opener| {
                let now = match opener {
                    Some(Opener::ThisApp) => NAME.to_owned(),
                    Some(Opener::Other(name)) => name.clone(),
                    None => "Not set".to_owned(),
                };
                let color = if is_ours { style.colors.text } else { style.colors.text_secondary };
                div().text_body(&style).text_color(color).child(now).into_any_element()
            });
            let change = Button::new(("change", index), "Change").disabled(!is_installed).on_click(|_, _, cx| {
                if let Some(settings) = hub_setup::openers_settings() {
                    cx.open_url(&settings);
                }
            });
            let actions = now.into_iter().chain([change.into_any_element()]).collect();
            let line = row(row_icon(handles.icon, cx), handles.name, handles.about, actions, index == 0, cx);
            card = card.child(line);
        }
        let only_installed = (!is_installed).then(|| {
            Notice::new(Tone::Info, "This copy isn't installed")
                .text(format!("Windows can only use the installed copy of {NAME} as a default app."))
        });
        let body = div().flex().flex_col().gap(px(16.)).children(only_installed).child(card);
        let words =
            "Choose which program opens links and files from other programs. You change this in Windows settings.";
        page("default-apps", "Default apps", words, body, cx)
    }
}
