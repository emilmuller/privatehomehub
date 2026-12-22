use std::time::Duration;

use gpui_kit::component::input::InputContentType;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, Context, Div, SharedString, Window, div, ease_out_quint, px, relative, white,
};
use hub_client::{Hub, protocol::LinkPurpose};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Kind, Notice, StyledText, TitleBar, Tone, link as text_link, logo, progress_ring,
};

use super::{Ask, Step, Strength, Welcome};
use crate::{NAME, hub_details::hub_details};

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.step, Step::Looking) {
            return self.looking(cx).into_any_element();
        }
        let style = cx.style();
        let title_bar =
            div().absolute().top_0().left_0().right_0().child(
                TitleBar::new().over_picture().child(logo(px(16.))).child(div().text_color(white()).child(NAME)),
            );
        div()
            .relative()
            .flex()
            .size_full()
            .child(div().flex_none().w(relative(0.46)).h_full().child(self.house.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .px(px(40.))
                    .pt(style.metrics.title_bar_height)
                    .pb(px(24.))
                    .child(
                        div()
                            .id("form")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .items_center()
                            // Room for the focus ring, which is drawn outside the controls.
                            .p(px(4.))
                            .child(div().flex_1())
                            .child(self.page(cx).w_full().max_w(px(360.)).with_animation(
                                self.page_name(),
                                Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()),
                                |page, t| page.opacity(t).mt(px(14. * (1. - t))),
                            ))
                            .child(div().flex_1()),
                    )
                    .children(self.hub().map(|hub| self.hub_chip(hub, cx))),
            )
            .child(title_bar)
            .into_any_element()
    }
}

