//! What an administrator has connected the home with: with a plugin that comes with the hub, or with one that the AI
//! wrote.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{
    AccessChip, Account, Connected, Fact, IsFor, Loaded, Meant, ToConnect, failure, go_to, online, sign_on_plate,
    words::many,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        plugins::{ChangePlugin, PLUGINS as TOPIC, Plugin, PluginProgram, PluginState, Plugins},
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Card, Icon, Kind, Notice, Picked, Scrolls, StyledText, Sure, Tone,
    close_dialog, dialog_buttons, in_order, menu, open_dialog, plate, progress_ring, row, section, smooth,
};
use hub_views::{house::how_it_is, search::is_address};
use uuid::Uuid;

use crate::{HOUSE, form};

pub struct PluginList {
    all: Loaded<Plugins>,
    trouble: Option<SharedString>,
}

fn sign(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Named("puzzle"))
}

impl PluginList {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let fetch = |session: Session| async move { session.plugins().await };
        Loaded::follow(cx, &[TOPIC], |this: &mut Self| &mut this.all, fetch);
        Self { all: Loaded::Loading, trouble: None }
    }

    fn call<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn added(&self, plugin: &Plugin, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = plugin.id;
        let key = |name: &str| SharedString::from(format!("{name} {id}"));
        let front = plate(
            match &plugin.state {
                _ if plugin.paused => Icon::Moon.size(px(20.)).text_color(c.text_secondary).into_any_element(),
                PluginState::Starting => progress_ring(key("starts"), px(20.), cx).into_any_element(),
                PluginState::Trouble { .. } | PluginState::Unfinished => {
                    Icon::Warning.size(px(20.)).text_color(c.waiting_text).into_any_element()
                }
                PluginState::Working => sign(&plugin.about.icon).size(px(24.)).into_any_element(),
            },
            c.subtle_hover,
        );
        let facts = [
            Fact::new(Icon::People, "Everyone at home can use what it adds."),
            Fact::new(Icon::Shield, "Only administrators can add, change and remove plugins."),
        ];
        let who = AccessChip::for_all_of(key("who"), Audience::Home, facts, cx).plain();
        let mut ends = vec![who.into_any_element()];
        let of = plugin.clone();
        let main = match &plugin.state {
            _ if plugin.paused => None,
            PluginState::Unfinished => Some(
                Button::new(key("set-up"), "Set up")
                    .primary()
                    .on_click(move |_, window, cx| form::change(&of, window, cx)),
            ),
            PluginState::Trouble { broken: true, why } if plugin.made_here => {
                let words =
                    format!("The plugin “{}” has an error: {why}. Find the cause and fix it.", plugin.about.name);
                let button = Button::new(key("repair"), "Fix with AI").icon(Icon::Assistant);
                Some(button.on_click(move |_, _, cx| hub_chat_ui::ask(words.clone(), cx)))
            }
            PluginState::Trouble { broken: false, .. } if !plugin.about.settings.is_empty() => Some(
                Button::new(key("again"), "Sign in again").on_click(move |_, window, cx| form::change(&of, window, cx)),
            ),
            PluginState::Working if plugin.devices > 0 => {
                Some(Button::new(key("see"), "View").kind(Kind::Subtle).on_click(|_, _, cx| go_to(HOUSE.id, cx)))
            }
            _ => None,
        };
        ends.extend(main.map(IntoElement::into_any_element));

        let paused = plugin.paused;
        let options = vec![
            Picked::from("Settings").icon(Icon::Settings),
            Picked::from(if paused { "Resume" } else { "Pause" }).icon(if paused { Icon::Play } else { Icon::Moon }),
            Picked::from("View code").icon(Icon::Named("code")),
            Picked::from("Remove").icon(Icon::Delete).divided(),
        ];
        let (this, of) = (cx.entity(), plugin.clone());
        let more = Button::icon_only(key("more"), Icon::More, "More").kind(Kind::Subtle);
        let more = menu(key("menu"), more, Anchor::TopRight, options, move |index, window, cx| match index {
            0 => form::change(&of, window, cx),
            1 => this.update(cx, |this, cx| {
                let change = ChangePlugin { given: None, paused: Some(!paused) };
                this.call(async move |session: Session| session.change_plugin(id, &change).await.map(drop), cx);
            }),
            2 => look_inside(&of, window, cx),
            _ => remove(&of, &this, window, cx),
        });
        ends.push(more.into_any_element());
        let title = plugin.about.name.clone();
        row(front, title, how_it_is(plugin), ends, first, cx).into_any_element()
    }
}

/// In letters, so that it fits in a line.
const LONGEST_WISH: usize = 80;

/// The heading of what is added here.
const KIND: &str = "Smart home and other plugins";

impl Connected for PluginList {
    fn is_empty(&self) -> Option<bool> {
        match &self.all {
            Loaded::Loading => None,
            Loaded::Ready(all) => Some(all.added.is_empty()),
            Loaded::Failed(_) => Some(false),
        }
    }

