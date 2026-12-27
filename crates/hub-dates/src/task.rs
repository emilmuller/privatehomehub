//! Reads something to do the way people write it, such as `Emma empties the dishwasher today`, `buy milk` or `remind me
//! tomorrow at 9 to call the dentist`: what it is, who does it, when and how often, and on which list it belongs. It also
//! tells what is to do from what happens, such as `Emma plays football on Saturday`, which belongs in a calendar.
//!
//! Whoever types it sees at once what was understood, so this only has to be right most of the time. What it does not
//! know stays in the title.

use std::sync::LazyLock;

use hub_protocol::{
    calendar::{Meaning, ReadText, TaskRepeat, When},
    screens::Turns,
};
use jiff::{ToSpan, civil::Date, civil::Time};
use regex::{Regex, RegexBuilder};

use crate::{
    read::read_task,
    who::{Doer, Names, read_who},
};

/// What most families buy again and again, and the words before it, with a line for each kind and `|` between them.
pub const TO_BUY: &str = include_str!("languages/to_buy.txt");

/// A list that something can go to.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListWords<'a> {
    pub name: &'a str,
    /// What is on it anyway, such as `milk`, and with a space at the end what stands before that, such as `buy `. Empty for
    /// a list that anything can be on.
    pub words: &'a [String],
    /// The names of what has been on it. The same task belongs there again.
    pub tasks: &'a [String],
    /// Nobody else sees what is on it, so it is no place for what somebody else does.
    pub is_private: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadTask {
    /// What is left of it. It begins with a capital letter if anything was taken out of the text.
    pub title: String,
    pub day: Option<Date>,
    pub time: Option<Time>,
    pub repeat: Option<TaskRepeat>,
    /// The places of those who do it among the people who were given.
    pub who: Vec<usize>,
    /// Whether they take turns or do it together, if it says so.
    pub turns: Option<Turns>,
    /// The place of the list it belongs on, because it says so or because of what it is.
    pub list: Option<usize>,
    /// It is for whoever has the time, such as `we have to clean the garage`.
    pub is_for_all: bool,
    /// Something to do. Without it, a day or a time says that it rather is an event.
    pub is_to_do: bool,
    /// Nobody writes it like this to look for something.
    pub is_clear: bool,
}

/// Longer texts are notes.
const LONGEST: usize = 500;

pub fn read(typed: &ReadText, people: &[Doer], lists: &[ListWords]) -> ReadTask {
    let whole = typed.text.trim();
    if whole.is_empty() || whole.len() > LONGEST {
        return ReadTask { title: whole.to_owned(), ..ReadTask::default() };
    }
    let mut known = ReadTask::default();
    let mut text = whole.to_owned();
    if let Some((thing, list)) = onto_a_list(&text, lists) {
        (text, known.list) = (thing, Some(list));
        (known.is_to_do, known.is_clear) = (true, true);
    }
    if let Some(asked) = asked_for(&text, people) {
        text = asked.rest;
        known.who.extend(asked.who);
        (known.is_to_do, known.is_clear) = (true, true);
    }
    let is_needed = needed(&text);
    if let Some(thing) = &is_needed {
        text.clone_from(thing);
    }
    if let Some(done) = doing(&text, people) {
        let (rest, in_turn) = without_turns(&done.rest);
        text = rest;
        known.who = done.who;
        let turns = if in_turn { Turns::Fair } else { Turns::Together };
        known.turns = (known.who.len() > 1).then_some(turns);
        known.is_for_all = done.is_for_all;
        (known.is_to_do, known.is_clear) = (true, true);
    }
    if let Some(said) = read_who(&text, people) {
        known.who = said.who;
        known.turns = said.in_turn.map(|in_turn| if in_turn { Turns::Fair } else { Turns::Together });
        // `Emma: football on Friday` is hers and happens. Whoever has to be somewhere at a time has an appointment.
        let is_duty = said.is_duty && !(says_time(&said.rest) && is_going_somewhere(&said.rest));
        known.is_to_do |= is_duty;
        known.is_clear |= is_duty;
        // `Taking turns with emptying the dishwasher` leaves the last three words.
        let is_doing = said.rest.split_whitespace().next().is_some_and(|word| word.ends_with("ing"));
        text = Some(&said.rest).filter(|_| is_doing).and_then(|rest| plain_verb(rest)).unwrap_or(said.rest);
        // `Alice must remember to book the tickets`.
        text = asked_for(&text, &[]).map_or(text, |asked| asked.rest);
    }
    if let Some(when) = read_when(&text, typed) {
        (known.day, known.time, known.repeat) = (Some(when.day), when.time, when.repeat);
        // What has to be done some time after it was done is nothing else.
        known.is_to_do |= known.repeat.as_ref().is_some_and(|repeat| repeat.after_done);
        known.is_clear |= known.is_to_do;
        text = when.title;
    }
    if known.list.is_none() {
        // `Tacos on Friday` is what they eat.
        let is_said = known.is_to_do || is_needed.is_some() || known.day.is_none();
        known.list = list_for(&text, lists).filter(|at| is_said || says_to_buy(&text, lists[*at].words).is_some());
        let is_shopping = known.list.is_some() || is_needed.is_some();
        known.is_to_do |= is_shopping;
        // Whoever types a single word may look for it.
        known.is_clear |= is_needed.is_some() || known.list.is_some() && text.split_whitespace().count() > 1;
        if let Some(what) = is_needed.filter(|_| known.list.is_none()) {
            text = format!("Get {what}");
        }
    }
    if known.list.is_none() {
        let is_for_others = known.is_for_all || known.who.iter().any(|at| !people[*at].is_me);
        let name = name_of_task(&text);
        let is_it = |task: &String| name_of_task(task) == name;
        let has_it = |list: &ListWords| !(is_for_others && list.is_private) && list.tasks.iter().any(is_it);
        known.list = lists.iter().position(has_it);
        // A single word can be the name of an event as well, or what they look for.
        if known.list.is_some() && name.contains(' ') {
            (known.is_to_do, known.is_clear) = (true, true);
        }
    }
    match chore(&text) {
        Chore::AtHome => (known.is_to_do, known.is_clear) = (true, true),
        Chore::Other => {
            known.is_to_do = true;
            known.is_clear |= known.day.is_some();
        }
        Chore::None => {}
    }
    known.title = if text == whole { text } else { like_a_sentence(&text) };
    known
}

