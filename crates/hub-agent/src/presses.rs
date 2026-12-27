//! What programs do with the app for whoever presses, see [`hub_screens::Uses`].
//!
//! Everything that the assistant can do for somebody is there for what it builds as well: its tools, those of the services
//! that they have connected, and what people do in the app themselves, see [`deeds`]. So nothing has to be added here when the
//! hub learns something new. No model is asked, and it happens at once.
//!
//! The assistant's own rules decide whether somebody has to say yes first, and here nobody guesses what they want: they are
//! right there and can say it. What the hub asks is in its own words and says exactly what would happen, because a button can
//! say anything. A page or an element that others have can be the work of somebody else, so nothing changes with it before
//! whoever presses has said yes, and it never gets to see what is private to them.

use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use hub_home::Entry;
use hub_protocol::{
    Audience,
    children::ChildArea,
    screens::{Agreed, Question},
};
use hub_screens::{AskedOfApp, Found, Use, Uses};
use hub_words::capital;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::{Books, NewLetter, Origin, Talk},
    deeds::{self, Deed, Effect},
    secrecy::Secrecy,
    show,
    tools::{self, Done, Failure, Press, Request, Spot, Work},
};

const BEGINS: &str = "press:";

/// Somebody waits for it.
const LONGEST: Duration = Duration::from_secs(60);
/// So much of what came of it is for the assistant to read when the conversation goes on.
const LONGEST_NOTE: usize = 2_000;

/// These only make sense for the assistant itself: they need a model that goes on with what they say, a computer or a
/// browser that it works with, or make programs. A press can ask it to use them.
const ONLY_THE_ASSISTANT: &[&str] = &[
    "open_tools",
    "plan",
    "describe_data",
    "query",
    "change_data",
    "show",
    "preview_design",
    "save_element",
    "open_screen",
    "save_screen",
    "remove_screen",
    "ask_person",
    "ask_who_sees",
    "answer_for",
    "suggest",
    "report",
    "hand_over",
    "delegate",
    "tell",
    "ask_home",
    "leave_out",
    "remember",
    "read_letter",
    "run_script",
    "run_command",
    "run_python",
    "use_computer",
    "bring_files",
    "save_to_hub",
    "copy_files",
    "visit_site",
    "browser_open",
    "browser_use",
    "browser_look",
    "browser_confirm",
    "browser_take_over",
    "browser_sites",
    "save_plugin",
    "look_at_plugins",
];

/// Where the program is that somebody uses.
pub struct Place {
    /// Stands for the page in this version, or for the call that made a piece of an answer. What they allow for good is only
    /// for this.
    pub on: String,
    /// What it is called.
    pub name: String,
    pub whose: Whose,
    /// They try it out before it is there.
    pub is_preview: bool,
    pub agreed: Option<Agreed>,
}

/// Who has the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// Only whoever uses it, so their own assistant made it.
    Theirs,
    /// Others too, such as everyone at home.
    Shared,
    /// It is in a chat with others, who can live anywhere.
    InAChat,
    /// Nobody uses it now, the hub only reads what it says.
    Nobodys,
}

pub struct Presses<'a> {
    account: Arc<Account>,
    /// The conversation that the program is in, if it is in one.
    talk: Option<Talk>,
    place: Place,
    /// The assistant tries the program out, so what it gets to see leaves its mark on the conversation.
    trial: Option<&'a Work>,
}

/// One of the things that a program can ask for.
struct Thing {
    tool: tools::Found,
    input: Value,
    /// Set for what people do in the app themselves.
    deed: Option<(&'static Deed, Map<String, Value>)>,
}

impl Thing {
    fn changes(&self) -> bool {
        // What only gets something can still tell somebody outside what it is looking for. Then it needs a yes, not a press.
        self.deed.as_ref().map_or_else(|| self.tool.changes(), |(deed, _)| !deed.only_gets())
    }

    /// Whether it tells nobody anything, whoever gets it: ids of what they can see, and switches.
    fn says_nothing(&self) -> bool {
        // Nobody knows what a service on the internet makes of it.
        self.tool.served().is_none()
            && match &self.deed {
                Some((_, input)) => input.values().all(tools::says_nothing),
                None => tools::says_nothing(&self.input),
            }
    }

    /// Where whoever manages a child decides about this, and how the hub knows it.
    fn care(&self) -> Option<(ChildArea, String)> {
        let what = json!([self.tool.name(), self.input]).to_string();
        Some((self.tool.care_area()?, format!("press/{}", blake3::hash(what.as_bytes()).to_hex())))
    }

