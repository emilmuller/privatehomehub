use hub_protocol::{
    Audience,
    access::Saved,
    ai::{
        AiEvent, AiPart, Call, Computer, Content, Conversation, ConversationDetails, ConversationKind,
        ConversationState, Draft, Effects, Entry, EntryBody, Freedom, Preview, Queued, RunsOn, WaitsFor,
        computer::{ChangeKind, FileChange},
        record::{Act, Did, Record, WebPage},
    },
    changes::How,
    plan::PLAN,
};
use hub_views::conversation::{Doing, Effect, Row, StepState, Talk, computers_of, is_result, listening};
use jiff::Timestamp;
use serde_json::json;
use uuid::Uuid;

const ID: Uuid = Uuid::nil();

fn conversation(state: ConversationState) -> Conversation {
    Conversation {
        id: ID,
        title: "Milk".into(),
        kind: ConversationKind::Chat,
        parent: None,
        calls: Vec::new(),
        state,
        problem: None,
        asks: None,
        model: None,
        effort: None,
        project: None,
        computer: None,
        also_on: Vec::new(),
        task: None,
        archived: false,
        created_at: Timestamp::UNIX_EPOCH,
        updated_at: Timestamp::UNIX_EPOCH,
    }
}

fn talk(draft: Option<Draft>) -> Talk {
    let conversation = conversation(ConversationState::Working);
    Talk::new(ConversationDetails {
        conversation,
        entries: vec![],
        calls: vec![],
        queued: vec![],
        draft,
        commands: vec![],
        results: vec![],
    })
}

fn entry(body: EntryBody) -> AiEvent {
    AiEvent::Entry { conversation: ID, entry: Entry { id: Uuid::now_v7(), created_at: Timestamp::now(), body } }
}

fn words(text: &str) -> Vec<Content> {
    vec![Content::Text { text: text.into() }]
}

fn writes(at: usize, text: &str) -> AiEvent {
    AiEvent::Text { conversation: ID, at, text: text.into() }
}

fn call(id: &str) -> AiPart {
    AiPart::Call { id: id.into(), name: "change_data".into(), title: "Add milk".into(), input: json!({ "a": 1 }) }
}

fn result(call: &str, output: &str, deed: Option<Uuid>) -> EntryBody {
    EntryBody::Result {
        call: call.into(),
        output: output.into(),
        failed: false,
        pictures: vec![],
        changes: vec![],
        changed_on: None,
        ran_on: None,
        paper: None,
        record: Record::default(),
        sent: vec![],
        deed,
        saved: vec![],
    }
}

fn answers(talk: &Talk) -> Vec<(usize, String, bool)> {
    let answer = |row| match row {
        Row::Answer { number, text, is_writing } => Some((number, text.to_string(), is_writing)),
        _ => None,
    };
    talk.rows().into_iter().filter_map(answer).collect()
}

#[test]
fn an_answer_stays_the_same_one_from_the_first_word_to_the_last() {
    let mut talk = talk(None);
    talk.sending(&words("Is there milk?"));
    assert!(matches!(&talk.rows()[..], [Row::Person(said), Row::Beginning] if said.is_sending));
    let queued = Queued { id: Uuid::now_v7(), content: words("Is there milk?") };
    talk.sent(Some(queued.clone()));
    // The hub says the same once more, and later that the AI has seen it.
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![queued] });
    assert_eq!(talk.rows().iter().filter(|row| matches!(row, Row::Person(_))).count(), 1);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![] });
    assert!(matches!(&talk.rows()[..], [Row::Person(said), Row::Beginning] if said.queued.is_none()));

    talk.apply(writes(0, "There "));
    talk.apply(writes(6, "is."));
    assert_eq!(answers(&talk), [(0, "There is.".into(), true)]);
    let done = AiPart::Text { text: "There is.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done], interrupted: false, made: None }));
    assert_eq!(answers(&talk), [(0, "There is.".into(), false)]);
}