fn regex(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).case_insensitive(true).build().expect("a valid pattern")
}

/// By this, a task is the same as another one, see [`ListWords::tasks`].
pub fn name_of_task(name: &str) -> String {
    name.trim().trim_end_matches(['.', '!']).to_lowercase()
}

/// It begins with a capital letter.
pub fn like_a_sentence(text: &str) -> String {
    let mut letters = text.trim().chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// `Add milk to the shopping list`.
fn onto_a_list(text: &str, lists: &[ListWords]) -> Option<(String, usize)> {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(?:please\s+|can you\s+|kan du\s+)?(?:add|put|write|legg(?:e)?(?: til)?|sett(?:e)?|skriv(?:e)?|før(?:e)?(?: opp)?)\s+(?P<what>.+)\s+(?:to|onto|on|in|på|til|i)\s+(?:(?:the|my|our|min|mi|vår)\s+)?(?P<list>\S.*?)(?:\s+(?:list|lista|listen)|(?P<one>s?list(?:e|a|en)))?[.!]?$",
        )
    });
    let found = PATTERN.captures(text)?;
    let name = found["list"].to_lowercase();
    // The list for shopping has many names, and there is only one that has its words.
    let is_shopping = ["shopping", "grocery", "groceries", "handle", "handling", "innkjøp"].contains(&name.as_str());
    let is_meant = |list: &ListWords| {
        let is_called = list.name.to_lowercase();
        is_called == name || is_called.strip_suffix(" list") == Some(&name) || is_shopping && !list.words.is_empty()
    };
    Some((found["what"].to_owned(), lists.iter().position(is_meant)?))
}

/// What somebody wants to be reminded of, and who it is for.
struct Asked {
    who: Vec<usize>,
    rest: String,
}

/// `Remind me tomorrow at 9 to call the dentist`, `don't forget to pay the rent`, `husk å ringe legen`.
fn asked_for(text: &str, people: &[Doer]) -> Option<Asked> {
    static FORGET: LazyLock<Regex> = LazyLock::new(|| {
        regex(concat!(
            r"^(?:please\s+)?(?:(?:",
            r"(?:don['’]?t|do\s+not|never)\s+forget(?:\s+(?:to|about|that))?|remember(?:\s+to)?|make\s+sure\s+to|",
            r"(?:add|create|make)\s+an?\s+(?:new\s+)?(?:task|to-?\s?do)(?:\s+(?:to|for))?\s*:?|",
            r"(?:huske?|hugse?)(?:\s+(?:å|på(?:\s+å)?|at))?|ikk?j?e\s+(?:glem|gløym)(?:\s+å)?",
            r")\s+|(?:to-?\s?do|new\s+task|task|oppgave|gjøremål|gjeremål)\s*[:–-]\s*)(?P<rest>\S.*)$"
        ))
    });
    static REMINDER: LazyLock<Regex> = LazyLock::new(|| {
        regex(concat!(
            r"^(?:please\s+)?(?:(?:set|create|add|make|give\s+me|sett|lag|gi\s+meg)\s+)?(?:an?\s+|en\s+|ei\s+|ein\s+)?",
            r"(?:reminder|påminnelse|påminning)\s*:?\s+(?P<rest>\S.*)$"
        ))
    });
    static REMIND: LazyLock<Regex> = LazyLock::new(|| {
        regex(concat!(
            r"^(?:please\s+|can\s+you\s+|could\s+you\s+|kan\s+du\s+)?(?:remind|minn|påminn|minne)\s+",
            r"(?:(?P<one>me|meg|us|oss|everyone|alle)\b\s*)?(?P<rest>\S.*)$"
        ))
    });
    let plain = |rest: &str| Asked { who: vec![], rest: rest.to_owned() };
    if let Some(found) = FORGET.captures(text) {
        return Some(plain(&found["rest"]));
    }
    if let Some(found) = REMINDER.captures(text) {
        return Some(plain(&without_link(&found["rest"])));
    }
    let found = REMIND.captures(text)?;
    if found.name("one").is_some() {
        return Some(plain(&without_link(&found["rest"])));
    }
    let (who, rest) = Names::of(people)?.leading(&found["rest"])?;
    Some(Asked { who, rest: without_link(&rest) })
}

