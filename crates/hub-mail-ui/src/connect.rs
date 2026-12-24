//! Letting the hub into a mailbox, and what people can change about it later.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_accounts_ui::{PlaceField, Purpose, SignInForm, Went, service_head, service_tiles};
use hub_app::{Account, HomeAssistant, Loaded, failure, online};
use hub_client::{
    Error, Session, SignInFor,
    protocol::{
        accounts::{FinishSignIn, NewAccount, Service},
        mail::{FoundService, Mailbox, MailboxDetails, NewMailbox},
    },
};
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Icon, Kind, LongField, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    dialog_content, motion::Rise, open_dialog, switch,
};

/// The hub brings the mail of an account home.
struct ForMail;

impl Purpose for ForMail {
    type Opened = Mailbox;

    const WHAT: SignInFor = SignInFor::Mail;
    const NAME: &str = "Your email address";
    const WITH_PASSWORD: &str = "Only you can read this mail here. Your hub keeps the password in its safe.";
    const ON_PAGE: &str = "Only you can read this mail here.";
    const PLACES: &[PlaceField] = &[
        PlaceField {
            label: "Where mail arrives",
            example: "imap.example.com",
            hint: "Its help pages call this the IMAP server.",
        },
        PlaceField {
            label: "Where mail leaves",
            example: "smtp.example.com",
            hint: "Its help pages call this the SMTP server.",
        },
    ];

    async fn services(session: Session) -> Result<Vec<Service>, Error> {
        session.mail_services().await
    }

    async fn sign_in(
        session: Session,
        account: NewAccount,
        mut places: Vec<Option<String>>,
    ) -> Result<Mailbox, Error> {
        let sends = places.pop().flatten();
        session.add_mailbox(&NewMailbox { account, sends }).await
    }

    async fn finish(session: Session, finish: FinishSignIn) -> Result<Mailbox, Error> {
        session.finish_mail_sign_in(&finish).await
    }
}

enum Step {
    Begin,
    SignIn(Entity<SignInForm<ForMail>>),
    /// The hub is in. `is_new` says that this just happened.
    Details {
        mailbox: Box<Mailbox>,
        is_new: bool,
    },
}

pub struct Connect {
    step: Step,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    services: Loaded<Vec<Service>>,
    email: Entity<InputState>,
    name: Entity<InputState>,
    signature: Entity<TextareaState>,
    sorts: bool,
    /// Somebody wants to disconnect it, until they are sure.
    is_leaving: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Connect {
    pub fn ask(window: &mut Window, cx: &mut App) {
        Self::open("Add your mail", None, window, cx);
    }

    /// Goes to the service somebody clicked.
    pub fn ask_for(service: Service, window: &mut Window, cx: &mut App) {
        let begin = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.sign_in(service, "", false, window, cx);
        };
        Self::open("Add your mail", Some(Box::new(begin)), window, cx);
    }

    /// Shows a mailbox, or signs in again if the hub does not get into it any more.
    pub fn look_at(mailbox: Mailbox, signs_in: bool, window: &mut Window, cx: &mut App) {
        let begin = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| match signs_in {
            true => this.sign_in(mailbox.service, &mailbox.address, false, window, cx),
            false => this.show_details(mailbox, false, window, cx),
        };
        Self::open("Your mailbox", Some(Box::new(begin)), window, cx);
    }