    fn to_connect(&self, _: &App) -> Vec<ToConnect> {
        let offers = self.all.ready().map(|all| all.offers.clone()).unwrap_or_default();
        let each = offers.into_iter().map(|offer| {
            let icon = sign(&offer.about.icon);
            ToConnect {
                key: format!("plugin-{}", offer.key).into(),
                name: offer.about.name.clone().into(),
                about: offer.about.about.clone().into(),
                kind: KIND,
                is_for: IsFor::Always(Audience::Home),
                sign: sign_on_plate(move |size, _| icon.size(size * 1.2).into_any_element()),
                connect: Rc::new(move |window, cx| form::add(&offer, window, cx)),
            }
        });
        each.collect()
    }

    /// Hardly anything comes with the hub, and everything can be built. The AI asks back in the chat if it has to know
    /// more. An address, a configuration or a command is none of that.
    fn understands(&self, words: &str, _: &App) -> Vec<(Meant, ToConnect)> {
        let is_wish = !words.contains(['{', '/', '@', '\n']) && is_address(words).is_none();
        if !is_wish || words.chars().count() > LONGEST_WISH {
            return Vec::new();
        }
        let wish = words.to_owned();
        let build = ToConnect {
            key: "build".into(),
            name: format!("Create a plugin for “{words}” with AI").into(),
            about: "The AI writes it, and you can see what it has access to".into(),
            kind: KIND,
            is_for: IsFor::Always(Audience::Home),
            sign: sign_on_plate(|size, _| AssistantIcon::new("build-light", size).into_any_element()),
            connect: Rc::new(move |_, cx| {
                hub_chat_ui::ask(format!("Build a plugin that connects our home with this: {wish}"), cx);
            }),
        };
        vec![(Meant::Otherwise, build)]
    }
}

fn remove(plugin: &Plugin, page: &Entity<PluginList>, window: &mut Window, cx: &mut App) {
    let (id, page) = (plugin.id, page.clone());
    let words = match plugin.devices {
        0 => "This also deletes everything it added to the hub.".to_owned(),
        count => format!(
            "This also deletes {} and everything else it added to the hub.",
            many(count as usize, "device", "devices")
        ),
    };
    let act = move |cx: &mut App| {
        page.update(cx, |page, cx| {
            page.call(async move |session: Session| session.remove_plugin(id).await, cx);
        });
    };
    Sure::lose(format!("Remove {}?", plugin.about.name), words, "Remove", act, window, cx);
}

/// For people who want to know exactly.
fn look_inside(plugin: &Plugin, window: &mut Window, cx: &mut App) {
    let id = plugin.id;
    let make = move |_: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let fetch = move |session: Session| async move { session.plugin_program(id).await };
            Loaded::follow(cx, &[TOPIC], |this: &mut Inside| &mut this.program, fetch);
            Inside { id, program: Loaded::Loading }
        })
    };
    open_dialog(plugin.about.name.clone(), px(760.), make, window, cx);
}

struct Inside {
    id: Uuid,
    program: Loaded<PluginProgram>,
}

impl Render for Inside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let written = |id: &'static str, high: f32, words: String| {
            div()
                .id(id)
                .max_h(px(high))
                .scrolls_both_ways()
                .p(px(12.))
                .rounded(style.metrics.control_radius)
                .bg(c.subtle_hover)
                .text_code(&style)
                .text_color(c.text)
                .children(words.lines().map(|line| {
                    div().whitespace_nowrap().child(if line.is_empty() { "\u{a0}".to_owned() } else { line.to_owned() })
                }))
        };
        let heading = |words: &'static str| div().text_strong(&style).child(words);
        let shown = self.program.show(cx, |program| {
            let tables: Vec<String> = program
                .tables
                .iter()
                .map(|(name, rows)| format!("{name}: {}", many(*rows as usize, "row", "rows")))
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .when(!tables.is_empty(), |this| {
                    this.child(div().text_caption(&style).child(format!("Database tables: {}", tables.join(", "))))
                })
                .when(!program.log.is_empty(), |this| {
                    this.child(heading("Recent log")).child(written("log", 130., program.log.join("\n")))
                })
                .child(heading("Code"))
                .child(written("code", 330., program.code.clone()))
                .into_any_element()
        });
        // Those that come with the hub are the same in every home, and get better with the hub.
        let made_here = self.program.ready().map(|program| &program.plugin).filter(|plugin| plugin.made_here);
        let (id, name) = (self.id, made_here.map(|plugin| plugin.about.name.clone()));
        let change = name.map(|name| {
            Button::new("change", "Edit with AI").on_click(move |_, window, cx| {
                close_dialog(window, cx);
                hub_chat_ui::ask(format!("I want to change the plugin “{name}” ({id}). Ask me what to change."), cx);
            })
        });
        div().flex().flex_col().gap(px(14.)).child(shown).child(dialog_buttons(
            Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx)),
            div().children(change),
            None,
            cx,
        ))
    }
}

impl Render for PluginList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = match self.all.ready().cloned() {
            None => self.all.show(cx, |_| div().into_any_element()),
            Some(Plugins { added, .. }) => {
                let rows = added.iter().enumerate().map(|(index, one)| (one.id, self.added(one, index == 0, cx)));
                let rows: Vec<_> = rows.collect();
                Card::new().flush().child(in_order("added", px(0.), rows)).into_any_element()
            }
        };
        let trouble = self.trouble.clone();
        let trouble = trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
        section(KIND, "Everyone at home and the AI can use them.", cx)
            .child(smooth("trouble").children(trouble))
            .child(shown)
    }
}