/// Of `tomorrow at 9 to call the dentist`, that is `call the dentist tomorrow at 9`.
fn without_link(text: &str) -> String {
    static LINKS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
        [r"på\s+å|på\s+at|om\s+å|om\s+at", "to|about|that|å", "på|om|of"]
            .map(|link| regex(&format!(r"(?:^|\s)(?:{link})\s+")))
    });
    static ONLY_WHEN: LazyLock<Regex> = LazyLock::new(|| regex(ONLY_WHEN_WORDS));
    for link in LINKS.iter().flat_map(|link| link.find_iter(text)) {
        let (before, after) = (text[..link.start()].trim(), text[link.end()..].trim());
        if before.is_empty() {
            return after.to_owned();
        }
        if ONLY_WHEN.is_match(before) {
            return format!("{after} {before}");
        }
    }
    text.trim().to_owned()
}

/// Nothing but a day or a time.
const ONLY_WHEN_WORDS: &str = concat!(
    r"^(?:(?:on|at|in|for|the|every|each|next|this|by|and|a|an|half|early|late|",
    r"today|tonight|tomorrow|morning|noon|afternoon|evening|night|midnight|day|days|week|weeks|month|months|year|years|weekend|",
    r"minutes?|mins?|hours?|hrs?|h|am|pm|a\.m\.|p\.m\.|o'clock|",
    r"(?:mon|tues|wednes|thurs|fri|satur|sun)days?|jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?|",
    r"two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|",
    r"i|kl\.?|klokk[ae]n?|hver|hvert|kvar|kvart|neste|den|på|om|en|ei|ein|et|dag|morgen|morgon|morra|kveld|ettermiddag|formiddag|natt|uke|veke|uker|veker|måned|månad|timer?|timar|minutt(?:er)?|dager|dagar|",
    r"man(?:dag)?|tirs(?:dag)?|ons(?:dag)?|tors(?:dag)?|fre(?:dag)?|lør(?:dag)?|søn(?:dag)?|måndag|tysdag|laurdag|sundag|mandager|",
    r"januar|februar|mars|april|mai|juni|juli|august|september|oktober|november|desember|",
    r"\d{1,4}(?:[.:/-]\d{1,4}){0,2}\.?(?:am|pm|st|nd|rd|th|h)?)[\s,]*)+$"
);

/// `We need milk` and `we're out of coffee`.
fn needed(text: &str) -> Option<String> {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        regex(concat!(
            r"^(?:(?:(?:i|we|jeg|eg|vi)\s+)?(?:also\s+|really\s+)?(?:need|trenger|treng|mangler|manglar)(?:\s+(?:some|more|noe|mer|meir))?|",
            r"(?:we|i|vi|jeg|eg)(?:['’](?:re|m)|\s+are|\s+am|\s+er)?\s+(?:almost\s+|nearly\s+|nesten\s+)?(?:out\s+of|running\s+out\s+of|run\s+out\s+of|tom(?:me)?\s+for)|",
            r"(?:we|i)\s+(?:have\s+)?(?:run|ran)\s+out\s+of)\s+(?P<what>\S.*)$"
        ))
    });
    let what = PATTERN.captures(text)?["what"].to_owned();
    // `We need to talk` is another sentence.
    let first = what.split_whitespace().next().unwrap_or_default().to_lowercase();
    (!["to", "å", "you", "your", "deg", "help", "hjelp"].contains(&first.as_str())).then_some(what)
}

struct Doing {
    who: Vec<usize>,
    is_for_all: bool,
    rest: String,
}

/// `Emma empties the dishwasher`, `me and Alice will clean the garage` and `we have to clean the garage`, but not `Emma
/// plays football`: it has to be work.
fn doing(text: &str, people: &[Doer]) -> Option<Doing> {
    static ALL: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(?:we|vi)(?:['’]ll|\s+(?:will|have\s+to|need\s+to|must|should|gotta|have\s+got\s+to|skal|må|bør))?\s+(?P<rest>\S.*)$",
        )
    });
    static WILL: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:['’]ll|(?:will|can|(?:is|are|am)\s+going\s+to|skal|kan)\b)\s*"));
    let (who, is_for_all, rest) = match ALL.captures(text) {
        Some(found) => (vec![], true, found["rest"].to_owned()),
        None => {
            let (who, rest) = Names::of(people)?.leading(text)?;
            (who, false, WILL.replace(&rest, "").into_owned())
        }
    };
    let rest = plain_verb(&rest)?;
    let is_enough = || words_of(BY_SOMEBODY).any(|word| rest.split_whitespace().next() == Some(word));
    (chore(&rest) != Chore::None || is_enough()).then_some(Doing { who, is_for_all, rest })
}

/// Of `Emma and Leo clean the kitchen, taking turns`, whoever it is has been read already.
fn without_turns(text: &str) -> (String, bool) {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"[\s,;–-]+(?:and\s+)?(?:tak(?:e|ing)\s+turns|in\s+turns?|by\s+turns|alternat(?:e|ing)|på\s+omgang|annenhver\s+gang|og\s+bytter\s+på(?:\s+det)?)\b",
        )
    });
    match PATTERN.find(text) {
        Some(found) => (format!("{}{}", &text[..found.start()], &text[found.end()..]), true),
        None => (text.to_owned(), false),
    }
}

struct Whens {
    title: String,
    day: Date,
    time: Option<Time>,
    repeat: Option<TaskRepeat>,
}