#[test]
fn a_screen_reader_says_an_answer_once_it_is_there() {
    let aloud = |talk: &Talk| talk.rows().iter().filter_map(Row::read_aloud).collect::<Vec<_>>();
    let mut talk = talk(None);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    assert_eq!(aloud(&talk), ["Thinking"]);
    talk.apply(writes(0, "There is **one** bottle."));
    assert!(aloud(&talk).is_empty());
    let done = AiPart::Text { text: "There is **one** bottle.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done], interrupted: false, made: None }));
    assert_eq!(aloud(&talk), ["There is one bottle."]);
}

#[test]
fn its_icon_thinks_speaks_and_rests_without_changing_its_mind_in_between() {
    let mut talk = talk(None);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    assert_eq!(talk.doing(), (Doing::Thinking, 0));
    talk.apply(writes(0, "I'll look."));
    assert_eq!(talk.doing(), (Doing::Speaking, 10));
    let done = AiPart::Text { text: "I'll look.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done, call("a")], interrupted: false, made: None }));
    assert_eq!(talk.doing(), (Doing::Thinking, 0));
    talk.apply(writes(0, "There is."));
    let done = AiPart::Text { text: "There is.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done], interrupted: false, made: None }));
    // The hub has not said yet that this was all.
    assert_eq!(talk.doing().0, Doing::Speaking);
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    assert_eq!(talk.doing(), (Doing::Nothing, 0));

    assert_eq!(listening(talk.doing(), 4), (Doing::Listening, 4));
    assert_eq!(listening((Doing::Speaking, 9), 4), (Doing::Speaking, 9));
}

#[test]
fn it_works_from_the_moment_somebody_sends_something() {
    let mut talk = talk(None);
    let done = AiPart::Text { text: "There is.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done], interrupted: false, made: None }));
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    assert!(!talk.is_working());
    let before = talk.rows();
    assert!(matches!(&before[..], [Row::Answer { .. }, Row::Foot { .. }]));
    let question = words("Is there milk?");
    talk.sending(&question);
    let all = talk.rows();
    // What was there stays as it is, and each row keeps its place from the first moment.
    assert!(all.starts_with(&before) && matches!(&all[2..], [Row::Person(_), Row::Beginning]));
    let places = |talk: &Talk| talk.rows().iter().map(Row::is_like).collect::<Vec<_>>();
    let all = places(&talk);
    assert_eq!((talk.is_working(), talk.doing().0), (true, Doing::Thinking));
    // The hub has it, and says a moment later that it is at work.
    talk.sent(Some(Queued { id: Uuid::now_v7(), content: question.clone() }));
    assert_eq!((talk.is_working(), talk.doing().0), (true, Doing::Thinking));
    assert_eq!(places(&talk), all);
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Working) });
    assert_eq!(places(&talk), all);
    talk.apply(entry(EntryBody::Person { content: question }));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![] });
    assert_eq!((talk.is_working(), talk.doing().0), (true, Doing::Thinking));
    assert_eq!(places(&talk), all);
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    assert!(!talk.is_working());
}

#[test]
fn nothing_is_missed_or_repeated_when_the_conversation_is_opened_in_the_middle_of_an_answer() {
    let mut talk = talk(Some(Draft { thinking: String::new(), text: "Snø på ".into() }));
    // Sent before the draft was loaded, and one that overlaps with it.
    assert_eq!(talk.apply(writes(0, "Snø ")), Effect::Nothing);
    assert_eq!(talk.apply(writes(5, "på taket")), Effect::Changed);
    assert_eq!(answers(&talk)[0].1, "Snø på taket");
    assert_eq!(talk.apply(writes(99, "later")), Effect::Stale);
}

