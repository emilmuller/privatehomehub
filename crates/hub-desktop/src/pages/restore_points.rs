use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, Section, failure, online,
    words::{ago, capital, size},
};
use hub_client::{
    Error, Session,
    protocol::{RestorePoint, RestorePointReason},
};
use hub_ui::{ActiveStyle, Button, Card, Field, Icon, Notice, StyledText, Tone, page, row};
use uuid::Uuid;

pub const RESTORE_POINTS: Section = Section::new("restore-points", "Restore points", Icon::Clock, |window, cx| {
    cx.new(|cx| RestorePoints::new(window, cx)).into()
})
.for_owners()
.setting();

/// Copies of everything the AI may change, to go back to when it made a mistake.
pub struct RestorePoints {
    points: Loaded<Vec<RestorePoint>>,
    label: Entity<InputState>,
    busy: bool,
    /// The point somebody wants to go back to, until they are sure.
    asking: Option<Uuid>,
    outcome: Option<(Tone, SharedString)>,
}

impl RestorePoints {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[],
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
        Self { points: Loaded::Loading, label, busy: false, asking: None, outcome: None }
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.label.read(cx).value().trim().to_owned();
        let label = if label.is_empty() { "Manual restore point".to_owned() } else { label };
        self.label.update(cx, |state, cx| state.set_value("", window, cx));
        // It shows up in the list.
        self.run(cx, None, async move |session| session.create_restore_point(&label).await);
    }

    fn go_back(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.asking = None;
        let done = "Restored. The previous state was saved as a restore point.";
        self.run(cx, Some(done), async move |session| session.go_back_to(id).await);
    }

    fn run<F>(&mut self, cx: &mut Context<Self>, done: Option<&'static str>, call: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<RestorePoint, Error>> + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        self.outcome = None;
        let call = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.outcome = match answer {
                    Ok(_) => done.map(|done| (Tone::Success, done.into())),
                    Err(error) => Some((Tone::Critical, failure(&error, cx))),
                };
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn point(&self, point: &RestorePoint, first: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let id = point.id;
        let (icon, title) = match point.reason {
            RestorePointReason::Automatic => (Icon::Refresh, "Automatic".to_owned()),
            _ => (Icon::History, point.label.clone()),
        };
        let text = format!("{}, {}", capital(&ago(point.created_at)), size(point.size_bytes));
        let front = icon.size(px(20.)).text_color(style.colors.text_secondary);
        if self.asking != Some(id) {
            let button = Button::new(SharedString::from(id.to_string()), "Restore")
                .icon(Icon::Undo)
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asking = Some(id);
                    cx.notify();
                }));
            return row(front, title, text, vec![button.into_any_element()], first, cx);
        }
        let cancel = Button::new("cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| {
            this.asking = None;
            cx.notify();
        }));
        let sure =
            Button::new("sure", "Restore").primary().on_click(cx.listener(move |this, _, _, cx| this.go_back(id, cx)));
        let question = "Changes made since then will be lost. You can undo this.";
        row(
            front,
            format!("Restore the version from {}?", ago(point.created_at)),
            question,
            vec![cancel.into_any_element(), sure.into_any_element()],
            first,
            cx,
        )
        .bg(style.colors.subtle_hover)
    }
}

impl Render for RestorePoints {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.points {
            Loaded::Ready(points) if points.is_empty() => Card::new()
                .child(
                    div()
                        .text_body(&cx.style())
                        .child("No restore points yet. One is created automatically every day."),
                )
                .into_any_element(),
            Loaded::Ready(points) => {
                let mut card = Card::new().flush();
                for (i, point) in points.iter().enumerate() {
                    card = card.child(self.point(point, i == 0, cx));
                }
                card.into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let text = "Take calendars, lists, and people back to an earlier version. Messages, photos, files, and mail \
                    aren't affected.";
        page(
            "restore-points",
            "Restore points",
            text,
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .children(self.outcome.clone().map(|(tone, words)| Notice::new(tone, words)))
                .child(
                    Card::new().child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(12.))
                            .child(div().flex_1().max_w(px(360.)).child(
                                Field::new(&self.label, "New restore point").icon(Icon::History).disabled(self.busy),
                            ))
                            .child(
                                Button::new("create", "Create")
                                    .icon(Icon::Add)
                                    .large()
                                    .busy(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                            ),
                    ),
                )
                .child(list),
            cx,
        )
    }
}