/// When it has to be done, if the text says so.
fn read_when(text: &str, typed: &ReadText) -> Option<Whens> {
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| regex(r"[\s,]+(?:before|until|till|før|innen|innan|until the)$"));
    static HOUR: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"\d|minut|hour|time|morning|noon|evening|night|kveld|natt|morgen|morgon|\b(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|half|quarter)\b",
        )
    });
    let typed = ReadText { text: text.to_owned(), ..typed.clone() };
    let (draft, repeat) = read_task(&typed, &[]).ok()?;
    let words = |part: &hub_protocol::calendar::TextPart| text.get(part.start..part.end).unwrap_or_default();
    let says_when: Vec<&str> = draft
        .words
        .iter()
        .filter(|part| matches!(part.meaning, Meaning::When | Meaning::Repeat))
        .map(words)
        // The day can also be what it is about, such as the Christmas presents.
        .filter(|words| !draft.title.split_whitespace().any(|word| word == *words))
        .collect();
    if draft.title.is_empty() || says_when.is_empty() {
        return None;
    }
    let mut day = draft.when.start().date();
    let mut title = draft.title;
    if let Some(before) = BEFORE.find(&title) {
        // Whoever has to do it before Friday has Thursday for it.
        let is_until = !before.as_str().to_lowercase().contains("bef") && !before.as_str().contains("før");
        if !is_until && day > typed.now.date() {
            day = day.saturating_sub(1.day());
        }
        title.truncate(before.start());
    }
    // An event has a place of its own, and a task only has its name.
    let place = draft.words.iter().find(|part| part.meaning == Meaning::Place).map(words);
    if let Some(place) = place.filter(|_| !draft.location.is_empty()) {
        title = format!("{title} {}", place.trim());
    }
    // `Make dinner on Friday` has no time, although people know when dinner is.
    // In Norwegian, `i morgen` is only the day after.
    let is_hour = |words: &str| {
        HOUR.is_match(words) && !["i morg", "i overmorg"].iter().any(|day| words.to_lowercase().starts_with(day))
    };
    let has_time = matches!(draft.when, When::Times { .. }) && says_when.iter().any(|words| is_hour(words));
    let time = has_time.then(|| draft.when.start().time());
    Some(Whens { title, day, time, repeat })
}

fn says_time(text: &str) -> bool {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"\b(?:at|kl\.?|klokka|klokken)\s*\d|\b\d{1,2}(?:[:.]\d{2})\b|\b\d{1,2}\s?(?:am|pm|o'clock)\b|\b(?:at|fra|from)\s+(?:noon|\d)",
        )
    });
    PATTERN.is_match(text)
}

/// Whoever has to do that at a time has an appointment.
fn is_going_somewhere(text: &str) -> bool {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(?:go|be|attend|meet|leave|fly|travel|play|perform|sing|work|see|visit|gå|dra|være|vere|møte|reise|fly|spille|spele|jobbe|besøke)\b",
        )
    });
    PATTERN.is_match(text)
}

/// Whether a text begins with something to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chore {
    /// `Clean the bathroom` is never anything else.
    AtHome,
    /// `Call Alice` could also be what somebody wants the computer to do, or to find.
    Other,
    None,
}

/// How people say what they do, with the word for `Emma cleans` after the one for `clean`, and in Norwegian `vask`, `vaske`
/// and `vasker`.
const AT_HOME: &str = "clean cleans|vacuum vacuums|hoover hoovers|mop mops|sweep sweeps|wash washes|tidy tidies|empty empties|feed feeds|mow mows|weed weeds|prune prunes|rake rakes|fold folds|unload unloads|declutter declutters|fix fixes|repair repairs|defrost defrosts|descale descales|scrub scrubs|shovel shovels|unclog unclogs|assemble assembles|disinfect disinfects|rinse rinses|scrape scrapes|sort sorts|refill refills|water waters|iron irons|dust dusts|do does|set sets|clear clears|walk walks|take takes|put puts|cook cooks|bake bakes|change changes|hang hangs|load loads|make makes|throw throws
    støvsug støvsuge støvsuger støvsug|vask vaske vasker vaskar|rydd rydde rydder ryddar|tøm tømme tømmer|vann vanne vanner vatnar|kast kaste kaster kastar|klipp klippe klipper klipper|luk luke luker lukar|stryk stryke stryker stryk|brett brette bretter brettar|måk måke måker måkar|fei feie feier feiar|fiks fikse fikser fiksar|reparer reparere reparerer|skift skifte skifter|mat mate mater matar|dekk dekke dekker|gå gå går|ta ta tar|heng henge henger|lag lage lager lagar|skrell skrelle skreller|bon bone boner";
const OTHERS: &str = "call calls|phone phones|text texts|email emails|send sends|reply replies|answer answers|pay pays|buy buys|get gets|order orders|book books|return returns|renew renews|cancel cancels|schedule schedules|arrange arranges|organize organizes|prepare prepares|wrap wraps|pack packs|unpack unpacks|print prints|sign signs|submit submits|fill fills|register registers|apply applies|check checks|charge charges|replace replaces|install installs|paint paints|build builds|find finds|ask asks|tell tells|invite invites|finish finishes|write writes|pick picks|drop drops|bring brings|collect collects|deliver delivers|measure measures|try tries|look looks|turn turns|water waters|plan plans|update updates|back backs|donate donates|sell sells|post posts|mail mails
    kjøp kjøpe kjøper|handle handle handler handlar|ring ringe ringer|betal betale betaler betalar|bestill bestille bestiller|lever levere leverer|hent hente henter hentar|send sende sender|skriv skrive skriver skriv|svar svare svarer svarar|sjekk sjekke sjekker sjekkar|pakk pakke pakker pakkar|ordne ordne ordner ordnar|forny fornye fornyer fornyar|bytt bytte bytter|meld melde melder|avbestill avbestille avbestiller|mal male maler malar|finn finne finner finn|spør spørre spør|inviter invitere inviterer";
