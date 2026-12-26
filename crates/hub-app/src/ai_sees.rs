//! Asks people once whether the AI may look at something by itself, and lets them change that later. Each part of the hub
//! that sends something to a model in the background does it in this way, so that people always see what is sent, to whom
//! and what it costs before anything is.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px};
use hub_client::{
    Session,
    protocol::{
        Audience,
        ai::{AiChoice, AiMaySee, AiSees, LetAiSee},
    },
};
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, offer, on_off, row, smooth};

use crate::{ASSISTANT_MAY, Account, Loaded, did_not_work, go_to_part, online, seen_by_icon, words::listed};

/// What people read about it.
struct Words {
    question: &'static str,
    /// The same if it is only about what nobody else sees.
    own_question: &'static str,
    /// The same if it is only about what is in groups.
    groups_question: &'static str,
    /// What it is good for.
    does: &'static str,
    /// What is sent, at the beginning of a sentence.
    sends: &'static str,
    /// What goes with it.
    along: &'static str,
    /// What it is about, for everybody at home, in groups and for this person only.
    names: [&'static str; 3],
}

fn words(what: AiSees) -> Words {
    match what {
        AiSees::Photos => Words {
            question: "Let AI look at your photos?",
            own_question: "Let AI look at your private photos?",
            groups_question: "Let AI look at photos in your groups?",
            does: "AI can name albums, choose covers, pick the best of similar photos and recognize documents.",
            sends: "Small copies of some photos",
            along: "their date, place, tagged names and calendar events",
            names: ["Shared photos", "Photos in groups", "Private photos"],
        },
        AiSees::Other => Words {
            question: "Let AI look at this?",
            own_question: "Let AI look at this?",
            groups_question: "Let AI look at this?",
            does: "",
            sends: "Some of it",
            along: "the date",
            names: ["Shared", "Groups", "Private"],
        },
    }
}

/// The place of a space among the names in [`Words`].
fn place(space: Audience) -> usize {
    match space {
        Audience::Home => 0,
        Audience::Circle(_) => 1,
        Audience::Private => 2,
    }
}

/// What the AI may look at, as the hub says.
struct Answers {
    what: AiSees,
    all: Loaded<Vec<AiMaySee>>,
}

impl Answers {
    fn follow<V: 'static>(
        what: AiSees,
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + Clone + 'static,
    ) -> Self {
        // The hub tells the same when somebody chooses another model.
        let ask = |session: Session| async move { session.ai().may_see().await };
        Loaded::follow(cx, &["order"], move |this: &mut V| &mut place(this).all, ask);
        Self { what, all: Loaded::Loading }
    }

    fn all(&self) -> impl Iterator<Item = &AiMaySee> {
        self.all.ready().into_iter().flatten().filter(|one| one.what == self.what)
    }

    /// Seen at once. The hub says the same a moment later.
    fn set<V: 'static>(
        &mut self,
        allowed: bool,
        is_meant: impl Fn(&AiMaySee) -> bool,
        cx: &mut Context<V>,
        place: impl Fn(&mut V) -> &mut Self + 'static,
    ) {
        let what = self.what;
        let mut spaces = Vec::new();
        for one in self.all.ready_mut().into_iter().flatten().filter(|one| one.what == what && one.yours) {
            if is_meant(one) {
                (one.allowed, one.asks) = (allowed, false);
                spaces.push(one.space);
            }
        }
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let mut all = None;
            for space in spaces {
                all = Some(session.ai().let_see(LetAiSee { what, space, allowed }).await?);
            }
            Ok(all)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(all)) => place(this).all = Loaded::Ready(all),
                    Ok(None) => {}
                    Err(error) => {
                        did_not_work("Couldn't save your choice.", &error, cx);
                        // What it was before is on the hub.
                        let session = Account::session(cx);
                        let again = online(cx, async move { session.ai().may_see().await });
                        cx.spawn(async move |this, cx| {
                            let Ok(all) = again.await else { return };
                            let _ = this.update(cx, |this: &mut V, cx| {
                                place(this).all = Loaded::Ready(all);
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

/// The question, for the top of a page. It takes no room once somebody has answered it, and there is none for a model that
/// runs at home. Show it when there is something to look at.
pub struct AskAiSees(Answers);

impl AskAiSees {
    pub fn new(what: AiSees, cx: &mut Context<Self>) -> Self {
        Self(Answers::follow(what, cx, |this: &mut Self| &mut this.0))
    }

    fn answer(&mut self, allowed: bool, cx: &mut Context<Self>) {
        self.0.set(allowed, |one| one.asks, cx, |this| &mut this.0);
    }

    fn card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asks: Vec<&AiMaySee> = self.0.all().filter(|one| one.asks && one.model.is_some()).collect();
        let text = asked(self.0.what, &asks)?;
        let words = words(self.0.what);
        let is_only = |at| asks.iter().all(|one| place(one.space) == at);
        let question = match () {
            () if is_only(2) => words.own_question,
            () if is_only(1) => words.groups_question,
            () => words.question,
        };
        let no =
            Button::new("let-ai-not-see", "Don't allow").on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)));
        let yes =
            Button::new("let-ai-see", "Allow").primary().on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)));
        let buttons = vec![no.into_any_element(), yes.into_any_element()];
        Some(div().pt(px(12.)).child(offer(Icon::Assistant, question, text, buttons, cx)).into_any_element())
    }
}

