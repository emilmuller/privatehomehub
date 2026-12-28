//! All skills: how the assistant does certain kinds of work. Each is a `SKILL.md`, with files if it needs any. Below them
//! are those that come with the hub and that nobody here has added yet.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Entity, EventEmitter, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_chat_ui::ask;
use hub_client::protocol::{
    skills::{INCLUDED, Lead},
    wiki::{AppliesTo, WikiCard},
};
use hub_connectors_ui::{add_skill, review_skill};
use hub_ui::{
    Button, Card, Icon, Notice, PAGE_EDGE, Picked, Scrolls, Tone, Toolbar, empty_page, in_order, intro, menu,
    page_column, row_icon, screen, section, short_row, smooth,
};
use hub_words::search_key;

use crate::{
    SKILLS,
    guide::{self, activity, line},
    pages::Pages,
    reading::Leads,
};

const ABOUT: &str = "A skill teaches your assistant how to do a certain kind of work. It's a SKILL.md, a text with the \
                     steps, and can have files such as templates. Skills from Claude and other apps work here too.";

pub struct AllSkills {
    pages: Entity<Pages>,
    /// What comes with the hub.
    included: Loaded<Vec<Lead>>,
    /// The one that is about to open.
    opening: Option<String>,
    trouble: Option<SharedString>,
}

impl EventEmitter<Leads> for AllSkills {}

impl AllSkills {
    pub fn new(pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        cx.observe(pages, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &["wiki"],
            |this: &mut Self| &mut this.included,
            |session| async move {
                let mut leads = session.look_for_skills("").await?.leads;
                leads.retain(|lead| lead.link.starts_with(INCLUDED) && !lead.is_added);
                Ok(leads)
            },
        );
        Self { pages: pages.clone(), included: Loaded::Loading, opening: None, trouble: None }
    }

    /// Shows every word of it before anybody adds it.
    fn open(&mut self, link: String, window: &mut Window, cx: &mut Context<Self>) {
        (self.opening, self.trouble) = (Some(link.clone()), None);
        let (session, there) = (Account::session(cx), window.window_handle());
        cx.ask(async move { session.look_for_skills(&link).await }, move |this, answer, cx| {
            this.opening = None;
            match answer {
                Ok(found) => {
                    if let Some(package) = found.package {
                        cx.defer(move |cx| {
                            let _ = there.update(cx, |_, window, cx| review_skill(package, window, cx));
                        });
                    }
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn own(&self, cards: &[WikiCard], cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut skills: Vec<&WikiCard> = cards.iter().filter(|card| card.is_skill()).collect();
        skills.sort_by_cached_key(|card| search_key(&card.name));
        let rows = skills.into_iter().enumerate().map(|(at, card)| {
            let used = match card.applies_to {
                Some(AppliesTo::WhenAsked) => Some("Only when asked"),
                Some(AppliesTo::Never) => Some("Off"),
                _ => None,
            };
            let (of, id) = (card.of, card.id);
            let go = cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id)));
            (id, line(card, used, at == 0, go, cx))
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| {
            let rows = Card::new().flush().child(in_order("skills", px(0.), rows));
            section("Your skills", "", cx).child(rows).into_any_element()
        })
    }

    fn included(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let leads = self.included.ready().filter(|leads| !leads.is_empty())?;
        let rows = leads.iter().enumerate().map(|(at, lead)| {
            let link = lead.link.clone();
            let add = Button::new(("add", at), "Add")
                .busy(self.opening.as_ref() == Some(&lead.link))
                .on_click(cx.listener(move |this, _, window, cx| this.open(link.clone(), window, cx)));
            let actions = vec![add.into_any_element()];
            let icon = row_icon(SKILLS.icon, cx);
            (lead.link.clone(), short_row(icon, lead.name.clone(), lead.about.clone(), actions, at == 0, cx))
        });
        let rows = Card::new().flush().child(in_order("included", px(0.), rows.collect::<Vec<_>>()));
        let about = "Your assistant can use them once you add them.";
        Some(section("Included with your hub", about, cx).child(rows).into_any_element())
    }

    fn toolbar(&self) -> Toolbar {
        let options = vec![
            Picked::from("Find or import").note("From a website, GitHub or a file").icon(Icon::Search),
            Picked::from("Write it yourself").note("A name, a description and the steps").icon(Icon::Edit),
            Picked::from("Create with assistant")
                .note("It asks what you need and writes the skill")
                .icon(Icon::Assistant),
        ];
        let add = Button::new("add-skill", "Add skill").icon(Icon::Add).primary();
        let add = menu("add-skill-menu", add, Anchor::TopRight, options, |index, window, cx| match index {
            0 => add_skill(window, cx),
            1 => guide::write_skill(cx),
            _ => ask("Help me create a new skill. Ask me what it should do.".into(), cx),
        });
        guide::toolbar(SKILLS.name).right(activity()).right(add)
    }
}

impl Render for AllSkills {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let pages = self.pages.read(cx);
        let body = match pages.loaded().ready().cloned() {
            None => pages.loaded().show(cx, |_| div().into_any_element()),
            Some(cards) => {
                let (own, included) = (self.own(&cards, cx), self.included(cx));
                if own.is_none() && included.is_none() && trouble.is_none() && self.included.ready().is_some() {
                    return screen(self.toolbar(), empty_page(SKILLS.icon, "No skills yet", ABOUT, cx), cx);
                }
                let parts = div().flex().flex_col().gap(px(16.)).child(intro(ABOUT, cx)).children(own);
                parts.child(smooth("included").children(included)).into_any_element()
            }
        };
        let content =
            div().id("all-skills").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
                page_column().gap(px(16.)).child(smooth("trouble").in_gap(px(16.)).children(trouble)).child(body),
            );
        screen(self.toolbar(), content, cx)
    }
}
