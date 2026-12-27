//! Files that somebody uploaded without choosing a place. The assistant finds one for each of them, and a card in the
//! corner of the page says where they are, who can see them there and what it wants to know, with the way back.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Task, Window, div, px};
use hub_app::{
    AI_MODELS, AccessChip, Account, AskHub, Doing, Front, Live, LiveAbout, Loaded, Says, Turns, did_not_work,
    done_doing, failure, go_to, is_looked_at, keep, now_doing, on_ai_news, on_change, open_thing_from_afar, show_live,
    words::listed,
};
use hub_client::{
    Error,
    protocol::{
        Audience, ChangeFile, File, FileKind,
        ai::{AiEvent, AiMaySee, AiSees, Answer, Approval, LetAiSee, TaskRun, Undone, handling::Handling},
        notices::{Thing, ThingKind},
        search::Named,
        wiki::Topic,
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, FileIcon, Icon, Kind, LineAbove, Reachable as _, Scrolls, StyledText, Sure,
    glass, motion::Appears, smooth,
};
use hub_views::{
    ai_sees::{asked, question},
    files::{
        organized::{Batch, Placed, Spot, Stage, batches, names, unfinished},
        places::{Folders, Where},
    },
};
use uuid::Uuid;

use crate::{
    files::{FILES, go_from_here, open_from_anywhere, places::AllFolders},
    photos::PHOTOS,
};

/// For [`now_doing`].
const DOING: &str = "organizing";
/// For [`show_live`].
const ENDED: &str = "organized";
/// Changes often come a few at a time.
const PAUSE: Duration = Duration::from_millis(250);
/// So many uploads fit on the card, the newest first.
const MOST: usize = 3;
/// So many files of one place are listed, each with its name.
const LISTED: usize = 4;
/// What is under a title begins where its words do.
const INDENT: f32 = 36.;

/// What happens to the files of whoever is signed in. All windows share it.
pub struct Organizer {
    /// Those that the card is about, until somebody closes it.
    ids: Vec<Uuid>,
    handling: Loaded<Handling>,
    loads: Rc<Turns<Self>>,
    /// Which AI does it, and whether it may. None on a hub that can't do that yet.
    ai: Option<AiMaySee>,
    /// The question that somebody has just answered, so that it goes away at once.
    answered: Option<Uuid>,
    /// What could not be undone, by the conversation that it was done in.
    stayed: HashMap<Uuid, SharedString>,
    trouble: Option<SharedString>,
    /// Somebody has seen that it began, and wants to know how it ends.
    was_working: bool,
    folders: Entity<AllFolders>,
}

impl Organizer {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            on_ai_news(cx, |this: &mut Self, event, cx| match event {
                AiEvent::Reload | AiEvent::ModelChosen { .. } => {
                    this.ask_what_ai_may(cx);
                    this.load(cx);
                }
                AiEvent::HandlingChanged => this.load(cx),
                _ => {}
            });
            // The hub tells this when somebody chooses another model, or what it may look at.
            on_change(cx, &["order"], |this: &mut Self, cx| this.ask_what_ai_may(cx));
            // People can move or rename one of them, too.
            on_change(cx, &["files"], |this: &mut Self, cx| {
                if !this.ids.is_empty() {
                    this.load(cx);
                }
            });
            let folders = AllFolders::of(cx);
            cx.observe(&folders, |_, _, cx| cx.notify()).detach();
            let this = Self {
                folders,
                was_working: false,
                ids: Vec::new(),
                handling: Loaded::Loading,
                loads: Rc::new(Turns::new(Self::fetch)),
                ai: None,
                answered: None,
                stayed: HashMap::new(),
                trouble: None,
            };
            this.ask_what_ai_may(cx);
            this.load(cx);
            this
        })
    }

    /// Whether there is an AI that could do it.
    pub fn is_there(&self) -> bool {
        self.ai.as_ref().is_some_and(|ai| ai.model.is_some())
    }

    /// Whether the AI may do it.
    pub fn is_allowed(&self) -> bool {
        self.is_there() && self.ai.as_ref().is_some_and(|ai| ai.allowed)
    }

    /// Whether this is what happens to an upload if nobody says anything else. It is not once they have said no.
    pub fn is_usual(&self) -> bool {
        self.is_there() && self.ai.as_ref().is_some_and(|ai| ai.allowed || ai.asks)
    }

    fn ask_what_ai_may(&self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.may_see().await }, |this, answer, cx| {
            if let Ok(all) = answer {
                this.set_ai(all, cx);
            }
        })
        .detach();
    }

    fn set_ai(&mut self, all: Vec<AiMaySee>, cx: &mut Context<Self>) {
        let new = all.into_iter().find(|one| one.what == AiSees::Uploads);
        if self.ai != new {
            self.ai = new;
            cx.notify();
        }
    }

    /// Goes on with `then` if the AI may read what somebody uploads, and with `or` if not. Before anything goes to a model
    /// outside of the home for the first time, people see who gets what.
    pub fn when_allowed(
        then: impl Fn(&mut Window, &mut App) + 'static,
        or: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let this = Self::of(cx);
        if this.read(cx).is_allowed() {
            return then(window, cx);
        }
        let Some(ai) = this.read(cx).ai.clone() else { return or(window, cx) };
        let Some(text) = asked(AiSees::Uploads, &[&ai]) else { return or(window, cx) };
        let title = question(AiSees::Uploads, &[&ai]);
        let asked_in = window.window_handle();
        let answer = |allowed: bool, go_on: Rc<dyn Fn(&mut Window, &mut App)>| {
            let this = this.clone();
            move |cx: &mut App| {
                this.update(cx, |this, cx| this.allow(allowed, cx));
                // The question has to be gone before something else opens.
                let go_on = go_on.clone();
                cx.defer(move |cx| {
                    let _ = asked_in.update(cx, |_, window, cx| go_on(window, cx));
                });
            }
        };
        let (yes, no) = (answer(true, Rc::new(then)), answer(false, Rc::new(or)));
        Sure::either(title, text, ("Allow", yes), ("Don't allow", no), window, cx);
    }

    fn allow(&mut self, allowed: bool, cx: &mut Context<Self>) {
        // Seen at once. The hub says the same a moment later.
        if let Some(ai) = &mut self.ai {
            (ai.allowed, ai.asks) = (allowed, false);
        }
        let ai = Account::session(cx).ai();
        let choice = LetAiSee { what: AiSees::Uploads, space: Audience::Private, allowed };
        cx.ask(async move { ai.let_see(choice).await }, |this, answer, cx| match answer {
            Ok(all) => this.set_ai(all, cx),
            Err(error) => {
                did_not_work("Couldn't save your choice.", &error, cx);
                this.ask_what_ai_may(cx);
            }
        })
        .detach();
        cx.notify();
    }

    fn load(&self, cx: &mut Context<Self>) {
        self.loads.clone().take(cx);
    }

    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let (session, ids) = (Account::session(cx), self.ids.clone());
        let ask = async move {
            let handling = session.ai().handling(&Topic::files()).await?;
            let known: HashSet<Uuid> = handling.handled.iter().map(|one| one.id).collect();
            // Whoever moves one before the assistant comes to it has found a place for it.
            let mut settled = Vec::new();
            for id in ids.into_iter().filter(|id| !known.contains(id)) {
                match session.file(id).await {
                    Ok(file) if file.unsorted => {}
                    Err(error) if !error.is_not_found() => return Err(error),
                    _ => settled.push(id),
                }
            }
            Ok((handling, settled))
        };
        let asked = cx.ask(ask, |this, answer, cx| this.show(answer, cx));
        cx.spawn(async move |_, cx| {
            asked.await;
            cx.background_executor().timer(PAUSE).await;
        })
    }

    fn show(&mut self, answer: Result<(Handling, Vec<Uuid>), Error>, cx: &mut Context<Self>) {
        // Without an answer, what was there stays. The hub says when it is there again.
        let Ok((handling, settled)) = answer else { return };
        if self.handling.ready().is_none() {
            self.ids.extend(unfinished(&handling));
        }
        self.ids.retain(|id| !settled.contains(id));
        self.handling = Loaded::Ready(handling);
        self.tell(cx);
        cx.notify();
    }

    /// These have just been uploaded for the assistant to organize.
    pub fn add(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        // What was finished before is no longer interesting.
        let is_over = |batch: &Batch| !matches!(batch.stage(), Stage::Working | Stage::Asks);
        let over: HashSet<Uuid> = self.batches().iter().filter(|batch| is_over(batch)).flat_map(Batch::ids).collect();
        self.ids.retain(|id| !over.contains(id) && !ids.contains(id));
        self.ids.extend(ids);
        self.trouble = None;
        self.load(cx);
        self.tell(cx);
        cx.notify();
    }

    /// Asks the assistant to find a place for files and folders that are on the hub already.
    pub fn organize(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let ask = async move {
            let change = ChangeFile { unsorted: Some(true), ..ChangeFile::default() };
            let mut asked = Vec::new();
            for id in ids {
                match session.change_file(id, &change).await {
                    Ok(_) => asked.push(id),
                    // It was deleted meanwhile.
                    Err(error) if error.is_not_found() => {}
                    Err(error) => return (asked, Some(error)),
                }
            }
            (asked, None)
        };
        cx.ask(ask, |this, (asked, error), cx| {
            this.add(asked, cx);
            this.trouble = error.map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
    }

    /// Whether there is a card to show.
    pub fn has_card(&self) -> bool {
        self.trouble.is_some() || !self.batches().is_empty()
    }

    fn batches(&self) -> Vec<Batch> {
        let nothing = Handling::default();
        batches(self.handling.ready().unwrap_or(&nothing), &self.ids)
    }

    /// Lets the rest of the app know, for people who do something else meanwhile.
    fn tell(&mut self, cx: &mut Context<Self>) {
        if !Account::is_in(cx) {
            return;
        }
        let all = self.batches();
        let is_working = self.is_allowed() && all.iter().any(|batch| batch.stage() == Stage::Working);
        let has_ended = std::mem::replace(&mut self.was_working, is_working) && !is_working;
        if is_working {
            let open: Rc<dyn Fn(&mut App)> = Rc::new(|cx| go_to(FILES.id, cx));
            let name = "Organizing files".into();
            return now_doing(Doing { id: DOING, name, words: "".into(), share: None, place: FILES.id, open }, cx);
        }
        let Some(batch) = all.first().filter(|_| has_ended) else { return done_doing(DOING, None, cx) };
        let (title, words) = (SharedString::from(batch.title()), SharedString::from(self.in_words(batch, cx)));
        done_doing(DOING, Some((title.clone(), words.clone())), cx);
        // The card is on these pages.
        if [FILES, PHOTOS].iter().any(|page| is_looked_at(page.id, cx)) {
            return;
        }
        let front = Front::Icon(if batch.stage() == Stage::Failed { Icon::Error } else { Icon::Success });
        let live = Live::new(ENDED, LiveAbout::Progress, front, Says::openly(title, words), |cx| go_to(FILES.id, cx));
        show_live(Live { large_for: Duration::from_secs(10), ..live }, cx);
    }

    /// What there is to say about it in one line: what the assistant wants to know, or where the files are.
    fn in_words(&self, batch: &Batch, cx: &App) -> String {
        if let Some(question) = batch.run.as_ref().and_then(|run| run.question.clone()) {
            return question;
        }
        let folders = self.folders.read(cx);
        listed(batch.places().iter().map(|placed| name_of(&placed.spot, folders)).collect::<Vec<_>>())
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.ids.clear();
        self.trouble = None;
        cx.notify();
    }

    fn answer(&mut self, call: Uuid, answer: Answer, cx: &mut Context<Self>) {
        (self.answered, self.trouble) = (Some(call), None);
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.answer(call, &answer).await }, |this, answer, cx| {
            if let Err(error) = answer {
                (this.answered, this.trouble) = (None, Some(failure(&error, cx)));
                cx.notify();
            }
        })
        .detach();
        cx.notify();
    }

    fn undo(&mut self, talk: Uuid, cx: &mut Context<Self>) {
        self.trouble = None;
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.undo_run(talk).await }, move |this, answer, cx| {
            match answer {
                Ok(Undone { stayed: 0, out_of_reach: 0 }) => {}
                Ok(undone) => drop(this.stayed.insert(talk, undone.in_words().into())),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            this.load(cx);
            cx.notify();
        })
        .detach();
    }
}

