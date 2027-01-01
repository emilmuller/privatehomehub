//! What the assistant goes by, in its window: all [instructions](crate::instructions), all [skills](crate::skills), or one
//! of them to read or to write. They are pages like those of the wiki, with versions, sources and people who can see them.
//! But they say how the assistant works and not what is known, so people find them with the assistant.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, ClickEvent, Context, Entity, FocusHandle, Subscription, Window, div};
use hub_app::{Print, go_to_and, keep_in, seen_sign};
use hub_chat_ui::{ASSISTANT, show_part};
use hub_client::protocol::{
    Audience,
    activity::Area,
    wiki::{AppliesTo, WikiCard, WikiPage},
};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, Toolbar, leads_to, row_icon, short_row, turns};
use uuid::Uuid;

use crate::{
    INSTRUCTIONS, SKILLS,
    deeds::print_page,
    editor::{Editor, EditorEvent, leave},
    instructions::AllInstructions,
    pages::Pages,
    reading::Leads,
    show_wiki_page,
    skills::AllSkills,
    whole::Whole,
};

/// What the list beside these pages has in it.
pub const LIST_NAME: &str = "Chats";

/// What a page says to the assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// What people want.
    Instructions,
    /// How to do one kind of work.
    Skill,
}

impl Told {
    /// Nothing for what is known, which is in the wiki.
    pub fn of(card: &WikiCard) -> Option<Self> {
        card.applies_to.as_ref().and_then(Self::by)
    }

    pub fn by(applies_to: &AppliesTo) -> Option<Self> {
        match applies_to {
            _ if applies_to.is_skill() => Some(Self::Skill),
            _ if applies_to.tells_the_assistant() => Some(Self::Instructions),
            _ => None,
        }
    }

    /// The name of the page with all of them.
    pub fn all(self) -> &'static str {
        match self {
            Self::Instructions => INSTRUCTIONS.name,
            Self::Skill => SKILLS.name,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Instructions => INSTRUCTIONS.icon,
            Self::Skill => SKILLS.icon,
        }
    }

    fn section(self) -> &'static str {
        match self {
            Self::Instructions => INSTRUCTIONS.id,
            Self::Skill => SKILLS.id,
        }
    }
}

/// Shows such a page in the window of the assistant, from anywhere in the app.
pub fn show(kind: Told, of: Audience, page: Uuid, cx: &mut App) {
    let go = move |window: &mut Window, cx: &mut App| {
        let guide = Guide::of(kind, window, cx);
        guide.update(cx, |guide, cx| guide.go(kind, Some((of, page)), window, cx));
        show_part(kind.section(), guide, window, cx);
    };
    go_to_and(ASSISTANT.id, go, cx);
}

/// Begins a new skill there.
pub fn write_skill(cx: &mut App) {
    let write = |window: &mut Window, cx: &mut App| {
        let guide = Guide::of(Told::Skill, window, cx);
        guide.update(cx, |guide, cx| guide.write(None, window, cx));
        show_part(SKILLS.id, guide, window, cx);
    };
    go_to_and(ASSISTANT.id, write, cx);
}

/// The toolbar of a page with all of them.
pub fn toolbar(name: &'static str) -> Toolbar {
    Toolbar::new(name).inner().places(LIST_NAME)
}

/// Shows what was changed in all of them lately, by whom and why.
pub fn activity() -> Button {
    Button::icon_only("activity", Icon::History, "Activity")
        .on_click(|_, window, cx| hub_activity_ui::open(Area::Assistant, window, cx))
}

/// One of them in a list, which leads to it. `used` says when it's used, unless that is always.
pub fn line(
    card: &WikiCard,
    used: Option<&'static str>,
    is_first: bool,
    go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let used = used.map(|used| div().text_caption(&cx.style()).child(used).into_any_element());
    let seen = seen_sign(("seen", card.id.as_u64_pair().1), card.of, cx).into_any_element();
    let actions = used.into_iter().chain([seen]).collect();
    let icon = row_icon(Told::of(card).map_or(Icon::Book, Told::icon), cx);
    let line = short_row(icon, card.name.clone(), card.about.clone(), actions, is_first, cx);
    leads_to(line, card.id, card.name.clone(), go, cx).into_any_element()
}

enum Shown {
    Instructions(Entity<AllInstructions>),
    Skills(Entity<AllSkills>),
    Page(Entity<Whole>),
    Editor(Entity<Editor>),
}

pub struct Guide {
    pages: Entity<Pages>,
    /// Which of the two lists it is, or leads back to.
    kind: Told,
    page: Option<(Audience, Uuid)>,
    shown: Shown,
    _hears: Subscription,
    focus: FocusHandle,
}

