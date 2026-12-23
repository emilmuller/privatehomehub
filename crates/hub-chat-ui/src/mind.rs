//! What the AI does by itself, what it knows and what it may do. People can see all of it and change it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Pixels, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, failure, online,
    words::{ago, capital},
};
use hub_client::{
    Error,
    protocol::ai::{
        Memory, Page, PageGoBack, PageKind, PageName, PageVersion, Permission, Schedule, ScheduleChange, Watch, When,
    },
};
use hub_ui::{ActiveStyle, Button, Card, Field, Icon, Kind, Notice, Segmented, Style, StyledText, Tone, row, switch};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{look, transcript::WIDTH};

pub struct Mind {
    part: usize,
    schedules: Loaded<Vec<Schedule>>,
    pages: Loaded<Vec<Page>>,
    memories: Loaded<Vec<Memory>>,
    permissions: Loaded<Vec<Permission>>,
    /// The schedule that shows its details.
    opened: Option<Uuid>,
    page: Option<Open>,
    new_memory: Entity<InputState>,
    trouble: Option<gpui_kit::SharedString>,
    _typing: Subscription,
}

/// The page somebody reads.
struct Open {
    name: PageName,
    text: Entity<TextViewState>,
    history: Loaded<Vec<PageVersion>>,
}

pub enum Wish {
    /// Show this conversation.
    Conversation(Uuid),
}

impl EventEmitter<Wish> for Mind {}

const PARTS: [&str; 3] = ["On its own", "What it knows", "What it may do"];

