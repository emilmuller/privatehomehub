//! Exactly what a model got to read, and what it answered, in a window of its own.

use std::cmp::Reverse;

use futures::future::BoxFuture;
use gpui_kit::component::input::EditorState;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online};
use hub_client::{
    Ai, Error, Session,
    protocol::{
        Audience,
        activity::{Item, ModelRequest, State},
    },
};
use hub_ui::{ActiveStyle, Button, Choice, Icon, Picked, Segmented, StyledText, open_beside, region};
use hub_views::conversation::{code::Code, made::in_full};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::exactly::{draw, editor, height};

/// Whose answer it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    /// A conversation with the assistant.
    Conversation(Uuid),
    /// A chat between people.
    Chat(Uuid),
}

impl Of {
    /// Something large that a step put aside.
    pub async fn kept(self, ai: &Ai, id: Uuid) -> Result<Vec<u8>, Error> {
        match self {
            Self::Conversation(conversation) => ai.kept(conversation, id).await,
            Self::Chat(chat) => ai.chat_kept(chat, id).await,
        }
    }
}

struct ModelInput {
    requests: Loaded<Vec<ModelRequest>>,
    /// The one in view.
    at: usize,
    /// What it consists of, one part of it in view.
    parts: Vec<(SharedString, Code, Entity<EditorState>)>,
    shown: usize,
    is_copied: bool,
}

/// For one answer of the assistant.
pub fn open_answer(of: Of, answer: Uuid, window: &mut Window, cx: &mut App) {
    let ask = move |session: Session| -> Asking {
        Box::pin(async move {
            let ai = session.ai();
            let request = match of {
                Of::Conversation(id) => ai.model_request(id, answer).await?,
                Of::Chat(id) => ai.chat_model_request(id, answer).await?,
            };
            Ok(vec![request])
        })
    };
    open("Model input".into(), ask, window, cx);
}

/// For a request that a step made, which the hub has put aside with it.
pub fn open_kept(of: Of, kept: Uuid, window: &mut Window, cx: &mut App) {
    let ask = move |session: Session| -> Asking {
        Box::pin(async move {
            let request = of.kept(&session.ai(), kept).await?;
            Ok(vec![serde_json::from_slice(&request).map_err(|_| Error::Protocol)?])
        })
    };
    open("Model input".into(), ask, window, cx);
}

/// Whether there is something to see for this line of Activity.
pub fn is_there(item: &Item) -> bool {
    item.requests > 0 || !item.models.is_empty() && answers(item).is_some()
}

/// Where the answers are, for those who can open the chat, and from when on.
fn answers(item: &Item) -> Option<(Uuid, Timestamp)> {
    let chat = item.conversation.filter(|_| item.audience == Audience::Private)?;
    Some((chat, item.began?))
}

/// For something in Activity that took one request or more.
pub fn open_activity(item: &Item, window: &mut Window, cx: &mut App) {
    let (id, answers) = (item.id, answers(item));
    // What is still going on has no end yet.
    let until = (item.state != State::Running).then_some(item.at);
    let ask = move |session: Session| -> Asking {
        Box::pin(async move {
            let mut requests = session.model_requests(id).await?;
            if let Some((chat, since)) = answers {
                requests.extend(session.ai().model_requests(chat, since, until).await?);
                requests.sort_by_key(|request| Reverse(request.at));
            }
            Ok(requests)
        })
    };
    open(item.title.clone().into(), ask, window, cx);
}

/// For a single request, which a part of the hub has written down with what came of it.
pub fn open_request(id: Uuid, window: &mut Window, cx: &mut App) {
    let ask = move |session: Session| -> Asking {
        Box::pin(async move {
            match session.model_request(id).await {
                Ok(request) => Ok(vec![request]),
                // It is kept for a month.
                Err(error) if error.is_not_found() => Ok(vec![]),
                Err(error) => Err(error),
            }
        })
    };
    open("Model input".into(), ask, window, cx);
}

type Asking = BoxFuture<'static, Result<Vec<ModelRequest>, Error>>;

