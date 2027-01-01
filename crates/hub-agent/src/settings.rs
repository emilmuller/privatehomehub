use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::PathBuf,
    sync::Arc,
};

use hub_ai::{Effort, Endpoint, Model, Price, Protocol, Usage, better};
use hub_protocol::ai::{
    AiChoice, AiEffort, AiInChat, AiModel, AiProtocol, AiProvider, AiSettings, AiUse, AiUseNow, Autonomy,
    AutonomySettings, ChosenBy, HouseholdAutonomy, SearchEngine, WebSearch,
};
use hub_safe::{Safe, write_file};
use parking_lot::RwLock;
use uuid::Uuid;

use crate::{
    own::Own,
    standins::{Candidate, Payer},
};

/// Room for everything the AI starts out with, its tools and some work, in tokens.
const MUCH: u32 = 60_000;

/// Enough for a lively day of schedules with small jobs, and too little for an expensive surprise.
const DAILY_TOKENS: u64 = 2_000_000;

/// Below this there is no room for instructions, tools and a conversation.
const SMALLEST_WINDOW: u32 = 12_000;

/// What somebody has chosen. The owner decides about the rest, and then the hub.
#[derive(Clone, Default)]
pub struct Wishes {
    /// For everything without a choice of its own. When it runs at home, their small jobs stay there as well.
    pub model: Option<String>,
    /// They chose this model for exactly this conversation, so it does all of the work there.
    pub for_all: bool,
    pub uses: BTreeMap<AiUse, String>,
    /// How hard whoever it is thinks about what they say. What the owner has set for each model when empty.
    pub effort: Option<AiEffort>,
    /// Nothing goes to a model outside of the home, whatever else is chosen.
    pub stays: bool,
    /// Who they are, so that the home knows what it pays for them. Not for what is done for several people.
    pub person: Option<Uuid>,
    /// The models that they pay for themselves.
    pub own: Option<Arc<Own>>,
}

/// What the AI does in a chat between people: it answers, decides whether to, keeps what matters, reads what was sent and
/// builds what they ask for.
pub const IN_CHATS: [AiUse; 5] = [AiUse::Messages, AiUse::Small, AiUse::Wiki, AiUse::Reading, AiUse::Building];

/// What may be spent in a month, in dollars.
#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    pub all: Option<u32>,
    /// For the person that the work is for.
    pub person: Option<u32>,
}

/// Which AI the hub uses, or somebody brought for themselves. It lives in a file of its own and not in a database that an
/// AI can change. The keys of the providers are not in it but in the safe.
pub struct Settings {
    file: PathBuf,
    safe: Safe,
    /// What the names of its keys begin with there.
    in_safe: String,
    current: RwLock<Arc<AiSettings>>,
}

impl Settings {
    pub fn open(file: PathBuf, safe: Safe, in_safe: impl Into<String>) -> anyhow::Result<Self> {
        let in_safe = in_safe.into();
        let mut current: AiSettings = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json)
                .map_err(|error| anyhow::anyhow!("{} is damaged: {error}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => AiSettings::default(),
            Err(error) => return Err(error.into()),
        };
        // Until this could be told apart, a home began with suggestions.
        let household = &mut current.household;
        if !household.is_chosen
            && household.shared == (AutonomySettings { level: Autonomy::Suggests, ..Default::default() })
        {
            household.shared = HouseholdAutonomy::default().shared;
        }
        let has_open_keys = current.providers.iter().any(|provider| provider.key.is_some());
        for provider in current.providers.iter_mut().filter(|provider| provider.key.is_none()) {
            match safe.get(&key_of(&in_safe, provider)) {
                Ok(key) => provider.key = key.map(|key| key.to_string()),
                Err(error) => tracing::error!("There is no key for {} right now: {error}", provider.name),
            }
            provider.has_key = provider.key.is_some();
        }
        if current.web_search.has_key {
            match safe.get(&key_of_search(&in_safe, &current.web_search)) {
                Ok(key) => current.web_search.key = key.map(|key| key.to_string()),
                Err(error) => tracing::error!("There is no key for the web search right now: {error}"),
            }
            current.web_search.has_key = current.web_search.key.is_some();
        }
        let settings = Self { file, safe, in_safe, current: RwLock::default() };
        if has_open_keys {
            // Written before there was a safe.
            settings.write(&current)?;
            tracing::info!("The keys of the AI providers are in the safe now");
        }
        *settings.current.write() = Arc::new(current);
        Ok(settings)
    }

    pub fn get(&self) -> Arc<AiSettings> {
        self.current.read().clone()
    }

    /// The settings without the keys.
    pub fn shown(&self) -> AiSettings {
        let mut settings = (*self.get()).clone();
        for provider in &mut settings.providers {
            provider.has_key = provider.key.take().is_some();
        }
        settings.web_search.has_key = settings.web_search.key.take().is_some();
        settings.daily_tokens.get_or_insert(DAILY_TOKENS);
        settings.suggested = suggested(&settings);
        settings.ranking = Some(ranking(&settings));
        settings
    }

    /// Keeps the key of a provider that comes without one but says that it has one.
    pub fn with_known_key(&self, mut provider: AiProvider) -> AiProvider {
        if provider.key.is_none() && provider.has_key {
            // A key only ever goes to the address it was entered for.
            let known = self.get();
            let same = known.providers.iter().find(|p| p.name == provider.name && p.address == provider.address);
            provider.key = same.and_then(|p| p.key.clone());
        }
        provider.key = provider.key.filter(|key| !key.trim().is_empty()).map(|key| key.trim().to_owned());
        provider.address = provider.address.filter(|address| !address.trim().is_empty());
        provider.has_key = provider.key.is_some();
        provider
    }

    /// The same for the web search.
    fn with_known_search_key(&self, new: WebSearch) -> WebSearch {
        let known = self.get();
        let known = &known.web_search;
        let keeps = new.has_key && known.engine == new.engine && known.address == new.address;
        let filled = |text: Option<String>| text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
        let key = filled(new.key).or_else(|| known.key.clone().filter(|_| keeps));
        let (address, key) = match new.engine {
            SearchEngine::Parallel => (None, None),
            SearchEngine::Brave => (None, key),
            SearchEngine::Searxng => (filled(new.address), None),
        };
        WebSearch { engine: new.engine, address, has_key: key.is_some(), key }
    }