    /// Whether nobody can take it back.
    fn is_final(&self) -> bool {
        self.deed.as_ref().is_some_and(|(deed, _)| deed.effect == Effect::Final)
            || tools::tells_people(self.tool.name())
    }
}

fn only_by_asking(name: &str) -> String {
    format!("“{name}” is only for you yourself. Let the press ask(…) you to do it")
}

/// What it is called in the settings and in questions, whatever the program calls it.
fn called(name: &str) -> String {
    match name.split_once('.') {
        Some((part, does)) => format!("{}: {}", in_words(part), in_words(does).to_lowercase()),
        None => tools::connector_title(name).unwrap_or_else(|| in_words(name)),
    }
}

fn in_words(name: &str) -> String {
    capital(&name.replace('_', " "))
}

/// What the settings say about a permission that somebody gave on such a question.
pub fn about_permission(key: &str) -> Option<&str> {
    key.strip_prefix(BEGINS)?.splitn(3, ':').nth(2)
}

impl<'a> Presses<'a> {
    /// `talk` is the conversation that the program is in, if it is in one.
    pub fn new(account: Arc<Account>, talk: Option<Talk>, place: Place) -> Self {
        Self { account, talk, place, trial: None }
    }

    /// For the assistant, which tries out a program before anybody has it.
    fn trial(work: &'a Work, name: &str, whose: Whose) -> Self {
        let place = Place { on: String::new(), name: name.into(), whose, is_preview: true, agreed: None };
        Self { account: work.account.clone(), talk: Some(work.talk.clone()), place, trial: Some(work) }
    }

    /// The same for what is only in this conversation.
    pub fn here(work: &'a Work, name: &str) -> Self {
        let whose = if work.account.chat().is_some() { Whose::InAChat } else { Whose::Theirs };
        Self::trial(work, name, whose)
    }

    /// The same for what the people of this audience would have.
    pub fn trial_for(work: &'a Work, name: &str, audience: Audience) -> Self {
        let whose = if audience == Audience::Private { Whose::Theirs } else { Whose::Shared };
        Self::trial(work, name, whose)
    }

    /// Whether only this person and their assistant had a hand in it.
    fn is_theirs(&self, by: Audience) -> bool {
        self.place.whose == Whose::Theirs && by == Audience::Private
    }

    /// Whether it is known who would press. In a chat that is only so when they do, with what they have then.
    fn is_for_somebody(&self) -> bool {
        matches!(self.account.works_for, WorksFor::Person { .. })
    }

    fn work(&self, thing: &Thing) -> Work {
        let secrecy = match (&self.trial, &self.talk) {
            // Ids and switches tell nobody anything, whatever the page has read.
            _ if thing.says_nothing() => Secrecy::Open,
            (Some(work), _) => work.secrecy(),
            (None, Some(talk)) => talk.secrecy.clone(),
            (None, None) => Secrecy::Own,
        };
        let talk = match &self.talk {
            Some(talk) => Talk { secrecy, ..talk.clone() },
            None => Talk::elsewhere(secrecy),
        };
        let mut work = Work::new(self.account.clone(), talk, Origin::Person);
        work.press = Some(if thing.says_nothing() { Press::Plain } else { Press::Tells });
        work
    }

    fn find(&self, what: &Use) -> Result<Thing, String> {
        let name = what.name.trim();
        let gone = || format!("“{}” isn't available here", called(name));
        let deed = deeds::find(name);
        let thing = match deed {
            Some(deed) if deed.is_lasting() => return Err(only_by_asking(name)),
            Some(deed) => {
                let title = what.title.clone().unwrap_or_else(|| called(name));
                let input = json!({ "what": title, "action": deed.name, "input": what.input });
                let tool = tools::find(&self.account, deed.part().tool).ok_or_else(gone)?;
                Thing { tool, input, deed: Some((deed, what.input.clone())) }
            }
            None if ONLY_THE_ASSISTANT.contains(&name) => {
                return Err(only_by_asking(name));
            }
            None => {
                let tool = tools::find(&self.account, name).ok_or_else(|| match self.trial {
                    Some(_) => format!(
                        "There is no “{name}”. use(…) takes the name of one of your tools, or of an action in the list of \
                         one, such as “to_dos.add”"
                    ),
                    None => gone(),
                })?;
                Thing { tool, input: Value::Object(what.input.clone()), deed: None }
            }
        };
        let talk = Talk::elsewhere(Secrecy::Open);
        let talk = self.talk.as_ref().unwrap_or(&talk);
        let is_there = !thing.tool.is_on_the_computer()
            && (!self.is_for_somebody() || tools::is_offered(&*thing.tool, &self.account, talk));
        if is_there { Ok(thing) } else { Err(gone()) }
    }