impl Welcome {
    /// Nothing for a moment, because most of the time that is all it takes.
    fn looking(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_col().size_full().child(TitleBar::new().child(logo(px(16.))).child(NAME)).child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(progress_ring("looking", px(32.), cx))
                .with_animation("patience", Animation::new(Duration::from_millis(1200)), |ring, t| {
                    ring.opacity(((t - 0.6) / 0.4).max(0.))
                }),
        )
    }

    /// Changes with every new page, so that each one moves into view.
    fn page_name(&self) -> &'static str {
        match self.step {
            Step::Looking => "looking",
            Step::Unreachable(_) => "unreachable",
            Step::Find => "find",
            Step::SetUp { .. } => "set-up",
            Step::Account { .. } => "account",
            Step::SignIn { .. } => "sign-in",
            Step::Arrived { .. } => "arrived",
        }
    }

    fn page(&self, cx: &mut Context<Self>) -> Div {
        match &self.step {
            Step::Looking => div(),
            Step::Unreachable(_) => self.unreachable(cx),
            Step::Find => self.find(cx),
            Step::SetUp { .. } => self.set_up(cx),
            Step::Account { hub, details, .. } => {
                let (title, text) = match details.purpose {
                    LinkPurpose::Claim => {
                        ("Choose how you sign in".to_owned(), "You use this on every device you add later.".to_owned())
                    }
                    LinkPurpose::Join => {
                        let home = &details.hub_name;
                        let title = match details.person_name.as_deref().and_then(|name| name.split_whitespace().next())
                        {
                            Some(name) => format!("Welcome, {name}"),
                            None => "Welcome".to_owned(),
                        };
                        (title, format!("You are invited to {home}. Choose how you want to sign in."))
                    }
                    LinkPurpose::Recover => {
                        let who = details.username.as_deref().unwrap_or("your account");
                        ("Choose a new password".to_owned(), format!("For {who} at {}.", hub.info().name))
                    }
                };
                self.account(details.purpose, title, text, cx)
            }
            Step::SignIn { hub } => self.sign_in(hub.info().name.clone(), cx),
            Step::Arrived { name } => self.arrived(name.clone(), cx),
        }
    }

    fn unreachable(&self, cx: &mut Context<Self>) -> Div {
        let words = self.trouble.as_ref().map(|trouble| trouble.words.clone()).unwrap_or_default();
        column()
            .child(heading("Looking for your hub", words, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_body(&cx.style())
                    .child(progress_ring("trying", px(18.), cx))
                    .child("The app keeps trying and lets you in as soon as the hub answers."),
            )
            .child(
                div().pt(px(4.)).child(
                    Button::new("another", "Use another hub")
                        .on_click(cx.listener(|this, _, window, cx| this.use_another_hub(window, cx))),
                ),
            )
    }

    fn find(&self, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("Come on in", "Connect this device to the hub in your home.", cx))
            .children(self.notice())
            .child(
                self.field(Ask::Place, "Invitation link or address")
                    .icon(Icon::Link)
                    .hint("Got a link? Paste it here. On your home network, the address of the hub works too, such as 192.168.1.20."),
            )
            .child(self.go_on("Continue", cx))
    }

    fn set_up(&self, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("Welcome home", "Your new hub is ready. Two names, and it is yours.", cx))
            .children(self.notice())
            .child(
                self.field(Ask::HubName, "Name of your home").icon(Icon::Home).hint("Everybody you invite sees this."),
            )
            .child(self.field(Ask::Name, "Your name").icon(Icon::Person).content_type(InputContentType::Name))
            .child(self.go_on("Next", cx))
    }

    fn account(&self, purpose: LinkPurpose, title: String, text: String, cx: &mut Context<Self>) -> Div {
        let asks = self.asks();
        let action = if purpose == LinkPurpose::Recover { "Save and sign in" } else { "Create account" };
        column()
            .child(heading(title, text, cx))
            .children(self.notice())
            .when(asks.contains(&Ask::Name), |this| {
                this.child(self.field(Ask::Name, "Your name").icon(Icon::Person).content_type(InputContentType::Name))
            })
            .when(asks.contains(&Ask::Username), |this| {
                this.child(
                    self.field(Ask::Username, "Username").icon(Icon::Person).content_type(InputContentType::Username),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        self.field(Ask::Password, "Password")
                            .icon(Icon::Lock)
                            .password()
                            .content_type(InputContentType::NewPassword)
                            .when(self.strength.is_none(), |this| this.hint("At least 10 characters.")),
                    )
                    .children(self.strength.filter(|_| self.trouble.is_none()).map(|strength| meter(strength, cx))),
            )
            .child(self.go_on(action, cx))
            .child(
                div()
                    .text_caption(&cx.style())
                    .child("Your password never leaves this device, so nobody can look it up for you. Keep it safe."),
            )
    }

    fn sign_in(&self, home: String, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("Welcome back", format!("Sign in to {home}."), cx))
            .children(self.notice())
            .child(self.field(Ask::Username, "Username").icon(Icon::Person).content_type(InputContentType::Username))
            .child(
                self.field(Ask::Password, "Password")
                    .icon(Icon::Lock)
                    .password()
                    .content_type(InputContentType::Password),
            )
            .child(self.go_on("Sign in", cx))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(text_link(
                        "forgot",
                        "Forgot your password?",
                        cx,
                        cx.listener(|this, _, _, cx| {
                            this.shows_help = !this.shows_help;
                            cx.notify();
                        }),
                    ))
                    .child(text_link(
                        "another",
                        "I have an invitation",
                        cx,
                        cx.listener(|this, _, window, cx| {
                            this.use_another_hub(window, cx);
                        }),
                    )),
            )
            .when(self.shows_help, |this| {
                let command = "homehub-server recover USERNAME";
                this.child(
                    Notice::new(Tone::Info, "You need a new link")
                        .text("Whoever runs the hub can make one on the computer it runs on, with this command:")
                        .child(
                            div()
                                .pt(px(6.))
                                .text_caption(&cx.style())
                                .font_family(cx.style().mono_font.clone())
                                .child(command),
                        ),
                )
            })
    }

    fn arrived(&self, name: SharedString, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        column()
            .items_center()
            .child(Icon::Success.size(px(40.)).text_color(style.colors.success))
            .child(div().text_title(&style).text_center().child(format!("Welcome home, {name}")))
    }

    fn field(&self, ask: Ask, label: &'static str) -> Field {
        let error =
            self.trouble.as_ref().filter(|trouble| trouble.at == Some(ask)).map(|trouble| trouble.words.clone());
        Field::new(self.form.state(ask), label).error(error).disabled(self.busy)
    }

    /// Trouble that does not belong to a field.
    fn notice(&self) -> Option<impl IntoElement> {
        let trouble = self.trouble.as_ref().filter(|trouble| trouble.at.is_none())?;
        Some(Notice::new(Tone::Caution, trouble.words.clone()))
    }

    fn go_on(&self, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(4.)).child(
            Button::new("go-on", label)
                .primary()
                .large()
                .wide()
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
        )
    }

    /// Says which hub this is and that the line is safe. Opens up for whoever wants to know more.
    fn hub_chip(&self, hub: &Hub, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let name = if hub.info().claimed { hub.info().name.clone() } else { "New hub".to_owned() };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .max_w(px(440.))
            .rounded(style.metrics.card_radius)
            .border_1()
            .border_color(c.card_border)
            .bg(c.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .py(px(8.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .child(Icon::Shield.size(px(20.)).text_color(c.success))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(name))
                            .child(div().text_caption(&style).child("Encrypted connection")),
                    )
                    .child(
                        Button::icon_only(
                            "details",
                            if self.shows_details { Icon::ChevronDown } else { Icon::ChevronUp },
                            if self.shows_details { "Hide details" } else { "Show details" },
                        )
                        .kind(Kind::Subtle)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.shows_details = !this.shows_details;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.shows_details, |this| {
                this.child(div().border_t_1().border_color(c.divider).p(px(14.)).child(hub_details(hub, cx)))
            })
            .into_any_element()
    }
}

fn column() -> Div {
    div().flex().flex_col().gap(px(18.))
}

fn heading(title: impl Into<SharedString>, text: impl Into<SharedString>, cx: &Context<Welcome>) -> impl IntoElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .pb(px(6.))
        .child(div().text_title(&style).child(title.into()))
        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text.into()))
}

/// Four bars that fill up as the password gets better.
fn meter(strength: Strength, cx: &Context<Welcome>) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let color = match strength {
        Strength::Weak => c.critical,
        Strength::Fair => c.caution,
        Strength::Good | Strength::Strong => c.success,
    };
    let filled = strength as usize + 1;
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().gap(px(4.)).children(
            (0..4).map(|i| div().flex_1().h(px(3.)).rounded_full().bg(if i < filled { color } else { c.divider })),
        ))
        .child(div().text_caption(&style).child(strength.words()))
}
