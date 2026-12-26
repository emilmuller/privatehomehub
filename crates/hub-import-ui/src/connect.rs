//! Other systems that the hub itself stays connected to.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, failure, online, words};
use hub_client::{
    Error, Session,
    protocol::sources::{ChangeSource, NewSource, Service, Source, SourceState},
};
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, Picked, StyledText, Tone, close_dialog, dialog_buttons,
    dialog_content, in_order, menu, open_dialog, progress_ring, row, smooth, switch,
};
use uuid::Uuid;

use crate::{guide::steps, page::Bring};

const STEPS: [&str; 3] = [
    "In a browser, open Immich, click your picture, then \"Account settings\" and \"API keys\".",
    "Create a key with these permissions: user.read, album.read, asset.read and asset.download. These are read-only.",
    "Copy the key and paste it here. It's stored encrypted on your hub.",
];

#[derive(Default)]
pub struct Connections {
    /// The one somebody wants to end, until they are sure.
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
}

impl Bring {
    pub fn connections(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sources = self.sources.ready().filter(|sources| !sources.is_empty())?.clone();
        let rows: Vec<_> =
            sources.iter().enumerate().map(|(index, one)| (one.id, self.connection(one, index == 0, cx))).collect();
        let trouble = self.connections.trouble.clone();
        let trouble = trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
        let trouble = smooth("connection-trouble").in_gap(px(16.)).children(trouble);
        let connections = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(trouble)
            .child(Card::new().flush().child(in_order("sources", px(0.), rows)));
        Some(connections.into_any_element())
    }

    fn call<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.connections.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn change(&mut self, id: Uuid, change: ChangeSource, cx: &mut Context<Self>) {
        self.call(async move |session: Session| session.change_source(id, &change).await.map(drop), cx);
    }

    fn connection(&self, source: &Source, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = source.id;
        let name = source.service.name();
        if self.connections.leaving == Some(id) {
            let end = Button::new("end", "Disconnect").primary().on_click(cx.listener(move |this, _, _, cx| {
                this.connections.leaving = None;
                this.call(async move |session: Session| session.remove_source(id).await, cx);
                cx.notify();
            }));
            let stay = Button::cancel("stay").on_click(cx.listener(|this, _, _, cx| {
                this.connections.leaving = None;
                cx.notify();
            }));
            return row(
                Icon::Warning.size(px(22.)).text_color(c.waiting_text),
                format!("Disconnect from {name}?"),
                "Photos you've already imported stay in your hub.",
                vec![end.into_any_element(), stay.into_any_element()],
                first,
                cx,
            )
            .into_any_element();
        }
        let front = match &source.state {
            _ if source.paused => Icon::Moon.size(px(22.)).text_color(c.text_secondary).into_any_element(),
            SourceState::Working => progress_ring(("source", id.as_u128() as usize), px(22.), cx).into_any_element(),
            SourceState::Done => Icon::Success.size(px(22.)).text_color(c.accent_text).into_any_element(),
            SourceState::Trouble { .. } => Icon::Warning.size(px(22.)).text_color(c.waiting_text).into_any_element(),
        };
        let stay = source.stay_connected;
        let paused = source.paused;
        let options = vec![
            Picked::from("Check for new photos").icon(Icon::Refresh),
            Picked::from(if paused { "Resume" } else { "Pause" }).icon(if paused { Icon::Play } else { Icon::Moon }),
            Picked::from("Import new photos automatically").icon(Icon::Repeat).chosen(stay),
            Picked::from("Change API key").icon(Icon::Key),
            Picked::from("Disconnect").icon(Icon::Delete).divided(),
        ];
        let page = cx.entity();
        let again = Again { id, service: source.service, address: source.address.clone() };
        let more = Button::icon_only(("more", id.as_u128() as usize), Icon::More, "More").kind(Kind::Subtle);
        let more =
            menu(("source-menu", id.as_u128() as usize), more, Anchor::TopRight, options, move |index, window, cx| {
                match index {
                    3 => new_key(again.clone(), window, cx),
                    _ => page.update(cx, |this, cx| match index {
                        0 => this.call(async move |session: Session| session.look_now(id).await, cx),
                        1 => this.change(id, ChangeSource { paused: Some(!paused), ..Default::default() }, cx),
                        2 => this.change(id, ChangeSource { stay_connected: Some(!stay), ..Default::default() }, cx),
                        _ => {
                            this.connections.leaving = Some(id);
                            cx.notify();
                        }
                    }),
                }
            });
        let title = format!("{name}, {}", source.account);
        row(front, title, how_it_is(source), vec![more.into_any_element()], first, cx).into_any_element()
    }
}

