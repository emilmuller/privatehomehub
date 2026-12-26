//! The websites that the person is signed in to for the assistant, in the settings.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, failure, online,
    words::{ago, capital},
};
use hub_client::protocol::ai::{AiEvent, ChangeWebsite, Website, WebsiteRight};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Icon, Kind, Notice, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, heading, open_dialog, row, switch,
};
use hub_views::models::where_it_runs;
use uuid::Uuid;

use crate::{assistant::Assistant, model::icon, take_over};

pub struct Websites {
    all: Loaded<Vec<Website>>,
    new: Entity<InputState>,
    trouble: Option<SharedString>,
    _typing: Subscription,
}

impl Websites {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = cx.new(|cx| InputState::new(window, cx).placeholder("example.com"));
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let mut this = Self { all: Loaded::Loading, new, trouble: None, _typing: typing };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::WebsitesChanged | AiEvent::PermissionsChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move { ai.websites().await });
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.new.read(cx).value().trim().to_owned();
        if address.is_empty() {
            return;
        }
        self.trouble = None;
        self.new.update(cx, |state, cx| state.set_value("", window, cx));
        take_over::sign_in(&address, None, window, cx);
    }

    fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.all {
            all.retain(|website| website.id != id);
        }
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.forget_website(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.new.read(cx).value().trim().is_empty();
        let field = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(20.))
            .pr(px(12.))
            .py(px(12.))
            .child(div().flex_1().min_w_0().child(Field::new(&self.new, "Website address").bare()))
            .child(
                Button::new("add-website", "Sign in")
                    .needs(is_empty.then_some("Enter the address of a website"))
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            );
        self.all.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, website)| {
                let (id, shown) = (website.id, website.clone());
                let used = website.used_at.map(|at| format!("Last used {}", ago(at)));
                let signed_in = website.signed_in_at.map(|at| format!("Signed in {}", ago(at)));
                let about = used.or(signed_in).map(|words| capital(&words)).unwrap_or_default();
                let open = Button::new(("open", index), "Open").on_click(move |_, window, cx| {
                    take_over::open(&shown, window, cx);
                });
                let set = website.clone();
                let options = Button::icon_only(("options", index), Icon::Settings, "Options")
                    .on_click(move |_, window, cx| Options::open(&set, window, cx));
                let remove = Button::new(("remove", index), "Sign out")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx)));
                let front = Icon::Globe.size(px(20.)).text_color(c.accent_text);
                let actions = vec![options.into_any_element(), open.into_any_element(), remove.into_any_element()];
                row(front, website.site.clone(), about, actions, index == 0, cx)
            });
            let rows: Vec<_> = rows.collect();
            let has_some = !rows.is_empty();
            Card::new()
                .flush()
                .children(rows)
                .child(div().when(has_some, |this| this.border_t_1().border_color(c.divider)).child(field))
                .into_any_element()
        })
    }
}

impl Render for Websites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = "Your assistant can use these websites as you, for example to order groceries, read a letter from your \
                     doctor or book an appointment. You sign in yourself, and your assistant never sees your password. \
                     Nobody else at home can use your sign-ins. If a website signs you out, your assistant asks before it \
                     goes there again.";
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't sign out").text(words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Signed-in websites", about, cx))
            .children(trouble)
            .child(self.list(cx))
    }
}

/// What the assistant may do on one website, and which AI reads it.
struct Options {
    website: Website,
    trouble: Option<SharedString>,
}

impl Options {
    fn open(website: &Website, window: &mut Window, cx: &mut App) {
        let (title, website) = (website.site.clone(), website.clone());
        let make = move |_: &mut Window, cx: &mut App| cx.new(|_| Self { website, trouble: None });
        open_dialog(title, px(480.), make, window, cx);
    }

    fn change(&mut self, change: ChangeWebsite, cx: &mut Context<Self>) {
        let (ai, id) = (Account::session(cx).ai(), self.website.id);
        let answer = online(cx, async move { ai.change_website(id, &change).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(website) => (this.website, this.trouble) = (website, None),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn turn(&mut self, right: WebsiteRight, is_on: bool, cx: &mut Context<Self>) {
        let may = &mut self.website.may;
        may.retain(|other| *other != right);
        if is_on {
            may.push(right);
        }
        let may = Some(may.clone());
        self.change(ChangeWebsite { may, ..ChangeWebsite::default() }, cx);
    }

    fn rights(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let right = |id: &'static str, name: &'static str, right: WebsiteRight| {
            let this = cx.weak_entity();
            switch(id, name, self.website.may.contains(&right), cx, move |is_on, _, cx| {
                let _ = this.update(cx, |this, cx| this.turn(right, is_on, cx));
            })
        };
        part("Allowed without asking", cx)
            .child(right(
                "may-visit",
                "Open this website when something arrives, such as an email",
                WebsiteRight::Visit,
            ))
            .child(right("may-book", "Book, change and cancel appointments", WebsiteRight::Book))
            .child(right("may-send", "Send messages and forms", WebsiteRight::Send))
            .child(
                div().text_caption(&style).text_color(style.colors.text_secondary).child(
                    "It always asks before it pays, orders, deletes, agrees to something or changes your account.",
                ),
            )
    }

    /// Which AI reads the pages. None while there is no list yet.
    fn reader(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let listening = Assistant::listening(cx);
        let style = cx.style();
        let status = listening.read(cx).status()?;
        let usual = status.models.iter().find(|one| Some(&one.name) == status.model.as_ref());
        let default = Picked::from("Default").note(usual.map_or(String::new(), |one| one.name.clone()));
        let models =
            status.models.iter().map(|one| Picked::from(one.name.clone()).icon(icon(one)).note(where_it_runs(one)));
        let options: Vec<Picked> = std::iter::once(default).chain(models).collect();
        let names: Vec<String> = status.models.iter().map(|one| one.name.clone()).collect();
        let reader = self.website.reader.as_ref();
        let now = reader.and_then(|name| names.iter().position(|one| one == name)).map_or(0, |at| at + 1);
        let this = cx.weak_entity();
        let choice = Choice::new("reads", options, Some(now)).on_pick(move |picked, _, cx| {
            let reader = Some(picked.checked_sub(1).map(|at| names[at].clone()).unwrap_or_default());
            let _ = this.update(cx, |this, cx| this.change(ChangeWebsite { reader, ..ChangeWebsite::default() }, cx));
        });
        let about = "Reads the pages on this website, and answers in every chat where it has. Events and notes that it saves \
                     are read by your other AI models too.";
        Some(
            part("AI model", cx)
                .child(choice)
                .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(about)),
        )
    }

    fn way_in(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let style = cx.style();
        let forget = Button::new("forget-way", "Clear").small().on_click(cx.listener(|this, _, _, cx| {
            this.website.knows_way = false;
            this.change(ChangeWebsite { forget_way: true, ..ChangeWebsite::default() }, cx);
        }));
        let about = "Your hub repeats what you entered and selected when you signed in, such as your username. It never saves \
                     your password or codes. The steps are encrypted, and no AI can see them.";
        self.website.knows_way.then(|| {
            part("Saved sign-in steps", cx).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_caption(&style)
                            .text_color(style.colors.text_secondary)
                            .child(about),
                    )
                    .child(forget),
            )
        })
    }
}

fn part(name: &'static str, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    div().flex().flex_col().gap(px(10.)).child(div().text_strong(&style).child(name))
}

impl Render for Options {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't save").text(words));
        let reader = self.reader(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(self.rights(cx))
            .children(reader)
            .children(self.way_in(cx))
            .children(trouble)
            .child(dialog_buttons(done, div(), None, cx))
    }
}
