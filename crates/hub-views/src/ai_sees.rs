//! What the AI may look at by itself: what people read before they allow it, and what they have allowed. They always see
//! what is sent, to whom and what it costs before anything is.

use hub_protocol::{
    Audience,
    ai::{AiChoice, AiMaySee, AiSees},
};
use hub_words::listed;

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
    /// What it costs, for something that people begin themselves each time.
    costs: Option<&'static str>,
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
            costs: None,
        },
        AiSees::Uploads => Words {
            question: "Let AI organize your uploads?",
            own_question: "Let AI organize your uploads?",
            groups_question: "Let AI organize your uploads?",
            does: "You upload without choosing a folder. AI finds the right one, and gives files with names like \
                   scan_0042.pdf a better name. You can undo it.",
            sends: "Names and parts of the files",
            along: "the names of your folders",
            names: ["Shared uploads", "Uploads in groups", "Uploads without a folder"],
            costs: Some("Each upload costs about as much as a question to the assistant."),
        },
        AiSees::Other => Words {
            question: "Let AI look at this?",
            own_question: "Let AI look at this?",
            groups_question: "Let AI look at this?",
            does: "",
            sends: "Some of it",
            along: "the date",
            names: ["Shared", "Groups", "Private"],
            costs: None,
        },
    }
}

/// What it is about, for everybody at home, in groups and for this person only.
pub fn names(what: AiSees) -> [&'static str; 3] {
    words(what).names
}

/// The place of a space among the [`names`].
pub fn place(space: Audience) -> usize {
    match space {
        Audience::Home => 0,
        Audience::Circle(_) => 1,
        Audience::Private => 2,
    }
}

/// The question for all that nobody has answered yet.
pub fn question(what: AiSees, asks: &[&AiMaySee]) -> &'static str {
    let words = words(what);
    let is_only = |at| asks.iter().all(|one| place(one.space) == at);
    match () {
        () if is_only(2) => words.own_question,
        () if is_only(1) => words.groups_question,
        () => words.question,
    }
}

/// What people agree to: what it is good for, what is sent to whom, and what it costs. None if there is nothing to ask.
pub fn asked(what: AiSees, asks: &[&AiMaySee]) -> Option<String> {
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
        Costs::Unknown(_) if words.costs.is_some() => words.costs.unwrap_or_default().into(),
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
pub(crate) fn with_provider(model: &AiChoice) -> String {
    match model.name.contains(&model.provider) {
        true => model.name.clone(),
        false => format!("{} from {}", model.name, model.provider),
    }
}

/// What the AI does with all of `these` and what is sent. None as long as there is no AI.
pub fn about<'a>(what: AiSees, these: impl Iterator<Item = &'a AiMaySee>) -> Option<String> {
    let words = words(what);
    let mut models = these.filter_map(|one| one.model.as_ref()).peekable();
    models.peek()?;
    let gets = match models.all(|model| model.at_home) {
        true => String::new(),
        false => format!(" It gets {} with {}.", words.sends.to_lowercase(), words.along),
    };
    Some(format!("{}{gets}", words.does))
}

/// A line for a page of settings: what everybody at home sees, what is in groups, or what is private.
#[derive(Debug, Clone, PartialEq)]
pub struct MaySee<'a> {
    /// The one that somebody can change, or else the first.
    pub one: &'a AiMaySee,
    pub on: bool,
    pub words: String,
}

impl<'a> MaySee<'a> {
    /// `these` are all with the [`place`] `at`.
    pub fn of(what: AiSees, at: usize, these: &[&'a AiMaySee]) -> Option<Self> {
        let one = *these.iter().find(|one| one.yours).or(these.first())?;
        let on = these.iter().any(|one| one.allowed);
        let words = match &one.model {
            None => "No AI model is set up".into(),
            Some(_) if !on && !one.yours => "Off. Only an administrator can turn this on.".into(),
            Some(model) if model.at_home && on => format!("Analyzed by {} at home", model.name),
            Some(model) if model.at_home => format!("Off. {} runs at home and is free.", model.name),
            Some(model) => {
                let whom = with_provider(model);
                let sent = if on { format!("Sent to {whom}") } else { format!("Off. When on, sent to {whom}") };
                match costs(one, these) {
                    // The home pays for groups too, and has one limit for both.
                    Some(Costs::UpTo(most)) if at == 1 => {
                        format!("{sent}, included in the ${most} a month for {}", names(what)[0].to_lowercase())
                    }
                    Some(Costs::UpTo(most)) => format!("{sent} for up to ${most} a month"),
                    Some(Costs::Unknown(_)) if words(what).costs.is_some() => sent,
                    Some(Costs::Unknown(_)) => format!("{sent} without a spending limit, because its price isn't set"),
                    None => sent,
                }
            }
        };
        Some(Self { one, on, words })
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

        let uploads = AiMaySee { what: AiSees::Uploads, ..one(Audience::Private, "Opus", None) };
        let text = asked(AiSees::Uploads, &[&uploads]).unwrap();
        assert!(
            text.contains("parts of the files are sent to Opus from Claude with the names of your folders."),
            "{text}"
        );
        assert!(text.ends_with("as much as a question to the assistant."), "{text}");
        assert_eq!(
            MaySee::of(AiSees::Uploads, 2, &[&uploads]).unwrap().words,
            "Off. When on, sent to Opus from Claude"
        );

        let other = one(Audience::Private, "Haiku", None);
        let text = asked(AiSees::Photos, &[&shared, &other]).unwrap();
        assert!(text.contains("Opus from Claude (shared photos) and Haiku from Claude (private photos)"), "{text}");
        assert!(text.ends_with("There's no spending limit, because the price of Haiku isn't set."), "{text}");
        assert_eq!(asked(AiSees::Photos, &[]), None);
    }

    #[test]
    fn a_line_says_where_it_goes_and_what_that_costs() {
        let line = |one: &AiMaySee| MaySee::of(AiSees::Photos, place(one.space), &[one]).unwrap().words;
        let shared = one(Audience::Home, "Opus", Some(2.));
        assert_eq!(line(&shared), "Off. When on, sent to Opus from Claude for up to $2 a month");
        assert_eq!(line(&AiMaySee { yours: false, ..shared.clone() }), "Off. Only an administrator can turn this on.");
        let group = AiMaySee { allowed: true, ..one(Audience::Circle(Uuid::nil()), "Opus", Some(2.)) };
        assert_eq!(line(&group), "Sent to Opus from Claude, included in the $2 a month for shared photos");
        let near = AiChoice { name: "Gemma".into(), at_home: true, ..AiChoice::default() };
        let near = AiMaySee { model: Some(near), allowed: true, ..one(Audience::Private, "", None) };
        assert_eq!(line(&near), "Analyzed by Gemma at home");
        assert!(!about(AiSees::Photos, [&near].into_iter()).unwrap().contains("It gets"), "nothing is sent");
        assert_eq!(question(AiSees::Photos, &[&near]), "Let AI look at your private photos?");
        assert_eq!(question(AiSees::Photos, &[&near, &shared]), "Let AI look at your photos?");
    }
}
