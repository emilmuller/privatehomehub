//! What the AI noticed without being asked, what came of it, and how much of that somebody wants.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, EventEmitter, Hsla, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online, words::ago};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, Answer, Idea, IdeaOutcome, Ideas, Initiative, NOT_NOW, Suggestion},
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Segmented, StyledText, row};
use uuid::Uuid;

use crate::{jobs::ShowTopic, page::Assistant};

/// Older ones only show on request.
const AT_FIRST: usize = 4;

const HOW_OFTEN: [Initiative; 3] = [Initiative::Never, Initiative::NowAndThen, Initiative::Often];

pub struct Noticed {
    ideas: Loaded<Ideas>,
    shows_all: bool,
    /// What came of the last time somebody asked it to look.
    looked: Option<SharedString>,
    is_looking: bool,
}

impl EventEmitter<ShowTopic> for Noticed {}

impl Noticed {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self { ideas: Loaded::Loading, shows_all: false, looked: None, is_looking: false };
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
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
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

    fn want(&mut self, initiative: Initiative, cx: &mut Context<Self>) {
        if let Loaded::Ready(ideas) = &mut self.ideas {
            ideas.initiative = initiative;
        }
        self.looked = None;
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.set_initiative(initiative).await }, cx);
    }

    fn answer(&mut self, call: Uuid, text: String, cx: &mut Context<Self>) {
        if let Loaded::Ready(ideas) = &mut self.ideas {
            let suggestions =
                ideas.ideas.iter_mut().filter_map(|idea| Some((idea.suggestion.as_mut()?, &mut idea.outcome)));
            for (suggestion, outcome) in suggestions.filter(|(suggestion, _)| suggestion.call == Some(call)) {
                *outcome = Some(if text == NOT_NOW { IdeaOutcome::NotWanted } else { IdeaOutcome::Wanted });
                suggestion.call = None;
            }
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.answer(call, &Answer::Text { text }).await }, cx);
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
                    Ok(_) => "Nothing right now.".into(),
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
        let selected = HOW_OFTEN.iter().position(|one| *one == ideas.initiative).unwrap_or(1);
        let this = cx.weak_entity();
        let choice =
            Segmented::new("initiative", &["Never", "Now and then", "Often"], selected, move |index, _, cx| {
                let _ = this.update(cx, |this, cx| this.want(HOW_OFTEN[index], cx));
            });
        let (icon, words) = match ideas.initiative {
            Initiative::Never => (c.text_disabled, "I only do what you ask me for"),
            Initiative::NowAndThen => (c.accent_text, "One suggestion a day at most, and none on most days"),
            Initiative::Often => (c.accent_text, "A few a day, whenever there is something"),
        };
        let icon = Icon::Idea.size(px(20.)).text_color(icon);
        let head = row(icon, "Suggest what I notice", words, vec![choice.into_any_element()], true, cx);

        // What nobody has to know is only there for those who want to see everything.
        let matters = |idea: &&Idea| self.shows_all || idea.suggestion.is_some() || idea.outcome.is_none();
        let shown: Vec<_> = ideas.ideas.iter().filter(matters).collect();
        let most = if self.shows_all { shown.len() } else { AT_FIRST };
        let is_more = shown.len() > most || (!self.shows_all && shown.len() < ideas.ideas.len());
        let rows: Vec<_> = shown.iter().take(most).map(|idea| self.idea(idea, cx)).collect();

        let is_looking = self.is_looking || ideas.is_looking;
        let said =
            if is_looking { Some("I look at what is new and what is coming up.".into()) } else { self.looked.clone() };
        let bar =
            || div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(10.)).border_t_1().border_color(c.divider);
        // Above what it finds, so that it stays where it is when something comes.
        let look = bar()
            .child(
                Button::new("look", "Look now")
                    .busy(is_looking)
                    .disabled(is_looking)
                    .on_click(cx.listener(|this, _, _, cx| this.look_now(cx))),
            )
            .child(div().flex_1().min_w_0().text_caption(&style).children(said));
        let more = (is_more || self.shows_all).then(|| {
            let words = if self.shows_all { "Show less" } else { "Show everything" };
            bar().child(Button::new("everything", words).on_click(cx.listener(|this, _, _, cx| {
                this.shows_all = !this.shows_all;
                cx.notify();
            })))
        });
        Card::new().flush().child(head).child(look).children(rows).children(more).into_any_element()
    }

    fn idea(&self, idea: &Idea, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let conversation = idea.conversation;
        let number = idea.id.as_u64_pair().1;
        let open = idea.suggestion.as_ref().and_then(|suggestion| Some((suggestion, suggestion.call?)));
        let (icon, color, state): (Icon, Hsla, &str) = match (idea.outcome, open.is_some()) {
            (None, true) => (Icon::Sparkle, c.accent_text, "Waits for you"),
            (None, false) => (Icon::Search, c.accent_text, "I look into it"),
            (Some(IdeaOutcome::Wanted), _) => (Icon::Success, c.accent_text, "You wanted it"),
            (Some(IdeaOutcome::NotWanted), _) => (Icon::Close, c.text_tertiary, "You did not want it"),
            (Some(IdeaOutcome::NoAnswer), _) => (Icon::Clock, c.text_tertiary, "It is too late for it now"),
            (Some(IdeaOutcome::Nothing), _) => {
                (Icon::Check, c.text_tertiary, "I looked into it, and there was nothing to do")
            }
        };
        let title = match &idea.suggestion {
            Some(Suggestion { title, .. }) => title.clone(),
            None => idea.lead.clone(),
        };
        let line = row(
            icon.size(px(20.)).text_color(color),
            title,
            format!("{state} · {}", ago(idea.at)),
            vec![Icon::ChevronRight.size(px(16.)).text_color(c.text_tertiary).into_any_element()],
            false,
            cx,
        );
        let line = div()
            .id(("idea", number))
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ShowTopic(conversation))))
            .child(line);
        let answers = open.map(|(suggestion, call)| {
            let button = suggestion.button.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pl(px(52.))
                .pr(px(20.))
                .pb(px(16.))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .line_height(px(21.))
                        .child(suggestion.text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            Button::new(("yes", number), button.clone())
                                .primary()
                                .on_click(cx.listener(move |this, _, _, cx| this.answer(call, button.clone(), cx))),
                        )
                        .child(
                            Button::new(("no", number), NOT_NOW)
                                .on_click(cx.listener(move |this, _, _, cx| this.answer(call, NOT_NOW.into(), cx))),
                        ),
                )
        });
        div().child(line).children(answers).into_any_element()
    }
}

impl Render for Noticed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ideas.show(cx, |ideas| self.all(ideas, cx))
    }
}
