//! The page of the wiki with everything that somebody has told their assistant, whatever it is about.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Window, div, px};
use hub_app::{AccessChip, Fact, Loaded, Standings, audiences, on_change, who_can_see_and_change};
use hub_client::protocol::{
    Audience,
    search::Named,
    wiki::{AppliesTo, WikiCard, WikiTopic},
};
use hub_instructions_ui::{Instructions, on_their_own};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Icon, PAGE_EDGE, Scrolls, StyledText, Toolbar, in_order, intro, page_column,
    screen, section, section_with, short_row, signed_section,
};

use crate::{pages::Pages, reading::Leads, sign::sign};

/// Everything that the assistant has been told, in one place.
pub struct AllInstructions {
    pages: Entity<Pages>,
    standings: Entity<Standings>,
    topics: Loaded<Vec<WikiTopic>>,
    /// By what they apply to, and by who has that.
    each: HashMap<(AppliesTo, Option<Audience>), Entity<Instructions>>,
}

impl EventEmitter<Leads> for AllInstructions {}

impl AllInstructions {
    pub fn new(pages: &Entity<Pages>, cx: &mut Context<Self>) -> Self {
        cx.observe(pages, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &["wiki", "mailboxes", "projects"],
            |this: &mut Self| &mut this.topics,
            |session| async move { session.wiki_topics().await },
        );
        on_change(cx, &["accounts"], |_, cx| cx.notify());
        let standings = Standings::of(cx);
        cx.observe(&standings, |_, _, cx| cx.notify()).detach();
        Self { pages: pages.clone(), standings, topics: Loaded::Loading, each: HashMap::new() }
    }

    /// `whose` wiki it is in, if there is only one that can say something about it.
    fn about(
        &mut self,
        applies_to: AppliesTo,
        whose: Option<Audience>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Instructions> {
        let key = (applies_to.clone(), whose);
        if let Some(known) = self.each.get(&key) {
            return known.clone();
        }
        let whose = match whose {
            Some(whose) => vec![whose],
            None => {
                let mut whose = audiences(cx);
                whose.sort_by_key(|of| *of != Audience::Private);
                whose
            }
        };
        let new = cx.new(|cx| Instructions::of(vec![applies_to], whose, window, cx));
        self.each.insert(key, new.clone());
        new
    }

    /// Pages that the assistant reads when it does something. Nothing if there are none.
    fn read_when_needed(
        &self,
        id: &'static str,
        cards: &[WikiCard],
        is_wanted: impl Fn(&AppliesTo) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wanted = cards.iter().filter(|card| card.applies_to.as_ref().is_some_and(&is_wanted));
        let rows: Vec<_> = wanted
            .enumerate()
            .map(|(at, card)| {
                let (of, page) = (card.of, card.id);
                let open = Button::new((id, at), "Open")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, page))));
                let seen = AccessChip::new((id, page.as_u64_pair().1), Named::wiki_page(page), of).plain();
                let actions = vec![seen.into_any_element(), open.into_any_element()];
                let sign = sign(card, px(20.), cx);
                (page, short_row(sign, card.name.clone(), card.about.clone(), actions, at == 0, cx))
            })
            .collect();
        (!rows.is_empty()).then(|| Card::new().flush().child(in_order(id, px(0.), rows)).into_any_element())
    }
}

impl Render for AllInstructions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let topics = self.topics.ready().cloned().unwrap_or_default();
        let cards = self.pages.read(cx).cards().to_vec();
        let general = self.about(AppliesTo::Everything, None, window, cx);
        let about = "Your assistant always follows these. If one needs a scheduled task, it is set up automatically and shown \
                     below the instruction. You choose who each one is visible to. They can change it as well, and their \
                     assistants follow it too.";
        // Pages that somebody else has written, such as a CLAUDE.md, stand for themselves.
        let shown = general.read(cx).pages().map(|pages| pages.iter().map(|page| page.card.id).collect::<Vec<_>>());
        let others = shown.and_then(|shown| {
            let others: Vec<WikiCard> = cards.iter().filter(|card| !shown.contains(&card.id)).cloned().collect();
            self.read_when_needed("open-general", &others, |about| *about == AppliesTo::Everything, cx)
        });
        let every = section("Every chat", about, cx).child(general).children(others);
        let mut parts = vec![every.into_any_element()];
        for (at, topic) in topics.into_iter().enumerate() {
            let of = topic.audience;
            let sign = AccessChip::for_all_of(("topic-seen", at), of, [Fact::in_the_database()], cx);
            let who = who_can_see_and_change(of, "these instructions", cx);
            let about = self.about(topic.applies_to, Some(of), window, cx);
            parts.push(signed_section(topic.name, sign, who, cx).child(about).into_any_element());
        }
        parts.extend(on_their_own(self.standings.read(cx), cx));
        let is_skill = |about: &AppliesTo| *about == AppliesTo::WhenItFits;
        let skills = self.read_when_needed("open-skill", &cards, is_skill, cx).unwrap_or_else(|| {
            let nothing = div().px(CARD_EDGE).py(px(12.)).text_note(&cx.style()).child("No skills yet");
            Card::new().flush().child(nothing).into_any_element()
        });
        let about = "How your assistant does something. It reads a skill when it needs it.";
        let add = Button::new("add-skill", "Add skill").icon(Icon::Add);
        let add = add.on_click(|_, window, cx| hub_connectors_ui::add_skill(window, cx));
        parts.push(section_with("Skills", about, Some(add), cx).child(skills).into_any_element());
        let is_used = |about: &AppliesTo| matches!(about, AppliesTo::Topic(topic) if topic.is_used());
        if let Some(used) = self.read_when_needed("open-used", &cards, is_used, cx) {
            let about = "How to use them. Your assistant adds what it learns.";
            parts.push(section("Websites and tables", about, cx).child(used).into_any_element());
        }
        let about = "What you want your assistant to do, and how. You can also tell it in a chat.";
        let content = div()
            .id("wiki-instructions")
            .size_full()
            .scrolls()
            .px(PAGE_EDGE)
            .pt(px(18.))
            .pb(px(48.))
            .child(page_column().gap(px(16.)).child(intro(about, cx)).children(parts));
        screen(Toolbar::new("Instructions").inner(), content, cx)
    }
}
