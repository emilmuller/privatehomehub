//! What a child needs permission for: the rules, what it has asked for, and what was said. Whoever manages the child
//! answers and changes it here, and the child sees the same without the buttons for it.
//!
//! What can't wait stands in two places of the page: alerts and requests without an answer are right at the top, see
//! [`Waiting`], and everything else is further down.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_client::{
    Error,
    protocol::{
        PersonSummary, Role,
        children::{ChildArea, ChildPermissions, ChildRule, PERMISSIONS},
    },
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Choice, Icon, Link, Notice, StyledText, Tone, in_order, region, row,
    row_icon, smooth,
};
use hub_views::children::{Asked, Does, Reader, about, about_adult_sites, about_alerts};
use jiff::ZonedDateTime;
use uuid::Uuid;

use super::child::manages;

const GAP: gpui_kit::Pixels = px(28.);
/// Of those with an answer, until somebody wants to see all.
const FEW: usize = 4;

pub struct Permissions {
    child: PersonSummary,
    people: Vec<PersonSummary>,
    /// Whether whoever looks is the child.
    is_mine: bool,
    all: Loaded<ChildPermissions>,
    /// What the hub is asked to change now: a request or a rule.
    busy: Option<Busy>,
    shows_all: bool,
    /// Why the last change failed.
    trouble: Option<(Busy, SharedString)>,
}

/// The part at the top of the page. There is nothing in it if nobody waits.
pub struct Waiting(Entity<Permissions>);

#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Request(Uuid),
    Rule(ChildArea, ChildRule),
}

impl Permissions {
    fn new(child: PersonSummary, people: Vec<PersonSummary>, is_mine: bool, cx: &mut Context<Self>) -> Self {
        let person = child.person.id;
        let get = move |session: hub_client::Session| async move { session.child_permissions(person).await };
        Loaded::follow(cx, &[PERMISSIONS, "accounts"], |this: &mut Self| &mut this.all, get);
        Self { child, people, is_mine, all: Loaded::Loading, busy: None, shows_all: false, trouble: None }
    }

    fn tell(
        &mut self,
        what: Busy,
        call: impl Future<Output = Result<(), Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        (self.busy, self.trouble) = (Some(what), None);
        cx.ask(call, move |this, answer, cx| {
            this.busy = None;
            this.trouble = answer.err().map(|error| (what, failure(&error, cx)));
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn does(&mut self, request: Uuid, does: Does, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.child.person.id);
        let call = async move {
            match does {
                Does::Allow(_) => session.answer_child(person, request, true).await,
                Does::Deny => session.answer_child(person, request, false).await,
                Does::Cancel => session.withdraw_request(person, request).await,
            }
        };
        self.tell(Busy::Request(request), call, cx);
    }

    fn set_rule(&mut self, area: ChildArea, rule: ChildRule, cx: &mut Context<Self>) {
        let (session, person) = (Account::session(cx), self.child.person.id);
        self.tell(Busy::Rule(area, rule), async move { session.set_child_rule(person, area, rule).await }, cx);
    }

    /// `is_new` if it waits for an answer.
    fn request(&self, asked: Asked, is_new: bool, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = asked.id;
        let is_busy = self.busy == Some(Busy::Request(id));
        let buttons = asked.does.into_iter().enumerate().map(|(place, does)| {
            Button::new(SharedString::from(format!("{id}-{place}")), does.label())
                .busy(is_busy && place == 0)
                .disabled(is_busy && place > 0)
                .when(is_new && matches!(does, Does::Allow(_)), Button::primary)
                .on_click(cx.listener(move |this, _, _, cx| this.does(id, does, cx)))
                .into_any_element()
        });
        row(row_icon(icon(asked.area), cx), asked.title, asked.text, buttons.collect(), is_first, cx).into_any_element()
    }

    fn rule(&self, all: &ChildPermissions, area: ChildArea, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let rule = match self.busy {
            Some(Busy::Rule(its, rule)) if its == area => rule,
            _ => all.rule(area),
        };
        let end = if self.is_mine {
            fixed(rule.title(), cx)
        } else {
            let this = cx.entity();
            let names = ChildRule::ALL.map(|rule| rule.title().into()).to_vec();
            let selected = ChildRule::ALL.iter().position(|one| *one == rule);
            let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.set_rule(area, ChildRule::ALL[index], cx));
            };
            Choice::new(SharedString::from(area.title()), names, selected).on_pick(pick).into_any_element()
        };
        row(row_icon(icon(area), cx), area.title(), area.details(), vec![end], is_first, cx).into_any_element()
    }

    fn requests(&self, all: Vec<Asked>, are_new: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        for (index, asked) in all.into_iter().enumerate() {
            rows.push((asked.id, self.request(asked, are_new, index == 0, cx)));
        }
        Card::new().flush().child(in_order(("asked", usize::from(are_new)), px(0.), rows)).into_any_element()
    }

    /// What went wrong, where whoever looks has just pressed a button.
    fn trouble(&self, is_at_top: bool) -> Option<Notice> {
        let (what, words) = self.trouble.as_ref()?;
        let waits = |id: &Uuid| self.all.ready().is_some_and(|all| all.waiting().any(|request| request.id == *id));
        let was_at_top = matches!(what, Busy::Request(id) if waits(id));
        (was_at_top == is_at_top).then(|| Notice::new(Tone::Critical, words.clone()))
    }