    /// The error says what a person has to correct.
    pub fn change(&self, mut new: AiSettings) -> Result<(), String> {
        new.providers = new.providers.into_iter().map(|provider| self.with_known_key(provider)).collect();
        new.web_search = self.with_known_search_key(new.web_search);
        // Whoever changes the models may have opened the page before this was changed.
        new.household = self.household();
        self.remember_those_at_home(&mut new);
        self.keep_ranking(&mut new);
        self.set(new)
    }

    fn keep_ranking(&self, new: &mut AiSettings) {
        // An app that doesn't know it sends nothing.
        new.ranking = new.ranking.take().or_else(|| self.get().ranking.clone());
        new.suggested.clear();
        // Whoever goes by the suggestion gets every later one as well.
        new.ranking = Some(ranking(new)).filter(|chosen| *chosen != suggested(new));
    }

    /// What somebody meant for a model at home goes by its name, so no model outside of the home may ever get that name.
    fn remember_those_at_home(&self, new: &mut AiSettings) {
        let known = self.get();
        let at_home = |one: &AiSettings| -> BTreeSet<String> {
            let all = candidates(one, &Payer::Home(None)).into_iter();
            all.filter(|one| one.choice.at_home).map(|one| one.choice.name).collect()
        };
        let are_at_home = at_home(new);
        let mut were_at_home = at_home(&known);
        were_at_home.extend(known.were_at_home.iter().cloned());
        were_at_home.retain(|name| !are_at_home.contains(name));
        let gets_another = |model: &AiModel| {
            Some((model.name.clone(), model.provider.clone())).filter(|(name, _)| were_at_home.contains(name))
        };
        for (name, provider) in new.models.iter().filter_map(gets_another).collect::<Vec<_>>() {
            let is_taken =
                |name: &String| were_at_home.contains(name) || new.models.iter().any(|one| one.name == *name);
            let first = format!("{name} ({provider})");
            let mut others = (2..).map(|number| format!("{name} ({provider} {number})"));
            let other = Some(first).filter(|first| !is_taken(first)).or_else(|| others.find(|other| !is_taken(other)));
            rename(new, &name, &other.unwrap_or_default());
        }
        new.were_at_home = were_at_home;
    }

    /// Which model does this kind of work unless somebody wants another one for themselves. None lets the hub decide.
    pub fn choose(&self, what: AiUse, model: Option<String>) -> Result<(), String> {
        let mut new = (*self.get()).clone();
        match model {
            Some(model) => new.uses.insert(what, model),
            None => new.uses.remove(&what),
        };
        self.set(new)
    }

    pub fn household(&self) -> HouseholdAutonomy {
        self.get().household.clone()
    }

    pub fn set_household(&self, household: HouseholdAutonomy) -> Result<(), String> {
        self.set(AiSettings { household: HouseholdAutonomy { is_chosen: true, ..household }, ..(*self.get()).clone() })
    }

    fn set(&self, new: AiSettings) -> Result<(), String> {
        check(&new)?;
        self.write(&new).map_err(|error| format!("The settings couldn't be saved: {error}"))?;
        *self.current.write() = Arc::new(new);
        Ok(())
    }

    /// The keys go first, so that there is never a provider without its key.
    fn write(&self, settings: &AiSettings) -> hub_safe::Result<()> {
        let mut settings = settings.clone();
        let mut keys = HashSet::new();
        for provider in &mut settings.providers {
            if let Some(key) = provider.key.take() {
                let name = key_of(&self.in_safe, provider);
                if self.safe.get(&name).ok().flatten().is_none_or(|known| *known != key) {
                    self.safe.put(&name, &key)?;
                }
                keys.insert(name);
            }
        }
        if let Some(key) = settings.web_search.key.take() {
            let name = key_of_search(&self.in_safe, &settings.web_search);
            if self.safe.get(&name).ok().flatten().is_none_or(|known| *known != key) {
                self.safe.put(&name, &key)?;
            }
            keys.insert(name);
        }
        write_file(&self.file, &serde_json::to_vec_pretty(&settings).map_err(std::io::Error::from)?)?;
        for old in self.safe.names(&self.in_safe).into_iter().filter(|name| !keys.contains(name)) {
            if let Err(error) = self.safe.remove(&old) {
                tracing::warn!("A key that nobody needs any more is still in the safe: {error}");
            }
        }
        Ok(())
    }

    /// Whether somebody has chosen an AI here.
    pub fn has_models(&self) -> bool {
        !self.models(&Payer::Home(None)).is_empty()
    }

    /// The models that are set up here.
    pub fn models(&self, payer: &Payer) -> Vec<Candidate> {
        candidates(&self.get(), payer)
    }

    /// Whether a model of this name ran at home and is gone, also one that they had for themselves.
    pub fn was_at_home(&self, name: &str, wishes: &Wishes) -> bool {
        self.get().were_at_home.contains(name) || wishes.own.as_ref().is_some_and(|own| own.was_at_home(name))
    }

