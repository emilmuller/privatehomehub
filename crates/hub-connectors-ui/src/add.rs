//! Adding a server: what it is and who gets what the assistant sends there, what is left to fill in, and signing in.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{Account, failure, online, seen_by_means, visible_to};
use hub_client::protocol::{
    Audience,
    connectors::{Connector, ConnectorState, NewConnector, Offer},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Field, FormGroup, Icon, Kind, Notice, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, form_words, motion::Appears, open_dialog,
};

use crate::{
    blanks::{Blanks, Typed},
    look::{by_kind, host, sentence, site, where_it_goes},
    open_details,
    sign_in::{SignIn, Signed, WIDTH, head},
};

pub struct Add {
    offer: Offer,
    name: Entity<InputState>,
    blanks: Entity<Blanks>,
    audience: Audience,
    step: Step,
    is_adding: bool,
    trouble: Option<SharedString>,
    _listens: Vec<Subscription>,
}

enum Step {
    Review,
    SignIn(Entity<SignIn>),
    Added(Box<Connector>),
}

/// Asks what is left to know about a server, and adds it.
pub fn add(offer: Offer, window: &mut Window, cx: &mut App) {
    let title = "Add connector";
    open_dialog(title, px(WIDTH), move |window, cx| cx.new(|cx| Add::new(offer, window, cx)), window, cx);
}

