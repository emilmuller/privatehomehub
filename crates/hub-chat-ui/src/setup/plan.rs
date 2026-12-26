//! Using a subscription that somebody has with a provider: they sign in there, and then choose one of its models.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, px};
use hub_accounts_ui::{Asks, SignInForm, Signed, service_tile};
use hub_app::{Account, failure, online};
use hub_client::protocol::{
    accounts::{Part, Service},
    ai::{AiAccount, AiProvider},
};
use hub_ui::{Button, close_dialog, open_dialog, row};
use uuid::Uuid;

use super::{Setup, adding::AddingDialog};

impl Setup {
    /// A row for each service where somebody can sign in.
    pub(super) fn plans(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let services = self.plans.ready().map(Vec::as_slice).unwrap_or_default();
        let rows = services.iter().enumerate().map(|(index, service)| {
            let chosen = service.clone();
            let connect = Button::new(("plan", index), "Connect")
                .on_click(cx.listener(move |this, _, window, cx| this.sign_in(chosen.clone(), None, window, cx)));
            let about = format!("Use the {} plan you already have.", service.name);
            let tile = service_tile(service, px(20.), cx);
            row(tile, service.name.clone(), about, vec![connect.into_any_element()], index == 0, cx).into_any_element()
        });
        rows.collect()
    }

    /// Signs in to one that is connected already, because the hub can't get in any more.
    pub(super) fn sign_in_again(&mut self, provider: &AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(account), Some(service)) = (&provider.account, self.service_of(provider)) {
            self.sign_in(service.clone(), Some(account.clone()), window, cx);
        }
    }

    /// Where somebody signed in for this provider.
    pub(super) fn service_of(&self, provider: &AiProvider) -> Option<&Service> {
        let id = &provider.account.as_ref()?.service;
        self.plans.ready()?.iter().find(|service| service.id == *id)
    }

    /// `known` is the account to sign in to again, if it is connected already.
    fn sign_in(&mut self, service: Service, known: Option<AiAccount>, window: &mut Window, cx: &mut Context<Self>) {
        let setup = cx.entity();
        let title: SharedString = match known {
            Some(_) => format!("Sign in to {}", service.name).into(),
            None => format!("Connect {}", service.name).into(),
        };
        let make =
            move |window: &mut Window, cx: &mut App| cx.new(|cx| PlanDialog::new(setup, service, known, window, cx));
        // This is still busy with the click.
        window.defer(cx, move |window, cx| open_dialog(title, px(480.), make, window, cx));
    }
}

enum Step {
    SignIn(Entity<SignInForm>),
    /// Which of its models, and what for.
    Model(Entity<AddingDialog>),
}

struct PlanDialog {
    setup: Entity<Setup>,
    step: Step,
    /// Whether somebody still has to choose a model.
    is_new: bool,
}

impl PlanDialog {
    fn new(
        setup: Entity<Setup>,
        service: Service,
        known: Option<AiAccount>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_new = known.is_none();
        let asks = Asks {
            service,
            username: known.as_ref().map(|account| account.username.clone()).unwrap_or_default(),
            parts: vec![Part::Models],
            choices: vec![],
            needs_places: vec![],
            account: known.map(|account| account.id),
            trouble: None,
            goes_back: false,
            takes_link: false,
        };
        let form = cx.new(|cx| SignInForm::new(asks, window, cx));
        cx.subscribe_in(&form, window, |this, _, signed: &Signed, window, cx| match signed {
            Signed::In(opened) => this.go_on(opened.account.id, window, cx),
            Signed::Link | Signed::Back => close_dialog(window, cx),
        })
        .detach();
        Self { setup, step: Step::SignIn(form), is_new }
    }

    /// The hub has made a provider of the account.
    fn go_on(&mut self, account: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let settings = online(cx, async move { ai.own_settings().await });
        cx.spawn_in(window, async move |this, cx| {
            let settings = settings.await;
            this.update_in(cx, |this, window, cx| {
                let found = settings.map(|settings| {
                    let mut all = settings.providers.into_iter();
                    all.find(|provider| provider.account.as_ref().is_some_and(|known| known.id == account))
                });
                match found {
                    Ok(Some(provider)) => {
                        this.setup.update(cx, |setup, cx| setup.signed_in(provider, this.is_new, window, cx));
                        if this.is_new {
                            let setup = this.setup.clone();
                            this.step = Step::Model(cx.new(|cx| AddingDialog::new(setup, window, cx)));
                            return cx.notify();
                        }
                    }
                    // It has just been disconnected somewhere else.
                    Ok(None) => {}
                    Err(error) => {
                        let problem = failure(&error, cx);
                        this.setup.update(cx, |setup, cx| {
                            setup.problem = Some(problem);
                            cx.notify();
                        });
                    }
                }
                close_dialog(window, cx);
            })
        })
        .detach();
    }
}

impl Render for PlanDialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.step {
            Step::SignIn(form) => form.clone().into_any_element(),
            Step::Model(choose) => choose.clone().into_any_element(),
        }
    }
}
