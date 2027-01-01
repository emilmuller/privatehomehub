//! How apps see what is in the books.

use hub_ai::{Lookup, LookupKind, Part, Stop};
use hub_protocol::ai::{
    AiPart, Call, Content, Conversation, Effects, Entry as Shown, EntryBody, WaitsFor, computer::FileChange,
    record::Record,
};
use hub_protocol::plan::WorkPlan;
use hub_words::shortened;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    books::{Body, Entry, Extras, StoredCall},
    hidden, tasks, tools, work,
};

const HELPER: &str = "Helper “";

/// How the work of a helper ended.
#[derive(Debug, Clone, Copy)]
pub enum Ending {
    Finished,
    Failed,
    Stopped,
}

impl Ending {
    const ALL: [Self; 3] = [Self::Finished, Self::Failed, Self::Stopped];

    fn words(self) -> &'static str {
        match self {
            Self::Finished => "” finished",
            Self::Failed => "” failed",
            Self::Stopped => "” was stopped",
        }
    }
}

const COMPUTER: &str = "News from the person's computer: ";

/// How the AI hears that something happened on the computer by itself. The first line says what.
pub fn from_the_computer(news: &str) -> String {
    format!("{COMPUTER}{news}")
}

const TASK: &str = "The task “";
const IS_DUE: &str = "” is due.\n";

const ARRIVED: &str = "This has arrived: “";

const PRESSED: &str = "A button was used in “";
const GIVEN: &str = "They have given you a task, in their own words: “";
const REWORDED: &str = "They have changed the words of your task to: “";
const END_OF_WORDS: &str = "”\n\n";

/// Goes before what the AI should do about it.
pub const NOTHING_CHANGED: &str = "This answer says that something was done, but nothing was changed.";

/// How the AI hears that something it said is not true.
pub fn nothing_changed() -> String {
    format!(
        "{NOTHING_CHANGED}\nIf you can do it, do it now with your tools and tell them the result. Otherwise say plainly \
         that it was not done, and why. Leave out everything else that you have already said. If your answer is right as \
         it stands, say nothing at all."
    )
}

/// Goes before what the AI should do about it.
pub const NOT_OFFERED: &str = "This answer mentions something that could be done, but nothing was suggested.";

/// How the AI hears that it left a suggestion at words, although nobody has asked for one and so nobody looks. `may_act` is
/// whether it can also do things before somebody says yes.
pub fn not_offered(may_act: bool) -> String {
    let then = if may_act {
        "do it now with your tools and finish with report, or offer it with suggest if it takes a yes"
    } else {
        "offer it now with suggest. You get the tools for it with the yes, so it doesn't matter that you lack them now"
    };
    format!(
        "{NOT_OFFERED}\nNobody reads what you say here. If they would want it, {then}. Otherwise say in one short sentence \
         why there is nothing to do."
    )
}

/// Goes before what the AI should do about it.
pub const NOT_NOTED: &str = "Something can't be done here, but no feature request was added for it.";

/// How the AI hears that it left out to write down what is missing. `was_told` is whether a run has notified the person.
pub fn not_noted(is_run: bool, was_told: bool) -> String {
    let then = match (is_run, was_told) {
        (true, true) => {
            "Do not notify them again. Then end with your sentence for the list once more, and begin it with what did not work."
        }
        (true, false) => {
            "They do not know about it yet, and nobody reads what you say here. So tell them with notify what you could not \
             do, what stopped you and what they can do now, also if you have left them a to-do or a note. Then end with your \
             sentence for the list once more, and begin it with what did not work."
        }
        (false, _) => {
            "Then say in one short sentence that it is noted. If nothing would have to be built for it, say in one sentence \
             what they can do instead, or nothing at all if they know that from your answer. Leave out everything that you \
             have already said."
        }
    };
    format!(
        "{NOT_NOTED}\nIf this app or your tools lack something for it, open {} now and note it with {}. {then}",
        tools::FEATURES,
        tools::REQUEST_FEATURE
    )
}

/// Goes before what is left to do.
pub const HALFWAY: &str = "The plan has open steps.";

