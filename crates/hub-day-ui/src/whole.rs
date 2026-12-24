//! Everybody's day, and everything that needs somebody. Home unfolds it, and it can have a window of its own.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, Entity, EventEmitter, FontWeight, Pixels, Task, Window, div, px,
};
use hub_app::{Account, Loaded, can_undo, online, show};
use hub_calendar_ui::{Everybody, Plan, day as day_in_words};
use hub_client::protocol::notices::{NOTICES, NoticeKind, WantNotices};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Picked, StyledText, menu, smooth};
use jiff::{ToSpan, ZonedDateTime, civil::Date};

use crate::{DAY, Today, board::Board, matters::Columns};

/// The calendar is known so many days ahead.
const AHEAD: i32 = 59;
/// So much room for each column of notices, or more.
const COLUMN: Pixels = px(390.);
const A_FRAME: Duration = Duration::from_millis(16);
/// Longer than something takes to close.
const CLOSES: Duration = Duration::from_millis(220);

pub struct Whole {
    today: Entity<Today>,
    everybody: Entity<Everybody>,
    /// The sorts of things that somebody has had an opinion about.
    kinds: Loaded<Vec<NoticeKind>>,
    columns: Columns,
    /// While something in the columns opens or closes.
    moves: Option<Task<()>>,
    /// Another day than the one that matters now.
    day: Option<Date>,
    width: Pixels,
    /// On Home it can be folded again, and opened in a window.
    is_on_home: bool,
}

/// Somebody has seen enough.
pub struct Folded;

impl EventEmitter<Folded> for Whole {}

impl Whole {
    pub fn new(is_on_home: bool, cx: &mut Context<Self>) -> Self {
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        const KINDS: &[&str] = &[NOTICES, "notice_kinds"];
        Loaded::follow(cx, KINDS, |this: &mut Self| &mut this.kinds, async |session| session.notice_kinds().await);
        let everybody = today.read(cx).everybody.clone();
        Self {
            today,
            everybody,
            kinds: Loaded::Loading,
            columns: Columns::default(),
            moves: None,
            day: None,
            width: px(0.),
            is_on_home,
        }
    }

    /// How much room there is from left to right.
    pub fn set_width(&mut self, width: Pixels) {
        self.width = width;
    }

    /// Goes back to the day that matters now.
    pub fn begin_again(&mut self, cx: &mut Context<Self>) {
        self.day = None;
        cx.notify();
    }

    fn date(&self, cx: &App) -> Date {
        self.day.unwrap_or_else(|| self.today.read(cx).date())
    }

    fn go(&mut self, days: i32, cx: &mut Context<Self>) {
        let now = ZonedDateTime::now().date();
        let day = self.date(cx).saturating_add(days.days());
        self.day = Some(day.clamp(now, now.saturating_add(AHEAD.days())));
        cx.notify();
    }

    fn head(&self, plans: &[Plan], cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let (day, now) = (self.date(cx), ZonedDateTime::now().date());
        let name = day_in_words(day, now);
        let date = day.strftime("%A %-d %B").to_string();
        // Such as Christmas Eve, or somebody's birthday.
        let marks = plans.iter().filter(|plan| plan.is_mark).map(|plan| plan.occurrence.title.clone());
        let more: Vec<String> = Some(date).filter(|date| *date != name).into_iter().chain(marks.take(3)).collect();
        let turn = |id: &'static str, icon: Icon, name: &'static str, days: i32, is_over: bool| {
            Button::icon_only(id, icon, name)
                .disabled(is_over)
                .on_click(cx.listener(move |this, _, _, cx| this.go(days, cx)))
        };
        let tools = div()
            .flex()
            .flex_none()
            .items_center()
            .child(turn("earlier", Icon::ChevronLeft, "The day before", -1, day <= now))
            .child(turn("later", Icon::ChevronRight, "The next day", 1, day >= now.saturating_add(AHEAD.days())))
            .when(self.is_on_home, |this| {
                this.child(Button::icon_only("apart", Icon::Window, "Open in a window of its own").on_click(
                    cx.listener(|_, _, _, cx| {
                        show(DAY.thing(), cx);
                        cx.emit(Folded);
                    }),
                ))
                .child(
                    Button::icon_only("fold", Icon::ChevronDown, "Fold")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Folded))),
                )
            });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(px(10.))
                    .child(div().flex_none().heading(&style, px(21.)).child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_body(&style)
                            .text_color(c.text_secondary)
                            .child(more.join("  ·  ")),
                    ),
            )
            .child(tools)
    }

    /// Lets somebody hear again of what they once did not want to hear of.
    fn quiet(&self, cx: &App) -> Option<AnyElement> {
        let quiet: Vec<NoticeKind> = self.kinds.ready()?.iter().filter(|kind| !kind.wanted).cloned().collect();
        let count = quiet.len();
        let words = match count {
            0 => return None,
            1 => "One sort of thing you don't hear of".to_owned(),
            count => format!("{count} sorts of things you don't hear of"),
        };
        let choices = quiet.iter().map(|kind| Picked::from(format!("Tell me again: {}", kind.example))).collect();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let want = |wanted| WantNotices { kind: quiet[index].kind.clone(), wanted, because: None };
            let (yes, no) = (want(true), want(false));
            let session = Account::session(cx);
            let call = online(cx, async move { session.want_notices(&yes).await });
            cx.spawn(async move |cx| {
                if call.await.is_ok() {
                    cx.update(|cx| can_undo(move |session| async move { session.want_notices(&no).await }, cx));
                }
            })
            .detach();
        };
        let button = Button::new("quiet-button", words).kind(Kind::Subtle).small().opens_menu();
        let style = cx.style();
        let menu = menu("quiet", button, Anchor::TopLeft, choices, pick);
        Some(div().flex().text_color(style.colors.text_secondary).child(menu).into_any_element())
    }
}

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let day = self.date(cx);
        let plans = self.everybody.read(cx).on(day, cx);
        let people = self.everybody.read(cx).people(cx);
        let head = self.head(plans.as_deref().unwrap_or_default(), cx);
        let today = self.today.read(cx);
        let board = plans.map(|plans| {
            let board = Board {
                everybody: &self.everybody,
                day,
                now: &now,
                people: &people,
                plans: &plans,
                forecast: today.forecast(),
                light: today.light(day, cx),
                width: self.width.as_f32(),
            };
            board.draw(cx)
        });
        let count = ((self.width / COLUMN) as usize).clamp(1, 3);
        if self.columns.take(&self.today.read(cx).notices(), count) {
            self.moves = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(A_FRAME).await;
                let _ = this.update(cx, |this, cx| {
                    this.columns.come_in();
                    cx.notify();
                });
                cx.background_executor().timer(CLOSES).await;
                let _ = this.update(cx, |this, cx| {
                    this.columns.clear();
                    cx.notify();
                });
            }));
        }
        let notices = self.columns.draw(&self.today, cx).map(|list| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .pt(px(14.))
                .child(div().text_caption(&style).font_weight(FontWeight::SEMIBOLD).child("For you to look at"))
                .child(list)
        });
        div()
            .flex()
            .flex_col()
            .w(self.width)
            .child(head)
            .child(div().pt(px(10.)).child(smooth("board").children(board)))
            .child(smooth("notices").children(notices))
            .child(smooth("quiet").children(self.quiet(cx).map(|quiet| div().pt(px(8.)).child(quiet))))
    }
}
