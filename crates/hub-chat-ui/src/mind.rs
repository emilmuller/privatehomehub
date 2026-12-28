//! What the AI is called and what it may do, in the settings. What it knows is in the wiki.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window, div, px};
use hub_app::{
    ASSISTANT_MAY, Account, AskHub, INSTRUCTIONS, Loaded, Part, SKILLS, Section, Seen, failure, go_to, go_to_part,
    keep_in, words::ago,
};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, Permission},
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, in_order, leads_to, page, row, row_icon, section,
};

use crate::{assistant::Assistant, autonomy::HowMuch, naming::Naming};

pub const MIND: Section =
    Section::new(ASSISTANT_MAY, "Assistant", Icon::Assistant, |window, cx| Mind::of(window, cx).into())
        .seen(Seen::Each)
        .setting()
        .also("name of the assistant, rename the assistant")
        .parts(&[
            Part::of("Autonomy", Icon::Shield)
                .also("what the ai may do, stop asking me, ai permissions, let it decide"),
            Part::of("Permissions", Icon::Shield).titled("Always allowed").also("ai permissions, stop asking me"),
        ]);

pub struct Mind {
    how_much: Entity<HowMuch>,
    permissions: Loaded<Vec<Permission>>,
    trouble: Option<gpui_kit::SharedString>,
    naming: Entity<Naming>,
}

impl Mind {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            how_much: cx.new(|cx| HowMuch::new(cx)),
            permissions: Loaded::Loading,
            trouble: None,
            naming: cx.new(|cx| Naming::new(window, cx)),
        };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::PermissionsChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.permissions, async move { ai.permissions().await });
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.ask(call, |this, answer, cx| {
            this.trouble = answer.err().map(|error| failure(&error, cx));
            if this.trouble.is_some() {
                // What was shown ahead of the hub may not be true.
                this.load(cx);
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn take(&mut self, key: String, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.permissions {
            all.retain(|permission| permission.key != key);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_permission(&key).await }, cx);
    }

    fn trouble(&self) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        Some(Notice::new(Tone::Caution, "Something went wrong").text(words).into_any_element())
    }

    /// What it goes by, and where each of these is.
    fn knows(&self, cx: &Context<Self>) -> AnyElement {
        let lead = |id: &'static str, icon, name: &'static str, about: &'static str, go: fn(&mut App)| {
            let line = row(row_icon(icon, cx), name, about, Vec::new(), id == INSTRUCTIONS, cx);
            leads_to(line, id, name, move |_, _, cx| go(cx), cx)
        };
        let all = Card::new()
            .flush()
            .child(lead(INSTRUCTIONS, Icon::Named("checklist"), "Instructions", "What you want it to do", |cx| {
                go_to(INSTRUCTIONS, cx)
            }))
            .child(lead(SKILLS, Icon::Idea, "Skills", "How to do certain kinds of work", |cx| go_to(SKILLS, cx)))
            .child(lead("memories", Icon::Notes, "Memories", "What it remembers from your chats, in the wiki", |cx| {
                go_to_part("wiki", "Memories", cx)
            }));
        section("Personalization", "Your assistant uses these in its work.", cx).child(all).into_any_element()
    }

    /// Everything it may do.
    fn may(&self, cx: &Context<Self>) -> AnyElement {
        let autonomy = "How much your assistant does without being asked. Even at the highest level, it asks before \
                        writing to people outside your home, paying for something, unlocking a door or deleting \
                        something permanently.";
        let always = "Your assistant asks before it shares anything private. Permissions you choose to always allow are \
                      listed here.";
        section("Autonomy", autonomy, cx)
            .child(self.how_much.clone())
            .child(section("Always allowed", always, cx).child(self.allowed(cx)))
            .into_any_element()
    }

    fn allowed(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        self.permissions.show(cx, |all| {
            if all.is_empty() {
                let none =
                    div().text_body(&style).text_color(style.colors.text_secondary).child("No saved permissions");
                return Card::new().child(none).into_any_element();
            }
            let rows = all.iter().enumerate().map(|(index, permission)| {
                let key = permission.key.clone();
                let take = Button::new(("take", index), "Remove")
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                let (about, allowed) = (permission.about.clone(), format!("Allowed {}", ago(permission.created_at)));
                let take = vec![take.into_any_element()];
                (permission.key.clone(), row(row_icon(Icon::Shield, cx), about, allowed, take, index == 0, cx))
            });
            Card::new().flush().child(in_order("allowed", px(0.), rows)).into_any_element()
        })
    }
}

impl Render for Mind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.naming.clone())
            .children(self.trouble())
            .child(self.may(cx))
            .child(self.knows(cx));
        page("mind", "Assistant", "Name and permissions.", body, cx)
    }
}
