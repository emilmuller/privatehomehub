//! What a plugin needs to know before it can begin. The plugin says which fields there are, and may ask for one more on
//! the way, such as a code from somebody's phone.

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::protocol::plugins::{About, ChangePlugin, Given, NewPlugin, Offer, Plugin, Setting, SettingKind, Step};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, FormGroup, Icon, Link, Notice, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, open_dialog, smooth,
};
use uuid::Uuid;

/// What it is for.
enum Target {
    New(String),
    Known(Uuid),
}

struct Form {
    target: Target,
    about: About,
    fields: BTreeMap<String, Entity<InputState>>,
    choices: BTreeMap<String, usize>,
    /// Secrets that the hub keeps already. They stay unless somebody enters another one.
    kept: Vec<String>,
    /// Shows the fields that only few people need.
    with_more: bool,
    /// The one that the plugin asked for, and why.
    asked: Option<(String, SharedString)>,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Asks for what it takes to add one that comes with the hub.
pub fn add(offer: &Offer, window: &mut Window, cx: &mut App) {
    let (target, about) = (Target::New(offer.key.clone()), offer.about.clone());
    let title = format!("Connect {}", about.name);
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| Form::new(target, about, Given::new(), Vec::new(), window, cx))
    };
    open_dialog(title, px(480.), make, window, cx);
}

/// The same for one that is there already.
pub fn change(plugin: &Plugin, window: &mut Window, cx: &mut App) {
    let plugin = plugin.clone();
    let title = plugin.about.name.clone();
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| Form::new(Target::Known(plugin.id), plugin.about, plugin.given, plugin.secrets, window, cx))
    };
    open_dialog(title, px(480.), make, window, cx);
}

impl Form {
    fn new(
        target: Target,
        about: About,
        given: Given,
        kept: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut fields = BTreeMap::new();
        let mut choices = BTreeMap::new();
        for setting in &about.settings {
            let known = given.get(&setting.name).cloned().unwrap_or_default();
            if setting.kind == SettingKind::Choice {
                let at = setting.options.iter().position(|option| option.value == known);
                choices.insert(setting.name.clone(), at.unwrap_or(0));
                continue;
            }
            let is_secret = setting.kind == SettingKind::Secret;
            let hint = match &setting.placeholder {
                _ if kept.contains(&setting.name) => "Unchanged".into(),
                hint => hint.clone().unwrap_or_default(),
            };
            let field =
                cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(is_secret).default_value(known));
            cx.subscribe_in(&field, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.send(window, cx);
                }
            })
            .detach();
            fields.insert(setting.name.clone(), field);
        }
        let first = about.settings.iter().find_map(|setting| fields.get(&setting.name));
        if let Some(first) = first {
            first.update(cx, |field, cx| field.focus(window, cx));
        }
        Self { target, about, fields, choices, kept, with_more: false, asked: None, busy: false, trouble: None }
    }

    fn given(&self, cx: &App) -> Given {
        let typed = self.fields.iter().map(|(name, field)| (name.clone(), field.read(cx).value().trim().to_owned()));
        let mut given: Given = typed.collect();
        for setting in &self.about.settings {
            let option = self.choices.get(&setting.name).and_then(|at| setting.options.get(*at));
            if let Some(option) = option {
                given.insert(setting.name.clone(), option.value.clone());
            }
        }
        // What nobody touched stays as it is.
        given.retain(|name, value| !(value.is_empty() && self.kept.contains(name)));
        given
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let given = self.given(cx);
        let missing = self.about.settings.iter().find(|setting| {
            let is_empty = given.get(&setting.name).is_none_or(|value| value.is_empty());
            !setting.optional && is_empty && !self.kept.contains(&setting.name)
        });
        if let Some(setting) = missing {
            self.trouble = Some(format!("Fill in “{}”.", setting.label).into());
            return cx.notify();
        }
        self.busy = true;
        self.trouble = None;
        cx.notify();
        let session = Account::session(cx);
        let answer = match &self.target {
            Target::New(key) => {
                let new = NewPlugin { key: key.clone(), given };
                online(cx, async move { session.add_plugin(&new).await })
            }
            Target::Known(id) => {
                let (id, change) = (*id, ChangePlugin { given: Some(given), paused: None });
                online(cx, async move { session.change_plugin(id, &change).await })
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(Step::Done { .. }) => close_dialog(window, cx),
                    Ok(Step::Asks { setting, why }) => {
                        if let Some(field) = this.fields.get(&setting) {
                            field.update(cx, |field, cx| field.focus(window, cx));
                        }
                        this.asked = Some((setting, why.into()));
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn field(&self, setting: &Setting, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asked = self.asked.as_ref().filter(|(name, _)| *name == setting.name).map(|(_, why)| why.clone());
        if setting.more && !self.with_more && asked.is_none() {
            return None;
        }
        if setting.kind == SettingKind::Choice {
            let options = setting.options.iter().map(|option| Picked::from(option.label.clone())).collect();
            let (this, name) = (cx.entity().downgrade(), setting.name.clone());
            let at = self.choices.get(&setting.name).copied();
            let choice = Choice::new(SharedString::from(setting.name.clone()), options, at)
                .label(setting.label.clone())
                .on_pick(move |at, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.choices.insert(name.clone(), at);
                        cx.notify();
                    });
                });
            return Some(choice.into_any_element());
        }
        let mut field = Field::new(self.fields.get(&setting.name)?, setting.label.clone()).disabled(self.busy);
        if setting.kind == SettingKind::Secret {
            field = field.password();
        }
        // What it asks for says more than what is always there.
        match (asked, &setting.hint) {
            (Some(why), _) => field = field.error(Some(why)),
            (None, Some(hint)) => field = field.hint(hint.clone()),
            _ => {}
        }
        Some(field.into_any_element())
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let settings = self.about.settings.clone();
        let fields: Vec<_> = settings.iter().filter_map(|setting| self.field(setting, cx)).collect();
        let has_more = !self.with_more && settings.iter().any(|setting| setting.more);
        let more = has_more.then(|| {
            let show = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _: &mut Window, cx| {
                this.with_more = true;
                cx.notify();
            });
            div().flex().child(Link::new("with-more", "Other options", show))
        });
        // Whoever adds it decides with this about where their data goes.
        let reaches = (!self.about.reaches.is_empty()).then(|| {
            div().flex().items_start().gap(px(10.)).child(Icon::Globe.size(px(16.)).mt(px(2.))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_body(&style)
                    .text_color(c.text_secondary)
                    .child(format!("Connects only to {}.", self.about.reaches.join(", "))),
            )
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(c.text_secondary).child(self.about.about.clone()))
            .when(!fields.is_empty(), |this| this.child(FormGroup::new().children(fields)))
            .children(more)
            .children(reaches);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't connect").text(words)),
            ))
            .child(dialog_buttons(
                Button::new("connect", if matches!(self.target, Target::New(_)) { "Connect" } else { "Save" })
                    .primary()
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
