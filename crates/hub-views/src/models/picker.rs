//! What the menu of a model picker offers. The same one stands wherever the assistant works, and says for what a choice counts,
//! where each model runs and what it costs.

use std::collections::BTreeMap;

use hub_protocol::ai::{AiChoice, AiEffort, AiInChat, AiUse, AiUseNow, AiUses, ChosenBy};
use hub_words::dollars;
use uuid::Uuid;

use super::{EFFORTS, uses::name, where_it_goes, where_it_runs, with_effort};

/// Over the models that somebody brought themselves.
pub const OWN: &str = "Your own models";

/// Where the assistant works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// All of this kind of work for whoever looks.
    Mine(AiUse),
    /// The same for what people at home share.
    Home(AiUse),
    /// One chat with the assistant that has a model of its own.
    Conversation(Uuid),
    Task(Uuid),
    /// A chat between people.
    Chat(Uuid),
}

impl Place {
    /// For what a choice counts.
    fn heading(self) -> &'static str {
        match self {
            Self::Mine(AiUse::Assistant) => "Model for all your chats",
            Self::Mine(AiUse::Coding) => "Model for all your coding chats",
            Self::Mine(AiUse::Building) => "Model for your automations and pages",
            Self::Mine(AiUse::Tasks) => "Model for your scheduled tasks",
            Self::Mine(AiUse::Suggestions) => "Model for all your suggestions",
            Self::Mine(AiUse::Reading) => "Model for your email and documents",
            Self::Mine(AiUse::Photos) => "Model for your private photos",
            Self::Mine(AiUse::Wiki) => "Model for your private pages",
            Self::Mine(_) => "Model for you",
            Self::Home(AiUse::Messages) => "Model for chats between people",
            Self::Home(AiUse::Photos) => "Model for shared photos",
            Self::Home(AiUse::Wiki) => "Model for shared pages",
            Self::Home(_) => "Model for everyone at home",
            Self::Task(_) => "Model for this task",
            Self::Conversation(_) | Self::Chat(_) => "Model for this chat",
        }
    }

    /// The same for how hard the model thinks. None where that is always the same.
    fn effort_heading(self) -> Option<&'static str> {
        match self {
            // It is one choice for everything that somebody asks for.
            Self::Mine(AiUse::Assistant | AiUse::Coding) => Some("Effort for all your chats and scheduled tasks"),
            Self::Conversation(_) | Self::Chat(_) => Some("Effort for this chat"),
            Self::Mine(_) | Self::Home(_) | Self::Task(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// What it is without a choice for this place.
    Usual,
    Model(String),
    Effort(AiEffort),
    /// Leads to the settings.
    Manage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub pick: Pick,
    /// Over this one and those after it.
    pub heading: Option<&'static str>,
    pub name: String,
    pub note: Option<String>,
    /// For a model, so that it gets its sign.
    pub model: Option<AiChoice>,
    pub is_chosen: bool,
}

/// What a picker shows. Without offers, whoever looks can't choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Picker {
    /// None if there is none that can work here.
    pub model: Option<AiChoice>,
    /// How hard it thinks, where people can choose that.
    pub effort: Option<AiEffort>,
    /// Where it runs and who chose it.
    pub hint: String,
    pub offers: Vec<Offer>,
}

const NOTHING_AT_HOME: &str = "The chosen model is no longer available, and no other one runs at home";

/// What there is to know about one place.
struct Known<'a> {
    place: Place,
    now: &'a AiUseNow,
    /// Whether somebody has chosen it for exactly this place.
    is_chosen: bool,
    /// What it is without that.
    usual: Option<&'a AiUseNow>,
    models: &'a [AiChoice],
    hundred: &'a BTreeMap<String, f64>,
    effort: AiEffort,
    /// Who writes the automations and pages that somebody asks for there.
    builds: Option<&'a AiChoice>,
}

/// The model that one chat or task has of its own, and how hard it thinks there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Own {
    pub model: Option<String>,
    pub effort: Option<AiEffort>,
}

