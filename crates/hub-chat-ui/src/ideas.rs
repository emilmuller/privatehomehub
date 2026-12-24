//! What the AI did and suggests without being asked, and what came of it. How much of that somebody wants is in
//! [`crate::autonomy`].

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, Context, EventEmitter, Hsla, SharedString, Window, div, px};
use hub_app::{Account, Loaded, access_rows, failure, online, words::ago};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, Answer, Idea, IdeaOutcome, Ideas, NOT_NOW, Report},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, StyledText, row};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::{jobs::ShowTopic, page::Assistant};

/// Older ones only show on request.
const AT_FIRST: usize = 4;

/// How long what it did shows its details without a click.
const IS_NEWS: SignedDuration = SignedDuration::from_hours(24);

pub struct Noticed {
    pub(crate) ideas: Loaded<Ideas>,
    shows_all: bool,
    /// The one that shows its details, or hides them.
    opened: Option<Uuid>,
    /// What came of the last time somebody asked it to look.
    looked: Option<SharedString>,
    is_looking: bool,
    /// What the sections of the app say about it, such as what it may do with mail.
    pub(crate) access: Vec<AnyView>,
}

impl EventEmitter<ShowTopic> for Noticed {}

impl Noticed {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            ideas: Loaded::Loading,
            shows_all: false,
            opened: None,
            looked: None,
            is_looking: false,
            access: access_rows(cx),
        };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::IdeasChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.ideas, async move { ai.ideas().await });
    }

    /// Does something on the hub. What changes comes back as news from there.
    pub(crate) fn ask(
        &mut self,
        call: impl Future<Output = Result<(), Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.looked = Some(failure(&error, cx));
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Shows right away what comes of it. The hub says the same a moment later.
    fn settle(&mut self, id: Uuid, outcome: IdeaOutcome) {
        let all = self.ideas.ready_mut().map(|ideas| &mut ideas.ideas);
        if let Some(idea) = all.and_then(|all| all.iter_mut().find(|idea| idea.id == id)) {
            idea.outcome = Some(outcome);
        }
        (self.looked, self.opened) = (None, None);
    }

    fn answer(&mut self, id: Uuid, text: String, cx: &mut Context<Self>) {
        self.settle(id, if text == NOT_NOW { IdeaOutcome::NotWanted } else { IdeaOutcome::Wanted });
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.answer_idea(id, &Answer::Text { text }).await }, cx);
    }

    fn undo(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.settle(id, IdeaOutcome::Undone);
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.undo_idea(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.looked = Some(match answer {
                    Ok(undone) => undone.in_words().into(),
                    Err(error) => {
                        this.load(cx);
                        failure(&error, cx)
                    }
                });
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn look_now(&mut self, cx: &mut Context<Self>) {
        (self.is_looking, self.looked) = (true, None);
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.look_around().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_looking = false;
                this.looked = Some(match answer {
                    // It stands below then.
                    Ok(looked) if looked.found => return cx.notify(),
                    Ok(_) => "Nothing new".into(),
                    Err(error) => failure(&error, cx),
                });
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn all(&self, ideas: &Ideas, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        // What nobody has to know is only there for those who want to see everything.
        let matters = |idea: &&Idea| {
            self.shows_all || idea.suggestion.is_some() || idea.report.is_some() || idea.outcome.is_none()
        };
        let shown: Vec<_> = ideas.ideas.iter().filter(matters).collect();
        let most = if self.shows_all { shown.len() } else { AT_FIRST };
        let is_more = shown.len() > most || (!self.shows_all && shown.len() < ideas.ideas.len());
        let rows: Vec<_> = shown.iter().take(most).map(|idea| self.idea(idea, cx)).collect();

        let is_looking = self.is_looking || ideas.is_looking;
        let said = match &self.looked {
            _ if is_looking => "Checking…".into(),
            Some(looked) => looked.clone(),
            None if rows.is_empty() => "Nothing yet".into(),
            None => SharedString::default(),
        };
        let bar = || div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(10.));
        // Above what it finds, so that it stays where it is when something comes.
        let look = bar()
            .child(
                Button::new("look", "Check now")
                    .busy(is_looking)
                    .disabled(is_looking)
                    .on_click(cx.listener(|this, _, _, cx| this.look_now(cx))),
            )
            .child(div().flex_1().min_w_0().text_caption(&style).child(said));
        let more = (is_more || self.shows_all).then(|| {
            let words = if self.shows_all { "Show less" } else { "Show all" };
            bar().border_t_1().border_color(c.divider).child(Button::new("everything", words).on_click(cx.listener(
                |this, _, _, cx| {
                    this.shows_all = !this.shows_all;
                    cx.notify();
                },
            )))
        });
        Card::new().flush().child(look).children(rows).children(more).into_any_element()
    }

    fn idea(&self, idea: &Idea, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, number) = (idea.id, idea.id.as_u64_pair().1);
        let is_open = idea.outcome.is_none() && idea.suggestion.as_ref().is_some_and(|one| one.call.is_some());
        let can_undo = idea.outcome == Some(IdeaOutcome::Done) && idea.report.as_ref().is_some_and(|one| one.can_undo);
        let (icon, color, state): (Icon, Hsla, &str) = match idea.outcome {
            None if is_open => (Icon::Sparkle, c.accent_text, "New"),
            None => (Icon::Search, c.accent_text, "Checking"),
            Some(IdeaOutcome::Wanted) => (Icon::Success, c.accent_text, "Accepted"),
            Some(IdeaOutcome::NotWanted) => (Icon::Close, c.text_tertiary, "Dismissed"),
            Some(IdeaOutcome::NoAnswer) => (Icon::Clock, c.text_tertiary, "Expired"),
            Some(IdeaOutcome::Nothing) => (Icon::Check, c.text_tertiary, "No action needed"),
            Some(IdeaOutcome::Done) => (Icon::Success, c.accent_text, "Done"),
            Some(IdeaOutcome::Undone) => (Icon::Undo, c.text_tertiary, "Undone"),
        };
        let (title, text) = match (&idea.suggestion, &idea.report) {
            (Some(one), _) => (&one.title, one.text.clone()),
            (_, Some(one)) => (&one.title, one.text.clone()),
            _ => (&idea.lead, String::new()),
        };
        let whose = if idea.is_shared { "Shared · " } else { "" };
        let is_news = is_open || can_undo && Timestamp::now().duration_since(idea.at) < IS_NEWS;
        let shows_details = is_news != (self.opened == Some(id));
        let chevron = if shows_details { Icon::ChevronDown } else { Icon::ChevronRight };
        let line = row(
            icon.size(px(20.)).text_color(color),
            title.clone(),
            format!("{whose}{state} · {}", ago(idea.at)),
            vec![chevron.size(px(16.)).text_color(c.text_tertiary).into_any_element()],
            false,
            cx,
        );
        let line = div()
            .id(("idea", number))
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.opened = if this.opened == Some(id) { None } else { Some(id) };
                cx.notify();
            }))
            .child(line);
        if !shows_details {
            return line.into_any_element();
        }

        let mut buttons = Vec::new();
        if let Some(button) = idea.suggestion.as_ref().filter(|_| is_open).map(|one| one.button.clone()) {
            let yes = Button::new(("yes", number), button.clone()).primary();
            let no = Button::new(("no", number), NOT_NOW);
            buttons.push(yes.on_click(cx.listener(move |this, _, _, cx| this.answer(id, button.clone(), cx))));
            buttons.push(no.on_click(cx.listener(move |this, _, _, cx| this.answer(id, NOT_NOW.into(), cx))));
        }
        if can_undo {
            let undo = Button::new(("undo", number), "Undo").icon(Icon::Undo);
            buttons.push(undo.on_click(cx.listener(move |this, _, _, cx| this.undo(id, cx))));
        }
        // The one about the household is in nobody's own chats.
        if !idea.is_shared {
            let conversation = idea.conversation;
            let open = Button::new(("open", number), "Open chat");
            buttons.push(open.on_click(cx.listener(move |_, _, _, cx| cx.emit(ShowTopic(conversation)))));
        }
        let text = if text.is_empty() && idea.is_shared { "Nothing had to be done.".into() } else { text };
        let details = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .pl(px(52.))
            .pr(px(20.))
            .pb(px(16.))
            .children(
                (!text.is_empty())
                    .then(|| div().text_body(&style).text_color(c.text_secondary).line_height(px(21.)).child(text)),
            )
            .children(idea.report.as_ref().and_then(|report| self.steps(report, cx)))
            .children((!buttons.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).children(buttons)));
        div().child(line).child(details).into_any_element()
    }

    /// Every change it made.
    fn steps(&self, report: &Report, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let steps = report.did.iter().map(|step| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(Icon::Check.size(px(14.)).flex_none().text_color(c.text_tertiary))
                .child(div().flex_1().min_w_0().text_caption(&style).child(step.clone()))
        });
        (!report.did.is_empty())
            .then(|| div().flex().flex_col().gap(px(4.)).children(steps.collect::<Vec<_>>()).into_any_element())
    }
}

/// Two cards: how much it does without being asked, and what it did.
impl Render for Noticed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let heading = div().text_subtitle(&style).pt(px(16.)).child("Activity");
        let settings = self.ideas.show(cx, |ideas| self.settings(ideas, cx));
        let is_there = self.ideas.ready().is_some();
        let activity = is_there.then(|| self.ideas.show(cx, |ideas| self.all(ideas, cx)));
        let activity = activity.map(|activity| div().flex().flex_col().gap(px(16.)).child(heading).child(activity));
        div().flex().flex_col().gap(px(16.)).child(settings).children(activity)
    }
}
