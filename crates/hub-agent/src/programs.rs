//! Programs of the AI that run on the device of whoever looks, see `hub-sealed`. Here, the hub runs one itself, in a browser
//! that nobody sees: so that the AI can try out what it has written, and for devices that can only show a picture of it.
//! Photos and files of the family only come to a program with the eyes of somebody: whoever the AI works for, or whoever
//! wants the picture.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::future::BoxFuture;
use hub_browser::{BrowserError, Browsers, Files, Key, MouseButton, Press, Sealed, Size};
use hub_libraries::Libraries;
use hub_protocol::screens::{Look, OnDevice, ShowProgram};
use hub_sealed::{Begin, FILES, LETTERS, LIBRARIES, Said, Tell, Theme};
use hub_snapshot::{Shot, Shots, Side, is_empty};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use tokio::{
    sync::{Semaphore, mpsc},
    time::{Instant, timeout, timeout_at},
};
use uuid::Uuid;

/// Something somebody would do in a program.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Clicks what says this, such as Start.
    Click(String),
    /// Clicks there, in points from the top left of the program.
    ClickAt([f32; 2]),
    /// Presses there, moves to the end and lets go.
    Drag { from: [f32; 2], to: [f32; 2] },
    /// Holds down a key: ArrowLeft, Space, Enter, a or Control+z.
    Key {
        key: String,
        /// How long. A short press when left out.
        #[serde(default)]
        seconds: f32,
    },
    /// Writes into the field that was clicked before.
    Type(String),
    /// Seconds.
    Wait(f32),
}

impl Step {
    fn in_words(&self) -> String {
        match self {
            Self::Click(words) => format!("Clicked “{words}”"),
            Self::ClickAt([x, y]) => format!("Clicked at {x}, {y}"),
            Self::Drag { from: [a, b], to: [c, d] } => format!("Dragged from {a}, {b} to {c}, {d}"),
            Self::Key { key, seconds } if *seconds > 0. => format!("Held {key} for {seconds} s"),
            Self::Key { key, .. } => format!("Pressed {key}"),
            Self::Type(text) => format!("Typed “{text}”"),
            Self::Wait(seconds) => format!("Waited {seconds} s"),
        }
    }
}

/// More of them would be a picture that nobody can read.
const MOST_STEPS: usize = 12;
/// A program has begun by then, or it never does. A hub without a graphics card takes its time with 3D.
const BEGINS: Duration = Duration::from_secs(15);
/// Everything that comes in when it begins has come to rest by then.
const COMES_TO_REST: Duration = Duration::from_millis(900);
/// To see something of what a step has done.
const AFTER_STEP: Duration = Duration::from_millis(350);
/// Until a page has drawn itself in a new size.
const FITS: Duration = Duration::from_millis(150);
/// A program that takes longer to answer than this doesn't answer.
const ANSWERS: Duration = Duration::from_secs(12);
/// Longer than any try with all of its steps.
const LONGEST: Duration = Duration::from_secs(120);
/// So many mistakes are enough to find out what is wrong, and so many lines to know what it says.
const MOST_TOLD: usize = 6;
/// Each of them takes a moment, and an answer rarely has more than one.
const MOST_PROGRAMS: usize = 3;
/// How many pixels there are for a point on the pictures for the AI.
const SCALE: f32 = 1.5;
/// How many the programs draw themselves with, because a picture that is made larger afterwards is blurred.
const SHARP: f32 = 1.5;
/// How tall one is until it has said so.
const USUAL_HEIGHT: f32 = 180.;

/// What came of it when the hub ran the programs that somebody would see.
#[derive(Debug, Default)]
pub struct Tried {
    pub shots: Shots,
    /// What was seen after each step.
    pub story: Vec<(String, Shot)>,
    /// What has to be corrected.
    pub problems: Vec<String>,
    /// What else there is to know about how it went.
    pub notes: Vec<String>,
}

/// Brings a photo or a file for a program, if whoever would see it may.
pub type Eyes = Arc<dyn Fn(Uuid) -> BoxFuture<'static, Option<Vec<u8>>> + Send + Sync>;

/// The eyes of this person or group.
pub fn eyes_of(files: &hub_files::Files, viewer: hub_files::Viewer) -> Eyes {
    let files = files.clone();
    Arc::new(move |id| {
        let (files, viewer) = (files.clone(), viewer.clone());
        Box::pin(async move {
            let file = files.for_program(&viewer, id).await;
            file.inspect_err(|error| tracing::debug!(%error, "a program gets no file")).ok()
        })
    })
}

