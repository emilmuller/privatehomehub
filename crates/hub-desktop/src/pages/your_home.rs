use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, HomeLocation, HomeWeather, Section, failure, online};
use hub_client::protocol::{Role, clean_name};
use hub_ui::{
    ActiveStyle, Appearance, Button, Card, Field, Icon, Notice, PAGE_WIDTH, Segmented, StyledText, Tone, page, row,
    switch,
};

use crate::{locate, look};

pub const YOUR_HOME: Section =
    Section::new("your-home", "Your home", Icon::Home, |window, cx| cx.new(|cx| YourHome::new(window, cx)).into())
        .setting();

/// What the home is called, where it is, and how the app looks.
pub struct YourHome {
    name: Entity<InputState>,
    saving: bool,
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
        Self { name, saving: false, trouble: None }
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
    }

    /// The hub asks somebody else for it, so it is up to the owner.
    fn weather(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let outside = cx.global::<HomeWeather>().get();
        let words = if outside.allowed && outside.weather.is_none() {
            "Open-Meteo.com doesn't answer right now. Your hub keeps trying."
        } else {
            "Rain, snow and clouds as they are outside. Your hub asks Open-Meteo.com about the area, never the address."
        };
        let allow = cx.listener(|this, allowed: &bool, _, cx| this.allow_weather(*allowed, cx));
        let pick = switch(
            "weather",
            if outside.allowed { "On" } else { "Off" },
            outside.allowed,
            cx,
            move |on, window, cx| allow(&on, window, cx),
        );
        row(
            Icon::Cloud.size(px(24.)).text_color(style.colors.text_secondary),
            "The real weather in the picture",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    fn allow_weather(&mut self, allowed: bool, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { session.allow_weather(allowed).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn look(&self, cx: &mut Context<Self>) -> Card {
        const LOOKS: [Appearance; 3] = [Appearance::Sky, Appearance::Light, Appearance::Dark];
        let style = cx.style();
        let current = *cx.global::<Appearance>();
        let words = match current {
            Appearance::Sky => "Light by day, and dark once the sun is down where you live.",
            Appearance::Light => "Always light, whatever the sun does.",
            Appearance::Dark => "Always dark, whatever the sun does.",
        };
        let selected = LOOKS.iter().position(|look| *look == current).unwrap_or(0);
        let pick = Segmented::new("look", &["With the sun", "Light", "Dark"], selected, |index, _, cx| {
            look::set_appearance(LOOKS[index], cx);
        });
        Card::new().flush().child(row(
            Icon::Moon.size(px(24.)).text_color(style.colors.text_secondary),
            "Look on this computer",
            words,
            vec![pick.into_any_element()],
            true,
            cx,
        ))
    }
}

impl Render for YourHome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page("your-home", "Your home", "What it is called, where it is, and how the app looks.", cx).child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .max_w(PAGE_WIDTH)
                .text_body(&style)
                .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
                .child(self.home(cx))
                .child(self.look(cx)),
        )
    }
}
