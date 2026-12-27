use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, AskHub, HomeLocation, HomeWeather, Loaded, Part, Section, Seen, failure};
use hub_client::{
    Error,
    protocol::{
        AWAY, Audience, FromAnywhere, HubKey, RemoteAccess, StartByItself, clean_name, web_address::WebAddressSetup,
    },
};
use hub_ui::{ActiveStyle, Button, Card, Field, Icon, Notice, StyledText, Tone, on_off, page, row, smooth, wide};

use super::{
    relay::relay,
    web_address::{set_up, web_address},
};
use crate::device::device;

pub const YOUR_HOME: Section =
    Section::new("your-home", "Your home", Icon::Home, |window, cx| cx.new(|cx| YourHome::new(window, cx)).into())
        .seen(Seen::By(Audience::Home, &[(Icon::Edit, "Only administrators can change these settings.")]))
        .setting()
        .also("family name, house, hjemmet")
        .parts(&[
            Part::of("Name of your home", Icon::Home)
                .titled("Name")
                .also("rename home, home name, family name, change what the home is called, navn på hjemmet"),
            Part::of("Location of your home", Icon::Home)
                .titled("Name")
                .also("our address, home address, where we live, we moved, adresse, flyttet"),
            Part::of("Remote access", Icon::Home)
                .also("away from home, from outside, on vacation, use anywhere, hjemmefra"),
            Part::of("Web address", Icon::Home)
                .also("link to my home, url, domain, tailscale, funnel, cloudflare tunnel, reverse proxy, nettadresse"),
            Part::of("Browser access", Icon::Home)
                .also("use on my phone, phone app, iphone, android, ipad, tablet, website, mobil, telefon"),
            Part::of("Relay", Icon::Home),
            Part::of("Weather", Icon::Home),
            Part::of("Start with the computer", Icon::Home).also("after a power cut, start the hub by itself"),
        ]);

/// What the home is called, where it is, and what else is the same for everybody in it.
pub struct YourHome {
    name: Entity<InputState>,
    saving: bool,
    /// Whether the hub starts with its computer. Administrators know, if the hub can do that at all.
    starts: Loaded<Option<StartByItself>>,
    /// The same for a hub that this very computer runs as a service.
    starts_here: Option<bool>,
    /// Who gets to the hub when they are not at home. Administrators decide that.
    from_anywhere: Loaded<RemoteAccess>,
    /// Where browsers get to it. The same.
    web_address: Loaded<WebAddressSetup>,
    trouble: Option<SharedString>,
}

impl YourHome {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let known = cx.global::<Account>().me.hub.name.clone();
        let name = cx.new(|cx| InputState::new(window, cx).default_value(known));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.rename(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<HomeWeather>(|_, cx| cx.notify()).detach();
        if cx.global::<Account>().me.role.is_in_charge() {
            Loaded::follow(
                cx,
                &["start-by-itself"],
                |this: &mut Self| &mut this.starts,
                |session| async move { session.starts_by_itself().await },
            );
            Loaded::follow(
                cx,
                &[AWAY],
                |this: &mut Self| &mut this.from_anywhere,
                |session| async move { session.from_anywhere().await },
            );
            Loaded::follow(
                cx,
                &[AWAY],
                |this: &mut Self| &mut this.web_address,
                |session| async move { session.web_address().await },
            );
        }
        let starts_here = Self::look_here(Account::session(cx).hub().key());
        Self {
            name,
            saving: false,
            starts: Loaded::Loading,
            starts_here,
            from_anywhere: Loaded::Loading,
            web_address: Loaded::Loading,
            trouble: None,
        }
    }

