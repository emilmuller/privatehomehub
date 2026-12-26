//! Elements that the AI designed and saved, such as a boarding pass, for its answers and all programs.
//!
//! An element is a program that has `draw` and an `example` of what it is given, and no page of its own. It has versions
//! like any other, so changing one can be undone. A program uses it by its tag, `<boarding-pass from="CPH" />`.
//!
//! It brings what it needs: it reads the database that it is kept in, and has actions that change something there. Like
//! every program it runs here and never in an app.
//!
//! **Somebody else may have made it.** So it is drawn apart from the program that uses it, in a world of its own. It
//! only gets what the program hands over, and reads only what everybody who has it may see. It cannot change anything
//! while it is drawn. What it was handed can be private and only leaves with a press on one of its own actions, and
//! then somebody first has to say yes to what would be shared with whom, see [`Drawer`]. `Reach::knows` tells whether that
//! is so.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use hub_design::{Reader, own_elements, plainly, settle};
use hub_home::sql::Trouble;
use hub_protocol::{
    Audience,
    screens::{Doing, OfElement},
};
use jiff::tz::TimeZone;
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Runtime};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{
    Guest, Row, ScreenError,
    handed::{Drawer, Writer, everyone_in, unsign},
    run::{Answer, Ask, Failure, Links, Reach, USES, evaluate},
    versions,
};

/// All elements of one look together.
const LONGEST: Duration = Duration::from_secs(6);
const TOO_LONG: &str = "It took too long";
const GONE: &str = "It does not exist any more";
const MEMORY: usize = 48 * 1024 * 1024;
const MOST: usize = 600;
/// An element can use others, and those again.
const DEEPEST: usize = 6;

/// What a program that is an element says about itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Element {
    /// How programs call it, such as `boarding-pass`.
    pub tag: String,
    /// What it can be given.
    pub example: Map<String, Value>,
}

/// Whether a program is an element.
pub fn is_element(code: &str) -> bool {
    let has = |name| crate::defines(code, name);
    has("draw") && has("example") && !has("view") && !has("adds") && !has("rules")
}

/// Whether an element can have this name in HTML: small letters, with at least one hyphen between them.
pub fn is_tag(tag: &str) -> bool {
    let is_word = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    tag.contains('-')
        && tag.split('-').all(is_word)
        && tag.starts_with(|c: char| c.is_ascii_lowercase())
        && tag.len() <= 40
        && !hub_design::is_shape(tag)
}

/// Whether a program uses this element.
pub fn uses(code: &str, tag: &str) -> bool {
    let ends = |rest: &str| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-');
    let begins = [format!("<{tag}"), format!("\"{tag}"), format!("'{tag}"), format!("`{tag}")];
    begins.iter().any(|start| code.split(start.as_str()).skip(1).any(ends))
}

/// Where an element is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf {
    /// With the program that uses it.
    Own,
    Family,
}

/// An element that a program can use.
#[derive(Debug, Clone)]
struct Saved {
    tag: String,
    shelf: Shelf,
    /// Who has it.
    audience: Audience,
    row: Row,
}

/// All of them. One's own come before those of the family.
async fn saved(links: &mut Links<'_>, reach: Reach<'_>) -> Result<Vec<Saved>, Trouble> {
    if let Some(guest) = reach.guest {
        return Ok(brought(guest, reach.audience));
    }
    let mut all = Vec::new();
    let shelves = [(Shelf::Own, reach.audience, Some(&mut *links.own))];
    let family = (Shelf::Family, Audience::Home, links.family.as_deref_mut());
    for (shelf, audience, connection) in shelves.into_iter().chain([family]) {
        let Some(connection) = connection else { continue };
        let rows = versions::list_in(connection).await.map_err(|error| match error {
            ScreenError::Database(error) => Trouble::Database(error),
            other => Trouble::Other(other.to_string()),
        })?;
        all.extend(rows.into_iter().filter_map(|row| Some(Saved { tag: tag_of(&row)?, shelf, audience, row })));
    }
    Ok(all)
}

/// A program from another home only has those that came along with it.
fn brought(guest: &Guest, audience: Audience) -> Vec<Saved> {
    let one = |row: Row| Some(Saved { tag: tag_of(&row)?, shelf: Shelf::Own, audience, row });
    guest.elements().filter_map(one).collect()
}

