//! Elements that the AI designs itself: it can look at one before anybody else does, and save those that will be useful
//! again. See `hub-design` for what a design is, and `hub_screens::Element` for how a saved one is kept.

use base64::{Engine, prelude::BASE64_STANDARD};
use hub_protocol::{
    ai::{Area, ConversationKind, computer::Picture},
    screens::{Look, Part},
};
use hub_screens::{Change, Element, Reach, Row, Task, outline};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Map;
use uuid::Uuid;

use super::{
    Exactly, Failure, Job, Output, Place, Request, Work,
    edits::{Edit, new_parts},
    reading, screen,
    screen::Trial,
    sharing,
};
use crate::{
    backs::Back,
    books::Talk,
    presses::Presses,
    programs::{self, Eyes, Step},
};

#[derive(Deserialize, JsonSchema)]
pub struct PreviewInput {
    /// The database that sql works with, like for show.
    place: Place,
    /// The same as for show.
    code: String,
    /// For something that runs on_device: done in it one after another, as people would. You get a picture after each step.
    #[serde(default)]
    steps: Vec<Step>,
}

pub struct PreviewDesign;

impl Job for PreviewDesign {
    type Input = PreviewInput;
    const NAME: &'static str = "preview_design";
    const ABOUT: &'static str = "Shows you a picture of something you have designed with html, and nobody else sees it. \
        On the left is how it looks on a computer by day, on the right on a phone by night. Look at it the way a \
        designer would before you show a design that is new or not simple: does the eye land on what matters, is \
        everything in line, does anything break, crowd or get cut off, does what belongs together lie far apart, is \
        there something to leave out? Correct what \
        you find and then show it. Dashed boxes are ready-made parts, and photos are gray. What runs on_device runs for \
        real: you hear about its mistakes, and with steps you do in it what people will do.";

    fn title(_: &Self::Input) -> String {
        "Checking the design".into()
    }

    fn is_offered(talk: &Talk) -> bool {
        matches!(talk.shown.kind, ConversationKind::Chat | ConversationKind::Task)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let place = input.place.there(account).await?;
        work.mark(place.into()).await?;
        let home = account.space(place).await?.home;
        let viewer = screen::viewer(account).await?;
        let uses = Presses::here(work, "This");
        let reach = Reach { uses: Some(&uses), ..screen::reach_here(account, place, &home) };
        let ran = hub_screens::run(reach, &input.code, &viewer, Map::new(), Task::Try(vec![])).await?;
        let look = ran.looks.into_iter().next().unwrap_or_default();
        if look.parts.is_empty() {
            return Err(Failure(
                "It shows nothing. A program ends with what there is to see, such as [html`…`]".into(),
            ));
        }
        let drawn = attach(work, &look, &input.steps).await;
        let mut text = String::from("Nobody has seen this. ");
        text.push_str(match drawn.pictures {
            0 => NO_PICTURE,
            1 => "The picture is below.",
            _ => "The pictures are below: first how it begins, then what each step led to.",
        });
        text.push_str(&format!("\n{}{}", outline(&look), drawn.in_words()));
        text.push_str(&screen::correct(&[ran.doubts, drawn.problems].concat()));
        Ok(Output::new(text, place))
    }
}

const NO_PICTURE: &str = "There is no picture of it, only this:";

/// What came of drawing something for the AI.
#[derive(Default)]
pub struct Drawn {
    /// How many pictures there are with the result of the call.
    pub pictures: usize,
    /// What is wrong with the programs in it.
    pub problems: Vec<String>,
    /// How it went to run them.
    notes: Vec<String>,
}

impl Drawn {
    /// What is worth knowing about the programs in it, after the outline.
    pub fn in_words(&self) -> String {
        if self.notes.is_empty() { String::new() } else { format!("\n- {}\n", self.notes.join("\n- ")) }
    }
}