/// Eyes that see no file.
pub fn nobody() -> Eyes {
    Arc::new(|_| Box::pin(async { None }))
}

/// Where the hub runs them.
pub struct Programs {
    browsers: Browsers,
    libraries: Libraries,
    /// A browser with many programs is slow, and what a slow one shows isn't what people see.
    turns: Semaphore,
    /// The newest programs that worked.
    fine: Mutex<VecDeque<blake3::Hash>>,
}

impl Programs {
    pub fn new(browsers: Browsers, libraries: Libraries) -> Self {
        Self { browsers: browsers.sharp(SHARP), libraries, turns: Semaphore::new(2), fine: Mutex::default() }
    }

    /// Says to every program in it where its libraries are, of those that the hub has.
    pub async fn bring_libraries(&self, look: &mut Look) {
        hub_screens::bring_libraries(&self.libraries, look).await;
    }

    /// Gets what a program imports. This is the only place where the hub downloads something for a program, and only while
    /// the AI writes it.
    async fn get_libraries(&self, program: &OnDevice) -> Result<BTreeMap<String, String>, String> {
        let about = self.libraries.get(&program.page).await.map_err(|error| error.to_string())?;
        if !about.versions.is_empty() {
            tracing::info!(versions = ?about.versions, "a program uses libraries");
        }
        Ok(about.places)
    }

    /// Runs what somebody would see, the way people see it by day and by night, and then does these steps in the first
    /// program. None if there is nothing to run, or no browser to run it with.
    pub async fn try_out(&self, look: &Look, steps: &[Step], eyes: &Eyes) -> Option<Tried> {
        let mut programs = hub_screens::programs(look);
        let mut tried = Tried::default();
        for program in &mut programs {
            match self.get_libraries(program).await {
                Ok(places) => program.libraries = places,
                Err(problem) => tried.problems.push(problem),
            }
        }
        if !tried.problems.is_empty() {
            return Some(tried);
        }
        if programs.is_empty() || !Browsers::is_there() {
            return None;
        }
        for (number, program) in programs.iter().take(MOST_PROGRAMS).enumerate() {
            let _turn = self.turns.acquire().await.ok()?;
            let steps = if number == 0 { steps } else { &[] };
            let sides =
                tokio::join!(self.run(program, Side::Day, steps, eyes), self.run(program, Side::Night, &[], eyes));
            let mut is_fine = true;
            for (side, seen) in Side::BOTH.into_iter().zip([sides.0, sides.1]) {
                match seen {
                    Ok(seen) => {
                        is_fine &= seen.problems.is_empty();
                        tried.add(program, side, seen);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a program could not be tried out");
                        return None;
                    }
                }
            }
            if is_fine {
                self.note_fine(program);
            }
        }
        Some(tried)
    }

    /// What is wrong with programs that nobody has tried out yet. It is about as fast as opening a page.
    pub async fn mistakes(&self, look: &Look, eyes: &Eyes) -> Vec<String> {
        let programs = hub_screens::programs(look);
        let new = programs.into_iter().filter(|program| !self.is_fine(program)).take(MOST_PROGRAMS);
        let mut problems = vec![];
        for mut program in new {
            match self.get_libraries(&program).await {
                Ok(places) => program.libraries = places,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            }
            if !Browsers::is_there() {
                continue;
            }
            let Ok(_turn) = self.turns.acquire().await else { break };
            match self.run(&program, Side::Day, &[], eyes).await {
                Ok(seen) if seen.problems.is_empty() => self.note_fine(&program),
                Ok(seen) => problems.extend(seen.problems),
                Err(error) => tracing::warn!(%error, "a program could not be tried out"),
            }
        }
        problems.dedup();
        if !problems.is_empty() {
            tracing::info!(?problems, "a program has mistakes, and nobody sees it");
        }
        problems
    }

    fn is_fine(&self, program: &OnDevice) -> bool {
        let fine = self.fine.lock().unwrap_or_else(PoisonError::into_inner);
        fine.contains(&blake3::hash(program.page.as_bytes()))
    }

    fn note_fine(&self, program: &OnDevice) {
        const MOST: usize = 200;
        let mut fine = self.fine.lock().unwrap_or_else(PoisonError::into_inner);
        fine.push_front(blake3::hash(program.page.as_bytes()));
        fine.truncate(MOST);
    }