#[test]
fn what_the_ai_does_between_two_answers_is_one_row() {
    let mut talk = talk(None);
    let thought = AiPart::Thinking { text: "Milk is out.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![thought, call("a"), call("b")], interrupted: false, made: None }));
    talk.apply(entry(EntryBody::Result {
        call: "a".into(),
        output: "Done".into(),
        failed: false,
        pictures: vec![],
        changed_on: None,
        ran_on: None,
        changes: vec![],
        paper: None,
        sent: vec![],
        deed: None,
        saved: vec![],
        record: Record::default(),
    }));
    let states = |talk: &Talk| match &talk.rows()[..] {
        [Row::Work { steps, .. }, ..] => steps.iter().map(|step| step.state).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(states(&talk), [StepState::Done, StepState::Done, StepState::Running]);
    talk.apply(entry(EntryBody::Result {
        call: "b".into(),
        output: "No".into(),
        failed: true,
        pictures: vec![],
        changed_on: None,
        ran_on: None,
        changes: vec![],
        paper: None,
        sent: vec![],
        deed: None,
        saved: vec![],
        record: Record::default(),
    }));
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    assert_eq!(states(&talk), [StepState::Done, StepState::Done, StepState::Failed]);
}

#[test]
fn a_letter_is_shown_with_what_was_found_in_it() {
    let mut talk = talk(None);
    let (file, paper) = (Uuid::now_v7(), Uuid::now_v7());
    talk.apply(entry(EntryBody::Person { content: vec![Content::File { id: file, name: "Invoice.pdf".into() }] }));
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a")], interrupted: false, made: None }));
    talk.apply(entry(EntryBody::Result {
        call: "a".into(),
        output: "Read".into(),
        failed: false,
        pictures: vec![],
        changed_on: None,
        ran_on: None,
        changes: vec![],
        paper: Some(paper),
        sent: vec![],
        deed: None,
        saved: vec![],
        record: Record::default(),
    }));
    let rows = talk.rows();
    assert!(matches!(&rows[0], Row::Person(said) if said.files.first().is_some_and(|(id, _)| *id == file)));
    let shown = |row: &Row| matches!(row, Row::Letter { paper: shown, .. } if *shown == paper);
    assert_eq!(rows.iter().filter(|row| shown(row)).count(), 1);
}

#[test]
fn a_question_takes_the_place_of_its_step_until_it_is_answered() {
    let mut talk = talk(None);
    let id = Uuid::now_v7();
    let waits_for =
        Some(WaitsFor::Question { question: "Which milk?".into(), details: String::new(), choices: vec![] });
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a")], interrupted: false, made: None }));
    talk.apply(AiEvent::Call {
        call: Call {
            id,
            conversation: ID,
            call: "a".into(),
            name: "x".into(),
            title: "x".into(),
            waits_for,
            runs_on: None,
            began_at: None,
            record: Record::default(),
        },
    });
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Waiting) });
    assert!(matches!(&talk.rows()[..], [Row::Wait(_)]));
    talk.answered(id);
    assert!(matches!(&talk.rows()[..], [Row::Work { .. }, ..]));
}

#[test]
fn what_happens_while_a_conversation_is_loaded_is_a_part_of_it() {
    let details = |entries: Vec<Entry>, queued: Vec<Queued>, draft: Option<Draft>| ConversationDetails {
        conversation: conversation(ConversationState::Working),
        entries,
        calls: vec![],
        queued,
        draft,
        commands: vec![],
        results: vec![],
    };
    let queued = Queued { id: Uuid::now_v7(), content: words("Is there milk?") };
    let question = entry(EntryBody::Person { content: words("Is there milk?") });
    let answer = entry(EntryBody::Ai {
        parts: vec![AiPart::Text { text: "Two litres.".into() }],
        interrupted: false,
        made: None,
    });
    let since = vec![
        question.clone(),
        AiEvent::Queued { conversation: ID, queued: vec![] },
        writes(0, "Two"),
        writes(3, " litres."),
        answer.clone(),
        writes(0, "Any"),
    ];
    let of = |event: &AiEvent| match event {
        AiEvent::Entry { entry, .. } => entry.clone(),
        _ => unreachable!(),
    };
    let draft = Draft { text: "Any".into(), ..Draft::default() };
    // The hub can have looked at any moment.
    let looks = [
        details(vec![], vec![queued], None),
        details(vec![of(&question)], vec![], Some(Draft { text: "Two".into(), ..Draft::default() })),
        details(vec![of(&question), of(&answer)], vec![], None),
        details(vec![of(&question), of(&answer)], vec![], Some(draft)),
    ];
    for details in looks {
        let mut talk = Talk::again(details, since.clone(), None);
        talk.apply(writes(3, "thing else?"));
        let rows = talk.rows();
        assert!(matches!(&rows[0], Row::Person(said) if said.queued.is_none()), "{rows:?}");
        let [.., last] = &answers(&talk)[..] else { panic!("{rows:?}") };
        assert!(last.1.ends_with("Anything else?"), "{rows:?}");
        assert_eq!(rows.iter().filter(|row| matches!(row, Row::Person(_))).count(), 1, "{rows:?}");
    }
}