/// These are also in the names of what happens, such as `Book club`, `Water polo` and `Do Nothing Day`. So something has to
/// come after them that they are done to.
const ALSO_NAMES: &str = "water iron dust do set clear walk take put cook bake change hang load make throw call phone text email post mail answer book order return get check charge print sign plan pack find ask pick drop bring collect try look turn back write tell fill paint wrap sort sweep clean fold rake weed vann ta gå lag mat ring mal send handle finn pakk dekk heng lever hent bytt skift brett luk stryk kast fei meld svar bon";
/// What does not come after them then.
const NO_OBJECT: &str = "turns|with|at|on|to|of|and|between|for|from|club|clubs|launch|fair|polo|park|school|ceremony|office|flight|trip|journey|language|shop|together|design|test|meeting|day|days|night|class|course|lesson|party|center|centre|sale|event|week|room|service|me|you|up with|med|på|kl|fra|i|og|for|over|is|was|by|session|training|tour|show|festival|exhibition|conference|workshop|tournament|season|signing|reading";
/// What people do at home anyway, so nobody has to say what.
const SAYS_ENOUGH: &str = "vacuum hoover støvsug";
/// The same if it says who does it.
const BY_SOMEBODY: &str = "cook cooks bake bakes mop mops iron irons dust dusts lag";
/// Whoever does that with a person takes them somewhere, and that is on for a time.
const WITH_PEOPLE: &str = "take takes pick picks drop drops bring brings collect collects get gets walk walks hent hente henter lever levere leverer ta tar kjøre";

fn words_of(list: &'static str) -> impl Iterator<Item = &'static str> {
    list.split(['|', ' ', '\n']).filter(|word| !word.is_empty())
}

/// The way it stands in a list of what to do: `Empty the dishwasher` for both `empties` and `emptying the dishwasher`.
fn plain_verb(text: &str) -> Option<String> {
    let (first, rest) = text.split_once(' ').unwrap_or((text, ""));
    let first = first.to_lowercase();
    let verbs = || AT_HOME.split(['|', '\n']).chain(OTHERS.split(['|', '\n']));
    let of = |word: &str| {
        verbs().find_map(|forms| {
            let mut forms = forms.split_whitespace();
            let plain = forms.next()?;
            (plain == word || forms.any(|form| form == word)).then_some(plain)
        })
    };
    // `Mopping` has a letter more than `mop`, and `taking` one less than `take`.
    let doing = || {
        let stem = first.strip_suffix("ing")?;
        let shorter = &stem[..stem.char_indices().next_back()?.0];
        of(stem).or_else(|| of(&format!("{stem}e"))).or_else(|| of(shorter))
    };
    Some(format!("{} {rest}", of(&first).or_else(doing)?).trim().to_owned())
}

fn chore(text: &str) -> Chore {
    static NO_OBJECTS: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^(?:{NO_OBJECT}|\d{{1,2}}[:.]\d\d)\b")));
    let Some((first, rest)) = text.split_once(' ') else { return Chore::None };
    let (first, rest) = (first.to_lowercase(), rest.trim_start());
    let is_among = |list: &'static str| words_of(list).any(|word| word == first);
    // Infinitives, such as `vaske badet`, are as good as `vask badet`.
    let plain = plain_verb(&first).unwrap_or_default();
    // `Alice cooks on Friday` says enough.
    if words_of(SAYS_ENOUGH).any(|word| word == plain) {
        return Chore::AtHome;
    }
    let is_also_a_name = words_of(ALSO_NAMES).any(|word| word == plain);
    // `Walk in the park`, but `Bring in the wood`.
    let is_inside = rest.starts_with("in ") && !["take", "put", "bring", "ta"].contains(&plain.as_str());
    if rest.is_empty() || is_also_a_name && (is_inside || NO_OBJECTS.is_match(rest)) {
        return Chore::None;
    }
    // `Pick up Leo at 3` is on for a time. `Pick up the package` can be done whenever there is time.
    let whom = ["up ", "off ", "out "].iter().find_map(|word| rest.strip_prefix(word)).unwrap_or(rest);
    let is_child = ["the kids", "the children", "the boys", "the girls", "barna", "ungene", "ungane"]
        .iter()
        .any(|child| whom.to_lowercase().starts_with(child));
    let is_somebody = is_child || whom.starts_with(char::is_uppercase);
    if is_among(WITH_PEOPLE) && is_somebody {
        return Chore::None;
    }
    match (is_among(AT_HOME), is_among(OTHERS)) {
        (true, _) => Chore::AtHome,
        (_, true) => Chore::Other,
        _ => Chore::None,
    }
}

/// The words before what to buy, such as the first two of `pick up milk`.
fn says_to_buy<'a>(text: &'a str, words: &[String]) -> Option<&'a str> {
    let before = words.iter().filter(|word| word.ends_with(' '));
    before.filter_map(|word| text.get(..word.len()).filter(|start| start.to_lowercase() == **word)).next()
}

/// The list that has this anyway.
pub fn list_for(text: &str, lists: &[ListWords]) -> Option<usize> {
    lists.iter().position(|list| !list.words.is_empty() && are_on(text, list.words))
}