/// Adds a picture of what people would see to the result of the running call. There is none if nothing in it is designed,
/// or if nobody could draw it. What runs on the device is run, and `steps` are done in it.
pub async fn attach(work: &Work, look: &Look, steps: &[Step]) -> Drawn {
    let mut drawn = Drawn::default();
    if !look.parts.iter().any(is_designed) {
        return drawn;
    }
    let has_programs = !hub_screens::programs(look).is_empty();
    let eyes = eyes(work, look).await;
    let tried = work.account.hub.programs.try_out(look, steps, &eyes).await;
    if has_programs && tried.is_none() {
        drawn.notes.push("This computer has no browser to try it out with, so nobody knows whether it works".into());
    }
    let tried = tried.unwrap_or_default();
    drawn.problems = tried.problems;
    drawn.notes.extend(tried.notes);
    let (parts, shots, story) = (look.parts.clone(), tried.shots, tried.story);
    let draw = move || {
        let words = |part: &Part| outline(&Look { parts: vec![part.clone()], ..Look::default() });
        let first = hub_snapshot::picture(&parts, &words, &shots);
        let then = (!story.is_empty()).then(|| hub_snapshot::story(&story));
        first.into_iter().chain(then.flatten()).collect::<Vec<_>>()
    };
    let pictures = tokio::task::spawn_blocking(draw).await.unwrap_or_default();
    if pictures.is_empty() {
        tracing::warn!("A design could not be drawn");
    }
    drawn.pictures = pictures.len();
    let pictures = pictures.into_iter().map(|png| Picture {
        media_type: "image/png".into(),
        data: BASE64_STANDARD.encode(png),
        file: None,
    });
    work.show(|extras| extras.pictures.extend(pictures));
    drawn
}

/// Whose eyes the programs in it see the family's files with, while the AI tries them out. What it sees there it knows
/// from then on.
pub async fn eyes(work: &Work, look: &Look) -> Eyes {
    let ids: Vec<_> = hub_screens::programs(look).into_iter().flat_map(|program| program.files).collect();
    let files = &work.account.hub.files;
    let Ok(viewer) = reading::viewer(work).await else { return programs::nobody() };
    for id in ids {
        if let Ok(file) = files.file(&viewer, id).await
            && work.mark(file.space.into()).await.is_err()
        {
            return programs::nobody();
        }
    }
    programs::eyes_of(files, viewer)
}

