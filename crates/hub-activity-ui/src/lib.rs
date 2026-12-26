//! Everything that happened in the last 30 days: what people changed, what the assistant did and why, and what the hub
//! does automatically. One line for each, and all there is to know about it after a press.
//!
//! This is the only list of what was done. An app that shows what happened there shows its part of this one, with
//! [`open`] or [`Activity::of`].

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, SharedString, Window, div, px};
use hub_app::{
    Account, HomeAssistant, Loaded, Section, change_details, failure, on_change, online, seen_by, told, turn_back,
    words::{day_name, many},
};
use hub_chat_ui::{
    made::{in_full, sent_in_full},
    model_input,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Person,
        activity::{ACTIVITY as TOPIC, Activity as Page, Area, By, Filter, Item, State},
        changes::{CHANGES, Change, ChangedThing, Field, How, Said},
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Choice, DetailRows, Icon, Kind, Notice, Picked, Segmented, StyledText, Tone,
    fold_arrow, home_sign, in_order, open_one_beside, page, region, smooth,
};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

pub const ACTIVITY: Section =
    Section::new("activity", "Activity", Icon::History, |_, cx| cx.new(Activity::new).into()).setting();

const WIDTH: f32 = 620.;
/// Fields that stand under the title. All of them are there after a press.
const FEW: usize = 2;

const FILTERS: [(Filter, &str); 5] = [
    (Filter::Everything, "Everything"),
    (Filter::People, "People"),
    (Filter::Assistant, "Assistant"),
    (Filter::Hub, "Hub"),
    (Filter::Outside, "Sent outside"),
];

/// Shows what happened in one app, in a window of its own.
pub fn open(area: Area, window: &mut Window, cx: &mut App) {
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Activity::of(area, cx));
    let title = format!("{} activity", area.name());
    open_one_beside(format!("activity-{}", area.id()), title, px(WIDTH), make, window, cx);
}

pub struct Activity {
    all: Loaded<Page>,
    filter: Filter,
    /// Only what happened in this app.
    area: Option<Area>,
    /// It is a part of this app, where nobody chooses another one.
    is_part: bool,
    /// How many parts of the list somebody has asked for.
    parts: usize,
    is_loading: bool,
    /// It has changed again while it was loading.
    is_old: bool,
    open: HashSet<Uuid>,
    /// The change that the hub is undoing or doing again.
    busy: Option<Uuid>,
    said: Option<(Tone, SharedString)>,
}

impl Activity {
    fn new(cx: &mut Context<Self>) -> Self {
        Self::with(None, cx)
    }

    /// What happened in one app, for a page of that app.
    pub fn of(area: Area, cx: &mut Context<Self>) -> Self {
        Self::with(Some(area), cx)
    }

    fn with(area: Option<Area>, cx: &mut Context<Self>) -> Self {
        on_change(cx, &[TOPIC, CHANGES, "order"], |this: &mut Self, cx| this.load(cx));
        let mut this = Self {
            all: Loaded::Loading,
            filter: Filter::default(),
            area,
            is_part: area.is_some(),
            parts: 1,
            is_loading: false,
            is_old: false,
            open: HashSet::new(),
            busy: None,
            said: None,
        };
        this.load(cx);
        this
    }