/// Whether all of it is something to buy. After `buy`, one thing that is known is enough, such as in `buy milk and
/// saffron`.
fn are_on(text: &str, words: &[String]) -> bool {
    let things = things(text, words);
    let mut known = things.iter().map(|thing| is_among(&thing.to_lowercase(), words));
    match says_to_buy(text, words) {
        Some(_) => known.any(|is_known| is_known),
        None => !things.is_empty() && known.all(|is_known| is_known),
    }
}

/// Every single thing in a text about what to buy or to pack. It is only cut at `and` if that is not a single thing, such
/// as mac and cheese.
pub fn things(text: &str, words: &[String]) -> Vec<String> {
    let text = text.trim();
    let to_buy = says_to_buy(text, words);
    let what = to_buy.map_or(text, |start| text[start.len()..].trim_start());
    let is_known = |thing: &str| is_among(&thing.to_lowercase(), words);
    let all: Vec<&str> = what.split([',', ';', '\n']).map(str::trim).filter(|thing| !thing.is_empty()).collect();
    let mut found = Vec::new();
    for (at, thing) in all.iter().enumerate() {
        let thing = ["and ", "og ", "& "].iter().find_map(|and| thing.strip_prefix(and)).unwrap_or(thing).trim();
        let parts: Vec<&str> = [" and ", " og ", " & "]
            .iter()
            .fold(vec![thing], |parts, and| parts.into_iter().flat_map(|part| part.split(and)).collect());
        // In `milk, saffron and bread`, that is the end of the list.
        let is_end = at > 0 && at + 1 == all.len() && parts.len() == 2;
        let are_known =
            parts.iter().all(|part| is_known(part)) || to_buy.is_some() && parts.iter().any(|part| is_known(part));
        match !is_known(thing) && (is_end || are_known) {
            true => found.extend(parts.into_iter().map(|part| part.trim().to_owned())),
            false => found.push(thing.to_owned()),
        }
    }
    found
}

fn is_among(thing: &str, words: &[String]) -> bool {
    let thing = without_amount(thing.trim());
    let is = |word: &String| {
        *word == thing || word.strip_suffix('s') == Some(thing) || thing.strip_suffix('s') == Some(word)
    };
    !thing.is_empty() && words.iter().any(is)
}

/// Of `2 l milk`, that is the milk.
fn without_amount(thing: &str) -> &str {
    const UNITS: &[&str] = &[
        "x", "l", "dl", "kg", "g", "liter", "liters", "litre", "litres", "pack", "packs", "of", "pakke", "pakker",
        "stk",
    ];
    let rest = thing.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '½'));
    if rest.len() == thing.len() {
        return ["some ", "more ", "a ", "an ", "noe ", "mer ", "litt "]
            .iter()
            .find_map(|word| thing.strip_prefix(word))
            .unwrap_or(thing);
    }
    let mut rest = rest.trim_start();
    while let Some((_, after)) = rest.split_once(' ').filter(|(unit, _)| UNITS.contains(unit)) {
        rest = after.trim_start();
    }
    rest
}

