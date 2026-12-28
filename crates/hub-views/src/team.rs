//! Who worked on something together, side by side on one line of time: a lane for each of them, a block for each thing that
//! they did, and a line from one lane to another one for each message.
//!
//! Times when nobody does anything are cut short, because a chat can go on days later and what matters are the few minutes
//! in which something happened.

use std::time::Duration;

use hub_protocol::{
    ai::{
        ConversationKind, ConversationState,
        team::{Member, Passed, Span, SpanKind, Team},
    },
    plan::WorkPlan,
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::conversation::{StepKind, in_the_past};

/// A pause is cut short if it is longer than this, and than a part of all the work.
const LONGEST_PAUSE: f64 = 45.;
const PART_OF_ALL: f64 = 0.12;
/// How wide it is then.
const PAUSE: f32 = 26.;
/// The line covers at least so many seconds, so that the first ones don't fill all of it.
const LEAST_SECONDS: f64 = 40.;

/// Blocks have a little room between them, and are never too narrow to be seen.
const GAP: f32 = 2.;
const NARROWEST: f32 = 4.;
/// Lines that would lie on top of each other stand this far apart.
const BESIDE: f32 = 8.;

/// Which moment is where, for a line that is so wide.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    stretches: Vec<Stretch>,
    scale: f64,
    room: f32,
}

/// A time in which somebody did something.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stretch {
    from: Timestamp,
    seconds: f64,
    x: f32,
}

fn seconds(from: Timestamp, until: Timestamp) -> f64 {
    until.duration_since(from).as_secs_f64()
}

impl Axis {
    /// For everything that these teams did until `now`.
    pub fn of(teams: &[Team], now: Timestamp, room: f32) -> Self {
        let spans = teams.iter().flat_map(|team| &team.members).flat_map(|member| &member.spans);
        let times = spans.map(|span| (span.from, span.until.unwrap_or(now)));
        let said = teams.iter().flat_map(|team| &team.messages).map(|message| (message.at, message.at));
        Self::new(times.chain(said), room)
    }

    fn new(times: impl Iterator<Item = (Timestamp, Timestamp)>, room: f32) -> Self {
        let mut times: Vec<_> = times.map(|(from, until)| (from, until.max(from))).collect();
        times.sort();
        let sum: f64 = times.iter().map(|(from, until)| seconds(*from, *until)).sum();
        let longest = LONGEST_PAUSE.max(sum * PART_OF_ALL);
        let mut busy: Vec<(Timestamp, Timestamp)> = Vec::new();
        for (from, until) in times {
            match busy.last_mut() {
                Some(last) if seconds(last.1, from) <= longest => last.1 = last.1.max(until),
                _ => busy.push((from, until)),
            }
        }
        let all: f64 = busy.iter().map(|(from, until)| seconds(*from, *until)).sum();
        // Many short times can leave no room for the pauses between them.
        let pauses = (PAUSE * busy.len().saturating_sub(1) as f32).min(room / 2.);
        let pause = pauses / busy.len().saturating_sub(1).max(1) as f32;
        let scale = f64::from(room - pauses) / all.max(LEAST_SECONDS);
        let mut x = 0.;
        let stretches = busy.into_iter().map(|(from, until)| {
            let stretch = Stretch { from, seconds: seconds(from, until), x };
            x += (stretch.seconds * scale) as f32 + pause;
            stretch
        });
        Self { stretches: stretches.collect(), scale, room }
    }

    /// Where this moment is. One in a pause is at its beginning.
    pub fn at(&self, moment: Timestamp) -> f32 {
        let Some(stretch) = self.stretches.iter().rfind(|stretch| stretch.from <= moment) else { return 0. };
        let into = seconds(stretch.from, moment).min(stretch.seconds);
        (stretch.x + (into * self.scale) as f32).min(self.room)
    }

    /// How long it takes until something that goes on has got wider by one point.
    pub fn pace(&self) -> Duration {
        Duration::from_secs_f64((1. / self.scale.max(f64::EPSILON)).clamp(0.1, 1.))
    }