    /// The model that somebody wants for this kind of work, if it ran at home and is gone, and how they chose it. A choice for
    /// exactly this work counts before the one for everything.
    pub fn gone_from_home<'a>(&self, what: AiUse, wishes: &'a Wishes) -> Option<(&'a String, ChosenBy)> {
        let all = self.all_for(wishes);
        let is_there = |name: &str| named(&all, Some(name)).is_some();
        let own = wishes.uses.get(&what).map(|name| (name, ChosenBy::Person));
        let own = own.filter(|(name, _)| is_there(name) || self.was_at_home(name, wishes));
        let wish = own.or(wishes.model.as_ref().map(|name| (name, ChosenBy::Default)));
        wish.filter(|(name, _)| !is_there(name) && self.was_at_home(name, wishes))
    }

    /// Everything that somebody can choose from. Theirs come after those of the home.
    pub fn all_for(&self, wishes: &Wishes) -> Vec<Candidate> {
        let own = wishes.own.iter().flat_map(|own| own.models());
        self.models(&Payer::Home(wishes.person)).into_iter().chain(own).collect()
    }

    /// Who can do this kind of work: the model that was chosen for it, and after it those that step in. What was meant for a
    /// model at home stays there, so only others at home step in for that.
    pub fn line(&self, what: AiUse, wishes: &Wishes) -> Vec<Candidate> {
        self.line_and_why(what, wishes).0
    }

    /// The same, and who chose the first one.
    pub fn line_and_why(&self, what: AiUse, wishes: &Wishes) -> (Vec<Candidate>, ChosenBy) {
        let settings = self.get();
        let gone = self.gone_from_home(what, wishes).map(|(_, by)| by);
        let mut all = self.all_for(wishes);
        all.retain(|one| one.choice.at_home || !wishes.stays && gone.is_none());
        let find = |name: Option<&String>| named(&all, name.map(String::as_str));
        let usual = find(wishes.model.as_ref());
        let Some(chosen) = usual.or(all.first()) else { return (Vec::new(), gone.unwrap_or(ChosenBy::Hub)) };
        let own = (find(wishes.uses.get(&what)), ChosenBy::Person);
        let home = (find(settings.uses.get(&what)), ChosenBy::Home);
        // Whoever pays for their chats pays for what is built there as well, and nobody else does.
        let has_same_payer = |one: &&Candidate| one.choice.own == chosen.choice.own;
        let is_building = what == AiUse::Building && !wishes.for_all;
        let picks = match what {
            what if what.is_small() => [
                own,
                home,
                (settings.small_model.as_ref().map_or(Some(chosen), |name| find(Some(name))), ChosenBy::Hub),
            ],
            _ if is_building => [own, (home.0.filter(has_same_payer), home.1), (None, ChosenBy::Ranking)],
            _ => [own, (usual, ChosenBy::Default), home],
        };
        // Whoever wants something done at home does not want it anywhere else when that model is busy.
        let is_at_home = |one: Option<&Candidate>| one.is_some_and(|one| one.choice.at_home);
        let stays = match (own.0, usual, home.0) {
            (Some(own), ..) => own.choice.at_home,
            (None, Some(usual), home) => usual.choice.at_home || what.is_small() && is_at_home(home),
            // The owner has chosen it for exactly this, which counts more than what is first in the list.
            (None, None, Some(home)) => home.choice.at_home,
            (None, None, None) => chosen.choice.at_home,
        };
        let fits = |one: &&Candidate| one.choice.at_home || !stays;
        let picked = picks.into_iter().find_map(|(pick, by)| Some((pick.filter(fits)?, by)));
        let ranked = self.ranked(&all, wishes);
        let picked = picked.or_else(|| match what {
            what if what.is_small() => None,
            _ if is_building => {
                let may = || ranked.iter().copied().filter(has_same_payer).filter(fits);
                // It reads a lot before it writes the first line.
                let best = may().find(|one| one.model.context_window >= MUCH).or_else(|| may().next());
                Some((best?, ChosenBy::Ranking))
            }
            _ => Some((chosen, ChosenBy::Hub)),
        });
        let by = gone.or(picked.map(|(_, by)| by)).unwrap_or(ChosenBy::Hub);
        let standins = ranked.into_iter().filter(|one| settings.standins.contains(&one.choice.name));
        // Without the best one, whoever did everything until then goes on.
        let next = Some(chosen).filter(|_| is_building);
        // Someone has to do the small jobs, so the usual one is behind all the others there.
        let last = Some(chosen).filter(|_| what.is_small());
        let first = picked.map(|(pick, _)| pick);
        let line = line_up(stays, first.into_iter().chain(next).chain(standins).chain(last));
        let line = match what {
            // It reads a lot, and nobody waits for it.
            AiUse::Suggestions | AiUse::Wiki => {
                let has_room = line.iter().any(|one| one.model.context_window >= MUCH);
                let line = line.into_iter().filter(|one| !has_room || one.model.context_window >= MUCH);
                with_effort(Effort::Medium, line.collect())
            }
            what if what.is_small() => with_effort(Effort::Low, line),
            _ => match wishes.effort {
                Some(wished) => with_effort(effort(wished), line),
                None => line,
            },
        };
        (line, by)
    }

    /// The names of the models that step in for others, the best one first.
    pub fn standins(&self) -> Vec<String> {
        let settings = self.get();
        ranking(&settings).into_iter().filter(|name| settings.standins.contains(name)).collect()
    }

    /// The best one first. Those that somebody brought have an order of their own, and come after those of the home.
    fn ranked<'a>(&self, all: &'a [Candidate], wishes: &Wishes) -> Vec<&'a Candidate> {
        let order = [ranking(&self.get()), wishes.own.as_ref().map(|own| own.ranking()).unwrap_or_default()];
        let place = |one: &&Candidate| {
            let own = one.choice.own;
            (own, order[usize::from(own)].iter().position(|name| *name == one.choice.name).unwrap_or(usize::MAX))
        };
        let mut all: Vec<_> = all.iter().collect();
        all.sort_by_key(place);
        all
    }

    /// What somebody can choose from, the best one first.
    pub fn choices(&self, all: &[Candidate], wishes: &Wishes) -> Vec<AiChoice> {
        self.ranked(all, wishes).into_iter().map(|one| one.choice.clone()).collect()
    }

    /// The names of the models that are set up here, the best one first.
    pub fn ranking(&self) -> Vec<String> {
        ranking(&self.get())
    }

    /// Who does this kind of work, and who chose that.
    pub fn now(&self, what: AiUse, wishes: &Wishes) -> AiUseNow {
        let (line, chosen_by) = self.line_and_why(what, wishes);
        AiUseNow { what, model: line.into_iter().next().map(|one| one.choice), chosen_by }
    }

    /// Who goes on for the models that ran at home and are gone.
    pub fn instead(&self, wishes: &Wishes) -> BTreeMap<String, Option<AiChoice>> {
        let mut gone = self.get().were_at_home.clone();
        gone.extend(wishes.own.iter().flat_map(|own| own.were_at_home()));
        let goes_on = |name: String| {
            let wish = Wishes { model: Some(name.clone()), uses: BTreeMap::new(), ..wishes.clone() };
            (name, self.now(AiUse::Assistant, &wish).model)
        };
        gone.into_iter().map(goes_on).collect()
    }

    /// Who runs the models outside of the home that do any of this, or step in for it. Each of them once.
    pub fn sends_to(&self, work: &[AiUse], wishes: &Wishes) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for one in work.iter().flat_map(|what| self.line(*what, wishes)) {
            if !one.choice.at_home && !all.contains(&one.choice.provider) {
                all.push(one.choice.provider);
            }
        }
        all
    }

    /// Which models work in a chat between people who wish for this, and what else there is.
    pub fn in_chat(&self, wishes: &Wishes) -> AiInChat {
        let usual = Wishes { model: None, for_all: false, effort: None, stays: false, ..wishes.clone() };
        let all = self.all_for(&usual);
        let now = self.now(AiUse::Messages, wishes);
        let effort = self.line(AiUse::Messages, wishes).first().map(|one| effort_of(&one.model));
        AiInChat {
            now: match now.chosen_by {
                ChosenBy::Default => AiUseNow { chosen_by: ChosenBy::Person, ..now },
                _ => now,
            },
            usual: self.now(AiUse::Messages, &usual),
            listens: self.now(AiUse::Small, wishes).model,
            builds: self.now(AiUse::Building, wishes).model,
            effort: effort.unwrap_or_default(),
            hundred: cost_of_a_hundred(&all),
            sends_to: self.sends_to(&IN_CHATS, wishes),
            gone: wishes.model.clone().filter(|name| named(&all, Some(name)).is_none()),
            models: self.choices(&all, &usual),
        }
    }

    /// Who searches the web for this model: one of the same provider if any of those can, and then the others. Of each
    /// provider it is the small one if possible, because there is a lot to read.
    pub fn searching_line(&self, wishes: &Wishes, model: Option<&Candidate>) -> Vec<Candidate> {
        let settings = self.get();
        let all = self.all_for(wishes);
        let from = |one: &Candidate| (one.choice.own, one.choice.provider.clone());
        let provider = model.or(all.first()).map(from);
        let small = named(&all, settings.small_model.as_deref());
        let standins = self.standins();
        let standins = standins.iter().filter_map(|name| named(&all, Some(name)));
        let mut line = line_up(false, small.into_iter().chain(all.first()).chain(standins).chain(&all));
        // Nobody pays for a search themselves as long as the home answers.
        let is_own = model.is_some_and(|one| one.choice.own);
        line.retain(|one| one.model.web_search && (is_own || !one.choice.own));
        line.sort_by_key(|one| Some(from(one)) != provider);
        with_effort(Effort::Medium, line)
    }

    /// What may be spent in a month in dollars, by everyone together and by this person.
    pub fn limits(&self, person: Option<Uuid>) -> Limits {
        let settings = self.get();
        let person = person.and_then(|person| settings.people_dollars.get(&person).copied());
        Limits { all: settings.monthly_dollars, person }
    }

    pub fn daily_tokens(&self) -> u64 {
        self.get().daily_tokens.unwrap_or(DAILY_TOKENS)
    }
}