/// [`TO_BUY`] as the words of a list.
pub fn words_to_buy() -> Vec<String> {
    TO_BUY.split(['|', '\n']).filter(|word| !word.trim().is_empty()).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    const FAMILY: [Doer; 4] = [
        Doer { name: "Bob Berg", is_me: true },
        Doer { name: "Alice Berg", is_me: false },
        Doer { name: "Emma Berg", is_me: false },
        Doer { name: "Leo Berg", is_me: false },
    ];
    const LISTS: [&str; 3] = ["Tasks", "Chores", "Shopping"];

    /// On a Sunday, two days after Christmas.
    fn read_on_sunday(text: &str) -> ReadTask {
        let typed = ReadText {
            text: text.into(),
            now: date(2026, 12, 27).at(10, 20, 0, 0),
            time_zone: "Europe/Oslo".into(),
            clock_24: true,
        };
        let to_buy = words_to_buy();
        let words = |name: &str| if name == "Shopping" { &to_buy[..] } else { &[] };
        let tasks = |name: &str| match name {
            "Tasks" => vec!["ring the plumber.".to_owned(), "say hello to luna".into(), "sort the socks".into()],
            "Chores" => vec!["say hello to luna".to_owned(), "football".into(), "dance around the tree".into()],
            _ => vec![],
        };
        let tasks = LISTS.map(tasks);
        let list = |at: usize| {
            let name = LISTS[at];
            ListWords { name, words: words(name), tasks: &tasks[at], is_private: name == "Tasks" }
        };
        read(&typed, &FAMILY, &[0, 1, 2].map(list))
    }

    /// Such as `Call the dentist · Mon 09:00 · Emma · Shopping`.
    fn in_short(known: &ReadTask) -> String {
        let who: Vec<&str> =
            known.who.iter().map(|at| FAMILY[*at].name.split(' ').next().unwrap_or_default()).collect();
        let day = known.day.map(|day| {
            let days = (day - date(2026, 12, 27)).get_days();
            let day = if days < 7 { day.strftime("%a").to_string() } else { day.strftime("%-d %b").to_string() };
            known.time.map_or(day.clone(), |time| format!("{day} {}", time.strftime("%H:%M")))
        });
        let repeat = known.repeat.as_ref().map(|repeat| match &repeat.repeat {
            hub_protocol::calendar::Repeat::Rule { rule } => rule.trim_start_matches("FREQ=").to_lowercase(),
            other => format!("{other:?}"),
        });
        let who = (!who.is_empty()).then(|| who.join("+"));
        let all = known.is_for_all.then(|| "all".to_owned());
        let list = known.list.map(|at| LISTS[at].to_owned());
        [Some(known.title.clone()), day, repeat, who, all, list].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// What people type in the search on Home, and what they mean by it.
    #[test]
    fn a_task_belongs_on_the_list_that_had_it_before() {
        for (text, expected) in [
            ("ring the plumber", "Ring the plumber · Tasks"),
            ("Say hello to Luna every Sunday", "Say hello to Luna · Sun · weekly;byday=su · Tasks"),
            // Nobody else sees a private list.
            ("Emma has to say hello to Luna today", "Say hello to Luna · Sun · Emma · Chores"),
            ("dance around the tree tomorrow", "Dance around the tree · Mon · Chores"),
            ("Sort the socks!", "Sort the socks! · Tasks"),
        ] {
            let known = read_on_sunday(text);
            assert_eq!((in_short(&known).to_lowercase(), known.is_to_do), (expected.to_lowercase(), true), "{text}");
        }
        assert!(!read_on_sunday("Football on Friday").is_to_do);
    }

    #[test]
    fn it_understands_what_is_to_do() {
        let sentences = [
            // What to buy
            ("buy milk", "buy milk · Shopping"),
            ("milk, eggs and bread", "milk, eggs and bread · Shopping"),
            ("buy 2 l milk tomorrow", "Buy 2 l milk · Mon · Shopping"),
            ("we need milk", "Milk · Shopping"),
            ("we're out of coffee", "Coffee · Shopping"),
            ("we are almost out of toilet paper", "Toilet paper · Shopping"),
            ("add oat milk to the shopping list", "Oat milk · Shopping"),
            ("buy milk and saffron", "buy milk and saffron · Shopping"),
            ("put batteries on the grocery list", "Batteries · Shopping"),
            ("kjøp melk", "kjøp melk · Shopping"),
            ("vi mangler brød", "Brød · Shopping"),
            ("vi er tomme for kaffe", "Kaffe · Shopping"),
            ("legg til ost på handlelista", "Ost · Shopping"),
            ("husk melk", "Melk · Shopping"),
            ("need milk", "Milk · Shopping"),
            ("pick up milk", "pick up milk · Shopping"),
            ("buy a present for Emma", "buy a present for Emma"),
            ("I need new shoes", "Get new shoes"),
            // Whoever has to do it
            ("emma empties the dishwasher today", "Empty the dishwasher · Sun · Emma"),
            ("Emma has to empty the dishwasher today", "Empty the dishwasher · Sun · Emma"),
            ("Emma and Leo clean the kitchen on Saturday", "Clean the kitchen · Sat · Emma+Leo"),
            ("Alice will take out the bins every Monday", "Take out the bins · Mon · weekly;byday=mo · Alice"),
            ("I'll clean the bathroom tomorrow", "Clean the bathroom · Mon · Bob"),
            ("we have to clean the garage on Saturday", "Clean the garage · Sat · all"),
            ("Emma tømmer oppvaskmaskinen i dag", "Tøm oppvaskmaskinen · Sun · Emma"),
            ("Alice vasker badet hver lørdag", "Vask badet · Sat · weekly;byday=sa · Alice"),
            ("jeg må ringe legen i morgen", "Ringe legen · Mon · Bob"),
            (
                "Leo and Emma take turns emptying the dishwasher every day",
                "Empty the dishwasher · Sun · daily · Leo+Emma",
            ),
            (
                "Emma and Leo empty the dishwasher every other day, taking turns",
                "Empty the dishwasher · Sun · daily;interval=2 · Emma+Leo",
            ),
            ("Alice cooks on Friday", "Cook · Fri · Alice"),
            ("Alice picks up the cake on Friday", "Pick up the cake · Fri · Alice"),
            ("Alice må huske å bestille billetter", "Bestille billetter · Alice"),
            ("Emma går tur med hunden kl 17", "Gå tur med hunden · Sun 17:00 · Emma"),
            ("handle til middag i morgen", "Handle til middag · Mon"),
            // What somebody wants to be reminded of
            ("remind me tomorrow at 9 to call the dentist", "Call the dentist · Mon 09:00"),
            ("remind me to call the dentist tomorrow at 9", "Call the dentist · Mon 09:00"),
            ("remind me to take the car to the garage on Tuesday", "Take the car to the garage · Tue"),
            ("remind me in 20 minutes to check the oven", "Check the oven · Sun 10:40"),
            ("remind me about the parents' evening on Thursday", "The parents' evening · Thu"),
            ("remind me every Friday to water the plants", "Water the plants · Fri · weekly;byday=fr"),
            ("remind Emma to feed the cat tonight", "Feed the cat · Sun 19:00 · Emma"),
            ("set a reminder for tomorrow at 15:30 to pick up the package", "Pick up the package · Mon 15:30"),
            ("don't forget to pay the rent on Friday", "Pay the rent · Fri"),
            ("dont forget the cake", "The cake"),
            ("remember to renew the passports", "Renew the passports"),
            ("minn meg på å ringe legen i morgen kl 9", "Ringe legen · Mon 09:00"),
            ("minn meg i morgen kl 9 på å ringe legen", "Ringe legen · Mon 09:00"),
            ("husk å betale regningen på fredag", "Betale regningen · Fri"),
            ("ikke glem å vanne plantene", "Vanne plantene"),
            ("todo: fix the bike", "Fix the bike"),
            ("add a task to order new tires", "Order new tires"),
            // Work is work, whoever does it
            ("clean the bathroom every Sunday", "Clean the bathroom · Sun · weekly;byday=su"),
            ("take out the trash tonight", "Take out the trash · Sun 19:00"),
            ("water the plants every 3 days", "Water the plants · Sun · daily;interval=3"),
            ("call grandma tomorrow", "Call grandma · Mon"),
            ("pay the electricity bill before Friday", "Pay the electricity bill · Thu"),
            ("pay the electricity bill by Friday", "Pay the electricity bill · Fri"),
            ("Return the books to the library on Monday", "Return the books to the library · Mon"),
            ("buy flowers at the market on Friday", "Buy flowers at the market · Fri"),
            ("make dinner on Friday", "Make dinner · Fri"),
            ("book a table for Saturday", "Book a table · Sat"),
            ("change the sheets 2 weeks after it was last done", "Change the sheets · Sun · weekly;interval=2"),
            ("støvsug stua på lørdag", "Støvsug stua · Sat"),
            ("bestill time hos frisøren i morgen", "Bestill time hos frisøren · Mon"),
            (
                "clean the bathroom every Sunday, me and Alice take turns",
                "Clean the bathroom · Sun · weekly;byday=su · Bob+Alice",
            ),
        ];
        let wrong: Vec<String> = sentences
            .iter()
            .filter_map(|(text, expected)| {
                let known = read_on_sunday(text);
                let got = in_short(&known);
                (got != *expected || !known.is_to_do)
                    .then(|| format!("{text}\n    {got} (to do: {})\n    {expected}", known.is_to_do))
            })
            .collect();
        assert!(wrong.is_empty(), "{} of {} are wrong:\n{}", wrong.len(), sentences.len(), wrong.join("\n"));
    }

    #[test]
    fn what_happens_is_nothing_to_do() {
        let sentences = [
            "Emma plays football on Saturday",
            "Dinner with Kari on Friday at 19",
            "Dentist tomorrow at 10",
            "Leo has to be at the airport at 9 tomorrow",
            "I have to go to the dentist tomorrow at 10",
            "Emma: football on Friday at 17",
            "Book club on Thursday at 19:00",
            "Water polo on Tuesday",
            "Pick up Leo at 15:00",
            "Take Leo to judo at 17 on Monday",
            "Alice picks up the kids at 16",
            "Tacos on Friday",
            "Emma sleeps at Mia's on Friday",
            "Bake sale on Saturday",
            "Check-up at the doctor on Tuesday at 8:30",
            "Call with the bank tomorrow at 11",
            "Return flight on Sunday at 14:10",
            "Christmas party at the office on Friday",
            "Set design class on Monday",
            "Emma's birthday on 9 January",
            "Emma and Leo at grandma's on Saturday",
            "Cleaning lady on Tuesday at 9",
            "Walk in the park on Sunday",
            "Holiday in Spain from 30 December to 12 January",
            "Parents' evening on 12 January at 18:00",
            "Middag hos Kari på fredag kl 19",
            "Tannlege i morgen kl 10",
            "Emma har håndball på lørdag",
            "Vi spiser middag hos mormor på søndag",
            "We leave for the cabin on Friday",
            "photos from Spain",
            "Alice",
        ];
        let wrong: Vec<String> = sentences
            .iter()
            .filter_map(|text| Some(read_on_sunday(text)).filter(|known| known.is_to_do))
            .map(|known| format!("{known:?}"))
            .collect();
        assert!(wrong.is_empty(), "{} of {} are wrong:\n{}", wrong.len(), sentences.len(), wrong.join("\n"));
    }

    #[test]
    fn only_a_sentence_is_clearly_something_to_add() {
        for (text, is_clear) in [
            ("milk", false),
            ("buy milk", true),
            ("call Alice", false),
            ("call Alice tomorrow", true),
            ("clean the kitchen", true),
            ("remind me to call Alice", true),
            ("print the letter", false),
            ("dinner on Friday", false),
        ] {
            assert_eq!(read_on_sunday(text).is_clear, is_clear, "{text}");
        }
    }

    #[test]
    fn what_to_buy_is_taken_apart() {
        let words = words_to_buy();
        for (text, expected) in [
            ("buy milk, eggs and bread", &["milk", "eggs", "bread"][..]),
            ("Milk", &["Milk"]),
            ("Kjøp melk og brød", &["melk", "brød"]),
            ("mac and cheese", &["mac and cheese"]),
            ("buy milk, eggs and bread, mac and cheese", &["milk", "eggs", "bread", "mac and cheese"]),
            ("2 l milk, and 3 eggs", &["2 l milk", "3 eggs"]),
            ("a present and a card", &["a present and a card"]),
            ("buy milk, saffron and bread", &["milk", "saffron", "bread"]),
            ("buy milk and saffron", &["milk", "saffron"]),
            ("passport, sunscreen and a hat", &["passport", "sunscreen", "a hat"]),
        ] {
            assert_eq!(things(text, &words), expected, "{text}");
        }
        for text in ["", "Buy a present for Emma", "Milk the cow", "Buy", "eggs and a surprise", "buy "] {
            let lists = [ListWords { name: "Shopping", words: &words, ..ListWords::default() }];
            assert_eq!(list_for(text, &lists), None, "{text}");
        }
    }
}