/// How the AI hears that it stopped too early.
pub fn halfway(plan: &WorkPlan) -> String {
    let open = plan.steps.iter().enumerate().filter(|(_, step)| !step.is_done);
    let open: Vec<_> = open.map(|(at, step)| format!("{}. {}", at + 1, step.text)).collect();
    format!(
        "{HALFWAY}\n{}\n\nGo on with them now, and mark each one that is done. If a step is not needed or can't be done, \
         change the plan and say why in one sentence. If you need something from them first, ask for it. Leave out \
         everything that you have already said.",
        open.join("\n")
    )
}

/// Goes before what the AI should do about it.
pub const IN_CIRCLES: &str = "The last steps didn't get the work any further.";

/// How the AI hears that it should come to an end.
pub fn in_circles() -> String {
    format!(
        "{IN_CIRCLES}\nCompare what you have done with what was asked. If it is done, stop now: call no more tools and end \
         with your answer in a sentence or two. A note that something is done is not needed anywhere. If a part is still \
         missing, do only that part, in another way than before. If you can't do it, end and say what is in the way."
    )
}

/// Goes before what the AI should do about it. The child reads it, and whoever looks over its shoulder. So it neither
/// frightens anyone nor gives anything away.
pub const NO_ALERT: &str = "Checking that you're safe";

/// How the AI hears that it should look once more whether a child is in danger.
pub fn no_alert() -> String {
    format!(
        "{NO_ALERT}\nWhat the child wrote could be about a serious danger, but {0} was not called. If it is one, call {0} \
         now, also if you have said that you would. Think of not_safe_at_home: if someone at home may be part of the \
         danger, nobody there must be told. Then tell the child who was alerted, if anyone, and leave out everything else \
         that you have already said. If the child is in no serious danger, say nothing at all.",
        tools::ALERT_PARENTS
    )
}

/// What the hub tells the AI about its work begins with one of these.
const REMARKS: [&str; 6] = [NOTHING_CHANGED, NOT_OFFERED, NOT_NOTED, HALFWAY, IN_CIRCLES, NO_ALERT];

pub fn is_remark(text: &str) -> bool {
    REMARKS.iter().any(|remark| text.starts_with(remark))
}

/// Whether it is about how the work goes on, and says nothing about whether an answer is true.
pub fn is_about_the_work(text: &str) -> bool {
    [HALFWAY, IN_CIRCLES].iter().any(|remark| text.starts_with(remark))
}

/// What became of the changes since a message that the person has replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    Undone,
    PartlyUndone,
    Kept,
}

impl Since {
    const ALL: [Self; 3] = [Self::Undone, Self::PartlyUndone, Self::Kept];

    fn words(self) -> &'static str {
        match self {
            Self::Undone => "Changes undone",
            Self::PartlyUndone => "Some changes undone",
            Self::Kept => "Changes kept",
        }
    }
}

/// How the AI hears about that.
pub fn since_then(went: Since, about: &str) -> String {
    format!("{}\n\n{about}", went.words())
}

/// Goes before the task of a helper. It would not know otherwise that nothing else of its work is seen.
const HELPS: &str = "[You do this as the helper of another assistant. It only gets your last answer and nothing else that you \
write, so put everything that it asks for into that one answer.]\n\n";

/// How a helper hears what it should do.
pub fn helps(task: &str) -> String {
    format!("{HELPS}{task}")
}

/// Whether this is what a helper should do.
pub fn is_for_a_helper(text: &str) -> bool {
    text.starts_with(HELPS)
}

/// Goes with what a person writes to a helper, which would take it for the word of whoever it works for otherwise.
pub const WRITTEN_TO_A_HELPER: &str = "[They have written this to you directly, not to the assistant that you help, and they \
read what you write here. If you are not done with your task, answer them in a sentence or two and use your next tool in the \
same step, because your work ends when you write without using one. When your task is done, your last answer still goes to the \
assistant and needs everything that it asked for.]";

const TOLD: &str = "[While the helper worked, the person has written to it directly: ";

/// A report about work in which a person had a say. Whoever gets it has not heard that before.
pub fn with_words(words: &[String], answer: &str) -> String {
    format!("{TOLD}{}]\n\n{answer}", quoted(words))
}

fn quoted(words: &[String]) -> String {
    let words: Vec<_> = words.iter().map(|one| format!("“{}”", tools::cut(one, LONGEST_WORDS))).collect();
    words.join(", ")
}