impl Render for AskAiSees {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        smooth("ask-ai-sees").children(self.card(cx))
    }
}

/// What people agree to: what it is good for, what is sent to whom, and what it costs. None if there is nothing to ask.
fn asked(what: AiSees, asks: &[&AiMaySee]) -> Option<String> {
    let words = words(what);
    let mut to: Vec<(String, Vec<String>)> = Vec::new();
    for (one, model) in asks.iter().filter_map(|one| Some((one, one.model.as_ref()?))) {
        let name = words.names[place(one.space)].to_lowercase();
        let model = with_provider(model);
        match to.iter_mut().find(|(other, _)| *other == model) {
            Some((_, names)) if names.contains(&name) => {}
            Some((_, names)) => names.push(name),
            None => to.push((model, vec![name])),
        }
    }
    let whom = match to.as_slice() {
        [] => return None,
        [(only, _)] => only.clone(),
        // Somebody has chosen another model for their own.
        several => {
            let several = several.iter().map(|(model, names)| format!("{model} ({})", listed(names)));
            listed(several)
        }
    };
    let costs: Vec<Costs> = asks.iter().filter_map(|one| costs(one, asks)).collect();
    // A limit for some of it says nothing about the rest.
    let unknown = costs.iter().find(|costs| matches!(costs, Costs::Unknown(_)));
    let costs = unknown.or(costs.first()).map(|costs| match costs {
        Costs::UpTo(most) => format!("This costs up to ${most} a month."),
        Costs::Unknown(model) => format!("There's no spending limit, because the price of {model} isn't set."),
    });
    let sent = format!("{} are sent to {whom} with {}.", words.sends, words.along);
    Some([words.does.to_owned(), sent].into_iter().chain(costs).collect::<Vec<_>>().join(" "))
}

enum Costs<'a> {
    /// So many dollars a month.
    UpTo(f64),
    /// Nobody has told the hub what this model costs.
    Unknown(&'a str),
}

/// What it costs to let the AI look at all of `these`. None if it is free, or part of what somebody pays anyway.
fn costs<'a>(one: &'a AiMaySee, these: &[&AiMaySee]) -> Option<Costs<'a>> {
    let model = one.model.as_ref().filter(|model| !model.at_home && !model.plan)?;
    Some(match one.most {
        Some(_) => {
            // The home has one limit for everything that it pays for.
            let (own, shared): (Vec<_>, Vec<_>) = these.iter().partition(|one| one.space == Audience::Private);
            let most = |all: Vec<&&AiMaySee>| all.iter().filter_map(|one| one.most).fold(0., f64::max);
            Costs::UpTo(most(own) + most(shared))
        }
        None => Costs::Unknown(&model.name),
    })
}

/// Who runs it, unless its name says so.
pub fn with_provider(model: &AiChoice) -> String {
    match model.name.contains(&model.provider) {
        true => model.name.clone(),
        false => format!("{} from {}", model.name, model.provider),
    }
}

/// The same with switches, for a page of settings: a row for what everybody at home sees, for groups and for what is
/// private.
pub struct AiSeesRows(Answers);

impl AiSeesRows {
    pub fn new(what: AiSees, cx: &mut Context<Self>) -> Self {
        Self(Answers::follow(what, cx, |this: &mut Self| &mut this.0))
    }

