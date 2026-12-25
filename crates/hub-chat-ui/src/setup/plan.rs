//! Using a subscription that somebody has with a provider: they sign in there, and then choose one of its models.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, px};
use hub_accounts_ui::{PlaceField, Purpose, SignInForm, Went, service_tile};
use hub_client::{
    Error, Session, SignInFor,
    protocol::{
        accounts::{FinishSignIn, NewAccount, Service},
        ai::AiProvider,
    },
};
use hub_ui::{Button, close_dialog, open_dialog, row};

use super::{Setup, adding::AddingDialog};

/// The hub asks its models for this person.
struct ForModels;

impl Purpose for ForModels {
    type Opened = AiProvider;

    const WHAT: SignInFor = SignInFor::Models;
    const NAME: &str = "Email address";
    const WITH_PASSWORD: &str = Self::ON_PAGE;
    const ON_PAGE: &str = "Only your requests use this plan.";
    const PLACES: &[PlaceField] = &[];

    async fn services(session: Session) -> Result<Vec<Service>, Error> {
        session.ai().own_services().await
    }

    async fn sign_in(_: Session, _: NewAccount, _: Vec<Option<String>>) -> Result<AiProvider, Error> {
        // None of them takes a password.
        Err(Error::Protocol)
    }

    async fn finish(session: Session, finish: FinishSignIn) -> Result<AiProvider, Error> {
        session.ai().finish_sign_in(&finish).await
    }
}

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
            self.sign_in(service.clone(), Some(account.username.clone()), window, cx);
        }
    }

    /// Where somebody signed in for this provider.
    pub(super) fn service_of(&self, provider: &AiProvider) -> Option<&Service> {
        let id = &provider.account.as_ref()?.service;
        self.plans.ready()?.iter().find(|service| service.id == *id)
    }

    /// `known` is who they are there if this only renews what is connected already.
    fn sign_in(&mut self, service: Service, known: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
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
    SignIn(Entity<SignInForm<ForModels>>),
    /// Which of its models, and what for.
    Model(Entity<AddingDialog>),
}

struct PlanDialog(Step);

impl PlanDialog {
    fn new(
        setup: Entity<Setup>,
        service: Service,
        known: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form = cx.new(|cx| SignInForm::new(service, known.as_deref().unwrap_or_default(), false, window, cx));
        let is_new = known.is_none();
        cx.subscribe_in(&form, window, move |this, _, went: &Went<ForModels>, window, cx| match went {
            Went::Opened(provider) => {
                setup.update(cx, |setup, cx| setup.signed_in(provider.clone(), is_new, window, cx));
                if !is_new {
                    return close_dialog(window, cx);
                }
                let setup = setup.clone();
                this.0 = Step::Model(cx.new(|cx| AddingDialog::new(setup, window, cx)));
                cx.notify();
            }
            Went::Known(_) => {}
            Went::Back => close_dialog(window, cx),
        })
        .detach();
        Self(Step::SignIn(form))
    }
}

impl Render for PlanDialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.0 {
            Step::SignIn(form) => form.clone().into_any_element(),
            Step::Model(choose) => choose.clone().into_any_element(),
        }
    }
}