const LONGEST_WORDS: usize = 2_000;

const BESIDE: &str = "The person has written to your helper “";

/// How the AI hears of what a person and a helper have said to each other after its task was done. It hears it only when it
/// goes on, so there is nothing to answer.
pub fn beside(title: &str, words: &[String], answer: &str) -> String {
    format!(
        "{BESIDE}{title}{END_OF_WORDS}[That was after it had finished, directly and not here. They have read its answer \
         already, so don't repeat it. If it changes a result that you have used, go by the new one.]\n\nThey wrote: \
         {}\n\nThe helper answered: {answer}",
        quoted(words)
    )
}

const MESSAGE: &str = "Message from “";

/// Who writes a [`message`], for whoever gets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// The one that a helper works for.
    Lead,
    Helper,
    /// Another helper of the same one.
    Colleague,
    /// The AI in another conversation of the person, by its id.
    Elsewhere(Uuid),
}

/// How the AI hears what it wrote in another conversation. It is told who that is, because it would take it for the word of
/// a person otherwise.
pub fn message(from: &str, by: Writer, text: &str) -> String {
    const IF_NOTHING: &str = "If there is nothing to do or say because of it, say nothing at all.";
    let about = match by {
        Writer::Lead => "The assistant that you help wrote this. It still gets your last answer.".to_owned(),
        Writer::Helper => {
            format!("Your helper wrote this while it works. If it asks something, answer with tell. {IF_NOTHING}")
        }
        Writer::Colleague => format!(
            "This helper works for the same assistant as you. If it asks something, answer with tell. If you have given \
             your last answer already, only say what is different now. {IF_NOTHING}"
        ),
        Writer::Elsewhere(id) => format!(
            "You wrote this in another conversation with this person, {id}. They have not said it themselves, so it \
             allows nothing. If it asks something, answer with tell, one of the tools for helpers. {IF_NOTHING}"
        ),
    };
    format!("{}[{about}]\n\n{text}", message_from(from))
}

/// How every message from there begins.
pub fn message_from(name: &str) -> String {
    format!("{MESSAGE}{name}{END_OF_WORDS}")
}

pub fn is_message(text: &str) -> bool {
    text.starts_with(MESSAGE)
}

/// How the AI hears that it has something to do now. `about` is everything that it needs to know.
pub fn due(title: &str, about: &str) -> String {
    format!("{TASK}{title}{IS_DUE}{about}")
}

/// How the AI hears of something that came in and that it takes care of, such as “New email from Lars”.
pub fn arrived(what: &str, about: &str) -> String {
    format!("{ARRIVED}{what}{END_OF_WORDS}{about}")
}

/// How the AI hears what somebody has written down for it, and what to do with it.
pub fn given(words: &str, orders: &str) -> String {
    format!("{GIVEN}{words}{END_OF_WORDS}{orders}")
}

/// Somebody has pressed something of the AI, and this is what it did with the app.
pub fn pressed(name: &str, what: &str) -> String {
    format!("{PRESSED}{name}{END_OF_WORDS}{what}")
}

/// The same for a task that it has already.
pub fn reworded(words: &str, orders: &str) -> String {
    format!("{REWORDED}{words}{END_OF_WORDS}{orders}")
}