impl Picker {
    /// For everything but a chat between people. `work` is what the assistant does at that place. None as long as there is
    /// nothing to choose from.
    pub fn new(place: Place, work: AiUse, own: &Own, uses: &AiUses, is_in_charge: bool) -> Option<Self> {
        let find = |all: &[AiUseNow], work| all.iter().position(|now| now.what == work);
        let mine = &uses.own[find(&uses.own, work)?];
        let home = &uses.home[find(&uses.home, work)?];
        let own_model = own.model.as_ref().and_then(|name| uses.models.iter().find(|model| model.name == *name));
        let instead = own.model.as_ref().and_then(|name| uses.instead.get(name));
        let of_its_own = own_model.cloned().map(Some).or(instead.cloned());
        let of_its_own = of_its_own.map(|model| AiUseNow { what: work, model, chosen_by: ChosenBy::Person });
        let (now, is_chosen, usual) = match place {
            Place::Mine(_) => {
                let is_chosen = match work {
                    // The default model is the one that people choose above their chats.
                    AiUse::Assistant => matches!(mine.chosen_by, ChosenBy::Person | ChosenBy::Default),
                    _ => mine.chosen_by == ChosenBy::Person,
                };
                // Without this choice, their default counts, which is only known where it is not hidden by this one.
                let usual = if is_chosen { Some(home).filter(|_| work == AiUse::Assistant) } else { Some(mine) };
                (mine, is_chosen, usual)
            }
            Place::Home(_) => {
                let is_chosen = home.chosen_by == ChosenBy::Home;
                (home, is_chosen, Some(home).filter(|_| !is_chosen))
            }
            Place::Conversation(_) | Place::Task(_) | Place::Chat(_) => {
                (of_its_own.as_ref().unwrap_or(mine), of_its_own.is_some(), Some(mine))
            }
        };
        if now.model.is_none() && uses.models.is_empty() {
            return None;
        }
        let models: Vec<AiChoice> = match place {
            // Nobody pays for what others share.
            Place::Home(_) => uses.models.iter().filter(|model| !model.own).cloned().collect(),
            _ => uses.models.clone(),
        };
        let effort = own.effort.unwrap_or(uses.effort);
        // A model of its own does everything there.
        let builds = match place {
            Place::Mine(AiUse::Assistant) | Place::Conversation(_) | Place::Task(_) if of_its_own.is_none() => {
                find(&uses.own, AiUse::Building).and_then(|place| uses.own[place].model.as_ref())
            }
            _ => None,
        };
        let known = Known { place, now, is_chosen, usual, models: &models, hundred: &uses.hundred, effort, builds };
        let can_choose = is_in_charge || !matches!(place, Place::Home(_));
        Some(known.picker(can_choose, true))
    }

    /// For a chat between people. Whoever lives here and is in it can choose, and only administrators can add more models.
    pub fn in_chat(chat: Uuid, uses: &AiInChat, is_in_charge: bool) -> Option<Self> {
        if uses.models.is_empty() {
            return None;
        }
        let known = Known {
            place: Place::Chat(chat),
            now: &uses.now,
            is_chosen: uses.now.chosen_by == ChosenBy::Person,
            usual: Some(&uses.usual),
            models: &uses.models,
            hundred: &uses.hundred,
            effort: uses.effort,
            builds: uses.builds.as_ref(),
        };
        Some(known.picker(true, is_in_charge))
    }

    /// The name of the model, and how hard it thinks if that is not as usual.
    pub fn label(&self) -> String {
        match (&self.model, self.effort) {
            (Some(model), Some(effort)) => with_effort(&model.name, effort),
            (Some(model), None) => model.name.clone(),
            (None, _) => "Choose a model".into(),
        }
    }

    /// As it will be with this one, until the hub has said so.
    pub fn picked(mut self, pick: &Pick) -> Self {
        let is_effort = |pick: &Pick| matches!(pick, Pick::Effort(_));
        for offer in self.offers.iter_mut().filter(|offer| is_effort(&offer.pick) == is_effort(pick)) {
            offer.is_chosen = offer.pick == *pick;
            match (&offer.model, pick) {
                (Some(model), _) if offer.is_chosen => self.model = Some(model.clone()),
                (None, Pick::Effort(effort)) if offer.is_chosen => self.effort = Some(*effort),
                _ => {}
            }
        }
        self
    }
}