impl Mind {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_memory = cx.new(|cx| InputState::new(window, cx).placeholder("Something it should remember"));
        let typing = cx.subscribe_in(&new_memory, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.remember(window, cx);
            }
        });
        let mut this = Self {
            part: 0,
            schedules: Loaded::Loading,
            pages: Loaded::Loading,
            memories: Loaded::Loading,
            permissions: Loaded::Loading,
            opened: None,
            page: None,
            new_memory,
            trouble: None,
            _typing: typing,
        };
        this.load(cx);
        this
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_schedules(cx);
        self.load_pages(cx);
        self.load_memories(cx);
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.permissions, async move { ai.permissions().await });
    }

    pub fn load_schedules(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.schedules, async move { ai.schedules().await });
    }

    pub fn load_memories(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.memories, async move { ai.memories().await });
    }

    pub fn load_pages(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.pages().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(pages) => {
                        this.pages = Loaded::Ready(pages);
                        // The AI may have changed the one that is being read.
                        if let Some(name) = this.page.take().map(|open| open.name) {
                            this.read(name, cx);
                        }
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.pages.ready().is_none() {
                            this.pages = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                if this.trouble.is_some() {
                    // What was shown ahead of the hub may not be true.
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn turn(&mut self, id: Uuid, enabled: bool, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.schedules
            && let Some(schedule) = all.iter_mut().find(|schedule| schedule.id == id)
        {
            schedule.enabled = enabled;
        }
        let ai = Account::session(cx).ai();
        let change = ScheduleChange { enabled: Some(enabled), ..Default::default() };
        self.ask(async move { ai.change_schedule(id, &change).await.map(drop) }, cx);
    }

    fn remove_schedule(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.schedules {
            all.retain(|schedule| schedule.id != id);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.remove_schedule(id).await }, cx);
    }

    fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new_memory.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.new_memory.update(cx, |state, cx| state.set_value("", window, cx));
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.add_memory(&text).await.map(drop) }, cx);
    }

    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.memories {
            all.retain(|memory| memory.id != id);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.forget(id).await }, cx);
    }

    fn take(&mut self, key: String, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.permissions {
            all.retain(|permission| permission.key != key);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_permission(&key).await }, cx);
    }

    fn find(&self, name: &PageName) -> Option<&Page> {
        self.pages.ready()?.iter().find(|page| page.name == *name)
    }

    fn read(&mut self, name: PageName, cx: &mut Context<Self>) {
        let Some(page) = self.find(&name) else {
            self.page = None;
            return;
        };
        let words = plain_links(&page.text);
        let text = cx.new(|cx| TextViewState::markdown(&words, cx));
        self.page = Some(Open { name: name.clone(), text, history: Loaded::Loading });
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { (ai.page_history(&name).await, name) });
        cx.spawn(async move |this, cx| {
            let (answer, name) = answer.await;
            this.update(cx, |this, cx| {
                let history = match answer {
                    Ok(history) => Loaded::Ready(history),
                    Err(error) => Loaded::Failed(failure(&error, cx)),
                };
                if let Some(open) = this.page.as_mut().filter(|open| open.name == name) {
                    open.history = history;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn trouble(&self) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        Some(Notice::new(Tone::Caution, "That did not work").text(words).into_any_element())
    }

    fn on_its_own(&self, cx: &Context<Self>) -> AnyElement {
        self.schedules.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Clock,
                    "Nothing planned yet",
                    "Ask it to remind you of something, to look at a website every day, or to tell you when something \
                     changes. It works on the hub, also while your computer is off.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, schedule)| self.schedule(schedule, (index, all.len()), cx));
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }

    fn schedule(&self, schedule: &Schedule, (index, count): (usize, usize), cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, conversation) = (schedule.id, schedule.conversation);
        let number = id.as_u64_pair().1;
        let is_open = self.opened == Some(id);
        let icon = if schedule.watches.is_some() { Icon::Eye } else { Icon::Clock };
        let color = if schedule.enabled { c.accent_text } else { c.text_disabled };
        let this = cx.weak_entity();
        let turn = switch(("turn", number), "", schedule.enabled, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn(id, on, cx));
        });
        // Turning it on and off does not open it.
        let turn = div().id(("around", number)).on_click(|_, _, cx| cx.stop_propagation()).child(turn);
        let line = row(
            icon.size(px(20.)).text_color(color),
            schedule.title.clone(),
            when(schedule, Timestamp::now()),
            vec![turn.into_any_element()],
            index == 0,
            cx,
        );
        let details = || {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pt(px(4.))
                .pl(px(56.))
                .pr(px(20.))
                .pb(px(18.))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .line_height(px(21.))
                        .child(schedule.instructions.clone()),
                )
                .children(schedule.problem.clone().map(|problem| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_caption(&style)
                        .child(Icon::Warning.size(px(14.)).text_color(c.caution))
                        .child(div().flex_1().min_w_0().child(problem))
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new(("conversation", number), "Open the conversation")
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Conversation(conversation)))),
                        )
                        .child(
                            Button::new(("remove", number), "Remove")
                                .kind(Kind::Danger)
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_schedule(id, cx))),
                        )
                        .child(div().flex_1())
                        .children(schedule.last_at.map(|at| {
                            div()
                                .text_caption(&style)
                                .text_color(c.text_tertiary)
                                .child(format!("Last worked on it {}", ago(at)))
                        })),
                )
        };
        div()
            .child(
                div()
                    .id(("schedule", number))
                    .cursor_pointer()
                    .map(|this| edges(this, index == 0, index + 1 == count && !is_open, &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.opened = (this.opened != Some(id)).then_some(id);
                        cx.notify();
                    }))
                    .child(line),
            )
            .when(is_open, |this| this.child(details()))
            .into_any_element()
    }

    fn knowledge(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let pages = self.pages.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Book,
                    "No notes yet",
                    "While it helps you, it writes down what it learns about your home and how it does things best.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, page)| {
                let icon = if page.kind == PageKind::Skill { Icon::Idea } else { Icon::Book };
                let name = page.name.clone();
                let whose = if name.shared { Icon::People } else { Icon::Lock };
                div()
                    .id(("page", index))
                    .cursor_pointer()
                    .map(|this| edges(this, index == 0, index + 1 == all.len(), &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.read(name.clone(), cx)))
                    .child(row(
                        icon.size(px(20.)).text_color(c.accent_text),
                        capital(&page.name.name),
                        page.about.clone(),
                        vec![
                            whose.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                            Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                        ],
                        index == 0,
                        cx,
                    ))
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let memories = self.memories.show(cx, |all| {
            let rows = all.iter().map(|memory| {
                let id = memory.id;
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(44.))
                    .pl(px(20.))
                    .pr(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.divider)
                    .child(div().flex_1().min_w_0().text_body(&style).line_height(px(20.)).child(memory.text.clone()))
                    .child(
                        Button::icon_only(("forget", id.as_u64_pair().1), Icon::Close, "Forget this")
                            .on_click(cx.listener(move |this, _, _, cx| this.forget(id, cx))),
                    )
            });
            let field = Field::new(&self.new_memory, "Something it should remember").bare();
            Card::new()
                .flush()
                .children(rows.collect::<Vec<_>>())
                .child(div().px(px(20.)).py(px(12.)).child(field))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Remembered about you", "Only you and your AI see this.", cx))
            .child(memories)
            .child(div().h(px(10.)))
            .child(heading("Its notes", "It writes, links and corrects them by itself, from what you do together.", cx))
            .child(pages)
            .into_any_element()
    }

    fn open_page(&self, open: &Open, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let page = self.find(&open.name)?;
        let whose = if page.name.shared { "For everybody at home" } else { "Only for you" };
        let about = format!("{whose} · Changed {}", ago(page.changed_at));
        let links = page.links.iter().filter_map(|link| {
            let found = self.pages.ready()?.iter().find(|other| other.name.name.eq_ignore_ascii_case(link))?;
            let name = found.name.clone();
            Some(
                Button::new(gpui_kit::SharedString::from(format!("link-{link}")), capital(link))
                    .icon(Icon::Book)
                    .on_click(cx.listener(move |this, _, _, cx| this.read(name.clone(), cx))),
            )
        });
        let links: Vec<_> = links.collect();
        let text = TextView::new(&open.text)
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(c.text);
        let removed = page.name.clone();
        let history = open.history.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, version)| {
                let to = PageGoBack { page: open.name.clone(), version: version.id };
                let actions = if index == 0 {
                    Vec::new()
                } else {
                    let back =
                        Button::new(("back", index), "Go back to this").on_click(cx.listener(move |this, _, _, cx| {
                            let (ai, to) = (Account::session(cx).ai(), to.clone());
                            this.ask(async move { ai.page_go_back(&to).await }, cx);
                        }));
                    vec![back.into_any_element()]
                };
                let why = if version.why.is_empty() { "Written" } else { &version.why };
                let front = Icon::History.size(px(18.)).text_color(c.text_tertiary);
                row(front, why.to_owned(), capital(&ago(version.page.changed_at)), actions, index == 0, cx)
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let page = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(Button::icon_only("all", Icon::Back, "All notes").on_click(cx.listener(|this, _, _, cx| {
                        this.page = None;
                        cx.notify();
                    })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_subtitle(&style).truncate().child(capital(&page.name.name)))
                            .child(div().text_caption(&style).child(about)),
                    )
                    .child(Button::new("remove-page", "Remove").kind(Kind::Danger).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let (ai, name) = (Account::session(cx).ai(), removed.clone());
                            this.page = None;
                            this.ask(async move { ai.remove_page(&name).await }, cx);
                        },
                    ))),
            )
            .child(Card::new().child(text))
            .when(!links.is_empty(), |this| this.child(div().flex().flex_wrap().gap(px(8.)).children(links)))
            .child(heading("How it came to this", "Every version is kept, also when it changes its mind.", cx))
            .child(history);
        Some(page.into_any_element())
    }

    fn allowed(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        self.permissions.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Shield,
                    "It asks every time",
                    "Before something of yours could leave your private space, it needs your permission. What you allow \
                     for good is listed here, and you can take it back.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, permission)| {
                let key = permission.key.clone();
                let take = Button::new(("take", index), "Ask me again")
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                row(
                    Icon::Shield.size(px(20.)).text_color(style.colors.accent_text),
                    permission.about.clone(),
                    format!("Allowed {}", ago(permission.created_at)),
                    vec![take.into_any_element()],
                    index == 0,
                    cx,
                )
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }
}

