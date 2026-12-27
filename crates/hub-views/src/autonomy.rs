//! How much the AI does by itself, in words: what each level means in one place, and what there is to choose from there.

use hub_protocol::{
    ai::{Autonomy, AutonomySettings},
    wiki::Topic,
};

pub fn about(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Does nothing until someone asks",
        Autonomy::Suggests => "Suggests one thing a day at most, and changes nothing before you accept",
        Autonomy::HelpsOut => {
            "Makes obvious changes and tells you about them. Suggests everything else, and never deletes anything"
        }
        Autonomy::WorksFreely => {
            "Can also move, rename and delete what's already there, day and night. You can undo every change"
        }
    }
}

/// The same for what everyone at home shares.
pub fn about_shared(level: Autonomy) -> String {
    match level {
        Autonomy::OnlyWhenAsked => about(level).into(),
        _ => {
            let reads = "Also reads new posts and notes right away, and saves facts in the wiki and tasks in To-do";
            format!("{}. {reads}", about(level))
        }
    }
}

/// The same for a mailbox.
pub fn about_mail(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Finds emails and answers questions about them only when you ask",
        Autonomy::Suggests => "Sorts and summarizes new emails, and suggests replies",
        Autonomy::HelpsOut => "Also moves and labels emails, and writes drafts. You can undo every change",
        Autonomy::WorksFreely => {
            "Also does what each new email needs, and notifies you only when it matters. Asks before it sends anything"
        }
    }
}

/// How the AI can keep photos in order.
pub const LEVELS_OF_PHOTOS: [Autonomy; 2] = [Autonomy::OnlyWhenAsked, Autonomy::HelpsOut];

pub fn about_photos(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked | Autonomy::Suggests => "Organizes photos only when someone asks",
        Autonomy::HelpsOut | Autonomy::WorksFreely => "Creates albums, and groups similar photos and duplicates",
    }
}

/// How much it does in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// What somebody has chosen just for this place.
    pub own: Option<Autonomy>,
    /// What counts there without that.
    pub usual: Autonomy,
    /// Nobody can choose more.
    pub most: Autonomy,
}

/// One of the things to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// None for what counts without a choice.
    pub level: Option<Autonomy>,
    pub name: String,
    pub note: String,
}

impl Level {
    pub fn of(settings: &AutonomySettings, topic: &Topic, most: Autonomy) -> Self {
        let mut without = settings.clone();
        without.choose(topic.clone(), None);
        let own = settings.areas.get(topic).map(|level| (*level).min(most));
        Self { own, usual: without.of(topic).min(most), most }
    }

    pub fn now(self) -> Autonomy {
        self.own.unwrap_or(self.usual)
    }

    /// All that somebody can choose there. `usual_of` is the name of what it follows without a choice.
    pub fn steps(self, usual_of: &str, about: impl Fn(Autonomy) -> String) -> Vec<Step> {
        let usual =
            Step { level: None, name: format!("{} (default)", self.usual.name()), note: format!("Same as {usual_of}") };
        [usual].into_iter().chain(steps(self.most, about)).collect()
    }
}

/// All levels that somebody can choose.
pub fn steps(most: Autonomy, about: impl Fn(Autonomy) -> String) -> impl Iterator<Item = Step> {
    let allowed = Autonomy::ALL.into_iter().filter(move |level| *level <= most);
    allowed.map(move |level| Step { level: Some(level), name: level.name().into(), note: about(level) })
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::Area;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_place_follows_what_it_is_a_part_of_until_somebody_chooses() {
        let (mail, mailbox) = (Area::Mail.topic(), Topic::mail_account(Uuid::from_u128(1)));
        let mut settings = AutonomySettings { level: Autonomy::Suggests, ..Default::default() };
        let at = |settings: &AutonomySettings, topic| Level::of(settings, topic, Autonomy::HelpsOut);
        assert_eq!(at(&settings, &mailbox), Level { own: None, usual: Autonomy::Suggests, most: Autonomy::HelpsOut });

        settings.choose(mail.clone(), Some(Autonomy::OnlyWhenAsked));
        assert_eq!(at(&settings, &mailbox).now(), Autonomy::OnlyWhenAsked);

        // The owner allows less than they chose.
        settings.choose(mailbox.clone(), Some(Autonomy::WorksFreely));
        let level = at(&settings, &mailbox);
        assert_eq!((level.now(), level.usual), (Autonomy::HelpsOut, Autonomy::OnlyWhenAsked));

        let steps = level.steps("Personal", |level| about(level).into());
        let names: Vec<_> = steps.iter().map(|step| step.name.as_str()).collect();
        assert_eq!(names, ["Only when asked (default)", "Only when asked", "Suggests", "Helps out"]);
    }
}