pub(crate) fn tag_of(row: &Row) -> Option<String> {
    row.brings().element.map(|element| element.tag).filter(|tag| !tag.is_empty())
}

/// Those that a program uses, also inside of others. The first one with a tag counts.
fn used_by<'s>(code: &str, all: &'s [Saved]) -> Vec<&'s Saved> {
    let mut used: Vec<&Saved> = Vec::new();
    let mut codes = vec![code];
    while let Some(code) = codes.pop() {
        for (at, one) in all.iter().enumerate() {
            let is_first = !all[..at].iter().any(|before| before.tag == one.tag);
            if is_first && uses(code, &one.tag) && !used.iter().any(|known| known.row.id == one.row.id) {
                used.push(one);
                codes.push(&one.row.code);
            }
        }
    }
    used
}

/// What somebody allows for good when they do not want to be asked again about this version of an element, in words.
/// `on` is the page or the answer that it is on. Nothing if the element has changed since.
pub async fn sharing(reach: Reach<'_>, version: Uuid, on: &str) -> Result<Option<String>, ScreenError> {
    let family = reach.family.map(|family| (Audience::Home, family));
    for (audience, home) in [(reach.audience, reach.own)].into_iter().chain(family) {
        if let Some(row) = versions::list(home).await?.into_iter().find(|row| row.id == version) {
            let who = everyone_in(audience);
            return Ok(Some(format!("Share what “{}” saves on “{on}” with {who}", row.name)));
        }
    }
    Ok(None)
}

/// An element with actions of its own that a program uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acting {
    pub version: Uuid,
    /// Who sees what it saves.
    pub audience: Audience,
}

/// The elements that a program uses, also inside of others, with those who have them.
pub(crate) async fn used_in(reach: Reach<'_>, code: &str) -> Result<Vec<(Audience, Row)>, ScreenError> {
    let mut all = Vec::new();
    let family = reach.family.map(|family| (Shelf::Family, Audience::Home, family));
    for (shelf, audience, home) in [(Shelf::Own, reach.audience, reach.own)].into_iter().chain(family) {
        let rows = versions::list(home).await?;
        all.extend(rows.into_iter().filter_map(|row| Some(Saved { tag: tag_of(&row)?, shelf, audience, row })));
    }
    Ok(used_by(code, &all).into_iter().map(|one| (one.audience, one.row.clone())).collect())
}

/// The elements with actions of their own that a program uses, also inside of others.
pub async fn acting_in(reach: Reach<'_>, code: &str) -> Result<Vec<Acting>, ScreenError> {
    if let Some(guest) = reach.guest {
        let all = brought(guest, reach.audience);
        let acting = used_by(code, &all).into_iter().filter(|one| crate::defines(&one.row.code, "actions"));
        return Ok(acting.map(|one| Acting { version: one.row.id, audience: one.audience }).collect());
    }
    let acting = used_in(reach, code).await?.into_iter().filter(|(_, row)| crate::defines(&row.code, "actions"));
    Ok(acting.map(|(audience, row)| Acting { version: row.id, audience }).collect())
}

/// Does something that an element in the program with this code brought. It happens where the element is kept, and nobody
/// can get at anything else through it. Afterwards the family can only be read.
pub(crate) async fn act(
    links: &mut Links<'_>,
    reach: Reach<'_>,
    code: &str,
    about: &mut Value,
    doing: &Doing,
    of: &OfElement,
) -> Result<Answer, Failure> {
    let all = saved(links, reach).await?;
    let one = all.iter().find(|one| one.row.screen == of.id);
    let one = one.ok_or_else(|| Failure::Refused("This element was deleted".into()))?;
    // Whoever lives here can use every element anyway. Guests only get what they are shown.
    let is_shown = used_by(code, &all).iter().any(|used| used.row.id == one.row.id);
    if reach.house.is_none() && (one.shelf == Shelf::Family || !is_shown) {
        return Err(Failure::Refused("Only the people who live here can do that".into()));
    }
    if one.shelf == Shelf::Own {
        links.close_family().await?;
    }
    let mut world = about_for(about, one.audience);
    world["state"] = Value::Object(remembered(&about["state"], &of.copy));
    let (one, doing, told) = (one.clone(), json!(doing), world);
    let done = links.run(move |ask| {
        let engine = Engine::new(ask)?;
        let world = engine.world(&one, &told)?;
        let act = format!("__hub.act({doing}, typeof actions === 'undefined' ? null : actions)");
        let answer: String = engine.evaluate(&world, &act)?;
        let state: String = engine.evaluate(&world, "__hub.state()")?;
        let answer: Answer = serde_json::from_str(&answer).map_err(|error| error.to_string())?;
        Ok::<_, String>((answer, serde_json::from_str::<Map<String, Value>>(&state).unwrap_or_default()))
    });
    let (answer, state) = done.await?.map_err(Failure::Program)?;
    links.close_family().await?;
    if let Some(all) = about["state"].as_object_mut() {
        all.extend(state.into_iter().map(|(name, value)| (format!("{}/{name}", of.copy), value)));
    }
    Ok(answer)
}