    /// Alerts, and requests without an answer.
    fn urgent(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(all) = self.all.ready() else { return Vec::new() };
        let (region, now) = (region(), ZonedDateTime::now());
        let reader = Reader { is_child: self.is_mine, people: &self.people, region: &region, now: &now };
        let (alerts, waiting) = (reader.alerts(all), reader.waiting(all));
        let mut parts = Vec::new();
        if !alerts.is_empty() {
            let alerts = alerts.into_iter().map(|words| Notice::new(Tone::Critical, words));
            parts.push(div().flex().flex_col().gap(px(8.)).children(alerts).into_any_element());
        }
        if !waiting.is_empty() {
            let list = self.requests(waiting, true, cx);
            let trouble = smooth("trouble").in_gap(px(8.)).children(self.trouble(true));
            parts.push(titled("Waiting for permission", None, list, cx).child(trouble).into_any_element());
        }
        parts
    }

    fn body(&self, all: &ChildPermissions, cx: &mut Context<Self>) -> AnyElement {
        let (region, now) = (region(), ZonedDateTime::now());
        let reader = Reader { is_child: self.is_mine, people: &self.people, region: &region, now: &now };
        let answered = reader.answered(all);
        let mut rules: Vec<AnyElement> = Vec::new();
        for (index, area) in ChildArea::ALL.into_iter().enumerate() {
            rules.push(self.rule(all, area, index == 0, cx));
        }
        // Nobody can change these two, but they belong to what happens here.
        let never = fixed(ChildRule::Deny.title(), cx);
        let sites = about_adult_sites(&self.child, self.is_mine);
        let alerts = about_alerts(&self.child, &self.people, self.is_mine);
        rules.push(row(row_icon(Icon::Shield, cx), "Adult websites", sites, vec![never], false, cx).into_any_element());
        rules.push(row(row_icon(Icon::Warning, cx), "Emergency alerts", alerts, vec![], false, cx).into_any_element());
        let rules = titled("Permissions", None, Card::new().flush().children(rules).into_any_element(), cx)
            .child(note(about(&self.child, &self.people, self.is_mine), cx));

        let count = answered.len();
        let few = if self.shows_all { count } else { FEW };
        let more = (count > FEW).then(|| {
            let this = cx.entity();
            let words = if self.shows_all { "Show fewer".into() } else { format!("Show all {count}") };
            Link::new("all", words, move |_, _, cx| {
                this.update(cx, |this, cx| {
                    this.shows_all = !this.shows_all;
                    cx.notify();
                });
            })
        });
        let answered = (!answered.is_empty()).then(|| {
            let list = self.requests(answered.into_iter().take(few).collect(), false, cx);
            titled("Answered requests", more, list, cx)
        });
        div()
            .flex()
            .flex_col()
            .child(rules)
            .child(smooth("answered").in_gap(px(0.)).child(div().children(answered.map(|part| part.pt(GAP)))))
            .into_any_element()
    }
}

/// A part of the page with its own title. `aside` stands at the other end of it.
fn titled(title: &'static str, aside: Option<Link>, body: AnyElement, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    let title = div().flex_1().min_w_0().text_strong(&style).child(title);
    let head = div().flex().items_center().gap(px(16.)).px(CARD_EDGE).child(title).children(aside);
    div().flex().flex_col().gap(px(8.)).child(head).child(body)
}

/// How it stands with a rule that whoever looks can't change.
fn fixed(words: &'static str, cx: &App) -> AnyElement {
    let style = cx.style();
    div().text_body(&style).text_color(style.colors.text_secondary).child(words).into_any_element()
}

fn note(words: String, cx: &App) -> gpui_kit::Div {
    div().px(CARD_EDGE).text_caption(&cx.style()).child(words)
}

fn icon(area: ChildArea) -> Icon {
    match area {
        ChildArea::Contacts => Icon::Comment,
        ChildArea::Sharing => Icon::Named("share"),
        ChildArea::Connections => Icon::Link,
        ChildArea::Websites => Icon::Globe,
        ChildArea::Devices => Icon::Lock,
        ChildArea::Other => Icon::Shield,
    }
}

impl Render for Permissions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.all.ready().cloned() {
            Some(all) => self.body(&all, cx),
            None => self.all.show(cx, |_| div().into_any_element()),
        };
        div().flex().flex_col().child(body).child(smooth("trouble").in_gap(px(10.)).children(self.trouble(false)))
    }
}

impl Waiting {
    fn new(all: Entity<Permissions>, cx: &mut Context<Self>) -> Self {
        cx.observe(&all, |_, _, cx| cx.notify()).detach();
        Self(all)
    }
}

impl Render for Waiting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = self.0.update(cx, |all, cx| all.urgent(cx));
        div().flex().flex_col().gap(GAP).children(parts)
    }
}

/// The parts of a child's page for it, for the child and whoever manages it, made when they are needed.
#[derive(Clone)]
pub struct Parts {
    pub waiting: Entity<Waiting>,
    pub all: Entity<Permissions>,
}

pub fn parts(
    slot: &mut Option<Parts>,
    person: &PersonSummary,
    people: &[PersonSummary],
    cx: &mut App,
) -> Option<Parts> {
    let is_mine = cx.global::<Account>().me.person.id == person.person.id
        && person.account.as_ref().is_some_and(|account| account.role == Role::Child);
    if !is_mine && !manages(person, people, cx) {
        *slot = None;
        return None;
    }
    let make = |cx: &mut App| {
        let all = cx.new(|cx| Permissions::new(person.clone(), people.to_vec(), is_mine, cx));
        Parts { waiting: cx.new(|cx| Waiting::new(all.clone(), cx)), all }
    };
    let parts = match slot {
        Some(parts) => parts.clone(),
        None => slot.insert(make(cx)).clone(),
    };
    // Who manages the child can change while somebody looks.
    parts.all.update(cx, |all, _| (all.child, all.people) = (person.clone(), people.to_vec()));
    Some(parts)
}
