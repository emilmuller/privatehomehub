//! Who changed what in the last 30 days, whether it was a person or the assistant, with the way back.

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, ElementId, SharedString, Window, div, px};
use hub_app::{
    Account, HomeAssistant, Loaded, Section, failure, on_change, online, seen_by,
    words::{capital, many},
};
use hub_chat_ui::days::day_name;
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        changes::{CHANGES as TOPIC, Change, ChangedThing, Changes, Field, How, Said},
    },
};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Kind, Notice, Segmented, StyledText, Tone, page, smooth};
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

pub const CHANGES: Section =
    Section::new("recent-changes", "Recent changes", Icon::History, |_, cx| cx.new(RecentChanges::new).into())
        .setting();

/// Fields that stand under the title. All of them are there after a click.
const FEW: usize = 2;

struct RecentChanges {
    all: Loaded<Changes>,
    /// How many parts of the list somebody has asked for.
    parts: usize,
    is_loading: bool,
    /// It has changed again while it was loading.
    is_old: bool,
    only_assistant: bool,
    open: HashSet<Uuid>,
    /// The one that the hub is undoing or doing again.
    busy: Option<Uuid>,
    said: Option<(Tone, SharedString)>,
}

impl RecentChanges {
    fn new(cx: &mut Context<Self>) -> Self {
        on_change(cx, &[TOPIC], |this: &mut Self, cx| this.load(cx));
        let mut this = Self {
            all: Loaded::Loading,
            parts: 1,
            is_loading: false,
            is_old: false,
            only_assistant: false,
            open: HashSet::new(),
            busy: None,
            said: None,
        };
        this.load(cx);
        this
    }

    /// Everything that is shown, because an old one can be undone at any moment.
    fn load(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_loading, true) {
            self.is_old = true;
            return;
        }
        let (session, parts) = (Account::session(cx), self.parts);
        let answer = online(cx, async move { fetch(session, parts).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_loading = false;
                match answer {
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

    fn turn_back(&mut self, id: Uuid, again: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        (self.busy, self.said) = (Some(id), None);
        let session = Account::session(cx);
        let answer =
            online(
                cx,
                async move { if again { session.redo_change(id).await } else { session.undo_change(id).await } },
            );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.said = match answer {
                    Ok(reverted) if reverted.stayed > 0 => {
                        let words = "Parts of it stayed, because someone has changed them since.";
                        Some((Tone::Info, words.into()))
                    }
                    Ok(_) => None,
                    Err(error) => Some((Tone::Critical, failure(&error, cx))),
                };
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list(&self, all: &Changes, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let zone = TimeZone::system();
        let today = ZonedDateTime::now().date();
        let mut days: Vec<(Date, Vec<&Change>)> = Vec::new();
        for change in all.changes.iter().filter(|change| change.by_assistant || !self.only_assistant) {
            let day = zone.to_datetime(change.at).date();
            match days.last_mut() {
                Some((last, changes)) if *last == day => changes.push(change),
                _ => days.push((day, vec![change])),
            }
        }
        if days.is_empty() {
            let words = match self.only_assistant {
                true => "No changes by the assistant in the last 30 days",
                false => "No changes in the last 30 days",
            };
            return div().text_body(&style).text_color(style.colors.text_secondary).child(words).into_any_element();
        }
        let days = days.into_iter().map(|(day, changes)| {
            let rows = changes.iter().enumerate().map(|(index, change)| self.change(change, index == 0, &zone, cx));
            let rows: Vec<_> = rows.collect();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_strong(&style).child(day_name(day, today)))
                .child(Card::new().flush().child(div().flex().flex_col().children(rows)))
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

    fn change(&self, change: &Change, first: bool, zone: &TimeZone, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = change.id;
        let me = Some(cx.global::<Account>().me.person.id);
        let is_undone = change.undone.is_some();
        let is_long = change.things.len() > 1 || change.things.iter().any(|thing| thing.fields.len() > FEW);
        let is_open = is_long && self.open.contains(&id);
        let front = match &change.by {
            Some(by) if !change.by_assistant => Avatar::new(by.name.clone()).of(by.id).size(px(30.)).into_any_element(),
            None if !change.by_assistant => {
                Icon::Named("homes").size(px(26.)).text_color(c.accent_text).into_any_element()
            }
            _ => HomeAssistant::face("assistant", px(30.), cx).into_any_element(),
        };
        let mut caption = vec![zone.to_datetime(change.at).strftime("%H:%M").to_string()];
        if let Some(by) = change.by.as_ref().filter(|by| change.by_assistant && Some(by.id) != me) {
            caption.push(format!("For {}", by.name));
        }
        if change.audience != Audience::Home {
            caption.push(seen_by(change.audience, cx).to_string());
        }
        if let [only] = &change.things[..] {
            caption.extend(only.fields.iter().filter(|field| !is_done(field)).take(FEW).map(told));
        }
        if let Some(undone) = &change.undone {
            let by = undone.by.as_ref().filter(|by| Some(by.id) != me);
            caption.push(by.map_or_else(|| "Undone".into(), |by| format!("Undone by {}", by.name)));
        }
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_body(&style).when(is_undone, |this| this.text_color(c.text_secondary)).child(sentence(
                change,
                me,
                &HomeAssistant::begins(cx),
            )))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(caption.join(" · ")));
        let turn = change.can_undo.then(|| {
            let (words, icon) = if is_undone { ("Redo", Icon::Refresh) } else { ("Undo", Icon::Undo) };
            Button::new("turn", words)
                .icon(icon)
                .kind(Kind::Subtle)
                .busy(self.busy == Some(id))
                .on_click(cx.listener(move |this, _, _, cx| this.turn_back(id, is_undone, cx)))
        });
        let arrow = is_long.then(|| {
            (if is_open { Icon::ChevronDown } else { Icon::ChevronRight }).size(px(14.)).text_color(c.text_tertiary)
        });
        let row = div()
            .id("change")
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(52.))
            .px(px(14.))
            .py(px(7.))
            .when(is_long, |this| {
                this.role(gpui_kit::Role::Button).aria_expanded(is_open).hover(|this| this.bg(c.subtle_hover)).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&id) {
                            this.open.insert(id);
                        }
                        cx.notify();
                    }),
                )
            })
            .child(div().w(px(30.)).flex().justify_center().child(front))
            .child(words)
            .children(turn)
            .child(div().w(px(14.)).children(arrow));
        let details = is_open.then(|| details(change, cx));
        div()
            .id(ElementId::Uuid(id))
            .when(!first, |this| this.border_t_1().border_color(c.divider))
            .child(row)
            .child(smooth("details").children(details))
            .into_any_element()
    }
}

