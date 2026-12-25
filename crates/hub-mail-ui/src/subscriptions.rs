//! Everybody who sends newsletters and the like, and how to be rid of them.

use std::collections::BTreeSet;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, EventEmitter, SharedString, Window, div, px};
use hub_app::{
    Account, HomePeople, Loaded, failure, gone, on_change, online,
    words::{ago, many},
};
use hub_client::{
    Error, Session,
    protocol::mail::{FolderRole, MAIL, NewRule, RuleDetails, StopSubscription, Subscription, Unsubscribe},
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, FRONT, Icon, Kind, Notice, Picked, StyledText, Sure, Tick, Tone, menu,
    progress_ring, row, side_heading, smooth,
};

pub struct Subscriptions {
    all: Loaded<Vec<Subscription>>,
    /// Several at once, by their addresses.
    chosen: BTreeSet<String>,
    /// Those that the hub tells to stop at this moment.
    busy: BTreeSet<String>,
    trouble: Option<SharedString>,
}

/// Words that find what somebody wants to see.
impl EventEmitter<SharedString> for Subscriptions {}

impl Subscriptions {
    pub fn new(cx: &mut Context<Self>) -> Self {
        on_change(cx, &[MAIL], |_, cx| Self::load(cx));
        Self::load(cx);
        Self { all: Loaded::Loading, chosen: BTreeSet::new(), busy: BTreeSet::new(), trouble: None }
    }