#[test]
fn what_is_being_sent_stays_when_the_conversation_is_loaded_again() {
    let mut before = talk(None);
    before.sending(&words("Is there milk?"));
    let details = ConversationDetails {
        conversation: conversation(ConversationState::Idle),
        entries: vec![],
        calls: vec![],
        queued: vec![],
        draft: None,
        commands: vec![],
        results: vec![],
    };
    let talk = Talk::again(details, vec![], Some(before));
    assert!(matches!(&talk.rows()[..], [Row::Person(said), Row::Beginning] if said.is_sending));
}

#[test]
fn a_preview_waits_for_somebody_like_a_question_does() {
    let mut talk = talk(None);
    let id = Uuid::now_v7();
    let waits_for = Some(WaitsFor::Preview {
        summary: "Move the dentist to Thursday".into(),
        preview: Preview::default(),
        details: String::new(),
        reaches: None,
    });
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a")], interrupted: false, made: None }));
    talk.apply(AiEvent::Call {
        call: Call {
            id,
            conversation: ID,
            call: "a".into(),
            name: "x".into(),
            title: "x".into(),
            waits_for,
            runs_on: None,
            began_at: None,
            record: Record::default(),
        },
    });
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Waiting) });
    assert!(matches!(&talk.rows()[..], [Row::Wait(call)] if call.id == id));
    talk.answered(id);
    assert!(matches!(&talk.rows()[..], [Row::Work { .. }, ..]));
}

#[test]
fn something_always_says_that_the_ai_is_at_work_and_never_in_another_line() {
    let mut talk = talk(None);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    let thinks = |at: usize, text: &str| AiEvent::Thinking { conversation: ID, at, text: text.into() };
    talk.apply(thinks(0, "\n\n"));
    assert!(matches!(&talk.rows()[..], [Row::Person(_), Row::Beginning]));
    let is_at_work = |talk: &Talk| match &talk.rows()[..] {
        [Row::Person(_), Row::Work { number: 0, steps }] => steps.last().unwrap().state == StepState::Running,
        other => panic!("{other:?}"),
    };
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a")], interrupted: false, made: None }));
    assert!(is_at_work(&talk));
    talk.apply(entry(EntryBody::Result {
        call: "a".into(),
        output: "Done".into(),
        failed: false,
        pictures: vec![],
        changed_on: None,
        ran_on: None,
        changes: vec![],
        paper: None,
        sent: vec![],
        deed: None,
        saved: vec![],
        record: Record::default(),
    }));
    assert!(is_at_work(&talk));
    talk.apply(thinks(0, "\n\n"));
    assert!(is_at_work(&talk));
    talk.apply(writes(0, "There is."));
    assert!(matches!(&talk.rows()[..], [Row::Person(_), Row::Work { number: 0, .. }, Row::Answer { .. }]));
}

