//! Everything that somebody has told their assistant, whatever it is about.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Window, div, px};
use hub_app::{AccessChip, Fact, Loaded, Standings, on_change, who_can_see_and_change};
use hub_client::protocol::{
    Audience,
    wiki::{AppliesTo, Topic, WikiCard, WikiTopic},
};
use hub_instructions_ui::{ABOUT_AUTOMATIONS, Instructions, everyone_after, on_their_own};
use hub_ui::{Card, PAGE_EDGE, Scrolls, in_order, intro, page_column, screen, section, signed_section};
use uuid::Uuid;

use crate::{
    INSTRUCTIONS,
    guide::{activity, line, toolbar},
    pages::Pages,
    reading::Leads,
};

/// Everything that the assistant has been told, in one place.
pub struct AllInstructions {
    pages: Entity<Pages>,
    standings: Entity<Standings>,
    topics: Loaded<Vec<WikiTopic>>,
    /// By what they apply to, and by who has that.
    each: HashMap<(AppliesTo, Vec<Audience>), Entity<Instructions>>,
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

    /// `whose` are the wikis that can say something about it, the one for new instructions first.
    fn about(
        &mut self,
        applies_to: AppliesTo,
        whose: Vec<Audience>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Instructions> {
        let key = (applies_to.clone(), whose.clone());
        if let Some(known) = self.each.get(&key) {
            return known.clone();
        }
        let new = cx.new(|cx| Instructions::of(vec![applies_to], whose, window, cx));
        self.each.insert(key, new.clone());
        new
    }

    /// Pages that somebody else has written, such as a CLAUDE.md, stand for themselves.
    fn whole(&self, shown: &[Uuid], cx: &mut Context<Self>) -> Option<AnyElement> {
        let pages = self.pages.clone();
        let cards = pages.read(cx).cards().iter();
        let cards = cards.filter(|card| card.applies_to == Some(AppliesTo::Everything) && !shown.contains(&card.id));
        let cards: Vec<WikiCard> = cards.cloned().collect();
        let rows = cards.iter().enumerate().map(|(at, card)| {
            let (of, id) = (card.of, card.id);
            let go = cx.listener(move |_, _, _, cx| cx.emit(Leads::To(of, id)));
            (id, line(card, None, at == 0, go, cx))
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| Card::new().flush().child(in_order("open-general", px(0.), rows)).into_any_element())
    }
}

impl Render for AllInstructions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let topics = self.topics.ready().cloned().unwrap_or_default();
        let general = self.about(AppliesTo::Everything, everyone_after(Audience::Private, cx), window, cx);
        let about = "Your assistant always follows these. If one needs a scheduled task, it is set up automatically and shown \
                     below the instruction. You choose who each one is visible to. They can change it as well, and their \
                     assistants follow it too.";
        let shown = general.read(cx).pages().map(|pages| pages.iter().map(|page| page.card.id).collect::<Vec<_>>());
        let others = shown.and_then(|shown| self.whole(&shown, cx));
        let every = section("Every chat", about, cx).child(general).children(others);
        let mut parts = vec![every.into_any_element()];
        for (at, topic) in topics.into_iter().enumerate() {
            let of = topic.audience;
            if topic.is_in_every_wiki {
                let is_automations = topic.applies_to == Topic::automations().into();
                let words = if is_automations { ABOUT_AUTOMATIONS } else { "" };
                let about = self.about(topic.applies_to, everyone_after(of, cx), window, cx);
                parts.push(section(topic.name, words, cx).child(about).into_any_element());
                continue;
            }
            let sign = AccessChip::for_all_of(("topic-seen", at), of, [Fact::in_the_database()], cx);
            let who = who_can_see_and_change(of, "these instructions", cx);
            let about = self.about(topic.applies_to, vec![of], window, cx);
            parts.push(signed_section(topic.name, sign, who, cx).child(about).into_any_element());
        }
        parts.extend(on_their_own(self.standings.read(cx), cx));
        let about = "What you want your assistant to do, and how. All instructions are here, also those that you add to a \
                     mail account or a project. You can also tell your assistant in a chat.";
        let content = div()
            .id("all-instructions")
            .size_full()
            .scrolls()
            .px(PAGE_EDGE)
            .pt(px(18.))
            .pb(px(48.))
            .child(page_column().gap(px(16.)).child(intro(about, cx)).children(parts));
        screen(toolbar(INSTRUCTIONS.name).right(activity()), content, cx)
    }
}