    /// Everything that is shown, because an old one can be undone or go on at any moment.
    fn load(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_loading, true) {
            self.is_old = true;
            return;
        }
        let (session, area, filter, parts) = (Account::session(cx), self.area, self.filter, self.parts);
        let answer = online(cx, async move { fetch(session, area, filter, parts).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_loading = false;
                match answer {
                    // Somebody has chosen another part of it meanwhile.
                    Ok(_) if (this.area, this.filter) != (area, filter) => {}
                    Ok(all) => this.all = Loaded::Ready(all),
                    // What is there already is better than nothing.
                    Err(error) if this.all.ready().is_none() => this.all = Loaded::Failed(failure(&error, cx)),
                    Err(_) => {}
                }
                if std::mem::take(&mut this.is_old) {
                    this.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn turn_back(&mut self, id: Uuid, is_undone: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        (self.busy, self.said) = (Some(id), None);
        let answer = online(cx, turn_back(Account::session(cx), id, is_undone));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.said = match answer {
                    Ok(words) => words.map(|words| (Tone::Info, words)),
                    Err(error) => Some((Tone::Critical, failure(&error, cx))),
                };
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list(&self, all: &Page, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let zone = TimeZone::system();
        let today = ZonedDateTime::now().date();
        let mut days: Vec<(Date, Vec<&Item>)> = Vec::new();
        for item in &all.items {
            let day = zone.to_datetime(item.at).date();
            match days.last_mut() {
                Some((last, items)) if *last == day => items.push(item),
                _ => days.push((day, vec![item])),
            }
        }
        if days.is_empty() {
            let words = match self.filter {
                Filter::Outside => "Nothing left your home in the last 30 days",
                _ => "No activity in the last 30 days",
            };
            return div().text_body(&style).text_color(style.colors.text_secondary).child(words).into_any_element();
        }
        let days = days.into_iter().map(|(day, items)| {
            let rows = items.iter().enumerate();
            let rows = rows.map(|(index, item)| (item.id, self.item(item, index == 0, &zone, cx)));
            let rows: Vec<_> = rows.collect();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_strong(&style).child(day_name(day, today)))
                .child(Card::new().flush().child(in_order(day.to_string(), px(0.), rows)))
        });
        let days: Vec<_> = days.collect();
        let more = all.next.is_some().then(|| {
            Button::new("more", "Show more").busy(self.is_loading).on_click(cx.listener(|this, _, _, cx| {
                this.parts += 1;
                this.load(cx);
                cx.notify();
            }))
        });
        let more = more.map(|more| div().flex().child(more));
        div().flex().flex_col().gap(px(20.)).children(days).children(more).into_any_element()
    }

    fn item(&self, item: &Item, first: bool, zone: &TimeZone, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = item.id;
        let me = Some(cx.global::<Account>().me.person.id);
        let is_open = self.open.contains(&id);
        // What people do is nothing but the change.
        let only = item.changes.first().filter(|_| item.title.is_empty());
        let is_undone = only.is_some_and(|change| change.undone.is_some());
        let their_home = only.and_then(|change| change.home.as_deref());
        let front = match (item.by, &item.person) {
            (By::Person, Some(by)) => Avatar::new(by.name.clone()).of(by.id).size(px(30.)).into_any_element(),
            (By::Person, None) if let Some(home) = their_home => home_sign(home, px(30.)).into_any_element(),
            (By::Person, None) => Icon::Named("homes").size(px(26.)).text_color(c.accent_text).into_any_element(),
            (By::Assistant, _) => HomeAssistant::face("assistant", px(30.), cx).into_any_element(),
            (By::Hub, _) => Icon::Home.size(px(22.)).text_color(c.text_secondary).into_any_element(),
        };
        let title = match only {
            Some(change) => sentence(change, me, &HomeAssistant::begins(cx)),
            None => match item.by {
                By::Assistant => did(&HomeAssistant::begins(cx), &item.title),
                By::Person => did(name_of(item.person.as_ref(), me), &item.title),
                By::Hub => item.title.clone().into(),
            },
        };
        let mut caption = vec![time_of(item.at, zone)];
        match &item.amount {
            Some(amount) => caption.push(many(amount.number as usize, &amount.one, &amount.more)),
            None if item.times > 1 => caption.push(format!("{} times", item.times)),
            None => {}
        }
        if let Some(for_whom) = item.person.as_ref().filter(|by| item.by == By::Assistant && Some(by.id) != me) {
            caption.push(format!("For {}", for_whom.name));
        }
        if item.audience != Audience::Home {
            caption.push(seen_by(item.audience, cx).to_string());
        }
        match only {
            Some(change) => {
                if let [thing] = &change.things[..] {
                    caption.extend(thing.fields.iter().filter(|field| !is_done(field)).take(FEW).map(told));
                }
                if change.undone.is_some() {
                    caption.push("Undone".into());
                }
            }
            None => {
                if !item.changes.is_empty() {
                    caption.push(many(item.changes.len(), "change", "changes"));
                }
                caption.extend(sent_somewhere(item));
            }
        }
        let state = match item.state {
            State::Done => None,
            State::Running => Some(("Running", c.accent_text)),
            State::Waiting => Some(("Waiting", c.waiting_text)),
            State::Failed => Some(("Failed", c.critical)),
        };
        let state = state.map(|(words, color)| div().flex_none().text_color(color).child(words));
        let caption = div()
            .flex()
            .gap(px(8.))
            .text_caption(&style)
            .text_color(c.text_secondary)
            .children(state)
            .child(div().min_w_0().child(caption.join(" · ")));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).when(is_undone, |this| this.text_color(c.text_secondary)).child(title))
            .child(caption);
        let row = div()
            .id("item")
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(52.))
            .px(px(14.))
            .py(px(7.))
            .role(gpui_kit::Role::Button)
            .aria_expanded(is_open)
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open.remove(&id) {
                    this.open.insert(id);
                }
                cx.notify();
            }))
            .child(div().w(px(30.)).flex().justify_center().child(front))
            .child(words)
            .child(fold_arrow(is_open, px(14.), cx));
        let details = is_open.then(|| self.details(item, zone, cx));
        div()
            .id(ElementId::Uuid(id))
            .when(!first, |this| this.border_t_1().border_color(c.divider))
            .child(row)
            .child(smooth("details").children(details))
            .into_any_element()
    }

    fn details(&self, item: &Item, zone: &TimeZone, cx: &mut Context<Self>) -> AnyElement {
        let changes: Vec<_> = item
            .changes
            .iter()
            .map(|change| {
                let (id, is_undone) = (change.id, change.undone.is_some());
                let turn = cx.listener(move |this, _, _, cx| this.turn_back(id, is_undone, cx));
                change_details(change, self.busy == Some(id), turn, cx)
            })
            .collect();
        // The change says best who can see it.
        let audience = item.changes.first().filter(|_| item.changes.len() == 1).map_or(item.audience, |it| it.audience);
        let rows = DetailRows::new()
            .status(status(item, zone))
            .reason(item.reason.clone())
            .sources(item.sources.iter().map(|source| SharedString::from(source.clone())))
            .changes(changes)
            .visible_to(seen_by(audience, cx))
            .model(in_full(&item.models));
        let rows = match &item.sent {
            Some(sent) => rows.sent(sent_in_full(sent)),
            None => rows,
        };
        // Others can't open the chats of somebody.
        let chat = item.conversation.filter(|_| item.audience == Audience::Private).map(|chat| {
            Button::new("chat", "Open chat")
                .icon(Icon::Comment)
                .kind(Kind::Subtle)
                .on_click(move |_, _, cx| hub_chat_ui::show(chat, cx))
        });
        let input = model_input::is_there(item).then(|| {
            let item = item.clone();
            Button::new("input", "Show model input")
                .icon(Icon::Chip)
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| model_input::open_activity(&item, window, cx))
        });
        let buttons: Vec<_> = chat.into_iter().chain(input).collect();
        let buttons = (!buttons.is_empty()).then(|| div().flex().gap(px(4.)).ml(px(-8.)).children(buttons));
        div()
            .pl(px(56.))
            .pr(px(14.))
            .pt(px(4.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(rows)
            .children(buttons)
            .into_any_element()
    }
}