/// What the names of the home's keys begin with in the safe.
pub const OF_THE_HOME: &str = "ai/";

/// Contains the address, because a key only ever goes to the one it was entered for.
fn key_of(in_safe: &str, provider: &AiProvider) -> String {
    format!("{in_safe}{} at {}", provider.name, provider.address.as_deref().unwrap_or("its usual address"))
}

/// Where the key of the web search is in the safe.
fn key_of_search(in_safe: &str, search: &WebSearch) -> String {
    format!("{in_safe}web search with {:?}", search.engine)
}

fn candidates(settings: &AiSettings, payer: &Payer) -> Vec<Candidate> {
    let candidate = |model: &AiModel| {
        let provider = settings.providers.iter().find(|provider| provider.name == model.provider)?;
        let resolved = resolve(provider, model);
        let choice = AiChoice {
            name: model.name.clone(),
            model: model.model.clone(),
            provider: model.provider.clone(),
            at_home: resolved.is_at_home(),
            own: matches!(payer, Payer::Person(_)),
            plan: provider.account.is_some(),
        };
        Some(Candidate { model: resolved, choice, payer: payer.clone() })
    };
    settings.models.iter().filter_map(candidate).collect()
}

/// About how many dollars a hundred messages cost, by the name of the model. Free ones are not in it.
pub fn cost_of_a_hundred(all: &[Candidate]) -> BTreeMap<String, f64> {
    // A new chat begins with a few thousand tokens, and most answers are a paragraph or two.
    let one = Usage { input: 4_000, output: 300, ..Usage::default() };
    let cost = |of: &Candidate| (of.choice.name.clone(), 100. * hub_ai::cost(&of.model, one));
    all.iter().map(cost).filter(|(_, dollars)| *dollars > 0.).collect()
}

/// The names of the models in the order that the hub suggests. Of several that are as good as each other, the default model
/// comes first.
fn suggested(settings: &AiSettings) -> Vec<String> {
    let mut all = candidates(settings, &Payer::Home(None));
    all.sort_by(|one, other| better(&one.model, &other.model));
    all.into_iter().map(|one| one.choice.name).collect()
}

/// The names of the models, the best one first, as the owner put them. One that came later stands right after those that
/// the hub finds better, so a new one that is better than all the others is the first.
fn ranking(settings: &AiSettings) -> Vec<String> {
    let suggested = suggested(settings);
    let Some(chosen) = &settings.ranking else { return suggested };
    let mut all: Vec<String> = Vec::new();
    for name in chosen.iter().filter(|name| suggested.contains(name)) {
        if !all.contains(name) {
            all.push(name.clone());
        }
    }
    for (place, name) in suggested.iter().enumerate().filter(|(_, name)| !chosen.contains(name)) {
        let better = all.iter().rposition(|one| suggested[..place].contains(one));
        all.insert(better.map_or(0, |better| better + 1), name.clone());
    }
    all
}