    /// The new name, if there is one.
    fn new_name(&self, cx: &Context<Self>) -> Option<String> {
        let name = clean_name(&self.name.read(cx).value()).ok()?;
        (name != cx.global::<Account>().me.hub.name).then_some(name)
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.new_name(cx).filter(|_| !self.saving) else { return };
        (self.saving, self.trouble) = (true, None);
        let session = Account::session(cx);
        cx.ask(async move { session.rename_hub(&name).await }, |this, answer, cx| {
            this.saving = false;
            this.trouble = answer.err().map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// What only administrators can change, and everybody can see.
    fn home(&self, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let me = cx.global::<Account>().me.clone();
        let is_in_charge = me.role.is_in_charge();
        let front = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary);
        let name = if is_in_charge {
            let save = (self.new_name(cx).is_some() || self.saving).then(|| {
                let save = Button::new("rename", "Save").primary().busy(self.saving);
                save.on_click(cx.listener(|this, _, _, cx| this.rename(cx))).into_any_element()
            });
            let field = div().w(wide(220.)).child(Field::new(&self.name, "Name").bare()).into_any_element();
            let actions = [field].into_iter().chain(save).collect();
            row(front(Icon::Home), "Name", "Everyone at home and in connected homes sees this name.", actions, true, cx)
        } else {
            row(front(Icon::Home), me.hub.name, "Only administrators can change this.", Vec::new(), true, cx)
        };
        let location = HomeLocation::get(cx).map(|location| location.address.clone());
        let action = if location.is_some() { "Change" } else { "Set location" };
        let actions = is_in_charge.then(|| {
            Button::new("locate", action).on_click(|_, window, cx| hub_day_ui::locate(window, cx)).into_any_element()
        });
        let words = "Used for the calendar, weather and assistant. Stored on your hub.";
        let known = location.is_some();
        Card::new()
            .flush()
            .child(name)
            .child(row(
                front(Icon::Place),
                location.unwrap_or_else(|| "No location set".into()),
                words,
                actions.into_iter().collect(),
                false,
                cx,
            ))
            .when(is_in_charge && known, |this| this.child(self.weather(cx)))
            .children(self.from_anywhere.ready().map(|access| self.away_from_home(access.who, cx)))
            .children(self.web_address.ready().map(|setup| web_address(setup, cx)))
            .children(self.from_anywhere.ready().map(|access| self.in_browsers(access, cx)))
            // Connected homes and guests of meetings need it as well, whether or not devices do.
            .children(self.from_anywhere.ready().map(|access| relay(&access.relay, cx)))
            .children(self.starts_automatically().map(|starts| self.starts_by_itself(starts, cx)))
    }

    fn away_from_home(&self, who: FromAnywhere, cx: &mut Context<Self>) -> impl IntoElement {
        let on = who.on;
        let turn = cx.listener(move |this, on: &bool, _, cx| {
            let (session, who) = (Account::session(cx), FromAnywhere { on: *on, ..who });
            this.change(async move { session.set_from_anywhere(who).await }, cx);
        });
        // Both take as much room, so that nothing moves when it is switched.
        let words = if on {
            "Signed-in devices and people you invite can connect from anywhere. The connection is end-to-end encrypted."
        } else {
            "Use the app from anywhere and invite people outside your home. Only signed-in devices can connect, and \
             the connection is end-to-end encrypted."
        };
        let pick = on_off("from-anywhere", "Remote access", on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Devices.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Remote access",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// Whether people get in with a browser on any computer.
    fn in_browsers(&self, access: &RemoteAccess, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let who = access.who;
        let turn = cx.listener(move |this, browsers: &bool, _, cx| {
            let (session, who) = (Account::session(cx), FromAnywhere { browsers: *browsers, ..who });
            this.change(async move { session.set_from_anywhere(who).await }, cx);
        });
        // Both take as much room, so that nothing moves when it is switched.
        let at = access.page_to_type().unwrap_or("your web address");
        let words = if access.has_page {
            format!(
                "People in your home can use the app in a browser at {at}. They sign in with their password, or approve \
                 the sign-in on another device."
            )
        } else {
            "This hub was built without the web app.".into()
        };
        let copy = access.page.clone().filter(|_| access.has_page && who.browsers).map(|page| {
            let copy = Button::new("copy-page", "Copy link").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(page.clone()));
            });
            copy.into_any_element()
        });
        let has_address = access.page.is_some();
        let pick = access.has_page.then(|| {
            on_off("in-browsers", "Browser access", who.browsers, cx, move |on, window, cx| {
                turn(&on, window, cx);
                // Nobody gets to the page without one.
                if on && !has_address {
                    set_up(window, cx);
                }
            })
        });
        row(
            Icon::Window.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Browser access",
            words,
            copy.into_iter().chain(pick.map(IntoElement::into_any_element)).collect(),
            false,
            cx,
        )
    }

    /// Whether the hub starts with its computer, if that can be changed from here at all.
    fn starts_automatically(&self) -> Option<StartByItself> {
        let starts = self.starts.ready().copied().flatten()?;
        if starts.needs_administrator {
            let on = self.starts_here?;
            return Some(StartByItself { on, ..starts });
        }
        Some(starts)
    }

    /// Asks this computer whether it starts the hub, if it is the one that the hub runs on.
    fn look_here(hub: HubKey) -> Option<bool> {
        (device().hub_here.as_ref()?.starts)(hub)
    }

    fn starts_by_itself(&self, starts: StartByItself, cx: &mut Context<Self>) -> impl IntoElement {
        let StartByItself { on, needs_administrator } = starts;
        let turn = cx.listener(move |this, on: &bool, _, cx| {
            let on = *on;
            if needs_administrator {
                return this.start_here(on, cx);
            }
            let session = Account::session(cx);
            this.change(async move { session.start_by_itself(on).await }, cx);
        });
        let words = if needs_administrator {
            "The hub starts when this computer is turned on, even if nobody signs in."
        } else {
            "The hub starts when you sign in to the computer it runs on."
        };
        let pick = on_off("starts", "Start with the computer", on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Power.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Start with the computer",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// Only the computer itself can change this, and it asks for an administrator.
    fn start_here(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(here) = &device().hub_here else { return };
        let hub = Account::session(cx).hub().key();
        let change = cx.background_spawn(async move { ((here.start)(on), Self::look_here(hub)) });
        cx.spawn(async move |this, cx| {
            let (works, starts) = change.await;
            this.update(cx, |this, cx| {
                this.starts_here = starts;
                this.trouble = (!works).then(|| "Couldn't change how the hub starts. Try again.".into());
                cx.notify();
            })
        })
        .detach();
    }

    /// Shows what went wrong, if something does.
    fn change(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        cx.ask(call, |this, answer, cx| {
            this.trouble = answer.err().map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
    }

    /// The hub asks somebody else for it, so it is up to administrators.
    fn weather(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let outside = cx.global::<HomeWeather>().get();
        let words = if outside.allowed && outside.weather.is_none() {
            "Yr isn't available right now. Your hub will keep trying."
        } else {
            "Forecasts from Yr, the Norwegian weather service. Your hub sends an approximate location (about 1 km), \
             never your address or name."
        };
        let allow = cx.listener(|this, allowed: &bool, _, cx| {
            let (session, allowed) = (Account::session(cx), *allowed);
            this.change(async move { session.allow_weather(allowed).await }, cx);
        });
        let pick = on_off("weather", "Weather", outside.allowed, cx, move |on, window, cx| allow(&on, window, cx));
        row(
            Icon::Cloud.size(px(24.)).text_color(style.colors.text_secondary),
            "Weather",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }
}

impl Render for YourHome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page(
            "your-home",
            "Your home",
            "Name, location and remote access.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .text_body(&style)
                .child(
                    smooth("trouble")
                        .in_gap(px(16.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                )
                .child(self.home(cx)),
            cx,
        )
    }
}
