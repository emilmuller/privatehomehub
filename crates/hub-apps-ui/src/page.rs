use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online, words::ago};
use hub_client::{
    Error,
    protocol::{
        ProblemCode,
        apps::{AreaInfo, ConnectedApp, ConnectedApps},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Copyable, Field, Icon, Kind, Notice, PAGE_WIDTH, StyledText, Tone, Toolbar, paper,
    screen, smooth,
};
use uuid::Uuid;

use crate::{
    constellation::{HEIGHT, constellation},
    decide::{About, Decide},
    look::{permissions, tile},
};

/// Letters in the code of an app that wants to connect.
const CODE: usize = 8;

pub struct Page {
    connected: Loaded<ConnectedApps>,
    code: Entity<InputState>,
    looking: bool,
    wrong_code: Option<SharedString>,
    /// The app somebody wants to disconnect, until they are sure.
    asking: Option<Uuid>,
    trouble: Option<SharedString>,
}

impl Page {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["apps"],
            |this: &mut Self| &mut this.connected,
            |session| async move { session.connected_apps().await },
        );
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("abcd-2345"));
        cx.subscribe_in(&code, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.look(window, cx),
            InputEvent::Change => {
                this.wrong_code = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        // "Used a minute ago" has to grow older by itself.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { connected: Loaded::Loading, code, looking: false, wrong_code: None, asking: None, trouble: None }
    }

    /// Something worked, so what went wrong before is history.
    pub fn forget_trouble(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.notify();
    }

    fn has_code(&self, cx: &Context<Self>) -> bool {
        self.code.read(cx).value().chars().filter(|c| c.is_ascii_alphanumeric()).count() == CODE
    }

    /// Finds out which app shows this code.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.looking || !self.has_code(cx) {
            return;
        }
        self.looking = true;
        self.wrong_code = None;
        let code = self.code.read(cx).value().to_string();
        let session = Account::session(cx);
        let call = online(cx, {
            let code = code.clone();
            async move { session.app_request(&code).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.looking = false;
                match answer {
                    Ok(request) => {
                        this.code.update(cx, |state, cx| state.set_value("", window, cx));
                        this.decide(About::Asking { code, request }, window, cx);
                    }
                    Err(Error::Refused(problem)) if problem.code == ProblemCode::NotFound => {
                        let words = "No app is waiting with this code. Codes work for ten minutes.";
                        this.wrong_code = Some(words.into());
                    }
                    Err(error) => this.wrong_code = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn decide(&mut self, about: About, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connected) = self.connected.ready() else { return };
        let (areas, addresses) = (connected.areas.clone(), connected.addresses.clone());
        let this = cx.weak_entity();
        // The dialog reads the page, so it opens when this update is over.
        window.defer(cx, move |window, cx| Decide::open(about, areas, addresses, this, window, cx));
    }

    fn disconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.asking = None;
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.disconnect_app(id).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// What to enter in an app that asks where the hub is.
    fn addresses(&self, connected: &ConnectedApps, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let style = cx.style();
        let hub = connected.addresses.first()?;
        let known = connected.areas.iter().filter_map(|area| Some((area, area.path.as_ref()?)));
        let rows = known.enumerate().map(|(index, (area, path))| {
            div()
                .flex_1()
                .min_w(px(320.))
                .when(index > 0, |this| this.border_l_1().border_color(style.colors.divider))
                .child(Copyable::new(("address", index), area.name.clone(), format!("{hub}{path}")))
        });
        let text = if hub.starts_with("http://") {
            "For apps that ask where your hub is. These only work on the computer that runs it, until it has a secure address."
        } else {
            "For apps that ask where your hub is."
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_strong(&style).child("Addresses"))
                        .child(div().text_caption(&style).child(text)),
                )
                .child(Card::new().flush().child(div().flex().flex_wrap().children(rows))),
        )
    }

    /// The two ways to connect an app, side by side.
    fn connect(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ready = self.connected.ready().is_some();
        let has_code = self.has_code(cx);
        let code = way(Icon::Sparkle, "The app shows a code", "As newer apps and AI assistants do.", cx).child(
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Field::new(&self.code, "Code").error(self.wrong_code.clone()).disabled(self.looking)),
                )
                .child(
                    // In line with the field, which has its label above it.
                    div().pt(px(26.)).child(
                        Button::new("look", "Continue")
                            .primary()
                            .large()
                            .busy(self.looking)
                            .disabled(!has_code || !ready)
                            .on_click(cx.listener(|this, _, window, cx| this.look(window, cx))),
                    ),
                ),
        );
        let password = way(Icon::Key, "The app asks for a password", "As calendar programs and most others do.", cx)
            .child(div().flex_1())
            .child(
                div().flex().child(
                    Button::new("new", "Make a password")
                        .icon(Icon::Add)
                        .large()
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, window, cx| this.decide(About::New, window, cx))),
                ),
            );
        div().flex().flex_wrap().gap(px(16.)).child(code).child(password)
    }

    fn app(
        &self,
        app: &ConnectedApp,
        areas: &[AreaInfo],
        (first, last): (bool, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = cx.style();
        let id = app.id;
        let asking = self.asking == Some(id);
        let used = match app.last_used_at {
            Some(moment) => format!("used {}", ago(moment)),
            None => "not used yet".into(),
        };
        let text = match (&app.website, asking) {
            (_, true) => "It stops working right away. What it already copied stays there.".to_owned(),
            (Some(website), _) => format!("{website}, {used}"),
            (None, _) => format!("With a password, {used}"),
        };
        let title = if asking { format!("Disconnect {}?", app.name) } else { app.name.clone() };
        let buttons = if asking {
            vec![
                Button::new("keep", "Keep").on_click(cx.listener(|this, _, _, cx| {
                    this.asking = None;
                    cx.notify();
                })),
                Button::new("sure", "Disconnect")
                    .kind(Kind::Danger)
                    .on_click(cx.listener(move |this, _, _, cx| this.disconnect(id, cx))),
            ]
        } else {
            let known = app.clone();
            vec![
                Button::new(SharedString::from(format!("change-{id}")), "Change").on_click(
                    cx.listener(move |this, _, window, cx| this.decide(About::Known(known.clone()), window, cx)),
                ),
                Button::icon_only(
                    SharedString::from(format!("disconnect-{id}")),
                    Icon::Close,
                    format!("Disconnect {}", app.name),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asking = Some(id);
                    cx.notify();
                })),
            ]
        };
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .p(px(16.))
            .when(!first, |this| this.border_t_1().border_color(style.colors.divider))
            .when(asking, |this| {
                let radius = style.metrics.card_radius;
                this.bg(style.colors.critical_background)
                    .when(first, |this| this.rounded_t(radius))
                    .when(last, |this| this.rounded_b(radius))
            })
            .child(tile(&app.name, px(44.), cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(title))
                    .child(div().text_caption(&style).child(text))
                    .child(div().pt(px(8.)).child(permissions(&app.allowed, areas, cx))),
            )
            .children(buttons)
    }

    fn list(&self, connected: &ConnectedApps, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let style = cx.style();
        if connected.apps.is_empty() {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .py(px(32.))
                .child(div().text_subtitle(&style).child("Nothing connected yet"))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(style.colors.text_secondary)
                        .child("Your home lives in your hub. How you look at it is up to you."),
                )
                .into_any_element();
        }
        let mut card = Card::new().flush();
        for (index, app) in connected.apps.iter().enumerate() {
            card = card.child(self.app(app, &connected.areas, (index == 0, index + 1 == connected.apps.len()), cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_strong(&style).child("Connected"))
            .child(card)
            .into_any_element()
    }
}

