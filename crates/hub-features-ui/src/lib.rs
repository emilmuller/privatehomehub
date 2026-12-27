//! What is missing in the hub, for people: [`Requests`] is the list of it in the settings, [`open`] shows one of them with
//! everything about it, and from there somebody can take it to GitHub.

mod form;
mod issue;
mod list;
mod request;

use gpui_kit::{App, SharedString, Window};
use hub_app::{Account, can_undo, did_not_work, gone, online, show, thing};
use hub_client::{
    Error, Session,
    protocol::features::{FeatureRequest, FeatureState, OnGitHub},
};
use hub_ui::Icon;
use uuid::Uuid;

pub use form::{add, want};
pub use list::Requests;
pub use request::{open, open_by_id};

/// What has become of it, in a word or two.
fn state_words(request: &FeatureRequest) -> &'static str {
    match request.state {
        FeatureState::Open => "Open",
        FeatureState::Coming => "In the next update",
        FeatureState::Done => "Done",
        FeatureState::Declined => "Not planned",
    }
}

fn state_icon(request: &FeatureRequest) -> Icon {
    match request.state {
        FeatureState::Open => Icon::Idea,
        FeatureState::Coming => Icon::Download,
        FeatureState::Done => Icon::Success,
        FeatureState::Declined => Icon::Close,
    }
}

fn times(request: &FeatureRequest) -> String {
    match request.reasons.len() {
        0 | 1 => "Requested once".into(),
        2 => "Requested twice".into(),
        many => format!("Requested {many} times"),
    }
}

fn issue(request: &FeatureRequest) -> Option<(u64, String)> {
    match &request.on_github {
        Some(OnGitHub::Issue { number, url }) => Some((*number, url.clone())),
        _ => None,
    }
}

fn name(what: &str, id: Uuid) -> SharedString {
    format!("{what}-{id}").into()
}

/// Changes it on the hub. Ctrl+Z does `back`. What goes wrong is said at the bottom of the window.
fn change<F, B>(
    failed: &'static str,
    call: impl FnOnce(Session) -> F,
    back: impl FnOnce(Session) -> B + 'static,
    cx: &mut App,
) where
    F: Future<Output = Result<(), Error>> + Send + 'static,
    B: Future<Output = Result<(), Error>> + Send + 'static,
{
    let answer = online(cx, call(Account::session(cx)));
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => can_undo(back, cx),
            Err(error) => did_not_work(failed, &error, cx),
        });
    })
    .detach();
}

fn settle(request: &FeatureRequest, state: FeatureState, cx: &mut App) {
    let (id, before) = (request.id, request.clone());
    change(
        "Couldn't change the feature request.",
        async move |session| session.settle_feature(id, state).await.map(drop),
        async move |session| session.restore_feature(&before).await.map(drop),
        cx,
    );
}

fn delete(request: &FeatureRequest, cx: &mut App) {
    let (session, request) = (Account::session(cx), request.clone());
    let id = request.id;
    let answer = online(cx, async move { session.remove_feature(id).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => gone(
                format!("Deleted “{}”", request.title),
                async move |session: Session| session.restore_feature(&request).await.map(drop),
                cx,
            ),
            Err(error) => did_not_work("Couldn't delete the feature request.", &error, cx),
        });
    })
    .detach();
}

fn unfollow(request: &FeatureRequest, cx: &mut App) {
    let (id, before) = (request.id, request.clone());
    change(
        "Couldn't unlink the issue.",
        async move |session| session.follow_issue(id, None).await.map(drop),
        async move |session| session.restore_feature(&before).await.map(drop),
        cx,
    );
}

/// The assistant may be able to do it by now, or with what it learned since.
fn ask_assistant(request: &FeatureRequest, cx: &mut App) {
    let about = [&request.title, &request.missing, &request.idea].map(String::as_str);
    let about: Vec<&str> = about.into_iter().filter(|text| !text.is_empty()).collect();
    let words = format!("Try again whether you can do or build this feature request now:\n\n{}", about.join("\n\n"));
    hub_chat_ui::ask(words, cx);
}

fn open_chat(conversation: Uuid, cx: &mut App) {
    if let Some(chat) = thing(&format!("{}:{conversation}", hub_chat_ui::ASSISTANT.id), cx) {
        show(chat, cx);
    }
}

/// Shares it the way everything is shared.
fn share(request: &FeatureRequest, window: &mut Window, cx: &mut App) {
    hub_app::share(
        hub_app::ToShare::new(hub_client::protocol::homes::THINGS, request.id, request.title.clone()),
        window,
        cx,
    );
}