async fn fetch(session: Session, area: Option<Area>, filter: Filter, parts: usize) -> Result<Page, Error> {
    let mut all = Page::default();
    for _ in 0..parts {
        let part = session.activity_in(area, all.next, filter).await?;
        all.items.extend(part.items);
        all.next = part.next;
        if all.next.is_none() {
            break;
        }
    }
    Ok(all)
}

fn time_of(at: Timestamp, zone: &TimeZone) -> String {
    region().time(zone.to_datetime(at).time())
}

/// What it does, waits for or why it failed, and when it goes on. Nothing for what is simply done.
fn status(item: &Item, zone: &TimeZone) -> Option<String> {
    let words = match item.state {
        State::Done => return None,
        State::Running => "Running",
        State::Waiting => "Waiting",
        State::Failed => "Failed",
    };
    let words = item.status.as_deref().unwrap_or(words).trim_end_matches('.');
    let next = item.next_at.filter(|at| *at > Timestamp::now()).map(|at| {
        let at = zone.to_datetime(at);
        let time = region().time(at.time());
        let when = if at.date() == zone.to_datetime(Timestamp::now()).date() {
            time
        } else {
            format!("{time} on {}", at.strftime("%-d %B"))
        };
        format!(". Tries again at {when}")
    });
    Some(format!("{words}{}", next.unwrap_or_default()))
}

