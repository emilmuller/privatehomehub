//! Feature requests that go from home to home: the window that sends one of ours, and the one that shows what another home
//! would like to have.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, gone, online, words::ago};
use hub_client::{
    Session,
    protocol::{
        Audience,
        add_ons::{ADD_ONS, HomeRequest, HomeRequests, SendHomeRequest},
        features::{EditFeature, FeatureRequest, private_in},
        homes::Feature,
    },
};
use hub_elements_ui::Pressed;
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, LongField, Notice, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, open_dialog, open_one_beside, smooth,
};
use uuid::Uuid;

use crate::{form, has_private, part};

pub(crate) fn send(request: &FeatureRequest, window: &mut Window, cx: &mut App) {
    let request = request.clone();
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Send::new(&request, window, cx));
    open_dialog("Send to another home", px(540.), make, window, cx);
}

struct Send {
    request: Uuid,
    title: Entity<InputState>,
    missing: Entity<TextareaState>,
    idea: Entity<TextareaState>,
    homes: Loaded<HomeRequests>,
    to: Option<Uuid>,
    busy: bool,
    is_sent: bool,
    trouble: Option<SharedString>,
}

impl Send {
    fn new(request: &FeatureRequest, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[ADD_ONS, "homes"],
            |this: &mut Self| &mut this.homes,
            |session| async move { session.home_requests().await },
        );
        let title = cx.new(|cx| InputState::new(window, cx).default_value(request.title.clone()));
        cx.subscribe_in(&title, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        let [missing, idea] = [&request.missing, &request.idea].map(|text| {
            let field = cx.new(|cx| TextareaState::new(window, cx).default_value(text.clone()));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        });
        Self {
            request: request.id,
            title,
            missing,
            idea,
            homes: Loaded::Loading,
            to: None,
            busy: false,
            is_sent: false,
            trouble: None,
        }
    }

    /// The only one is the one that they mean.
    fn to(&self, homes: &HomeRequests) -> Option<Uuid> {
        self.to.or_else(|| if let [only] = homes.to.as_slice() { Some(only.id) } else { None })
    }

    fn written(&self, cx: &App) -> [String; 3] {
        let text = |field: &Entity<TextareaState>| field.read(cx).value().trim().to_owned();
        [self.title.read(cx).value().trim().to_owned(), text(&self.missing), text(&self.idea)]
    }

    fn go(&mut self, home: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let [title, missing, idea] = self.written(cx);
        if self.busy || title.is_empty() {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let this = SendHomeRequest { home, request: self.request, title, missing, idea };
        let session = Account::session(cx);
        let sent = online(cx, async move { session.send_home_request(&this).await });
        cx.spawn_in(window, async move |this, cx| {
            let sent = sent.await;
            _ = this.update(cx, |this, cx| {
                this.busy = false;
                match sent {
                    Ok(()) => this.is_sent = true,
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Send {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Some(homes) = self.homes.ready().cloned() else {
            return div().child(self.homes.show(cx, |_| div().into_any_element()));
        };
        let to = self.to(&homes).and_then(|to| homes.to.iter().find(|home| home.id == to));
        if self.is_sent {
            let name = to.map(|home| home.name.clone()).unwrap_or_default();
            let words = format!(
                "If {name} have it or build it, they can send you a copy. You'll find it under Add-ons and can try it first."
            );
            let close = Button::new("close", "Close").primary().on_click(|_, window, cx| close_dialog(window, cx));
            let sent = Notice::new(Tone::Success, "Sent").text(words);
            return div().flex().flex_col().gap(px(16.)).child(sent).child(dialog_buttons(close, div(), None, cx));
        }
        let options = homes.to.iter().map(|home| {
            let option = Picked::from(home.name.clone()).icon(Icon::Named("homes"));
            if home.can_take_it { option } else { option.note("Needs a newer version of the hub") }
        });
        let ids: Vec<Uuid> = homes.to.iter().map(|home| home.id).collect();
        let chosen = to.and_then(|to| ids.iter().position(|id| *id == to.id));
        let this = cx.weak_entity();
        let choose =
            Choice::new("to", options.collect(), chosen).label("To").placeholder("Choose a home").in_form().on_pick(
                move |index, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        this.to = Some(ids[index]);
                        cx.notify();
                    });
                },
            );
        let written = self.written(cx);
        let missing = match to {
            None => Some("Choose a home"),
            Some(home) if !home.can_take_it => Some("This home needs a newer version of the hub"),
            _ => written[0].is_empty().then_some("Enter a title"),
        };
        let home = to.map(|home| home.id);
        let go = Button::new("send", "Send").primary().needs(missing).busy(self.busy).on_click(cx.listener(
            move |this, _, window, cx| {
                if let Some(home) = home {
                    this.go(home, window, cx);
                }
            },
        ));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let about = "Maybe they have it already, or can have it built. They get this text and nothing else.";
        let warning = has_private(&private_in(&written.join("\n"), &homes.private));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_note(&style).child(about))
            .child(choose)
            .child(Field::new(&self.title, "Title"))
            .child(LongField::new(&self.missing, "What's missing").height(px(84.)))
            .child(LongField::new(&self.idea, "How it could work (optional)").height(px(84.)))
            .child(smooth("warning").in_gap(px(16.)).children(warning));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble))
            .child(dialog_buttons(go, cancel, None, cx))
    }
}

/// Shows one that has arrived, next to where somebody clicked.
pub(crate) fn open(request: &HomeRequest, window: &mut Window, cx: &mut App) {
    let (key, request) = (format!("home-request:{}", request.id), request.clone());
    let make = move |_: &mut Window, cx: &mut App| cx.new(|_| View(request));
    open_one_beside(key, "Feature request", px(500.), make, window, cx);
}

/// The same for whoever only knows its id, such as a notice.
pub fn open_by_id(id: Uuid, window: &mut Window, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.home_requests().await });
    window
        .spawn(cx, async move |cx| {
            let Ok(HomeRequests { arrived, .. }) = answer.await else { return };
            let Some(request) = arrived.into_iter().find(|request| request.id == id) else { return };
            _ = cx.update(|window, cx| open(&request, window, cx));
        })
        .detach();
}