async fn fetch(session: Session, parts: usize) -> Result<Changes, Error> {
    let mut all = Changes::default();
    for _ in 0..parts {
        let part = session.recent_changes(all.next).await?;
        all.changes.extend(part.changes);
        all.next = part.next;
        if all.next.is_none() {
            break;
        }
    }
    Ok(all)
}

/// Everything about it, one thing under the other.
fn details(change: &Change, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let things = change.things.iter().map(|thing| {
        let how = match thing.how {
            How::Added => "Added",
            How::Changed => "Changed",
            How::Deleted => "Deleted",
        };
        let name = if thing.name.is_empty() { capital(&thing.kind) } else { thing.name.clone() };
        let fields =
            thing.fields.iter().map(|field| div().text_caption(&style).text_color(c.text_secondary).child(told(field)));
        div()
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().text_body(&style).child(name))
                    .child(div().text_caption(&style).text_color(c.text_tertiary).pt(px(2.)).child(how)),
            )
            .children(fields)
    });
    let things: Vec<_> = things.collect();
    let more = (change.more > 0)
        .then(|| div().text_caption(&style).text_color(c.text_secondary).child(format!("And {} more", change.more)));
    div().pl(px(56.)).pr(px(14.)).pt(px(4.)).pb(px(12.)).flex().flex_col().gap(px(8.)).children(things).children(more)
}

/// Whether it only says that something is done, which the title says already.
fn is_done(field: &Field) -> bool {
    field.name == "Completed"
}

/// Such as `Start: 6 January at 14:15 → 7 January at 10:00`.
fn told(field: &Field) -> String {
    let said = |said: &Said| match said {
        Said::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Said::Day(day) => day.strftime("%-d %B %Y").to_string(),
        Said::Time(time) => time.strftime("%-d %B at %H:%M").to_string(),
    };
    let name = &field.name;
    match (&field.was, &field.became) {
        (Some(was), Some(became)) => format!("{name}: {} → {}", said(was), said(became)),
        (None, Some(became)) => format!("{name}: {}", said(became)),
        (Some(was), None) => format!("{name}: {} (removed)", said(was)),
        (None, None) => format!("{name} changed"),
    }
}

/// Such as `Anna moved the event Dentist` or `You completed 3 tasks`.
fn sentence(change: &Change, me: Option<Uuid>, assistant: &str) -> SharedString {
    let who = match &change.by {
        _ if change.by_assistant => assistant,
        Some(by) if Some(by.id) == me => "You",
        Some(by) => &by.name,
        None => "Someone in another home",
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

impl Render for RecentChanges {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choose = cx.listener(|this, index: &usize, _, cx| {
            this.only_assistant = *index == 1;
            cx.notify();
        });
        let whose = Segmented::new(
            "whose",
            &["Everyone", "Assistant"],
            usize::from(self.only_assistant),
            move |index, window, cx| choose(&index, window, cx),
        );
        let is_anything_there = self.all.ready().is_some_and(|all| !all.changes.is_empty());
        let list = match self.all.ready().cloned() {
            Some(all) => self.list(&all, cx),
            None => self.all.show(cx, |_| div().into_any_element()),
        };
        let said = self.said.clone().map(|(tone, words)| Notice::new(tone, words));
        let about = "What people and the assistant changed in the last 30 days. Deleted files and photos are in the \
                     trash, and wiki pages have their own version history.";
        page(
            CHANGES.id,
            CHANGES.name,
            about,
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .children(is_anything_there.then(|| div().flex().child(whose)))
                .child(smooth("said").in_gap(px(16.)).children(said))
                .child(list),
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Person;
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
    }
}