/// Gives a model another name wherever the owner has chosen it.
pub fn rename(settings: &mut AiSettings, from: &str, to: &str) {
    let names = settings.models.iter_mut().map(|model| &mut model.name);
    let names = names.chain(&mut settings.small_model).chain(&mut settings.standins).chain(settings.uses.values_mut());
    for name in names.chain(settings.ranking.iter_mut().flatten()).filter(|name| *name == from) {
        *name = to.into();
    }
}

fn named<'a>(all: &'a [Candidate], name: Option<&str>) -> Option<&'a Candidate> {
    all.iter().find(|one| Some(one.choice.name.as_str()) == name)
}

/// Everybody once.
fn line_up<'a>(only_at_home: bool, order: impl Iterator<Item = &'a Candidate>) -> Vec<Candidate> {
    let mut line: Vec<Candidate> = Vec::new();
    for candidate in order.filter(|one| one.choice.at_home || !only_at_home) {
        if named(&line, Some(&candidate.choice.name)).is_none() {
            line.push(candidate.clone());
        }
    }
    line
}

fn with_effort(effort: Effort, line: Vec<Candidate>) -> Vec<Candidate> {
    line.into_iter().map(|one| Candidate { model: Model { effort, ..one.model }, ..one }).collect()
}

fn effort(effort: AiEffort) -> Effort {
    match effort {
        AiEffort::Low => Effort::Low,
        AiEffort::Medium => Effort::Medium,
        AiEffort::High => Effort::High,
        AiEffort::Highest => Effort::XHigh,
    }
}

/// How hard a model thinks, in the words that people choose from.
pub fn effort_of(model: &Model) -> AiEffort {
    match model.effort {
        Effort::Low => AiEffort::Low,
        Effort::Medium => AiEffort::Medium,
        Effort::High => AiEffort::High,
        Effort::XHigh => AiEffort::Highest,
    }
}

fn resolve(provider: &AiProvider, model: &AiModel) -> Model {
    Model {
        endpoint: endpoint(provider),
        name: model.model.clone(),
        context_window: model.context_window,
        max_output: model.max_output,
        effort: effort(model.effort),
        web_search: model.web_search,
        price: model.price.map(|price| Price { input: price.input, cached: price.cached, output: price.output }),
    }
}

pub fn endpoint(provider: &AiProvider) -> Endpoint {
    Endpoint {
        protocol: match provider.protocol {
            AiProtocol::Claude => Protocol::Claude,
            AiProtocol::OpenAi => Protocol::OpenAi,
            AiProtocol::OpenAiChat => Protocol::OpenAiChat,
        },
        base_url: provider.address.clone(),
        api_key: provider.key.clone(),
        plan: provider.account.is_some(),
        passes_on: provider.passes_on,
    }
}

fn check(settings: &AiSettings) -> Result<(), String> {
    let mut names = HashSet::new();
    for provider in &settings.providers {
        if provider.name.trim().is_empty() || !names.insert(&provider.name) {
            return Err("Each provider needs a unique name".into());
        }
        if let Some(address) = &provider.address
            && !reqwest::Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        {
            return Err(format!("{address} isn't a web address"));
        }
    }
    let known = |name: &String| names.contains(name);
    let mut models = HashSet::new();
    for model in &settings.models {
        if model.name.trim().is_empty() || !models.insert(&model.name) {
            return Err("Each model needs a unique name".into());
        }
        if !known(&model.provider) {
            return Err(format!("{} belongs to a provider that isn't set up", model.name));
        }
        if model.context_window < SMALLEST_WINDOW {
            return Err(format!("{} needs a context window of at least {SMALLEST_WINDOW} tokens", model.name));
        }
        if model.max_output < 1000 || model.max_output > model.context_window / 2 {
            return Err(format!(
                "The maximum output of {} must be between 1000 tokens and half of its context window",
                model.name
            ));
        }
        if model
            .price
            .is_some_and(|price| [price.input, price.cached, price.output].iter().any(|dollars| *dollars < 0.))
        {
            return Err(format!("The price of {} can't be negative", model.name));
        }
    }
    if settings.small_model.as_ref().is_some_and(|name| !models.contains(name)) {
        return Err("The model for small tasks isn't in the list".into());
    }
    if settings.standins.iter().any(|name| !models.contains(name)) {
        return Err("A fallback model isn't in the list".into());
    }
    if settings.uses.values().any(|name| !models.contains(name)) {
        return Err("A model that was chosen for a task isn't in the list".into());
    }
    let search = &settings.web_search;
    let is_address =
        |address: &String| reqwest::Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
    match search.engine {
        SearchEngine::Brave if search.key.is_none() => Err("Brave Search needs an API key".into()),
        SearchEngine::Searxng if !search.address.as_ref().is_some_and(is_address) => {
            Err("SearXNG needs its URL, such as http://192.168.1.20:8080".into())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_into_the_safe() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("ai.json");
        let recovery = hub_blobs::Key::generate().unwrap();
        let open = || {
            let safe = Safe::open(place.path().join("safe"), &recovery).unwrap();
            Settings::open(file.clone(), safe, OF_THE_HOME).unwrap()
        };
        let key = |settings: &Settings| settings.get().providers[0].key.clone();
        let provider = AiProvider {
            name: "Claude".into(),
            protocol: AiProtocol::Claude,
            address: None,
            key: Some("sk-secret".into()),
            has_key: true,
            account: None,
            passes_on: false,
        };
        let old = AiSettings { providers: vec![provider], ..AiSettings::default() };
        std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();

        assert_eq!(key(&open()).as_deref(), Some("sk-secret"));
        assert!(!std::fs::read_to_string(&file).unwrap().contains("sk-secret"));
        let settings = open();
        assert_eq!(key(&settings).as_deref(), Some("sk-secret"));

        // The app sends the settings back without the key.
        settings.change(settings.shown()).unwrap();
        assert_eq!(key(&open()).as_deref(), Some("sk-secret"));
        let mut elsewhere = settings.shown();
        elsewhere.providers[0].address = Some("https://example.com".into());
        // The web search has a key of its own, which stays when other things change.
        elsewhere.web_search =
            WebSearch { engine: SearchEngine::Brave, key: Some("brave-secret".into()), ..WebSearch::default() };
        settings.change(elsewhere).unwrap();
        assert_eq!(key(&open()), None);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("brave-secret"));
        let settings = open();
        assert!(settings.shown().web_search.key.is_none());
        settings.change(settings.shown()).unwrap();
        assert_eq!(open().get().web_search.key.as_deref(), Some("brave-secret"));
        let mut without = settings.shown();
        without.web_search.has_key = false;
        assert!(settings.change(without.clone()).is_err(), "Brave needs a key");
        without.web_search = WebSearch::default();
        settings.change(without).unwrap();
        assert!(open().safe.names(OF_THE_HOME).is_empty());
    }

    #[test]
    fn a_home_goes_on_with_suggestions_only_if_somebody_chose_that() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("ai.json");
        let recovery = hub_blobs::Key::generate().unwrap();
        let open = || {
            let safe = Safe::open(place.path().join("safe"), &recovery).unwrap();
            Settings::open(file.clone(), safe, OF_THE_HOME).unwrap()
        };
        let level = || open().household().shared.level;
        let write = |household: serde_json::Value| {
            std::fs::write(&file, serde_json::json!({ "household": household }).to_string()).unwrap();
        };
        assert_eq!(level(), Autonomy::HelpsOut);
        write(serde_json::json!({ "shared": { "level": "suggests" }, "most": "works_freely" }));
        assert_eq!(level(), Autonomy::HelpsOut, "what every home had");
        write(serde_json::json!({ "shared": { "level": "only_when_asked" }, "most": "works_freely" }));
        assert_eq!(level(), Autonomy::OnlyWhenAsked);
        let suggests = AutonomySettings { level: Autonomy::Suggests, ..Default::default() };
        open().set_household(HouseholdAutonomy { shared: suggests, ..Default::default() }).unwrap();
        assert_eq!(level(), Autonomy::Suggests);
    }
}