#[test]
fn only_words_that_have_to_wait_say_so() {
    let mut idle = conversation(ConversationState::Idle);
    let mut talk = talk(None);
    talk.apply(AiEvent::Conversation { conversation: idle.clone() });
    let queue = |text: &str| Queued { id: Uuid::now_v7(), content: words(text) };
    let (first, second) = (queue("Is there milk?"), queue("And bread?"));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![first.clone()] });
    let is_next =
        |talk: &Talk| matches!(&talk.rows()[..], [Row::Person(said), Row::Beginning] if said.queued.is_none());
    assert!(is_next(&talk));
    idle.state = ConversationState::Working;
    talk.apply(AiEvent::Conversation { conversation: idle });
    assert!(is_next(&talk));
    talk.apply(entry(EntryBody::Person { content: first.content.clone() }));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![] });
    assert!(is_next(&talk));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![second.clone()] });
    let rows = talk.rows();
    assert!(rows.iter().any(|row| matches!(row, Row::Person(said) if said.queued == Some(second.id))));
}

#[test]
fn an_answer_stays_done_while_the_next_one_begins() {
    let mut idle = conversation(ConversationState::Idle);
    let mut talk = talk(None);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    let done = AiPart::Text { text: "There is.".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![done], interrupted: false, made: None }));
    talk.apply(AiEvent::Conversation { conversation: idle.clone() });
    let before = talk.rows();
    assert!(matches!(before.last(), Some(Row::Foot { .. })), "{before:?}");

    let next = Queued { id: Uuid::now_v7(), content: words("And bread?") };
    idle.state = ConversationState::Working;
    for event in [
        AiEvent::Queued { conversation: ID, queued: vec![next.clone()] },
        AiEvent::Conversation { conversation: idle },
        entry(EntryBody::Person { content: next.content.clone() }),
        AiEvent::Queued { conversation: ID, queued: vec![] },
    ] {
        talk.apply(event);
        let rows = talk.rows();
        let (same, new) = rows.split_at(before.len());
        assert_eq!(same, before);
        assert!(matches!(new, [Row::Person(_), Row::Beginning]), "{new:?}");
    }
}

#[test]
fn a_step_shows_what_it_does_while_it_runs_and_the_answer_says_what_it_is_from() {
    let page = |address: &str, quote: Option<&str>| WebPage {
        address: address.into(),
        quotes: quote.map(str::to_owned).into_iter().collect(),
        ..WebPage::default()
    };
    let searched = |pages: Vec<WebPage>| Record {
        acts: vec![Act {
            did: Did::Searched { with: "Anthropic".into(), queries: vec!["price of milk".into()], pages },
            at: 0,
            took: None,
            problem: None,
        }],
        about: Some("milk".into()),
        ..Record::default()
    };
    let mut talk = talk(None);
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a")], interrupted: false, made: None }));
    let mut running = Call {
        id: Uuid::now_v7(),
        conversation: ID,
        call: "a".into(),
        name: "change_data".into(),
        title: "Add milk".into(),
        waits_for: None,
        runs_on: None,
        began_at: Some(Timestamp::now()),
        record: Record::default(),
    };
    let found = |talk: &Talk| match &talk.rows()[..] {
        [Row::Work { steps, .. }, ..] => (steps[0].title.to_string(), steps[0].state, steps[0].record.pages().len()),
        rows => panic!("{rows:?}"),
    };
    talk.apply(AiEvent::Call { call: running.clone() });
    assert_eq!(found(&talk), ("Add milk".into(), StepState::Running, 0));
    running.record = searched(vec![page("https://a.example", None)]);
    talk.apply(AiEvent::Call { call: running });
    assert_eq!(found(&talk), ("Add milk: milk".into(), StepState::Running, 1));

    let pages = vec![
        page("https://a.example", None),
        page("https://b.example", Some("It costs 2 €")),
        page("https://c.example", None),
    ];
    let result = EntryBody::Result {
        call: "a".into(),
        output: "2 €".into(),
        failed: false,
        pictures: vec![],
        changes: vec![],
        changed_on: None,
        ran_on: None,
        paper: None,
        sent: vec![],
        deed: None,
        saved: vec![],
        record: searched(pages),
    };
    // Another call of the same answer still runs, so the entry isn't there yet.
    talk.apply(AiEvent::CallDone { conversation: ID, call: "a".into(), result: Some(result.clone()) });
    assert_eq!(found(&talk), ("Add milk: milk".into(), StepState::Done, 3));
    talk.apply(entry(result));
    let answer = AiPart::Text { text: "2 €, or 1 € at [C](https://c.example).".into() };
    talk.apply(entry(EntryBody::Ai { parts: vec![answer], interrupted: false, made: None }));
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    let rows = talk.rows();
    let Some(Row::Foot { turn, .. }) = rows.last() else { panic!("{rows:?}") };
    let sources: Vec<_> = turn.sources.iter().map(|page| &*page.address).collect();
    assert_eq!(sources, ["https://b.example", "https://c.example"], "quoted or linked, and not only found");
}

