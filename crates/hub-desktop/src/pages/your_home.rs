use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, HomeLocation, HomeWeather, Loaded, Section, failure, online};
use hub_client::{
    Error,
    protocol::{AWAY, Role, StartByItself, clean_name},
};
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{
    ActiveStyle, Appearance, Button, Card, Field, Icon, Notice, Segmented, StyledText, Tone, page, row, smooth, switch,
};

use crate::{locate, look};

pub const YOUR_HOME: Section =
    Section::new("your-home", "Your home", Icon::Home, |window, cx| cx.new(|cx| YourHome::new(window, cx)).into())
        .setting();

/// What the home is called, where it is, and how the app looks.
pub struct YourHome {
    name: Entity<InputState>,
    saving: bool,
    /// Whether the hub starts with its computer. The owner knows, if the hub can do that at all.
    starts: Loaded<Option<StartByItself>>,
    /// Whether devices find the hub when they are not at home. The owner decides that.
    from_anywhere: Loaded<bool>,
    trouble: Option<SharedString>,
    photo: Entity<PhotoOfTheDay>,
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
        if cx.global::<Account>().me.role == Role::Owner {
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
                |session| async move { session.is_open_from_anywhere().await },
            );
        }
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe(&photo, |_, _, cx| cx.notify()).detach();
        Self { name, saving: false, starts: Loaded::Loading, from_anywhere: Loaded::Loading, trouble: None, photo }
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
        let call = online(cx, async move { session.rename_hub(&name).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.saving = false;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// What only the owner can change, and everybody can see.
    fn home(&self, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let me = cx.global::<Account>().me.clone();
        let owner = me.role == Role::Owner;
        let front = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary);
        let name = if owner {
            let changed = self.new_name(cx).is_some() || self.saving;
            div()
                .flex()
                .items_end()
                .gap(px(12.))
                .p(px(20.))
                .child(div().flex_1().child(Field::new(&self.name, "Name").icon(Icon::Home)))
                .when(changed, |this| {
                    this.child(
                        div().pb(px(4.)).child(
                            Button::new("rename", "Save")
                                .primary()
                                .busy(self.saving)
                                .on_click(cx.listener(|this, _, _, cx| this.rename(cx))),
                        ),
                    )
                })
        } else {
            row(front(Icon::Home), me.hub.name, "Only the owner can change the name.", Vec::new(), true, cx)
        };
        let location = HomeLocation::get(cx).map(|location| location.address.clone());
        let action = if location.is_some() { "Change" } else { "Say where" };
        let actions = owner.then(|| {
            Button::new("locate", action).on_click(|_, window, cx| locate::ask(window, cx)).into_any_element()
        });
        let words = "The assistant, the calendar and the light in the picture go by it. It stays on your hub.";
        let known = location.is_some();
        Card::new()
            .flush()
            .child(name)
            .child(row(
                front(Icon::Place),
                location.unwrap_or_else(|| "Nobody has said where it is yet".into()),
                words,
                actions.into_iter().collect(),
                false,
                cx,
            ))
            .when(owner && known, |this| this.child(self.weather(cx)))
            .children(self.from_anywhere.ready().map(|on| self.away_from_home(*on, cx)))
            .children(self.starts.ready().copied().flatten().map(|starts| self.starts_by_itself(starts.on, cx)))
    }

    fn away_from_home(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let turn = cx.listener(|this, on: &bool, _, cx| {
            let (session, on) = (Account::session(cx), *on);
            this.change(async move { session.open_from_anywhere(on).await }, cx);
        });
        // Both take as much room, so that nothing moves when it is switched.
        let words = if on {
            "Devices that somebody signed in on find your hub from anywhere, and so does whoever you invite. Nobody else \
             gets to its door, and no relay on the way can read anything."
        } else {
            "Use the app from anywhere, and invite people who live elsewhere. Only devices that somebody signed in on get \
             to your hub's door, and no relay on the way can read anything."
        };
        let pick =
            switch("from-anywhere", if on { "On" } else { "Off" }, on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Globe.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Away from home",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    fn starts_by_itself(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let turn = cx.listener(|this, on: &bool, _, cx| {
            let (session, on) = (Account::session(cx), *on);
            this.change(async move { session.start_by_itself(on).await }, cx);
        });
        let pick = switch("starts", if on { "On" } else { "Off" }, on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Power.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Start with the computer",
            "Your hub is there as soon as you sign in to the computer it runs on.",
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// Shows what went wrong, if something does.
    fn change(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        let call = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    /// The hub asks somebody else for it, so it is up to the owner.
    fn weather(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let outside = cx.global::<HomeWeather>().get();
        let words = if outside.allowed && outside.weather.is_none() {
            "Yr doesn't answer right now. Your hub keeps trying."
        } else {
            "The forecast, weather calendars, and the sky as it is outside. Your hub asks Yr, the Norwegian weather service, \
             about the area to about a kilometre, never with your address or name."
        };
        let allow = cx.listener(|this, allowed: &bool, _, cx| {
            let (session, allowed) = (Account::session(cx), *allowed);
            this.change(async move { session.allow_weather(allowed).await }, cx);
        });
        let pick = switch(
            "weather",
            if outside.allowed { "On" } else { "Off" },
            outside.allowed,
            cx,
            move |on, window, cx| allow(&on, window, cx),
        );
        row(
            Icon::Cloud.size(px(24.)).text_color(style.colors.text_secondary),
            "The weather",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    fn look(&self, cx: &mut Context<Self>) -> Card {
        const LOOKS: [Appearance; 4] = [Appearance::System, Appearance::Sky, Appearance::Light, Appearance::Dark];
        let style = cx.style();
        let current = *cx.global::<Appearance>();
        let words = match current {
            Appearance::System => "Light or dark, like the rest of this computer.",
            Appearance::Sky => "Light by day, and dark once the sun is down where you live.",
            Appearance::Light => "Always light, whatever the sun does.",
            Appearance::Dark => "Always dark, whatever the sun does.",
        };
        let selected = LOOKS.iter().position(|look| *look == current).unwrap_or(0);
        let pick =
            Segmented::new("look", &["Like the system", "With the sun", "Light", "Dark"], selected, |index, _, cx| {
                look::set_appearance(LOOKS[index], cx);
            });
        Card::new()
            .flush()
            .child(row(
                Icon::Moon.size(px(24.)).text_color(style.colors.text_secondary),
                "Look on this computer",
                words,
                vec![pick.into_any_element()],
                true,
                cx,
            ))
            .children(self.photo_on_home(cx))
    }
}

impl YourHome {
    fn photo_on_home(&self, cx: &App) -> Vec<AnyElement> {
        const ROWS: [(Icon, &str, &str); 2] = [
            (Icon::Photos, "The photo on Home", "Everybody has their own. Private ones only show up if you pick them."),
            (Icon::Clock, "How long it stays", "Right on the photo you can always say “Not this one”."),
        ];
        PhotoOfTheDay::choices(&self.photo, cx)
            .into_iter()
            .zip(ROWS)
            .map(|(choice, (icon, title, words))| {
                row(icon.size(px(24.)), title, words, vec![choice], false, cx).into_any_element()
            })
            .collect()
    }
}

impl Render for YourHome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page(
            "your-home",
            "Your home",
            "What it is called, where it is, and how the app looks.",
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
                .child(self.home(cx))
                .child(self.look(cx)),
            cx,
        )
    }
}