impl Known<'_> {
    fn picker(self, can_choose: bool, can_manage: bool) -> Picker {
        let effort_heading = self.place.effort_heading();
        // What was meant for a model at home doesn't go anywhere else.
        let runs = self.now.model.as_ref().map_or(NOTHING_AT_HOME.into(), where_it_runs);
        let runs = self.and_builds(runs, self.now);
        let hint = if can_choose { runs } else { format!("{runs}. Only an administrator can change this") };
        let mut offers = Vec::new();
        if can_choose {
            offers.push(self.usual());
            let first_own = self.models.iter().position(|model| model.own);
            offers.extend(self.models.iter().enumerate().map(|(index, model)| Offer {
                pick: Pick::Model(model.name.clone()),
                heading: (first_own == Some(index)).then_some(OWN),
                name: model.name.clone(),
                note: Some(match model.plan {
                    true => where_it_runs(model),
                    false => format!("{}. {}", where_it_runs(model), cost(self.hundred.get(&model.name).copied())),
                }),
                model: Some(model.clone()),
                is_chosen: self.is_chosen && self.now.model.as_ref().is_some_and(|now| now.name == model.name),
            }));
            let efforts = EFFORTS.into_iter().enumerate().map(|(index, (effort, name, about))| Offer {
                pick: Pick::Effort(effort),
                heading: effort_heading.filter(|_| index == 0),
                name: name.into(),
                note: Some(about.into()),
                model: None,
                is_chosen: effort == self.effort,
            });
            offers.extend(efforts.filter(|_| effort_heading.is_some()));
            offers.extend(can_manage.then(|| Offer {
                pick: Pick::Manage,
                heading: None,
                name: "Manage models".into(),
                note: None,
                model: None,
                is_chosen: false,
            }));
        }
        let effort = effort_heading.map(|_| self.effort);
        Picker { model: self.now.model.clone(), effort, hint, offers }
    }

    /// Says who writes the automations and pages, where it is not this one.
    fn and_builds(&self, words: String, now: &AiUseNow) -> String {
        let is_another = |builds: &&AiChoice| now.model.as_ref().is_some_and(|now| now.name != builds.name);
        match self.builds.filter(is_another) {
            Some(builds) => format!("{words}. {} writes automations and pages", builds.name),
            None => words,
        }
    }

    fn usual(&self) -> Offer {
        let model = self.usual.and_then(|usual| usual.model.as_ref());
        let note = match self.usual {
            // What nobody has chosen has nothing else to say.
            Some(usual) if usual.chosen_by == ChosenBy::Hub && !usual.what.is_small() => model.map(where_it_runs),
            usual => usual.map(why),
        };
        Offer {
            pick: Pick::Usual,
            heading: Some(self.place.heading()),
            name: model.map_or("Default".into(), |model| format!("Default: {}", model.name)),
            note: note.zip(self.usual).map(|(note, usual)| self.and_builds(note, usual)),
            model: None,
            is_chosen: !self.is_chosen,
        }
    }
}

/// None is for one that is free.
pub fn cost(of_a_hundred: Option<f64>) -> String {
    match of_a_hundred {
        None => "Free".into(),
        Some(cost) if cost < 0.01 => "Less than $0.01 for 100 messages".into(),
        Some(cost) => format!("About {} for 100 messages", dollars(cost)),
    }
}

/// Where a model comes from that nobody has chosen for this alone.
pub fn why(usual: &AiUseNow) -> String {
    match usual.chosen_by {
        ChosenBy::Person => format!("Your model for {}", name(usual.what).to_lowercase()),
        ChosenBy::Default => "Your default model".into(),
        ChosenBy::Home => "Set for everyone at home".into(),
        ChosenBy::Ranking => match usual.model.as_ref().is_some_and(|model| model.at_home) {
            true => "Best local model".into(),
            false => "Best model".into(),
        },
        ChosenBy::Hub if usual.what.is_small() => "Model for small tasks".into(),
        ChosenBy::Hub => "Default model".into(),
    }
}

/// What the assistant will use in a chat between people that is about to begin. `who` begins the sentence.
pub fn about_new_chat(model: &AiChoice, who: &str) -> String {
    let runs = where_it_runs(model);
    let runs = runs.strip_prefix("Runs").unwrap_or(&runs);
    format!("{who} uses {}, which runs{runs}. You can choose another model once the chat has started.", model.name)
}

