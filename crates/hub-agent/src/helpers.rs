//! Parts of the work that another AI does at the same time, in a conversation of its own.
//!
//! A helper thinks with the model and the effort of whoever it works for, unless that one decides otherwise. It starts out with
//! nothing but its task, or with everything that the other one knows. It reports back when it is done, and can get more to do
//! afterwards.

use std::sync::Arc;

use hub_ai::Price;
use hub_protocol::ai::{AiEffort, AiEvent, ConversationState, Helper};

use crate::{
    account::Account,
    books::{Body, Books, CallState, NewHelper, NewLetter, Talk},
    settings::effort_of,
    show,
    standins::Candidate,
    tools::{self, CALL, Failure, Work},
};

/// So many work at the same time for one person.
const MOST: i64 = 8;

/// What one is asked to do.
pub struct Order {
    pub title: String,
    pub task: String,
    /// Whether it begins with the conversation as it is now, instead of only the task.
    pub knows_all: bool,
    /// None if it works outside of the project of the conversation.
    pub project: Option<uuid::Uuid>,
    pub model: Option<String>,
    pub effort: Option<AiEffort>,
    /// The computer that it works on, if not on the one of the conversation.
    pub computer: Option<uuid::Uuid>,
}

/// Gives this to a new helper, or to the one that has this title already. Returns what the AI gets to read.
pub async fn give(work: &Work, order: Order) -> Result<String, Failure> {
    let (account, parent) = (&work.account, work.talk.shown.id);
    let title = order.title.trim();
    if title.is_empty() || order.task.trim().is_empty() {
        return Err(Failure("Give the helper a title and a task".into()));
    }
    let earlier = account.books.helper(parent, title, order.project).await?;
    let is_busy = |talk: &Talk| matches!(talk.shown.state, ConversationState::Working | ConversationState::Waiting);
    if !earlier.as_ref().is_some_and(is_busy) {
        let busy = busy(account).await?;
        if busy >= MOST {
            return Err(Failure(format!("{busy} helpers are working already. Wait until one of them is done")));
        }
    }
    let (helper, answer) = match earlier {
        Some(helper) => {
            // It gets to read what is known here by now.
            account.books.mark(helper.shown.id, &work.secrecy()).await?;
            account.books.knows_from(helper.shown.id, parent).await?;
            let when = match is_busy(&helper) {
                true => "is still working and reads this before its next step",
                false => "goes on with this and still knows what it did before",
            };
            let is_other = |wished: &String| helper.shown.model.as_ref().is_some_and(|model| !is_called(model, wished));
            let keeps = match &helper.shown.model {
                Some(model) if order.model.as_ref().is_some_and(is_other) => format!(" It keeps its model, {model}."),
                _ => String::new(),
            };
            let stays = match (&helper.shown.computer, order.computer) {
                (Some(place), Some(wished)) if place.device_id != wished => {
                    format!(" It stays on “{}”, and can use other computers itself.", place.name)
                }
                _ => String::new(),
            };
            let answer = format!("The helper “{title}” {when}.{keeps}{stays} Its answer will arrive here.");
            (helper, answer)
        }
        None => {
            let line = account.line(&work.talk.shown).await?;
            let mine = line.first().ok_or_else(|| Failure("There is no model to work with".into()))?;
            let chosen = account.wishes_in(&work.talk.shown).await?.effort;
            let (model, effort) = brain(mine, chosen, &account.models(), &order)?;
            let knows_until = if order.knows_all { last_known(work).await? } else { None };
            let (project, secrecy) = (order.project, &work.secrecy());
            let new = NewHelper { title, model: &model, effort, project, secrecy, knows_until };
            let helper = account.books.new_helper(parent, &new).await?;
            let with = match model == mine.choice.name {
                true => String::new(),
                false => format!(" with {model}"),
            };
            let on = match order.computer {
                Some(computer) => {
                    let place = account.give_folder(&helper, Some(computer)).await?;
                    account.work_there(helper.shown.id, Some(&place)).await?;
                    format!(" on “{}”", place.name)
                }
                None => String::new(),
            };
            (helper, format!("The helper “{title}” has started{with}{on}. Its answer will arrive here."))
        }
    };
    let id = helper.shown.id;
    if let Ok(call) = CALL.try_with(String::clone) {
        account.books.add_helper_call(id, &call).await?;
    }
    let letter = NewLetter::notice(work.origin, show::helps(&order.task), work.is_own());
    Books::post(&mut *account.books.pool.acquire().await?, id, &letter).await?;
    if let Some(helper) = account.books.talk(id).await? {
        account.emit(AiEvent::Conversation { conversation: helper.shown });
    }
    account.nudge(id);
    Ok(answer)
}

