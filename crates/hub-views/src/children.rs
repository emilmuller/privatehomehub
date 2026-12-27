//! What a child has asked for and what somebody who manages it has said, for the child and for them. The hub decides who
//! may answer.

use hub_protocol::{
    PersonSummary,
    children::{ChildAlert, ChildArea, ChildPermissions, ChildRequest},
};
use hub_words::{Region, and, capital, or};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::chat::first_name;

/// Who reads it, and when.
pub struct Reader<'a> {
    /// Whether it is the child.
    pub is_child: bool,
    pub people: &'a [PersonSummary],
    pub region: &'a Region,
    pub now: &'a ZonedDateTime,
}

/// A request, with an answer or without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub id: Uuid,
    pub area: ChildArea,
    pub title: String,
    /// What else there is to know, and when it was.
    pub text: String,
    /// The most likely one first.
    pub does: Vec<Does>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// With what is on the button.
    Allow(&'static str),
    Deny,
    /// The child doesn't want it any more.
    Cancel,
}

impl Does {
    pub fn label(self) -> &'static str {
        match self {
            Self::Allow(label) => label,
            Self::Deny => "Don't allow",
            Self::Cancel => "Cancel request",
        }
    }
}

impl Reader<'_> {
    /// Why the assistant said that the child needs help, and when.
    pub fn alerts(&self, all: &ChildPermissions) -> Vec<String> {
        let when = |alert: &ChildAlert| capital(&self.region.ago(alert.at, self.now));
        all.alerts.iter().map(|alert| format!("{}: {}", when(alert), alert.text)).collect()
    }

    /// Those without an answer. Whoever asked first has waited the longest.
    pub fn waiting(&self, all: &ChildPermissions) -> Vec<Asked> {
        let mut waiting: Vec<_> = all.waiting().map(|request| self.waits(request)).collect();
        waiting.reverse();
        waiting
    }

    fn waits(&self, request: &ChildRequest) -> Asked {
        let asked = format!("Asked {}", self.region.ago(request.at, self.now));
        let does = match self.is_child {
            true => vec![Does::Cancel],
            false => vec![Does::Allow(request.lasts.allow()), Does::Deny],
        };
        shown(request, asked, does)
    }

    /// Those with an answer that still counts, the newest first.
    pub fn answered(&self, all: &ChildPermissions) -> Vec<Asked> {
        all.requests.iter().filter_map(|request| self.was(request)).collect()
    }

    fn was(&self, request: &ChildRequest) -> Option<Asked> {
        let answer = request.answer?;
        let who = self.people.iter().find(|one| Some(one.person.id) == answer.by);
        let who = who.map(|one| format!(" by {}", first_name(&one.person.name))).unwrap_or_default();
        let what = if answer.is_allowed { "Allowed" } else { "Not allowed" };
        let when = match answer.until {
            // After that, the child can ask again.
            Some(until) => format!("until {}", self.region.until(until, self.now)),
            None => self.region.ago(answer.at, self.now),
        };
        let other = if answer.is_allowed { Does::Deny } else { Does::Allow(request.lasts.allow()) };
        Some(shown(request, format!("{what}{who} {when}"), if self.is_child { vec![] } else { vec![other] }))
    }
}

fn shown(request: &ChildRequest, when: String, does: Vec<Does>) -> Asked {
    let details = request.details.lines().map(str::trim).filter(|line| !line.is_empty());
    let text = details.map(str::to_owned).chain([when]).collect::<Vec<_>>().join(" · ");
    Asked { id: request.id, area: request.area, title: capital(&request.what), text, does }
}

/// Those who manage a child, by their first names. Without anybody else, administrators do.
fn managers(child: &PersonSummary, people: &[PersonSummary]) -> Vec<String> {
    let with_account = || people.iter().filter(|one| one.account.is_some());
    let mut managers: Vec<_> = with_account().filter(|one| child.carers.contains(&one.person.id)).collect();
    if managers.is_empty() {
        let is_in_charge = |one: &&PersonSummary| one.account.as_ref().is_some_and(|one| one.role.is_in_charge());
        managers = with_account().filter(is_in_charge).collect();
    }
    managers.into_iter().map(|one| first_name(&one.person.name).to_owned()).collect()
}

/// What the rules are about, for whoever sees them.
pub fn about(child: &PersonSummary, people: &[PersonSummary], is_child: bool) -> String {
    if !is_child {
        let name = first_name(&child.person.name);
        return format!(
            "With “Ask first”, you get a notification when {name} wants to do something, and it waits for you."
        );
    }
    let who = or(managers(child, people)).unwrap_or_else(|| "someone who manages your account".into());
    format!("With “Ask first”, {who} gets a notification when you want to do something, and it waits for an answer.")
}

/// When the assistant tells whoever manages a child that it needs them, and how much it tells.
pub fn about_alerts(child: &PersonSummary, people: &[PersonSummary], is_child: bool) -> String {
    if !is_child {
        let name = first_name(&child.person.name);
        return format!(
            "If the assistant thinks {name} is in danger, you get an alert that says why, but not what {name} wrote. \
             {name} sees that it was sent. If {name} says that home isn't safe, nobody at home gets one, and the \
             assistant points to a helpline."
        );
    }
    let who = and(managers(child, people)).unwrap_or_else(|| "whoever manages your account".into());
    format!(
        "If the assistant thinks you're in danger, it alerts {who}. The alert says why, but not what you wrote. If you say \
         that home isn't safe, nobody at home gets one."
    )
}