/// What a place is called, without who can see it. That stands beside it.
fn name_of(spot: &Spot, folders: &Folders) -> String {
    match spot {
        Spot::Photos(_) => "Photos".into(),
        Spot::Trash => "Trash".into(),
        Spot::Folder(place) => folders.way_within(place).unwrap_or_else(|| "Not in a folder".into()),
    }
}

fn open_spot(spot: &Spot, window: &mut Window, cx: &mut App) {
    match spot {
        Spot::Photos(_) => go_to(PHOTOS.id, cx),
        Spot::Trash => go_from_here(Where::Trash, None, window, cx),
        Spot::Folder(place) => go_from_here(place.clone(), None, window, cx),
    }
}

/// A number for the ids of what is drawn for it.
fn number(id: Uuid) -> u64 {
    id.as_u64_pair().1
}

impl Organizer {
    /// What there is to do about all of it.
    fn deeds(&self, batch: &Batch, run: &TaskRun, cx: &Context<Self>) -> Div {
        let (talk, stage) = (run.conversation, batch.stage());
        let small = |button: Button| button.small();
        let undo = (run.can_undo && stage != Stage::Asks).then(|| {
            small(Button::new(("undo", number(talk)), "Undo").icon(Icon::Undo))
                .on_click(cx.listener(move |this, _, _, cx| this.undo(talk, cx)))
        });
        let again = matches!(stage, Stage::Failed | Stage::Undone).then(|| {
            let ids: Vec<Uuid> =
                batch.files.iter().filter(|file| file.trashed_at.is_none()).map(|file| file.id).collect();
            let name = if stage == Stage::Failed { "Try again" } else { "Organize again" };
            small(Button::new(("again", number(talk)), name).icon(Icon::Refresh))
                .on_click(cx.listener(move |this, _, _, cx| this.organize(ids.clone(), cx)))
        });
        let chat = Thing::new(ThingKind::Chat, talk);
        let open = small(Button::new(("chat", number(talk)), "Open chat").kind(Kind::Subtle))
            .on_click(move |_, _, cx| open_thing_from_afar(&chat, cx));
        let is_alone = undo.is_none() && again.is_none();
        let row = div().flex().items_center().gap(px(8.)).children(undo).children(again).child(open);
        // Nobody sees where this button begins, so its words begin where all others do.
        row.when(is_alone, |this| this.ml(-Button::SMALL_EDGE))
    }