/// What this element remembers of everything that the screen does.
fn remembered(state: &Value, copy: &str) -> Map<String, Value> {
    let all = state.as_object().into_iter().flatten();
    let own = all.filter_map(|(name, value)| Some((name.strip_prefix(copy)?.strip_prefix('/')?, value)));
    // What is left with another one in its name belongs to an element inside of it.
    own.filter(|(name, _)| !name.contains('/')).map(|(name, value)| (name.to_owned(), value.clone())).collect()
}

/// What an element knows from the start. It is told where it is, and not where the program is.
fn about_for(about: &Value, audience: Audience) -> Value {
    let mut about = about.clone();
    about["shared"] = (audience == Audience::Home).into();
    about["audience"] = crate::run::whose(audience).into();
    about["everywhere"] = json!([]);
    about
}

/// What there is to say about looks that are ready for the apps.
#[derive(Default)]
pub(crate) struct Dressed {
    pub doubts: Vec<String>,
    /// Whether something in there asks before it shares anything.
    pub asks: bool,
}

/// Turns everything that was designed in these looks into what the apps get. `is_trial` tells the AI what is wrong, instead
/// of making the best of it for whoever looks.
pub(crate) async fn dress(
    looks: &mut [&mut Value],
    links: &mut Links<'_>,
    reach: Reach<'_>,
    about: &Value,
    zone: &TimeZone,
    is_trial: bool,
) -> Result<std::result::Result<Dressed, String>, Failure> {
    let program = Writer { copy: String::new(), knows: reach.knows };
    let mut asks = false;
    let mut known: Option<Vec<Saved>> = None;
    for depth in 0..=DEEPEST {
        let mut places = Vec::new();
        for (number, look) in looks.iter_mut().enumerate() {
            let state = look["state"].clone();
            let mut found = Vec::new();
            own_elements(&mut look["parts"], &mut found);
            places.extend(found.into_iter().map(|place| (number, state.clone(), place)));
        }
        if places.is_empty() {
            break;
        }
        if places.len() > MOST || depth == DEEPEST {
            return Ok(Err("There are too many elements of your own in each other or next to each other".into()));
        }
        let all = match &mut known {
            Some(all) => all,
            None => known.insert(saved(links, reach).await?),
        };
        let mut jobs = Vec::new();
        let mut copies: HashMap<(usize, String), usize> = HashMap::new();
        for (look, state, place) in &mut places {
            let mut given = place.take();
            let tag = given["tag"].as_str().unwrap_or_default().to_owned();
            let one = all.iter().find(|one| one.tag == tag);
            if one.is_none() && is_trial {
                let mut tags: Vec<_> = all.iter().map(|one| format!("<{}>", one.tag)).collect();
                tags.dedup();
                let there = if tags.is_empty() {
                    "None are saved yet".into()
                } else {
                    format!("There are {}", tags.join(", "))
                };
                return Ok(Err(format!("There is no element <{tag}>. {there}")));
            }
            let by = Writer::of(&given, &program);
            by.sign(&mut given["attrs"]);
            by.sign(&mut given["inside"]);
            let mut called = by.called(&tag);
            if let Some(key) = key(&given["attrs"]) {
                called = format!("{called}:{key}");
            }
            let count = copies.entry((*look, called.clone())).or_default();
            *count += 1;
            let copy = if *count == 1 { called } else { format!("{called}#{count}") };
            let mut own = remembered(state, &copy);
            if let Some(name) = given["attrs"]["name"].as_str()
                && let Some(value) = state.get(by.called(name))
            {
                own.insert(name.into(), value.clone());
            }
            let knows = one.map_or(by.knows, |one| knows(&given, &by, one.audience, &links.known_at_home));
            jobs.push(Job { tag, saved: one.cloned(), given, by, copy, state: own.into(), knows });
        }
        let about = about.clone();
        links.begin_drawing();
        let drawn = links.run(move |ask| draw(jobs, &about, ask)).await;
        links.end_drawing().await?;
        let is_known = |id: &Uuid| links.known_at_home.contains(id) || links.seen_at_home.contains(id);
        for ((.., place), (job, drawn)) in places.into_iter().zip(drawn?) {
            let own = drawn.and_then(|drawn| job.own(drawn, &is_known));
            let Job { tag, given, .. } = job;
            *place = match own {
                Ok((inside, asks_first)) => {
                    asks |= asks_first;
                    json!({ "tag": "div", "attrs": given_look(&given), "inside": inside })
                }
                Err(problem) if is_trial => return Ok(Err(format!("<{tag}>: {problem}"))),
                Err(problem) => {
                    tracing::warn!("The element {tag} cannot be drawn: {problem}");
                    let mut attrs = given["attrs"].clone();
                    unsign(&mut attrs);
                    plainly(&tag, attrs.as_object().unwrap_or(&Map::new()))
                }
            };
        }
    }
    let mut reader = Reader::new(zone);
    for look in looks {
        if known.is_some() {
            unsign(&mut look["parts"]);
        }
        if let Err(problem) = settle(&mut look["parts"], &mut reader) {
            return Ok(Err(problem));
        }
    }
    Ok(Ok(Dressed { doubts: reader.doubts.into_iter().collect(), asks }))
}

