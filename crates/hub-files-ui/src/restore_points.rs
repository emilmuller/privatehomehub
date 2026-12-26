//! Earlier versions of everything the AI may change, as a part of the page about storage and backup.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, failure, online,
    words::{ago, capital, size},
};
use hub_client::{
    Error, Session,
    protocol::{RestorePoint, RestorePointReason},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, DetailRows, Details, Field, Icon, Kind, LineAbove, Notice, StyledText, Sure,
    Tone, heading, in_order, row, smooth, wide,
};
use uuid::Uuid;

/// So many are listed before somebody asks for the rest.
const LATEST: usize = 4;

/// What the hub is doing.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Create,
    /// Goes back to this one, or deletes it.
    With(Uuid),
}

/// Copies of everything the AI may change, to go back to when it made a mistake.
pub struct RestorePoints {
    points: Loaded<Vec<RestorePoint>>,
    label: Entity<InputState>,
    doing: Option<Doing>,
    shows_all: bool,
    outcome: Option<(Tone, SharedString)>,
}

impl RestorePoints {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["restore_points"],
            |this: &mut Self| &mut this.points,
            |session| async move { session.restore_points().await },
        );
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("Name (optional)"));
        cx.subscribe_in(&label, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.create(window, cx);
            }
        })
        .detach();
        Self { points: Loaded::Loading, label, doing: None, shows_all: false, outcome: None }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.label.read(cx).value().trim().to_owned();
        let label = if label.is_empty() { "Manual restore point".to_owned() } else { label };
        self.label.update(cx, |state, cx| state.set_value("", window, cx));
        self.run(cx, Doing::Create, None, async move |session| session.create_restore_point(&label).await);
    }

    fn go_back(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let done = "Restored. The previous state was saved as a restore point.";
        self.run(cx, Doing::With(id), Some(done), async move |session| session.go_back_to(id).await);
    }

    fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.run(cx, Doing::With(id), None, async move |session| session.delete_restore_point(id).await);
    }

    fn run<F, T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        doing: Doing,
        done: Option<&'static str>,
        call: impl FnOnce(Session) -> F,
    ) where
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        if self.doing.is_some() {
            return;
        }
        self.doing = Some(doing);
        self.outcome = None;
        let session = Account::session(cx);
        let call = call(session.clone());
        // The list changes in the same moment in which the button is ready again.
        let call = online(cx, async move {
            call.await?;
            Ok::<_, Error>(session.restore_points().await.ok())
        });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.doing = None;
                this.outcome = match answer {
                    Ok(points) => {
                        if let Some(points) = points {
                            this.points = Loaded::Ready(points);
                        }
                        done.map(|done| (Tone::Success, done.into()))
                    }
                    Err(error) => Some((Tone::Critical, failure(&error, cx))),
                };
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn point(&self, point: &RestorePoint, first: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let id = point.id;
        let (icon, title) = match point.reason {
            RestorePointReason::Automatic => (Icon::Refresh, "Automatic".to_owned()),
            _ => (Icon::History, point.label.clone()),
        };
        let text = format!("{}, {}", capital(&ago(point.created_at)), size(point.size_bytes));
        let front = icon.size(px(20.)).text_color(style.colors.text_secondary);
        // The hub deletes its own ones when they are old.
        let is_mine = matches!(point.reason, RestorePointReason::Manual | RestorePointReason::BeforeRestore);
        let delete = is_mine.then(|| {
            let title = format!("Delete “{}”?", point.label);
            Button::icon_only(SharedString::from(format!("delete-{id}")), Icon::Delete, "Delete")
                .disabled(self.doing.is_some())
                .on_click(cx.listener(move |_, _, window, cx| {
                    let then = Sure::then(move |this: &mut Self, _, cx| this.delete(id, cx), window, cx);
                    let words = "You can't go back to this version anymore.";
                    Sure::lose(title.clone(), words, "Delete", then, window, cx);
                }))
                .into_any_element()
        });
        let when = ago(point.created_at);
        let restore = Button::new(SharedString::from(id.to_string()), "Restore")
            .icon(Icon::Undo)
            .busy(self.doing == Some(Doing::With(id)))
            .disabled(self.doing.is_some())
            .on_click(cx.listener(move |_, _, window, cx| {
                let then = Sure::then(move |this: &mut Self, _, cx| this.go_back(id, cx), window, cx);
                let title = format!("Restore the version from {when}?");
                let words = "Changes made since then will be lost. You can undo this.";
                Sure::ask(title, words, "Restore", "Cancel", then, window, cx);
            }));
        row(front, title, text, delete.into_iter().chain([restore.into_any_element()]).collect(), first, cx)
    }
}

impl Render for RestorePoints {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let list = match &self.points {
            Loaded::Ready(points) if points.is_empty() => div()
                .px(CARD_EDGE)
                .py(px(12.))
                .line_above(&style)
                .text_note(&style)
                .child("No restore points yet. One is created automatically every day.")
                .into_any_element(),
            Loaded::Ready(points) => {
                let count = if self.shows_all { points.len() } else { points.len().min(LATEST) };
                let rest = points.len() - count;
                let rows = points[..count].iter().map(|point| (point.id, self.point(point, false, cx)));
                let rows = in_order("points", px(0.), rows.collect::<Vec<_>>());
                let more = (rest > 0).then(|| {
                    let more = Button::new("all-points", format!("Show {rest} more")).kind(Kind::Subtle);
                    let more = more.icon(Icon::ChevronDown).on_click(cx.listener(|this, _, _, cx| {
                        this.shows_all = true;
                        cx.notify();
                    }));
                    div().flex().px(px(4.)).py(px(6.)).line_above(&style).child(more)
                });
                div().flex().flex_col().child(rows).children(more).into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let text = "Take calendars, lists and people back to an earlier version. Messages, photos, files and mail \
                    aren't affected.";
        let icon = Icon::Add.size(px(20.)).text_color(style.colors.text_secondary);
        let name = Field::new(&self.label, "Name").bare().disabled(self.doing.is_some());
        let create = Button::new("create", "Create")
            .busy(self.doing == Some(Doing::Create))
            .disabled(matches!(self.doing, Some(Doing::With(_))))
            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let actions = vec![div().w(wide(190.)).child(name).into_any_element(), create.into_any_element()];
        let new = row(icon, "New restore point", "To go back to how it is now.", actions, true, cx);
        let details = DetailRows::new()
            .lines("Schedule", ["Every day, and before the assistant makes a change that's hard to undo"])
            .lines(
                "Kept",
                [
                    "The last 14 daily restore points",
                    "The last 20 from before a change by the assistant",
                    "The ones you create, until you delete them",
                ],
            )
            .lines("Location", ["On the hub, and in every backup"]);
        let outcome = self.outcome.clone().map(|(tone, words)| Notice::new(tone, words));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .pt(px(12.))
            .child(smooth("outcome").in_gap(px(10.)).children(outcome))
            .child(heading("Restore points", text, cx))
            .child(Card::new().flush().child(new).child(list).child(Details::new("details", details)))
    }
}