    /// The pauses that were cut short: where each one is, how wide, and how long it was.
    pub fn pauses(&self) -> impl Iterator<Item = (f32, f32, SignedDuration)> {
        self.stretches.windows(2).map(|both| {
            let [before, after] = both else { unreachable!("there are two in each") };
            let x = before.x + (before.seconds * self.scale) as f32;
            let end = before.from + SignedDuration::from_secs_f64(before.seconds);
            (x, after.x - x, after.from.duration_since(end))
        })
    }

    /// The times to write on it, at least `apart` from each other: where something begins, and whole minutes in between.
    /// A time takes about half of that, so there is none where less is left before the end.
    pub fn marks(&self, apart: f32) -> Vec<(f32, Timestamp)> {
        const STEPS: [i64; 11] = [60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 43_200];
        let step = STEPS.into_iter().find(|step| *step as f64 * self.scale >= f64::from(apart)).unwrap_or(86_400);
        let mut marks: Vec<(f32, Timestamp)> = Vec::new();
        for (place, stretch) in self.stretches.iter().enumerate() {
            let next = self.stretches.get(place + 1).map_or(self.room, |next| next.x);
            let has_room = |(x, _): &(f32, _)| stretch.x - x >= apart && self.room - stretch.x >= apart / 2.;
            if !marks.last().is_none_or(has_room) {
                continue;
            }
            marks.push((stretch.x, stretch.from));
            let first = (stretch.from.as_second() / step + 1) * step;
            let last = stretch.from.as_second() + stretch.seconds as i64;
            for second in (first..=last).step_by(step as usize) {
                let Ok(moment) = Timestamp::from_second(second) else { break };
                let x = self.at(moment);
                if x - marks[marks.len() - 1].0 >= apart && next - x >= apart {
                    marks.push((x, moment));
                }
            }
        }
        marks
    }
}

/// What stands in a lane for one or several things that somebody did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub what: SpanKind,
    pub x: f32,
    pub width: f32,
    /// The first of the spans that it stands for, and how many there are.
    pub first: usize,
    pub count: usize,
    pub is_open: bool,
}

/// Which of several things matters most to somebody who sees only one of them.
fn weight(what: SpanKind) -> u8 {
    match what {
        SpanKind::Waits => 5,
        SpanKind::Fails => 4,
        SpanKind::Works => 3,
        SpanKind::Writes => 2,
        SpanKind::Thinks => 1,
        SpanKind::Other => 0,
    }
}

/// The blocks of a lane, from left to right. Several things in a row that are too short to be seen are one block. What is
/// next to something long keeps a block of its own, so that the long one still looks like what it is.
pub fn blocks(spans: &[Span], axis: &Axis, now: Timestamp) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for (place, span) in spans.iter().enumerate() {
        let (from, until) = (axis.at(span.from), axis.at(span.until.unwrap_or(now)));
        let is_open = span.until.is_none();
        let is_short = until - from < NARROWEST + GAP;
        if let Some(last) = blocks.last_mut() {
            // Each block is as wide as it has to be, so many short ones get further and further behind.
            let behind = last.x + last.width + GAP - from;
            if behind > NARROWEST + GAP || (behind >= 0. && is_short && last.width <= NARROWEST) {
                last.width = last.width.max(until - last.x - GAP);
                last.count += 1;
                last.is_open = is_open;
                if weight(span.what) > weight(last.what) {
                    last.what = span.what;
                }
                continue;
            }
        }
        let x = blocks.last().map_or(from, |last| from.max(last.x + last.width + GAP));
        let width = (until - x - GAP).max(NARROWEST);
        blocks.push(Block { what: span.what, x, width, first: place, count: 1, is_open });
    }
    blocks
}

/// A message on its way from one lane to another one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    /// Its place in [`Team::messages`].
    pub message: usize,
    pub x: f32,
    /// The lane it comes from. None if the person wrote it.
    pub from: Option<usize>,
    pub to: usize,
}

impl Line {
    fn covers(&self, lane: usize) -> bool {
        let from = self.from.unwrap_or(self.to);
        (from.min(self.to)..=from.max(self.to)).contains(&lane)
    }

    /// What one of them writes to several others at about the same time is a single line, with a dot for each of them.
    fn branches_off(&self, other: &Self) -> bool {
        self.from.is_some() && self.from == other.from && self.to != other.to && (self.x - other.x).abs() < BESIDE
    }

