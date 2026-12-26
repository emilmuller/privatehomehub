//! Everything about one connector: each tool with what the assistant does before it uses it, who else has the connector, and
//! its keys. It has a window of its own, so that the chat stays usable beside it.

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{Account, HomePeople, Loaded, failure, online, seen_by, seen_by_means, visible_to};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        connectors::{CONNECTORS, ChangeConnector, Connector, ConnectorSignIn, ConnectorState, ConnectorTool, Right},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Kind, Notice, Picked, StyledText, Sure, Tone, close_dialog, details_row,
    dialog_buttons, dialog_content, fold_arrow, menu, on_off, open_one_beside, smooth,
};
use uuid::Uuid;

use crate::{
    blanks::{Blanks, Typed},
    look::{RIGHTS, address, by_kind, common_right, rights, sentence, site, state},
    sign_in::{head, sign_in_again},
};

/// Opens the window with everything about a connector.
pub fn open_details(connector: Uuid, name: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Details::new(connector, window, cx));
    open_one_beside(format!("connector-{connector}"), name, px(560.), make, window, cx);
}

struct Details {
    id: Uuid,
    all: Loaded<Vec<Connector>>,
    settings: Option<Settings>,
    /// Which of the two groups of tools are open.
    open: [bool; 2],
    trouble: Option<SharedString>,
}

/// What somebody can type about it. Only whoever added it.
struct Settings {
    name: Entity<InputState>,
    blanks: Entity<Blanks>,
    has_changed: bool,
    is_saving: bool,
    _listens: Vec<Subscription>,
}