fn is_designed(part: &Part) -> bool {
    match part {
        Part::Design(_) | Part::OnDevice(_) => true,
        Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => parts.iter().any(is_designed),
        _ => false,
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// How programs call it: small letters with a hyphen between the words, such as "two-words". An element with this
    /// tag is changed.
    tag: String,
    /// Who should have it.
    place: Place,
    /// What people call it, such as "Boarding pass". Needed for a new one.
    #[serde(default)]
    name: Option<String>,
    /// The name of an icon. Needed for a new one.
    #[serde(default)]
    icon: Option<String>,
    /// What it shows and when to use it, in one sentence. Needed for a new one.
    #[serde(default)]
    about: Option<String>,
    /// The whole program. Needed for a new one.
    #[serde(default)]
    code: Option<String>,
    /// Instead of the code, replaces parts of the program there is.
    #[serde(default)]
    edits: Vec<Edit>,
    /// Instead of the code, brings back this earlier version.
    #[serde(default)]
    go_back_to: Option<Uuid>,
    /// Actions of its own to try out one after another before it is saved, like for save_screen. All of it is undone.
    #[serde(default)]
    trials: Vec<Trial>,
    /// What is new, in one sentence.
    why: String,
}

pub struct SaveElement;

impl Job for SaveElement {
    type Input = SaveInput;
    const NAME: &'static str = "save_element";
    const ABOUT: &'static str = include_str!("element.md");
    const CHANGES: bool = true;
    const BUILDS: &[&str] = &["code", "edits"];
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn cannot_undo(_: &Work, input: &Self::Input) -> Option<String> {
        (input.place != Place::Private).then(|| screen::OF_OTHERS.into())
    }

    fn title(input: &Self::Input) -> String {
        format!("Saving the element “{}”", input.name.as_ref().unwrap_or(&input.tag))
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let details = [input.about.as_deref(), Some(&input.why)].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        let code = input.code.clone().unwrap_or_else(|| new_parts(&input.edits));
        let exactly = Exactly { details, code, ..Exactly::default() };
        let spot = input.place.find(&work.account).await?;
        let name = input.name.as_ref().unwrap_or(&input.tag);
        sharing(work, &[spot], |who| format!("Add the element “{name}” for {who}?"), exactly).await
    }

    async fn look(work: &Work, input: &Self::Input) -> Result<Option<Look>, Failure> {
        screen::sample(work, &input.place, &input.tag, input.code.clone(), &input.edits, input.go_back_to).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.place == Place::Private && account.chat().is_some() {
            return Err(Failure("From a chat you can only save elements for the whole household".into()));
        }
        let tag = input.tag.trim().trim_matches(['<', '>', '/', ' ']).to_owned();
        if !hub_screens::is_tag(&tag) {
            return Err(Failure(format!(
                "“{tag}” cannot be a tag. Use small letters with a hyphen between the words, such as two-words"
            )));
        }
        let place = input.place.find(account).await?.made(account).await?;
        let home = account.space(place).await?.home;
        let all = hub_screens::list(&home).await?;
        let before = all.iter().find(|row| tag_of(row).as_deref() == Some(&*tag));
        let code = screen::program(work, &home, &tag, before, input.code, &input.edits, input.go_back_to).await?;
        if !hub_screens::is_element(&code) {
            return Err(Failure(
                "An element is a program with draw(props, state) and const example = { … }, and without view".into(),
            ));
        }
        let known = |given: Option<String>, before: Option<&String>, what: &str| {
            let given = given.filter(|given| !given.trim().is_empty());
            given.or_else(|| before.cloned()).ok_or_else(|| Failure(format!("A new element needs {what}")))
        };
        let name = known(input.name, before.map(|row| &row.name), "a name")?;
        let icon = known(input.icon, before.map(|row| &row.icon), "an icon")?;
        let about = known(input.about, before.map(|row| &row.about), "a sentence about it")?;
        if !hub_screens::is_icon(&icon) {
            return Err(Failure(hub_screens::no_icon(&icon)));
        }
        if let Some(before) = before
            && !work.may_replace(Area::Plans)
            && !work.has_made(before.id).await?
        {
            return Err(Failure(
                "Nothing was changed. People use this element already, and nobody has asked for it. Save another one \
                 with a tag of its own"
                    .into(),
            ));
        }

        let viewer = screen::viewer(account).await?;
        let uses = Presses::trial_for(work, name.trim(), place);
        let look = async |code: &str| {
            let reach = Reach { uses: Some(&uses), ..screen::reach(account, place, &home) };
            hub_screens::run(reach, code, &viewer, Map::new(), Task::Try(vec![])).await
        };
        let reach = Reach { uses: Some(&uses), ..screen::reach(account, place, &home) };
        let attempts = input.trials.iter().map(Trial::attempt).collect();
        let mut ran = screen::tried(work, reach, &tag, &code, attempts).await?;
        if let Some(element) = &mut ran.brings.element {
            element.tag.clone_from(&tag);
        }
        let change = Change {
            screen: before.map_or_else(Uuid::now_v7, |row| row.screen),
            name: name.trim(),
            icon: &icon,
            about: &about,
            code: &code,
            why: &input.why,
            brings: Some(&ran.brings),
            by: screen::maker(account),
            from_hub: false,
        };
        let version = hub_screens::save(&home, &change).await?;
        screen::keep_draft(work, &tag, None);
        work.can_go_back(Back::Screen { place, version }, vec![]).await?;

        let mut text = format!("Saved. Every program and answer can use it now: {}", call(&tag, &ran.brings.element));
        if let Some(look) = ran.looks.first() {
            let mut drawn = attach(work, look, &[]).await;
            text.push_str("\n\nWith its example it shows ");
            text.push_str(if drawn.pictures > 0 { "what is on the picture below:\n" } else { "this:\n" });
            text.push_str(&outline(look));
            text.push_str(&drawn.in_words());
            ran.doubts.append(&mut drawn.problems);
        }
        for (trial, look) in input.trials.iter().zip(ran.looks.iter().skip(1)) {
            text.push_str(&format!("\nAfter trying {} (undone now):\n{}", trial.action, outline(look)));
        }
        text.push_str(&screen::correct(&ran.doubts));
        if before.is_some() {
            for row in all.iter().filter(|row| hub_screens::uses(&row.code, &tag)) {
                let problems = match look(&row.code).await {
                    Ok(ran) => ran.doubts,
                    Err(problem) => vec![problem.to_string()],
                };
                let problems = if problems.is_empty() { "works as before".into() } else { problems.join(". ") };
                text.push_str(&format!("\n“{}” uses it: {problems}", row.name));
            }
        }
        Ok(Output::new(text, place))
    }
}

pub fn tag_of(row: &Row) -> Option<String> {
    row.brings().element.map(|element| element.tag).filter(|tag| !tag.is_empty())
}

/// How a program writes it, with everything that it can be given.
fn call(tag: &str, element: &Option<Element>) -> String {
    let given = element.iter().flat_map(|element| element.example.keys()).map(|name| format!(" {name}=${{…}}"));
    format!("<{tag}{} />", given.collect::<String>())
}

/// All of them in one database, for the AI.
pub async fn known(home: &hub_home::Home) -> Vec<String> {
    let all = hub_screens::list(home).await.unwrap_or_default();
    let line = |row: Row| Some(format!("- {}: {}", call(&tag_of(&row)?, &row.brings().element), row.about));
    all.into_iter().filter_map(line).collect()
}