impl Add {
    pub fn new(offer: Offer, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut name = InputState::new(window, cx);
            name.set_value(offer.name.clone(), window, cx);
            name
        });
        let given = offer.given.clone();
        let blanks = cx.new(|cx| {
            // What was in the text already is at the hub, and of a key nobody sees more than that.
            let given = move |blank: &hub_client::protocol::connectors::Blank| {
                given.contains(&blank.name).then_some(None::<String>)
            };
            Blanks::new(&offer.blanks, given, window, cx)
        });
        let listens = vec![
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add(window, cx),
                InputEvent::Change => this.forget_trouble(cx),
                _ => {}
            }),
            cx.subscribe_in(&blanks, window, |this, _, event: &Typed, window, cx| match event {
                Typed::Done => this.add(window, cx),
                Typed::Changed => this.forget_trouble(cx),
            }),
        ];
        let step = Step::Review;
        Self {
            offer,
            name,
            blanks,
            audience: Audience::Private,
            step,
            is_adding: false,
            trouble: None,
            _listens: listens,
        }
    }

    fn forget_trouble(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.notify();
    }

    fn missing(&self, cx: &App) -> Option<String> {
        if self.name.read(cx).value().trim().is_empty() {
            return Some("Enter a name".into());
        }
        let has = |name: &str| self.offer.given.iter().any(|given| given == name);
        self.blanks.read(cx).missing(has, cx).map(|label| format!("Fill in “{label}”"))
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_adding || !matches!(self.step, Step::Review) || self.missing(cx).is_some() {
            return;
        }
        (self.is_adding, self.trouble) = (true, None);
        let new = NewConnector {
            source: self.offer.source.clone(),
            name: self.name.read(cx).value().trim().to_owned(),
            answers: self.blanks.read(cx).answers(cx),
            audience: self.audience,
        };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.add_connector(&new).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.is_adding = false;
                match answer {
                    Ok(connector) => this.added(connector, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn added(&mut self, connector: Connector, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(connector.state, ConnectorState::SignIn { .. }) {
            self.step = Step::Added(Box::new(connector));
            return;
        }
        // Nobody needs another button for what has to come next.
        let sign_in = cx.new(|cx| SignIn::new(connector.id, connector.name.clone().into(), window, cx));
        self._listens.push(cx.subscribe_in(&sign_in, window, |this, _, signed: &Signed, window, cx| {
            match signed {
                Signed::In(connector) => this.step = Step::Added(connector.clone()),
                // It is in the list, where they can sign in later.
                Signed::Left => close_dialog(window, cx),
            }
            cx.notify();
        }));
        self.step = Step::SignIn(sign_in);
    }

    fn review(&self, cx: &mut Context<Self>) -> AnyElement {
        let (style, offer) = (cx.style(), &self.offer);
        let whose = match (&offer.publisher, &offer.website) {
            (Some(publisher), _) => format!("Published by {publisher}"),
            (None, Some(website)) => host(website),
            (None, None) => site(&offer.place),
        };
        let website = offer.website.clone().map(|website| {
            Button::new("website", format!("Open {}", host(&website)))
                .kind(Kind::Subtle)
                .icon(Icon::Globe)
                .on_click(move |_, _, cx| cx.open_url(&website))
        });
        let this = cx.weak_entity();
        let audience = visible_to("audience", self.audience, cx, move |audience, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.audience = audience;
                cx.notify();
            });
        });
        let shared = "They use it with their own assistant and sign in with their own account.";
        let means = match self.audience {
            Audience::Private => seen_by_means(self.audience, cx),
            _ => format!("{} {shared}", seen_by_means(self.audience, cx)).into(),
        };
        let has_blanks = !self.blanks.read(cx).is_empty();
        let point = |icon: Icon, words: String| {
            div()
                .flex()
                .gap(px(10.))
                .text_body(&style)
                .child(icon.size(px(16.)).mt(px(2.)).flex_none().text_color(style.colors.accent_text))
                .child(div().flex_1().min_w_0().child(words))
        };
        let asks = "Your assistant asks you before it changes anything there. You can choose this for each tool later.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head(&offer.name, offer.name.clone(), whose, cx))
            .children(offer.about.clone().map(|about| div().text_body(&style).child(about)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(CARD_EDGE)
                    .py(px(12.))
                    .rounded(style.metrics.card_radius)
                    .bg(style.colors.subtle_hover)
                    .child(point(Icon::Globe, where_it_goes(offer)))
                    .child(point(Icon::Shield, asks.into())),
            )
            .children(website.map(|website| div().flex().child(website)))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.name, "Name"))
                    .when(has_blanks, |this| this.child(self.blanks.clone()))
                    .child(div().w_full().child(audience).child(form_words(means, cx))),
            )
            .into_any_element()
    }

    /// What it can do now, and what the assistant does with that unless somebody changes it.
    fn done(&self, connector: &Connector, cx: &App) -> AnyElement {
        let style = cx.style();
        let is_ready = connector.state == ConnectorState::Ready;
        let title = if is_ready { "Connected" } else { "Added" };
        let words = match is_ready {
            true => format!("Your assistant can use {} in every chat now.", connector.name),
            false => format!("Your assistant can use {} as soon as it's connected.", connector.name),
        };
        let trouble = match &connector.state {
            ConnectorState::Trouble { reason, .. } => Some(sentence(reason)),
            ConnectorState::Unfinished => Some("Some settings are missing. Open the connector to fill them in.".into()),
            _ => None,
        };
        let trouble = trouble.map(|why| {
            let notice = Notice::new(Tone::Caution, "Can't connect yet").text(why);
            notice.child(div().text_caption(&style).child("Your hub tries again automatically."))
        });
        let [reads, changes] = by_kind(&connector.tools).map(|tools| tools.len());
        let line = |icon: Icon, count: usize, one: &str, more: &str, then: &str| {
            let tools = if count == 1 { one.to_owned() } else { format!("{count} {more}") };
            (count > 0).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon.size(px(18.)).text_color(style.colors.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).child(tools))
                            .child(div().text_caption(&style).child(then.to_owned())),
                    )
            })
        };
        let reads = line(
            Icon::Search,
            reads,
            "1 tool to look things up",
            "tools to look things up",
            "Your assistant uses them when they help.",
        );
        let changes = line(
            Icon::Edit,
            changes,
            "1 tool to make changes",
            "tools to make changes",
            "Your assistant asks you every time.",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head(&connector.name, title, words, cx))
            .children(trouble)
            .children(reads)
            .children(changes)
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (main, other) = match &self.step {
            // It has its own.
            Step::SignIn(_) => return None,
            Step::Review => (
                Button::new("add", "Add")
                    .busy(self.is_adding)
                    .needs(self.missing(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            ),
            Step::Added(connector) => {
                let (id, name) = (connector.id, connector.name.clone());
                (
                    Button::new("done", "Done").on_click(|_, window, cx| close_dialog(window, cx)),
                    Button::new("tools", "Edit permissions").on_click(move |_, window, cx| {
                        open_details(id, name.clone(), window, cx);
                        close_dialog(window, cx);
                    }),
                )
            }
        };
        Some(dialog_buttons(main.primary(), other, None, cx).into_any_element())
    }
}

impl Render for Add {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (turn, content) = match &self.step {
            Step::Review => (0_usize, self.review(cx)),
            Step::SignIn(sign_in) => return div().child(sign_in.clone()).into_any_element(),
            Step::Added(connector) => (1, self.done(connector, cx)),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(div().child(content).appears(("add", turn)), window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .children(self.buttons(cx))
            .into_any_element()
    }
}
