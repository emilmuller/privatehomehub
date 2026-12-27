//! The apps that use the hub: which ones there are, what each may do, and letting new ones in.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, SharedString, Window, div, px};
use hub_app::{Connected, IsFor, Loaded, Meant, ToConnect, every_minute, icon_on_plate, words::ago};
use hub_client::protocol::apps::{AreaInfo, ConnectedApp, ConnectedApps};
use hub_ui::{
    ActiveStyle, Button, Card, Copyable, FormGroup, Icon, StyledText, close_dialog, dialog_buttons, in_order, leads_to,
    letter_tile, open_dialog, plate, row, section,
};

use crate::{
    decide::{About, Decide},
    look::permissions,
};

/// Letters in the code of an app that wants to connect.
pub const CODE: usize = 8;

/// The heading of what is added here.
const KIND: &str = "Apps that use your hub";

pub struct AppList {
    connected: Loaded<ConnectedApps>,
}

impl AppList {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["apps"],
            |this: &mut Self| &mut this.connected,
            |session| async move { session.connected_apps().await },
        );
        every_minute(cx);
        Self { connected: Loaded::Loading }
    }

    /// It opens what the app may do, where it can be disconnected too.
    fn app(&self, app: &ConnectedApp, areas: &[AreaInfo], first: bool, cx: &mut Context<Self>) -> AnyElement {
        let used = app.last_used_at.map_or_else(|| "Never used".into(), |moment| format!("Last used {}", ago(moment)));
        let from = app.website.iter().map(ToString::to_string);
        let text = from.chain(permissions(&app.allowed, areas)).chain([used]).collect::<Vec<_>>().join(" · ");
        let line = row(letter_tile(&app.name, px(36.), cx), app.name.clone(), text, vec![], first, cx);
        let known = app.clone();
        let open = cx.listener(move |this, _, window, cx| {
            if let Some(connected) = this.connected.ready() {
                decide(About::Known(known.clone()), connected, window, cx);
            }
        });
        leads_to(line, SharedString::from(format!("app-{}", app.id)), app.name.clone(), open, cx).into_any_element()
    }

    fn list(&self, connected: &ConnectedApps, cx: &mut Context<Self>) -> AnyElement {
        let apps = connected.apps.iter().enumerate();
        let apps = apps.map(|(index, app)| (app.id, self.app(app, &connected.areas, index == 0, cx)));
        let apps: Vec<_> = apps.collect();
        let known = connected.clone();
        let c = &cx.style().colors;
        let sign = plate(Icon::Server.size(px(18.)).text_color(c.text), c.subtle_hover);
        let addresses = row(sign, ADDRESSES, "For apps that ask for your hub's address.", vec![], false, cx);
        let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| show_addresses(&known, window, cx);
        let addresses = leads_to(addresses, "addresses", ADDRESSES, open, cx);
        Card::new().flush().child(in_order("apps", px(0.), apps)).child(addresses).into_any_element()
    }
}

/// Opens the dialog for one app.
fn decide(about: About, connected: &ConnectedApps, window: &mut Window, cx: &mut App) {
    Decide::open(about, connected.areas.clone(), connected.addresses.clone(), window, cx);
}

/// What a code looks like that an app shows. Hardly any name has as many letters and a digit or a dash among them.
fn is_code(words: &str) -> bool {
    let letters = words.chars().filter(char::is_ascii_alphanumeric).count();
    let is_only_that = words.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '-');
    letters == CODE && is_only_that && words.contains(|letter: char| letter.is_ascii_digit() || letter == '-')
}

impl Connected for AppList {
    fn is_empty(&self) -> Option<bool> {
        match &self.connected {
            Loaded::Loading => None,
            Loaded::Ready(connected) => Some(connected.apps.is_empty()),
            Loaded::Failed(_) => Some(false),
        }
    }

    fn to_connect(&self, _: &App) -> Vec<ToConnect> {
        let Some(connected) = self.connected.ready() else { return Vec::new() };
        let code = app(
            "app-code",
            "App that shows a code",
            "For AI apps and other newer apps, such as Claude",
            Icon::Named("plug"),
            connected,
            || About::Code(String::new()),
        );
        let password = app(
            "app-password",
            "App that needs a password",
            "For calendar apps and most others, such as Thunderbird",
            Icon::Key,
            connected,
            || About::New,
        );
        vec![code, password]
    }

    fn understands(&self, words: &str, _: &App) -> Vec<(Meant, ToConnect)> {
        let Some(connected) = self.connected.ready().filter(|_| is_code(words)) else { return Vec::new() };
        let code = words.to_owned();
        let name = format!("Connect the app that shows {words}");
        let about = "You see which app it is before it gets access";
        let app = app("app-this-code", name, about, Icon::Named("plug"), connected, move || About::Code(code.clone()));
        vec![(Meant::Surely, app)]
    }
}

fn app(
    key: &'static str,
    name: impl Into<SharedString>,
    about: &'static str,
    icon: Icon,
    connected: &ConnectedApps,
    which: impl Fn() -> About + 'static,
) -> ToConnect {
    let connected = connected.clone();
    ToConnect {
        key: key.into(),
        name: name.into(),
        about: about.into(),
        kind: KIND,
        is_for: IsFor::Chosen("You choose what they can access"),
        sign: icon_on_plate(icon),
        connect: Rc::new(move |window, cx| decide(which(), &connected, window, cx)),
    }
}

const ADDRESSES: &str = "Server addresses";

/// What to enter in an app that asks where the hub is.
fn show_addresses(connected: &ConnectedApps, window: &mut Window, cx: &mut App) {
    let connected = connected.clone();
    open_dialog(ADDRESSES, px(520.), move |_, cx| cx.new(|_| Addresses(connected)), window, cx);
}

struct Addresses(ConnectedApps);

impl Render for Addresses {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let hub = self.0.addresses.first().cloned().unwrap_or_default();
        let known = self.0.areas.iter().filter_map(|area| Some((area, area.path.as_ref()?)));
        let rows = known.enumerate();
        let rows = rows
            .map(|(index, (area, path))| Copyable::new(("address", index), area.name.clone(), format!("{hub}{path}")));
        let only_here = hub
            .starts_with("http://")
            .then_some("They only work on the hub's computer until HTTPS is set up. An administrator can do that.");
        // Windows has the files in File Explorer already, without an app or a password.
        let explorer =
            cfg!(windows).then_some("To see your hub's files in Windows, use File Explorer in Settings instead.");
        let words =
            ["Enter these in apps that ask for your hub's address."].into_iter().chain(only_here).chain(explorer);
        let words = words.collect::<Vec<_>>().join(" ");
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).child(words))
            .child(FormGroup::new().children(rows))
            .child(dialog_buttons(done, div(), None, cx))
    }
}

impl Render for AppList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.connected {
            Loaded::Ready(connected) => self.list(connected, cx),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        section(KIND, "They only get the access you allow, and only to your account.", cx).child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_code_of_an_app() {
        for code in ["abcd-2345", "abcd2345", "abcd-efgh"] {
            assert!(is_code(code), "{code}");
        }
        for other in ["facebook", "notion", "example.com", "web-mail.com", "12 34 56 78"] {
            assert!(!is_code(other), "{other}");
        }
    }
}