    async fn run(&self, program: &OnDevice, side: Side, steps: &[Step], eyes: &Eyes) -> Result<Seen, BrowserError> {
        let width = side.width();
        let height = match (program.ratio, program.height) {
            (Some(ratio), _) => width / ratio.clamp(0.3, 5.),
            (None, Some(height)) => height,
            (None, None) => USUAL_HEIGHT,
        };
        let size = page_size(width, height, side == Side::Night);
        let run = self.start(program, size, Theme::new(&side.scheme(), hub_design::BODY, false), eyes).await?;
        timeout(LONGEST, run.all(steps)).await.map_err(|_| BrowserError::Gone)?
    }

    /// What somebody would see of it, for a device that can't run it.
    pub async fn picture(&self, wanted: &ShowProgram, eyes: &Eyes) -> Result<Vec<u8>, BrowserError> {
        let Ok(_turn) = self.turns.acquire().await else { return Err(BrowserError::Gone) };
        let theme = serde_json::from_value(wanted.theme.clone()).unwrap_or_default();
        let is_phone = wanted.width < 500.;
        let size = page_size(wanted.width.clamp(100., 2000.), wanted.height.clamp(40., 2000.), is_phone);
        let mut run = self.start(&wanted.program, size, theme, eyes).await?;
        let taken = async {
            if !run.begins().await {
                return Err(BrowserError::Page("it never begins".into()));
            }
            run.go_on(COMES_TO_REST).await;
            run.picture(wanted.scale.clamp(1., 3.)).await
        };
        timeout(LONGEST, taken).await.map_err(|_| BrowserError::Gone)?
    }

    async fn start(&self, program: &OnDevice, size: Size, theme: Theme, eyes: &Eyes) -> Result<Run, BrowserError> {
        let begin = Begin {
            page: program.page.clone(),
            data: read(&program.data),
            kept: read(&program.kept),
            acts: program.acts.iter().map(|act| act.name.clone()).collect(),
            theme,
            libraries: program.libraries.clone(),
            files: program.files.iter().map(Uuid::to_string).collect(),
            is_tall: program.ratio.is_none() && program.height.is_none(),
        };
        let (sealed, said) = self.browsers.seal(&begin, size, self.files_for(program, eyes)).await?;
        Ok(Run { sealed, said, size, seen: Seen::default() })
    }

    /// Everything that a program may load, if these eyes may see it.
    fn files_for(&self, program: &OnDevice, eyes: &Eyes) -> Files {
        let (libraries, given, eyes) = (self.libraries.clone(), program.files.clone(), eyes.clone());
        Arc::new(move |address| {
            let (libraries, eyes) = (libraries.clone(), eyes.clone());
            let id = address.strip_prefix(FILES).and_then(|id| id.parse().ok()).filter(|id| given.contains(id));
            Box::pin(async move {
                if let Some(id) = id {
                    return eyes(id).await;
                }
                if let Some(font) = address.strip_prefix(LETTERS) {
                    return hub_snapshot::font(font).map(<[u8]>::to_vec);
                }
                let (bundle, file) = address.strip_prefix(LIBRARIES)?.split_once('/')?;
                libraries.file(bundle, file).await.ok().flatten().map(String::into_bytes)
            })
        })
    }
}

impl Tried {
    fn add(&mut self, program: &OnDevice, side: Side, seen: Seen) {
        let place = if side == Side::Day { "On a computer" } else { "On a phone" };
        for problem in seen.problems {
            // What happens on one side mostly happens on the other one, too.
            if !self.problems.iter().any(|known| known.ends_with(&problem)) {
                self.problems.push(if side == Side::Day { problem } else { format!("{place}: {problem}") });
            }
        }
        if side == Side::Day {
            self.notes.extend(seen.notes);
            self.story.extend(seen.story);
        }
        if let Some(shot) = seen.shot {
            self.shots.insert((program.id.clone(), side), shot);
        }
    }
}

/// How one program went.
#[derive(Default)]
struct Seen {
    shot: Option<Shot>,
    story: Vec<(String, Shot)>,
    problems: Vec<String>,
    notes: Vec<String>,
}

struct Run {
    sealed: Sealed,
    said: mpsc::Receiver<Said>,
    size: Size,
    seen: Seen,
}

