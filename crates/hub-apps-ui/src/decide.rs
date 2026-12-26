//! The dialog in which somebody decides what an app may do, and gets its password if it needs one.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, WeakEntity, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::{
    Error,
    protocol::{
        apps::{Access, Allowed, AppPassword, AppRequest, AreaInfo, ConnectedApp},
        clean_name,
    },
};
use hub_ui::{
    ActiveStyle, Asked, Button, Copyable, Field, Icon, Kind, Notice, Segmented, StyledText, Tone, close_dialog,
    dialog_buttons, letter_tile, on_off, open_dialog, smooth,
};

use crate::{look::icon_of, page::Page};

/// Which app it is about.
pub enum About {
    /// One that signs in with a password. The person gives it a name.
    New,
    /// One that shows a code and waits.
    Asking {
        code: String,
        request: AppRequest,
    },
    Known(ConnectedApp),
}

pub struct Decide {
    page: WeakEntity<Page>,
    about: About,
    areas: Vec<AreaInfo>,
    addresses: Vec<String>,
    allowed: Allowed,
    name: Entity<InputState>,
    busy: bool,
    trouble: Option<SharedString>,
    /// Shown once, after connecting an app that needs it.
    password: Option<AppPassword>,
}

impl Decide {
    pub fn open(
        about: About,
        areas: Vec<AreaInfo>,
        addresses: Vec<String>,
        page: WeakEntity<Page>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (title, mut allowed) = match &about {
            About::New => ("Connect an app".to_owned(), Allowed::default()),
            About::Asking { request, .. } => (format!("Allow {} to connect?", request.name), request.wants.clone()),
            About::Known(app) => (app.name.clone(), app.allowed.clone()),
        };
        // With a single thing to choose, that is what they came for.
        if let ([only], true) = (areas.as_slice(), allowed.areas.is_empty()) {
            allowed.areas.insert(only.id.clone(), Access::Read);
        }
        let is_new = matches!(about, About::New);
        let make = move |window: &mut Window, cx: &mut Context<Self>| {
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("Thunderbird on my laptop"));
            cx.subscribe_in(&name, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } if this.is_complete(cx) => this.save(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            Self { page, about, areas, addresses, allowed, name, busy: false, trouble: None, password: None }
        };
        let make = move |window: &mut Window, cx: &mut App| -> Asked {
            let view = cx.new(|cx| make(window, cx));
            let focus = view.read(cx).name.focus_handle(cx);
            if is_new { Asked::focused(view, focus) } else { view.into() }
        };
        open_dialog(title, px(520.), make, window, cx);
    }

