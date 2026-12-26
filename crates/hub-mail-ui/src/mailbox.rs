//! What people can choose about a mailbox: how others see them, whether the assistant gets to see it, and how much it does
//! there by itself.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Task, Window, div, px};
use hub_accounts_ui::{Enter, Look, PartSettings, add_account, add_account_at, look_at};
use hub_app::{Account, HomeAssistant, Loaded, online};
use hub_chat_ui::levels::{Levels, choice};
use hub_client::{
    Error,
    protocol::{
        accounts::{ConnectedAccount, Part, Service},
        ai::Autonomy,
        mail::{Mailbox, MailboxDetails},
    },
};
use hub_ui::{Field, FormGroup, LongField, form_words, smooth, switch};
use hub_views::{
    autonomy::{Level, about_mail},
    mail,
};
use uuid::Uuid;

use crate::access::{ACCESS, AUTONOMY, about_access};

/// Lets the hub into another mailbox.
pub fn add_mailbox(window: &mut Window, cx: &mut App) {
    add_account(Some(Part::Mail), window, cx);
}

/// The same at the service somebody clicked.
pub fn add_mailbox_at(service: Service, window: &mut Window, cx: &mut App) {
    add_account_at(service, Some(Part::Mail), window, cx);
}

/// Shows the settings of a mailbox, or signs in again if the hub does not get into it any more.
pub fn look_at_mailbox(mailbox: Uuid, window: &mut Window, cx: &mut App) {
    look_at(mailbox, Look::Part(Part::Mail), window, cx);
}

pub struct MailboxSettings {
    mailbox: Loaded<Mailbox>,
    /// Whether the hub has just begun with it. The first questions are only the ones that matter right away.
    is_new: bool,
    name: Entity<InputState>,
    signature: Entity<TextareaState>,
    /// Whether the assistant gets to see it.
    assistant: bool,
    loads_pictures: bool,
    syncs_drafts: bool,
    follows_up: bool,
    levels: Entity<Levels>,
    /// How much the assistant does there by itself, if somebody has just chosen that here.
    chosen: Option<Option<Autonomy>>,
}

impl EventEmitter<Enter> for MailboxSettings {}

impl MailboxSettings {
    pub fn new(account: &ConnectedAccount, is_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
        cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                cx.emit(Enter);
            }
        })
        .detach();
        let (session, id) = (Account::session(cx), account.id);
        let call = online(cx, async move { session.mailbox(id).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(mailbox) => this.fill_in(mailbox, window, cx),
                    Err(error) => this.mailbox = Loaded::Failed(hub_app::failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        let levels = Levels::of(cx);
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        Self {
            mailbox: Loaded::Loading,
            is_new,
            name,
            signature: cx.new(|cx| TextareaState::new(window, cx).placeholder("Optional")),
            assistant: true,
            loads_pictures: true,
            syncs_drafts: true,
            follows_up: true,
            levels,
            chosen: None,
        }
    }

    fn fill_in(&mut self, mailbox: Mailbox, window: &mut Window, cx: &mut Context<Self>) {
        let details = mailbox.details.clone();
        self.name.update(cx, |state, cx| state.set_value(details.name, window, cx));
        self.signature.update(cx, |state, cx| state.set_value(details.signature, window, cx));
        self.assistant = details.assistant;
        self.loads_pictures = details.loads_pictures;
        self.syncs_drafts = details.syncs_drafts;
        self.follows_up = details.follows_up;
        self.mailbox = Loaded::Ready(mailbox);
    }
}

impl PartSettings for MailboxSettings {
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Error>> {
        let Some(mailbox) = self.mailbox.ready() else { return Task::ready(Ok(())) };
        let details = MailboxDetails {
            name: self.name.read(cx).value().trim().to_owned(),
            signature: self.signature.read(cx).value().trim().to_owned(),
            assistant: self.assistant,
            loads_pictures: self.loads_pictures,
            syncs_drafts: self.syncs_drafts,
            follows_up: self.follows_up,
        };
        let is_new = details != mailbox.details;
        let (session, id) = (Account::session(cx), mailbox.id);
        let chosen = self.chosen.map(|level| (mailbox.topic(), level));
        online(cx, async move {
            if is_new {
                session.change_mailbox(id, &details).await?;
            }
            if let Some((topic, level)) = chosen {
                session.ai().choose_level(topic, level).await?;
            }
            Ok(())
        })
    }
}

impl MailboxSettings {
    /// One of the switches, with what comes of it.
    fn switch(
        &self,
        name: &'static str,
        words: String,
        on: bool,
        turn: fn(&mut Self, bool),
        cx: &Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let switch = switch(name, name, on, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                turn(this, on);
                cx.notify();
            });
        });
        div().w_full().child(switch).child(form_words(words, cx)).into_any_element()
    }

    /// How much the assistant does by itself, as somebody has chosen it here or before.
    fn level(&self, mailbox: &Mailbox, cx: &Context<Self>) -> Option<Level> {
        let level = self.levels.read(cx).at(&mailbox.topic())?;
        Some(Level { own: self.chosen.unwrap_or(level.own), ..level })
    }
}