    /// What the assistant may only do after a yes, or wants to know.
    fn question(&self, run: &TaskRun, cx: &Context<Self>) -> Option<Div> {
        let question = run.question.clone()?;
        if run.approval.as_ref().is_some_and(|approval| self.answered == Some(approval.call)) {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let buttons = div().flex().items_center().gap(px(8.)).pt(px(8.));
        let buttons = match &run.approval {
            Some(Approval { call, .. }) => {
                let call = *call;
                let button = |id: &'static str, label: &'static str, answer: Answer| {
                    Button::new((id, number(call)), label)
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| this.answer(call, answer.clone(), cx)))
                };
                buttons.child(button("allow", "Allow", Answer::AllowOnce).primary()).child(button(
                    "deny",
                    "Don't allow",
                    Answer::Deny { text: String::new() },
                ))
            }
            None => {
                let chat = Thing::new(ThingKind::Chat, run.conversation);
                let answer = Button::new(("answer", number(run.conversation)), "Answer").small().primary();
                buttons.child(answer.on_click(move |_, _, cx| open_thing_from_afar(&chat, cx)))
            }
        };
        let details = run.approval.as_ref().map(|approval| approval.details.trim().to_owned());
        let details = details.filter(|details| !details.is_empty()).map(|details| {
            div().pt(px(2.)).text_caption(&style).text_color(c.text_secondary).line_clamp(6).child(details)
        });
        Some(
            div()
                .mt(px(12.))
                .p(px(12.))
                .rounded(px(12.))
                .bg(c.waiting_text.opacity(if style.dark { 0.14 } else { 0.09 }))
                .child(div().text_label(&style).child(question))
                .children(details)
                .child(buttons),
        )
    }

    /// One place with what is in it now. Everything on it opens.
    fn placed(&self, index: usize, batch: &Batch, placed: &Placed<'_>, cx: &Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let icon = match &placed.spot {
            Spot::Photos(_) => Icon::Photos.size(px(16.)).text_color(c.text_secondary).into_any_element(),
            Spot::Trash => Icon::Delete.size(px(16.)).text_color(c.text_secondary).into_any_element(),
            Spot::Folder(_) => FileIcon::folder().size(px(16.)).into_any_element(),
        };
        let id = placed.files.first().map(|file| number(file.id)).unwrap_or_default();
        let access = placed.files.first().filter(|_| placed.spot != Spot::Trash);
        let access = access.map(|file| AccessChip::new(("access", id), Named::file(file.id), placed.space).plain());
        let spot = placed.spot.clone();
        let head = div()
            .id(("place", id))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .hover(|this| this.bg(c.subtle_hover))
            .as_button(format!("Open {}", name_of(&placed.spot, self.folders.read(cx))), cx)
            .on_click(move |_, window, cx| open_spot(&spot, window, cx))
            .child(div().flex_none().child(icon))
            .child(div().min_w_0().truncate().text_label(&style).child(name_of(&placed.spot, self.folders.read(cx))));
        // With a single file, there is room for what it is.
        let is_alone = batch.files.len() == 1;
        // One more takes no more room than saying that there is one.
        let listed = if placed.files.len() <= LISTED + 1 { placed.files.len() } else { LISTED };
        let files = placed.files[..listed].iter().map(|file| self.file(batch, file, is_alone, cx));
        let files: Vec<AnyElement> = files.collect();
        let more = (listed < placed.files.len()).then(|| {
            let words = format!("and {}", names(&placed.files[listed..]));
            let words = if placed.files.len() - listed > 4 {
                format!("and {} more", placed.files.len() - listed)
            } else {
                words
            };
            div().pl(px(32.)).py(px(2.)).text_caption(&style).text_color(c.text_tertiary).child(words)
        });
        div()
            .when(index > 0, |this| this.mt(px(6.)))
            .child(div().flex().items_center().gap(px(6.)).child(head).children(access))
            .children(files)
            .children(more)
    }

    fn file(&self, batch: &Batch, file: &File, with_words: bool, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let aside = batch.aside(file);
        let aside =
            aside.map(|words| div().flex_1().min_w(px(40.)).truncate().text_color(c.text_tertiary).child(words));
        let about = Some(&file.about).filter(|about| with_words && !about.is_empty());
        let about = about.map(|about| div().text_color(c.text_secondary).line_clamp(3).child(about.clone()));
        let (shown, is_gone) = (file.clone(), file.trashed_at.is_some());
        div()
            .id(("file", number(file.id)))
            .ml(px(24.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(8.))
            .text_caption(&style)
            .text_color(c.text)
            .when(!is_gone, |this| {
                this.hover(|this| this.bg(c.subtle_hover)).on_click(move |_, window, cx| match shown.kind {
                    FileKind::Photo | FileKind::Video => open_from_anywhere(&shown, cx),
                    FileKind::Folder => go_from_here(Where::Folder(shown.id), None, window, cx),
                    _ => go_from_here(Where::around(&shown), Some(shown.id), window, cx),
                })
            })
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().min_w_0().max_w_full().truncate().child(file.name.clone()))
                    .children(aside),
            )
            .children(about)
            .into_any_element()
    }

    fn batch(&self, index: usize, batch: &Batch, cx: &Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let stage = batch.stage();
        // Without an AI, nothing goes on.
        let is_stuck = stage == Stage::Working && batch.run.is_none() && !self.is_allowed();
        let id = batch.run.as_ref().map(|run| number(run.conversation)).unwrap_or_default();
        let sign = match stage {
            Stage::Failed => Icon::Warning.size(px(22.)).text_color(c.critical).into_any_element(),
            Stage::Undone => Icon::Undo.size(px(22.)).text_color(c.text_secondary).into_any_element(),
            _ if is_stuck => Icon::Success.size(px(22.)).text_color(c.text_secondary).into_any_element(),
            _ => {
                let is_working = stage == Stage::Working;
                AssistantIcon::new(("organizes", id), px(22.)).working(is_working).into_any_element()
            }
        };
        let summary = batch.run.as_ref().map(|run| run.summary.trim()).filter(|words| !words.is_empty());
        let stayed = batch.run.as_ref().and_then(|run| self.stayed.get(&run.conversation)).cloned();
        let words: SharedString = match stage {
            _ if is_stuck && self.is_there() => "They're in your private files.".into(),
            _ if is_stuck => {
                "They're in your private files. Set up an AI model to organize uploads automatically.".into()
            }
            Stage::Working if batch.has_begun() => "".into(),
            Stage::Working => "Private until you share them.".into(),
            Stage::Asks => "".into(),
            Stage::Done => summary.unwrap_or_default().to_owned().into(),
            Stage::Failed => summary.unwrap_or("The files are still in your private files.").to_owned().into(),
            Stage::Undone => stayed.unwrap_or_else(|| "The files are back where they were.".into()),
        };
        let title = match is_stuck {
            true => batch.title().replacen("Organizing", "Uploaded", 1),
            false => batch.title(),
        };
        let close = (index == 0).then(|| {
            Button::icon_only("organizer-close", Icon::Close, "Close")
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
        });
        let head =
            div()
                .flex()
                .items_start()
                .gap(px(14.))
                .child(div().flex_none().pt(px(1.)).child(sign))
                .child(div().flex_1().min_w_0().child(div().text_strong(&style).child(title)).when(
                    !words.is_empty(),
                    |this| {
                        this.child(div().text_caption(&style).text_color(c.text_secondary).line_clamp(4).child(words))
                    },
                ))
                .children(close);
        let has_places = matches!(stage, Stage::Done | Stage::Asks) || stage == Stage::Working && batch.has_begun();
        let places = if has_places { batch.places() } else { Vec::new() };
        let places = places.iter().enumerate().map(|(index, placed)| self.placed(index, batch, placed, cx));
        let places: Vec<Div> = places.collect();
        let places = (!places.is_empty()).then(|| {
            // Its rows begin a little before the words, so that the words of both begin at the same place.
            let list = div().id(("places", id)).max_h(px(320.)).scrolls().children(places);
            div().mt(px(10.)).ml(px(INDENT - 8.)).child(list).into_any_element()
        });
        let question = batch.run.as_ref().filter(|_| stage == Stage::Asks).and_then(|run| self.question(run, cx));
        let deeds = match &batch.run {
            Some(run) if stage != Stage::Working => Some(self.deeds(batch, run, cx)),
            None if is_stuck && !self.is_there() && cx.global::<Account>().me.role.is_in_charge() => {
                let models = Button::new("set-up-ai", "AI models").small();
                Some(div().flex().child(models.on_click(|_, _, cx| go_to(AI_MODELS, cx))))
            }
            _ => None,
        };
        let deeds = deeds.map(|deeds| div().mt(px(12.)).ml(px(INDENT)).child(deeds).into_any_element());
        let question = question.map(|question| div().ml(px(INDENT)).child(question).into_any_element());
        div()
            .p(px(16.))
            .when(index > 0, |this| this.line_above(&style))
            .child(head)
            .child(smooth(("organized", id)).children(places.into_iter().chain(question).chain(deeds)))
    }
}

impl Render for Organizer {
    /// The card, for [`Uploads`](crate::uploads::Uploads) to put in its corner.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let batches = self.batches();
        if batches.is_empty() && self.trouble.is_none() {
            return div();
        }
        let style = cx.style();
        let shown = batches.iter().take(MOST).enumerate();
        let shown: Vec<AnyElement> =
            shown.map(|(index, batch)| self.batch(index, batch, cx).into_any_element()).collect();
        let trouble = self.trouble.clone().map(|words| {
            let words = div().text_caption(&style).text_color(style.colors.critical).child(words);
            div().px(px(16.)).pb(px(14.)).child(words).into_any_element()
        });
        let radius = px(20.);
        let card = div().id("organizer").occlude().relative().w(px(400.)).rounded(radius).child(glass(radius)).child(
            div().relative().child(smooth("organized").from_bottom(true).children(shown.into_iter().chain(trouble))),
        );
        div().child(card.alerts("organizer-comes"))
    }
}