    fn is_in_the_way_of(&self, other: &Self) -> bool {
        if self.branches_off(other) {
            return false;
        }
        let from = other.from.unwrap_or(other.to);
        (self.x - other.x).abs() < BESIDE && (from.min(other.to)..=from.max(other.to)).any(|lane| self.covers(lane))
    }
}

/// The lines between the lanes of a team.
pub fn lines(team: &Team, axis: &Axis) -> Vec<Line> {
    let lane = |id: Uuid| team.members.iter().position(|member| member.is.conversation.id == id);
    let mut lines: Vec<Line> = Vec::new();
    for (message, passed) in team.messages.iter().enumerate() {
        let Some(to) = lane(passed.to) else { continue };
        let from = match passed.from {
            // Whoever sent it is gone.
            Some(id) if lane(id).is_none() => continue,
            Some(id) => lane(id),
            None => None,
        };
        let mut line = Line { message, x: axis.at(passed.at), from, to };
        if let Some(first) = lines.iter().find(|first| line.branches_off(first)) {
            line.x = first.x;
        }
        // As long as there is room beside those that are there already.
        for _ in 0..lines.len() {
            match lines.iter().find(|other| other.is_in_the_way_of(&line)) {
                Some(other) if other.x + BESIDE <= axis.room => line.x = other.x + BESIDE,
                _ => break,
            }
        }
        lines.push(line);
    }
    lines
}

/// Whether anyone of the team is at work, or waits for the person.
pub fn is_busy(team: &Team) -> bool {
    team.members.iter().any(|member| member.is.is_busy())
}

/// When the latest work of a team began: with the last words of the person before somebody got the latest task. A chat can
/// go on for days, and then this is what they want to see first. None if all of it is one work.
pub fn latest(team: &Team) -> Option<Timestamp> {
    let lead = team.members.first()?.is.conversation.id;
    let task = team.messages.iter().rfind(|passed| passed.from == Some(lead))?.at;
    let is_beginning = |passed: &&Passed| passed.from.is_none() && passed.to == lead && passed.at <= task;
    let begins = team.messages.iter().rfind(is_beginning)?.at;
    let is_earlier = |span: &Span| span.until.is_some_and(|until| until <= begins);
    team.members.iter().flat_map(|member| &member.spans).any(is_earlier).then_some(begins)
}

/// What a team did since then, without those that did nothing. The one that the others work for is always there.
pub fn since(team: &Team, begins: Timestamp) -> Team {
    let is_later = |span: &Span| span.until.is_none_or(|until| until > begins);
    let members = team.members.iter().enumerate().filter_map(|(place, member)| {
        let spans: Vec<_> = member.spans.iter().filter(|span| is_later(span)).cloned().collect();
        let is_there = place == 0 || !spans.is_empty() || member.is.is_busy();
        is_there.then(|| Member { spans, ..member.clone() })
    });
    let messages = team.messages.iter().filter(|passed| passed.at >= begins).cloned().collect();
    Team { members: members.collect(), messages, now: team.now }
}

/// The one that somebody most likely wants to see: whoever waits for them, then whoever works, then whoever was at work last.
pub fn foremost(team: &Team) -> Option<Uuid> {
    let helpers = || team.members.iter().skip(1);
    let is = |state| move |member: &&Member| member.is.conversation.state == state;
    let ended = |member: &&Member| member.spans.last().and_then(|span| span.until);
    let found =
        helpers().find(is(ConversationState::Waiting)).or_else(|| helpers().find(is(ConversationState::Working)));
    found.or_else(|| helpers().max_by_key(ended)).map(|member| member.is.conversation.id)
}