#[cfg(test)]
mod lines {
    use super::*;

    /// Two models outside, two at home.
    fn settings(small: &str, standins: &[&str]) -> Settings {
        let provider = |name: &str, address: Option<&str>| AiProvider {
            name: name.into(),
            protocol: AiProtocol::OpenAiChat,
            address: address.map(Into::into),
            key: None,
            has_key: false,
            account: None,
            passes_on: false,
        };
        let model = |name: &str, provider: &str| AiModel {
            name: name.into(),
            provider: provider.into(),
            model: name.to_lowercase(),
            context_window: 100_000,
            max_output: 8000,
            effort: AiEffort::High,
            web_search: false,
            price: None,
        };
        let current = AiSettings {
            providers: vec![provider("Claude", None), provider("Basement", Some("http://basement:11434/v1"))],
            models: vec![
                model("Opus", "Claude"),
                model("Haiku", "Claude"),
                model("Big", "Basement"),
                model("Little", "Basement"),
            ],
            small_model: Some(small.into()),
            standins: standins.iter().map(ToString::to_string).collect(),
            ..AiSettings::default()
        };
        check(&current).unwrap();
        let place = tempfile::tempdir().unwrap();
        let safe = Safe::open(place.path().join("safe"), &hub_blobs::Key::generate().unwrap()).unwrap();
        let file = place.path().join("ai.json");
        Settings { file, safe, in_safe: OF_THE_HOME.into(), current: RwLock::new(Arc::new(current)) }
    }

    #[test]
    fn a_program_at_home_can_pass_everything_on() {
        let mut all = (*settings("Haiku", &[]).get()).clone();
        let at_home = |all: &AiSettings| -> Vec<String> {
            let all = candidates(all, &Payer::Home(None)).into_iter();
            all.filter(|one| one.choice.at_home).map(|one| one.choice.name).collect()
        };
        all.models[2].model = "cloud-watcher:8b".into();
        assert_eq!(at_home(&all), ["Big", "Little"]);
        // Ollama runs these itself.
        for name in ["kimi-k2.5:cloud", "gpt-oss:120b-cloud"] {
            all.models[2].model = name.into();
            assert_eq!(at_home(&all), ["Little"], "{name}");
        }
        all.providers[1].passes_on = true;
        assert!(at_home(&all).is_empty());
    }

    /// Without writing it down.
    fn change(settings: &Settings, mut new: AiSettings) {
        settings.remember_those_at_home(&mut new);
        settings.keep_ranking(&mut new);
        check(&new).unwrap();
        *settings.current.write() = Arc::new(new);
    }

    fn names(line: Vec<Candidate>) -> Vec<String> {
        line.into_iter().map(|one| one.choice.name).collect()
    }

    fn wants(model: Option<&str>, uses: &[(AiUse, &str)]) -> Wishes {
        let uses = uses.iter().map(|(what, name)| (*what, name.to_string())).collect();
        Wishes { model: model.map(Into::into), uses, ..Wishes::default() }
    }

    #[test]
    fn what_was_meant_for_a_model_at_home_stays_at_home() {
        let settings = settings("Haiku", &["Haiku", "Little", "Opus"]);
        let line = |what, model| names(settings.line(what, &wants(model, &[])));
        assert_eq!(line(AiUse::Assistant, None), ["Opus", "Haiku", "Little"]);
        assert_eq!(line(AiUse::Assistant, Some("Haiku")), ["Haiku", "Opus", "Little"], "the best one steps in first");
        assert_eq!(line(AiUse::Assistant, Some("Big")), ["Big", "Little"]);
        // Finding a title means reading what was said.
        assert_eq!(line(AiUse::Small, None), ["Haiku", "Opus", "Little"]);
        assert_eq!(line(AiUse::Small, Some("Big")), ["Little", "Big"]);
        assert_eq!(line(AiUse::Wiki, Some("Big")), ["Little", "Big"]);
    }