    /// What it does and what is sent. None as long as there is no AI.
    pub fn about(&self) -> Option<SharedString> {
        let words = words(self.0.what);
        let mut models = self.0.all().filter_map(|one| one.model.as_ref()).peekable();
        models.peek()?;
        let gets = match models.all(|model| model.at_home) {
            true => String::new(),
            false => format!(" It gets {} with {}.", words.sends.to_lowercase(), words.along),
        };
        Some(format!("{}{gets}", words.does).into())
    }

    fn row(&self, at: usize, is_first: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = words(self.0.what);
        let these: Vec<&AiMaySee> = self.0.all().filter(|one| place(one.space) == at).collect();
        let one = *these.iter().find(|one| one.yours).or(these.first())?;
        let on = these.iter().any(|one| one.allowed);
        let text = match &one.model {
            None => "No AI model is set up".into(),
            Some(_) if !on && !one.yours => "Off. Only an administrator can turn this on.".into(),
            Some(model) if model.at_home && on => format!("Analyzed by {} at home", model.name),
            Some(model) if model.at_home => format!("Off. {} runs at home and is free.", model.name),
            Some(model) => {
                let whom = with_provider(model);
                let sent = if on { format!("Sent to {whom}") } else { format!("Off. When on, sent to {whom}") };
                match costs(one, &these) {
                    // The home pays for groups too, and has one limit for both.
                    Some(Costs::UpTo(most)) if at == 1 => {
                        format!("{sent}, included in the ${most} a month for {}", words.names[0].to_lowercase())
                    }
                    Some(Costs::UpTo(most)) => format!("{sent} for up to ${most} a month"),
                    Some(Costs::Unknown(_)) => format!("{sent} without a spending limit, because its price isn't set"),
                    None => sent,
                }
            }
        };
        let icon = seen_by_icon(one.space).size(px(20.)).text_color(cx.style().colors.accent_text);
        let title = words.names[at];
        let mut actions = Vec::new();
        // Whose model it is decides who can choose another one.
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if at == 2 || is_in_charge {
            let (section, part) =
                if at == 2 { (ASSISTANT_MAY, "Models by task") } else { ("ai-models", "Models by task") };
            let model = Button::new(("ai-sees-model", at), "Change model")
                .kind(Kind::Subtle)
                .on_click(move |_, _, cx| go_to_part(section, part, cx));
            actions.push(model.into_any_element());
        }
        if one.yours {
            let turn = cx.listener(move |this: &mut Self, on: &bool, _, cx| {
                this.0.set(*on, |one| place(one.space) == at, cx, |this| &mut this.0);
            });
            let id = ["ai-sees-shared", "ai-sees-groups", "ai-sees-private"][at];
            let turn = on_off(id, title, on, cx, move |on, window, cx| turn(&on, window, cx));
            actions.push(turn.into_any_element());
        }
        Some(row(icon, title, text, actions, is_first, cx).into_any_element())
    }
}

impl Render for AiSeesRows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        for at in 0..3 {
            rows.extend(self.row(at, rows.is_empty(), cx));
        }
        Card::new().flush().children(rows)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn one(space: Audience, name: &str, most: Option<f64>) -> AiMaySee {
        let model = AiChoice { name: name.into(), provider: "Claude".into(), ..AiChoice::default() };
        AiMaySee { what: AiSees::Photos, space, model: Some(model), allowed: false, asks: true, yours: true, most }
    }

    #[test]
    fn says_what_it_costs_and_who_gets_it() {
        let (shared, own) = (one(Audience::Home, "Opus", Some(2.)), one(Audience::Private, "Opus", Some(2.)));
        let group = |id| one(Audience::Circle(Uuid::from_u128(id)), "Opus", Some(2.));
        let text = asked(AiSees::Photos, &[&shared, &group(1), &group(2), &own]).unwrap();
        assert!(text.contains("are sent to Opus from Claude with their date"), "{text}");
        assert!(text.ends_with("This costs up to $4 a month."), "{text}");

        let text = asked(AiSees::Photos, &[&own]).unwrap();
        assert!(text.ends_with("This costs up to $2 a month."), "{text}");

        let other = one(Audience::Private, "Haiku", None);
        let text = asked(AiSees::Photos, &[&shared, &other]).unwrap();
        assert!(text.contains("Opus from Claude (shared photos) and Haiku from Claude (private photos)"), "{text}");
        assert!(text.ends_with("There's no spending limit, because the price of Haiku isn't set."), "{text}");
        assert_eq!(asked(AiSees::Photos, &[]), None);
    }
}