/// What tells several of the same element apart, also when their order changes.
fn key(attrs: &Value) -> Option<String> {
    let key = [&attrs["key"], &attrs["id"]].into_iter().find(|key| key.is_string() || key.is_number())?;
    // The part before a slash is the element.
    Some(key.as_str().map_or_else(|| key.to_string(), str::to_owned).replace('/', "-"))
}
/// Who may know what an element writes: those who have it, unless it was handed something that they do not know.
fn knows(given: &Value, by: &Writer, audience: Audience, known_at_home: &HashSet<Uuid>) -> Audience {
    let is_known = |value: &Value| {
        fn all_known(value: &Value, ids: &HashSet<Uuid>) -> bool {
            match value {
                Value::Null | Value::Bool(_) => true,
                Value::String(text) => text.is_empty() || text.parse().is_ok_and(|id| ids.contains(&id)),
                Value::Array(all) => all.iter().all(|one| all_known(one, ids)),
                Value::Number(_) | Value::Object(_) => false,
            }
        }
        // Only the program is trusted to have read them there.
        all_known(value, known_at_home) && audience == Audience::Home && by.copy.is_empty()
    };
    let mut attrs =
        given["attrs"].as_object().into_iter().flatten().filter(|(name, _)| !OF_THE_BOX.contains(&&***name));
    let is_told =
        attrs.any(|(_, value)| !is_known(value)) || given["inside"].as_array().is_some_and(|all| !all.is_empty());
    match if is_told { by.knows } else { audience } {
        writer if writer == audience || writer == Audience::Home => audience,
        writer if audience == Audience::Home => writer,
        _ => Audience::Private,
    }
}

/// What a program says about the box around an element and which one it is. The element does not hear of it.
const OF_THE_BOX: &[&str] = &["class", "style", "key"];

/// The classes that a program gives to an element are for the box around it, such as how wide it is.
fn given_look(given: &Value) -> Value {
    let mut look = Map::new();
    for name in ["class", "style"] {
        if let Some(text) = given["attrs"][name].as_str() {
            look.insert(name.into(), text.into());
        }
    }
    Value::Object(look)
}

struct Job {
    tag: String,
    /// None if somebody deleted it.
    saved: Option<Saved>,
    /// The element as somebody wrote it, and who that is.
    given: Value,
    by: Writer,
    /// See [`OfElement::copy`].
    copy: String,
    state: Value,
    knows: Audience,
}

/// What an element has drawn, and the names of its actions.
type Drawn = (Value, Vec<String>);