    #[test]
    fn what_was_meant_for_a_model_at_home_stays_there_when_it_is_gone() {
        let settings = settings("Haiku", &["Haiku", "Little"]);
        let without = |names: &[&str]| {
            let mut home = settings.shown();
            home.models.retain(|model| !names.contains(&model.name.as_str()));
            home.standins.retain(|name| !names.contains(&name.as_str()));
            home.small_model = home.small_model.filter(|name| !names.contains(&name.as_str()));
            change(&settings, home);
        };
        let line = |what, wishes: &Wishes| {
            let (line, by) = settings.line_and_why(what, wishes);
            (names(line).join(", "), by)
        };
        let big = wants(Some("Big"), &[]);
        let tasks = wants(Some("Opus"), &[(AiUse::Tasks, "Big")]);
        let chats = wants(Some("Big"), &[(AiUse::Tasks, "Opus")]);

        without(&["Big"]);
        assert_eq!(line(AiUse::Assistant, &big), ("Little".into(), ChosenBy::Default));
        assert_eq!(line(AiUse::Small, &big), ("Little".into(), ChosenBy::Default));
        assert_eq!(line(AiUse::Tasks, &tasks), ("Little".into(), ChosenBy::Person));
        assert_eq!(line(AiUse::Assistant, &tasks).0, "Opus, Haiku, Little");
        assert_eq!(line(AiUse::Tasks, &chats).0, "Opus, Haiku, Little", "they have chosen that one for it");
        assert_eq!(settings.instead(&Wishes::default())["Big"].as_ref().unwrap().name, "Little");

        without(&["Little"]);
        assert_eq!(line(AiUse::Assistant, &big), (String::new(), ChosenBy::Default));
        assert_eq!(settings.gone_from_home(AiUse::Assistant, &big).unwrap().0, "Big");
        assert_eq!(settings.instead(&Wishes::default())["Big"], None);
        // What ran elsewhere anyway can be done by any other.
        without(&["Haiku"]);
        assert_eq!(line(AiUse::Assistant, &wants(Some("Haiku"), &[])), ("Opus".into(), ChosenBy::Hub));
    }

    #[test]
    fn no_model_elsewhere_gets_the_name_of_one_at_home() {
        let settings = settings("Little", &["Big"]);
        let big = || names(settings.line(AiUse::Assistant, &wants(Some("Big"), &[])));
        let mut home = settings.shown();
        home.uses = [(AiUse::Coding, "Big".into())].into();
        home.providers[1].address = Some("https://models.example.com/v1".into());
        change(&settings, home);
        let mut now = settings.shown();
        assert_eq!(now.models[2].name, "Big (Basement)");
        assert_eq!(now.small_model.as_deref(), Some("Little (Basement)"));
        assert_eq!((now.standins[0].as_str(), now.uses[&AiUse::Coding].as_str()), ("Big (Basement)", "Big (Basement)"));
        assert!(big().is_empty());

        // Back at home it is the one that they had chosen, and the names of the others stay.
        now.providers[1].address = Some("http://basement:11434/v1".into());
        now.models[2].name = "Big".into();
        (now.standins, now.uses) = Default::default();
        change(&settings, now);
        assert_eq!(big(), ["Big"]);
        assert!(!settings.get().were_at_home.contains("Big"));
    }

    /// The same settings with models that the hub knows.
    fn known(change: impl FnOnce(&mut AiSettings)) -> Settings {
        let settings = settings("Haiku", &[]);
        let mut home = (*settings.get()).clone();
        for (model, name) in
            home.models.iter_mut().zip(["claude-sonnet-5-6", "claude-haiku-5-5", "qwen4:35b", "qwen4:4b"])
        {
            model.model = name.into();
        }
        let best = AiModel { name: "Best".into(), model: "claude-opus-5-6".into(), ..home.models[0].clone() };
        home.models[0].name = "Sonnet".into();
        home.models.push(best);
        change(&mut home);
        *settings.current.write() = Arc::new(home);
        settings
    }

    #[test]
    fn the_best_model_builds() {
        let first = |settings: &Settings, wishes: &Wishes| {
            let (line, by) = settings.line_and_why(AiUse::Building, wishes);
            (names(line).join(", "), by)
        };
        let nothing = Wishes::default();
        let usual = known(|_| {});
        assert_eq!(usual.ranking(), ["Best", "Sonnet", "Haiku", "Big", "Little"]);
        assert_eq!(first(&usual, &nothing), ("Best, Sonnet".into(), ChosenBy::Ranking));
        assert_eq!(names(usual.line(AiUse::Assistant, &nothing)), ["Sonnet"], "everything else stays as it is");
        // Their default model is for chats.
        assert_eq!(first(&usual, &wants(Some("Haiku"), &[])), ("Best, Haiku".into(), ChosenBy::Ranking));
        // What stays at home is built there, too.
        assert_eq!(first(&usual, &wants(Some("Little"), &[])), ("Big, Little".into(), ChosenBy::Ranking));
        let here = Wishes { for_all: true, ..wants(Some("Haiku"), &[]) };
        assert_eq!(first(&usual, &here), ("Haiku".into(), ChosenBy::Default), "they chose it for this chat");
        let own = wants(None, &[(AiUse::Building, "Haiku")]);
        assert_eq!(first(&usual, &own), ("Haiku, Sonnet".into(), ChosenBy::Person));

        let of_the_home = known(|home| home.uses = [(AiUse::Building, "Haiku".into())].into());
        assert_eq!(first(&of_the_home, &nothing), ("Haiku, Sonnet".into(), ChosenBy::Home));
        let at_home = known(|home| home.models.rotate_left(2));
        assert_eq!(first(&at_home, &nothing), ("Big".into(), ChosenBy::Ranking));
        // One that cannot read the guide is not the best one for it.
        let tight = known(|home| home.models[4].context_window = 32_000);
        assert_eq!(first(&tight, &nothing), ("Sonnet".into(), ChosenBy::Ranking));
    }