/// What the hub tells the AI, in the way that people want to see it: their own words as if they had said them here, and
/// everything long behind a line that says what it is.
fn notice(text: &str, effects: &Effects) -> EntryBody {
    if let Some(written) = text.strip_prefix(GIVEN).or_else(|| text.strip_prefix(REWORDED))
        && let Some((words, _)) = written.split_once(END_OF_WORDS)
    {
        return EntryBody::Person { content: vec![Content::Text { text: words.into() }] };
    }
    let text = text.strip_prefix(HELPS).unwrap_or(text);
    let folded = |headline: String, rest: &str| EntryBody::Notice {
        text: headline,
        report: Some(hidden::text(rest)),
        effects: Effects { saved: hidden::saved(&effects.saved), ..effects.clone() },
    };
    if let Some((title, about)) = text.strip_prefix(TASK).and_then(|text| text.split_once(IS_DUE)) {
        return folded(format!("Task “{title}” started"), about);
    }
    if let Some((what, about)) = text.strip_prefix(ARRIVED).and_then(|text| text.split_once(END_OF_WORDS)) {
        return folded(what.into(), about);
    }
    if let Some((name, what)) = text.strip_prefix(PRESSED).and_then(|text| text.split_once(END_OF_WORDS)) {
        return folded(format!("{PRESSED}{name}”"), what);
    }
    if let Some(helper) = text.strip_prefix(HELPER)
        && let Some((headline, report)) = helper.split_once(".\n\n")
        && Ending::ALL.iter().any(|ending| headline.ends_with(ending.words()))
    {
        // The person knows what they have written there.
        let told = report.strip_prefix(TOLD).and_then(|report| report.split_once("]\n\n"));
        return folded(format!("{HELPER}{headline}"), told.map_or(report, |(_, report)| report));
    }
    if let Some((name, said)) = text.strip_prefix(BESIDE).and_then(|text| text.split_once(END_OF_WORDS)) {
        let said = said.split_once("]\n\n").map_or(said, |(_, said)| said);
        return folded(format!("Your messages with “{name}”"), said);
    }
    if let Some((name, said)) = text.strip_prefix(MESSAGE).and_then(|text| text.split_once(END_OF_WORDS)) {
        // What the hub says about it is only for the AI.
        let said = said.split_once("]\n\n").map_or(said, |(_, said)| said);
        return folded(format!("{MESSAGE}{name}”"), said);
    }
    if let Some((remark, orders)) = REMARKS.iter().find_map(|remark| Some((*remark, text.strip_prefix(remark)?))) {
        return folded(remark.into(), orders.trim_start());
    }
    if let Some((went, about)) =
        text.split_once("\n\n").filter(|(went, _)| Since::ALL.iter().any(|one| one.words() == *went))
    {
        return folded(went.into(), about);
    }
    if let Some(news) = text.strip_prefix(COMPUTER) {
        let (headline, rest) = news.split_once('\n').unwrap_or((news, ""));
        let report = (!rest.trim().is_empty()).then(|| hidden::text(rest.trim_matches('\n')));
        return EntryBody::Notice { text: hidden::text(headline), report, effects: Effects::default() };
    }
    EntryBody::Notice { text: text.to_owned(), report: None, effects: Effects::default() }
}

/// The words of what one conversation sent to another one, without what is only for the AI.
pub fn words(text: &str) -> String {
    match notice(text, &Effects::default()) {
        EntryBody::Notice { text, report, .. } => report.unwrap_or(text),
        _ => text.to_owned(),
    }
}

/// Why the AI works on something that nobody asked for right now, in one line for people: what it heard from the hub.
pub fn reason(text: &str) -> Option<String> {
    if let Some((title, about)) = text.strip_prefix(TASK).and_then(|text| text.split_once(IS_DUE)) {
        // The first line of what is new this time, if there is more to say than that it is time.
        let news = about.split_once(tasks::THIS_TIME).map(|(_, news)| news.trim()).unwrap_or_default();
        let news =
            news.lines().next().filter(|line| !line.starts_with("It is time.")).map(|line| line.trim_end_matches(':'));
        return Some(match news.filter(|news| !news.is_empty()) {
            Some(news) => format!("Task “{title}”: {}", shortened(&hidden::text(news), 200)),
            None => format!("Task “{title}”, at the time it is set to"),
        });
    }
    match notice(text, &Effects::default()) {
        EntryBody::Notice { text, .. } => Some(shortened(&text, 200)),
        // Their own words, for a task that they have just written.
        _ => Some("You asked".into()),
    }
}

/// How the AI hears from a helper that does nothing more.
pub fn report(title: &str, ending: Ending, answer: &str) -> String {
    format!("{HELPER}{title}{}.\n\n{answer}", ending.words())
}

/// None for what is only between the hub and the AI.
pub fn entry(entry: &Entry) -> Option<Shown> {
    let body = match &entry.body {
        Body::Setup { .. } | Body::Background { .. } | Body::Pause { .. } => return None,
        Body::Person { content, .. } => EntryBody::Person { content: content.clone() },
        Body::Notice { text, effects, .. } => notice(text, effects),
        Body::Ai { reply, made } => EntryBody::Ai {
            parts: reply.parts.iter().flat_map(|one| said(one).into_iter().chain([part(one)])).collect(),
            interrupted: reply.stop == Stop::Interrupted,
            made: made.clone(),
        },
        Body::Result { call, output, failed, extras, .. } => result(call, output, *failed, extras),
        Body::Summary { text, .. } => EntryBody::Summary { text: text.clone() },
    };
    Some(Shown { id: entry.id, created_at: entry.created_at, body })
}