    /// What somebody has to say yes to first, and whether they can say so for good.
    async fn request(&self, asked: &AskedOfApp) -> Result<Option<(Request, bool)>, String> {
        let thing = self.find(&asked.what)?;
        let work = self.work(&thing);
        let is_theirs = self.is_theirs(asked.by);
        let request = tools::missing_permission(&*thing.tool, &work, &thing.input).await.map_err(words)?;
        let request = match request {
            Some(request) if request.for_carers.is_some() => {
                self.ask_carers(&thing, &request).await?;
                None
            }
            request => request,
        };
        // Unlike a conversation, a program stays what it is, so they know what they allow for good.
        let can_always =
            !thing.is_final() && (thing.deed.is_some() || request.as_ref().is_none_or(|request| request.can_always));
        if can_always && !self.place.on.is_empty() && self.is_allowed(&asked.what).await? {
            return Ok(None);
        }
        if is_theirs || !thing.changes() {
            return Ok(request.map(|request| (request, can_always)));
        }
        let details = match (request, &thing.deed) {
            (Some(request), _) => request.details,
            (None, Some((deed, input))) => tools::described_deed(&work, deed, input).await.map_err(words)?.details,
            (None, None) => tools::in_words(&work, &thing.input).await.map_err(words)?,
        };
        // Whoever made the page also wrote what the button says.
        let question = format!("Let “{}” do this?", self.place.name);
        let details = format!("{}\n{details}", called(&asked.what.name)).trim_end().to_owned();
        Ok(Some((Request { question, details, ..Request::default() }, can_always)))
    }

    /// Whoever manages a child decides about some things instead of it. An answer can take a while, so the child presses
    /// again once they have allowed it.
    async fn ask_carers(&self, thing: &Thing, request: &Request) -> Result<(), String> {
        let Some((area, key)) = thing.care() else { return Ok(()) };
        let who = self.account.who_allows(area, &key, request).await.map_err(words)?;
        match who.is_empty() {
            true => Ok(()),
            false => Err(format!(
                "You need permission for this. {} {} been asked. Try again when it's allowed.",
                hub_words::listed(&who),
                if who.len() == 1 { "has" } else { "have" }
            )),
        }
    }

    /// The key of the permission for this program to do such a thing without asking.
    fn key(&self, what: &Use) -> String {
        let words = format!("Let “{}” use “{}” without asking", self.place.name, called(&what.name));
        format!("{BEGINS}{}:{}:{words}", self.place.on.replace(':', "-"), what.name.replace(':', "-"))
    }

    async fn is_allowed(&self, what: &Use) -> Result<bool, String> {
        self.account.books.is_allowed(Uuid::nil(), &self.key(what), true).await.map_err(|error| error.to_string())
    }

    async fn looked_up(&self, asked: &AskedOfApp) -> Result<Found, String> {
        let thing = match self.find(&asked.what) {
            Ok(thing) => thing,
            // Only the people who have connected a service know what it can do.
            Err(_) if !self.is_for_somebody() && tools::connector_title(asked.what.name.trim()).is_some() => {
                return Ok(Found::Changes);
            }
            Err(problem) => return Ok(Found::Nothing(problem)),
        };
        if thing.changes() {
            return Ok(Found::Changes);
        }
        match self.place.whose {
            Whose::Theirs | Whose::Shared => {}
            Whose::InAChat => return Err("Nothing can be looked up here, because others are in this chat too".into()),
            Whose::Nobodys => return Err("Only whoever opens it can see what is here".into()),
        }
        let work = self.work(&thing);
        if tools::missing_permission(&*thing.tool, &work, &thing.input).await.map_err(words)?.is_some() {
            let name = called(&asked.what.name);
            return Err(format!(
                "“{name}” sends something to a service on the internet, so ask the assistant to do it"
            ));
        }
        let look = async {
            Ok::<_, Failure>(match thing.deed {
                Some((deed, input)) => tools::answer_of_deed(&work, deed, input).await?,
                None => {
                    let output = thing.tool.run(&work, &thing.input).await?;
                    if output.waits.is_some() {
                        return Err(Failure(format!("“{}” needs an answer from you first", called(&asked.what.name))));
                    }
                    let text = output.text;
                    (serde_json::from_str(&text).unwrap_or(Value::String(text)), output.secrecy)
                }
            })
        };
        let looked = tokio::time::timeout(LONGEST, tools::CALL.scope(String::new(), look)).await;
        let (answer, secrecy) = looked.map_err(|_| too_slow(&asked.what))?.map_err(words)?;
        // What is only for one person, such as an answer in their own conversation, can be in a page for more.
        let by = if self.place.whose == Whose::Shared { Audience::Home } else { asked.by };
        if !Spot::from(by).may_know(&self.account, &secrecy) {
            return Err("This can't show what is private to you, because others have it too".into());
        }
        if let Some(work) = self.trial {
            work.mark(secrecy).await.map_err(|error| error.to_string())?;
        }
        Ok(Found::Answer(answer))
    }

