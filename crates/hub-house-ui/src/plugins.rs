//! The page in the settings where the owner of the hub connects it with other things: with a plugin that comes with the
//! hub, or with one that the AI writes.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, go_to, online, words::many};
use hub_client::{
    Error, Session,
    protocol::plugins::{ChangePlugin, Offer, PLUGINS as TOPIC, Plugin, PluginProgram, PluginState, Plugins},
};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Light, Notice, Picked, StyledText, Sure, Tone, close_dialog,
    dialog_buttons, menu, open_dialog, page, progress_ring, row, smooth,
};
use uuid::Uuid;

use crate::{HOUSE, form};

pub struct PluginsPage {
    all: Loaded<Plugins>,
    wish: Entity<InputState>,
    trouble: Option<SharedString>,
}

fn sign(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Named("puzzle"))
}

/// What a plugin is up to, in one line.
fn how_it_is(plugin: &Plugin) -> String {
    let devices = (plugin.devices > 0).then(|| many(plugin.devices as usize, "device", "devices"));
    let account = plugin.account.clone();
    let known: Vec<String> = account.into_iter().chain(devices).collect();
    let known = known.join(" · ");
    match &plugin.state {
        _ if plugin.paused => "Paused".into(),
        PluginState::Unfinished => "Needs something from you before it can begin".into(),
        PluginState::Starting => "Starting".into(),
        PluginState::Working if known.is_empty() => plugin.about.about.clone(),
        PluginState::Working => known,
        PluginState::Trouble { why, broken } => {
            let why = hub_app::words::capital(why);
            let end = if why.ends_with(['.', '?', '!']) { "" } else { "." };
            let then = if *broken { "There is a mistake in the plugin" } else { "The hub tries again by itself" };
            format!("{why}{end} {then}")
        }
    }
}

impl PluginsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fetch = |session: Session| async move { session.plugins().await };
        Loaded::follow(cx, &[TOPIC], |this: &mut Self| &mut this.all, fetch);
        let wish =
            cx.new(|cx| InputState::new(window, cx).placeholder("Our electricity prices, the bus, a robot vacuum…"));
        cx.subscribe(&wish, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.build(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { all: Loaded::Loading, wish, trouble: None }
    }

    /// The AI asks back in the chat if it has to know more.
    fn build(&mut self, cx: &mut Context<Self>) {
        let wish = self.wish.read(cx).value().trim().to_owned();
        if !wish.is_empty() {
            hub_chat_ui::ask(format!("Build a plugin that connects our home with this: {wish}"), cx);
        }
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
        let front = match &plugin.state {
            _ if plugin.paused => Icon::Moon.size(px(24.)).text_color(c.text_secondary).into_any_element(),
            PluginState::Starting => progress_ring(key("starts"), px(24.), cx).into_any_element(),
            PluginState::Trouble { .. } | PluginState::Unfinished => {
                Icon::Warning.size(px(24.)).text_color(c.waiting_text).into_any_element()
            }
            PluginState::Working => sign(&plugin.about.icon).size(px(24.)).into_any_element(),
        };
        let mut ends = Vec::new();
        let of = plugin.clone();
        let main = match &plugin.state {
            _ if plugin.paused => None,
            PluginState::Unfinished => Some(
                Button::new(key("set-up"), "Set up")
                    .primary()
                    .on_click(move |_, window, cx| form::change(&of, window, cx)),
            ),
            PluginState::Trouble { broken: true, why } if plugin.made_here => {
                let words = format!(
                    "The plugin “{}” has a mistake. It says: {why}. Find out why and repair it.",
                    plugin.about.name
                );
                let button = Button::new(key("repair"), "Let the AI repair it").icon(Icon::Sparkle);
                Some(button.on_click(move |_, _, cx| hub_chat_ui::ask(words.clone(), cx)))
            }
            PluginState::Trouble { broken: false, .. } if !plugin.about.settings.is_empty() => Some(
                Button::new(key("again"), "Sign in again").on_click(move |_, window, cx| form::change(&of, window, cx)),
            ),
            PluginState::Working if plugin.devices > 0 => {
                Some(Button::new(key("see"), "Show").kind(Kind::Subtle).on_click(|_, _, cx| go_to(HOUSE.id, cx)))
            }
            _ => None,
        };
        ends.extend(main.map(IntoElement::into_any_element));

        let paused = plugin.paused;
        let options = vec![
            Picked::from("Settings").icon(Icon::Settings),
            Picked::from(if paused { "Go on" } else { "Pause" }).icon(if paused { Icon::Play } else { Icon::Moon }),
            Picked::from("See how it works").icon(Icon::Named("code")),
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

    /// With a field for what somebody wants, because hardly anything comes with the hub and everything can be built.
    fn wish(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let is_empty = self.wish.read(cx).value().trim().is_empty();
        let words = div().flex_1().min_w_0().child(div().text_strong(&style).child("Anything else")).child(
            div()
                .text_caption(&style)
                .child("Say what you want to have here. The AI writes the plugin, and you see what it may reach."),
        );
        let button = Button::new("build", "Ask the AI").disabled(is_empty);
        Card::new()
            .child(div().flex().items_center().gap(px(16.)).child(Light::new("wish-light", px(24.))).child(words))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().child(Field::new(&self.wish, "What to connect").bare()))
                    .child(button.on_click(cx.listener(|this, _, _, cx| this.build(cx)))),
            )
    }
}

