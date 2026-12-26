//! One conversation, from the first word to what the AI is doing right now. It draws its rows, and a
//! [`Timeline`](crate::timeline::Timeline) puts them in place.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use gpui_kit::base::motion::{MotionReveal, transition};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, ElementId, Entity, EventEmitter, ObjectFit, SharedString, Stateful,
    Subscription, Task, Transformation, Window, div, img, percentage, px, svg,
};
use hub_app::{
    AI_MODELS, Account, Loaded, changed_things, failure, go_to_part, go_to_screen_called, kept, online, show,
    words::many,
};
use hub_client::{
    Session,
    protocol::{
        access::Saved,
        ai::{
            AiEvent, Answer, Begun, Call, ChatAnswer, ChatStep, Content, Conversation, ConversationChange,
            ConversationKind, ConversationState, LIMIT_REACHED, NewMessage, RunsOn, SignIn, TheirPart, Viewers,
            WaitsFor, is_signed_out_of,
        },
        connectors::Form,
        projects::Project,
        screens::{Look, Touch},
    },
};
use hub_connectors_ui::{Answered, Questions, sentence, sign_in_again};
use hub_elements_ui::{Live, Pressed, Program, Room, ready, with_figures};
use hub_files_ui::open_by_id;
use hub_papers_ui::Suggestions;
use hub_ui::{
    ActiveStyle, Button, DetailRows, Icon, Kind, Notice, Scrolls, Style, StyledText, Tone, high, in_message,
    motion::{Moves as _, ROOM},
    paper, smooth,
};
use hub_views::conversation::{
    Built, Changed, Doing, Effect, Row, Said, Shown, Step, StepKind, StepState, Talk, Turn,
    acts::{self as did, Headline},
    awaited,
    code::{Code, Given},
    computers_of, is_browsing,
    made::{in_full, in_short, read_elsewhere, sent_in_full},
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    acts::{self, Stills},
    assistant::Assistant,
    bubble::{self, Side},
    changes::{self, Card, Lines, Resizes},
    code, exactly, hands,
    how::How,
    look,
    model_input::Of,
    motion::{FOLDING, appear},
    page::thing_of,
    places::{self, with_places},
    planned::{Planned, PlannedEvent},
    saved::{self, SavedCard},
    setup::{LIMITS, OWN_MODELS},
    signs::{icon_of, picture},
    take_over, terminal,
    watch::{self, Watch},
    who_sees::who_sees,
    workplace::{Workplace, Workplaces},
    written::Writings,
};

/// As wide as lines can be and still be easy to read.
pub const WIDTH: f32 = 744.;

/// How long a place that was found is lit up.
const SHINING: Duration = Duration::from_millis(1600);

/// An answer of the AI in a chat between people. It is drawn like every other one, and only gets what is behind it from
/// another place.
pub struct InChat {
    pub chat: Uuid,
    /// It is the AI of this home. What is behind the answers of another one stays on the hub of its home.
    pub is_ours: bool,
    /// Says something in the chat, for whoever presses a button.
    pub ask: Rc<dyn Fn(String, &mut App)>,
}

/// What went into a step in a chat, and what came out.
enum Behind {
    Loading,
    Known(ChatStep),
    /// Only for those who are at home where the AI is, and who were in the chat from the beginning.
    OutOfReach,
}

/// The input and output of a step, in the colors of their languages.
struct Written {
    given: Given,
    output: Option<Code>,
    /// What the output was made of.
    came: Arc<str>,
}

const SAYS_COPIED: Duration = Duration::from_secs(2);
/// With this, the assistant asks for a yes to one step on the web page that it has open.
const CONFIRMS: &str = "browser_confirm";

#[derive(Debug, Clone, PartialEq)]
enum Copied {
    Answer(usize),
    /// Of the step with this call.
    Output(Arc<str>),
}

pub struct Transcript {
    within: Option<InChat>,
    /// The steps that somebody looked into, by their calls. Only [`InChat`], where answers come without them.
    behind: HashMap<Arc<str>, Behind>,
    /// What people said after everything here, when that is in another place.
    said_after: Option<SharedString>,
    /// None until the hub has given the conversation one.
    pub id: Option<Uuid>,
    talk: Loaded<Talk>,
    /// What was said before it had an id.
    later: Vec<NewMessage>,
    /// How often it is being loaded right now, and what came since the first of them began.
    loads: usize,
    since: Vec<AiEvent>,
    rows: Vec<Row>,
    /// When each of them came.
    dates: Vec<Timestamp>,
    /// When rows appeared that were not there from the beginning.
    born: HashMap<usize, Instant>,
    texts: HashMap<usize, Entity<TextViewState>>,
    /// Where the AI works. Its answers lead to the files in there.
    folder: Option<Arc<Workplace>>,
    _knows: Option<Subscription>,
    writings: Writings,
    /// The pieces of answers that were in view, by the calls that made them.
    pieces: HashMap<Arc<str>, Entity<Live>>,
    /// The letters that were in view, by the calls that read them.
    letters: HashMap<Arc<str>, Entity<Suggestions>>,
    /// The changes that the AI shows before it makes them, for as long as nobody has answered.
    planned: HashMap<Uuid, Entity<Planned>>,
    /// What connectors want to know, with what somebody has filled in so far.
    questions: HashMap<Uuid, Entity<Questions>>,
    /// What the AI wants to add looks like, by the calls that wait for a yes.
    samples: HashMap<Uuid, Entity<Live>>,
    /// How the answers came about that somebody looked into.
    hows: HashMap<usize, Entity<How>>,
    /// What the AI did to files, by the number of its row.
    changes: HashMap<CardKey, (Arc<Changed>, Entity<Card>)>,
    /// What it saved in the hub, by the number of its row.
    saved: HashMap<usize, Entity<SavedCard>>,
    /// The same for the steps that somebody looked into, and what the AI looked at there.
    lines: HashMap<Arc<str>, Rc<[(SharedString, Option<Lines>)]>>,
    /// What went into the steps that were opened, and what came out.
    written: HashMap<Arc<str>, Rc<Written>>,
    /// What the web pages looked like that steps opened.
    stills: Entity<Stills>,
    opened: HashSet<Fold>,
    /// The row that is opening or closing, and since when.
    folding: Option<(usize, Instant)>,
    /// The answer or the output that was copied last.
    copied: Option<(Copied, Instant)>,
    /// Something that was found and should come into view once it is loaded.
    wanted: Option<Uuid>,
    /// The row that was found, lit up for a moment.
    shining: Option<(usize, Instant)>,
    /// Said in the conversation itself, such as that a message did not get to the hub.
    trouble: Option<SharedString>,
    /// The browser of the assistant, as long as it uses it.
    watch: Option<Entity<Watch>>,
    /// Counts the seconds as long as something runs.
    clock: Option<Task<()>>,
}

/// Something that can be folded open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Fold {
    Work(usize),
    Step(usize, usize),
    /// How an answer came about, and one step of it.
    Turn(usize),
    TurnStep(usize, usize),
    /// All pages that a search found, by its number in the step.
    Pages(StepPlace, usize),
    /// Exactly what would run after somebody allows it.
    Asked(Uuid),
}

/// Whether it is a step of an answer as a whole, the number of the row and the one of the step in it.
type StepPlace = (bool, usize, usize);

/// Where a row stands among what was said by the same one.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub opens: bool,
    pub closes: bool,
    /// Nothing of the same one follows, also no picture or list, so the time stands under it.
    pub ends: bool,
    /// Somebody said something after it, here or about another topic.
    pub is_past: bool,
}

/// What the list that shows a conversation has to know about its rows.
pub enum Moved {
    /// It is there now, or could not be loaded. It may have no rows.
    Loaded,
    /// There may be more or fewer of them, and these changed.
    Rows(Range<usize>),
    /// This one was looked for.
    Found(usize),
    /// Somebody said something, so the end should be in view.
    End,
    /// What was clicked should stay where it is, also at the end of the conversation.
    Hold,
    /// Only something in a line is different, such as how long it runs already.
    Ticked,
}

impl EventEmitter<Moved> for Transcript {}

impl Transcript {
    pub fn open(id: Uuid, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(Some(id), Loaded::Loading, cx);
        this.load(cx);
        this
    }

    /// Shows the first words of a conversation at once, while the hub finds out where they belong. [`Self::began`] says it.
    pub fn begin(content: &[Content], project: Option<&Project>, cx: &mut Context<Self>) -> Self {
        let now = Timestamp::now();
        let conversation = Conversation {
            id: Uuid::nil(),
            title: String::new(),
            kind: ConversationKind::Chat,
            parent: None,
            calls: Vec::new(),
            state: ConversationState::Idle,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: project.map(|project| project.id),
            computer: project.and_then(|project| project.computer.clone()),
            also_on: project.map(|project| project.also_on.clone()).unwrap_or_default(),
            task: None,
            archived: false,
            created_at: now,
            updated_at: now,
        };
        let details = hub_client::protocol::ai::ConversationDetails {
            conversation,
            entries: vec![],
            calls: vec![],
            queued: vec![],
            draft: None,
            commands: vec![],
            results: vec![],
        };
        let mut this = Self::empty(None, Loaded::Ready(Talk::new(details)), cx);
        this.show_sending(content, cx);
        this
    }