#[test]
fn files_on_each_computer_are_a_list_of_their_own() {
    let mut talk = talk(None);
    let [desk, mac] = ["Desk", "MacBook"].map(|name| Computer {
        device_id: Uuid::now_v7(),
        name: name.into(),
        folder: "/shop".into(),
        platform: String::new(),
        freedom: Freedom::default(),
        is_own: false,
    });
    talk.apply(entry(EntryBody::Ai { parts: vec![call("a"), call("b")], interrupted: false, made: None }));
    let runs_on = |on: &Computer| RunsOn { device_id: on.device_id, name: on.name.clone(), in_sandbox: true };
    let change =
        FileChange { path: "a.txt".into(), kind: ChangeKind::Created, added: 1, removed: 0, diff: "+a".into() };
    for (call, on) in [("a", &desk), ("b", &mac)] {
        talk.apply(entry(EntryBody::Result {
            call: call.into(),
            output: "Done".into(),
            failed: false,
            pictures: vec![],
            changes: vec![change.clone()],
            changed_on: Some(on.clone()),
            ran_on: Some(runs_on(on)),
            paper: None,
            sent: vec![],
            deed: None,
            saved: vec![],
            record: Record::default(),
        }));
    }
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    let rows = talk.rows();
    let Row::Work { steps, .. } = &rows[0] else { panic!("{rows:?}") };
    let names: Vec<_> = computers_of(steps).into_iter().map(|on| on.name.as_str()).collect();
    assert_eq!(names, ["Desk", "MacBook"]);
    let lists = rows.iter().filter_map(|row| match row {
        Row::Changed { changed, .. } => {
            Some((changed.on.clone().unwrap().name, changed.files.len(), changed.calls.len()))
        }
        _ => None,
    });
    assert_eq!(lists.collect::<Vec<_>>(), [("Desk".to_owned(), 1, 1), ("MacBook".to_owned(), 1, 1)]);
}

#[test]
fn what_a_helper_saved_is_shown_below_the_answer_to_its_report() {
    let mut talk = talk(None);
    let saved = Saved {
        source: "home".into(),
        kind: "event".into(),
        id: Uuid::now_v7(),
        name: "Dentist".into(),
        within: String::new(),
        how: How::Added,
        audience: Audience::Home,
        before: None,
    };
    let deed = Uuid::now_v7();
    let effects = Effects { sent: vec![], deed: Some(deed), saved: vec![saved.clone()] };
    let text = "Helper “Dentist” finished".into();
    talk.apply(entry(EntryBody::Notice { text, report: Some("It is on Friday.".into()), effects }));
    let parts = vec![AiPart::Text { text: "The dentist is on Friday.".into() }];
    talk.apply(entry(EntryBody::Ai { parts, interrupted: false, made: None }));
    talk.apply(AiEvent::Conversation { conversation: conversation(ConversationState::Idle) });
    let rows = talk.rows();
    let mut below = rows.iter().skip_while(|row| !matches!(row, Row::Answer { .. })).skip(1);
    assert!(matches!(below.next(), Some(Row::Saved { saved: shown, .. }) if **shown == [saved]), "{rows:?}");
    assert!(matches!(below.next(), Some(Row::Foot { turn, .. }) if turn.deeds == [deed]), "{rows:?}");
}

#[test]
fn code_is_not_a_result() {
    assert!(is_result("site/Index.HTML") && is_result("invite.pdf"));
    assert!(!is_result("src/main.rs") && !is_result("html"));
}

