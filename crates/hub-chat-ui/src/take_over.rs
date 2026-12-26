//! A window in which the person uses a page of the assistant's browser with their own hands: to sign in to a website, or to
//! enter what only they may enter. The assistant gets nothing of the page until they are done.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, Pixels, SharedString, Window, div, px};
use hub_app::{Account, failure, online, passkeys};
use hub_client::protocol::ai::{
    Answer, Website,
    browser::{Hand, SignInState},
};
use hub_ui::{
    AROUND_DIALOG, ActiveStyle, Asked, AssistantIcon, Button, Field, Icon, Kind, Notice, StyledText, Tone,
    close_dialog, dialog_buttons, dialog_room, expect_height, high, open_dialog, open_one_beside,
};
use uuid::Uuid;

use crate::own_hands::{OwnHands, Trouble};

/// Wide enough for the pages that websites show on a computer.
const WIDTH: f32 = 1040.;
/// How high the page is where there is room for it, and what stands above it: what happens here, and its address.
const HEIGHT: Pixels = px(660.);
const ABOVE: Pixels = px(96.);
const SMALLEST: Pixels = px(240.);

/// Whose page it is.
enum Whose {
    /// They sign in, and the assistant can use the website as them from then on. None until the hub has opened it.
    Website(Option<Website>),
    /// The one that the assistant has open in a chat.
    Chat,
}

struct TakeOver {
    whose: Whose,
    /// The call of the assistant that waits for it.
    call: Option<Uuid>,
    /// They only want to see a website that they are signed in to.
    looks: bool,
    page: Option<Entity<OwnHands>>,
    is_busy: bool,
    trouble: Option<SharedString>,
    /// The page that it is about.
    trouble_at: SharedString,
    /// They want to know what to do when a website doesn't let them in.
    wants_help: bool,
}

/// What to do when a website doesn't let them in. Some stop every browser that runs on a server, and nobody should try to
/// hide from them that this is one.
const HELP: &str = "Some websites, such as Google, may not accept your hub's browser. Try another way to sign in on the \
                    page, such as a password, a code or a passkey. If an email contains a link, copy it and select Open \
                    copied link above the page. You can add Google, Microsoft and other accounts in Settings > \
                    Connections instead.";

/// Opens a page to sign in on, for a call that waits for that if there is one.
pub fn sign_in(address: &str, call: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let title = match hub_sites::site(address) {
        Some(site) => format!("Sign in to {}", hub_sites::readable(&site)),
        None => "Sign in to a website".into(),
    };
    open_website(title, address.to_owned(), Why::SignIn(call), window, cx);
}

/// Asks for the address first, for a call that must not say it itself.
pub fn ask_where(call: Uuid, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| Where::new(call, window, cx));
        let focus = view.read(cx).address.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog("Sign in to a website", px(440.), make, window, cx);
}

/// Asks which website they mean.
struct Where {
    call: Uuid,
    address: Entity<InputState>,
}

impl Where {
    fn new(call: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("example.com"));
        cx.subscribe_in(&address, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.go(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { call, address }
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        if !address.is_empty() {
            sign_in(&address, Some(self.call), window, cx);
            close_dialog(window, cx);
        }
    }
}

impl Render for Where {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.address.read(cx).value().trim().is_empty();
        let go = Button::new("go", "Sign in")
            .primary()
            .needs(is_empty.then_some("Enter the address of a website"))
            .on_click(cx.listener(|this, _, window, cx| this.go(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(Field::new(&self.address, "Website address"))
            .child(dialog_buttons(go, cancel, None, cx))
    }
}

/// Opens a website that they are signed in to already.
pub fn open(website: &Website, window: &mut Window, cx: &mut App) {
    open_website(website.site.clone(), website.address.clone(), Why::Look, window, cx);
}

/// What a website is opened for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// For the call that waits for it, if there is one.
    SignIn(Option<Uuid>),
    Look,
}

fn open_website(title: String, address: String, why: Why, window: &mut Window, cx: &mut App) {
    let key = format!("website {address}");
    expect_height(title.clone(), HEIGHT + ABOVE + AROUND_DIALOG, cx);
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| TakeOver::begin(address, why, window, cx));
    open_one_beside(key, title, px(WIDTH), make, window, cx);
}

/// Shows the page that the assistant has open in a chat.
pub fn take_over(conversation: Uuid, call: Uuid, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut this = TakeOver::new(Whose::Chat, Some(call));
            this.show(conversation, window, cx);
            this
        })
    };
    let title = "Continue on the page";
    expect_height(title, HEIGHT + ABOVE + AROUND_DIALOG, cx);
    open_one_beside(format!("page of {conversation}"), title, px(WIDTH), make, window, cx);
}

impl TakeOver {
    fn new(whose: Whose, call: Option<Uuid>) -> Self {
        Self {
            whose,
            call,
            looks: false,
            page: None,
            is_busy: false,
            trouble: None,
            trouble_at: "".into(),
            wants_help: false,
        }
    }