fn how_it_is(source: &Source) -> String {
    let count = |count: u64| words::many(count as usize, "photo or video", "photos and videos");
    let here = format!("{} imported", count(source.here));
    let failed = match source.failed {
        0 => String::new(),
        failed => format!(". {} failed and will be retried", count(failed)),
    };
    match &source.state {
        _ if source.paused => format!("Paused. {here}"),
        SourceState::Trouble { why } => {
            // Some of them are questions.
            let why = words::capital(why);
            let end = if why.ends_with(['.', '?', '!']) { "" } else { "." };
            format!("{why}{end} The hub will try again. {here}")
        }
        SourceState::Working if source.waiting > 0 => {
            format!("{here}, {} remaining", words::many(source.waiting as usize, "more", "more"))
        }
        SourceState::Working => format!("{here}. Checking for photos…"),
        SourceState::Done => match source.looked_at.filter(|_| source.stay_connected) {
            Some(then) => format!("{here}{failed}. Last checked {}", words::ago(then)),
            None => format!("{here}{failed}"),
        },
    }
}

/// A connection that is there already and needs another key.
#[derive(Clone)]
struct Again {
    id: Uuid,
    service: Service,
    address: String,
}

/// Asks for what it takes to connect to Immich.
pub fn ask(window: &mut Window, cx: &mut App) {
    open_dialog("Connect to Immich", px(560.), |window, cx| cx.new(|cx| Form::new(None, window, cx)), window, cx);
}

fn new_key(again: Again, window: &mut Window, cx: &mut App) {
    let title = format!("Change API key for {}", again.service.name());
    open_dialog(title, px(560.), |window, cx| cx.new(|cx| Form::new(Some(again), window, cx)), window, cx);
}

struct Form {
    again: Option<Again>,
    address: Entity<InputState>,
    key: Entity<InputState>,
    stay_connected: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(again: Option<Again>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("192.168.1.20:2283"));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        for field in [&address, &key] {
            cx.subscribe_in(field, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.connect(window, cx);
                }
            })
            .detach();
        }
        let first = if again.is_some() { &key } else { &address };
        first.update(cx, |field, cx| field.focus(window, cx));
        Self { again, address, key, stay_connected: true, busy: false, trouble: None }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        let key = self.key.read(cx).value().trim().to_owned();
        if self.busy {
            return;
        }
        if key.is_empty() || (address.is_empty() && self.again.is_none()) {
            self.trouble = Some("Enter the address and the API key.".into());
            return cx.notify();
        }
        self.busy = true;
        self.trouble = None;
        cx.notify();
        let session = Account::session(cx);
        let stay_connected = self.stay_connected;
        let again = self.again.as_ref().map(|again| again.id);
        let answer = online(cx, async move {
            match again {
                Some(id) => session.change_source(id, &ChangeSource { key: Some(key), ..Default::default() }).await,
                None => session.add_source(&NewSource { service: Service::Immich, address, key, stay_connected }).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(_) => close_dialog(window, cx),
                Err(error) => {
                    this.busy = false;
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let this = cx.entity();
        let address = Field::new(&self.address, "Address of Immich")
            .hint("The same address you use in a browser. Your hub must be able to reach it.")
            .disabled(self.busy);
        let stay = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).child("Import new photos automatically"))
                    .child(
                        div()
                            .text_caption(&style)
                            .child("Checks every few minutes. If this is off, photos are imported once."),
                    ),
            )
            .child(switch("stay", "", self.stay_connected, cx, move |on, _, cx| {
                this.update(cx, |this, cx| {
                    this.stay_connected = on;
                    cx.notify();
                });
            }));
        let is_new = self.again.is_none();
        let where_it_is = self
            .again
            .as_ref()
            .map(|again| div().text_body(&style).text_color(c.text_secondary).child(format!("For {}", again.address)));
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(where_it_is)
            .when(is_new, |this| this.child(address))
            .child(steps(&STEPS, cx))
            .child(Field::new(&self.key, "API key").password().disabled(self.busy))
            .when(is_new, |this| this.child(stay));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(fields, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(
                self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't connect").text(words)),
            ))
            .child(dialog_buttons(
                Button::new("connect", if is_new { "Connect" } else { "Save" })
                    .primary()
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