    #[test]
    fn people_rank_the_models() {
        let settings = known(|home| home.standins = vec!["Little".into(), "Haiku".into(), "Sonnet".into()]);
        let shown = settings.shown();
        assert_eq!(shown.ranking.as_ref(), Some(&shown.suggested));
        assert_eq!(settings.standins(), ["Sonnet", "Haiku", "Little"]);

        let rank = |order: &[&str]| {
            let order = order.iter().map(ToString::to_string).collect();
            change(&settings, AiSettings { ranking: Some(order), ..settings.shown() });
        };
        rank(&["Big", "Best", "Haiku", "Haiku", "Gone"]);
        assert_eq!(settings.ranking(), ["Big", "Best", "Sonnet", "Haiku", "Little"]);
        assert_eq!(names(settings.line(AiUse::Building, &Wishes::default()))[0], "Big");
        // An app that is older than this sends nothing, and changes nothing.
        change(&settings, AiSettings { ranking: None, ..settings.shown() });
        assert_eq!(settings.ranking()[0], "Big");
        // A new one that is better than all the others is the first.
        let mut home = settings.shown();
        home.models.retain(|model| model.name != "Best");
        change(&settings, home.clone());
        assert_eq!(settings.ranking(), ["Big", "Sonnet", "Haiku", "Little"]);
        let best = AiModel { name: "New".into(), model: "claude-opus-6".into(), ..home.models[0].clone() };
        home.models.push(best);
        change(&settings, home);
        assert_eq!(settings.ranking(), ["New", "Big", "Sonnet", "Haiku", "Little"]);

        // Whoever goes back to the suggestion has nothing of their own any more.
        let suggested = settings.shown().suggested;
        rank(&suggested.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(settings.get().ranking, None);
        assert!(settings.get().suggested.is_empty());
    }

    #[test]
    fn nobody_steps_in_unless_the_owner_wants_it() {
        let settings = settings("Haiku", &[]);
        let line = |what, model| names(settings.line(what, &wants(model, &[])));
        assert_eq!(line(AiUse::Assistant, None), ["Opus"]);
        assert_eq!(line(AiUse::Small, None), ["Haiku", "Opus"]);
        assert_eq!(line(AiUse::Assistant, Some("Little")), ["Little"]);
    }

    #[test]
    fn a_chat_between_people_can_have_a_model_of_its_own() {
        let settings = settings("Haiku", &["Little"]);
        let name = |now: &AiUseNow| now.model.as_ref().map(|model| model.name.clone());
        let usual = settings.in_chat(&Wishes::default());
        assert_eq!((name(&usual.now).as_deref(), usual.now.chosen_by), (Some("Opus"), ChosenBy::Hub));
        assert_eq!(usual.listens.unwrap().name, "Haiku");
        assert_eq!((usual.sends_to, usual.models.len(), usual.gone), (vec!["Claude".to_owned()], 4, None));

        let at_home = Wishes { model: Some("Big".into()), stays: true, ..Wishes::default() };
        let chosen = settings.in_chat(&at_home);
        assert_eq!((name(&chosen.now).as_deref(), chosen.now.chosen_by), (Some("Big"), ChosenBy::Person));
        assert_eq!(name(&chosen.usual).as_deref(), Some("Opus"));
        assert_eq!(chosen.listens.unwrap().name, "Little");
        assert!(chosen.sends_to.is_empty());

        // The home does not have it any more, and what is said there still goes nowhere else.
        let mut home = (*settings.get()).clone();
        home.models.retain(|model| model.name != "Big");
        *settings.current.write() = Arc::new(home.clone());
        let gone = settings.in_chat(&at_home);
        assert_eq!((name(&gone.now).as_deref(), gone.gone.as_deref()), (Some("Little"), Some("Big")));
        assert!(gone.sends_to.is_empty());
        home.models.retain(|model| model.provider == "Claude");
        home.standins.clear();
        *settings.current.write() = Arc::new(home);
        let gone = settings.in_chat(&at_home);
        assert_eq!((gone.now.model, gone.listens), (None, None));
        assert!(gone.sends_to.is_empty());
    }

    #[test]
    fn each_kind_of_work_can_have_a_model_of_its_own() {
        let settings = settings("Haiku", &[]);
        let mut home = (*settings.get()).clone();
        home.uses = [(AiUse::Reading, "Little".into()), (AiUse::Coding, "Haiku".into())].into();
        *settings.current.write() = Arc::new(home);
        let first = |what, wishes: &Wishes| {
            let (line, by) = settings.line_and_why(what, wishes);
            (names(line), by)
        };
        let nothing = Wishes::default();
        assert_eq!(first(AiUse::Assistant, &nothing), (vec!["Opus".into()], ChosenBy::Hub));
        assert_eq!(first(AiUse::Coding, &nothing), (vec!["Haiku".into()], ChosenBy::Home));
        // The owner wants mail to be read at home, so it isn't read elsewhere when that model is away.
        assert_eq!(first(AiUse::Reading, &nothing), (vec!["Little".into()], ChosenBy::Home));
        // What a person wants comes before what the home wants, first for this kind of work and then for everything.
        let own = wants(Some("Opus"), &[(AiUse::Tasks, "Haiku")]);
        assert_eq!(first(AiUse::Tasks, &own), (vec!["Haiku".into()], ChosenBy::Person));
        assert_eq!(first(AiUse::Coding, &own), (vec!["Opus".into()], ChosenBy::Default));
        assert_eq!(first(AiUse::Reading, &own).1, ChosenBy::Home, "a better one for chats is not meant for this");
        let at_home = wants(Some("Big"), &[]);
        assert_eq!(first(AiUse::Small, &at_home), (vec!["Big".into()], ChosenBy::Hub));
        assert_eq!(first(AiUse::Reading, &at_home), (vec!["Little".into(), "Big".into()], ChosenBy::Home));

        assert_eq!(first(AiUse::Tasks, &nothing), (vec!["Opus".into()], ChosenBy::Hub), "nobody else is picked for it");

        // Everything is done at home, except for what the owner wants to be done elsewhere.
        let mut home = (*settings.get()).clone();
        home.models.rotate_left(2);
        home.small_model = None;
        home.uses = [(AiUse::Photos, "Opus".into())].into();
        *settings.current.write() = Arc::new(home);
        assert_eq!(first(AiUse::Photos, &nothing), (vec!["Opus".into(), "Big".into()], ChosenBy::Home));
        assert_eq!(first(AiUse::Reading, &nothing), (vec!["Big".into()], ChosenBy::Hub));
        assert_eq!(
            first(AiUse::Photos, &at_home),
            (vec!["Big".into()], ChosenBy::Hub),
            "a person decides for themselves"
        );
    }
}