    async fn ask(&self, all: &[AskedOfApp]) -> Result<Option<Question>, String> {
        let mut requests = Vec::new();
        for asked in all {
            if let Some((request, can_always)) = self.request(asked).await? {
                requests.push((asked, request, can_always));
            }
        }
        let can_always = requests.iter().all(|(.., can_always)| *can_always);
        if requests.is_empty() {
            return Ok(None);
        }
        let (title, what) =
            together(requests.iter().map(|(_, request, _)| (request.question.as_str(), request.details.as_str())));
        let mut mark = blake3::Hasher::new();
        mark.update(json!([title, what]).to_string().as_bytes());
        for (asked, ..) in &requests {
            mark.update(json!([asked.by, asked.what.name, asked.what.input]).to_string().as_bytes());
        }
        let mark = mark.finalize().to_hex().to_string();
        match &self.place.agreed {
            Some(agreed) if agreed.mark == mark => {
                if agreed.always && can_always {
                    for (asked, ..) in &requests {
                        self.account.allow(&self.key(&asked.what), None).await.map_err(|error| error.to_string())?;
                    }
                }
                Ok(None)
            }
            _ => Ok(Some(Question { mark, title, what, yes: "Allow".into(), can_always })),
        }
    }

    async fn does(&self, asked: &AskedOfApp) -> Result<(), String> {
        if self.place.is_preview {
            return Err("This is a preview, so nothing was sent or changed".into());
        }
        let thing = self.find(&asked.what)?;
        let work = self.work(&thing);
        let waits_for = thing.tool.waits_for(&work, &thing.input).await.map_err(words)?;
        let needs_more =
            || format!("“{}” needs more than this, so ask the assistant to do it", called(&asked.what.name));
        if waits_for.is_some() {
            return Err(needs_more());
        }
        if self.talk.is_none() {
            let sent = thing.tool.sent(&work, &thing.input).await.unwrap_or_default();
            let title = format!("Used “{}” on “{}”", called(&asked.what.name), self.place.name);
            let entry = Entry::hub(format!("press:{}", work.doer.deed), title).because("You pressed it there");
            self.account.note(Entry { deeds: vec![work.doer.deed], sent, ..entry }).await;
        }
        let run = async {
            match &self.talk {
                Some(_) => match tools::run(&*thing.tool, &work, &thing.input).await? {
                    Done::Said(text) => Ok(Some(text)),
                    Done::Waits(_) => Ok(None),
                },
                None => {
                    let output = work.doer.does(thing.tool.run(&work, &thing.input)).await;
                    self.account.show_changes();
                    output.map(|output| output.waits.is_none().then_some(output.text))
                }
            }
        };
        let done = tokio::time::timeout(LONGEST, tools::CALL.scope(String::new(), run)).await;
        let said = done.map_err(|_| too_slow(&asked.what))?.map_err(words)?.ok_or_else(needs_more)?;
        if let Some((area, key)) = thing.care() {
            self.account.is_over_for_carers(area, &key).await;
        }
        if let Some(talk) = &self.talk {
            self.tell(talk, &work, asked, &said).await;
        }
        Ok(())
    }

    /// The assistant knows of it when the conversation goes on, and does not begin to work because of it.
    async fn tell(&self, talk: &Talk, work: &Work, asked: &AskedOfApp, said: &str) {
        let Use { name, input, .. } = &asked.what;
        let input = Value::Object(input.clone());
        let what = tools::cut(&format!("{name} with {input}\n{said}"), LONGEST_NOTE);
        let text = show::pressed(&self.place.name, &what);
        let letter = NewLetter { quiet: true, ..NewLetter::notice(Origin::Person, text, !work.secrecy().is_open()) };
        let posted = async {
            Books::post(&mut *self.account.books.pool.acquire().await?, talk.shown.id, &letter).await?;
            self.account.show_queue(talk.shown.id).await
        };
        if let Err(error) = posted.await {
            tracing::warn!("The assistant doesn't hear what was done with “{}”: {error:#}", self.place.name);
        }
    }
}

fn words(failure: Failure) -> String {
    failure.0
}

fn too_slow(what: &Use) -> String {
    format!("“{}” took too long", called(&what.name))
}

impl Uses for Presses<'_> {
    fn look<'a>(&'a self, asked: &'a AskedOfApp) -> BoxFuture<'a, Result<Found, String>> {
        Box::pin(self.looked_up(asked))
    }