/// Where something went, besides to those who run the models, and if the title does not say so already.
fn sent_somewhere(item: &Item) -> Option<String> {
    let is_known = |to: &str| item.title.contains(to) || item.models.iter().any(|made| made.by.provider == to);
    let mut places: Vec<&str> =
        item.sent.iter().flatten().map(|sent| sent.to.as_str()).filter(|to| !is_known(to)).collect();
    places.dedup();
    match places[..] {
        [] => None,
        [only] => Some(format!("Sent to {only}")),
        [first, ..] => Some(format!("Sent to {first} and {} more", places.len() - 1)),
    }
}

/// Somebody at home. Those who are gone have no name any more.
fn name_of(person: Option<&Person>, me: Option<Uuid>) -> &str {
    match person {
        Some(person) if Some(person.id) == me => "You",
        Some(person) => &person.name,
        None => "Someone",
    }
}

/// `Sorted new mail` as a sentence about the assistant or a person.
fn did(who: &str, title: &str) -> SharedString {
    let mut title = title.chars();
    let first = title.next().map(|first| first.to_lowercase().to_string()).unwrap_or_default();
    format!("{who} {first}{}", title.as_str()).into()
}

/// Whether it only says that something is done, which the title says already.
fn is_done(field: &Field) -> bool {
    field.name == "Completed"
}

/// Such as `Anna moved the event Dentist` or `You completed 3 tasks`.
fn sentence(change: &Change, me: Option<Uuid>, assistant: &str) -> SharedString {
    let who = match (&change.by, &change.home) {
        _ if change.by_assistant => assistant,
        (Some(by), _) => name_of(Some(by), me),
        (None, Some(home)) => home,
        (None, None) => "Someone in another home",
    };
    let things = &change.things;
    let all = things.len() + change.more;
    let Some(first) = things.first() else { return who.to_owned().into() };
    let is_same =
        |by: fn(&ChangedThing) -> String| change.more == 0 && things.iter().all(|thing| by(thing) == by(first));
    let is_completed = |thing: &ChangedThing| {
        let is_yes = |field: &Field| is_done(field) && field.became == Some(Said::Text("Yes".into()));
        thing.how == How::Changed && !thing.fields.is_empty() && thing.fields.iter().all(is_yes)
    };
    let how = match first.how {
        How::Changed if things.iter().all(is_completed) => "completed",
        _ if !is_same(|thing| format!("{:?}", thing.how)) && first.how == How::Changed => "changed",
        How::Added => "added",
        How::Changed => "changed",
        How::Deleted => "deleted",
    };
    let kind = &first.kind;
    let what = match (all, first.name.as_str()) {
        (1, "") => format!("the {kind}"),
        // Everybody knows who that is.
        (1, name) if kind == "person" && first.how == How::Changed => format!("the details of {name}"),
        (1, name) if kind == "person" => name.to_owned(),
        (1, name) => format!("the {kind} {name}"),
        _ if is_same(|thing| thing.kind.clone()) => many(all, kind, &several(kind)),
        (_, name) => format!("the {kind} {name} and {} more", all - 1),
    };
    format!("{who} {how} {what}").into()
}

/// Such as `entries` for `entry`.
fn several(kind: &str) -> String {
    match kind.strip_suffix('y') {
        _ if kind == "person" => "people".into(),
        Some(rest) if !rest.ends_with(['a', 'e', 'o', 'u']) => format!("{rest}ies"),
        _ if kind.ends_with(['s', 'x']) || kind.ends_with("ch") => format!("{kind}es"),
        _ => format!("{kind}s"),
    }
}

