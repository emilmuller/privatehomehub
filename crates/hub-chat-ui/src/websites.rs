//! The websites that the person is signed in to for the assistant.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{
    AccessChip, Account, Connected, Fact, IsFor, Loaded, Meant, ToConnect, failure, icon_of_model, icon_on_plate,
    online,
    words::{ago, capital},
};
use hub_client::protocol::{
    Audience,
    ai::{AiEvent, ChangeWebsite, Website, WebsiteRight},
};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, FormGroup, Icon, Kind, Notice, Picked, Tone, close_dialog, dialog_buttons,
    form_row, open_dialog, row, section, smooth, switch,
};
use hub_views::{models::where_it_runs, search::is_address};
use uuid::Uuid;

use crate::{assistant::Assistant, take_over};

pub struct Websites {
    all: Loaded<Vec<Website>>,
    trouble: Option<SharedString>,
}

impl Websites {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self { all: Loaded::Loading, trouble: None };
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
                let facts = [
                    Fact::new(Icon::Assistant, "Your assistant can use this website as you."),
                    Fact::new(Icon::Key, "Your assistant never sees your password."),
                ];
                let who = AccessChip::for_all_of(("who", index), Audience::Private, facts, cx).plain();
                let actions = vec![
                    who.into_any_element(),
                    options.into_any_element(),
                    open.into_any_element(),
                    remove.into_any_element(),
                ];
                row(front, website.site.clone(), about, actions, index == 0, cx)
            });
            let rows: Vec<_> = rows.collect();
            Card::new().flush().children(rows).into_any_element()
        })
    }
}

impl Connected for Websites {
    fn is_empty(&self) -> Option<bool> {
        match &self.all {
            Loaded::Loading => None,
            Loaded::Ready(all) => Some(all.is_empty()),
            Loaded::Failed(_) => Some(false),
        }
    }

    /// There are too many websites for a list. Somebody types the address of theirs.
    fn to_connect(&self, _: &App) -> Vec<ToConnect> {
        Vec::new()
    }

    fn understands(&self, words: &str, _: &App) -> Vec<(Meant, ToConnect)> {
        if is_address(words).is_none() {
            return Vec::new();
        }
        let address = words.to_owned();
        let host = words.split("://").last().and_then(|rest| rest.split('/').next()).unwrap_or(words);
        let website = ToConnect {
            key: "website".into(),
            name: format!("Sign in to {}", host.trim_start_matches("www.")).into(),
            about: "Your assistant can then use this website as you. It never sees your password".into(),
            kind: "Website for your assistant",
            is_for: IsFor::Always(Audience::Private),
            sign: icon_on_plate(Icon::Globe),
            connect: Rc::new(move |window, cx| take_over::sign_in(&address, None, window, cx)),
        };
        vec![(Meant::Otherwise, website)]
    }
}

impl Render for Websites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = "Your assistant can use these websites as you, for example to order groceries, read a letter from your \
                     doctor or book an appointment. If a website signs you out, your assistant asks before it goes there \
                     again.";
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't sign out").text(words));
        section("Signed-in websites", about, cx).child(smooth("trouble").children(trouble)).child(self.list(cx))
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

    fn rights(&self, cx: &Context<Self>) -> FormGroup {
        let right = |id: &'static str, name: &'static str, right: WebsiteRight| {
            let this = cx.weak_entity();
            switch(id, name, self.website.may.contains(&right), cx, move |is_on, _, cx| {
                let _ = this.update(cx, |this, cx| this.turn(right, is_on, cx));
            })
        };
        FormGroup::new()
            .title("Allowed without asking")
            .child(right(
                "may-visit",
                "Open this website when something arrives, such as an email",
                WebsiteRight::Visit,
            ))
            .child(right("may-book", "Book, change and cancel appointments", WebsiteRight::Book))
            .child(right("may-send", "Send messages and forms", WebsiteRight::Send))
            .note("It always asks before it pays, orders, deletes, agrees to something or changes your account.")
    }

    /// Which AI reads the pages. None while there is no list yet.
    fn reader(&self, cx: &mut Context<Self>) -> Option<FormGroup> {
        let listening = Assistant::listening(cx);
        let status = listening.read(cx).status()?;
        let usual = status.models.iter().find(|one| Some(&one.name) == status.model.as_ref());
        let default = Picked::from("Default").note(usual.map_or(String::new(), |one| one.name.clone()));
        let models = status
            .models
            .iter()
            .map(|one| Picked::from(one.name.clone()).icon(icon_of_model(one)).note(where_it_runs(one)));
        let options: Vec<Picked> = std::iter::once(default).chain(models).collect();
        let names: Vec<String> = status.models.iter().map(|one| one.name.clone()).collect();
        let reader = self.website.reader.as_ref();
        let now = reader.and_then(|name| names.iter().position(|one| one == name)).map_or(0, |at| at + 1);
        let this = cx.weak_entity();
        let choice = Choice::new("reads", options, Some(now)).label("AI model").on_pick(move |picked, _, cx| {
            let reader = Some(picked.checked_sub(1).map(|at| names[at].clone()).unwrap_or_default());
            let _ = this.update(cx, |this, cx| this.change(ChangeWebsite { reader, ..ChangeWebsite::default() }, cx));
        });
        let about = "Reads the pages on this website, and answers in every chat where it has. Events and notes that it saves \
                     are read by your other AI models too.";
        Some(FormGroup::new().child(choice).note(about))
    }

    fn way_in(&self, cx: &Context<Self>) -> Option<FormGroup> {
        let forget = Button::new("forget-way", "Clear").small().on_click(cx.listener(|this, _, _, cx| {
            this.website.knows_way = false;
            this.change(ChangeWebsite { forget_way: true, ..ChangeWebsite::default() }, cx);
        }));
        let about = "Your hub repeats what you entered and selected when you signed in, such as your username. It never saves \
                     your password or codes. The steps are encrypted, and no AI can see them.";
        let row = || form_row("Saved sign-in steps", forget, cx);
        self.website.knows_way.then(|| FormGroup::new().child(row()).note(about))
    }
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
