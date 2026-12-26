//! What the assistant does with new mail by itself, for each mailbox: whether it does, how the person wants it, and what
//! became of every email.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, online};
use hub_chat_ui::handling::{Arrivals, Needs};
use hub_client::protocol::{
    mail::{Change, MailAccess},
    wiki::{AppliesTo, Topic},
};
use hub_ui::{ActiveStyle, Button, Card, StyledText};
use hub_wiki_ui::Instructions;
use uuid::Uuid;

use crate::{mailbox::add_mailbox, post::Post};

/// What people call what comes in here.
pub const EMAIL: &str = "email";

/// The least that the assistant has to be allowed to do with a mailbox before it handles what comes in there.
pub const ENOUGH: MailAccess = MailAccess::Organize;

pub struct Automatic {
    post: Entity<Post>,
    mailboxes: Vec<(Uuid, SharedString, Entity<Arrivals>)>,
    /// What applies to all mail, if there are several mailboxes that have their own as well.
    for_all: Option<Entity<Instructions>>,
    /// The mailboxes that have their instructions on the page, and whether there were several of them then.
    instructed: (Vec<Uuid>, bool),
}

impl Automatic {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |this, _, cx| this.take_in(cx)).detach();
        let mut this = Self { post, mailboxes: Vec::new(), for_all: None, instructed: (Vec::new(), false) };
        this.take_in(cx);
        this
    }

    /// The mailboxes as they are now. What is shown of one stays when something else changes.
    fn take_in(&mut self, cx: &mut Context<Self>) {
        let Some(all) = self.post.read(cx).mailboxes.ready() else { return };
        let all: Vec<_> = all.iter().map(|one| (one.id, one.address.clone(), one.details.access)).collect();
        let mut known = std::mem::take(&mut self.mailboxes);
        for (id, address, access) in all {
            let view = match known.iter().position(|(known, ..)| *known == id) {
                Some(place) => known.swap_remove(place).2,
                None => {
                    let view = cx.new(|cx| {
                        Arrivals::at(Topic::mail_account(id), EMAIL, cx).marks_unread(|mail, cx| {
                            let session = Account::session(cx);
                            online(cx, async move { session.change_mail(vec![mail], Change::Read(false)).await })
                        })
                    });
                    cx.observe(&view, |_, _, cx| cx.notify()).detach();
                    view
                }
            };
            let needs = (access < ENOUGH).then(|| Needs {
                words: format!("Turning this on changes its access to {}.", ENOUGH.name()).into(),
                see_to: Rc::new(move |cx: &mut App| {
                    Post::of(cx).update(cx, |post, cx| post.let_assistant(id, ENOUGH, cx))
                }),
            });
            view.update(cx, |view, cx| view.set_needs(needs, cx));
            self.mailboxes.push((id, address.into(), view));
        }
        cx.notify();
    }

    /// Puts the instructions of each mailbox on the page. Whoever has only one mailbox has one place for all of them.
    fn show_instructions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_many = self.mailboxes.len() > 1;
        let now = (self.mailboxes.iter().map(|(id, ..)| *id).collect(), has_many);
        if now == self.instructed {
            return;
        }
        for (id, _, view) in &self.mailboxes {
            let own = AppliesTo::from(Topic::mail_account(*id));
            let about = if has_many { vec![own] } else { vec![Topic::mail().into(), own] };
            let instructions = cx.new(|cx| Instructions::own_together(about, window, cx));
            view.update(cx, |view, cx| view.set_instructions(instructions, cx));
        }
        self.for_all = has_many.then(|| cx.new(|cx| Instructions::own(Topic::mail(), window, cx)));
        self.instructed = now;
    }

    /// How many answers it waits for.
    pub fn questions(&self, cx: &App) -> usize {
        self.mailboxes.iter().map(|(.., view)| view.read(cx).questions()).sum()
    }
}

impl Render for Automatic {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.show_instructions(window, cx);
        let style = cx.style();
        let has_many = self.mailboxes.len() > 1;
        let each = self.mailboxes.iter().map(|(_, address, view)| {
            // With only one there is nothing to tell apart.
            let name = has_many.then(|| div().text_strong(&style).truncate().child(address.clone()));
            div().flex().flex_col().gap(px(8.)).children(name).child(view.clone())
        });
        let each: Vec<_> = each.collect();
        let nothing = (each.is_empty() && self.post.read(cx).mailboxes.ready().is_some()).then(|| {
            let add = Button::new("add-mailbox", "Add email account").on_click(|_, window, cx| add_mailbox(window, cx));
            let words = div().flex_1().min_w_0().text_body(&style).child("No email accounts");
            Card::new().child(div().flex().items_center().gap(px(16.)).child(words).child(add))
        });
        let is_on = self.mailboxes.iter().any(|(.., view)| view.read(cx).is_on());
        let for_all = self.for_all.clone().filter(|_| is_on).map(|instructions| {
            let name = div().text_strong(&style).child("Instructions for all mailboxes");
            div().flex().flex_col().gap(px(8.)).child(name).child(instructions)
        });
        div().flex().flex_col().gap(px(28.)).children(for_all).children(each).children(nothing)
    }
}