    #[expect(clippy::type_complexity, reason = "It is used once")]
    fn open(
        title: &'static str,
        begin: Option<Box<dyn FnOnce(&mut Self, &mut Window, &mut Context<Self>)>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let make = |window: &mut Window, cx: &mut App| {
            let is_empty = begin.is_none();
            let this = cx.new(|cx| {
                let mut this = Self::new(window, cx);
                if let Some(begin) = begin {
                    begin(&mut this, window, cx);
                }
                this
            });
            let email = this.read(cx).email.focus_handle(cx);
            if is_empty { Asked::focused(this, email) } else { this.into() }
        };
        open_dialog(title, px(480.), make, window, cx);
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |example: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.go_on(window, cx),
                InputEvent::Change => {
                    this.trouble = None;
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            state
        };
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.services, ForMail::services(session));
        Self {
            step: Step::Begin,
            turn: 0,
            services: Loaded::Loading,
            email: field("you@example.com", window, cx),
            name: field("Your name", window, cx),
            signature: cx.new(|cx| TextareaState::new(window, cx).placeholder("Nothing, or a few words")),
            sorts: true,
            is_leaving: false,
            busy: false,
            trouble: None,
        }
    }

    fn show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.turn += 1;
        self.busy = false;
        self.trouble = None;
        self.is_leaving = false;
        self.step = step;
        cx.notify();
    }

    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.trouble = None;
        let (call, turn) = (online(cx, call), self.turn);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                // Somebody who went back does not want the answer any more.
                if this.turn != turn {
                    return;
                }
                this.busy = false;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// What Enter and the main button do.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match &self.step {
            Step::Begin => self.find(window, cx),
            // It has buttons of its own.
            Step::SignIn(_) => {}
            Step::Details { .. } => self.save(window, cx),
        }
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.email.read(cx).value().trim().to_owned();
        if !email.contains('@') {
            self.trouble = Some("Type your email address first.".into());
            cx.notify();
            return;
        }
        let call = {
            let (session, email) = (Account::session(cx), email.clone());
            async move { session.find_mail_service(&email).await }
        };
        let done = move |this: &mut Self, found: FoundService, window: &mut Window, cx: &mut Context<Self>| {
            this.sign_in(found.service, &email, found.needs_servers, window, cx);
        };
        self.run(call, done, window, cx);
    }

    fn sign_in(
        &mut self,
        service: Service,
        email: &str,
        needs_places: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = cx.new(|cx| SignInForm::new(service, email, needs_places, window, cx));
        cx.subscribe_in(&form, window, |this, _, went: &Went<ForMail>, window, cx| match went {
            Went::Opened(mailbox) => this.show_details(mailbox.clone(), true, window, cx),
            Went::Known(services) => this.services = Loaded::Ready(services.clone()),
            Went::Back => {
                this.show(Step::Begin, cx);
                this.email.focus_handle(cx).focus(window, cx);
            }
        })
        .detach();
        self.show(Step::SignIn(form), cx);
    }

    fn show_details(&mut self, mailbox: Mailbox, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let details = mailbox.details.clone();
        self.name.update(cx, |state, cx| state.set_value(details.name, window, cx));
        self.signature.update(cx, |state, cx| state.set_value(details.signature, window, cx));
        self.sorts = details.sorts;
        self.show(Step::Details { mailbox: Box::new(mailbox), is_new }, cx);
        self.name.focus_handle(cx).focus(window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Details { mailbox, .. } = &self.step else { return };
        let details = MailboxDetails {
            name: self.name.read(cx).value().trim().to_owned(),
            signature: self.signature.read(cx).value().trim().to_owned(),
            sorts: self.sorts,
        };
        if details == mailbox.details {
            return close_dialog(window, cx);
        }
        let (session, id) = (Account::session(cx), mailbox.id);
        let call = async move { session.change_mailbox(id, &details).await };
        self.run(call, |_, _, window, cx| close_dialog(window, cx), window, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Details { mailbox, .. } = &self.step else { return };
        let (session, id) = (Account::session(cx), mailbox.id);
        let call = async move { session.remove_mailbox(id).await };
        self.run(call, |_, (), window, cx| close_dialog(window, cx), window, cx);
    }

    // Drawing

    fn begin(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let services = self.services.ready().cloned().unwrap_or_default();
        let pick = cx.listener(|this, service: &Service, window, cx| {
            let email = this.email.read(cx).value().trim().to_owned();
            this.sign_in(service.clone(), &email, service.id == hub_accounts_ui::OTHER, window, cx);
        });
        let field = Field::new(&self.email, "Your email address")
            .icon(Icon::Named("mail"))
            .hint("The hub finds out where your mail is. It stays there, too.");
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(field)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_caption(&style).child("Or choose where your mail is"))
                    .child(service_tiles(&services, pick, cx)),
            )
            .into_any_element()
    }

    fn details(&self, mailbox: &Mailbox, is_new: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let caption = match is_new {
            true => "Your mail is on its way. The newest comes first.".to_owned(),
            false => mailbox.service.name.clone(),
        };
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.sorts = *on;
            cx.notify();
        });
        let assistant = HomeAssistant::begins(cx);
        let sorts =
            switch("sorts", "Sort what comes in", self.sorts, cx, move |on, window, cx| change(&on, window, cx));
        let about = format!(
            "{assistant} reads new mail for you: it puts newsletters aside, says in a line what a mail is about, and \
             finds what needs an answer. Nobody else at home sees any of it."
        );
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(&mailbox.service, mailbox.address.clone(), caption, cx))
            .child(Field::new(&self.name, "Your name").hint("Whoever gets mail from you sees it."))
            .child(LongField::new(&self.signature, "Below every mail"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(14.))
                    .rounded(style.metrics.card_radius)
                    .bg(style.colors.subtle_hover)
                    .child(sorts)
                    .child(div().text_caption(&style).child(about)),
            )
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let main = |label: &'static str, cx: &mut Context<Self>| {
            Button::new("go-on", label)
                .primary()
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)))
        };
        let cancel = || Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        match &self.step {
            Step::Begin => dialog_buttons(main("Continue", cx), cancel(), None, cx).into_any_element(),
            Step::SignIn(_) => div().into_any_element(),
            Step::Details { .. } if self.is_leaving => {
                let yes = Button::new("leave", "Disconnect")
                    .kind(Kind::Danger)
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)));
                let no = Button::new("stay", "Keep it").on_click(cx.listener(|this, _, _, cx| {
                    this.is_leaving = false;
                    cx.notify();
                }));
                dialog_buttons(yes, no, None, cx).into_any_element()
            }
            Step::Details { is_new: true, .. } => {
                div().flex().justify_end().child(main("Done", cx)).into_any_element()
            }
            Step::Details { .. } => {
                let leave = Button::new("disconnect", "Disconnect").on_click(cx.listener(|this, _, _, cx| {
                    this.is_leaving = true;
                    cx.notify();
                }));
                dialog_buttons(main("Save", cx), cancel(), Some(leave.into_any_element()), cx).into_any_element()
            }
        }
    }
}

impl Render for Connect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.step {
            Step::Begin => self.begin(cx),
            Step::SignIn(form) => return div().child(form.clone()),
            Step::Details { mailbox, is_new } => self.details(mailbox, *is_new, cx),
        };
        let content = div().child(content).rise(("step", self.turn), 0);
        let leaving = self
            .is_leaving
            .then(|| Notice::new(Tone::Caution, "Its mail disappears here. Nothing changes in the mailbox itself."));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(leaving)
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}