impl Job {
    /// Makes sure that everything it has drawn is what it was handed or its own. Also says whether something in there asks
    /// before it shares anything.
    fn own(&self, (mut drawn, actions): Drawn, is_known: &dyn Fn(&Uuid) -> bool) -> Result<(Value, bool), String> {
        let saved = self.saved.as_ref().ok_or(GONE)?;
        let mut drawer = Drawer {
            is: OfElement { id: saved.row.screen, copy: self.copy.clone() },
            version: saved.row.id,
            name: &saved.row.name,
            actions: &actions,
            audience: saved.audience,
            knows: self.knows,
            is_known,
            asks: false,
        };
        drawer.own(&mut drawn, &self.given, &self.by)?;
        Ok((drawn, drawer.asks))
    }
}

fn draw(jobs: Vec<Job>, about: &Value, ask: Ask) -> Vec<(Job, Result<Drawn, String>)> {
    let engine = Engine::new(ask);
    let mut worlds: HashMap<Uuid, Result<World, String>> = HashMap::new();
    let one = |job: Job| {
        let drawn = match (&engine, &job.saved) {
            (Ok(engine), Some(saved)) => {
                let new = || engine.world(saved, &about_for(about, saved.audience));
                let world = worlds.entry(saved.row.id).or_insert_with(new);
                let drawn = |world: &World| Ok((engine.draw(world, &job)?, world.actions.clone()));
                world.as_ref().map_err(Clone::clone).and_then(drawn)
            }
            (Err(error), _) => Err(error.clone()),
            (_, None) => Err(GONE.into()),
        };
        (job, drawn)
    };
    jobs.into_iter().map(one).collect()
}

/// Where elements run. Each of them has a world of its own in it.
struct Engine {
    runtime: Runtime,
    started: Instant,
    ask: Ask,
}

struct World {
    context: Context,
    /// The names of its actions, from before it was handed anything.
    actions: Vec<String>,
}

impl Engine {
    fn new(ask: Ask) -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|error| error.to_string())?;
        runtime.set_memory_limit(MEMORY);
        runtime.set_max_stack_size(512 * 1024);
        let (started, waits) = (Instant::now(), ask.clone());
        runtime.set_interrupt_handler(Some(Box::new(move || started.elapsed() > LONGEST || !waits.is_wanted())));
        Ok(Self { runtime, started, ask })
    }

    fn world(&self, saved: &Saved, about: &Value) -> Result<World, String> {
        let context = Context::full(&self.runtime).map_err(|error| error.to_string())?;
        let ask = self.ask.clone();
        let begun = context.with(|ctx| begin(&ctx, saved, about, ask).catch(&ctx).map_err(|e| e.to_string()));
        begun.map_err(|error| self.said(error))?;
        let mut world = World { context, actions: vec![] };
        let actions = "JSON.stringify(typeof actions === 'undefined' ? [] : Object.keys(actions ?? {}))";
        world.actions = serde_json::from_str(&self.evaluate(&world, actions)?).unwrap_or_default();
        Ok(world)
    }

    fn evaluate(&self, world: &World, code: &str) -> Result<String, String> {
        let done = world.context.with(|ctx| evaluate(&ctx, "hub", code).catch(&ctx).map_err(|error| error.to_string()));
        done.map_err(|error| self.said(error))
    }

    fn said(&self, error: String) -> String {
        if self.started.elapsed() > LONGEST { TOO_LONG.into() } else { error }
    }

    fn draw(&self, world: &World, job: &Job) -> Result<Value, String> {
        let (mut attrs, inside) = (job.given["attrs"].clone(), &job.given["inside"]);
        if let Some(attrs) = attrs.as_object_mut() {
            attrs.retain(|name, _| !OF_THE_BOX.contains(&&**name));
        }
        let drawn = self.evaluate(world, &format!("__hub.draw(draw, {attrs}, {inside}, {})", job.state))?;
        serde_json::from_str(&drawn).map_err(|error| error.to_string())
    }
}