impl Render for Mind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let this = cx.weak_entity();
        let parts = Segmented::new("parts", &PARTS, self.part, move |part, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.part = part;
                this.page = None;
                this.trouble = None;
                cx.notify();
            });
        });
        let shown = match self.part {
            0 => self.on_its_own(cx),
            1 => {
                let open = self.page.as_ref().and_then(|open| self.open_page(open, cx));
                open.unwrap_or_else(|| self.knowledge(cx))
            }
            _ => self.allowed(cx),
        };
        div().id("mind").size_full().overflow_y_scroll().child(
            div().flex().justify_center().px(px(24.)).pb(px(48.)).child(
                div()
                    .w_full()
                    .max_w(px(WIDTH + 24.))
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().text_title(&style).child("Behind the scenes"))
                            .child(
                                div()
                                    .text_body(&style)
                                    .text_color(style.colors.text_secondary)
                                    .child("What your AI does, knows and may do. You can change all of it."),
                            ),
                    )
                    .child(div().flex().child(parts))
                    .children(self.trouble())
                    .child(shown),
            ),
        )
    }
}

/// The light under the pointer has the corners of the card, where the row touches them.
fn edges<E: Styled>(row: E, is_first: bool, is_last: bool, style: &Style) -> E {
    let round = |row: E, is_there: bool, with: fn(E, Pixels) -> E| {
        if is_there { with(row, style.metrics.card_radius) } else { row }
    };
    round(round(row, is_first, |row, radius| row.rounded_t(radius)), is_last, |row, radius| row.rounded_b(radius))
}