    fn begin(address: String, why: Why, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ai = Account::session(cx).ai();
        let opened = online(cx, async move {
            match why {
                Why::SignIn(call) => ai.begin_sign_in(&address, call, passkeys::are_possible()).await,
                Why::Look => ai.open_website(&address, passkeys::are_possible()).await,
            }
        });
        let ai = Account::session(cx).ai();
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let id = opened.as_ref().ok().map(|website| website.id);
            let shown = this.update_in(cx, |this, window, cx| {
                match opened {
                    Ok(website) => {
                        this.show(website.id, window, cx);
                        this.whose = Whose::Website(Some(website));
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
            // They have closed the window before the page was there.
            if shown.is_err()
                && let Some(id) = id
            {
                cx.update(|_, cx| online(cx, async move { ai.cancel_sign_in(id).await }).detach()).ok();
            }
        })
        .detach();
        cx.on_release(|this, cx| this.leave(cx)).detach();
        Self { looks: why == Why::Look, ..Self::new(Whose::Website(None), None) }
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.new(|cx| OwnHands::new(id, window, cx));
        cx.observe(&page, |this, page, cx| {
            // What went wrong on one page doesn't matter on the next.
            let address = page.read(cx).page(cx).address();
            if this.trouble_at != address {
                (this.trouble, this.trouble_at) = (None, address);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&page, window, |this, page, trouble: &Trouble, window, cx| {
            if this.is_busy {
                return;
            }
            if matches!(trouble, Trouble::Gone) && page.read(cx).page(cx).sign_in() == SignInState::Done {
                // The hub has put it away, and whatever waited for it goes on.
                this.whose = Whose::Website(None);
                close_dialog(window, cx);
                return;
            }
            this.trouble = Some(match trouble {
                Trouble::Gone => "The page was closed. Close this window and open it again.".into(),
                Trouble::Lost(error) => failure(error, cx),
            });
            cx.notify();
        })
        .detach();
        self.page = Some(page);
    }

    /// A website that sends a link by email signs in whoever opens it, so it has to be opened in this browser.
    fn open_copied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.page else { return };
        match copied_link(cx) {
            Some(address) => {
                self.trouble = None;
                page.read(cx).does(Hand::Open { address });
                window.focus(&page.focus_handle(cx), cx);
            }
            None => self.trouble = Some("There is no link on the clipboard. Copy the link and try again.".into()),
        }
        cx.notify();
    }

    /// The window was closed. Without “Done”, everything stays as it was.
    fn leave(&mut self, cx: &mut App) {
        if let Whose::Website(Some(website)) = &self.whose
            && self.sign_in(cx) != SignInState::Done
        {
            let (ai, id) = (Account::session(cx).ai(), website.id);
            online(cx, async move { ai.cancel_sign_in(id).await }).detach();
        }
    }

    fn sign_in(&self, cx: &App) -> SignInState {
        self.page.as_ref().map(|page| page.read(cx).page(cx).sign_in()).unwrap_or_default()
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let website = match &self.whose {
            Whose::Website(Some(website)) => Some(website.id),
            Whose::Website(None) => return,
            Whose::Chat => None,
        };
        (self.is_busy, self.trouble) = (true, None);
        let (ai, call) = (Account::session(cx).ai(), self.call);
        let answer = online(cx, async move {
            match (website, call) {
                // The hub answers whatever waits for it.
                (Some(website), _) => ai.end_sign_in(website).await.map(drop),
                (None, Some(call)) => ai.answer(call, &Answer::AllowOnce).await,
                (None, None) => Ok(()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match answer {
                    Ok(()) => {
                        // There is nothing left to cancel.
                        this.whose = Whose::Website(None);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

/// The address that somebody has copied, such as the link that a website has sent them to sign in with.
fn copied_link(cx: &App) -> Option<String> {
    let text = cx.read_from_clipboard()?.text()?;
    let link = text.trim();
    let is_link = link.starts_with("https://") || link.starts_with("http://");
    (is_link && !link.contains(char::is_whitespace)).then(|| link.to_owned())
}

/// Where they are, as in every browser, because they are about to enter a password there. `more` stands at its end.
fn address_bar(page: &Entity<OwnHands>, more: Option<Button>, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let address = page.read(cx).page(cx).address();
    let (scheme, rest) = address.split_once("://").unwrap_or(("", &address));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (icon, tint) = if scheme == "https" { (Icon::Lock, c.text_secondary) } else { (Icon::Globe, c.waiting_text) };
    let button = |id, icon, name, hand: Hand| {
        let page = page.clone();
        Button::icon_only(id, icon, name).small().on_click(move |_, window, cx| {
            page.read(cx).does(hand.clone());
            window.focus(&page.focus_handle(cx), cx);
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .h(high(40.))
        .px(px(6.))
        .border_b_1()
        .border_color(c.divider)
        .bg(c.card)
        .child(button("back", Icon::Back, "Back", Hand::Back))
        .child(button("reload", Icon::Refresh, "Reload", Hand::Reload))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .pl(px(6.))
                .text_body(&style)
                .child(icon.size(px(13.)).text_color(tint))
                .child(div().flex_none().text_color(c.text).child(SharedString::from(host.to_owned())))
                .child(
                    div().min_w_0().truncate().text_color(c.text_tertiary).child(SharedString::from(path.to_owned())),
                ),
        )
        .children(more)
}

impl Render for TakeOver {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let sign_in = self.sign_in(cx);
        let is_there = self.page.as_ref().is_some_and(|page| page.read(cx).page(cx).is_there());
        let is_open = is_there || matches!(self.whose, Whose::Chat);
        let title = if is_open { "Couldn't continue" } else { "Couldn't open the website" };
        let about = match (&self.whose, sign_in) {
            (Whose::Chat, _) => "Your assistant can't see this page or what you type until you're done.",
            (_, SignInState::Goes) => {
                "Your hub is repeating the steps from last time. You can take over at any point. No AI sees this page."
            }
            (_, SignInState::Theirs) => {
                "Your turn. Continue on the page, for example with your password or a code. Neither is saved, and your \
                 assistant can't see this page."
            }
            (_, SignInState::Waits) => {
                "The website is waiting for you. Approve the request in your app, scan the code or open the link that you \
                 got. If this window stays open when you're signed in, select Done."
            }
            (_, SignInState::Done) => "You're signed in. Your assistant can use this website as you now.",
            // Whether the hub knows the way in only turns out there.
            (Whose::Website(_), _) if !is_there => "Opening the website. Your assistant can't see this page.",
            (Whose::Website(_), _) if self.looks => {
                "Your assistant can use this website as you. It can't see what you do in this window. You can sign out in \
                 Settings > Connections."
            }
            (Whose::Website(_), _) => {
                "Sign in as you always do, and select Done. Your hub remembers the steps for next time, but not your \
                 password or codes. Your assistant can't see this page. When you're done, it can use this website as you."
            }
        };
        let icon = match sign_in {
            SignInState::ByHand => Icon::Lock,
            SignInState::Goes => Icon::Repeat,
            SignInState::Theirs => Icon::Edit,
            SignInState::Waits => Icon::Clock,
            SignInState::Done => Icon::Success,
        };
        // “Done” can always be seen, also on a small screen.
        let height = (dialog_room(window, cx).height - ABOVE).clamp(SMALLEST, HEIGHT);
        let is_used = self.page.as_ref().is_some_and(|page| page.focus_handle(cx).is_focused(window));
        let waits = || {
            let light = AssistantIcon::new("opens", px(22.)).working(self.trouble.is_none());
            div().absolute().inset_0().flex().items_center().justify_center().child(light)
        };
        // On the page, so that the buttons stay where they are.
        let on_page = |id: &'static str, notice: Notice, shuts: fn(&mut Self), cx: &Context<Self>| {
            let shut =
                Button::icon_only(id, Icon::Close, "Close").small().on_click(cx.listener(move |this, _, _, cx| {
                    shuts(this);
                    cx.notify();
                }));
            div()
                .relative()
                .occlude()
                .rounded(style.metrics.card_radius)
                .bg(c.flyout)
                .border_1()
                .border_color(c.flyout_border)
                .shadow_lg()
                .child(notice)
                .child(div().absolute().top(px(6.)).right(px(6.)).child(shut))
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, title).text(words));
        let trouble = trouble.map(|notice| on_page("shut-trouble", notice, |this| this.trouble = None, cx));
        let help = self.wants_help.then(|| Notice::new(Tone::Info, "If you can't sign in").text(HELP));
        let help = help.map(|notice| on_page("shut-help", notice, |this| this.wants_help = false, cx));
        let notices = div()
            .absolute()
            .bottom(px(12.))
            .left(px(12.))
            .right(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(trouble)
            .children(help);
        let signs_in = matches!(self.whose, Whose::Website(_)) && !self.looks;
        let link = Button::icon_only("copied-link", Icon::Link, "Open copied link").small();
        let link = signs_in.then(|| link.on_click(cx.listener(|this, _, window, cx| this.open_copied(window, cx))));
        let page = div()
            .flex()
            .flex_col()
            .w_full()
            .overflow_hidden()
            .rounded(style.metrics.card_radius)
            .border_1()
            .border_color(if is_used { c.accent } else { c.edge })
            .children(self.page.as_ref().map(|page| address_bar(page, link, cx)))
            .child(
                div()
                    .relative()
                    .h(height)
                    .w_full()
                    .bg(c.subtle_hover)
                    .children(self.page.clone())
                    .when(!is_there, |this| this.child(waits()))
                    .child(notices),
            );
        let done = Button::new("done", "Done")
            .kind(Kind::Primary)
            .disabled(!is_there || self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.done(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let help = Button::new("help", "Can't sign in?").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
            this.wants_help = !this.wants_help;
            cx.notify();
        }));
        let help = signs_in.then(|| help.into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(icon.size(px(16.)).mt(px(2.)).text_color(c.accent_text))
                    .child(div().flex_1().min_w_0().text_note(&style).text_color(c.text_secondary).child(about)),
            )
            .child(page)
            .child(dialog_buttons(done, cancel, help, cx))
    }
}