    fn load(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move { session.mail_subscriptions().await });
    }

    fn ask(&mut self, who: Vec<Subscription>, window: &mut Window, cx: &mut Context<Self>) {
        let title = match &who[..] {
            [] => return,
            [one] => format!("Unsubscribe from {}?", one.from.called()),
            many => format!("Unsubscribe from {} senders?", many.len()),
        };
        let on_page = who.iter().filter(|one| matches!(one.how, Unsubscribe::OnPage { .. })).count();
        let words = match (on_page, who.len()) {
            (0, _) => "Your hub sends them an unsubscribe request. Emails you've already received stay.".to_owned(),
            (1, 1) => "Their website opens, where you can unsubscribe. This confirms that your address is active, so \
                       only continue if you trust the sender."
                .to_owned(),
            _ => format!(
                "Your hub sends them an unsubscribe request. {on_page} of them only let you unsubscribe on their \
                 website, which opens."
            ),
        };
        let this = cx.weak_entity();
        let stop = move |cx: &mut App| drop(this.update(cx, |this, cx| this.stop(who.clone(), None, cx)));
        Sure::ask(title, words, "Unsubscribe", "Cancel", stop, window, cx);
    }

    /// Tells them to stop, one after the other. `old` is where everything goes that came from them.
    fn stop(&mut self, who: Vec<Subscription>, old: Option<FolderRole>, cx: &mut Context<Self>) {
        self.trouble = None;
        self.chosen.clear();
        for one in who {
            let address = one.from.address.clone();
            if let Unsubscribe::OnPage { address: page } = &one.how {
                cx.open_url(page);
            }
            self.busy.insert(address.clone());
            let (session, stop) = (Account::session(cx), StopSubscription { address: address.clone(), moves_old: old });
            let answer = online(cx, async move { session.stop_mail_subscription(&stop).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                let _ = this.update(cx, |this, cx| {
                    this.busy.remove(&address);
                    if let Err(error) = answer {
                        let why = failure(&error, cx);
                        this.trouble = Some(format!("Couldn't unsubscribe from {}. {why}", one.from.called()).into());
                    }
                    Self::load(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn block(&mut self, one: &Subscription, cx: &mut Context<Self>) {
        let (session, name) = (Account::session(cx), one.from.called().to_owned());
        let rule = NewRule { details: RuleDetails::block(&one.from.address), also_old: true, task: None };
        let answer = online(cx, async move { session.add_mail_rule(&rule).await });
        cx.spawn(async move |this, cx| {
            let answer: Result<_, Error> = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(rule) => {
                        let undo = async move |session: Session| session.remove_mail_rule(rule.id).await;
                        gone(format!("Blocked {name}. New emails from them go to spam"), undo, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn line(&self, one: &Subscription, index: usize, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let address = one.from.address.clone();
        let share = 100 * one.read / one.mails.max(1);
        let count = many(one.mails as usize, "email", "emails");
        let about = match one.stopped_at {
            Some(_) if one.goes_on() => "Still sends emails after you unsubscribed. You can block them".to_owned(),
            Some(at) => format!("Unsubscribed {}", ago(at)),
            None if one.read == 0 => format!("{address}. {count} in 6 months, none of them read"),
            None => format!("{address}. {count} in 6 months, {share}% read"),
        };
        let picture =
            Avatar::new(one.from.called().to_owned()).of(HomePeople::called(one.from.called(), cx)).size(FRONT);
        let is_chosen = self.chosen.contains(&address);
        let this = cx.weak_entity();
        let choose = {
            let address = address.clone();
            move |on: bool, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    match on {
                        true => this.chosen.insert(address.clone()),
                        false => this.chosen.remove(&address),
                    };
                    cx.notify();
                });
            }
        };
        let can_stop = one.stopped_at.is_none();
        let front = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().w(px(23.)).when(can_stop, |this| {
                this.child(Tick::new(("choose-sender", index), "Select", is_chosen).on_change(choose))
            }))
            .child(picture);
        let mut actions: Vec<AnyElement> = vec![];
        if self.busy.contains(&address) {
            actions.push(progress_ring(("stopping", index), px(18.), cx).into_any_element());
        } else if can_stop {
            let known = one.clone();
            let label = match one.how {
                Unsubscribe::ByHub => "Unsubscribe",
                Unsubscribe::OnPage { .. } => "Unsubscribe on their website",
            };
            let stop = Button::new(("stop", index), label)
                .on_click(cx.listener(move |this, _, window, cx| this.ask(vec![known.clone()], window, cx)));
            actions.push(stop.into_any_element());
        } else if one.goes_on() {
            let known = one.clone();
            let block = Button::new(("block", index), "Block")
                .icon(Icon::Shield)
                .on_click(cx.listener(move |this, _, _, cx| this.block(&known, cx)));
            actions.push(block.into_any_element());
        }
        let mut options = vec![Picked::from("Show emails").icon(Icon::Search)];
        if can_stop {
            options.push(Picked::from("Unsubscribe and move all to trash").icon(Icon::Delete).divided());
            options.push(Picked::from("Unsubscribe and archive all").icon(Icon::Archive));
        }
        options.push(Picked::from("Block").icon(Icon::Shield).divided());
        let (this, known) = (cx.weak_entity(), one.clone());
        let trigger = Button::icon_only(("sender-more", index), Icon::More, "More");
        let more = menu(("sender-menu", index), trigger, Anchor::TopRight, options, move |index, _, cx| {
            let _ = this.update(cx, |this, cx| match (index, can_stop) {
                (0, _) => cx.emit(format!("from:{}", known.from.address).into()),
                (1, true) => this.stop(vec![known.clone()], Some(FolderRole::Trash), cx),
                (2, true) => this.stop(vec![known.clone()], Some(FolderRole::Archive), cx),
                _ => this.block(&known, cx),
            });
        });
        actions.push(more.into_any_element());
        let line = row(front, one.from.called().to_owned(), about, actions, is_first, cx);
        line.when(one.goes_on(), |this| this.bg(c.waiting_background)).into_any_element()
    }
}

/// Somebody who gets much of it and reads next to nothing.
fn is_unread(one: &Subscription) -> bool {
    one.mails >= 3 && one.read * 10 <= one.mails
}

impl Render for Subscriptions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let secondary = style.colors.text_secondary;
        let words = "Everyone who sends you newsletters and notifications you can unsubscribe from.";
        let chosen: Vec<Subscription> = self.all.ready().into_iter().flatten().cloned().collect();
        let chosen: Vec<_> = chosen.into_iter().filter(|one| self.chosen.contains(&one.from.address)).collect();
        let several = (!chosen.is_empty()).then(|| {
            let label = format!("Unsubscribe from {}", chosen.len());
            Button::new("stop-several", label)
                .kind(Kind::Primary)
                .on_click(cx.listener(move |this, _, window, cx| this.ask(chosen.clone(), window, cx)))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .min_h(px(34.))
            .child(div().flex_1().text_body(&style).text_color(secondary).child(words))
            .children(several);
        let list = match self.all.ready().cloned() {
            None => self.all.show(cx, |_| div().into_any_element()),
            Some(all) if all.is_empty() => div()
                .py(px(40.))
                .flex()
                .justify_center()
                .text_body(&style)
                .text_color(secondary)
                .child("No subscriptions found.")
                .into_any_element(),
            Some(all) => {
                let (stopped, others): (Vec<_>, Vec<_>) =
                    all.into_iter().enumerate().partition(|(_, one)| one.stopped_at.is_some() && !one.goes_on());
                let (on, others): (Vec<_>, Vec<_>) = others.into_iter().partition(|(_, one)| one.goes_on());
                let (unread, read): (Vec<_>, Vec<_>) = others.into_iter().partition(|(_, one)| is_unread(one));
                let groups = [
                    ("Still sending", on),
                    ("You rarely read these", unread),
                    ("Others", read),
                    ("Unsubscribed", stopped),
                ];
                let is_plain = groups.iter().all(|(name, all)| *name == "Others" || all.is_empty());
                let groups = groups.into_iter().filter(|(_, all)| !all.is_empty()).map(|(name, all)| {
                    let rows = all.iter().enumerate().map(|(at, (index, one))| self.line(one, *index, at == 0, cx));
                    let rows: Vec<_> = rows.collect();
                    let count = SharedString::from(format!("{name}  {}", all.len()));
                    let heading = (!is_plain).then(|| side_heading(count, cx));
                    div().children(heading).child(Card::new().flush().children(rows))
                });
                let groups: Vec<_> = groups.collect();
                div().flex().flex_col().gap(px(8.)).children(groups).into_any_element()
            }
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(head)
            .child(smooth("stop-trouble").in_gap(px(12.)).children(trouble))
            .child(list)
    }
}