impl Details {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[CONNECTORS],
            |this: &mut Self| &mut this.all,
            |session| async move { session.connectors().await },
        );
        // Somebody may remove it anywhere else.
        cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
            if this.all.ready().is_some_and(|all| all.iter().all(|one| one.id != this.id)) {
                close_dialog(window, cx);
            }
        })
        .detach();
        Self { id, all: Loaded::Loading, settings: None, open: [false; 2], trouble: None }
    }

    fn connector(&self) -> Option<&Connector> {
        self.all.ready()?.iter().find(|one| one.id == self.id)
    }

    /// Shows it right away, and takes it back if the hub does not agree.
    fn change(&mut self, change: ChangeConnector, cx: &mut Context<Self>) {
        let id = self.id;
        if let Some(connector) = self.all.ready_mut().and_then(|all| all.iter_mut().find(|one| one.id == id)) {
            change_here(connector, &change);
        }
        self.send(move |session| async move { session.change_connector(id, &change).await }, cx);
    }

    fn send<F: Future<Output = Result<Connector, Error>> + Send + 'static>(
        &mut self,
        call: impl FnOnce(Session) -> F,
        cx: &mut Context<Self>,
    ) {
        self.trouble = None;
        let session = Account::session(cx);
        let answer = online(cx, call(session.clone()));
        let again = online(cx, async move { session.connectors().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // What it really looks like now, if that did not work.
            let all = if answer.is_err() { again.await.ok() } else { None };
            this.update(cx, |this, cx| {
                match answer {
                    Ok(connector) => {
                        if let Some(known) =
                            this.all.ready_mut().and_then(|all| all.iter_mut().find(|one| one.id == connector.id))
                        {
                            *known = connector;
                        }
                    }
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        if let Some(all) = all {
                            this.all = Loaded::Ready(all);
                        }
                    }
                }
                if let Some(settings) = &mut this.settings {
                    settings.is_saving = false;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn allow(&mut self, tools: Vec<String>, right: Right, cx: &mut Context<Self>) {
        let rights: BTreeMap<_, _> = tools.into_iter().map(|tool| (tool, right)).collect();
        self.change(ChangeConnector { rights: Some(rights), ..Default::default() }, cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.settings else { return };
        let name = settings.name.read(cx).value().trim().to_owned();
        if name.is_empty() || !settings.has_changed || settings.is_saving {
            return;
        }
        (settings.is_saving, settings.has_changed) = (true, false);
        let answers = Some(settings.blanks.read(cx).answers(cx));
        self.change(ChangeConnector { name: Some(name), answers, ..Default::default() }, cx);
    }

    /// The fields come once, so that nothing takes away what somebody types.
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let Some(connector) = self.connector().filter(|one| one.is_mine).cloned() else { return };
        let name = cx.new(|cx| {
            let mut name = InputState::new(window, cx);
            name.set_value(connector.name.clone(), window, cx);
            name
        });
        let blanks =
            cx.new(|cx| Blanks::new(&connector.blanks, |blank| connector.given.get(&blank.name).cloned(), window, cx));
        let changed = |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(settings) = &mut this.settings {
                settings.has_changed = true;
            }
            cx.notify();
        };
        let listens = vec![
            cx.subscribe(&name, move |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.save(cx),
                InputEvent::Change => changed(this, cx),
                _ => {}
            }),
            cx.subscribe(&blanks, move |this, _, event: &Typed, cx| match event {
                Typed::Done => this.save(cx),
                Typed::Changed => changed(this, cx),
            }),
        ];
        self.settings = Some(Settings { name, blanks, has_changed: false, is_saving: false, _listens: listens });
    }

    // Drawing

    /// The tools that only look something up, or the others, with one choice for all of them.
    fn group(&self, at: usize, connector: &Connector, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tools = by_kind(&connector.tools)[at].iter().map(|tool| (*tool).clone()).collect::<Vec<_>>();
        if tools.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let (title, about) = match at {
            0 => ("Look things up", format!("Tools that only read, according to {}", site(&connector.place))),
            _ => ("Make changes", "Tools that can add, change or delete something".to_owned()),
        };
        let is_open = self.open[at];
        let names: Vec<_> = tools.iter().map(|tool| tool.name.clone()).collect();
        let common = common_right(&tools.iter().collect::<Vec<_>>());
        let all = Choice::new(("rights", at), rights(), common.and_then(place_of)).placeholder("Custom").on_pick({
            let this = cx.weak_entity();
            move |picked, _, cx| {
                let _ = this.update(cx, |this, cx| this.allow(names.clone(), RIGHTS[picked], cx));
            }
        });
        let turn = cx.listener(move |this, _, _, cx| {
            this.open[at] = !this.open[at];
            cx.notify();
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(56.))
            .pl(px(12.))
            .pr(px(14.))
            .child(
                div()
                    .id(("group", at))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.))
                    .py(px(9.))
                    .child(fold_arrow(is_open, px(14.), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_strong(&style).child(format!("{title} ({})", tools.len())))
                            .child(div().text_caption(&style).child(about)),
                    )
                    .on_click(turn),
            )
            .child(all);
        let rows = is_open.then(|| {
            let rows = tools.iter().enumerate().map(|(index, tool)| self.tool(at, index, tool, cx));
            div().flex().flex_col().children(rows.collect::<Vec<_>>())
        });
        Some(
            div()
                .when(at > 0, |this| this.border_t_1().border_color(c.divider))
                .child(head)
                .child(smooth(("tools", at)).children(rows))
                .into_any_element(),
        )
    }

    fn tool(&self, at: usize, index: usize, tool: &ConnectorTool, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let this = cx.weak_entity();
        let name = tool.name.clone();
        let right = Choice::new(SharedString::from(format!("right-{at}-{index}")), rights(), place_of(tool.right))
            .on_pick(move |picked, _, cx| {
                let _ = this.update(cx, |this, cx| this.allow(vec![name.clone()], RIGHTS[picked], cx));
            });
        let changed = tool.has_changed.then(|| {
            let words = "Its description has changed since you allowed it, so your assistant asks again.";
            div().text_caption(&style).text_color(c.waiting_text).child(words)
        });
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .pl(px(36.))
            .pr(px(14.))
            .py(px(8.))
            .border_t_1()
            .border_color(c.divider)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).child(tool.title.clone()))
                    .children(tool.about.clone().map(|about| div().text_caption(&style).line_clamp(3).child(about)))
                    .children(changed),
            )
            .child(right)
            .into_any_element()
    }

    fn tools(&self, connector: &Connector, cx: &mut Context<Self>) -> Option<AnyElement> {
        if connector.tools.is_empty() {
            return None;
        }
        let groups: Vec<_> = (0..2).filter_map(|at| self.group(at, connector, cx)).collect();
        let words = format!(
            "Your assistant also asks before it sends something private to {}, unless you asked it to.",
            site(&connector.place)
        );
        Some(part("What your assistant can do", Card::new().flush().children(groups), Some(words), cx))
    }

    fn sharing(&self, connector: &Connector, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        if !connector.is_mine {
            let who = HomePeople::name(connector.added_by, cx).unwrap_or("Someone").to_owned();
            let how = match connector.is_access_shared {
                true => format!("Your assistant uses {who}'s account there."),
                false => "Your assistant uses your own account there.".to_owned(),
            };
            let words = format!("{who} added this. Visible to: {}. {how}", seen_by(connector.audience, cx));
            return div().text_body(&style).child(words).into_any_element();
        }
        let this = cx.weak_entity();
        let choice = visible_to("audience", connector.audience, cx, move |audience, _, cx| {
            let change = ChangeConnector { audience: Some(audience), ..Default::default() };
            let _ = this.update(cx, |this, cx| this.change(change, cx));
        });
        let has_account = connector.sign_in != ConnectorSignIn::NotNeeded || !connector.blanks.is_empty();
        let access = (connector.audience != Audience::Private && has_account).then(|| {
            let turn = cx.listener(|this, on: &bool, _, cx| {
                this.change(ChangeConnector { is_access_shared: Some(*on), ..Default::default() }, cx);
            });
            let words = match connector.is_access_shared {
                true => "They can see and do everything there that you can.",
                false => "Everyone signs in with their own account.",
            };
            let shared = "Let them use my account";
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .pt(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).child(shared))
                        .child(div().text_caption(&style).child(words)),
                )
                .child(on_off("access", shared, connector.is_access_shared, cx, move |on, window, cx| {
                    turn(&on, window, cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(choice)
            .child(div().text_caption(&style).child(seen_by_means(connector.audience, cx)))
            .child(smooth("access").children(access))
            .into_any_element()
    }

    fn settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.settings.as_ref()?;
        let save = settings.has_changed || settings.is_saving;
        let save = save.then(|| {
            let save = Button::new("save", "Save").busy(settings.is_saving);
            div().flex().pt(px(14.)).child(save.on_click(cx.listener(|this, _, _, cx| this.save(cx))))
        });
        let has_blanks = !settings.blanks.read(cx).is_empty();
        let form = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(Field::new(&settings.name, "Name"))
            .when(has_blanks, |this| this.child(settings.blanks.clone()));
        Some(div().child(form).child(smooth("save").children(save)).into_any_element())
    }

    fn about(&self, connector: &Connector, cx: &App) -> AnyElement {
        let style = cx.style();
        let row = |label: &'static str, value: String| {
            details_row(label, div().min_w_0().child(value), &style).into_any_element()
        };
        let protocol = connector.protocol.clone().map(|version| row("MCP version", version));
        let rows = [Some(row("Address", address(&connector.place).to_owned())), protocol].into_iter().flatten();
        let rows = div().flex().flex_col().gap(px(6.)).children(rows);
        part("Details", rows, None, cx)
    }

    fn buttons(&self, connector: &Connector, cx: &mut Context<Self>) -> AnyElement {
        let more = Button::new("more", "More").kind(Kind::Subtle).opens_menu();
        let known = connector.clone();
        let menu = menu("more-menu", more, Anchor::BottomLeft, offers(connector), move |index, window, cx| {
            act(&known, index, window, cx);
        });
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        dialog_buttons(done, div(), Some(menu.into_any_element()), cx).into_any_element()
    }
}

/// A part of the window with its title.
fn part(title: &'static str, inside: impl IntoElement, words: Option<String>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().text_strong(&style).child(title))
        .child(inside)
        .children(words.map(|words| div().text_caption(&style).child(words)))
        .into_any_element()
}

fn place_of(right: Right) -> Option<usize> {
    RIGHTS.iter().position(|one| *one == right)
}

/// What the hub makes of a change, for the moment until it answers.
pub fn change_here(connector: &mut Connector, change: &ChangeConnector) {
    let ChangeConnector { name, audience, is_access_shared, is_off, rights, answers: _ } = change;
    if let Some(name) = name {
        connector.name.clone_from(name);
    }
    if let Some(audience) = audience {
        connector.audience = *audience;
    }
    if let Some(is_shared) = is_access_shared {
        connector.is_access_shared = *is_shared;
    }
    if let Some(is_off) = is_off {
        connector.is_off = *is_off;
    }
    for tool in &mut connector.tools {
        if let Some(right) = rights.as_ref().and_then(|rights| rights.get(&tool.name)) {
            (tool.right, tool.has_changed) = (*right, false);
        }
    }
}

/// What can be done with a connector, for its three dots and a right click in every place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    SignIn,
    Refresh,
    SignOut,
    Remove,
}