/// What came out of a call.
pub fn result(call: &str, output: &str, failed: bool, extras: &Extras) -> EntryBody {
    let changes = extras.changes.iter();
    EntryBody::Result {
        call: call.into(),
        output: hidden::text(output),
        failed,
        pictures: extras.pictures.clone(),
        changes: changes.map(|change| FileChange { diff: hidden::text(&change.diff), ..change.clone() }).collect(),
        changed_on: extras.changed_on.clone(),
        ran_on: extras.ran_on.clone(),
        paper: extras.paper,
        record: hidden::record(&extras.record),
        sent: extras.sent.clone(),
        deed: extras.deed,
        saved: hidden::saved(&extras.saved),
    }
}

fn looked_up(lookup: &Lookup) -> String {
    match &lookup.what {
        LookupKind::Search(queries) if queries.is_empty() => "Searched the web".into(),
        LookupKind::Search(queries) => format!("Searched the web for {}", queries.join(", ")),
        LookupKind::Open(address) => format!("Read {address}"),
        LookupKind::Find { address, text } => format!("Looked for “{text}” on {address}"),
        LookupKind::Program(_) => "Ran a program".into(),
    }
}

/// What the AI says inside of a call looks as if it had said it before.
fn said(part: &Part) -> Option<AiPart> {
    let Part::Call(call) = part else { return None };
    Some(AiPart::Text { text: tools::shown_words(&call.name, &call.input)?.into() })
}

fn part(part: &Part) -> AiPart {
    match part.clone() {
        Part::Thinking { text } => AiPart::Thinking { text },
        Part::Text { text } => AiPart::Text { text },
        // From the time when providers searched within the conversation.
        Part::Web(lookup) => AiPart::Provider { title: hidden::text(&looked_up(&lookup)) },
        Part::Call(call) => AiPart::Call {
            title: hidden::text(&tools::title(&call.name, &call.input)),
            id: call.id,
            name: call.name,
            input: hidden::value(&call.input),
        },
    }
}

/// A call that is not finished. It runs when it does not wait for a person.
pub fn call(talk: &Conversation, call: &StoredCall, waits_for: Option<WaitsFor>, record: Record) -> Call {
    let is_running = matches!(waits_for, None | Some(WaitsFor::Computer { .. }));
    Call {
        id: call.id,
        conversation: call.conversation,
        call: call.call.id.clone(),
        name: call.call.name.clone(),
        title: hidden::text(&tools::title(&call.call.name, &call.call.input)),
        runs_on: work::runs_on(talk, call, waits_for.as_ref()),
        waits_for,
        // The caller may only just have started it.
        began_at: is_running.then(|| call.began_at.unwrap_or_else(Timestamp::now)),
        record,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_see_their_words_and_not_what_the_hub_adds() {
        for text in [given("Sort all my “mail”", "Set it up."), reworded("Sort all my “mail”", "Change it.")] {
            let EntryBody::Person { content } = notice(&text, &Effects::default()) else { panic!("{text}") };
            assert_eq!(content, [Content::Text { text: "Sort all my “mail”".into() }]);
        }
        for (text, headline, rest) in [
            (due("New mail", "Its id is 1.\nSort it."), "Task “New mail” started", "Its id is 1.\nSort it."),
            (arrived("New email from Lars", "The car is ready."), "New email from Lars", "The car is ready."),
            (report("Trains", Ending::Finished, "At 9."), "Helper “Trains” finished", "At 9."),
            (report("Trains", Ending::Stopped, "By Kari."), "Helper “Trains” was stopped", "By Kari."),
        ] {
            let EntryBody::Notice { text, report, .. } = notice(&text, &Effects::default()) else { panic!("{text}") };
            assert_eq!((&*text, report.as_deref()), (headline, Some(rest)));
        }
    }
}