    fn is_complete(&self, cx: &App) -> bool {
        let named = !matches!(self.about, About::New) || clean_name(&self.name.read(cx).value()).is_ok();
        named && !self.allowed.areas.is_empty() && !self.busy
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, allowed) = (Account::session(cx), self.allowed.clone());
        match &self.about {
            About::New => {
                let name = self.name.read(cx).value().to_string();
                self.run(window, cx, async move { session.connect_app(&name, allowed).await.map(Some) });
            }
            About::Asking { code, .. } => {
                let code = code.clone();
                self.run(window, cx, async move { session.answer_app(&code, Some(allowed)).await.map(|()| None) });
            }
            About::Known(app) => {
                let id = app.id;
                self.run(window, cx, async move { session.change_app(id, &allowed).await.map(|_| None) });
            }
        }
    }

    fn turn_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let About::Asking { code, .. } = &self.about else { return close_dialog(window, cx) };
        let (session, code) = (Account::session(cx), code.clone());
        self.run(window, cx, async move { session.answer_app(&code, None).await.map(|()| None) });
    }

    /// Closes the dialog when it is done, unless there is a password to show.
    fn run(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        call: impl Future<Output = Result<Option<AppPassword>, Error>> + Send + 'static,
    ) {
        self.busy = true;
        self.trouble = None;
        let call = online(cx, call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(password) => {
                        this.page.update(cx, |page, cx| page.forget_trouble(cx)).ok();
                        if password.is_none() {
                            close_dialog(window, cx);
                        }
                        this.password = password;
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn allow(&mut self, area: &str, access: Option<Access>, cx: &mut Context<Self>) {
        match access {
            Some(access) => self.allowed.areas.insert(area.into(), access),
            None => self.allowed.areas.remove(area),
        };
        cx.notify();
    }

    /// One part of the hub and how much of it the app gets.
    fn area(&self, index: usize, area: &AreaInfo, cx: &mut Context<Self>) -> AnyElement {
        let allowed = self.allowed.areas.get(&area.id).copied();
        let id = area.id.clone();
        let control = if area.can_write {
            let selected = match allowed {
                None => 0,
                Some(Access::Read) => 1,
                Some(Access::Write) => 2,
            };
            let pick = cx.listener(move |this, picked: &usize, _, cx| {
                this.allow(&id, [None, Some(Access::Read), Some(Access::Write)][*picked], cx);
            });
            // Areas come from the hub, so the ids of the controls are their places in the list.
            div()
                .id(("access", index))
                .child(
                    Segmented::new("access", &["Off", "Read", "Edit"], selected, move |picked, window, cx| {
                        pick(&picked, window, cx);
                    })
                    .notes([
                        "The app gets nothing from here",
                        "The app sees what's here and can't change it",
                        "The app can also add, change and delete",
                    ]),
                )
                .into_any_element()
        } else {
            let turn = cx.listener(move |this, on: &bool, _, cx| this.allow(&id, on.then_some(Access::Read), cx));
            on_off(("area", index), area.name.clone(), allowed.is_some(), cx, move |on, window, cx| {
                turn(&on, window, cx)
            })
            .into_any_element()
        };
        choice(icon_of(&area.id), &area.name, &area.about, control, index == 0, cx).into_any_element()
    }

    fn questions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let areas: Vec<_> = self.areas.iter().enumerate().map(|(index, area)| self.area(index, area, cx)).collect();
        let private = self.allowed.private;
        let turn = cx.listener(|this, on: &bool, _, cx| {
            this.allowed.private = *on;
            cx.notify();
        });
        let private = on_off("private", "Private items", private, cx, move |on, window, cx| turn(&on, window, cx));
        let private = choice(
            Icon::Lock,
            "Private items",
            "If this is off, the app only sees what everyone at home can see",
            private.into_any_element(),
            false,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_strong(&style).child("Permissions"))
            .child(frame(cx).children(areas).child(private))
    }

    /// Who is asking. What an app calls itself could be a lie, but its website is certain.
    fn who(&self, cx: &App) -> Option<AnyElement> {
        let style = cx.style();
        let (name, website, goes_to) = match &self.about {
            About::New => return None,
            About::Asking { request, .. } => (&request.name, Some(&request.website), request.goes_to.as_ref()),
            About::Known(app) => (&app.name, app.website.as_ref(), None),
        };
        let words = match website {
            Some(website) => format!("From {website}"),
            None => "Signs in with an app password".into(),
        };
        let elsewhere =
            goes_to.filter(|to| Some(*to) != website).map(|to| format!("After you allow it, you're sent to {to}"));
        let icon = if website.is_some() { Icon::Shield } else { Icon::Key };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(letter_tile(name, px(48.), cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_strong(&style).truncate().child(name.clone()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_caption(&style)
                                .child(icon.size(px(12.)))
                                .child(words),
                        )
                        .children(elsewhere.map(|words| div().text_caption(&style).child(words))),
                )
                .into_any_element(),
        )
    }

    fn ask(&self, cx: &mut Context<Self>) -> AnyElement {
        let (yes, no) = match self.about {
            About::New => ("Create password", "Cancel"),
            About::Asking { .. } => ("Allow", "Deny"),
            About::Known(_) => ("Save", "Cancel"),
        };
        let asks = matches!(self.about, About::Asking { .. });
        let main = Button::new("yes", yes)
            .primary()
            .busy(self.busy)
            .disabled(!self.is_complete(cx) && !self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let other = Button::new("no", no)
            .kind(if asks { Kind::Danger } else { Kind::Standard })
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.turn_away(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                smooth("trouble")
                    .in_gap(px(20.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .children(self.who(cx))
            .when(matches!(self.about, About::New), |this| {
                this.child(
                    Field::new(&self.name, "App name").hint("To help you recognize it later.").disabled(self.busy),
                )
            })
            .child(self.questions(cx))
            .when(asks, |this| {
                this.child(Notice::new(Tone::Caution, "Did you start this?").text(
                    "If someone else sent you this code, choose Deny. Otherwise they get access to your account.",
                ))
            })
            .child(dialog_buttons(main, other, None, cx))
            .into_any_element()
    }

    /// Everything to enter in the other program.
    fn done(&self, made: &AppPassword, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let hub = self.addresses.first().cloned().unwrap_or_default();
        let paths: Vec<_> = self
            .areas
            .iter()
            .filter(|area| made.app.allowed.areas.contains_key(&area.id))
            .filter_map(|area| Some((area.name.clone(), area.path.clone()?)))
            .collect();
        let mut fields = vec![];
        if paths.is_empty() {
            fields.push(("Address".to_owned(), hub.clone()));
        }
        let single = paths.len() == 1;
        fields.extend(paths.into_iter().map(|(name, path)| {
            let label = if single { "Address".to_owned() } else { format!("Address for {}", name.to_lowercase()) };
            (label, format!("{hub}{path}"))
        }));
        fields.push(("Username".into(), made.username.clone()));
        fields.push(("Password".into(), made.password.clone()));
        let rows = fields.into_iter().enumerate().map(|(index, (label, value))| {
            div().when(index > 0, |this| this.border_t_1().border_color(style.colors.divider)).child(Copyable::new(
                ("copy", index),
                label,
                value,
            ))
        });
        let rows: Vec<_> = rows.collect();
        let only_here = hub.starts_with("http://");
        let close = Button::new("close", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                div().flex().items_center().gap(px(14.)).child(letter_tile(&made.app.name, px(48.), cx)).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_strong(&style).truncate().child(format!("Enter this in {}", made.app.name)))
                        .child(
                            div()
                                .text_caption(&style)
                                .child("This password is only shown once. You can create a new one at any time."),
                        ),
                ),
            )
            .child(frame(cx).children(rows))
            .when(only_here, |this| {
                this.child(
                    Notice::new(Tone::Info, "Only works on the hub's computer")
                        .text("Other devices need an HTTPS address. An administrator can add one."),
                )
            })
            .child(div().flex().justify_end().child(close))
            .into_any_element()
    }
}

impl Render for Decide {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.password.clone() {
            Some(made) => self.done(&made, cx),
            None => self.ask(cx),
        }
    }
}

fn frame(cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .rounded(style.metrics.card_radius)
        .border_1()
        .border_color(style.colors.divider)
        .bg(style.colors.card)
}

fn choice(icon: Icon, name: &str, about: &str, control: AnyElement, first: bool, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(14.))
        .py(px(12.))
        .when(!first, |this| this.border_t_1().border_color(style.colors.divider))
        .child(icon.size(px(16.)).text_color(style.colors.accent_text))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).child(name.to_owned()))
                .child(div().text_caption(&style).child(about.to_owned())),
        )
        .child(control)
}
