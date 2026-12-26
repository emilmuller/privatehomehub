//! The window in which people write what they want.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, AskHub, can_undo, failure, seen_by_means, visible_to};
use hub_client::{
    Session,
    protocol::{
        Audience,
        features::{EditFeature, FeatureRequest},
        homes::Feature,
    },
};
use hub_ui::{
    Button, Field, FormGroup, Kind, LongField, Notice, Tone, close_dialog, dialog_buttons, form_words, open_one_beside,
    smooth,
};

/// Asks for a new one.
pub fn add(window: &mut Window, cx: &mut App) {
    add_with("new-feature".into(), EditFeature { audience: Audience::OF_NEW, ..EditFeature::default() }, window, cx);
}

/// For something that the hub of another home can do and this one can't. Whoever wants it here, too, gets a request that
/// says where it comes from, down to its code.
pub fn want(feature: &Feature, home: &str, window: &mut Window, cx: &mut App) {
    let code = feature.source.iter().map(|source| format!("Code: {source}"));
    let idea = std::iter::once(format!("Available at another home: {home}")).chain(code).collect::<Vec<_>>().join("\n");
    let text = EditFeature {
        title: feature.title().to_owned(),
        missing: feature.about.clone().unwrap_or_default(),
        idea,
        audience: Audience::OF_NEW,
    };
    add_with(format!("want-feature:{}", feature.name).into(), text, window, cx);
}

/// The same with a text to begin with.
fn add_with(key: SharedString, text: EditFeature, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(None, text, window, cx));
    open_one_beside(key, "New feature request", px(500.), make, window, cx);
}

pub(crate) fn edit(request: &FeatureRequest, window: &mut Window, cx: &mut App) {
    let (key, request) = (format!("edit-feature:{}", request.id), request.clone());
    let FeatureRequest { title, missing, idea, audience, .. } = request.clone();
    let text = EditFeature { title, missing, idea, audience };
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(Some(request), text, window, cx));
    open_one_beside(key, "Edit feature request", px(500.), make, window, cx);
}

struct Form {
    before: Option<FeatureRequest>,
    title: Entity<InputState>,
    missing: Entity<TextareaState>,
    idea: Entity<TextareaState>,
    audience: Audience,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(before: Option<FeatureRequest>, text: EditFeature, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let EditFeature { title, missing, idea, audience } = text;
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Start the robot vacuum").default_value(title));
        cx.subscribe_in(&title, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let [missing, idea] = [missing, idea].map(|text| {
            let field = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        });
        if before.is_none() {
            let first = title.clone();
            window.defer(cx, move |window, cx| first.update(cx, |field, cx| field.focus(window, cx)));
        }
        Self { before, title, missing, idea, audience, busy: false, trouble: None }
    }

    fn written(&self, cx: &App) -> EditFeature {
        let text = |field: &Entity<TextareaState>| field.read(cx).value().trim().to_owned();
        EditFeature {
            title: self.title.read(cx).value().trim().to_owned(),
            missing: text(&self.missing),
            idea: text(&self.idea),
            audience: self.audience,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.written(cx);
        if self.busy || written.title.is_empty() {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let (session, before) = (Account::session(cx), self.before.clone());
        let id = before.as_ref().map(|request| request.id);
        cx.ask_in(
            window,
            async move {
                match id {
                    Some(id) => session.change_feature(id, &written).await,
                    None => session.add_feature(&written).await,
                }
            },
            |this, answer, window, cx| {
                this.busy = false;
                match answer {
                    Ok(now) => {
                        let back = async move |session: Session| match before {
                            Some(before) => session.restore_feature(&before).await.map(drop),
                            None => session.remove_feature(now.id).await,
                        };
                        can_undo(back, cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.title.read(cx).value().trim().is_empty();
        // Later on, sharing is what changes it.
        let audience = self.before.is_none().then(|| {
            let this = cx.weak_entity();
            let choice = visible_to("audience", self.audience, cx, move |audience, _, cx| {
                _ = this.update(cx, |this, cx| {
                    this.audience = audience;
                    cx.notify();
                });
            });
            let means = seen_by_means(self.audience, cx);
            div().child(choice).child(form_words(means, cx))
        });
        let save = Button::new("save", if self.before.is_some() { "Save" } else { "Add" })
            .kind(Kind::Primary)
            .needs(is_empty.then_some("Enter a title"))
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.title, "Title"))
                    .child(LongField::new(&self.missing, "What's missing").height(px(84.)))
                    .child(LongField::new(&self.idea, "How it could work (optional)").height(px(84.)))
                    .children(audience),
            )
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