impl Render for Activity {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choose = cx.listener(|this, index: &usize, _, cx| {
            (this.filter, this.parts) = (FILTERS[*index].0, 1);
            this.load(cx);
            cx.notify();
        });
        let filters = Segmented::of(
            "filter",
            FILTERS.map(|(_, name)| name.into()).to_vec(),
            FILTERS.iter().position(|(filter, _)| *filter == self.filter).unwrap_or(0),
            move |index, window, cx| choose(&index, window, cx),
        );
        let areas = (!self.is_part).then(|| {
            let choose = cx.listener(|this, index: &usize, _, cx| {
                (this.area, this.parts) = (index.checked_sub(1).map(|index| Area::ALL[index]), 1);
                this.load(cx);
                cx.notify();
            });
            let options = std::iter::once("All apps").chain(Area::ALL.map(Area::name)).map(Picked::from).collect();
            let chosen = self.area.and_then(|area| Area::ALL.iter().position(|one| *one == area));
            Choice::new("area", options, Some(chosen.map_or(0, |index| index + 1)))
                .on_pick(move |index, window, cx| choose(&index, window, cx))
        });
        let list = match self.all.ready().cloned() {
            Some(all) => self.list(&all, cx),
            None => self.all.show(cx, |_| div().into_any_element()),
        };
        let said = self.said.clone().map(|(tone, words)| Notice::new(tone, words));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(filters)
                    .children(areas),
            )
            .child(smooth("said").in_gap(px(16.)).children(said))
            .child(list);
        if self.is_part {
            return body.into_any_element();
        }
        let about =
            "What people, the assistant and the hub did in the last 30 days, and what was sent outside your home.";
        page(ACTIVITY.id, ACTIVITY.name, about, body, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn thing(kind: &str, name: &str, how: How) -> ChangedThing {
        ChangedThing { id: None, kind: kind.into(), name: name.into(), how, fields: vec![] }
    }

    fn change(things: Vec<ChangedThing>) -> Change {
        Change {
            id: Uuid::nil(),
            at: Timestamp::UNIX_EPOCH,
            by: Some(Person { id: Uuid::nil(), name: "Anna".into() }),
            by_assistant: false,
            home: None,
            audience: Audience::Home,
            things,
            more: 0,
            undone: None,
            can_undo: true,
        }
    }

    #[test]
    fn it_is_said_the_way_people_say_it() {
        let said = |change: &Change| sentence(change, None, "The assistant").to_string();
        let mut one = change(vec![thing("event", "Dentist", How::Added)]);
        assert_eq!(said(&one), "Anna added the event Dentist");
        assert_eq!(sentence(&one, Some(Uuid::nil()), ""), "You added the event Dentist");
        one.by_assistant = true;
        assert_eq!(said(&one), "The assistant added the event Dentist");
        let done = Field { name: "Completed".into(), was: None, became: Some(Said::Text("Yes".into())) };
        let task = ChangedThing { fields: vec![done], ..thing("task", "Milk", How::Changed) };
        assert_eq!(said(&change(vec![task.clone()])), "Anna completed the task Milk");
        assert_eq!(said(&change(vec![task.clone(), task])), "Anna completed 2 tasks");
        let list = [thing("list", "Groceries", How::Deleted), thing("task", "Milk", How::Deleted)];
        assert_eq!(said(&change(list.to_vec())), "Anna deleted the list Groceries and 1 more");
        assert_eq!(said(&change(vec![thing("person", "Leo", How::Changed)])), "Anna changed the details of Leo");
        assert_eq!(said(&change(vec![thing("app menu", "", How::Changed)])), "Anna changed the app menu");
        let theirs =
            Change { by: None, home: Some("The Hansens".into()), ..change(vec![thing("event", "Hike", How::Added)]) };
        assert_eq!(said(&theirs), "The Hansens added the event Hike");
        assert_eq!(
            did("You", "Shared the album Summer with The Hansens"),
            "You shared the album Summer with The Hansens"
        );
    }
}