/// What a member of a team does right now, or how it ended.
pub fn now(team: &Team, member: &Member) -> String {
    let (helper, chat) = (&member.is, &member.is.conversation);
    let is_helped = || {
        let helps = |one: &Member| one.is.conversation.parent == Some(chat.id) && one.is.is_busy();
        chat.kind != ConversationKind::Helper && team.members.iter().any(helps)
    };
    match chat.state {
        ConversationState::Working => {
            // A step has its own words. While it thinks, the plan says what about.
            let planned = || {
                let plan = WorkPlan::read(member.plan.as_deref()?)?;
                plan.now().map(|(_, step)| step.text.clone())
            };
            helper.doing.clone().or_else(planned).unwrap_or_else(|| "Thinking".into())
        }
        ConversationState::Waiting => {
            let why = chat.asks.clone().or(chat.problem.clone()).or(helper.doing.clone());
            why.unwrap_or_else(|| "Waiting for an answer".into())
        }
        ConversationState::Failed => chat.problem.clone().unwrap_or_else(|| "Failed".into()),
        ConversationState::Idle if helper.was_stopped => "Stopped".into(),
        ConversationState::Idle if is_helped() => "Waiting for helpers".into(),
        ConversationState::Idle => "Done".into(),
    }
}

/// How far it is, such as `2 of 5`. None without a plan, and once it is done.
pub fn progress(member: &Member) -> Option<String> {
    let plan = WorkPlan::read(member.plan.as_deref()?).filter(|_| member.is.is_busy())?;
    Some(format!("{} of {}", plan.done(), plan.steps.len()))
}

/// So many things are named one by one about a block.
const MOST_NAMED: usize = 5;

/// What was done in a block, one thing in each line.
pub fn words(spans: &[Span], block: &Block) -> Vec<String> {
    let spans = &spans[block.first..block.first + block.count];
    let mut words: Vec<String> = Vec::new();
    for span in spans {
        let is_over = span.until.is_some();
        let steps = span.steps.iter().map(|step| match in_the_past(&step.title).filter(|_| is_over) {
            Some(did) => did,
            None => step.title.clone(),
        });
        let new: Vec<String> = match span.what {
            SpanKind::Waits => vec![if is_over { "Waited for you" } else { "Waiting for you" }.into()],
            SpanKind::Works | SpanKind::Fails => steps.collect(),
            SpanKind::Writes => vec![if is_over { "Wrote an answer" } else { "Writing" }.into()],
            SpanKind::Thinks | SpanKind::Other => vec![if is_over { "Thought" } else { "Thinking" }.into()],
        };
        for word in new {
            if !words.contains(&word) {
                words.push(word);
            }
        }
    }
    // Between its steps, it always thinks.
    if words.len() > 1 {
        words.retain(|word| word != "Thought");
    }
    if words.len() > MOST_NAMED {
        let more = words.len() - MOST_NAMED + 1;
        words.truncate(MOST_NAMED - 1);
        words.push(format!("{more} more"));
    }
    words
}

/// What a block is called, if there is only room for one thing: whatever took the longest of what gives it its color.
pub fn name(spans: &[Span], block: &Block, now: Timestamp) -> Option<String> {
    let took = |at: &usize| spans[*at].until.unwrap_or(now).duration_since(spans[*at].from);
    let is_it = |at: &usize| spans[*at].what == block.what;
    let first = (block.first..block.first + block.count).filter(is_it).max_by_key(took)?;
    words(spans, &Block { first, count: 1, ..*block }).into_iter().next()
}