/// The last entry before the answer in which the AI asked for the helper. That one has calls without a result, and this is one
/// of them.
async fn last_known(work: &Work) -> sqlx::Result<Option<uuid::Uuid>> {
    let path = work.account.books.path(work.talk.head).await?;
    let asked = path.iter().rposition(|entry| matches!(entry.body, Body::Ai { .. }));
    Ok(path[..asked.unwrap_or(path.len())].last().map(|entry| entry.id))
}

async fn busy(account: &Account) -> sqlx::Result<i64> {
    let query = "select count(*) from conversations where kind = 'helper' and state in ('working', 'waiting')";
    sqlx::query_scalar(query).fetch_one(&account.books.pool).await
}

/// Models go by the name that people see, and the AI may only remember how the provider calls it.
fn is_called(name: &str, wished: &str) -> bool {
    name.eq_ignore_ascii_case(wished.trim())
}

/// With which model a new helper thinks, and how hard. `effort` is what somebody chose for the conversation or for
/// all of theirs.
fn brain(
    mine: &Candidate,
    effort: Option<AiEffort>,
    all: &[Candidate],
    order: &Order,
) -> Result<(String, AiEffort), Failure> {
    let wished = order.model.as_deref().filter(|name| !name.trim().is_empty());
    let chosen = match wished {
        None => mine,
        Some(wished) => {
            let is_it = |one: &&Candidate| is_called(&one.choice.name, wished) || is_called(&one.choice.model, wished);
            // Whoever chose a model at home wants what is said there to stay there.
            choices(mine, all).find(is_it).ok_or_else(|| {
                let names: Vec<_> = choices(mine, all).map(|one| one.choice.name.as_str()).collect();
                Failure(format!("A helper cannot use “{}”. There is {}", wished.trim(), names.join(", ")))
            })?
        }
    };
    let usual = match chosen.choice.name == mine.choice.name {
        true => effort_of(&mine.model),
        false => effort.unwrap_or_else(|| effort_of(&chosen.model)),
    };
    Ok((chosen.choice.name.clone(), order.effort.unwrap_or(usual)))
}

/// What the helpers of a conversation with this model can think with.
fn choices<'a>(mine: &'a Candidate, all: &'a [Candidate]) -> impl Iterator<Item = &'a Candidate> {
    all.iter().filter(|one| one.choice.at_home || !mine.choice.at_home)
}

/// What the AI has to know before it starts helpers.
const GUIDE: &str = "\
A helper starts with its task and nothing else, so write down the goal, what is known already, ids and places, and what its \
answer should contain. Only you read the answer. Check what matters in it yourself: open the file or the page instead of \
trusting what is said about it.
- With `knows_all` it begins with everything that you know here, and `task` only says what to do. It reads all of this \
conversation for that, so use it where much of it matters.
- Good parts don't wait for each other, and no two helpers change the same things.
- When a helper should do more or correct something, use its title again. It still knows everything, so that is faster and \
cheaper than a new one.
- Helpers know each other by their titles and can write to each other with tell. If one needs something from another, say \
in both tasks who tells whom what. Write to one yourself with tell when something has changed while it works.
- It has your model and thinks as hard as you do. That is right for nearly everything, so leave model and effort out. Choose \
another one when someone or a skill asks for it, or for a part that is long and simple and easy to check, such as \
finding something in hundreds of texts.";

/// The same with the models that there are, if there is a choice.
pub async fn guide(account: &Account, talk: &Talk) -> sqlx::Result<String> {
    let line = account.line(&talk.shown).await?;
    let all = account.models();
    Ok(match line.first().and_then(|mine| list(mine, &all)) {
        Some(models) => format!("{GUIDE}\n\nModels:\n{models}"),
        None => GUIDE.into(),
    })
}

fn list(mine: &Candidate, all: &[Candidate]) -> Option<String> {
    let line = |one: &Candidate| {
        let yours = if one.choice.name == mine.choice.name { ", the one that you are" } else { "" };
        let place = if one.choice.at_home { "runs at home" } else { one.choice.provider.as_str() };
        let known = one.model.price.or_else(|| Price::known(&one.model.name));
        let costs = match known.filter(|_| Price::of(&one.model).is_some()) {
            Some(price) => {
                format!("${} for a million tokens it reads and ${} for those it writes", price.input, price.output)
            }
            None if one.choice.at_home || one.choice.plan => "free".into(),
            None => "price not known".into(),
        };
        let effort = word(effort_of(&one.model));
        let room = one.model.context_window / 1000;
        format!("- {}{yours}: {place}, {costs}, room for {room}k tokens, usual effort {effort}", one.choice.name)
    };
    let lines: Vec<_> = choices(mine, all).map(line).collect();
    (lines.len() > 1).then(|| lines.join("\n"))
}