fn offered(offer: &Offer, first: bool, cx: &App) -> AnyElement {
    let of = offer.clone();
    let add = Button::new(SharedString::from(format!("add {}", offer.key)), "Connect");
    let add = add.on_click(move |_, window, cx| form::add(&of, window, cx));
    let front = sign(&offer.about.icon).size(px(24.));
    let (title, words) = (offer.about.name.clone(), offer.about.about.clone());
    row(front, title, words, vec![add.into_any_element()], first, cx).into_any_element()
}

fn remove(plugin: &Plugin, page: &Entity<PluginsPage>, window: &mut Window, cx: &mut App) {
    let (id, page) = (plugin.id, page.clone());
    let words = match plugin.devices {
        0 => "Everything that it brought into the hub goes with it.".to_owned(),
        count => format!(
            "{} and everything else that it brought into the hub go with it.",
            many(count as usize, "device", "devices")
        ),
    };
    let act = move |cx: &mut App| {
        page.update(cx, |page, cx| {
            page.call(async move |session: Session| session.remove_plugin(id).await, cx);
        });
    };
    Sure::ask(format!("Remove {}?", plugin.about.name), words, "Remove", "Cancel", act, window, cx);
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
                .overflow_scroll()
                .p(px(12.))
                .rounded(style.metrics.control_radius)
                .bg(c.subtle_hover)
                .font_family(style.mono_font.clone())
                .text_size(px(12.))
                .line_height(px(18.))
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
                    this.child(
                        div().text_caption(&style).child(format!("Its tables in the database: {}", tables.join(", "))),
                    )
                })
                .when(!program.log.is_empty(), |this| {
                    this.child(heading("What it noted lately")).child(written("log", 130., program.log.join("\n")))
                })
                .child(heading("The program"))
                .child(written("code", 330., program.code.clone()))
                .into_any_element()
        });
        // Those that come with the hub are the same in every home, and get better with the hub.
        let made_here = self.program.ready().map(|program| &program.plugin).filter(|plugin| plugin.made_here);
        let (id, name) = (self.id, made_here.map(|plugin| plugin.about.name.clone()));
        let change = name.map(|name| {
            Button::new("change", "Change it with the AI").icon(Icon::Sparkle).on_click(move |_, window, cx| {
                close_dialog(window, cx);
                hub_chat_ui::ask(format!("I want to change the plugin “{name}” ({id}). Ask me what."), cx);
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

impl Render for PluginsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = match self.all.ready().cloned() {
            None => self.all.show(cx, |_| div().into_any_element()),
            Some(Plugins { offers, added }) => {
                let trouble = self.trouble.clone();
                let trouble = trouble.map(|words| Notice::new(Tone::Critical, "That did not work").text(words));
                let count = added.len();
                let rows: Vec<_> =
                    added.iter().enumerate().map(|(index, plugin)| self.added(plugin, index == 0, cx)).collect();
                let offers: Vec<_> =
                    offers.iter().enumerate().map(|(index, offer)| offered(offer, index == 0, cx)).collect();
                let style = cx.style();
                let heading = |words: &'static str| div().pt(px(6.)).text_subtitle(&style).child(words);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(smooth("trouble").in_gap(px(14.)).children(trouble))
                    .when(count > 0, |this| this.child(heading("Connected")).child(Card::new().flush().children(rows)))
                    .when(!offers.is_empty(), |this| {
                        this.when(count > 0, |this| this.child(heading("There is more")))
                            .child(Card::new().flush().children(offers))
                    })
                    .child(self.wish(cx))
                    .into_any_element()
            }
        };
        page(
            "plugins",
            "Plugins",
            "Connect the hub with what you have already, such as a smart home. What a plugin brings is there for \
             everybody at home, and the AI can use it too.",
            shown,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::plugins::{About, Given};

    use super::*;

    #[test]
    fn a_plugin_says_how_it_is() {
        let about = About {
            name: "Lamps".into(),
            icon: "idea".into(),
            about: "All your lamps.".into(),
            settings: Vec::new(),
            reaches: Vec::new(),
        };
        let mut plugin = Plugin {
            id: Uuid::nil(),
            about,
            account: Some("Our house".into()),
            made_here: true,
            paused: false,
            state: PluginState::Working,
            devices: 3,
            given: Given::new(),
            secrets: Vec::new(),
        };
        assert_eq!(how_it_is(&plugin), "Our house · 3 devices");
        plugin.state = PluginState::Trouble { why: "it does not answer".into(), broken: false };
        assert_eq!(how_it_is(&plugin), "It does not answer. The hub tries again by itself");
        plugin.paused = true;
        assert_eq!(how_it_is(&plugin), "Paused");
    }
}