impl Run {
    async fn all(mut self, steps: &[Step]) -> Result<Seen, BrowserError> {
        if !self.begins().await {
            self.problem("It never begins. Something in it goes on without an end, such as a loop".into());
            return Ok(self.seen);
        }
        self.go_on(COMES_TO_REST).await;
        if !self.answers().await {
            return Ok(self.seen);
        }
        let first = self.shot().await?;
        if is_empty(&first.png) {
            self.problem("There is nothing to see in it, only one color".into());
        }
        let (wider, taller) = self.sealed.too_large().await?;
        if wider > 1. {
            self.problem(format!("It is {wider} points wider than its place, and that is cut off"));
        }
        if taller > 1. {
            self.problem(format!("It is {taller} points taller than its place, and that is cut off"));
        }
        if steps.is_empty() {
            let moves = self.shot().await?.png != first.png;
            self.note(if moves { "It moves by itself" } else { "Nothing in it moves by itself" }.into());
        }
        self.seen.shot = Some(first);
        for step in steps.iter().take(MOST_STEPS) {
            let words = match self.does(step).await? {
                Ok(()) => step.in_words(),
                Err(problem) => {
                    self.problem(problem);
                    break;
                }
            };
            self.go_on(AFTER_STEP).await;
            if !self.answers().await {
                break;
            }
            let shot = self.shot().await?;
            self.seen.story.push((words, shot));
        }
        Ok(self.seen)
    }

    async fn begins(&mut self) -> bool {
        let end = Instant::now() + BEGINS;
        while let Ok(Some(said)) = timeout_at(end, self.said.recv()).await {
            if said == Said::Ready {
                return true;
            }
            self.hear(said);
        }
        false
    }

    /// Lets it go on for a while, and gives it the room that it asks for.
    async fn go_on(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while let Ok(Some(said)) = timeout_at(end, self.said.recv()).await {
            self.hear(said);
        }
    }

    /// False if it doesn't answer any more, which is a mistake in it.
    async fn answers(&mut self) -> bool {
        let (asked, end) = (self.sealed.ask(), Instant::now() + ANSWERS);
        while let Ok(Some(said)) = timeout_at(end, self.said.recv()).await {
            if matches!(said, Said::Here { number } if number == asked) {
                return true;
            }
            self.hear(said);
        }
        self.problem("It stopped responding. Something in it goes on without an end, or takes far too long".into());
        false
    }

    async fn shot(&mut self) -> Result<Shot, BrowserError> {
        let png = self.picture(SCALE).await?;
        Ok(Shot { png, height: self.size.height as f32 })
    }

    /// `scale` is how many pixels there are for a point.
    async fn picture(&mut self, scale: f32) -> Result<Vec<u8>, BrowserError> {
        if self.sealed.view().size() != self.size {
            self.sealed.resize(self.size).await?;
            self.go_on(FITS).await;
        }
        self.sealed.picture(scale / SHARP).await
    }

    /// What is wrong if it can't be done.
    async fn does(&mut self, step: &Step) -> Result<Result<(), String>, BrowserError> {
        let view = self.sealed.view().clone();
        let left = MouseButton::Left;
        match step {
            Step::Click(words) => {
                let Some(at) = self.sealed.find(words).await? else {
                    return Ok(Err(format!("Nothing in it says “{words}”, so it could not be clicked")));
                };
                self.click(at).await;
            }
            Step::ClickAt([x, y]) => self.click((*x, *y)).await,
            Step::Drag { from, to } => {
                const PARTS: usize = 12;
                view.point((*from).into(), false);
                view.press_with(left, Press::Down, (*from).into(), 1);
                for part in 1..=PARTS {
                    self.go_on(Duration::from_millis(25)).await;
                    let share = part as f32 / PARTS as f32;
                    let between = |axis: usize| from[axis] + (to[axis] - from[axis]) * share;
                    view.point((between(0), between(1)), true);
                }
                view.press_with(left, Press::Up, (*to).into(), 1);
            }
            Step::Key { key, seconds } => {
                let Some(key) = Key::read(key) else {
                    return Ok(Err(format!("There is no key “{key}”")));
                };
                view.press_key(&key, Press::Down);
                let until = Instant::now() + Duration::from_secs_f32(seconds.clamp(0.05, 10.));
                while Instant::now() < until {
                    self.go_on(Duration::from_millis(50).min(until - Instant::now())).await;
                    // A key that is held down says so again and again.
                    if Instant::now() < until {
                        view.keep_down(&key);
                    }
                }
                view.press_key(&key, Press::Up);
            }
            Step::Type(text) => view.write(text),
            Step::Wait(seconds) => self.go_on(Duration::from_secs_f32(seconds.clamp(0., 10.))).await,
        }
        Ok(Ok(()))
    }