<<<<<<< HEAD
=======
/// What the assistant never does for a child, and what the hub has no hand in.
pub fn about_adult_sites(child: &PersonSummary, is_child: bool) -> String {
    let (for_whom, whose) = match first_name(&child.person.name) {
        _ if is_child => ("you", "your devices".to_owned()),
        name => (name, format!("{name}'s devices")),
    };
    format!("The assistant doesn't open them for {for_whom}. This doesn't affect web browsers on {whose}.")
}

>>>>>>> main
#[cfg(test)]
mod tests {
    use hub_protocol::{
        Account, Person, Role,
        children::{ChildAnswer, Lasts},
    };
    use jiff::Timestamp;

    use super::*;

    fn somebody(name: &str, role: Role, carers: &[Uuid]) -> PersonSummary {
        PersonSummary {
            person: Person { id: Uuid::now_v7(), name: name.into() },
            account: Some(Account { username: name.to_lowercase(), role }),
            birthday: None,
            carers: carers.to_vec(),
            removed: None,
        }
    }

    fn at(time: &str) -> Timestamp {
        format!("2026-12-27T{time}[Europe/Oslo]").parse::<ZonedDateTime>().unwrap().timestamp()
    }

    #[test]
    fn a_request_says_what_and_when_and_who_answered() {
        let (anna, now) =
            (somebody("Anna Berg", Role::Member, &[]), "2026-12-27T14:00[Europe/Oslo]".parse::<ZonedDateTime>());
        let request = |time: &str, what: &str, details: &str, lasts, answer| ChildRequest {
            id: Uuid::now_v7(),
            area: ChildArea::Contacts,
            what: what.into(),
            details: details.into(),
            lasts,
            at: at(time),
            answer,
        };
        let by = |is_allowed, until| Some(ChildAnswer { is_allowed, by: Some(anna.person.id), at: at("13:00"), until });
        let all = ChildPermissions {
            person: Uuid::now_v7(),
            rules: vec![],
            requests: vec![
                request("13:50", "connect a mailbox", "", Lasts::Hours, None),
                request("13:20", "let the assistant do this", "Unlock the door?\nDoor: unlock\n", Lasts::Once, None),
                request("12:50", "chat with Oskar", "From the home “Hansen”", Lasts::Always, by(true, None)),
                request("12:40", "sign in", "", Lasts::Hours, by(false, Some(at("15:00")))),
            ],
            alerts: vec![ChildAlert { id: Uuid::now_v7(), text: "Call them now.".into(), at: at("13:58") }],
        };
        let (people, region, now) = ([anna.clone()], Region::from_locale("nb-NO"), now.unwrap());
        let parent = Reader { is_child: false, people: &people, region: &region, now: &now };
        let lines = |asked: Vec<Asked>| -> Vec<(String, String, Vec<&str>)> {
            asked
                .into_iter()
                .map(|one| (one.title, one.text, one.does.into_iter().map(Does::label).collect()))
                .collect()
        };
        assert_eq!(
            lines(parent.waiting(&all)),
            [
                (
                    "Let the assistant do this".to_owned(),
                    "Unlock the door? · Door: unlock · Asked 40 minutes ago".to_owned(),
                    vec!["Allow once", "Don't allow"]
                ),
                (
                    "Connect a mailbox".to_owned(),
                    "Asked 10 minutes ago".to_owned(),
                    vec!["Allow for 24 hours", "Don't allow"]
                ),
            ]
        );
        assert_eq!(
            lines(parent.answered(&all)),
            [
                (
                    "Chat with Oskar".to_owned(),
                    "From the home “Hansen” · Allowed by Anna today at 13:00".to_owned(),
                    vec!["Don't allow"]
                ),
                ("Sign in".to_owned(), "Not allowed by Anna until today 15:00".to_owned(), vec!["Allow for 24 hours"]),
            ]
        );
        assert_eq!(parent.alerts(&all), ["2 minutes ago: Call them now."]);
        let child = Reader { is_child: true, ..parent };
        assert_eq!(child.waiting(&all)[0].does, [Does::Cancel]);
        assert!(child.answered(&all).iter().all(|one| one.does.is_empty()));
    }

    #[test]
    fn a_child_knows_who_decides() {
        let [anna, emil] =
            [("Anna Berg", Role::Member), ("Emil Berg", Role::Owner)].map(|(name, role)| somebody(name, role, &[]));
        let leo = |carers: &[Uuid]| somebody("Leo Berg", Role::Child, carers);
        let people = [anna.clone(), emil];
        assert!(about(&leo(&[anna.person.id]), &people, true).contains("Anna gets a notification"));
        assert!(about(&leo(&[]), &people, true).contains("Emil gets a notification"));
        assert!(about_alerts(&leo(&[anna.person.id]), &people, false).contains("not what Leo wrote"));
<<<<<<< HEAD
=======
        assert!(about_adult_sites(&leo(&[]), false).ends_with("on Leo's devices."));
>>>>>>> main
    }
}