/// The kinds of the steps in a block, each once.
pub fn kinds(spans: &[Span], block: &Block) -> Vec<StepKind> {
    let steps = spans[block.first..block.first + block.count].iter().flat_map(|span| &span.steps);
    let mut kinds = Vec::new();
    for step in steps {
        let kind = StepKind::named(&step.tool, &step.place);
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::{AiEffort, Conversation, Helper, team::SpanStep};

    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_798_372_800 + second).unwrap()
    }

    fn span(what: SpanKind, from: i64, until: Option<i64>) -> Span {
        Span { what, steps: vec![], from: at(from), until: until.map(at), entry: None }
    }

    fn member(number: u128, spans: Vec<Span>) -> Member {
        let conversation = Conversation {
            id: Uuid::from_u128(number),
            title: format!("Helper {number}"),
            kind: ConversationKind::Helper,
            parent: None,
            task: None,
            calls: vec![],
            state: ConversationState::Idle,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: None,
            computer: None,
            also_on: vec![],
            archived: false,
            created_at: at(0),
            updated_at: at(0),
        };
        let is = Helper {
            conversation,
            by: None,
            effort: AiEffort::High,
            doing: None,
            steps: 0,
            dollars: 0.,
            milliseconds: 0,
            was_stopped: false,
        };
        Member { is, said: None, plan: None, spans }
    }

    fn passed(from: Option<u128>, to: u128, second: i64) -> Passed {
        Passed {
            from: from.map(Uuid::from_u128),
            to: Uuid::from_u128(to),
            at: at(second),
            text: String::new(),
            entry: Uuid::nil(),
        }
    }

    #[test]
    fn a_long_pause_takes_little_room() {
        use SpanKind::{Thinks, Works};
        let spans = vec![span(Works, 0, Some(100)), span(Thinks, 110, Some(150)), span(Works, 7350, Some(7400))];
        let team = Team { members: vec![member(1, spans)], messages: vec![], now: at(7400) };
        let axis = Axis::of(&[team], at(7400), 426.);
        // 200 seconds of work share what the pause leaves, and the ten seconds between two steps are no pause.
        assert_eq!(
            [0, 100, 150, 3000, 7350, 7400].map(|second| axis.at(at(second))),
            [0., 200., 300., 300., 326., 426.]
        );
        assert_eq!(axis.pauses().collect::<Vec<_>>(), [(300., 26., SignedDuration::from_secs(7200))]);
        // It says when something begins, and whole minutes where there is room.
        let marks: Vec<_> = axis.marks(50.).into_iter().map(|(x, moment)| (x, seconds(at(0), moment))).collect();
        assert_eq!(marks, [(0., 0.), (120., 60.), (240., 120.), (326., 7350.)]);
    }

    #[test]
    fn a_time_has_room_before_the_end() {
        let spans = vec![span(SpanKind::Works, 0, Some(190)), span(SpanKind::Works, 7350, Some(7360))];
        let team = Team { members: vec![member(1, spans)], messages: vec![], now: at(7360) };
        let axis = Axis::of(&[team], at(7360), 426.);
        assert_eq!(axis.at(at(7350)), 406.);
        let marks: Vec<_> = axis.marks(50.).into_iter().map(|(_, moment)| seconds(at(0), moment)).collect();
        assert_eq!(marks, [0., 60., 120.]);
    }

    #[test]
    fn the_first_seconds_do_not_fill_everything() {
        let team =
            Team { members: vec![member(1, vec![span(SpanKind::Thinks, 0, None)])], messages: vec![], now: at(4) };
        let axis = Axis::of(&[team], at(4), 400.);
        assert_eq!(axis.at(at(4)), 40.);
        assert_eq!(Axis::of(&[], at(0), 400.).at(at(4)), 0., "nobody did anything");
    }

    #[test]
    fn what_is_too_short_is_one_block_together() {
        use SpanKind::{Thinks, Waits, Works};
        let spans = [
            span(Thinks, 0, Some(20)),
            span(Works, 20, Some(50)),
            span(Thinks, 50, Some(50)),
            span(Waits, 50, Some(51)),
            span(Works, 60, None),
        ];
        let team = Team { members: vec![member(1, spans.to_vec())], messages: vec![], now: at(100) };
        let axis = Axis::of(&[team], at(100), 400.);
        let all = blocks(&spans, &axis, at(100));
        let shown: Vec<_> = all.iter().map(|one| (one.what, one.x, one.width, one.first, one.count)).collect();
        assert_eq!(
            shown,
            [(Thinks, 0., 78., 0, 1), (Works, 80., 118., 1, 1), (Waits, 200., 4., 2, 2), (Works, 240., 158., 4, 1)],
            "a question is never lost among other things, and doesn't color a long one next to it"
        );
        assert_eq!(all.iter().map(|one| one.is_open).collect::<Vec<_>>(), [false, false, false, true]);

        // A second each, which is less than two points. Together they are where they belong.
        let short = |at: i64| span(if at % 4 == 0 { Works } else { Thinks }, at, Some(at + 1));
        let many: Vec<_> = (0..60).map(short).collect();
        let team = Team { members: vec![member(1, many.clone())], messages: vec![], now: at(100) };
        let axis = Axis::of(&[team], at(100), 100.);
        let all = blocks(&many, &axis, at(100));
        assert_eq!(all.iter().map(|one| one.count).sum::<usize>(), many.len());
        let last = all.last().unwrap();
        assert!(last.x + last.width <= axis.at(at(60)) + NARROWEST + GAP, "{last:?}");
    }

    #[test]
    fn the_latest_work_comes_first() {
        use SpanKind::{Thinks, Works};
        let lead = vec![span(Thinks, 0, Some(10)), span(Works, 500, Some(510))];
        let team = Team {
            members: vec![
                member(1, lead),
                member(2, vec![span(Works, 10, Some(60))]),
                member(3, vec![span(Works, 510, Some(560))]),
                member(4, vec![span(Works, 512, Some(530))]),
            ],
            messages: vec![
                passed(None, 1, 0),
                passed(Some(1), 2, 10),
                passed(Some(2), 1, 60),
                passed(None, 1, 500),
                passed(Some(1), 3, 510),
                passed(Some(1), 4, 511),
                // Only words, so nothing begins with them.
                passed(None, 1, 700),
            ],
            now: at(700),
        };
        assert_eq!(latest(&team), Some(at(500)));
        let last = since(&team, at(500));
        let there: Vec<_> =
            last.members.iter().map(|one| (one.is.conversation.id.as_u128(), one.spans.len())).collect();
        assert_eq!(there, [(1, 1), (3, 1), (4, 1)]);
        assert_eq!(last.messages.len(), 4);
        assert_eq!(latest(&last), None, "there is nothing else in it");
        assert_eq!(foremost(&last), Some(Uuid::from_u128(3)));
        let mut asks = last;
        asks.members[2].is.conversation.state = ConversationState::Waiting;
        assert_eq!(foremost(&asks), Some(Uuid::from_u128(4)));
    }

    #[test]
    fn a_block_says_what_was_done() {
        let step = |tool: &str, title: &str| SpanStep { tool: tool.into(), title: title.into(), place: String::new() };
        let mut spans = vec![
            span(SpanKind::Works, 0, Some(1)),
            span(SpanKind::Thinks, 1, Some(2)),
            span(SpanKind::Works, 2, Some(3)),
            span(SpanKind::Waits, 3, None),
        ];
        spans[0].steps = vec![step("search_web", "Searching the web"), step("agenda", "Looking at your calendar")];
        spans[2].steps = vec![step("search_web", "Searching the web")];
        let block = |first, count| Block { what: SpanKind::Works, x: 0., width: 9., first, count, is_open: false };
        assert_eq!(words(&spans, &block(0, 3)), ["Searched the web", "Looked at your calendar"]);
        assert_eq!(words(&spans, &block(1, 1)), ["Thought"]);
        assert_eq!(words(&spans, &block(3, 1)), ["Waiting for you"]);
        let waits = Block { what: SpanKind::Waits, ..block(2, 2) };
        assert_eq!(words(&spans, &waits), ["Searched the web", "Waiting for you"]);
        assert_eq!(name(&spans, &waits, at(9)).unwrap(), "Waiting for you");
        assert_eq!(kinds(&spans, &block(0, 3)), [StepKind::Web, StepKind::Calendar]);
    }

    #[test]
    fn messages_do_not_lie_on_top_of_each_other() {
        let busy = || vec![span(SpanKind::Works, 0, Some(100))];
        let team = Team {
            members: vec![member(1, busy()), member(2, busy()), member(3, busy()), member(4, busy())],
            messages: vec![
                passed(Some(1), 2, 10),
                passed(Some(1), 3, 11),
                passed(Some(4), 1, 11),
                passed(Some(3), 4, 50),
                passed(None, 1, 50),
                passed(Some(9), 1, 60),
            ],
            now: at(100),
        };
        let axis = Axis::of(std::slice::from_ref(&team), at(100), 400.);
        let all: Vec<_> = lines(&team, &axis).iter().map(|line| (line.message, line.x, line.from, line.to)).collect();
        assert_eq!(
            all,
            [
                (0, 40., Some(0), 1),
                (1, 40., Some(0), 2),
                (2, 48., Some(3), 0),
                (3, 200., Some(2), 3),
                (4, 200., None, 0)
            ],
            "the first two branch off from one line, the third has to pass them, and nobody knows who wrote the last"
        );
    }
}