    /// The hub has made the conversation.
    pub fn began(&mut self, Begun { conversation, queued }: Begun, cx: &mut Context<Self>) {
        let id = conversation.id;
        self.id = Some(id);
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.conversation = conversation;
            talk.sent(Some(queued));
        }
        for words in std::mem::take(&mut self.later) {
            self.post(id, words, cx);
        }
        // Events only find their way here once the id is known, so some may have been missed.
        self.load(cx);
    }

    /// One answer in a chat between people, finished or still growing.
    pub fn of_answer(
        within: InChat,
        answer: &ChatAnswer,
        at: Timestamp,
        is_writing: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::empty(None, Loaded::Loading, cx);
        this.within = Some(within);
        this.set_answer(answer, at, is_writing, cx);
        this
    }

    pub fn set_answer(&mut self, answer: &ChatAnswer, at: Timestamp, is_writing: bool, cx: &mut Context<Self>) {
        let mut talk = Talk::of_answer(answer, at, is_writing);
        for (step, behind) in &self.behind {
            if let Behind::Known(found) = behind {
                talk.look_into(step, found);
            }
        }
        let is_first = self.talk.ready().is_none();
        self.talk = Loaded::Ready(talk);
        self.arrange(!is_first || is_writing, cx);
    }

    /// The words that somebody said after all of this. The one who draws it says so, just before drawing.
    pub fn goes_on_with(&mut self, words: Option<SharedString>) {
        self.said_after = words;
    }

    /// Gets what is behind a step.
    fn look_into(&mut self, step: Arc<str>, cx: &mut Context<Self>) {
        let Some(InChat { chat, is_ours, .. }) = self.within else { return };
        if step.is_empty() || matches!(self.behind.get(&step), Some(Behind::Loading | Behind::Known(_))) {
            return;
        }
        if !is_ours {
            self.behind.insert(step, Behind::OutOfReach);
            return;
        }
        self.behind.insert(step.clone(), Behind::Loading);
        let ai = Account::session(cx).ai();
        let call = step.clone();
        let answer = online(cx, async move { ai.chat_step(chat, &call).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                let behind = match answer {
                    Ok(found) => {
                        if let Loaded::Ready(talk) = &mut this.talk {
                            talk.look_into(&step, &found);
                        }
                        // While it is going on there is more to come.
                        found.output.is_some().then_some(Behind::Known(found))
                    }
                    Err(_) => Some(Behind::OutOfReach),
                };
                match behind {
                    Some(behind) => this.behind.insert(step, behind),
                    None => this.behind.remove(&step),
                };
                this.arrange(false, cx);
                cx.emit(Moved::Rows(0..this.rows.len()));
                cx.notify();
            })
        })
        .detach();
    }

    fn empty(id: Option<Uuid>, talk: Loaded<Talk>, cx: &mut Context<Self>) -> Self {
        let stills = cx.new(Stills::new);
        cx.observe(&stills, |_, _, cx| {
            cx.emit(Moved::Ticked);
            cx.notify();
        })
        .detach();
        Self {
            stills,
            watch: None,
            clock: None,
            within: None,
            behind: HashMap::new(),
            hows: HashMap::new(),
            said_after: None,
            id,
            talk,
            later: Vec::new(),
            loads: 0,
            since: Vec::new(),
            rows: Vec::new(),
            dates: Vec::new(),
            born: HashMap::new(),
            texts: HashMap::new(),
            folder: None,
            _knows: None,
            writings: Writings::default(),
            pieces: HashMap::new(),
            letters: HashMap::new(),
            planned: HashMap::new(),
            questions: HashMap::new(),
            samples: HashMap::new(),
            changes: HashMap::new(),
            saved: HashMap::new(),
            lines: HashMap::new(),
            written: HashMap::new(),
            opened: HashSet::new(),
            folding: None,
            copied: None,
            wanted: None,
            shining: None,
            trouble: None,
        }
    }

    /// Scrolls to what was said in this entry.
    pub fn reveal(&mut self, entry: Uuid, cx: &mut Context<Self>) {
        self.wanted = Some(entry);
        self.bring_into_view(cx);
    }

    fn bring_into_view(&mut self, cx: &mut Context<Self>) {
        let Some((talk, entry)) = self.talk.ready().zip(self.wanted) else { return };
        self.wanted = None;
        let Some(row) = talk.row_of(entry) else { return };
        self.shining = Some((row, Instant::now()));
        cx.emit(Moved::Found(row));
        cx.notify();
    }

    pub fn show_trouble(&mut self, words: SharedString, cx: &mut Context<Self>) {
        self.trouble = Some(words);
        cx.notify();
    }

    pub fn conversation(&self) -> Option<&Conversation> {
        self.talk.ready().map(|talk| &talk.conversation)
    }

    pub fn is_working(&self) -> bool {
        self.talk.ready().is_some_and(Talk::is_working)
    }

    /// What the assistant does here right now, and how many letters of its answer there are, for its icon.
    pub fn doing(&self) -> (Doing, usize) {
        self.talk.ready().map(Talk::doing).unwrap_or_default()
    }

    /// The question that the next words of the person answer.
    pub fn question(&self) -> Option<Uuid> {
        self.rows.iter().find_map(|row| match row {
            Row::Wait(Call { id, waits_for: Some(WaitsFor::Question { .. }), .. }) => Some(*id),
            _ => None,
        })
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.conversation(id).await });
        self.loads += 1;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.loads -= 1;
                // The answers can overtake each other, so each of them needs all of it.
                let since = if this.loads == 0 { std::mem::take(&mut this.since) } else { this.since.clone() };
                match answer {
                    Ok(details) => {
                        let before = match std::mem::replace(&mut this.talk, Loaded::Loading) {
                            Loaded::Ready(talk) => Some(talk),
                            _ => None,
                        };
                        let is_first = before.is_none();
                        this.talk = Loaded::Ready(Talk::again(details, since, before));
                        this.arrange(!is_first, cx);
                        this.bring_into_view(cx);
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.talk.ready().is_none() {
                            this.talk = Loaded::Failed(words);
                        }
                    }
                }
                cx.emit(Moved::Loaded);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        if self.loads > 0 {
            self.since.push(event.clone());
        }
        let Loaded::Ready(talk) = &mut self.talk else { return };
        match talk.apply(event) {
            Effect::Changed => self.arrange(true, cx),
            Effect::Stale if self.loads == 0 => self.load(cx),
            Effect::Nothing | Effect::Stale => {}
        }
    }

    pub fn send(&mut self, content: Vec<Content>, cx: &mut Context<Self>) {
        self.say(message(content), cx);
    }

    fn say(&mut self, words: NewMessage, cx: &mut Context<Self>) {
        self.trouble = None;
        self.show_sending(&words.content, cx);
        match self.id {
            Some(id) => self.post(id, words, cx),
            None => self.later.push(words),
        }
    }

    fn post(&self, id: Uuid, words: NewMessage, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.send(id, &words).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(queued) => {
                    if let Loaded::Ready(talk) = &mut this.talk {
                        talk.sent(Some(queued));
                    }
                    this.arrange(true, cx);
                }
                Err(error) => this.did_not_send(&error, cx),
            })
        })
        .detach();
    }

    fn show_sending(&mut self, content: &[Content], cx: &mut Context<Self>) {
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.sending(content);
        }
        self.arrange(true, cx);
        cx.emit(Moved::End);
    }

    fn did_not_send(&mut self, error: &hub_client::Error, cx: &mut Context<Self>) {
        self.trouble = Some(failure(error, cx));
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.sent(None);
        }
        self.arrange(true, cx);
    }

    pub fn answer(&mut self, call: Uuid, answer: Answer, cx: &mut Context<Self>) {
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.answered(call);
        }
        self.arrange(true, cx);
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.answer(call, &answer).await }, cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.stop(id).await.map(drop) }, cx);
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.go_on(id).await }, cx);
    }

    /// Lets another model go on, also with everything that is said here later.
    fn go_on_with(&mut self, model: String, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        let change = ConversationChange { model: Some(model), ..ConversationChange::default() };
        self.ask(
            async move {
                ai.change(id, &change).await?;
                ai.go_on(id).await
            },
            cx,
        );
    }

    /// Those who could go on instead, the ones that the owner lets step in first, and whether that would let something
    /// leave the home that has stayed there so far.
    fn others(&self, cx: &mut Context<Self>) -> (Vec<String>, bool) {
        const MOST: usize = 2;
        let listening = Assistant::listening(cx);
        let Some(status) = listening.read(cx).status() else { return (Vec::new(), false) };
        let chosen = self.conversation().and_then(|open| open.model.as_ref()).or(status.model.as_ref());
        let named = |name: &String| status.models.iter().find(|one| one.name == *name);
        let is_at_home = chosen.and_then(named).is_some_and(|one| one.at_home);
        let mut others: Vec<_> = status.standins.iter().filter_map(named).collect();
        others.extend(status.models.iter().filter(|one| !status.standins.contains(&one.name)));
        others.retain(|one| Some(&one.name) != chosen);
        others.truncate(MOST);
        let leaves = is_at_home && others.iter().any(|one| !one.at_home);
        (others.into_iter().map(|one| one.name.clone()).collect(), leaves)
    }

    fn take_back(&mut self, queued: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_back(queued).await.map(drop) }, cx);
    }

    /// Asks the hub for something whose result comes as an event.
    fn ask(
        &mut self,
        call: impl Future<Output = Result<(), hub_client::Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                    cx.notify();
                })?;
            }
            gpui_kit::Result::<()>::Ok(())
        })
        .detach();
    }

    fn find_workplace(&mut self, cx: &mut Context<Self>) {
        let computer = self.conversation().and_then(|conversation| conversation.computer.clone());
        let folder = computer.map(|computer| Workplace::of(&computer, cx));
        if folder.as_ref() == self.folder.as_deref() {
            return;
        }
        if self._knows.is_none() && folder.as_ref().is_some_and(|folder| !folder.is_here) {
            let known = Workplaces::known(cx);
            self._knows = Some(cx.observe(&known, |this, _, cx| this.find_workplace(cx)));
        }
        self.folder = folder.map(Arc::new);
        // More of the names in there are files now.
        for row in &self.rows {
            if let Row::Answer { number, text, .. } = row
                && let Some(state) = self.texts.get(number)
            {
                let text = self.in_markdown(text);
                state.update(cx, |state, cx| state.set_text(&text, cx));
            }
        }
        cx.notify();
    }

    /// Finds out what changed in the conversation and only touches that.
    fn arrange(&mut self, is_live: bool, cx: &mut Context<Self>) {
        self.find_workplace(cx);
        let (rows, dates) = self.talk.ready().map(Talk::dated_rows).unwrap_or_default();
        let same = |(a, b): &(&Row, &Row)| a == b;
        let start = rows.iter().zip(&self.rows).take_while(same).count();
        let rest = rows.len().min(self.rows.len()) - start;
        let end = rows.iter().rev().zip(self.rows.iter().rev()).take(rest).take_while(same).count();
        let (old, new) = (self.rows.len() - end, rows.len() - end);
        self.dates = dates;
        if start == old && start == new {
            // The chat can still have another name, or run something in the background.
            return cx.notify();
        }

        for row in &rows[start..new] {
            match row {
                Row::Answer { number, text, .. } => {
                    if let Some(state) = self.texts.get(number) {
                        let text = self.in_markdown(text);
                        state.update(cx, |state, cx| state.set_text(&text, cx));
                    }
                }
                Row::Changed { number, changed } => {
                    if let (Some((known, card)), Some(id)) = (self.changes.get_mut(&card_of(*number, changed)), self.id)
                        && known != changed
                    {
                        *known = changed.clone();
                        card.update(cx, |card, cx| card.set(id, changed, cx));
                    }
                }
                _ => {}
            }
        }
        if is_live
            && rows[start..new].iter().any(|row| matches!(row, Row::Changed { .. }))
            && let Some(folder) = &self.folder
        {
            folder.look_again(cx);
        }
        // The box around a running command opens and closes, and the line under a step that says what goes on.
        let runs = |rows: &[Row], index: usize| match rows.get(index) {
            Some(Row::Work { steps, .. }) => {
                (awaited(steps).is_some(), Headline::of(steps, Timestamp::now()).now.is_some(), is_browsing(steps))
            }
            _ => (false, false, false),
        };
        if let Some(index) = (start..new).find(|index| runs(&rows, *index) != runs(&self.rows, *index)) {
            self.folding = Some((index, Instant::now()));
        }
        if is_live {
            for index in start..new {
                let was = self.rows.get(index).filter(|_| index < old).map(Row::is_like);
                let is_like = rows[index].is_like();
                // It only moves down while the answer goes on above it.
                let moved = matches!(rows[index], Row::Saved { .. })
                    && self.rows.iter().any(|before| before.is_like() == is_like);
                if was != Some(is_like) && !moved {
                    self.born.insert(index, Instant::now());
                }
            }
        }
        self.rows = rows;
        self.count_seconds(cx);
        self.look_on(cx);
        let waits = |id: &Uuid| self.rows.iter().any(|row| matches!(row, Row::Wait(call) if call.id == *id));
        self.planned.retain(|id, _| waits(id));
        self.questions.retain(|id, _| waits(id));
        self.samples.retain(|id, _| waits(id));
        cx.emit(Moved::Rows(start..new));
        cx.notify();
    }

    /// Draws the lines again every second that say how long something runs, as long as something does.
    fn count_seconds(&mut self, cx: &mut Context<Self>) {
        let runs = |row: &Row| matches!(row, Row::Work { steps, .. } if steps.iter().any(|step| step.began.is_some()));
        if !self.rows.iter().any(runs) {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let ticked = this.update(cx, |_, cx| {
                        cx.emit(Moved::Ticked);
                        cx.notify();
                    });
                    if ticked.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    fn browsing(&self) -> Option<usize> {
        self.rows.iter().rposition(|row| matches!(row, Row::Work { steps, .. } if is_browsing(steps)))
    }

    /// Whether it asks about a step on the page that it has open.
    fn asks_about_page(&self) -> bool {
        self.rows.iter().any(|row| matches!(row, Row::Wait(call) if call.name == CONFIRMS))
    }

    /// Shows the browser of the assistant for as long as it uses it.
    fn look_on(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id.filter(|_| self.browsing().is_some() || self.asks_about_page()) else {
            self.watch = None;
            return;
        };
        if self.watch.is_some() {
            return;
        }
        let watch = cx.new(|cx| Watch::new(id, cx));
        let mut was_there = false;
        cx.observe(&watch, move |this, watch, cx| {
            let is_there = watch.read(cx).is_there();
            if is_there != was_there {
                was_there = is_there;
                this.folding = this.browsing().map(|row| (row, Instant::now()));
            }
            cx.emit(Moved::Ticked);
            cx.notify();
        })
        .detach();
        self.watch = Some(watch);
    }

    fn of(&self) -> Option<Of> {
        match &self.within {
            Some(InChat { chat, is_ours, .. }) => is_ours.then_some(Of::Chat(*chat)),
            None => self.id.map(Of::Conversation),
        }
    }

    fn toggle(&mut self, fold: Fold, row: usize, cx: &mut Context<Self>) {
        if !self.opened.remove(&fold) {
            self.opened.insert(fold);
            self.open_only_step(fold, row, cx);
        }
        cx.emit(Moved::Hold);
        self.folding = Some((row, Instant::now()));
        cx.notify();
    }

    /// Whoever opens some steps wants to know about the one that did something, if there is only one.
    fn open_only_step(&mut self, fold: Fold, row: usize, cx: &mut Context<Self>) {
        let (Fold::Work(number), Some(Row::Work { steps, .. })) = (fold, self.rows.get(row)) else { return };
        let mut did = steps.iter().enumerate().filter(|(_, step)| step.kind != StepKind::Thinking);
        if let (Some((at, step)), None) = (did.next(), did.next()) {
            let call = step.call.clone();
            self.opened.insert(Fold::Step(number, at));
            self.look_into(call, cx);
        }
    }

    /// All of it as one, for a chat where the answer is one of the messages. `reactions` go under the words, in front of
    /// the line that says which model it was.
    pub fn whole(
        &mut self,
        (opens, closes): (bool, bool),
        mut reactions: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_answer = |row: Option<&Row>| matches!(row, Some(Row::Answer { .. }));
        let is_foot = |row: Option<&Row>| matches!(row, Some(Row::Foot { .. }));
        let count = self.rows.len();
        let mut all = Vec::with_capacity(count + 1);
        for index in 0..count {
            let before = index.checked_sub(1).and_then(|before| self.rows.get(before));
            let (this, after) = (self.rows.get(index), self.rows.get(index + 1));
            let is_end = after.is_none() || is_foot(after);
            let shape = Shape {
                opens: if before.is_none() { opens } else { !is_answer(before) },
                closes: if is_end { closes } else { !is_answer(after) },
                ends: true,
                is_past: false,
            };
            let gap = match (before, this) {
                (None, _) => 0.,
                (_, Some(Row::Foot { .. })) => 2.,
                (Some(Row::Work { .. }), _) | (_, Some(Row::Work { .. })) => 6.,
                (Some(Row::Answer { .. }), Some(Row::Answer { .. })) => 3.,
                _ => 8.,
            };
            if is_foot(this) {
                all.extend(reactions.take());
            }
            all.push(div().w_full().pt(px(gap)).child(self.row(index, shape, window, cx)).into_any_element());
        }
        all.extend(reactions);
        if self.is_working() {
            // The place of the last line, so that nothing moves when the answer is there.
            all.push(div().h(high(26.)).into_any_element());
        }
        // Other answers in the same chat count from the start as well.
        div().id(("answer", cx.entity_id())).w_full().flex().flex_col().children(all).into_any_element()
    }

    /// The row that is opening or closing right now, which has another height with every frame.
    pub fn folding(&mut self) -> Option<usize> {
        let (row, since) = self.folding?;
        if since.elapsed() > FOLDING {
            self.folding = None;
        }
        Some(row)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn dates(&self) -> &[Timestamp] {
        &self.dates
    }

    /// Whether there is something to show.
    pub fn talk(&self) -> &Loaded<Talk> {
        &self.talk
    }

    pub fn trouble(&self) -> Option<SharedString> {
        self.trouble.clone()
    }

    pub fn row(&mut self, index: usize, shape: Shape, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let time = self.dates.get(index).filter(|at| **at < Timestamp::MAX).map(|at| clock(*at));
        let content = match row {
            Row::Person(said) => self.person(index, said, shape, time, cx),
            Row::Answer { number, text, is_writing } => self.answer_text(number, text.into(), is_writing, shape, cx),
            Row::Work { number, steps } => self.work(index, number, &steps, window, cx),
            Row::Changed { number, changed } => self.changed(number, &changed, cx),
            Row::Saved { number, saved } => self.saved(number, &saved, cx),
            Row::Piece(shown) => match self.piece(&shown, cx) {
                Some(piece) => {
                    let next = self.rows[index..].iter().find_map(|row| match row {
                        Row::Person(said) => Some(said.text.clone().into()),
                        _ => None,
                    });
                    let answer = next.or(self.said_after.clone()).or(shape.is_past.then(SharedString::default));
                    piece.update(cx, |piece, _| piece.answered_with(answer));
                    div().w_full().max_w(px(WIDTH)).py(px(4.)).child(piece).into_any_element()
                }
                None => div().into_any_element(),
            },
            Row::Letter { call, paper } => {
                let letter = self.letter(call, paper, cx);
                div().w_full().max_w(px(WIDTH)).py(px(6.)).child(letter).into_any_element()
            }
            Row::Foot { number, turn } => self.foot(index, number, &turn, time, window, cx),
            Row::Built(built) => screen_card(index, built, cx).into_any_element(),
            Row::Wait(call) => div().max_w(px(WIDTH)).child(self.wait(index, call, window, cx)).into_any_element(),
            Row::Beginning => begins(cx).into_any_element(),
            Row::Notice(text) => aside(Icon::Clock, text.into(), cx).into_any_element(),
            Row::Interrupted => aside(Icon::Info, "Stopped".into(), cx).into_any_element(),
            Row::Shortened => shortened(cx).into_any_element(),
            Row::Problem(problem) => div().max_w(px(WIDTH)).child(self.problem(problem.into(), cx)).into_any_element(),
        };
        let born = self.born.get(&index).copied();
        let lit = match self.shining {
            Some((row, since)) if row == index && since.elapsed() < SHINING => {
                window.request_animation_frame();
                1. - since.elapsed().as_secs_f32() / SHINING.as_secs_f32()
            }
            _ => 0.,
        };
        let block = div().relative().w_full();
        let block = block
            .when(lit > 0., |this| {
                let glow = cx.style().colors.selected.opacity(lit);
                this.child(div().absolute().inset(px(-10.)).rounded(px(18.)).bg(glow))
            })
            .child(content);
        appear(block, born, window, cx).into_any_element()
    }

    /// Something of an answer that people can use. It runs on the hub from when it comes into view for the first time.
    fn piece(&mut self, shown: &Shown, cx: &mut Context<Self>) -> Option<Entity<Live>> {
        if let Some(piece) = self.pieces.get(&shown.call) {
            return Some(piece.clone());
        }
        let call = shown.call.clone();
        let this = cx.weak_entity();
        type Touches = Rc<dyn Fn(Session, Touch) -> BoxFuture<'static, Result<Look, hub_client::Error>>>;
        type Asks = Rc<dyn Fn(Pressed, &mut App)>;
        let (touch, ask): (Touches, Asks) = match &self.within {
            Some(InChat { chat, ask, .. }) => {
                let chat = *chat;
                let touch = move |session: Session, touch: Touch| -> BoxFuture<'static, _> {
                    let call = call.clone();
                    Box::pin(async move { session.ai().chat_piece(chat, &call, &touch).await })
                };
                let ask = ask.clone();
                (Rc::new(touch), Rc::new(move |Pressed { words, .. }, cx: &mut App| ask(words, cx)))
            }
            None => {
                let conversation = self.id?;
                let touch = move |session: Session, touch: Touch| -> BoxFuture<'static, _> {
                    let call = call.clone();
                    Box::pin(async move { session.ai().piece(conversation, &call, &touch).await })
                };
                // The conversation simply goes on.
                let ask = move |Pressed { words, on }, cx: &mut App| {
                    let words = message(vec![Content::Text { text: words }]);
                    let _ = this.update(cx, |this, cx| this.say(NewMessage { pressed: Some(on), ..words }, cx));
                };
                (Rc::new(touch), Rc::new(ask))
            }
        };
        let program = Program {
            name: format!("Output of “{}”", shown.title).into(),
            room: Room::Between,
            on: None,
            widget: None,
            is_live: shown.is_live,
            touch,
            ask,
        };
        let piece = cx.new(|cx| match &shown.look {
            Some(look) => Live::from_picture(program, (**look).clone(), cx),
            None => Live::new(program, cx),
        });
        let call = shown.call.clone();
        cx.observe(&piece, move |this, _, cx| {
            let is_it = |row: &Row| matches!(row, Row::Piece(shown) if shown.call == call);
            if let Some(row) = this.rows.iter().position(is_it) {
                cx.emit(Moved::Rows(row..row + 1));
            }
        })
        .detach();
        self.pieces.insert(shown.call.clone(), piece.clone());
        Some(piece)
    }

    /// What the hub would add because of a letter. It is loaded when it comes into view for the first time, and is always
    /// as it is now.
    fn letter(&mut self, call: Arc<str>, paper: Uuid, cx: &mut Context<Self>) -> Entity<Suggestions> {
        if let Some(letter) = self.letters.get(&call) {
            return letter.clone();
        }
        let letter = Suggestions::new(paper, cx);
        let of = call.clone();
        cx.observe(&letter, move |this, _, cx| {
            let is_it = |row: &Row| matches!(row, Row::Letter { call, .. } if *call == of);
            if let Some(row) = this.rows.iter().position(is_it) {
                cx.emit(Moved::Rows(row..row + 1));
            }
        })
        .detach();
        cx.subscribe(&letter, |_, _, _: &hub_papers_ui::Resizes, cx| cx.emit(Moved::Hold)).detach();
        self.letters.insert(call, letter.clone());
        letter
    }

    /// How something looks that is not there before somebody allows it. So nothing in it does anything yet.
    fn sample(&mut self, call: Uuid, look: Look, cx: &mut Context<Self>) -> Entity<Live> {
        if let Some(sample) = self.samples.get(&call) {
            return sample.clone();
        }
        let same = look.clone();
        let program = Program {
            name: "Preview".into(),
            room: Room::Between,
            on: None,
            widget: None,
            is_live: false,
            touch: Rc::new(move |_, _| {
                let look = same.clone();
                Box::pin(async move { Ok(look) })
            }),
            ask: Rc::new(|_, _| {}),
        };
        let sample = cx.new(|cx| Live::from_picture(program, look, cx));
        self.samples.insert(call, sample.clone());
        sample
    }

    /// A change that waits for somebody to apply or discard it.
    fn planned(&mut self, call: Call, cx: &mut Context<Self>) -> Entity<Planned> {
        let id = call.id;
        if let Some(planned) = self.planned.get(&id) {
            return planned.clone();
        }
        let planned = cx.new(|cx| Planned::new(call, cx));
        cx.observe(&planned, move |this, _, cx| {
            let is_it = |row: &Row| matches!(row, Row::Wait(call) if call.id == id);
            if let Some(row) = this.rows.iter().position(is_it) {
                cx.emit(Moved::Rows(row..row + 1));
            }
        })
        .detach();
        cx.subscribe(&planned, move |this, _, event, cx| match event {
            PlannedEvent::Answered(answer) => this.answer(id, answer.clone(), cx),
            PlannedEvent::Resizes => cx.emit(Moved::Hold),
        })
        .detach();
        self.planned.insert(id, planned.clone());
        planned
    }

    /// The questions of a connector.
    fn questions(&mut self, id: Uuid, form: Form, window: &mut Window, cx: &mut Context<Self>) -> Entity<Questions> {
        if let Some(questions) = self.questions.get(&id) {
            return questions.clone();
        }
        let questions = cx.new(|cx| Questions::new(form, window, cx));
        cx.observe(&questions, move |this, _, cx| {
            let is_it = |row: &Row| matches!(row, Row::Wait(call) if call.id == id);
            if let Some(row) = this.rows.iter().position(is_it) {
                cx.emit(Moved::Rows(row..row + 1));
            }
        })
        .detach();
        cx.subscribe(&questions, move |this, _, answered: &Answered, cx| {
            let answer = match answered {
                Answered::Filled(answers) => Answer::Filled { answers: answers.clone() },
                Answered::Declined => Answer::Deny { text: String::new() },
            };
            this.answer(id, answer, cx);
        })
        .detach();
        self.questions.insert(id, questions.clone());
        questions
    }

    /// What the AI did to files, with the way back.
    fn changed(&mut self, number: usize, changed: &Arc<Changed>, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.id else { return div().into_any_element() };
        let places: Vec<_> = self.conversation().into_iter().flat_map(Conversation::places).cloned().collect();
        let computer = match &changed.on {
            // Whoever signs in again is another device, with the same folder.
            Some(on) => {
                let same = places.iter().find(|place| place.device_id == on.device_id);
                same.or(places.iter().find(|place| place.folder == on.folder)).or(Some(on)).cloned()
            }
            None => places.first().cloned(),
        };
        let has_choice = places.len() > 1;
        let key = card_of(number, changed);
        let (_, card) = self.changes.entry(key).or_insert_with(|| {
            let card = cx.new(|cx| Card::new(id, computer, changed, cx));
            cx.subscribe(&card, move |this, _, Resizes(since), cx| {
                let is_it =
                    |row: &Row| matches!(row, Row::Changed { number, changed } if card_of(*number, changed) == key);
                if let Some(row) = this.rows.iter().position(is_it) {
                    cx.emit(Moved::Hold);
                    this.folding = Some((row, *since));
                    cx.notify();
                }
            })
            .detach();
            (changed.clone(), card)
        });
        if card.read(cx).says_where != has_choice {
            card.update(cx, |card, _| card.says_where = has_choice);
        }
        div().w_full().max_w(px(WIDTH)).py(px(4.)).child(card.clone()).into_any_element()
    }

    /// What the AI saved in the hub, and who can see it.
    fn saved(&mut self, number: usize, saved: &Arc<[Saved]>, cx: &mut Context<Self>) -> AnyElement {
        let before = self.saved.get(&number).cloned();
        let card = before.clone().filter(|card| card.read(cx).shows(saved)).unwrap_or_else(|| {
            let is_open = before.is_some_and(|before| before.read(cx).is_open);
            let card = cx.new(|_| SavedCard::new(saved.clone(), is_open));
            let row_of = move |this: &Self| {
                this.rows.iter().position(|row| matches!(row, Row::Saved { number: other, .. } if *other == number))
            };
            cx.observe(&card, move |this, _, cx| {
                if let Some(row) = row_of(this) {
                    cx.emit(Moved::Rows(row..row + 1));
                }
            })
            .detach();
            cx.subscribe(&card, |_, _, _: &saved::Resizes, cx| cx.emit(Moved::Hold)).detach();
            self.saved.insert(number, card.clone());
            card
        });
        div().w_full().max_w(px(WIDTH)).py(px(6.)).child(card).into_any_element()
    }

    fn person(
        &mut self,
        index: usize,
        said: Said,
        shape: Shape,
        time: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let waits = said.queued.filter(|_| self.is_working());
        let is_faint = waits.is_some() || said.is_sending;
        let note = match waits {
            Some(queued) => {
                let take_back = cx.listener(move |this, _, _, cx| this.take_back(queued, cx));
                let back = Button::icon_only(("take-back", index), Icon::Undo, "Cancel message").on_click(take_back);
                let words = div().flex().items_center().gap(px(4.)).child("Queued").child(back);
                Some(words.into_any_element())
            }
            None => time.filter(|_| shape.ends).map(IntoElement::into_any_element),
        };
        let bubble = said_bubble(index as u64, &said, shape, is_faint, &mut self.writings, cx);
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .child(bubble)
            .children(note.map(|note| under(note, cx)))
            .into_any_element()
    }

    /// What an answer says, with links to the files that it names.
    fn in_markdown(&self, text: &str) -> String {
        let text = ready(text);
        match &self.folder {
            Some(folder) => places::with_links(&text, folder).into_owned(),
            None => text.into_owned(),
        }
    }

    fn answer_text(
        &mut self,
        number: usize,
        text: SharedString,
        is_writing: bool,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let state = match self.texts.get(&number) {
            Some(state) => state.clone(),
            None => {
                let markdown = self.in_markdown(&text);
                let state = cx.new(|cx| TextViewState::markdown(&markdown, cx));
                self.texts.insert(number, state.clone());
                state
            }
        };
        let view = with_figures(TextView::new(&state));
        let view = match self.folder.clone() {
            Some(folder) => with_places(view, folder),
            None => view,
        };
        let words =
            view.selectable(true).stream_fade(is_writing).style(look::markdown(&style, cx)).text_reading(&style);
        let copied = self.is_copied(&Copied::Answer(number));
        let copy = Button::icon_only(
            ("copy", number),
            if copied { Icon::Check } else { Icon::Copy },
            if copied { "Copied" } else { "Copy" },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.copy(&text, Copied::Answer(number), cx);
        }));
        let group = SharedString::from(format!("answer-{}-{number}", cx.entity_id()));
        let corners = bubble::corners(Side::Ai, shape.opens, shape.closes);
        div()
            .group(group.clone())
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .max_w(bubble::widest(&style))
                            .child(bubble::background(Side::Ai, corners, 0., cx))
                            .child(div().relative().px(bubble::BESIDE).py(px(11.)).child(words)),
                    )
                    // There from the start, so that the text does not get narrower when it is done.
                    .when(self.within.is_none(), |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_color(style.colors.text_secondary)
                                .when(!copied, |this| this.opacity(0.))
                                .when(!copied && !is_writing, |this| this.group_hover(group, |this| this.opacity(1.)))
                                .child(copy),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Under an answer: when it was, and quietly which model gave it. A press shows how it came about.
    fn foot(
        &mut self,
        index: usize,
        number: usize,
        turn: &Arc<Turn>,
        time: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let fold = Fold::Turn(number);
        let is_open = self.opened.contains(&fold);
        let openness = transition(
            SharedString::from(format!("turn-{}-{number}", cx.entity_id())),
            if is_open { 1.0_f32 } else { 0. },
            ROOM.transition(),
            window,
            cx,
        );
        let words: Vec<SharedString> =
            time.into_iter().chain(in_short(&turn.made, turn.took).map(Into::into)).collect();
        let words = (!words.is_empty()).then(|| {
            div()
                .id(("how", number))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(high(24.))
                .px(px(8.))
                .rounded(px(6.))
                .text_caption(&style)
                .text_color(c.text_tertiary)
                .hover(|this| this.bg(c.subtle_hover).text_color(c.text_secondary))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, index, cx)))
                .child(words.join(" · "))
        });
        let more = (openness > 0.).then(|| {
            let steps: Vec<AnyElement> = turn
                .steps
                .iter()
                .enumerate()
                .map(|(place, step)| self.step(index, Fold::TurnStep(number, place), false, step, window, cx))
                .collect();
            let how = div().pl(px(8.)).child(self.how(number, turn, cx));
            let all = div().w_full().flex().flex_col().pt(px(8.)).pb(px(4.)).children(steps);
            let all = all.child(how).opacity(openness);
            MotionReveal::new(("turn-steps", number), openness, all.into_any_element())
        });
        // Whoever does not like what the answer did should not have to look for the way back.
        let how = (!turn.deeds.is_empty()).then(|| self.how(number, turn, cx));
        let back = how.as_ref().and_then(|how| how.update(cx, |how, cx| how.way_back(cx)));
        let said = how.as_ref().and_then(|how| how.read(cx).said());
        let sources = acts::draw_sources(&format!("turn-{}-{number}", cx.entity_id()), &turn.sources, cx);
        div()
            // Each has a button to undo it, and a click is only for one of them.
            .id(("foot", number))
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .children(sources.map(|sources| div().w_full().max_w(px(WIDTH)).pl(px(8.)).pt(px(6.)).child(sources)))
            .child(div().ml(px(8.)).flex().flex_wrap().items_center().gap(px(4.)).children(words).children(back))
            .child(smooth(("said", number)).children(said.map(|said| div().pl(px(8.)).py(px(4.)).child(said))))
            .children(more)
            .into_any_element()
    }

    fn how(&mut self, number: usize, turn: &Arc<Turn>, cx: &mut Context<Self>) -> Entity<How> {
        if let Some(how) = self.hows.get(&number).filter(|how| how.read(cx).turn == *turn) {
            return how.clone();
        }
        let (of, turn) = (self.of(), turn.clone());
        let how = cx.new(|cx| How::new(turn, of, cx));
        // What is open of it gets higher when the hub answers.
        cx.observe(&how, move |this, _, cx| {
            if this.opened.contains(&Fold::Turn(number)) {
                cx.emit(Moved::Hold);
            }
            cx.notify();
        })
        .detach();
        self.hows.insert(number, how.clone());
        how
    }

    /// Where these steps ran, unless that is clear anyway: on the only computer that the chat uses, which is this one.
    fn where_it_ran(&self, steps: &[Step], cx: &App) -> Option<Div> {
        let all = computers_of(steps);
        let has_choice = self.conversation().is_some_and(|chat| chat.places().count() > 1);
        let is_elsewhere = all.iter().any(|on| on.device_id != hands::here(cx));
        hands::where_it_ran(all, cx).filter(|_| has_choice || is_elsewhere)
    }

    /// What the AI did, in one line that opens up.
    fn work(
        &mut self,
        index: usize,
        number: usize,
        steps: &[Step],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let fold = Fold::Work(number);
        let is_open = self.opened.contains(&fold);
        let running = steps.iter().rev().find(|step| step.state == StepState::Running);
        let did = || steps.iter().filter(|step| step.kind != StepKind::Thinking);
        let Headline { words, facts, now } = Headline::of(steps, Timestamp::now());
        // Below it stands what they are called then, and nothing should be there twice.
        let is_list = steps.len() > 1;
        let words = if is_open && is_list { many(steps.len(), "step", "steps").into() } else { words };
        let facts = facts.filter(|_| !(is_open && is_list));
        let now = now.filter(|_| !is_open);
        let openness = transition(
            SharedString::from(format!("work-{}-{number}", cx.entity_id())),
            if is_open { 1.0_f32 } else { 0. },
            ROOM.transition(),
            window,
            cx,
        );
        let front = match (running, did().next_back()) {
            (Some(step), _) => icon_of(step.kind).size(px(16.)).text_color(c.text),
            (None, Some(last)) if last.has_failed() => Icon::Warning.size(px(16.)).text_color(c.waiting_text),
            (None, last) => icon_of(last.map_or(StepKind::Thinking, |step| step.kind)).size(px(16.)),
        };
        // What went wrong on the way matters less once it goes on.
        let failed = match (did().filter(|step| step.has_failed()).count(), did().count()) {
            (0, _) => None,
            (_, 1) => Some("Failed".into()),
            (failed, _) => Some(format!("{failed} failed")),
        };
        let is_over = did().next_back().is_some_and(Step::has_failed);
        let failed = failed.filter(|_| running.is_none()).map(|words| failure_note(words, is_over, cx));
        let (added, removed) = Changed::by(steps.iter()).lines();
        let below = |live: AnyElement| div().w_full().pl(px(26.)).pt(px(6.)).pb(px(6.)).child(live);
        let watch = self.watch.clone().filter(|watch| is_browsing(steps) && watch.read(cx).is_there());
        let live = match (awaited(steps), watch) {
            (Some(command), _) => Some(below(terminal::live(&command, cx).into_any_element())),
            (None, Some(watch)) => Some(below(watch::in_chat(&watch, cx).into_any_element())),
            (None, None) => None,
        };
        let alone = match steps {
            [step] => Some(step.call.clone()),
            _ => None,
        };
        let line = div()
            .id(("work-line", number))
            .flex()
            .items_center()
            .gap(px(10.))
            .max_w_full()
            .ml(px(-10.))
            .px(px(10.))
            .min_h(high(34.))
            .rounded(px(10.))
            .hover(|this| this.bg(c.subtle_hover))
            .text_color(c.text_secondary)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(call) = alone.clone() {
                    this.look_into(call, cx);
                }
                this.toggle(fold, index, cx);
            }))
            .child(front)
            .child(
                div()
                    .text_body(&style)
                    .text_color(if running.is_some() { c.text } else { c.text_secondary })
                    .min_w_0()
                    // Open, it is there with all of its words.
                    .when(!is_open, |this| this.truncate())
                    .when(is_open, |this| this.py(px(6.)))
                    .child(SharedString::from(words)),
            )
            .children(
                facts.map(|facts| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(facts)),
            )
            .children(self.where_it_ran(steps, cx))
            .children(changes::counts(added, removed, cx))
            .children(failed)
            .child(
                svg()
                    .path("icons/chevron-right.svg")
                    .flex_none()
                    .size(px(14.))
                    .text_color(c.text_tertiary)
                    .with_transformation(Transformation::rotate(percentage(0.25 * openness))),
            );
        let list = (openness > 0.).then(|| {
            let all: Vec<AnyElement> = match steps {
                // Its name stands there already.
                [step] if step.has_more(self.within.is_some()) => {
                    let details = self.details((false, number, 0), index, step, window, cx);
                    let details = smooth("step-more").children(details);
                    vec![div().w_full().pl(px(26.)).pb(px(8.)).child(details).into_any_element()]
                }
                steps => {
                    let last = steps.len() - 1;
                    let all = steps.iter().enumerate();
                    all.map(|(at, step)| self.step(index, Fold::Step(number, at), at == last, step, window, cx))
                        .collect()
                }
            };
            let list = div().w_full().flex().flex_col().pt(px(6.)).pb(px(4.)).children(all).opacity(openness);
            MotionReveal::new(("work-steps", number), openness, list.into_any_element())
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .w_full()
            .child(line)
            .child(smooth(("now", number)).children(now.map(|now| {
                let now = div().w_full().truncate().text_caption(&style).text_color(c.text_tertiary).child(now);
                div().w_full().pl(px(26.)).pb(px(6.)).child(now)
            })))
            .children(list)
            .child(smooth(("live", number)).children(live))
            .into_any_element()
    }

    /// The chat of a helper, in a window of its own.
    fn show_helper(&mut self, call: &str, cx: &mut Context<Self>) {
        let is_it = |one: &&Conversation| one.parent == self.id && one.calls.iter().any(|one| one == call);
        let listening = Assistant::listening(cx);
        let found = listening.read(cx).conversations().iter().find(is_it);
        match found.map(|helper| (helper.id, helper.title.clone())) {
            Some((id, title)) => show(thing_of(id, title.into()), cx),
            None => self.show_trouble("This helper is no longer available.".into(), cx),
        }
    }

    fn is_copied(&self, what: &Copied) -> bool {
        self.copied.as_ref().is_some_and(|(copied, at)| copied == what && at.elapsed() < SAYS_COPIED)
    }

    fn copy(&mut self, text: &str, what: Copied, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.copied = Some((what, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAYS_COPIED).await;
            this.update(cx, |_, cx| cx.notify())
        })
        .detach();
    }

    /// What went into a step and what came out. Nothing while that is on its way.
    fn details(
        &mut self,
        at: StepPlace,
        row: usize,
        step: &Step,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let (.., place) = at;
        if matches!(self.behind.get(&step.call), Some(Behind::OutOfReach)) {
            let words =
                "Only people from the assistant's home who were in this chat from the start can see the details.";
            return Some(div().text_caption(&style).text_color(c.text_tertiary).child(words));
        }
        if step.input.is_empty() && step.output.is_empty() && step.record.acts.is_empty() {
            return None;
        }
        let exact = |name: &'static str, inside: Vec<AnyElement>| {
            let title = div().text_caption(&style).text_color(c.text_tertiary).child(name);
            let inside = look::exact(&style)
                .id((name, place))
                .max_h(px(220.))
                .scrolls()
                .child(div().flex().flex_col().gap(px(8.)).children(inside));
            div().flex().flex_col().gap(px(4.)).child(title).child(inside)
        };
        let command = step.given["command"].as_str().filter(|_| step.kind == StepKind::Computer);
        let is_all_there = command.is_some_and(|command| !terminal::is_cut(command, &step.output));
        let exactly = if is_all_there {
            let is_copied = self.is_copied(&Copied::Output(step.call.clone()));
            let (call, output) = (step.call.clone(), step.output.clone());
            let copy = Button::new(("copy-output", place), if is_copied { "Copied" } else { "Copy" })
                .icon(if is_copied { Icon::Check } else { Icon::Copy })
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy(&output, Copied::Output(call.clone()), cx);
                }));
            (!step.output.trim().is_empty()).then_some(copy)
        } else {
            let (of, step) = (self.of(), step.clone());
            let all = Button::new(("exactly", place), "Show all")
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| exactly::open(&step, of, window, cx));
            Some(all)
        };
        let helper = (step.kind == StepKind::Helper && !step.call.is_empty() && self.id.is_some()).then(|| {
            let call = step.call.clone();
            Button::new(("helper", place), "Show helper")
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, _, cx| this.show_helper(&call, cx)))
        });
        let mut parts: Vec<AnyElement> = Vec::new();
        if !step.record.acts.is_empty() {
            let this = cx.weak_entity();
            let show_all = move |act: usize, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.toggle(Fold::Pages(at, act), row, cx));
            };
            let place = acts::Place {
                key: format!("acts-{}-{at:?}", cx.entity_id()).into(),
                of: self.of(),
                stills: &self.stills,
                shows_all: &|act| self.opened.contains(&Fold::Pages(at, act)),
                show_all: Rc::new(show_all),
            };
            let all = acts::draw(&step.record, &place, window, cx);
            parts.push(div().flex().flex_col().gap(px(10.)).pt(px(2.)).pb(px(6.)).children(all).into_any_element());
        }
        match command {
            Some(_) if step.state == StepState::Running => {}
            Some(command) => parts.push(terminal::done(command, &step.output, cx).into_any_element()),
            // The lines say all there is to say.
            None if !step.changes.is_empty() => {}
            None => {
                let Written { given, output, .. } = &*self.written(step);
                if !given.is_empty() {
                    let values = code::draw_values(given, cx).map(Div::into_any_element);
                    let codes = given.codes.iter().enumerate().map(|(at, (_, code))| {
                        code::draw(code, SharedString::from(format!("given-{}-{at}", step.call)), cx)
                    });
                    parts.push(
                        exact(step.kind.input_name(), values.into_iter().chain(codes).collect()).into_any_element(),
                    );
                }
                if let Some(code) = output {
                    let code = code::draw(code, SharedString::from(format!("output-{}", step.call)), cx);
                    parts.push(exact(step.kind.output_name(), vec![code]).into_any_element());
                }
            }
        }
        parts.extend(step.pictures.iter().filter_map(|seen| picture(&seen.shot)).map(|picture| {
            let picture = img(picture).max_w_full().max_h(px(320.)).rounded(px(10.));
            div().flex().child(picture).into_any_element()
        }));
        for (name, lines) in self.lines_of(step, cx).iter() {
            let name = (step.changes.len() > 1).then(|| changes::path(name, cx));
            let lines = lines.as_ref().map(|lines| lines.draw(window, cx));
            parts.push(div().flex().flex_col().gap(px(4.)).children(name).children(lines).into_any_element());
        }
        let made = did::made(&step.record);
        let mut sent = step.sent.to_vec();
        sent.extend(read_elsewhere(&made));
        let rows = DetailRows::new().model(in_full(&made));
        let ran_on = step.runs_on.as_ref().map(|on| match on.in_sandbox {
            true => format!("{}, in a sandbox", hands::name_of_step(on, cx)),
            false => hands::name_of_step(on, cx).to_string(),
        });
        let rows = rows.lines("Ran on", ran_on);
        let rows = rows.lines("Duration", step.record.milliseconds.map(did::time));
        let rows = if sent.is_empty() { rows } else { rows.sent(sent_in_full(&sent)) };
        let whole = step.record.whole.as_ref().map(|whole| {
            format!(
                "The model received a shortened version. “Show all” has the whole output ({} KB).",
                whole.size / 1024
            )
        });
        let rows = rows.lines("Shortened", whole);
        let rows = rows.lines("Hidden", did::hides(step).then_some("Passwords and keys"));
        parts.push(rows.into_any_element());
        let links = div().flex().ml(px(-8.)).children(exactly).children(helper);
        Some(div().flex().flex_col().gap(px(6.)).children(parts).child(links))
    }

    /// Its input and output, ready to be drawn.
    fn written(&mut self, step: &Step) -> Rc<Written> {
        if let Some(known) = self.written.get(&step.call).filter(|known| known.came == step.output) {
            return known.clone();
        }
        let mut given = Given::of(step);
        given.codes = given.codes.into_iter().map(|(name, code)| (name, code.shortened())).collect();
        let is_there = !step.output.trim().is_empty();
        let output = is_there.then(|| Code::output(&step.given, &step.output).shortened());
        let written = Rc::new(Written { given, output, came: step.output.clone() });
        self.written.insert(step.call.clone(), written.clone());
        written
    }

    fn lines_of(&mut self, step: &Step, cx: &mut Context<Self>) -> Rc<[(SharedString, Option<Lines>)]> {
        if step.changes.is_empty() {
            return Rc::default();
        }
        let make = || {
            let lines = step.changes.iter().map(|change| {
                let lines = Lines::new(&change.path, &change.diff, cx);
                (SharedString::from(change.path.clone()), lines)
            });
            lines.collect()
        };
        self.lines.entry(step.call.clone()).or_insert_with(make).clone()
    }

    /// One step, as a point on a line from the first to the last one.
    fn step(
        &mut self,
        index: usize,
        fold: Fold,
        is_last: bool,
        step: &Step,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_thought = step.kind == StepKind::Thinking;
        let (added, removed) = Changed::by(std::iter::once(step)).lines();
        let at @ (.., place) = match fold {
            Fold::TurnStep(number, place) => (true, number, place),
            Fold::Step(number, place) => (false, number, place),
            Fold::Work(number) | Fold::Turn(number) => (false, number, number),
            Fold::Pages(at, _) => at,
            // A question is not among the steps.
            Fold::Asked(_) => (false, index, 0),
        };
        let is_open = self.opened.contains(&fold);
        let has_more = step.has_more(self.within.is_some());
        let facts = match step.state {
            StepState::Running => did::running(step.began, Timestamp::now()),
            _ => did::facts(&[step]),
        };
        let facts = facts.map(|facts| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(facts));
        let icon = match step.state {
            StepState::Running => icon_of(step.kind).size(px(14.)).text_color(c.text),
            StepState::Failed => Icon::Warning.size(px(14.)).text_color(c.waiting_text),
            _ => icon_of(step.kind).size(px(14.)).text_color(c.text_tertiary),
        };
        let title = div()
            .id(("step", place))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_body(&style)
            .text_color(if step.state == StepState::Running { c.text } else { c.text_secondary })
            .child(div().min_w_0().child(SharedString::from(step.words())))
            .children(self.where_it_ran(std::slice::from_ref(step), cx))
            .children(facts)
            .children(changes::counts(added, removed, cx))
            .children(step.state.problem().map(|words| failure_note(words.into(), step.has_failed(), cx)))
            .when(has_more, |this| {
                let chevron = if is_open { Icon::ChevronDown } else { Icon::ChevronRight };
                this.child(chevron.size(px(12.)).flex_none().text_color(c.text_tertiary))
            })
            .when(has_more, |this| {
                this.hover(|this| this.text_color(c.text)).on_click({
                    let call = step.call.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.look_into(call.clone(), cx);
                        this.toggle(fold, index, cx);
                    })
                })
            });
        div()
            .relative()
            .flex()
            .gap(px(12.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_none()
                    .w(px(16.))
                    .pt(px(3.))
                    .child(icon)
                    .when(!is_last, |this| this.child(div().flex_1().w(px(1.)).mt(px(5.)).mb(px(1.)).bg(c.divider))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .pb(px(12.))
                    .map(|this| {
                        // Many models only say that they think, and not what.
                        if is_thought && step.output.trim().is_empty() {
                            this.child(title)
                        } else if is_thought {
                            let thoughts = div().text_body(&style).text_color(c.text_secondary);
                            this.child(thoughts.w_full().child(SharedString::from(step.output.clone())))
                        } else {
                            this.child(title)
                        }
                    })
                    .when(has_more, |this| {
                        let more = is_open.then(|| self.details(at, index, step, window, cx)).flatten();
                        this.child(smooth(("step-more", place)).in_gap(px(6.)).children(more))
                    }),
            )
            .into_any_element()
    }

    /// The AI needs an answer.
    fn wait(&mut self, index: usize, call: Call, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = call.id;
        let head = |icon: Icon, question: String| {
            div()
                .flex()
                .gap(px(12.))
                .child(icon.size(px(16.)).mt(px(2.)).text_color(c.accent_text))
                .child(div().flex_1().min_w_0().text_strong(&style).child(question))
        };
        let radius = style.metrics.card_radius;
        let card =
            div().relative().rounded(radius).child(paper(radius)).w_full().flex().flex_col().gap(px(14.)).p(px(18.));
        match call.waits_for {
            Some(WaitsFor::Preview { .. }) => self.planned(call, cx).into_any_element(),
            Some(WaitsFor::Approval { question, details, preview, code, can_always, always, can_repeat, look }) => {
                let sample = look.map(|look| self.sample(id, *look, cx));
                let page = self.watch.clone().filter(|watch| call.name == CONFIRMS && watch.read(cx).is_there());
                let page = page.map(|watch| watch::beside_question(&watch, cx));
                let button = |name: &'static str, label: SharedString, answer: Answer| {
                    Button::new((name, id.as_u128() as u64), label)
                        .on_click(cx.listener(move |this, _, _, cx| this.answer(id, answer.clone(), cx)))
                };
                // What would be different is there in words. What makes it so is for those who want to know.
                let things = preview.map(|preview| {
                    let indent = px(28.);
                    changed_things(&preview.things, preview.more, preview.audience, cx).pl(indent)
                });
                let fold = Fold::Asked(id);
                let is_open = self.opened.contains(&fold);
                let exactly = (is_open && !code.is_empty()).then(|| {
                    let code = code::draw(&Code::asked(&call.name, &code), ("exactly", id.as_u128() as u64), cx);
                    look::exact(&style).id("exactly").max_h(px(220.)).child(code).scrolls()
                });
                // They should know before they say yes. The question often says it already.
                let question = call.runs_on.as_ref().map_or(question.clone(), |on| {
                    let now = hands::name_in_words(on, cx);
                    question.replacen(&format!("on {}?", on.name), &format!("on {now}?"), 1)
                });
                let is_said = |on: &&RunsOn| question.contains(&*hands::name_in_words(on, cx));
                let runs_on = call.runs_on.as_ref().filter(|on| !is_said(on));
                let place =
                    hands::where_it_ran(runs_on, cx).map(|place| div().flex().pl(px(28.)).mt(px(-8.)).child(place));
                card.child(head(Icon::Shield, question.clone()))
                    .children(place)
                    .children(things)
                    .children(sample.map(|sample| {
                        div()
                            .id("sample")
                            .max_h(px(420.))
                            .p(px(16.))
                            .rounded(style.metrics.card_radius)
                            .bg(c.subtle_hover)
                            .child(sample)
                            .scrolls()
                    }))
                    .when(!details.trim().is_empty(), |this| {
                        let exactly = match call.name.as_str() {
                            "send_mail" | "answer_invitation" => letter(&details, &style).id("details").max_h(px(320.)),
                            CONFIRMS => {
                                let words =
                                    letter(&details, &style).id("details").flex_1().min_w(px(240.)).max_h(px(320.));
                                let both = div().flex().flex_wrap().items_start().gap(px(12.));
                                return this.child(both.child(words.scrolls()).children(page));
                            }
                            _ => {
                                let code = Code::asked(&call.name, &details);
                                if code.language.is_none() {
                                    plain(&details, &style).id("details").max_h(px(240.))
                                } else {
                                    let code = code::draw(&code, ("details", id.as_u128() as u64), cx);
                                    look::exact(&style).id("details").max_h(px(180.)).child(code)
                                }
                            }
                        };
                        this.child(exactly.scrolls())
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(button("once", "Allow".into(), Answer::AllowOnce).primary())
                            .when(can_repeat, |this| {
                                // Each time that a task does its work is a chat of its own.
                                let is_task = self.conversation().is_some_and(|chat| chat.task.is_some());
                                let words = if is_task { "Allow for this task" } else { "Allow in this chat" };
                                this.child(button("here", words.into(), Answer::AllowInConversation))
                            })
                            .when(can_always, |this| {
                                let words = always.map_or("Always allow".into(), |what| format!("Always allow {what}"));
                                this.child(button("always", words.into(), Answer::AllowAlways))
                            })
                            .child(div().flex_1())
                            .when(!code.is_empty(), |this| {
                                let toggle = cx.listener(move |this, _, _, cx| this.toggle(fold, index, cx));
                                let details = Button::new(("exactly", id.as_u128() as u64), "Details");
                                this.child(details.unfolds(is_open).kind(Kind::Subtle).on_click(toggle))
                            })
                            .child(
                                button("deny", "Don't allow".into(), Answer::Deny { text: String::new() })
                                    .kind(Kind::Subtle),
                            ),
                    )
                    .child(smooth("asked").in_gap(px(14.)).children(exactly))
                    .into_any_element()
            }
            Some(WaitsFor::Folder { question, computer }) => {
                let choices = self.folders_to_choose(id, computer.as_deref(), cx);
                let none = Answer::Deny { text: String::new() };
                let none = Button::new("no-folder", "Skip")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, _, cx| this.answer(id, none.clone(), cx)));
                card.child(head(Icon::Folder, question))
                    .child(div().flex().flex_col().gap(px(8.)).children(choices))
                    .child(div().flex().justify_end().child(none))
                    .into_any_element()
            }
            Some(WaitsFor::TakeOver { what, site }) => {
                let about = format!("Your assistant can't see the page on {site} until you're done.");
                let conversation = call.conversation;
                let open = Button::new(("take-over", id.as_u128() as u64), "Open page")
                    .primary()
                    .on_click(move |_, window, cx| take_over::take_over(conversation, id, window, cx));
                let not_now = Button::new(("not-now", id.as_u128() as u64), "Not now").kind(Kind::Subtle).on_click(
                    cx.listener(move |this, _, _, cx| this.answer(id, Answer::Deny { text: String::new() }, cx)),
                );
                card.child(head(Icon::Globe, what))
                    .child(div().text_note(&style).text_color(c.text_secondary).child(about))
                    .child(div().flex().items_center().gap(px(8.)).child(open).child(div().flex_1()).child(not_now))
                    .into_any_element()
            }
            Some(WaitsFor::Form { form }) => card.child(self.questions(id, form, window, cx)).into_any_element(),
            Some(WaitsFor::Connect { connector, name, reason }) => {
                let about = match reason {
                    Some(reason) => format!("{} Your assistant continues once you're signed in.", sentence(&reason)),
                    None => "Your assistant continues once you're signed in.".into(),
                };
                let title = format!("Sign in to {name}?");
                let open = Button::new(("sign-in", id.as_u128() as u64), "Sign in").primary();
                let open = open.on_click(move |_, window, cx| sign_in_again(connector, name.clone(), window, cx));
                let not_now = Button::new(("not-now", id.as_u128() as u64), "Not now").kind(Kind::Subtle).on_click(
                    cx.listener(move |this, _, _, cx| this.answer(id, Answer::Deny { text: String::new() }, cx)),
                );
                card.child(head(Icon::Key, title))
                    .child(div().text_note(&style).text_color(c.text_secondary).child(about))
                    .child(div().flex().items_center().gap(px(8.)).child(open).child(div().flex_1()).child(not_now))
                    .into_any_element()
            }
            Some(WaitsFor::SignIn(sign_in)) => {
                let status = Assistant::listening(cx).read(cx).status();
                let has_home = status.is_some_and(|status| status.models.iter().any(|one| one.at_home));
                let facts = sign_in_facts(&sign_in, has_home).into_iter().map(|(icon, words)| {
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(icon.size(px(14.)).mt(px(2.)).flex_none().text_color(c.text_secondary))
                        .child(div().flex_1().min_w_0().text_note(&style).text_color(c.text_secondary).child(words))
                });
                let facts = div().flex().flex_col().gap(px(8.)).children(facts.collect::<Vec<_>>());
                let question = sign_in.question();
                let SignIn { address, why, about, .. } = *sign_in;
                let open = Button::new(("sign-in", id.as_u128() as u64), "Sign in").primary().on_click(
                    move |_, window, cx| match address.is_empty() {
                        true => take_over::ask_where(id, window, cx),
                        false => take_over::sign_in(&address, Some(id), window, cx),
                    },
                );
                let not_now = Button::new(("not-now", id.as_u128() as u64), "Not now").kind(Kind::Subtle).on_click(
                    cx.listener(move |this, _, _, cx| this.answer(id, Answer::Deny { text: String::new() }, cx)),
                );
                let about = (!about.is_empty())
                    .then(|| div().text_note(&style).text_color(c.text_secondary).child(SharedString::from(about)));
                card.child(head(Icon::Globe, question))
                    .child(
                        div().flex().flex_col().gap(px(4.)).child(div().text_body(&style).child(why)).children(about),
                    )
                    .child(facts)
                    .child(div().flex().items_center().gap(px(8.)).child(open).child(div().flex_1()).child(not_now))
                    .into_any_element()
            }
            Some(WaitsFor::Question { question, details, choices }) => {
                let choices: Vec<_> = choices
                    .into_iter()
                    .enumerate()
                    .map(|(place, choice)| {
                        let words = SharedString::from(choice.clone());
                        choice_row(("choice", place), &style)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer(id, Answer::Text { text: choice.clone() }, cx);
                            }))
                            .child(div().flex_1().text_body(&style).child(words))
                    })
                    .collect();
                let hint = if choices.is_empty() { "Type your reply below" } else { "Or type a reply below" };
                let details = (!details.is_empty()).then(|| div().text_note(&style).child(details));
                card.child(head(Icon::Assistant, question))
                    .children(details)
                    .when(!choices.is_empty(), |this| this.child(div().flex().flex_col().gap(px(8.)).children(choices)))
                    .child(div().text_caption(&style).child(hint))
                    .into_any_element()
            }
            Some(WaitsFor::WhoSees { question, details, choices }) => {
                let this = cx.weak_entity();
                let on_pick = Rc::new(move |viewers: Viewers, _: &mut Window, cx: &mut App| {
                    _ = this.update(cx, |this, cx| this.answer(id, Answer::SeenBy { viewers }, cx));
                });
                let details =
                    (!details.is_empty()).then(|| div().text_note(&style).text_color(c.text_secondary).child(details));
                card.child(head(Icon::Eye, question))
                    .children(details)
                    .child(who_sees(&choices, on_pick, cx))
                    .child(div().text_caption(&style).child("Or type a reply below"))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    /// The folders that the person may mean, those on the computer first that the AI has in mind.
    fn folders_to_choose(&self, call: Uuid, wanted: Option<&str>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        const MOST_PROJECTS: usize = 3;
        let style = cx.style();
        let c = &style.colors;
        let (ready, others) = hands::computers(cx);
        let wanted = wanted.map(str::to_lowercase);
        let is_wanted = |name: &str| wanted.as_ref().is_some_and(|wanted| *wanted == name.to_lowercase());
        let names: HashMap<_, _> = ready.iter().map(|(id, _)| (*id, hands::own_name(*id, cx))).collect();
        let rank = |id: &Uuid| !names.get(id).is_some_and(|name| is_wanted(name));
        let row = |number: usize, icon: Icon, name: SharedString, note: SharedString| {
            choice_row(("folder", number), &style)
                .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
                .child(div().min_w_0().truncate().text_body(&style).child(name))
                .child(div().flex_1())
                .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(note))
        };
        let known = kept::<Assistant>(cx).map(|assistant| {
            let projects = assistant.read(cx).projects().filter(|project| !project.archived);
            let mut known: Vec<_> = projects.filter_map(|project| project.computer.clone()).collect();
            known.retain(|computer| names.contains_key(&computer.device_id));
            known.sort_by_key(|computer| rank(&computer.device_id));
            known.truncate(MOST_PROJECTS);
            known
        });
        let mut rows = Vec::new();
        for computer in known.unwrap_or_default() {
            let (name, note) = (hands::name(&computer.folder), hands::on_which(&computer, cx));
            let folder = computer.folder.clone();
            rows.push(row(rows.len(), Icon::Folder, name, note).on_click(cx.listener(move |this, _, _, cx| {
                this.use_folder(call, computer.device_id, folder.clone(), cx);
            })));
        }
        let mut ready = ready;
        ready.sort_by_key(|(id, _)| rank(id));
        for (computer, name) in ready {
            let icon = if computer == hands::here(cx) { Icon::Search } else { Icon::Laptop };
            rows.push(row(rows.len(), icon, "Select a folder".into(), name).on_click(cx.listener(
                move |_, _, window, cx| {
                    let chosen = hands::pick_folder(computer, window, cx);
                    cx.spawn(async move |this, cx| {
                        let Some(folder) = chosen.await else { return };
                        let _ = this.update(cx, |this, cx| this.use_folder(call, computer, folder, cx));
                    })
                    .detach();
                },
            )));
        }
        for (name, why) in others.into_iter().filter(|(name, _)| is_wanted(name)) {
            let row = row(rows.len(), Icon::Laptop, name, why.into());
            rows.push(row.on_click(|_, _, cx| hands::show_computers(cx)));
        }
        rows.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// Answers with a folder as soon as its computer has it ready.
    fn use_folder(&mut self, call: Uuid, computer: Uuid, folder: String, cx: &mut Context<Self>) {
        let chosen = hands::choose(computer, folder, cx);
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            this.update(cx, |this, cx| match chosen {
                Ok(computer) => this.answer(call, Answer::Folder { computer }, cx),
                Err(why) => Assistant::listening(cx).update(cx, |assistant, cx| assistant.fails(why, cx)),
            })
        })
        .detach();
    }

    /// Opens the sign-in over the chat, where "Try again" is waiting afterwards.
    fn sign_in_again(&mut self, provider: String, window: &mut Window, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let settings = online(cx, async move { ai.own_settings().await });
        cx.spawn_in(window, async move |this, cx| {
            let settings = settings.await;
            this.update_in(cx, |this, window, cx| match settings {
                Ok(settings) => {
                    let provider = settings.providers.into_iter().find(|one| one.name == provider);
                    match provider.and_then(|provider| provider.account) {
                        Some(account) => {
                            hub_accounts_ui::look_at(account.id, hub_accounts_ui::Look::SignIn, window, cx);
                        }
                        // It has been removed since, and can be added there.
                        None => go_to_part(AI_MODELS, OWN_MODELS, cx),
                    }
                }
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn problem(&mut self, problem: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let has_stopped = self.conversation().is_some_and(|c| c.state == ConversationState::Failed);
        if !has_stopped {
            return aside(Icon::Clock, problem, cx).into_any_element();
        }
        let (others, leaves) = self.others(cx);
        let is_limit = problem == LIMIT_REACHED;
        let may_raise = cx.global::<Account>().me.role.is_in_charge();
        let words = match leaves {
            _ if is_limit && !may_raise => format!("{problem}. An administrator can raise the limit."),
            true => format!("{problem}. If you switch models, this chat is sent to a cloud provider."),
            false => problem.to_string(),
        };
        let raise = Button::new("raise", "Raise the limit").on_click(|_, _, cx| go_to_part(AI_MODELS, LIMITS, cx));
        let sign_in = is_signed_out_of(&problem).map(|provider| {
            let provider = provider.to_owned();
            Button::new("sign-in", "Sign in again")
                .on_click(cx.listener(move |this, _, window, cx| this.sign_in_again(provider.clone(), window, cx)))
        });
        let others = others.into_iter().enumerate().map(|(place, name)| {
            Button::new(("other", place), format!("Continue with {name}"))
                .on_click(cx.listener(move |this, _, _, cx| this.go_on_with(name.clone(), cx)))
        });
        Notice::new(Tone::Caution, "The assistant couldn't finish")
            .text(words)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .pt(px(8.))
                    .children((is_limit && may_raise).then_some(raise))
                    .children(sign_in)
                    .child(Button::new("go-on", "Try again").on_click(cx.listener(|this, _, _, cx| this.go_on(cx))))
                    .children(others),
            )
            .into_any_element()
    }
}

/// One of several answers to choose from.
pub(crate) fn choice_row(id: impl Into<ElementId>, style: &Style) -> Stateful<Div> {
    let c = &style.colors;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(14.))
        .min_h(px(42.))
        .rounded(px(12.))
        .border_1()
        .border_color(c.control_border)
        .bg(c.control)
        .hover(|this| this.bg(c.control_hover).border_color(c.accent_text.opacity(0.5)))
        .active(|this| this.bg(c.control_pressed))
}

/// Of which files a card is: those of one turn on one computer.
type CardKey = (usize, Option<Uuid>);

fn card_of(turn: usize, changed: &Changed) -> CardKey {
    (turn, changed.on.as_ref().map(|on| on.device_id))
}

/// What somebody is asked about, in sentences and lists.
fn plain(text: &str, style: &Style) -> Div {
    let c = &style.colors;
    div()
        .w_full()
        .px(px(14.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(c.subtle_hover)
        .text_body(style)
        .text_color(c.text)
        .child(text.trim().to_owned())
}

/// Words that belong to somebody else or go out to them, the way a mail program shows an email: who and what about on top,
/// then what it says.
fn letter(whole: &str, style: &Style) -> Div {
    let c = &style.colors;
    let (head, text) = whole.split_once("\n\n").unwrap_or(("", whole));
    let lines = head.lines().filter_map(|line| line.split_once(": ")).map(|(name, what)| {
        div()
            .flex()
            .gap(px(8.))
            .child(div().flex_none().w(px(56.)).text_color(c.text_tertiary).child(name.to_owned()))
            .child(div().flex_1().min_w_0().text_color(c.text).child(what.to_owned()))
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(c.subtle_hover)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(14.))
                .py(px(10.))
                .border_b_1()
                .border_color(c.divider)
                .text_caption(style)
                .children(lines.collect::<Vec<_>>()),
        )
        .child(div().px(px(14.)).py(px(12.)).text_reading(style).child(text.trim_end().to_owned()))
}

/// What somebody wrote, the way it looks in every chat.
pub fn said_bubble(
    id: u64,
    said: &Said,
    shape: Shape,
    is_faint: bool,
    writings: &mut Writings,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let says = in_message(true, cx, |cx| what_it_says(id, said, writings, cx));
    div()
        .relative()
        .min_w_0()
        .max_w(bubble::widest(&cx.style()))
        .when(is_faint, |this| this.opacity(0.7))
        .child(bubble::background(Side::Mine, bubble::corners(Side::Mine, shape.opens, shape.closes), 0., cx))
        .child(div().relative().px(bubble::BESIDE).py(px(8.)).child(says))
}

fn what_it_says(id: u64, said: &Said, writings: &mut Writings, cx: &mut App) -> Div {
    writings.hug(cx.style().metrics.measure);
    let words = (!said.text.is_empty()).then(|| writings.draw(id, &said.text, cx));
    let style = cx.style();
    let c = &style.colors;
    let has_more = !said.text.is_empty() || !said.files.is_empty();
    let pictures =
        (!said.pictures.is_empty()).then(|| {
            // One is large enough to see what it is, and several stand next to each other.
            let (widest, highest) = if said.pictures.len() == 1 { (280., 320.) } else { (150., 150.) };
            let shots =
                said.pictures.iter().map(move |shot| {
                    let width = f32::min(widest, highest * shot.shape);
                    div().flex_none().w(px(width)).h(px(width / shot.shape)).rounded(px(9.)).overflow_hidden().children(
                        picture(shot).map(|it| img(it).size_full().object_fit(ObjectFit::Cover).rounded(px(9.))),
                    )
                });
            // As close to the edge of the bubble as it gets, which is where words have more room.
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .mx(px(-9.))
                .mt(px(-3.))
                .mb(px(if has_more { 7. } else { -3. }))
                .children(shots)
        });
    let files = said.files.iter().enumerate().map(|(index, (file, name))| {
        let file = *file;
        div()
            .id(SharedString::from(format!("file-{id}-{index}")))
            .role(gpui_kit::Role::Button)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(10.))
            .bg(c.control)
            .hover(|this| this.bg(c.control_hover))
            .cursor_pointer()
            .text_body(&style)
            .child(Icon::File.size(px(16.)).flex_none())
            .child(div().min_w_0().truncate().child(SharedString::from(name.clone())))
            .on_click(move |_, _, cx| open_by_id(file, cx))
    });
    let files = (!said.files.is_empty()).then(|| {
        let below = !said.text.is_empty();
        div().flex().flex_col().items_start().gap(px(4.)).when(below, |this| this.pb(px(7.))).children(files)
    });
    div().children(pictures).children(files).children(words)
}

/// The small words under a message.
pub fn under(words: impl IntoElement, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .px(px(8.))
        .pt(px(5.))
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
        .child(words)
        .into_any_element()
}

pub fn clock(at: Timestamp) -> SharedString {
    hub_ui::region().time(at.to_zoned_datetime(jiff::tz::TimeZone::system()).time()).into()
}

pub fn message(content: Vec<Content>) -> NewMessage {
    let time_zone = jiff::tz::TimeZone::system().iana_name().map(str::to_owned);
    NewMessage { content, time_zone, ..Default::default() }
}

/// Where there is nothing to show yet. The icon of the assistant moves next to it, and a shimmer over the words would draw
/// the whole chat again for every picture of it.
pub fn begins(cx: &App) -> Div {
    let style = cx.style();
    let words = div().min_w_0().text_body(&style).text_color(style.colors.text_secondary).child("Thinking");
    div().flex().items_center().h(high(34.)).child(words)
}

/// Behind a step. Quiet if the AI went on and it worked in the end.
fn failure_note(words: String, is_over: bool, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let color = if is_over { style.colors.waiting_text } else { style.colors.text_tertiary };
    div().flex_none().text_caption(&style).text_color(color).child(words)
}

fn aside(icon: Icon, words: SharedString, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .flex()
        .gap(px(10.))
        .text_body(&style)
        .text_color(style.colors.text_tertiary)
        .child(icon.size(px(14.)).mt(px(3.)))
        .child(div().flex_1().min_w_0().child(words))
}

/// What somebody got, ready to be opened.
fn screen_card(index: usize, built: Built, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let note = match (built.is_changed, built.is_for_all) {
        (true, _) => "Updated",
        (_, true) => "Added for everyone at home",
        (_, false) => "Added for you",
    };
    let (name, radius) = (SharedString::from(built.name), px(18.));
    let title = name.clone();
    div()
        .id(("built", index))
        .relative()
        .flex()
        .items_center()
        .gap(px(14.))
        .w_full()
        .max_w(px(430.))
        .p(px(14.))
        .rounded(radius)
        .child(paper(radius))
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(move |_, _, cx| go_to_screen_called(name.clone(), cx))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded(px(13.))
                .bg(c.selected)
                .border_1()
                .border_color(c.selected_border)
                .child(Icon::Named("layout-grid").size(px(20.)).text_color(c.accent_text)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(title))
                .child(div().text_caption(&style).child(note)),
        )
        .child(div().text_body(&style).text_color(c.accent_text).child("Open"))
        .child(svg().path("icons/chevron-right.svg").flex_none().size(px(16.)).text_color(c.accent_text))
}

fn shortened(cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let line = || div().flex_1().h(px(1.)).bg(style.colors.divider);
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(6.))
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
        .child(line())
        .child("Earlier messages were summarized")
        .child(line())
}

/// What somebody should know before they sign in: what they have to do, where that is and who reads the pages.
fn sign_in_facts(sign_in: &SignIn, has_home: bool) -> Vec<(Icon, SharedString)> {
    let mut facts: Vec<(Icon, SharedString)> = Vec::new();
    if sign_in.site.is_empty() {
        let words = "You haven't used this website with your assistant before. Enter the address that you always use, and \
                     not one from the message.";
        facts.push((Icon::Info, words.into()));
    } else if sign_in.is_new {
        let words = format!(
            "You haven't used this website with your assistant before. Check that this is the right address: {}",
            sign_in.host()
        );
        facts.push((Icon::Info, words.into()));
    }
    facts.push(match sign_in.their_part {
        TheirPart::All => {
            let words =
                "You sign in yourself. Your hub remembers the steps for next time, but not your password or codes.";
            (Icon::Lock, words.into())
        }
        TheirPart::Secrets => {
            let words =
                "Your hub repeats the steps from last time. You do the rest, such as entering a password or code.";
            (Icon::Lock, words.into())
        }
        TheirPart::Passkey => {
            let words = "Your hub repeats the steps from last time. You confirm with your passkey.";
            (Icon::Key, words.into())
        }
        TheirPart::Approval => {
            let words = "Your hub repeats the steps from last time. You may have to approve it, such as in an app on \
                         your phone.";
            (Icon::Repeat, words.into())
        }
    });
    if !sign_in.through.is_empty() {
        let words = format!("The website uses {} to check who you are.", sign_in.through.join(" and "));
        facts.push((Icon::Shield, words.into()));
    }
    facts.push(match &sign_in.reader {
        Some(who) => {
            let words = format!("{who} reads the pages that your assistant opens there.");
            let how = "To use an AI at home instead, go to Settings > Connections.";
            (Icon::Eye, if has_home { format!("{words} {how}").into() } else { words.into() })
        }
        None => (Icon::Home, "An AI at home reads the pages, so they don't leave your home.".into()),
    });
    facts
}