fn offered(connector: &Connector) -> Vec<Offer> {
    let sign_in = match (connector.sign_in, &connector.state) {
        (ConnectorSignIn::SignedIn, _) => Some(Offer::SignOut),
        (ConnectorSignIn::SignedOut, _) | (_, ConnectorState::SignIn { .. }) => Some(Offer::SignIn),
        (ConnectorSignIn::NotNeeded, _) => None,
    };
    // Whoever uses the account of somebody else has nothing to sign out of.
    let sign_in = sign_in.filter(|_| connector.is_mine || !connector.is_access_shared);
    let remove = connector.is_mine.then_some(Offer::Remove);
    [Some(Offer::Refresh), sign_in, remove].into_iter().flatten().collect()
}

pub fn offers(connector: &Connector) -> Vec<Picked> {
    let words = offered(connector).into_iter().map(|offer| match offer {
        Offer::SignIn => Picked::from("Sign in"),
        Offer::Refresh => Picked::from("Refresh tools"),
        Offer::SignOut => Picked::from("Sign out"),
        Offer::Remove => Picked::from("Remove connector").divided(),
    });
    words.collect()
}

pub fn act(connector: &Connector, index: usize, window: &mut Window, cx: &mut App) {
    let id = connector.id;
    match offered(connector).get(index) {
        Some(Offer::SignIn) => sign_in_again(id, connector.name.clone(), window, cx),
        Some(Offer::Refresh) => {
            run("Couldn't refresh the tools", move |session| async move { session.refresh_connector(id).await }, cx);
        }
        Some(Offer::SignOut) => {
            run("Couldn't sign out", move |session| async move { session.sign_out_of_connector(id).await }, cx)
        }
        Some(Offer::Remove) => remove(connector, window, cx),
        None => {}
    }
}

