//! What the AI may look at in the background. People have to allow it once, because it leaves the home and costs something.
//! What the AI does when somebody asks for it needs no such answer, and neither does a model that runs at home.
//!
//! The answers are in a file of their own and not in a database that an AI can change. Whatever sends something to a model
//! by itself asks here right before, see [`Agents::looks_at_photos`](crate::Agents::looks_at_photos).

use std::{io, path::PathBuf};

use hub_protocol::ai::{AiChoice, AiSees};
use hub_safe::write_file;
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::standins::Candidate;

/// Whose something is: that of an account or a group, or without an id of everybody at home.
pub type Whose = Option<Uuid>;

pub struct Consents {
    /// Next to the settings, so that it is there as long as the models are.
    file: PathBuf,
    all: Mutex<Vec<Answer>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Answer {
    what: AiSees,
    whose: Whose,
    allowed: bool,
    /// Who runs the model that they said yes to. Another provider has to be allowed again.
    provider: Option<String>,
    /// Whoever said so.
    person: Uuid,
    at: Timestamp,
}

impl Answer {
    fn is_about(&self, what: AiSees, whose: Whose) -> bool {
        self.what == what && self.whose == whose
    }

    /// None if it says nothing about this model.
    fn about(&self, model: &AiChoice) -> Option<bool> {
        match self.allowed {
            true if model.at_home || self.provider.as_ref() == Some(&model.provider) => Some(true),
            true => None,
            false => Some(false),
        }
    }
}

impl Consents {
    pub fn open(file: PathBuf) -> Self {
        let all = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json).unwrap_or_else(|error| {
                // Asking again is better than sending what nobody allowed.
                tracing::error!("{} is damaged, so nobody has allowed the AI anything: {error}", file.display());
                Vec::new()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::error!("Cannot read what the AI may look at: {error}");
                Vec::new()
            }
        };
        Self { file, all: Mutex::new(all) }
    }

    /// What somebody has said about this model. None if they have to be asked.
    pub fn answer(&self, what: AiSees, whose: Whose, model: &AiChoice) -> Option<bool> {
        self.all.lock().iter().find(|answer| answer.is_about(what, whose))?.about(model)
    }

    pub fn allows(&self, what: AiSees, whose: Whose, model: &AiChoice) -> bool {
        self.answer(what, whose, model).unwrap_or(model.at_home)
    }

    /// Those of `line` that may look at something, the chosen one first.
    pub fn allowed(&self, what: AiSees, whose: Whose, mut line: Vec<Candidate>) -> Vec<Candidate> {
        let may = |one: &Candidate| self.allows(what, whose, &one.choice);
        // When the one that people know of may not, another one that steps in for it does not either.
        if !line.first().is_some_and(may) {
            return Vec::new();
        }
        line.retain(may);
        line
    }

    pub fn set(
        &self,
        (what, whose): (AiSees, Whose),
        allowed: bool,
        model: Option<&AiChoice>,
        person: Uuid,
    ) -> io::Result<()> {
        let provider = model.map(|model| model.provider.clone());
        let answer = Answer { what, whose, allowed, provider, person, at: Timestamp::now() };
        let mut all = self.all.lock();
        let mut new: Vec<Answer> = all.iter().filter(|answer| !answer.is_about(what, whose)).cloned().collect();
        new.push(answer);
        write_file(&self.file, &serde_json::to_vec_pretty(&new)?)?;
        *all = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by(provider: &str) -> AiChoice {
        AiChoice {
            name: provider.into(),
            provider: provider.into(),
            at_home: provider == "Basement",
            ..AiChoice::default()
        }
    }

    #[test]
    fn asks_before_anything_leaves_the_home() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("consents.json");
        let consents = Consents::open(file.clone());
        let (anna, emil) = (Some(Uuid::from_u128(1)), Some(Uuid::from_u128(2)));
        let may = |consents: &Consents, whose, provider| {
            let model = by(provider);
            (consents.allows(AiSees::Photos, whose, &model), consents.answer(AiSees::Photos, whose, &model))
        };
        assert_eq!(may(&consents, anna, "Claude"), (false, None));
        assert_eq!(may(&consents, anna, "Basement"), (true, None));

        consents.set((AiSees::Photos, anna), true, Some(&by("Claude")), Uuid::nil()).unwrap();
        // It is kept, and says nothing about anybody else or another provider.
        for consents in [&consents, &Consents::open(file.clone())] {
            assert_eq!(may(consents, anna, "Claude"), (true, Some(true)));
            assert_eq!(may(consents, anna, "Basement"), (true, Some(true)));
            assert_eq!(may(consents, anna, "Another"), (false, None));
            assert_eq!(may(consents, emil, "Claude"), (false, None));
            assert_eq!(may(consents, None, "Claude"), (false, None));
        }

        consents.set((AiSees::Photos, anna), false, Some(&by("Claude")), Uuid::nil()).unwrap();
        for provider in ["Claude", "Another", "Basement"] {
            assert_eq!(may(&consents, anna, provider), (false, Some(false)));
        }
        std::fs::write(&file, "{").unwrap();
        assert_eq!(may(&Consents::open(file), anna, "Claude"), (false, None));
    }
}
