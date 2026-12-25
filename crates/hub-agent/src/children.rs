//! What the AI minds when it talks to a child, whose account the parents look after.

use hub_protocol::PersonSummary;
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{account::Account, people};

const FOR_A_CHILD: &str = "\
# {person} is a child
{age}The account is managed by {parents}. Use words and examples that fit the age, and keep to what is suitable for it, also when \
you search the web or suggest something to watch, read or play. With homework, explain and ask back, so that {person} \
finds the answer. Do not write it for them.
Do not help to buy something, to sign up for a service, or to meet or write to someone from the internet. Say that \
{parents} can help with that.
If {person} is being hurt, is in danger or wants to hurt themselves, stay calm and take it seriously. Say that it was \
right to tell you, give the number for emergencies or of a helpline for children where they live, and ask them to talk to \
{parents} or another adult they trust now.
What {person} tells you stays private, and you never pass it on. If {parents} should know about something, encourage \
{person} to tell them.";

/// What to add to the instructions if this is the account of a child.
pub async fn instructions(account: &Account, id: Uuid) -> anyhow::Result<Option<String>> {
    let everybody = (account.hub.people)().await?;
    let child = everybody.iter().find(|one| one.person.id == id && people::is_child(one));
    Ok(child.map(|child| filled_in(child, &everybody, ZonedDateTime::now().date())))
}

fn filled_in(child: &PersonSummary, everybody: &[PersonSummary], today: Date) -> String {
    let parents = people::names(&child.carers, everybody).unwrap_or_else(|| "their parents".into());
    let name = &child.person.name;
    let age = match child.birthday.and_then(|born| people::age(born, today)) {
        Some(years) => format!("{name} is {years} years old. "),
        None => String::new(),
    };
    FOR_A_CHILD.replace("{age}", &age).replace("{parents}", &parents).replace("{person}", name)
}

#[cfg(test)]
mod tests {
    use hub_protocol::Role;
    use jiff::civil::date;

    use super::*;
    use crate::people::tests::somebody;

    #[test]
    fn it_knows_how_old_a_child_is_and_whom_to_ask() {
        let [alice, bob] = ["Alice", "Bob"].map(|name| somebody(name, Some(Role::Member), None, &[]));
        let ids = [bob.person.id, alice.person.id];
        let parents = [alice, bob];
        let born = date(2018, 5, 30);
        let told = |born, carers: &[Uuid], today| {
            filled_in(&somebody("Leo", Some(Role::Child), born, carers), &parents, today)
        };
        let before = told(Some(born), &ids, date(2026, 5, 29));
        assert!(before.contains("Leo is 7 years old. The account is managed by Alice and Bob."), "{before}");
        assert!(
            told(Some(born), &[], date(2026, 5, 30))
                .contains("Leo is 8 years old. The account is managed by their parents.")
        );
        assert!(told(None, &ids[..1], born).contains("child\nThe account is managed by Bob."));
        assert!(!told(None, &ids[..1], born).contains('{'));
    }
}