/// One way to connect an app.
fn way(icon: Icon, title: &'static str, text: &'static str, cx: &Context<Page>) -> gpui_kit::Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(320.))
        .gap(px(18.))
        .p(px(20.))
        .relative()
        .rounded(style.metrics.card_radius)
        .child(paper(style.metrics.card_radius))
        .child(
            div()
                .flex()
                .gap(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(40.))
                        .rounded(px(11.))
                        .bg(style.colors.selected)
                        .child(icon.size(px(20.)).text_color(style.colors.accent_text)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_strong(&style).child(title))
                        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text)),
                ),
        )
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.connected {
            Loaded::Ready(connected) => self.list(connected, cx),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let text = "They work for you alone, and get only what you allow.";
        let style = cx.style();
        let known = self.connected.ready().map(|connected| connected.apps.as_slice());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(HEIGHT))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(400.))
                    .child(div().text_title(&style).child("Your favorite apps, with your home in them"))
                    .child(div().pt(px(6.)).text_body(&style).text_color(style.colors.text_secondary).child(text)),
            )
            .child(constellation(known, cx));
        let body = div().id("apps").size_full().overflow_y_scroll().px(px(28.)).pb(px(36.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .max_w(PAGE_WIDTH)
                .child(header)
                .child(
                    smooth("trouble")
                        .in_gap(px(18.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                )
                .child(self.connect(cx))
                .child(list)
                .children(self.connected.ready().and_then(|connected| self.addresses(connected, cx))),
        );
        screen(Toolbar::new("Connected apps"), body, cx)
    }
}