fn remove(connector: &Connector, window: &mut Window, cx: &mut App) {
    let id = connector.id;
    let name = &connector.name;
    let others = match connector.audience {
        Audience::Private => "",
        _ => " It is removed for everyone who uses it.",
    };
    let words = format!(
        "Your hub deletes the sign-in, the keys and what you allowed.{others} Nothing is deleted at {}.",
        site(&connector.place)
    );
    let act = move |cx: &mut App| {
        run("Couldn't remove the connector", move |session| async move { session.remove_connector(id).await }, cx);
    };
    Sure::lose(format!("Remove {name}?"), words, "Remove", act, window, cx);
}

/// Does something from a menu. The pages hear of it by themselves.
fn run<T: Send + 'static, F: Future<Output = Result<T, Error>> + Send + 'static>(
    what: &'static str,
    call: impl FnOnce(Session) -> F,
    cx: &mut App,
) {
    let answer = online(cx, call(Account::session(cx)));
    cx.spawn(async move |cx| {
        if let Err(error) = answer.await {
            cx.update(|cx| hub_app::did_not_work(what, &error, cx));
        }
    })
    .detach();
}

/// Why it does not work, with the button that helps.
pub fn trouble(connector: &Connector) -> Option<Notice> {
    let (id, name) = (connector.id, connector.name.clone());
    match &connector.state {
        ConnectorState::SignIn { reason } => {
            let words = match reason {
                Some(reason) => sentence(reason),
                None => format!("Your assistant can use {name} as soon as you've signed in."),
            };
            let button = Button::new("sign-in", "Sign in").primary();
            let button = button.on_click(move |_, window, cx| sign_in_again(id, name.clone(), window, cx));
            Some(
                Notice::new(Tone::Info, "Sign in to use this connector")
                    .text(words)
                    .child(div().flex().pt(px(8.)).child(button)),
            )
        }
        ConnectorState::Trouble { .. } => Some(Notice::new(Tone::Caution, "Can't connect").text(state(connector))),
        ConnectorState::Unfinished => {
            Some(Notice::new(Tone::Caution, "Some settings are missing").text("Fill them in below and save."))
        }
        _ => None,
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare(window, cx);
        let Some(connector) = self.connector().cloned() else {
            return self.all.show(cx, |_| div().into_any_element());
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(head(&connector.name, connector.name.clone(), state(&connector), cx))
            .child(smooth("trouble").in_gap(px(20.)).children(trouble(&connector)))
            .children(connector.about.clone().map(|about| div().text_body(&cx.style()).child(about)))
            .children(self.tools(&connector, cx))
            .child(self.sharing(&connector, cx))
            .children(self.settings(cx))
            .child(self.about(&connector, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(&connector, cx))
            .into_any_element()
    }
}