    async fn click(&mut self, at: (f32, f32)) {
        let view = self.sealed.view().clone();
        view.point(at, false);
        view.press_with(MouseButton::Left, Press::Down, at, 1);
        self.go_on(Duration::from_millis(60)).await;
        view.press_with(MouseButton::Left, Press::Up, at, 1);
    }

    fn hear(&mut self, said: Said) {
        match said {
            Said::Act { number, name, values } => {
                let with = if values.is_empty() { String::new() } else { format!(" with {}", Value::Object(values)) };
                self.note(format!("It used {name}{with}. Here, nothing came of it"));
                self.sealed.tell(&Tell::Done { number, ok: true, said: None });
            }
            Said::Broke { problem } => self.problem(problem),
            Said::Note { text } => match text.strip_prefix("Error: ") {
                Some(problem) => self.problem(problem.into()),
                None => self.note(format!("It says: {text}")),
            },
            Said::Tall { height } => self.size.height = height.clamp(1., 2400.).ceil() as u32,
            Said::Keep { .. } | Said::Ready | Said::Here { .. } | Said::Under(_) => {}
        }
    }

    fn problem(&mut self, problem: String) {
        add(&mut self.seen.problems, problem);
    }

    fn note(&mut self, note: String) {
        add(&mut self.seen.notes, note);
    }
}

fn add(all: &mut Vec<String>, one: String) {
    if all.len() < MOST_TOLD && !all.contains(&one) {
        all.push(one);
    }
}

fn page_size(width: f32, height: f32, is_phone: bool) -> Size {
    Size { width: width.round() as u32, height: height.round().max(1.) as u32, is_phone }
}