impl Guide {
    /// The one in this window. Most likely, somebody wants everything of this kind if there is none yet.
    fn of(kind: Told, window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| Self::new(kind, window, cx))
    }

    /// The same, with the list of everything of this kind.
    pub fn all(kind: Told, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let guide = Self::of(kind, window, cx);
        guide.update(cx, |guide, cx| guide.go(kind, None, window, cx));
        guide
    }

    fn new(kind: Told, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pages = Pages::all(cx);
        cx.observe(&pages, |_, _, cx| cx.notify()).detach();
        let (shown, hears) = Self::list(kind, &pages, window, cx);
        Self { pages, kind, page: None, shown, _hears: hears, focus: cx.focus_handle() }
    }

    fn list(kind: Told, pages: &Entity<Pages>, window: &mut Window, cx: &mut Context<Self>) -> (Shown, Subscription) {
        match kind {
            Told::Instructions => {
                let all = cx.new(|cx| AllInstructions::new(pages, cx));
                let hears = cx.subscribe_in(&all, window, Self::led);
                (Shown::Instructions(all), hears)
            }
            Told::Skill => {
                let all = cx.new(|cx| AllSkills::new(pages, cx));
                let hears = cx.subscribe_in(&all, window, Self::led);
                (Shown::Skills(all), hears)
            }
        }
    }

    /// Goes there, unless somebody still has to decide what happens to what they wrote.
    fn go(&mut self, kind: Told, page: Option<(Audience, Uuid)>, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever comes back to a list finds it as they left it.
        let is_there = match &self.shown {
            Shown::Instructions(_) => (kind, page) == (Told::Instructions, None),
            Shown::Skills(_) => (kind, page) == (Told::Skill, None),
            _ => false,
        };
        if is_there {
            return self.come(window, cx);
        }
        let show =
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.show(kind, page, window, cx);
        leave(self, self.editor(), show, window, cx);
    }

    fn editor(&self) -> Option<Entity<Editor>> {
        if let Shown::Editor(editor) = &self.shown { Some(editor.clone()) } else { None }
    }

    fn show(&mut self, kind: Told, page: Option<(Audience, Uuid)>, window: &mut Window, cx: &mut Context<Self>) {
        (self.kind, self.page) = (kind, page);
        (self.shown, self._hears) = match page {
            Some((of, id)) => {
                let list = (hub_chat_ui::LIST, hub_chat_ui::LIST_WIDTH);
                let page = cx.new(|cx| Whole::new(of, id, &self.pages, list, cx));
                let hears = cx.subscribe_in(&page, window, Self::led);
                (Shown::Page(page), hears)
            }
            None => Self::list(kind, &self.pages, window, cx),
        };
        self.come(window, cx);
    }

    fn come(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn led<T: 'static>(&mut self, _: &Entity<T>, leads: &Leads, window: &mut Window, cx: &mut Context<Self>) {
        match leads {
            Leads::To(of, id) => {
                let card = self.pages.read(cx).card(*of, *id);
                match card.map(Told::of) {
                    Some(Some(kind)) => {
                        self.go(kind, Some((*of, *id)), window, cx);
                        // The list beside it says which of the two this is.
                        let this = cx.entity();
                        window.defer(cx, move |window, cx| show_part(kind.section(), this, window, cx));
                    }
                    Some(None) => show_wiki_page(*of, *id, cx),
                    // It has just come to these people, so the list doesn't have it there yet.
                    None => self.go(self.kind, Some((*of, *id)), window, cx),
                }
            }
            Leads::Edit(page) => self.write(Some(page.clone()), window, cx),
            Leads::Away => self.go(self.kind, None, window, cx),
            Leads::Memory(..) | Leads::Tables | Leads::Table(_) | Leads::New(_) => crate::follow(leads.clone(), cx),
        }
    }

    /// Changes a page, or makes a new skill.
    fn write(&mut self, page: Option<Arc<WikiPage>>, window: &mut Window, cx: &mut Context<Self>) {
        let write = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let editor = cx.new(|cx| match &page {
                Some(page) => Editor::of(page, HashMap::new(), window, cx),
                None => Editor::skill(window, cx),
            });
            this._hears = cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                EditorEvent::Done(of, id) => this.show(this.kind, Some((*of, *id)), window, cx),
                EditorEvent::Cancel => this.go(this.kind, this.page, window, cx),
            });
            this.shown = Shown::Editor(editor);
            cx.notify();
        };
        leave(self, self.editor(), write, window, cx);
    }
}

impl Render for Guide {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown: AnyView = match &self.shown {
            Shown::Instructions(shown) => shown.clone().into(),
            Shown::Skills(shown) => shown.clone().into(),
            Shown::Page(shown) => shown.clone().into(),
            Shown::Editor(shown) => shown.clone().into(),
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|this, _: &Print, _, cx| {
                if let Shown::Page(page) = &this.shown
                    && let Some(subject) = page.read(cx).subject(cx)
                {
                    print_page(&subject, cx);
                }
            }))
            .child(turns("shown", shown, window, cx))
    }
}