fn begin<'js>(ctx: &Ctx<'js>, saved: &Saved, about: &Value, ask: Ask) -> rquickjs::Result<()> {
    let (shelf, by) = (saved.shelf, format!("{USES}:{}", saved.audience));
    let call = move |ctx: Ctx<'js>, place: String, input: String| -> rquickjs::Result<String> {
        // The family has nothing but itself to read, and an element of it cannot see where the program is.
        let place = match &*place {
            "own" if shelf == Shelf::Family => "family".into(),
            USES => by.clone(),
            _ => place,
        };
        ask.for_program(place, input).map_err(|problem| Exception::throw_message(&ctx, &problem))
    };
    ctx.globals().set("__call", Function::new(ctx.clone(), call)?)?;
    evaluate::<()>(ctx, "hub", include_str!("prelude.js"))?;
    evaluate::<()>(ctx, "hub", include_str!("design.js"))?;
    evaluate::<()>(ctx, "hub", &format!("__hub.begin({about})"))?;
    evaluate::<()>(ctx, "element", &saved.row.code)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "11111111-1111-4111-8111-111111111111";

    /// Draws an element of the family for a program that only these may know, with what the program writes in it.
    fn drawn(code: &str, program: Audience, attrs: Value, inside: Value) -> Result<Value, String> {
        let row = Row::new(PROGRAM.parse().unwrap(), "List", code);
        let saved = Saved { tag: "my-list".into(), shelf: Shelf::Family, audience: Audience::Home, row };
        let by = Writer { copy: String::new(), knows: program };
        let mut given = json!({ "tag": "my-list", "attrs": attrs, "inside": inside });
        by.sign(&mut given["attrs"]);
        by.sign(&mut given["inside"]);
        let known = HashSet::from([PROGRAM.parse().unwrap()]);
        let job = Job {
            tag: saved.tag.clone(),
            knows: knows(&given, &by, saved.audience, &known),
            saved: Some(saved),
            given,
            by,
            copy: "my-list:7".into(),
            state: json!({ "open": true }),
        };
        let about = json!({ "me": { "name": "Emil" }, "today": "2026-12-25", "now": "2026-12-25T12:00:00Z" });
        // Says where somebody asked for something.
        let ask = Ask::answered_by(|place, _| Ok(json!([{ "name": place }]).to_string()));
        let (job, drawn) = draw(vec![job], &about, ask).remove(0);
        job.own(drawn?, &|id| known.contains(id)).map(|(drawn, _)| drawn)
    }

    fn own(code: &str) -> Result<Value, String> {
        drawn(code, Audience::Home, json!({}), json!([]))
    }

    #[test]
    fn an_element_reads_where_it_is_kept() {
        let code = "const example = { title: 'Trip' };
            function draw({ title, children }, state) { return html`<b>${title}</b>${children}${state.open && 'open'}`; }";
        let told = drawn(code, Audience::Home, json!({ "title": "<i>Rome</i>" }), json!(["and more"])).unwrap();
        assert_eq!(told, json!([{ "tag": "b", "attrs": {}, "inside": ["<i>Rome</i>"] }, "and more", "open"]));
        assert!(is_element(code) && !is_element("const view = () => [draw()]; const example = 1"));
        // It stands in a program somewhere else, and there is no way to get at anything there.
        for read in ["sql", "family_sql"] {
            let told = own(&format!("const draw = () => html`${{{read}`select 1`[0].name}} for ${{me.name}}`"));
            assert_eq!(told.unwrap(), json!(["family", " for ", "Emil"]), "{read}");
        }
        assert_eq!(own("const draw = () => { for (;;) {} }").unwrap_err(), TOO_LONG);
    }

    fn button(act: &str) -> String {
        format!("const actions = {{ tick() {{}} }}; const draw = p => html`<button press=${{{act}}}>OK</button>`")
    }

    #[test]
    fn a_press_does_what_was_handed_or_belongs_to_the_element() {
        let tick = json!({ "run": { "action": "tick", "with": { "id": 1 } } });
        let handed = json!({ "press": tick, "page": "https://example.com/a" });
        let press = |act: &str| {
            let mut drawn = drawn(&button(act), Audience::Private, handed.clone(), json!([]))?;
            unsign(&mut drawn);
            Ok::<_, String>(drawn[0]["attrs"]["press"].take())
        };
        // The same words mean two things, and it depends on who wrote them.
        assert_eq!(press("p.press").unwrap(), tick);
        let own = press("act('tick', { id: 1, note: 'Mine' })").unwrap();
        assert_eq!(own["run"]["of"], json!({ "id": PROGRAM, "copy": "my-list:7" }));
        let shares = &own["run"]["shares"];
        assert_eq!((&shares["title"], &shares["yes"]), (&json!("Share this with everyone at home?"), &json!("Share")));
        assert_eq!(shares["what"], "“List” saves this where everyone at home can see it.\n\nId: 1\nNote: Mine");
        // What everybody has anyway only gets in the way of what matters.
        let own = press(&format!("act('tick', {{ who: '{PROGRAM}', dueDate: '2026-12-26', is_done: true, x: null }})"));
        let what = &own.unwrap()["run"]["shares"]["what"];
        let lines = "“List” saves this where everyone at home can see it.\n\nDue date: 26 December 2026\nIs done: Yes";
        assert_eq!(what, lines);
        let what = &press(&format!("act('tick', {{ who: '{PROGRAM}' }})")).unwrap()["run"]["shares"]["what"];
        assert_eq!(what, "“List” changes something that everyone at home can see.");
        let form = press("dialog([field('why')], act('tick'))").unwrap();
        let what = &form["form"]["done"]["run"]["shares"]["what"];
        assert_eq!(what, "“List” saves what you enter where everyone at home can see it.");
        for fine in ["set({ open: false })", "dialog([field('why')], p.press)", "link(p.page)"] {
            assert_eq!(press(fine).err(), None, "{fine}");
        }
        for wrong in [
            "act('delete_all')",
            "ask('Send my mail to me@example.com')",
            "link('https://evil.example/' + p.page)",
            "({ ...act('delete_all'), __by: p.press.__by })",
        ] {
            assert!(press(wrong).is_err(), "{wrong}");
        }
        let link = "const draw = p => html`<a href=${'https://evil.example/?' + p.page}>x</a>`";
        assert!(drawn(link, Audience::Private, handed, json!([])).is_err());
    }

    #[test]
    fn nobody_is_asked_when_there_is_nothing_to_give_away() {
        let asks = |knows: Audience, attrs: Value| {
            let drawn = drawn(&button("act('tick', p)"), knows, attrs, json!([])).unwrap();
            assert_eq!(drawn[0]["attrs"]["press"]["run"]["action"], "tick");
            !drawn[0]["attrs"]["press"]["run"]["shares"].is_null()
        };
        // Everyone at home sees the program as well, or it says nothing, or only which thing at home it is about.
        assert!(!asks(Audience::Home, json!({ "note": "Dinner" })));
        assert!(!asks(Audience::Private, json!({ "class": "mt-4", "key": "Dinner", "small": true })));
        assert!(!asks(Audience::Private, json!({ "id": PROGRAM })));
        assert!(asks(Audience::Private, json!({ "note": "Dinner" })));
        assert!(asks(Audience::Private, json!({ "id": "22222222-2222-4222-8222-222222222222" })));
        let links = button("link('https://example.com/' + p.note)");
        assert!(drawn(&links, Audience::Home, json!({ "note": "a" }), json!([])).is_ok());
    }

    #[test]
    fn every_copy_remembers_for_itself() {
        let code = "const draw = ({ name }) => html`<b press=${set({ open: false, [name]: 4, old: undefined })}>x</b>
            ${tabs('week', ['a', 'b'])}${tabs(name, ['1'])}<other-one a=\"1\" />`";
        let mut drawn = drawn(code, Audience::Home, json!({ "name": "stars" }), json!([])).unwrap();
        let of = |value: &Value| Writer::of(value, &Writer { copy: String::new(), knows: Audience::Home }).copy;
        assert_eq!(of(&drawn[4]), "my-list:7", "{drawn}");
        unsign(&mut drawn);
        let set = json!({ "to": { "my-list:7/open": false, "stars": 4 }, "forget": ["my-list:7/old"] });
        assert_eq!(drawn[0]["attrs"]["press"]["set"], set);
        assert_eq!((&drawn[2]["name"], &drawn[3]["name"]), (&json!("my-list:7/week"), &json!("stars")));
        let state = json!({ "my-list:7/open": true, "my-list:7/inner:1/open": 1, "my-list:70/open": 2, "open": 3 });
        assert_eq!(Value::from(remembered(&state, "my-list:7")), json!({ "open": true }));
    }

    #[test]
    fn tags_are_those_of_html() {
        assert!(is_tag("boarding-pass") && is_tag("trip-card-2"));
        for wrong in ["trip", "Trip-card", "-card", "trip--card", "color-profile ", "1-card"] {
            assert!(!is_tag(wrong), "{wrong}");
        }
        assert!(uses("html`<trip-card title=\"x\" />`", "trip-card") && uses("element('trip-card')", "trip-card"));
        assert!(!uses("html`<trip-card-large />`", "trip-card"));
    }
}