/// Something that isn't JSON is nothing.
fn read(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use hub_browser::Reach;
    use hub_protocol::screens::{Act, NamedAct, Part};
    use serde_json::Map;
    use sqlx::PgPool;

    use super::*;

    /// None where there is no browser.
    fn programs() -> Option<(Programs, tempfile::TempDir)> {
        let folder = tempfile::tempdir().unwrap();
        let browsers = Browsers::new(folder.path().into(), Reach::PUBLIC);
        // Nothing here imports something, so nobody asks the database.
        let database = PgPool::connect_lazy("postgres://nobody@localhost/nothing").unwrap();
        let libraries = Libraries::without_tables(database, folder.path().into());
        Browsers::is_there().then(|| (Programs::new(browsers, libraries), folder))
    }

    fn look(script: &str) -> Look {
        let program = OnDevice {
            id: "it".into(),
            page: format!("<script type=\"module\">{script}</script>"),
            acts: vec![NamedAct { name: "save".into(), act: Act::Set { to: Map::new(), forget: vec![] } }],
            ratio: Some(1.6),
            ..OnDevice::default()
        };
        Look { parts: vec![Part::OnDevice(Box::new(program))], ..Look::default() }
    }

    /// `KEEP=folder` keeps the pictures, to look at them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_is_tried_out_before_anybody_sees_it() {
        let Some((programs, _folder)) = programs() else { return };
        let game = "
            let points = 0;
            hub.box.innerHTML = '<button style=\"margin:40px\">Start</button><p style=\"margin:40px\">Ready</p>';
            const words = hub.box.querySelector('p');
            hub.box.querySelector('button').onclick = () => { words.textContent = 'Runs'; };
            addEventListener('keydown', event => {
                if (event.key === 'ArrowRight') words.textContent = `${points += 1} points`;
                if (event.key === 'Enter') hub.act.save({ points }).then(() => missing.word);
            });";
        let steps = [
            Step::Click("start".into()),
            Step::Key { key: "ArrowRight".into(), seconds: 0.3 },
            Step::Key { key: "Enter".into(), seconds: 0. },
        ];
        let tried = programs.try_out(&look(game), &steps, &nobody()).await.unwrap();
        if let Ok(folder) = std::env::var("KEEP") {
            std::fs::write(format!("{folder}/story.png"), hub_snapshot::story(&tried.story).unwrap()).unwrap();
        }
        let pictures: Vec<_> = tried.story.iter().map(|(_, shot)| &shot.png).collect();
        assert!(pictures.len() == 3 && pictures[0] != pictures[1], "{:?}", tried.notes);
        assert!(tried.notes.iter().any(|note| note.starts_with("It used save with {\"points\":")), "{:?}", tried.notes);
        assert!(matches!(&tried.problems[..], [one] if one.contains("missing is not defined")), "{:?}", tried.problems);
        assert_eq!(tried.shots.len(), 2);
    }

    /// Runs `PROGRAM`, a file with an [`OnDevice`] and `steps` as JSON, and puts pictures of it into the folder `KEEP`. Its
    /// libraries are kept in the empty database `DATABASE_URL`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a program, a database, and the internet"]
    async fn a_program_from_a_file() {
        let folder = std::env::temp_dir().join("hub-programs-test");
        let database = PgPool::connect(&std::env::var("DATABASE_URL").unwrap()).await.unwrap();
        let libraries = Libraries::open(database, folder.clone()).await.unwrap();
        let programs = Programs::new(Browsers::new(folder, Reach::PUBLIC), libraries);
        let file = std::fs::read(std::env::var("PROGRAM").unwrap()).unwrap();
        let mut file: Value = serde_json::from_slice(&file).unwrap();
        let steps: Vec<Step> = serde_json::from_value(file["steps"].take()).unwrap_or_default();
        let program: OnDevice = serde_json::from_value(file).unwrap();
        let look = Look { parts: vec![Part::OnDevice(Box::new(program))], ..Look::default() };
        let begins = Instant::now();
        let tried = programs.try_out(&look, &steps, &nobody()).await.unwrap();
        println!("{:?}\nProblems: {:#?}\nNotes: {:#?}", begins.elapsed(), tried.problems, tried.notes);
        let folder = std::env::var("KEEP").unwrap();
        let first = hub_snapshot::picture(&look.parts, &|_| String::new(), &tried.shots);
        std::fs::write(format!("{folder}/first.png"), first.unwrap_or_default()).unwrap();
        std::fs::write(format!("{folder}/story.png"), hub_snapshot::story(&tried.story).unwrap_or_default()).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_only_gets_the_files_it_was_given() {
        let Some((programs, _folder)) = programs() else { return };
        let (given, other) = (Uuid::now_v7(), Uuid::now_v7());
        let mut look = look(&format!(
            "const [mine] = hub.files;
             const read = async address => (await fetch(address)).text();
             hub.box.textContent = await read(mine);
             const other = await read(mine.replace('{given}', '{other}')).catch(() => 'refused');
             console.log(`${{hub.box.textContent}} ${{other}}`);"
        ));
        let Part::OnDevice(program) = &mut look.parts[0] else { unreachable!() };
        program.files = vec![given];
        // Whoever looks may see both.
        let eyes: Eyes = Arc::new(|_| Box::pin(async { Some(b"what is in it".to_vec()) }));
        let tried = programs.try_out(&look, &[], &eyes).await.unwrap();
        assert!(
            tried.notes.contains(&"It says: what is in it refused".into()),
            "{:?} {:?}",
            tried.notes,
            tried.problems
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_that_cannot_run_it_gets_a_picture() {
        let Some((programs, _folder)) = programs() else { return };
        let mut program = hub_screens::programs(&look("hub.box.innerHTML = '<div style=\"height:300px\">Hi</div>'"));
        let program = OnDevice { ratio: None, ..program.remove(0) };
        let theme = Theme::new(&Side::Night.scheme(), 14., true);
        let theme = serde_json::to_value(theme).unwrap();
        let wanted = ShowProgram { program, width: 320., height: 100., scale: 2., theme };
        let picture = programs.picture(&wanted, &nobody()).await.unwrap();
        // A PNG begins with its size.
        let side = |at: usize| u32::from_be_bytes(picture[at..at + 4].try_into().unwrap());
        assert_eq!((side(16), side(20)), (640, 600));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mistakes_are_found() {
        let Some((programs, _folder)) = programs() else { return };
        for (script, problem) in [
            ("for (;;) {}", "never begins"),
            ("setTimeout(() => { for (;;) {} }, 200)", "stopped responding"),
            ("hub.data.list.length", "TypeError"),
            ("fetch('https://example.com')", "is not allowed"),
            ("hub.box.innerHTML = '<div style=\"width:3000px\">Wide</div>'", "wider than its place"),
            ("", "only one color"),
        ] {
            let problems = programs.mistakes(&look(script), &nobody()).await;
            assert!(problems.iter().any(|one| one.contains(problem)), "{script}: {problems:?}");
        }
        let fine = look("hub.box.textContent = 'Hello'");
        assert_eq!(programs.mistakes(&fine, &nobody()).await, Vec::<String>::new());
        assert!(programs.is_fine(&hub_screens::programs(&fine)[0]));
    }
}
