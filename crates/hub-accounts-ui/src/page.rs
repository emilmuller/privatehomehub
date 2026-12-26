//! Every account that somebody is signed in to, what the hub does with it, and how that goes.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, every_minute, failure, online,
    words::{ago, and, count},
};
use hub_client::{
    Error,
    protocol::accounts::{ACCOUNTS, ConnectedAccount, Part, PartInUse, PartState, Service},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Notice, Sure, Tone, heading, in_order, menu, on_off, page, row, smooth};
use jiff::tz::TimeZone;
use uuid::Uuid;

use crate::{Look, OTHER, PARTS, add_account_at, look_at, parts::about, service_tile, service_tiles};

/// Also what changes the names of the calendars that are here.
const TOPICS: &[&str] = &[ACCOUNTS, "calendars", "connected_calendars"];

pub struct Page {
    accounts: Loaded<Vec<ConnectedAccount>>,
    services: Loaded<Vec<Service>>,
    /// What the hub is about to turn off. It takes a moment to take away what came from there.
    leaving: Option<(Uuid, Option<Part>)>,
    trouble: Option<SharedString>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            TOPICS,
            |this: &mut Self| &mut this.accounts,
            |session| async move { shown(session.accounts().await) },
        );
        Loaded::follow(
            cx,
            &[ACCOUNTS],
            |this: &mut Self| &mut this.services,
            |session| async move { session.account_services_for(&PARTS).await },
        );
        every_minute(cx);
        Self { accounts: Loaded::Loading, services: Loaded::Loading, leaving: None, trouble: None }
    }

    /// Turns off one part of an account, or all of it.
    fn turn_off(
        &mut self,
        account: &ConnectedAccount,
        part: Option<Part>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The hub keeps no account that is good for nothing.
        let part = part.filter(|_| account.uses.len() > 1);
        let name = &account.username;
        let (title, words, yes) = match part {
            Some(part) => {
                let about = about(part);
                (format!("Turn off {} for {name}?", about.name), about.leaving, "Turn off")
            }
            None => (
                format!("Disconnect {name}?"),
                "Its emails and calendars are removed from your hub. Nothing changes in the account itself.",
                "Disconnect",
            ),
        };
        let (this, id) = (cx.weak_entity(), account.id);
        let act = move |cx: &mut gpui_kit::App| {
            let _ = this.update(cx, |this, cx| this.turn_off_now(id, part, cx));
        };
        Sure::ask(title, words, yes, "Cancel", act, window, cx);
    }

    fn turn_off_now(&mut self, id: Uuid, part: Option<Part>, cx: &mut Context<Self>) {
        self.leaving = Some((id, part));
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move {
            match part {
                Some(part) => session.turn_off(id, part).await?,
                None => session.remove_account_elsewhere(id).await?,
            }
            shown(session.accounts().await)
        });
        cx.spawn(async move |this, cx| {
            let answer: Result<Vec<ConnectedAccount>, Error> = call.await;
            this.update(cx, |this, cx| {
                this.leaving = None;
                match answer {
                    Ok(accounts) => this.accounts = Loaded::Ready(accounts),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn account(&self, account: &ConnectedAccount, cx: &mut Context<Self>) -> AnyElement {
        let id = account.id;
        let since = account.since.to_zoned_datetime(TimeZone::system()).strftime("%-d %B %Y");
        let way = match account.has_password {
            true => "Signed in with a password, which is stored encrypted on your hub.".to_owned(),
            false => format!("Signed in on the {} page. Your hub never saw your password.", account.service.name),
        };
        let service = Some(format!("{}. ", account.service.name)).filter(|_| account.service.id != OTHER);
        let text = format!("{}Connected {since}. {way}", service.unwrap_or_default());
        let known = account.clone();
        let options = vec!["Sign in again".into(), "Disconnect account".into()];
        let pick = cx.listener(move |this, index: &usize, window, cx| match index {
            0 => look_at(known.id, Look::SignIn, window, cx),
            _ => this.turn_off(&known, None, window, cx),
        });
        let more = Button::icon_only(SharedString::from(format!("more-{id}")), Icon::More, "More options")
            .kind(hub_ui::Kind::Subtle)
            .busy(self.leaving == Some((id, None)));
        let more = menu(
            SharedString::from(format!("menu-{id}")),
            more,
            Anchor::TopRight,
            options,
            move |index, window, cx| pick(&index, window, cx),
        );
        let head = row(
            service_tile(&account.service, px(40.), cx),
            account.username.clone(),
            text,
            vec![more.into_any_element()],
            true,
            cx,
        );
        let there = PARTS.into_iter();
        let there = there.filter(|part| account.service.parts.contains(part) || account.used_for(*part).is_some());
        let parts: Vec<_> = there.map(|part| self.part(account, part, cx)).collect();
        Card::new().flush().child(head).children(parts).into_any_element()
    }

    /// One thing that the hub does with an account, or could do.
    fn part(&self, account: &ConnectedAccount, part: Part, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (about, used, id) = (about(part), account.used_for(part), account.id);
        let words = used.map_or_else(|| about.does.to_owned(), how_it_goes);
        let known = account.clone();
        let turn = cx.listener(move |this, on: &bool, window, cx| match on {
            true => look_at(known.id, Look::Part(part), window, cx),
            false => this.turn_off(&known, Some(part), window, cx),
        });
        let name = format!("{} for {}", about.name, account.username);
        let key = |what: &str| SharedString::from(format!("{what}-{part:?}-{id}"));
        let switch = on_off(key("switch"), name, used.is_some(), cx, move |on, window, cx| turn(&on, window, cx));
        let is_leaving = self.leaving == Some((id, Some(part)));
        let settings = used.filter(|used| !matches!(used.state, PartState::SignIn { .. })).map(|_| {
            Button::new(key("settings"), about.settings)
                .busy(is_leaving)
                .on_click(move |_, window, cx| look_at(id, Look::Part(part), window, cx))
                .into_any_element()
        });
        let color = if used.is_some() { c.accent_text } else { c.text_tertiary };
        // As wide as the tile above it, so that all words begin at the same place.
        let front =
            div().flex().flex_none().justify_center().w(px(40.)).child(about.icon.size(px(20.)).text_color(color));
        let actions = settings.into_iter().chain([switch.into_any_element()]).collect();
        let problem = used.and_then(|used| match &used.state {
            PartState::SignIn { reason } => {
                let again = Button::new(key("again"), "Sign in again")
                    .primary()
                    .on_click(move |_, window, cx| look_at(id, Look::SignIn, window, cx));
                let title = "Sign in again to continue syncing";
                Some(
                    Notice::new(Tone::Caution, title)
                        .text(sentence(reason))
                        .child(div().pt(px(8.)).flex().child(again)),
                )
            }
            PartState::Trouble { reason } => {
                Some(Notice::new(Tone::Caution, "Can't sync right now").text(retries(reason)))
            }
            _ => None,
        });
        let problem = problem.map(|problem| div().px(px(16.)).pb(px(14.)).child(problem));
        div()
            .flex()
            .flex_col()
            .child(row(front, about.name, words, actions, false, cx))
            .child(smooth(key("problem")).children(problem))
            .into_any_element()
    }

    /// The services next to each other. One click is enough to begin.
    fn adding(&self, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let services = self.services.ready().cloned().unwrap_or_default();
        let pick = |service: &Service, window: &mut Window, cx: &mut gpui_kit::App| {
            add_account_at(service.clone(), None, window, cx);
        };
        let title = if is_first { "Sign in to your first account" } else { "Add account" };
        let words =
            "Choose your provider. You sign in once, and decide if you use the account for Mail, Calendar or both.";
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(title, words, cx))
            .child(Card::new().child(div().max_w(px(560.)).child(service_tiles(&services, pick, cx))))
            .into_any_element()
    }
}

/// Without those that are only for models.
fn shown(accounts: Result<Vec<ConnectedAccount>, Error>) -> Result<Vec<ConnectedAccount>, Error> {
    let mut accounts = accounts?;
    accounts.retain(|account| PARTS.iter().any(|part| account.service.parts.contains(part)));
    Ok(accounts)
}

/// Such as "Up to date. Servers: imap.gmail.com and smtp.gmail.com."
fn how_it_goes(used: &PartInUse) -> String {
    let servers = and(&used.servers).map(|servers| match used.servers.len() {
        1 => format!(" Server: {servers}."),
        _ => format!(" Servers: {servers}."),
    });
    let servers = servers.unwrap_or_default();
    let state = match &used.state {
        PartState::Current { synced: Some(at) } => format!("Synced {}.", ago(*at)),
        PartState::Current { synced: None } => "Up to date.".into(),
        PartState::Syncing { done, all } if *all > 0 => {
            format!("Syncing {} of {} emails.", count((*done).into()), count((*all).into()))
        }
        PartState::Syncing { .. } => "Syncing.".into(),
        PartState::SignIn { .. } | PartState::Trouble { .. } => "Not syncing.".into(),
    };
    match (used.part, and(&used.names)) {
        (Part::Calendars, None) => format!("No calendars selected.{servers}"),
        (Part::Calendars, Some(names)) => format!("{names}. {state}{servers}"),
        _ => format!("{state}{servers}"),
    }
}

/// What the hub says about a problem has no full stop.
fn sentence(words: &str) -> String {
    let words = words.trim();
    if words.ends_with(['.', '!', '?']) { words.to_owned() } else { format!("{words}.") }
}

fn retries(reason: &str) -> String {
    format!("{} Your hub retries automatically.", sentence(reason))
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.accounts {
            Loaded::Ready(accounts) => {
                let cards = accounts.iter().map(|account| (account.id, self.account(account, cx)));
                let cards: Vec<_> = cards.collect();
                in_order("accounts", px(14.), cards).into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let is_first = self.accounts.ready().is_some_and(Vec::is_empty);
        let adding = self.accounts.ready().is_some().then(|| self.adding(is_first, cx));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(
                smooth("trouble")
                    .in_gap(px(22.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .children((!is_first).then_some(list))
            .children(adding);
        let words =
            "Your email and calendars at other providers. Only you can see these accounts. Administrators can't.";
        page("accounts", "Accounts", words, body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(part: Part, names: &[&str], servers: &[&str], state: PartState) -> PartInUse {
        let own = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        PartInUse { part, servers: own(servers), names: own(names), state }
    }

    #[test]
    fn says_what_the_hub_does_with_an_account() {
        let gmail = ["imap.gmail.com", "smtp.gmail.com"];
        let mail = |state| how_it_goes(&used(Part::Mail, &[], &gmail, state));
        assert_eq!(
            mail(PartState::Current { synced: None }),
            "Up to date. Servers: imap.gmail.com and smtp.gmail.com."
        );
        assert_eq!(
            mail(PartState::Syncing { done: 1200, all: 14000 }),
            "Syncing 1,200 of 14,000 emails. Servers: imap.gmail.com and smtp.gmail.com."
        );
        let state = || PartState::Current { synced: None };
        let calendars = |names: &[&str]| how_it_goes(&used(Part::Calendars, names, &["caldav.icloud.com"], state()));
        assert_eq!(calendars(&[]), "No calendars selected. Server: caldav.icloud.com.");
        assert_eq!(calendars(&["Work", "Kids"]), "Work and Kids. Up to date. Server: caldav.icloud.com.");
        assert_eq!(
            retries("The hub can't reach imap.gmail.com right now"),
            "The hub can't reach imap.gmail.com right now. Your hub retries automatically."
        );
    }
}