    fn question<'a>(&'a self, all: &'a [AskedOfApp]) -> BoxFuture<'a, Result<Option<Question>, String>> {
        Box::pin(self.ask(all))
    }

    fn go<'a>(&'a self, asked: &'a AskedOfApp) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.does(asked))
    }
}

/// Several questions as one, with what goes for all of them only once. Each is what is asked and lines about it.
fn together<'a>(all: impl Iterator<Item = (&'a str, &'a str)>) -> (String, String) {
    let mut asked: Vec<(&str, Vec<Vec<String>>)> = Vec::new();
    let mut many = 0;
    for (question, details) in all {
        many += 1;
        let lines = lines_of(details);
        match asked.iter_mut().find(|(known, _)| *known == question) {
            Some((_, each)) => each.push(lines),
            None => asked.push((question, vec![lines])),
        }
    }
    if let [(question, each)] = &asked[..] {
        return ((*question).into(), in_one(each));
    }
    let each = asked.iter().map(|(question, each)| format!("{question}\n{}", in_one(each)).trim_end().to_owned());
    (format!("Do these {many} things?"), each.collect::<Vec<_>>().join("\n\n"))
}

/// A longer text belongs to the line that it begins on.
fn lines_of(details: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in details.lines() {
        match lines.last_mut() {
            Some(last) if line.starts_with(tools::INSIDE) => *last += &format!("\n{line}"),
            _ => lines.push(line.into()),
        }
    }
    lines
}

/// First what is different about each, then what they have in common.
fn in_one(each: &[Vec<String>]) -> String {
    let [first, others @ ..] = each else { return String::new() };
    if others.is_empty() {
        return first.join("\n");
    }
    let is_common = |line: &String| others.iter().all(|lines| lines.contains(line));
    let common: Vec<&str> = first.iter().filter(|line| is_common(line)).map(String::as_str).collect();
    let own = |lines: &Vec<String>| -> Vec<String> {
        lines.iter().filter(|line| !common.contains(&line.as_str())).cloned().collect()
    };
    let own: Vec<Vec<String>> = each.iter().map(own).collect();
    let label = |line: &str| line.split_once(": ").map(|(label, _)| label.to_owned());
    let one_each = own.iter().map(|lines| if let [line] = &lines[..] { label(line) } else { None });
    let one_each: Option<Vec<String>> = one_each.collect();
    // The names of five things need no “Name:” in front of each.
    let is_list = one_each.is_some_and(|labels| labels.iter().all(|label| *label == labels[0]));
    let own = if own.iter().all(Vec::is_empty) {
        format!("{} times", each.len())
    } else if is_list {
        let words = own.iter().map(|lines| lines[0].split_once(": ").map_or("", |(_, words)| words));
        words.map(|words| format!("• {words}")).collect::<Vec<_>>().join("\n")
    } else {
        own.iter().map(|lines| lines.join("\n")).collect::<Vec<_>>().join("\n\n")
    };
    format!("{own}\n\n{}", common.join("\n")).trim_end().into()
}

#[cfg(test)]
mod tests {
    use super::together;

    #[test]
    fn what_several_have_in_common_is_there_once() {
        let add = |name: &str| format!("List: “Shopping”\nName: {name}\nVisible to: everyone at home");
        let (flour, milk) = (add("Flour"), add("Milk"));
        let two = [("Add this?", flour.as_str()), ("Add this?", milk.as_str())];
        let words = "• Flour\n• Milk\n\nList: “Shopping”\nVisible to: everyone at home";
        assert_eq!(together(two.into_iter()), ("Add this?".into(), words.into()));
        assert_eq!(together([two[0]].into_iter()), ("Add this?".into(), flour.clone()));
        let (title, words) = together([two[0], ("Tell Anna?", "Text: Hi\n    Visible to: nobody")].into_iter());
        assert_eq!(title, "Do these 2 things?");
        assert_eq!(words, format!("Add this?\n{flour}\n\nTell Anna?\nText: Hi\n    Visible to: nobody"));
        let letters = [("Send?", "To: A\nText: Hi\n    there"), ("Send?", "To: B\nText: Hi\n    you")];
        let (_, words) = together(letters.into_iter());
        assert_eq!(words, "To: A\nText: Hi\n    there\n\nTo: B\nText: Hi\n    you");
        assert_eq!(together([two[0], two[0]].into_iter()).1, format!("2 times\n\n{flour}"));
    }
}