fn heading(title: &'static str, text: &'static str, cx: &Context<Mind>) -> impl IntoElement + use<> {
    let style = cx.style();
    div().child(div().text_strong(&style).child(title)).child(div().text_caption(&style).child(text))
}

fn nothing(icon: Icon, title: &'static str, text: &'static str, cx: &Context<Mind>) -> AnyElement {
    let style = cx.style();
    let words = div().flex().flex_col().items_center().gap(px(6.)).py(px(28.)).px(px(24.)).text_center();
    let words = words
        .child(icon.size(px(28.)).text_color(style.colors.accent_text).mb(px(6.)))
        .child(div().text_strong(&style).child(title))
        .child(div().max_w(px(460.)).text_body(&style).text_color(style.colors.text_secondary).child(text));
    Card::new().child(words).into_any_element()
}

/// `[[name]]` and `[[name|words]]` as emphasised words. What they lead to is listed under the text.
fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        let Some((link, more)) = after.split_once("]]") else {
            out.push_str("[[");
            rest = after;
            continue;
        };
        out.push_str(&format!("**{}**", link.rsplit('|').next().unwrap_or(link).trim()));
        rest = more;
    }
    out + rest
}

/// When it works, such as `Weekdays at 07:00 · Next on Thursday at 07:00`.
fn when(schedule: &Schedule, now: Timestamp) -> String {
    let zone = TimeZone::get(&schedule.time_zone).unwrap_or(TimeZone::system());
    let looks = match (&schedule.watches, &schedule.when) {
        (Some(Watch::Home(_) | Watch::Private(_)), When::EveryMinutes(_)) | (Some(_), When::EveryMinutes(..=10)) => {
            "As soon as it changes".into()
        }
        (_, when) => often(when),
    };
    let watches = schedule.watches.as_ref().map(|watch| match watch {
        Watch::WebPage(address) => {
            let host = address.split("//").nth(1).unwrap_or(address).split('/').next().unwrap_or_default();
            format!("Watches {}", host.trim_start_matches("www."))
        }
        Watch::Home(_) => "Watches your home".into(),
        Watch::Private(_) => "Watches something of yours".into(),
    });
    let next = if !schedule.enabled {
        Some("Paused".into())
    } else if schedule.watches.is_some() {
        None
    } else {
        schedule.next_at.map(|at| soon(at, now, &zone))
    };
    let next = match (&schedule.when, next) {
        (When::Once(_), Some(next)) => Some(capital(&next)),
        (_, Some(next)) if schedule.enabled => Some(format!("Next: {next}")),
        (_, next) => next,
    };
    [watches, Some(looks), next].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn soon(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (then, today) = (zone.to_datetime(at), zone.to_datetime(now).date());
    let time = hub_ui::region().time(then.time());
    let days = then.date().since(today).map_or(i32::MAX, |span| span.get_days());
    match days {
        ..=0 => format!("today at {time}"),
        1 => format!("tomorrow at {time}"),
        2..=6 => format!("on {} at {time}", then.strftime("%A")),
        _ => format!("on {} at {time}", then.strftime("%-d %B")),
    }
}

/// The usual ways to repeat something, in words. Empty when there are none for it, and for what happens only once.
fn often(when: &When) -> String {
    const DAYS: [(&str, &str); 7] = [
        ("SUN", "Sunday"),
        ("MON", "Monday"),
        ("TUE", "Tuesday"),
        ("WED", "Wednesday"),
        ("THU", "Thursday"),
        ("FRI", "Friday"),
        ("SAT", "Saturday"),
    ];
    let every = |minutes: u32| match minutes {
        1 => "Every minute".into(),
        60 => "Every hour".into(),
        1440 => "Every day".into(),
        minutes if minutes % 1440 == 0 => format!("Every {} days", minutes / 1440),
        minutes if minutes % 60 == 0 => format!("Every {} hours", minutes / 60),
        minutes => format!("Every {minutes} minutes"),
    };
    let rule = match when {
        When::Once(_) => return String::new(),
        When::EveryMinutes(minutes) => return every(*minutes),
        When::Cron(rule) => rule.to_uppercase(),
    };
    let parts: Vec<&str> = rule.split_whitespace().collect();
    let &[minute, hour, day, month, weekday] = parts.as_slice() else { return String::new() };
    if let ("*", "*", "*", "*", Some(Ok(minutes))) =
        (hour, day, month, weekday, minute.strip_prefix("*/").map(str::parse))
    {
        return every(minutes);
    }
    let (Ok(minute), "*") = (minute.parse::<i8>(), month) else { return String::new() };
    if (hour, day, weekday) == ("*", "*", "*") {
        return every(60);
    }
    let times: Option<Vec<String>> = hour
        .split(',')
        .map(|hour| Some(hub_ui::region().time(jiff::civil::Time::new(hour.parse().ok()?, minute, 0, 0).ok()?)))
        .collect();
    let Some(times) = times else { return String::new() };
    let name = |day: &str| {
        let number = day.parse::<usize>().ok().map(|day| day % 7);
        DAYS.iter()
            .enumerate()
            .find(|(index, (short, _))| number == Some(*index) || *short == day)
            .map(|(_, day)| day.1)
    };
    let days = match (day, weekday) {
        ("*", "*") => "Every day".into(),
        ("*", "1-5" | "MON-FRI") => "Every weekday".into(),
        ("*", "0,6" | "6,0" | "SAT,SUN" | "SUN,SAT" | "6-7" | "6,7") => "Every weekend".into(),
        ("*", days) => match days.split(',').map(name).collect::<Option<Vec<_>>>() {
            Some(names) => format!("Every {}", list(&names)),
            None => return String::new(),
        },
        (day, "*") if day.parse::<u8>().is_ok() => format!("On day {day} of every month"),
        _ => return String::new(),
    };
    format!("{days} at {}", list(&times))
}

/// Such as `Monday, Tuesday and Friday`.
fn list(words: &[impl AsRef<str>]) -> String {
    let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_become_words() {
        let time = |hour| hub_ui::region().time(jiff::civil::time(hour, 0, 0, 0));
        let cron = |rule: &str| often(&When::Cron(rule.into()));
        assert_eq!(cron("0 7 * * MON-FRI"), format!("Every weekday at {}", time(7)));
        assert_eq!(cron("0 8,20 * * *"), format!("Every day at {} and {}", time(8), time(20)));
        assert_eq!(cron("0 18 * * 1,thu,7"), format!("Every Monday, Thursday and Sunday at {}", time(18)));
        assert_eq!(cron("0 9 1 * *"), format!("On day 1 of every month at {}", time(9)));
        assert_eq!(cron("*/30 * * * *"), "Every 30 minutes");
        assert_eq!(cron("0 9 * 1-3 FRI#2"), "");
        assert_eq!(often(&When::EveryMinutes(180)), "Every 3 hours");
        assert_eq!(plain_links("The [[garden]] and [[Anna|her]] plants [["), "The **garden** and **her** plants [[");
    }
}
