//! What the AI minds when it talks to a child, whose account the parents look after.

use hub_protocol::Person;
use jiff::{Unit, ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::account::Account;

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
pub async fn instructions(account: &Account, id: Uuid, person: &str) -> anyhow::Result<Option<String>> {
    let Some(carers) = (account.hub.carers)(id).await? else { return Ok(None) };
    let people = account.home.home.people().await?;
    let born = account.home.home.birthdays().await?.get(&id).copied();
    Ok(Some(filled_in(person, born, &carers, &people, ZonedDateTime::now().date())))
}

fn filled_in(person: &str, born: Option<Date>, carers: &[Uuid], people: &[Person], today: Date) -> String {
    let names: Vec<_> = people.iter().filter(|one| carers.contains(&one.id)).map(|one| one.name.as_str()).collect();
    let parents = match names.split_last() {
        None => "their parents".to_owned(),
        Some((last, [])) => (*last).to_owned(),
        Some((last, others)) => format!("{} and {last}", others.join(", ")),
    };
    let years = born.and_then(|born| born.until((Unit::Year, today)).ok()).map(|since| since.get_years());
    let age = match years {
        Some(years @ 0..) => format!("{person} is {years} years old. "),
        _ => String::new(),
    };
    FOR_A_CHILD.replace("{age}", &age).replace("{parents}", &parents).replace("{person}", person)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn it_knows_how_old_a_child_is_and_whom_to_ask() {
        let [alice, bob, leo] = ["Alice", "Bob", "Leo"].map(|name| Person { id: Uuid::now_v7(), name: name.into() });
        let people = [alice.clone(), bob.clone(), leo];
        let born = date(2018, 5, 30);
        let told = |born, carers: &[Uuid], today| filled_in("Leo", born, carers, &people, today);
        let before = told(Some(born), &[bob.id, alice.id], date(2026, 5, 29));
        assert!(before.contains("Leo is 7 years old. The account is managed by Alice and Bob."), "{before}");
        assert!(
            told(Some(born), &[], date(2026, 5, 30))
                .contains("Leo is 8 years old. The account is managed by their parents.")
        );
        assert!(told(None, &[bob.id], born).contains("child\nThe account is managed by Bob."));
        assert!(!told(None, &[bob.id], born).contains('{'));
    }
}