/// Has the assistant build it here. It reads the request as information. The words are not those of the person, because the
/// title in them comes from the other home.
pub(crate) fn build(request: &HomeRequest, cx: &mut App) {
    let words = format!(
        "Look whether we have a page that does what the feature request “{}” of another home is about. If not, build one \
         that is useful for us, too, so that I can send them a copy. Read the request first, among those from other homes.",
        request.title
    );
    let on = format!("Feature request “{}” from {}, with the button “Build it”", request.title, request.from);
    hub_chat_ui::press(Pressed { words, on }, cx);
}

/// For those who want the same. They look over the text before it is one of theirs.
pub(crate) fn adopt(request: &HomeRequest, window: &mut Window, cx: &mut App) {
    let HomeRequest { id, title, missing, idea, .. } = request.clone();
    let text = EditFeature { title, missing, idea, audience: Audience::OF_NEW };
    form::add_with(format!("adopt-feature:{id}").into(), text, window, cx);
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
    form::add_with(format!("want-feature:{}", feature.name).into(), text, window, cx);
}

pub(crate) fn dismiss(request: &HomeRequest, cx: &mut App) {
    let (session, id, title) = (Account::session(cx), request.id, request.title.clone());
    let answer = online(cx, async move { session.dismiss_home_request(id, true).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => {
                let back = async move |session: Session| session.dismiss_home_request(id, false).await;
                gone(format!("Dismissed “{title}”"), back, cx);
            }
            Err(error) => hub_app::did_not_work("Couldn't dismiss the feature request.", &error, cx),
        });
    })
    .detach();
}

struct View(HomeRequest);

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let HomeRequest { from, title, missing, idea, at, .. } = &self.0;
        let text = |title: &'static str, words: &str| {
            (!words.is_empty()).then(|| part(title, div().text_body(&style).child(words.to_owned()), &style))
        };
        let head = div()
            .child(div().text_subtitle(&style).child(title.clone()))
            .child(div().text_note(&style).child(format!("From {from} · {}", ago(*at))));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(head)
            .children(text("What's missing", missing))
            .children(text("How it could work", idea))
            .child(div().text_note(&style).child(
                "If you have a page that does this, open it and choose Send a copy in its menu. Otherwise, your assistant \
                 can build one.",
            ));
        let (dismissed, adopted, built) = (self.0.clone(), self.0.clone(), self.0.clone());
        let dismiss = Button::new("dismiss", "Dismiss").on_click(move |_, window, cx| {
            dismiss(&dismissed, cx);
            close_dialog(window, cx);
        });
        let adopt = Button::new("adopt", "Add to your requests").on_click(move |_, window, cx| {
            adopt(&adopted, window, cx);
            close_dialog(window, cx);
        });
        let build = Button::new("build", "Build it").icon(Icon::Assistant).primary().on_click(move |_, window, cx| {
            build(&built, cx);
            close_dialog(window, cx);
        });
        div().flex().flex_col().gap(px(12.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            build,
            adopt,
            Some(dismiss.into_any_element()),
            cx,
        ))
    }
}