/// Who reads what is said in a chat between people, who pays for that and who can change it.
pub fn about_chat(uses: &AiInChat, is_between_homes: bool) -> String {
    let mut all = Vec::new();
    if let Some(gone) = &uses.gone {
        all.push(match &uses.now.model {
            Some(now) => format!("{gone} is no longer available, so {} is used.", now.name),
            None => format!("{gone} is no longer available. The assistant can't reply until you choose another model."),
        });
    }
    if let Some(now) = &uses.now.model {
        // The assistant of another home reads along too, and that home chooses its models.
        let what = if is_between_homes { "What your home's assistant reads" } else { "What you write here" };
        all.push(where_it_goes(what, Some(&uses.sends_to)));
        if uses.hundred.contains_key(&now.name) {
            all.push("Your home pays for this.".into());
        }
        if let Some(listens) = uses.listens.as_ref().filter(|listens| listens.name != now.name) {
            all.push(format!("{} decides whether to reply, and {} writes the reply.", listens.name, now.name));
        }
        if let Some(builds) = uses.builds.as_ref().filter(|builds| builds.name != now.name) {
            all.push(format!("{} writes the automations and pages that someone asks for.", builds.name));
        }
    }
    all.push(match is_between_homes {
        true => "Anyone from your home in this chat can change the model. The chat shows who did.".into(),
        false => "Anyone in this chat can change the model. The chat shows who did.".into(),
    });
    all.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, provider: &str) -> AiChoice {
        AiChoice {
            name: name.into(),
            model: name.to_lowercase(),
            provider: provider.into(),
            at_home: provider == "Ollama",
            ..AiChoice::default()
        }
    }

    fn now(what: AiUse, model: &AiChoice, chosen_by: ChosenBy) -> AiUseNow {
        AiUseNow { what, model: Some(model.clone()), chosen_by }
    }

    fn uses(own: Vec<AiUseNow>) -> AiUses {
        let (opus, qwen) = (model("Opus", "Claude"), model("Qwen", "Ollama"));
        let mine = AiChoice { own: true, ..model("Sol", "OpenAI") };
        let home = [AiUse::Assistant, AiUse::Tasks, AiUse::Photos].map(|what| now(what, &opus, ChosenBy::Hub));
        AiUses {
            own,
            home: home.into(),
            hundred: [("Opus".into(), 2.)].into(),
            models: vec![opus, qwen, mine],
            effort: AiEffort::High,
            instead: BTreeMap::new(),
            too_small_for: BTreeMap::new(),
        }
    }

    fn chosen(picker: &Picker) -> Vec<&str> {
        picker.offers.iter().filter(|offer| offer.is_chosen).map(|offer| offer.name.as_str()).collect()
    }

    #[test]
    fn everybody_sees_for_what_a_choice_counts() {
        let (opus, qwen) = (model("Opus", "Claude"), model("Qwen", "Ollama"));
        let all = uses(vec![
            now(AiUse::Assistant, &qwen, ChosenBy::Default),
            now(AiUse::Tasks, &qwen, ChosenBy::Default),
            now(AiUse::Photos, &opus, ChosenBy::Hub),
        ]);
        let of = |place, work, own: Own| Picker::new(place, work, &own, &all, false).unwrap();

        let chats = of(Place::Mine(AiUse::Assistant), AiUse::Assistant, Own::default());
        assert_eq!(chats.label(), "Qwen, High");
        assert_eq!(chats.offers[0].heading, Some("Model for all your chats"));
        assert_eq!(chats.offers[0].name, "Default: Opus");
        assert_eq!(chosen(&chats), ["Qwen", "High"]);
        assert_eq!(chats.offers[1].note.as_deref(), Some("Runs at Claude. About $2.00 for 100 messages"));
        assert_eq!(chats.offers[2].note.as_deref(), Some("Runs on your hub. Free"));
        assert_eq!(chats.offers[3].heading, Some(OWN));

        let next = chats.picked(&Pick::Model("Opus".into())).picked(&Pick::Effort(AiEffort::Medium));
        assert_eq!((next.label().as_str(), chosen(&next)), ("Opus", vec!["Opus", "Medium"]));

        // Another one writes what goes on without the assistant, except where somebody has chosen a model.
        let mut two = all.clone();
        two.own.push(now(AiUse::Building, &opus, ChosenBy::Ranking));
        let chat = |own| Picker::new(Place::Conversation(Uuid::nil()), AiUse::Assistant, &own, &two, false).unwrap();
        assert_eq!(chat(Own::default()).hint, "Runs on your hub. Opus writes automations and pages");
        let note = chat(Own::default()).offers.remove(0).note;
        assert_eq!(note.as_deref(), Some("Your default model. Opus writes automations and pages"));
        assert_eq!(chat(Own { model: Some("Qwen".into()), effort: None }).hint, "Runs on your hub");

        // One task, with and without a model of its own.
        let task = Place::Task(Uuid::nil());
        let usual = of(task, AiUse::Tasks, Own::default());
        assert_eq!((usual.label().as_str(), chosen(&usual)), ("Qwen", vec!["Default: Qwen"]));
        assert_eq!(usual.offers[0].note.as_deref(), Some("Your default model"));
        let own = of(task, AiUse::Tasks, Own { model: Some("Opus".into()), effort: None });
        assert_eq!((own.label().as_str(), chosen(&own)), ("Opus", vec!["Opus"]));
    }

    #[test]
    fn a_model_at_home_that_is_gone_can_be_replaced() {
        let (opus, qwen) = (model("Opus", "Claude"), model("Qwen", "Ollama"));
        let mut all = uses(vec![now(AiUse::Assistant, &opus, ChosenBy::Default)]);
        let own = Own { model: Some("Llama".into()), effort: None };
        let of =
            |all: &AiUses| Picker::new(Place::Conversation(Uuid::nil()), AiUse::Assistant, &own, all, false).unwrap();
        // One that ran elsewhere: the usual one goes on.
        assert_eq!((of(&all).label().as_str(), chosen(&of(&all))[0]), ("Opus, High", "Default: Opus"));
        all.instead = [("Llama".into(), Some(qwen))].into();
        assert_eq!((of(&all).label().as_str(), chosen(&of(&all))[0]), ("Qwen, High", "Qwen"));
        all.instead = [("Llama".into(), None)].into();
        assert_eq!((of(&all).label().as_str(), chosen(&of(&all))), ("Choose a model", vec!["High"]));
        assert_eq!((of(&all).hint.as_str(), of(&all).offers[0].name.as_str()), (NOTHING_AT_HOME, "Default: Opus"));
    }

    #[test]
    fn only_administrators_choose_for_what_people_share() {
        let all = uses(vec![now(AiUse::Photos, &model("Qwen", "Ollama"), ChosenBy::Person)]);
        let of = |is_in_charge| {
            Picker::new(Place::Home(AiUse::Photos), AiUse::Photos, &Own::default(), &all, is_in_charge).unwrap()
        };
        assert_eq!((of(false).label().as_str(), of(false).offers.len()), ("Opus", 0));
        assert_eq!(of(false).hint, "Runs at Claude. Only an administrator can change this");
        let names: Vec<_> = of(true).offers.into_iter().map(|offer| offer.name).collect();
        assert_eq!(names, ["Default: Opus", "Opus", "Qwen", "Manage models"], "nobody pays for the others");
    }

    #[test]
    fn a_chat_says_who_reads_it_and_who_pays() {
        let (opus, qwen) = (model("Opus", "Claude"), model("Qwen", "Ollama"));
        let mut chat = AiInChat {
            now: now(AiUse::Messages, &opus, ChosenBy::Hub),
            usual: now(AiUse::Messages, &opus, ChosenBy::Hub),
            listens: Some(qwen.clone()),
            builds: Some(opus.clone()),
            effort: AiEffort::Medium,
            models: vec![opus, qwen.clone()],
            hundred: [("Opus".into(), 2.)].into(),
            sends_to: vec!["Claude".into()],
            gone: None,
        };
        assert_eq!(
            about_chat(&chat, true),
            "What your home's assistant reads is sent to Claude, where the assistant's models run. Your home pays for this. \
             Qwen decides whether to reply, and Opus writes the reply. Anyone from your home in this chat can change the \
             model. The chat shows who did."
        );
        let picker = Picker::in_chat(Uuid::nil(), &chat, false).unwrap();
        assert_eq!((picker.label().as_str(), chosen(&picker)), ("Opus", vec!["Default: Opus", "Medium"]));
        assert_eq!(picker.hint, "Runs at Claude");
        chat.builds = Some(model("Fable", "Claude"));
        assert!(about_chat(&chat, true).contains("Fable writes the automations and pages that someone asks for."));
        let hint = Picker::in_chat(Uuid::nil(), &chat, false).unwrap().hint;
        assert_eq!(hint, "Runs at Claude. Fable writes automations and pages");
        chat.builds = None;
        assert!(picker.offers.iter().all(|offer| offer.pick != Pick::Manage));

        (chat.now, chat.sends_to) = (now(AiUse::Messages, &qwen, ChosenBy::Person), vec![]);
        assert_eq!(
            about_chat(&chat, false),
            "What you write here stays at home, because the assistant's models run there. Anyone in this chat can change the \
             model. The chat shows who did."
        );
        (chat.now.model, chat.gone) = (None, Some("Gemma".into()));
        assert!(about_chat(&chat, false).starts_with("Gemma is no longer available. The assistant can't reply"));
        assert_eq!(Picker::in_chat(Uuid::nil(), &chat, false).unwrap().label(), "Choose a model");
    }
}