fn word(effort: AiEffort) -> &'static str {
    match effort {
        AiEffort::Low => "low",
        AiEffort::Medium => "medium",
        AiEffort::High => "high",
        AiEffort::Highest => "highest",
    }
}

/// All helpers of a conversation and how far they are, for people.
pub async fn all(account: &Arc<Account>, parent: uuid::Uuid) -> sqlx::Result<Vec<Helper>> {
    let mut work = account.books.work_of_helpers(parent).await?;
    let mut all = Vec::new();
    for talk in account.books.helpers(parent).await? {
        let id = talk.shown.id;
        let done = work.remove(&id).unwrap_or_default();
        let first = account.line(&talk.shown).await?.into_iter().next();
        let calls = match talk.shown.state {
            ConversationState::Working | ConversationState::Waiting => account.books.calls(id).await?,
            _ => Vec::new(),
        };
        let current = calls.iter().find(|call| matches!(call.state, CallState::Started | CallState::Waiting));
        all.push(Helper {
            effort: talk.shown.effort.or(first.as_ref().map(|one| effort_of(&one.model))).unwrap_or_default(),
            by: first.map(|one| one.choice),
            doing: current.map(|call| crate::hidden::text(&tools::title(&call.call.name, &call.call.input))),
            steps: done.steps.try_into().unwrap_or(0),
            milliseconds: done.milliseconds.try_into().unwrap_or(0),
            dollars: done.dollars,
            was_stopped: done.was_stopped,
            conversation: talk.shown,
        });
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use hub_ai::{Effort, Endpoint, Model, Protocol};
    use hub_protocol::ai::AiChoice;

    use super::*;
    use crate::standins::Payer;

    fn candidate(name: &str, at_home: bool, effort: Effort) -> Candidate {
        let endpoint = Endpoint {
            protocol: Protocol::Claude,
            base_url: at_home.then(|| "http://127.0.0.1:1234".into()),
            api_key: (!at_home).then(|| "key".into()),
            plan: false,
            passes_on: false,
        };
        let model = Model {
            endpoint,
            name: name.to_lowercase(),
            context_window: 200_000,
            max_output: 8000,
            effort,
            web_search: false,
            price: (!at_home).then_some(Price { input: 4., cached: 0.2, output: 20. }),
        };
        let choice = AiChoice {
            name: name.into(),
            model: name.to_lowercase().replace(' ', "-"),
            provider: "Somebody".into(),
            at_home,
            ..AiChoice::default()
        };
        Candidate { model, choice, payer: Payer::Home(None) }
    }

    fn order(model: Option<&str>, effort: Option<AiEffort>) -> Order {
        Order {
            title: "One".into(),
            task: "Count".into(),
            knows_all: false,
            project: None,
            model: model.map(Into::into),
            effort,
            computer: None,
        }
    }

    #[test]
    fn a_helper_thinks_like_whoever_started_it() {
        let [big, small, home] = [("Big One", false), ("Small One", false), ("Home One", true)]
            .map(|(name, at_home)| candidate(name, at_home, Effort::High));
        let all = [big.clone(), candidate("Small One", false, Effort::Low), home.clone()];
        let who = |mine: &Candidate, chosen, model, effort| {
            brain(mine, chosen, &all, &order(model, effort)).map_err(|Failure(why)| why)
        };
        let is = |name: &str, effort| Ok((name.to_owned(), effort));
        assert_eq!(who(&big, None, None, None), is("Big One", AiEffort::High));
        assert_eq!(who(&big, None, None, Some(AiEffort::Low)), is("Big One", AiEffort::Low));
        // Another one thinks as hard as somebody chose for the chat, or else as it usually does.
        assert_eq!(who(&big, None, Some("small one"), None), is("Small One", AiEffort::Low));
        assert_eq!(who(&big, Some(AiEffort::High), Some("small-one"), None), is("Small One", AiEffort::High));
        assert_eq!(who(&small, None, Some(" "), None), is("Small One", AiEffort::High));
        assert_eq!(
            who(&big, None, Some("None"), None).unwrap_err(),
            "A helper cannot use “None”. There is Big One, Small One, Home One"
        );
        // What stays at home stays there with helpers, too.
        assert_eq!(
            who(&home, None, Some("Big One"), None).unwrap_err(),
            "A helper cannot use “Big One”. There is Home One"
        );
    }

    #[test]
    fn the_ai_knows_what_it_can_choose_from() {
        let all = [candidate("Big One", false, Effort::High), candidate("Home One", true, Effort::Low)];
        assert_eq!(
            list(&all[0], &all).unwrap(),
            "- Big One, the one that you are: Somebody, $4 for a million tokens it reads and $20 for those it writes, room for \
             200k tokens, usual effort high\n- Home One: runs at home, free, room for 200k tokens, usual effort low"
        );
        assert!(list(&all[1], &all).is_none(), "there is nothing to choose from");
    }
}