fn open(title: SharedString, ask: impl FnOnce(Session) -> Asking + 'static, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let answer = online(cx, ask(Account::session(cx)));
        cx.new(|cx: &mut Context<ModelInput>| {
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                this.update_in(cx, |this, window, cx| {
                    this.requests = match answer {
                        Ok(requests) => Loaded::Ready(requests),
                        Err(error) => Loaded::Failed(failure(&error, cx)),
                    };
                    // The answer itself reads the most. Around it are small ones, such as for a title.
                    let read = |request: &ModelRequest| request.input.iter().map(|part| part.text.len()).sum::<usize>();
                    let requests =
                        this.requests.ready().map(Vec::as_slice).unwrap_or_default().iter().enumerate().rev();
                    let most = requests.max_by_key(|(_, request)| read(request)).map_or(0, |(at, _)| at);
                    this.look_at(most, window, cx);
                })
            })
            .detach();
            ModelInput { requests: Loaded::Loading, at: 0, parts: Vec::new(), shown: 0, is_copied: false }
        })
    };
    open_beside(title, px(860.), make, window, cx);
}

/// How an answer begins, because several requests can have the same model and minute.
fn beginning(output: &str) -> Option<String> {
    const MOST: usize = 60;
    let line = output.lines().map(str::trim).find(|line| !line.is_empty())?;
    match line.char_indices().nth(MOST) {
        Some((end, _)) => Some(format!("{}…", line[..end].trim_end())),
        None => Some(line.to_owned()),
    }
}

impl ModelInput {
    fn look_at(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.requests.ready().and_then(|requests| requests.get(at)) else { return cx.notify() };
        let input = request.input.iter().map(|part| (part.title.clone(), part.text.clone()));
        let output = Some(("Output".to_owned(), request.output.clone())).filter(|(_, text)| !text.is_empty());
        let parts: Vec<_> = input.chain(output).collect();
        // What somebody asked says the most, and comes last of what the model read.
        self.shown = request.input.len().saturating_sub(1);
        self.parts = parts
            .into_iter()
            .map(|(name, text)| {
                let code = Code::plain(text);
                let state = editor(&code, window, cx);
                (name.into(), code, state)
            })
            .collect();
        (self.at, self.is_copied) = (at, false);
        cx.notify();
    }
}

impl Render for ModelInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let zone = TimeZone::system();
        let requests = match self.requests.ready() {
            Some(requests) if !requests.is_empty() => requests,
            Some(_) => return div().text_body(&style).child("The model input is no longer available."),
            None => return div().min_h(px(320.)).child(self.requests.show(cx, |_| div().into_any_element())),
        };
        let times = requests.iter().map(|request| {
            let time = region().time(zone.to_datetime(request.at).time());
            let picked = Picked::from(format!("{time} · {}", request.made.by.name));
            match beginning(&request.output) {
                Some(beginning) => picked.note(beginning),
                None => picked,
            }
        });
        let pick = cx.entity().downgrade();
        let which = (requests.len() > 1).then(|| {
            Choice::new("request", times.collect(), Some(self.at)).label("Request").on_pick(move |at, window, cx| {
                let _ = pick.update(cx, |this, cx| this.look_at(at, window, cx));
            })
        });
        let pick = cx.entity().downgrade();
        let names = self.parts.iter().map(|(name, ..)| name.clone()).collect();
        let names = Segmented::of("parts", names, self.shown, move |at, _, cx| {
            let _ = pick.update(cx, |this, cx| {
                (this.shown, this.is_copied) = (at, false);
                cx.notify();
            });
        });
        let made: Vec<_> = requests.get(self.at).map(|request| in_full(&[request.made.clone()])).unwrap_or_default();
        let made = div().flex_1().min_w_0().text_caption(&style).text_color(style.colors.text_secondary).children(made);
        let copy = Button::new("copy-all", if self.is_copied { "Copied" } else { "Copy" })
            .icon(if self.is_copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| {
                let Some((_, code, _)) = this.parts.get(this.shown) else { return };
                cx.write_to_clipboard(ClipboardItem::new_string(code.text.to_string()));
                this.is_copied = true;
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(which.map(|which| div().flex().child(which)))
            .child(div().flex().child(names))
            .children(
                self.parts
                    .get(self.shown)
                    .map(|(.., state)| draw(state, height(self.parts.iter().map(|(_, code, _)| code), cx), cx)),
            )
            .child(div().flex().items_center().gap(px(16.)).child(made).child(copy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_told_apart_by_how_the_answer_begins() {
        assert_eq!(beginning("\n  Ideas for the weekend\nmore"), Some("Ideas for the weekend".into()));
        assert_eq!(beginning(&"å".repeat(61)), Some("å".repeat(60) + "…"));
        assert_eq!(beginning(" \n"), None);
    }
}