/// Somebody writes a message again. What came after it is gone at once, and nothing of it comes back while the hub stops.
#[test]
fn a_message_that_is_written_again_takes_the_rest_with_it() {
    let mut talk = talk(None);
    let text = |text: &str| AiPart::Text { text: text.into() };
    let answer = |parts| entry(EntryBody::Ai { parts, interrupted: false, made: None });
    let result = |call: &str, deed: Option<Uuid>| result(call, "Added", deed);
    talk.apply(entry(EntryBody::Person { content: words("Is there milk?") }));
    talk.apply(answer(vec![text("There is.")]));
    talk.apply(entry(EntryBody::Person { content: words("Add bread") }));
    let deed = Uuid::now_v7();
    talk.apply(answer(vec![call("a")]));
    talk.apply(entry(result("a", Some(deed))));
    talk.apply(answer(vec![text("Added.")]));

    let second = talk.last_question().unwrap();
    assert_eq!(talk.since(second).deeds, [deed]);
    let said = |talk: &Talk| -> Vec<String> {
        let rows = talk.rows().into_iter().filter_map(|row| match row {
            Row::Person(said) => Some(said.text.to_string()),
            Row::Answer { text, .. } => Some(text.to_string()),
            _ => None,
        });
        rows.collect()
    };
    assert_eq!(said(&talk), ["Is there milk?", "There is.", "Add bread", "Added."]);

    talk.replacing(second, &words("Add butter"));
    assert_eq!(said(&talk), ["Is there milk?", "There is.", "Add butter"]);
    // The hub is still at the end of what is replaced.
    talk.apply(writes(0, "Added bre"));
    talk.apply(answer(vec![text("Added bread.")]));
    assert_eq!(said(&talk), ["Is there milk?", "There is.", "Add butter"]);
    let queued = Queued { id: Uuid::now_v7(), content: words("Add butter") };
    talk.sent(Some(queued));
    talk.apply(AiEvent::Replaced { conversation: ID, entry: second });
    talk.apply(entry(EntryBody::Person { content: words("Add butter") }));
    talk.apply(AiEvent::Queued { conversation: ID, queued: vec![] });
    talk.apply(answer(vec![text("Added butter.")]));
    assert_eq!(said(&talk), ["Is there milk?", "There is.", "Add butter", "Added butter."]);

    // Another app sees it without having done anything. The same message gets another answer.
    let third = talk.last_question().unwrap();
    assert!(third != second && talk.since(third).deeds.is_empty());
    talk.replacing(third, &[]);
    assert_eq!(said(&talk), ["Is there milk?", "There is.", "Add butter"]);
    assert!(talk.is_replacing());
}

/// A plan stands there until something else begins, also while the assistant waits for its helpers.
#[test]
fn a_plan_is_there_for_as_long_as_its_job() {
    let mut talk = talk(None);
    let says = |talk: &mut Talk, id: &str, plan: &str| {
        let part = AiPart::Call { id: id.into(), name: PLAN.into(), title: "Plan".into(), input: json!({}) };
        talk.apply(entry(EntryBody::Ai { parts: vec![part], interrupted: false, made: None }));
        talk.apply(entry(result(id, plan, None)));
    };
    let asks = |talk: &mut Talk, text: &str| talk.apply(entry(EntryBody::Person { content: words(text) }));
    let done = |talk: &Talk| talk.plan().map(|plan| plan.done());
    asks(&mut talk, "Train or ferry?");
    says(&mut talk, "a", "1. [x] Find both\n2. [ ] Compare them");
    asks(&mut talk, "By the way, we are four");
    assert_eq!(done(&talk), Some(1));
    says(&mut talk, "b", "1. [x] Find both\n2. [x] Compare them");
    assert_eq!(done(&talk), Some(2));
    talk.sending(&words("Thank you. Is there milk?"));
    assert_eq!(done(&talk), None);
    asks(&mut talk, "Thank you. Is there milk?");
    assert_eq!(done(&talk), None);
}