impl Render for MailboxSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mailbox = match &self.mailbox {
            Loaded::Ready(mailbox) => mailbox.clone(),
            waiting => return waiting.show(cx, |_| div().into_any_element()),
        };
        let mut own = FormGroup::new().child(Field::new(&self.name, "Your name").hint("Shown to recipients."));
        let mut mails = None;
        if !self.is_new {
            let why = "Your hub gets them and the logos of companies when an email arrives, so senders can't see when \
                       you read it.";
            let load = |this: &mut Self, on| this.loads_pictures = on;
            let pictures = self.switch("Load pictures automatically", why.into(), self.loads_pictures, load, cx);
            let why = format!(
                "Syncs your drafts with {}, so you can continue them in other apps. When this is off, your drafts stay on \
                 your hub.",
                mail::service(&mailbox)
            );
            let sync = |this: &mut Self, on| this.syncs_drafts = on;
            let drafts = self.switch("Sync drafts", why, self.syncs_drafts, sync, cx);
            own = own.child(LongField::new(&self.signature, "Signature"));
            mails = Some(FormGroup::new().child(pictures).child(drafts));
        }

        let see = |this: &mut Self, on| this.assistant = on;
        let access = self.switch(ACCESS, format!("{}.", about_access(self.assistant)), self.assistant, see, cx);
        let (mut autonomy, mut follow) = (None, None);
        if let Some(level) = self.level(&mailbox, cx).filter(|_| self.assistant) {
            let this = cx.weak_entity();
            let steps = level.steps("Personal", |level| about_mail(level).into());
            let menu = choice("level", steps, level.own, move |level, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.chosen = Some(level);
                    cx.notify();
                });
            });
            let words = format!(
                "{}. Instructions and activity are in Mail under {}.",
                about_mail(level.now()),
                HomeAssistant::name(cx)
            );
            autonomy = Some(div().w_full().child(menu.label(AUTONOMY)).child(form_words(words, cx)));
            // It reads new mail for that, which nobody has asked for.
            if level.now() > Autonomy::OnlyWhenAsked {
                let why = "If no one has replied to an email you sent by the next day, the assistant checks whether you \
                           asked for something. If you did, the email comes back to your inbox after a few days.";
                let turn = |this: &mut Self, on| this.follows_up = on;
                let name = "Remind me about missing replies";
                follow = Some(self.switch(name, why.into(), self.follows_up, turn, cx));
            }
        }
        let assistant = FormGroup::new()
            .title(HomeAssistant::name(cx))
            .child(access)
            .child(smooth("autonomy").children(autonomy))
            .child(smooth("follow-ups").children(follow));
        div().flex().flex_col().gap(px(16.)).child(own).children(mails).child(assistant).into_any_element()
    }
}
