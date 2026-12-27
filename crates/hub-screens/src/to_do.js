// What to do, buy and pack, in lists. Everybody has the shared ones and some of their own, and both run this.
//
// Whoever has some of their own sees all of them there: what to do is one thing, wherever it is kept. A task stays where it
// is, and what somebody does with it happens there.
const everything = "My tasks";
const own = everywhere[0], is_everything = everywhere.length > 1;
const WHO = {
    home: { can: "Everyone at home can add things and check them off.", sees: "Everyone at home can see this list.", packing: "our packing list", tasks: "our list" },
    group: { can: "Everyone in the group can add things and check them off.", sees: "Everyone in the group can see this list.", packing: "the packing list of our group", tasks: "the list of our group" },
    private: { can: "Only you can see these lists.", sees: "Only you can see this list.", packing: "my private packing list", tasks: "my private list" },
};
const calendars = place => place.audience === "home" ? [place.sql] : [place.sql, family_sql];
// Does something with a task or a list where it is kept.
const act_on = ({ place = own }, action, input, more) => act(action, input, { at: place.at, ...more });
// Where it came from is only for whoever looks here, so it never goes along to the others.
const as_kept = ({ place, source_kind, source, source_title, is_found, ...row }) => row;
const KINDS = {
    tasks: { icon: "chores", left: "to do", open: "To do", add: "Add a task, such as “Water the plants every Monday”", edit: "Edit task", none: "No tasks", all: "All done", done: "Done" },
    shopping: { icon: "cart", left: "to buy", open: "To buy", add: "Add items, separated by commas", edit: "Edit item", none: "No items", all: "Nothing left to buy", done: "Bought" },
    packing: { icon: "suitcase", left: "to pack", open: "To pack", add: "Add items, separated by commas", edit: "Edit item", none: "No items", all: "All packed", done: "Packed" },
};
const kind = l => KINDS[l.kind] || KINDS.tasks;
// Where the hub or the assistant found something to do, so that everybody can look at it there.
const SOURCES = {
    mail: { icon: "mail", from: "Mail", an: "an email from" },
    conversation: { icon: "comment", from: "Messages", an: "a chat with" },
    chat: { icon: "assistant", from: "the assistant", an: "a conversation about" },
    paper: { icon: "mail-open", from: "letters", an: "a letter from" },
    post: { icon: "posts", from: "Posts", an: "the post" },
    file: { icon: "file", from: "Files", an: "the file" },
    event: { icon: "calendar", from: "Calendar", an: "the event" },
    person: { icon: "person", from: "People", an: "the page of" },
};
const source = i => i.source_kind && SOURCES[i.source_kind];
const is_trip = l => l.kind === "packing";
const is_plain = l => !is_trip(l);

// Something that repeats is one row, which moves on to its next day when it is done. Each time leaves a done row.
//
// On its days, such as every Tuesday, it does not matter when it was done, and if it was missed it is due once and not
// twice. After completion, it is due again some time after it was done and stays overdue until then.
const later = (a, b) => a > b ? a : b;
const scheduled = i => later(i.due, i.moved_from || i.due);
// The next time once it is done or skipped on this day, or null if this was the last one.
const following = (i, day) => next_day(i.repeat, i.first_due || i.due, i.repeat.after_done ? day : later(scheduled(i), day));
const after_skipping = i => following(i, i.repeat.after_done ? later(today, i.due) : add_days(today, -1));
const missed = i => i.repeat.after_done || i.due >= today ? i.due
    : repeat_days(i.repeat, i.first_due || i.due, add_days(i.due, 1), today).at(-1) || i.due;

// Someone who has moved out may still have something to do.
const known = (place = own) => place.known ??= place.audience === "home"
    ? place.sql`select e.id, e.name, p.at_home from people p join entities e using (id) order by e.name` : [];
const people = place => known(place).filter(p => p.at_home);
const options = all => all.map(one => ({ value: one.id, label: one.name }));
const person = (id, place) => known(place).find(p => p.id === id);
const named = i => for_whom(i).map(id => person(id, i.place).name);
const first_names = i => {
    const names = named(i).map(name => name.split(" ")[0]), last = names.pop();
    return names.length ? `${names.join(", ")} and ${last}` : last;
};
const first_name = (id, place) => id === doer_at(place) ? "you" : person(id, place).name.split(" ")[0];
// Whose turn it is stands in front, with their face.
const how_shared = i => takes_turns(i) ? `Next time: ${first_name(i.turns === "fixed" ? next_turn(i) : in_turn(i)[1], i.place)}` : `${first_names(i)} together`;
const doer_at = place => place.audience === "home" && me ? me.id : null, doer = doer_at(own);
// Everyone it is for. Several people take turns if it repeats, and `who` is the one whose turn it is. When someone steps
// in for once, `people` still has those that it is for, and `turn_of` says whose turn it was. If they do it together, `who`
// is null.
const for_whom = i => (i.people || [i.who]).filter(id => person(id, i.place));
// Whose turn it is, or everyone it is for.
const whose = i => i.who ? [i.who] : i.away?.did === "open" ? [] : i.people || [];
// Of what the family has to do, that is what somebody does themselves and what nobody does yet.
const is_mine = i => !doer_at(i.place) || !whose(i).length || whose(i).includes(doer_at(i.place));
const takes_turns = i => Boolean(i.repeat) && for_whom(i).length > 1 && i.turns !== "together";
const from = (all, start) => [...all.slice(start), ...all.slice(0, start)];
// Those who take turns, the next one first. That is whoever did it the longest ago, so it is still fair after someone
// has stepped in. In a fixed order it is the next one, whoever did it.
function turns(i) {
    const all = for_whom(i);
    if (all.length < 2) return all;
    if (i.turns === "fixed") return from(all, all.indexOf(i.turn_of || i.who) + 1);
    const known = sql`
        select done_by, extract(epoch from max(done_at))::float8 as at from to_dos
        where repeat_of = ${i.id}::uuid and done_by = any(${all}) group by done_by`;
    const at = id => known.find(one => one.done_by === id)?.at || 0;
    return from(all, all.indexOf(i.who) + 1).sort((a, b) => at(a) - at(b));
}
// Whose turn it is once so many of its days have passed.
function next_turn(i, passed = 1) {
    if (!i.people) return i.turn_of || i.who;
    if (!takes_turns(i)) return for_whom(i).length > 1 ? null : for_whom(i)[0] || null;
    const all = turns(i);
    return all[i.turns === "fixed" ? (passed - 1 + all.length) % all.length : 0];
}
// The one whose turn it is, and then the others.
const in_turn = i => takes_turns(i) && i.who ? [i.who, ...turns(i).filter(id => id !== i.who)] : for_whom(i);
function assign(i, chosen, repeat, turns = i.turns || "fair") {
    const is_same = String(chosen) === String(in_turn(i)) && Boolean(i.repeat) === Boolean(repeat) && turns === i.turns;
    if (is_same) return { who: i.who, people: i.people, turns, turn_of: i.turn_of };
    if (chosen.length < 2) return { who: chosen[0] || null, people: null, turns, turn_of: null };
    const is_alone = repeat && turns !== "together";
    return { who: !is_alone ? null : chosen.includes(i.who) ? i.who : chosen[0], people: chosen, turns, turn_of: null };
}

// Being away. Whoever is on a journey or ill cannot do what repeats, and nobody has to say so here, because it is in the
// calendar. What can wait is due again once they are back, and turns go to someone who is at home. What nobody can do later,
// such as emptying the bins, is due before they leave.
//
// `due` and `who` of a task are always what holds now, so that everything else just works. What was planned stays in `away`
// together with the reason, and comes back as soon as the reason is gone or somebody wants it back.
const absences = place => place.absences ??= place.audience === "group" ? [] : [
    ...place.sql`select * from absences where back_on > ${today}::date order by starts_on, event`,
    ...(place.audience === "private" ? family_sql`
        select * from absences where back_on > ${today}::date and person = ${me.id}::uuid order by starts_on, event` : []).map(a => ({ ...a, is_shared: true })),
];
const absent = (place, id, day) => absences(place).filter(a => a.counts && a.person === id && a.starts_on <= day && day < a.back_on)
    .sort((a, b) => a.back_on < b.back_on ? 1 : -1)[0];
// On somebody's private list there is nobody else who could do anything.
const nobody_home = (place, day) => {
    const all = absent(place, place.audience === "private" ? me.id : null, day);
    return all?.kind === "away" ? all : undefined;
};
// Everyone it is for, and whoever steps in this time.
const doers = i => [...new Set([i.who, ...for_whom(i)])].filter(Boolean);
// Those who could do it on this day, or null if nobody can. An empty list means whoever is at home.
function able(i, day) {
    const place = i.place || own, all = doers(i);
    if (!all.length) return absent(place, place.audience === "private" ? me.id : null, day) ? null : [];
    const some = all.filter(id => !absent(place, id, day));
    return some.length ? some : null;
}
// What becomes of a task while they are away. People can choose it, and otherwise the assistant knows what kind of task it is.
// Until it has said so, and in a home without one, single words tell, in English, Norwegian, Swedish, Danish and German.
const WAYS = { waits: "Pause until someone's back", before: "Due before leaving", someone: "Due before leaving, find someone for long trips", anywhere: "Don't change it" };
const MY_WAYS = { ...WAYS, waits: "Pause until I'm back" };
const KIND_OF_TASK = judgment({
    title: "Checked which tasks can wait while someone is away",
    question: "These are tasks in a household. What should happen with a task while everyone who does it is away from home or ill?",
    answers: {
        waits: "It can wait until they are back, such as cleaning, laundry, cooking or mowing the lawn.",
        before: "It has to be done before they leave, because it would be too late afterwards, such as taking out the bins or emptying the fridge.",
        someone: "It has to go on at home all the time, so on a long trip someone else has to do it, such as feeding animals or watering plants.",
        anywhere: "They can do it wherever they are, or have to do it anyway, such as paying a bill, calling someone, homework or taking medicine.",
    },
});
const WORDS = [
    ["anywhere", `pay bill bills invoice rent call phone email send order book renew sign medicine medication pills pill vitamins vitamin tablets insulin homework practice practise read study
        betal betale regning regninger husleie ring ringe send sende bestill bestille forny fornye medisin medisiner piller vitaminer lekser øve lese betala räkning ringa skicka beställ medicin läxor
        betale bestil lektier bezahlen rechnung miete anrufen bestellen medikament medikamente tabletten hausaufgaben`],
    ["someone", `plant plants flower flowers orchid orchids cat cats dog dogs fish hamster rabbit rabbits guinea chickens hens horse parrot budgie litter aquarium mailbox letterbox greenhouse
        plante planter plantene blomst blomster blomstene katt katten hund hunden fisk fiskene kanin kaninen høns hønene hest hesten akvarium akvariet postkassen drivhuset
        växter växterna blommor blommorna katten hunden kanin brevlådan kat katten blomsterne pflanzen blumen katze hund fische hamster kaninchen hühner briefkasten`],
    ["before", `bin bins trash garbage rubbish recycling waste compost fridge søppel søpla søppelet søppelkassen avfall avfallet bossa matavfall papiravfall kompost kjøleskap kjøleskapet
        sopor soporna sopkorgen skrald skraldet skraldespanden køleskab kylskåp müll mülltonne mülltonnen biotonne kühlschrank`],
    ["waits", `clean cleaning vacuum hoover mop dust sweep wash washing laundry iron ironing tidy sheets towels bathroom toilet kitchen floor floors windows garden lawn mow weed hedge rake cook cooking dinner dishes dishwasher shopping groceries
        rydde rydd vask vaske vasker støvsug støvsuge klesvask klær stryke sengetøy håndklær bad badet toalett kjøkken kjøkkenet gulv gulvet vinduer hage hagen plen plenen klippe luke middag oppvask oppvaskmaskinen handle
        städa dammsuga tvätta tvätt stryka badrummet köket golvet gräsmattan diska støvsuge gøre rent vasketøj køkken gulvet græsplænen putzen saugen staubsaugen wischen wäsche bügeln bad küche boden fenster rasen mähen kochen spülmaschine`],
].map(([way, words]) => [way, new Set(words.split(/\s+/))]);
function said_when_away(i) {
    if (i.when_away in WAYS) return i.when_away;
    const judged = KIND_OF_TASK.of(i.name, i.place);
    if (judged) return judged;
    const words = i.name.toLowerCase().split(/[^\p{L}]+/u);
    return WORDS.find(([, all]) => words.some(word => all.has(word)))?.[0];
}
// What is only for somebody themselves goes on wherever they are, such as taking notes. And something that there is only
// once can have a day because it has to be done by then.
const when_away = (i, place = i.place || own) => said_when_away(i) || (i.repeat && place.audience !== "private" ? "waits" : "anywhere");
// They have to see for themselves whether it can wait.
const is_in_between = i => !i.repeat && !i.done && !i.by_hand && i.due >= today && !said_when_away(i) && (i.place || own).audience !== "private" && !able(i, i.due);
const planned = i => i.away?.was ? { ...i, ...i.away.was, away: null } : i;
// Gives it to the next one who is there, if whoever has it is not.
function hand_over(i, day) {
    const place = i.place || own, why = i.who && absent(place, i.who, day);
    const next = why && takes_turns(i) && turns(i).find(id => !absent(place, id, day));
    return next ? { ...i, who: next, turn_of: i.turn_of || i.who, away: reason("passed", why, [i.who]) } : i;
}
const reason = (did, why, who = null, more) => ({ did, who, kind: why.kind, event: why.event, original: why.original, title: why.title, starts: why.starts_on, back: why.back_on, ...more });
// Why nobody can do it on this day. Only if that is so.
function who_is_not_there(i, day) {
    const place = i.place || own, nobody = nobody_home(place, day), all = doers(i);
    const why = nobody || all.map(id => absent(place, id, day)).sort((a, b) => a.back_on < b.back_on ? -1 : 1)[0] || absent(place, place.audience === "private" ? me.id : null, day);
    return { nobody, why, who: nobody && place.audience !== "private" ? null : all.length ? all : [me.id] };
}
const begun = i => i.repeat ? i.first_due || i.due : null;
// How a task is as long as they are away, from how it was planned.
function around(i) {
    const place = i.place || own, day = later(i.due, today), way = when_away(i);
    if (i.by_hand || way === "anywhere") return i;
    if (able(i, day)) return hand_over(i, day);
    const { nobody, why, who } = who_is_not_there(i, day);
    // Someone else is at home, and it can't wait. On a private list there is nobody to give it to.
    if (way !== "waits" && !nobody) return place.audience === "private" ? i : { ...i, who: null, turn_of: i.turn_of || i.who, away: reason("open", why, who) };
    const before = nobody && add_days(nobody.starts_on, -1);
    if (way !== "waits" && before >= today && before < i.due && able(i, before) && !sql`
        select from to_dos where repeat_of = ${i.id}::uuid and (away->>'did' = 'before' and away->>'event' = ${nobody.event}
            or (done_at at time zone ${zone})::date >= ${add_days(before, -1)}::date)`.length) {
        const early = hand_over(i, before);
        return { ...early, due: before, first_due: begun(i), moved_from: i.repeat ? i.moved_from || i.due : null, away: reason("before", why, who) };
    }
    // The first of its days on which somebody is back. There can be another trip soon after.
    let back = day, due = null;
    for (let trips = 0; trips < 20 && back; trips++) {
        while (!able(i, back)) back = soonest_back(i, back);
        due = !i.repeat || i.repeat.after_done ? back : next_day(i.repeat, i.first_due || i.due, add_days(back, -1));
        if (!due || able(i, due)) break;
        back = due;
    }
    if (!due || due === i.due) return i;
    const to = hand_over({ ...i, due, first_due: begun(i), moved_from: null }, due);
    return { ...to, away: reason("waits", why, who) };
}
const soonest_back = (i, day) => {
    const place = i.place || own, all = doers(i), ids = all.length ? all : [place.audience === "private" ? me.id : null];
    return ids.map(id => absent(place, id, day).back_on).sort()[0];
};
const sentence = text => text[0].toUpperCase() + text.slice(1);
// Such as “you are away” or “Bob isn't well”.
function because({ who, kind }, place) {
    if (!who) return "everyone is away";
    const names = who.map(id => id === me?.id ? "you" : person(id, place)?.name.split(" ")[0] || "someone").sort((a, b) => (b === "you") - (a === "you"));
    const is = names.length > 1 || names[0] === "you" ? "are" : "is", all = names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : names[0];
    return kind === "away" ? `${all} ${is} away` : `${all} ${is}n't well`;
}
function why_not(i) {
    const { why, who } = who_is_not_there(i, i.due);
    return sentence(`${because({ who, kind: why.kind }, i.place)} ${on_day(i.due)}`);
}
const ways = i => (i.place || own).audience === "private" ? MY_WAYS : WAYS;
const on_day = text => /^(Today|Tomorrow|Yesterday)$/.test(day(text)) ? day(text).toLowerCase() : `on ${day(text)}`;
const last_day = ({ back }) => in_a_sentence(day(add_days(back, -1)));
function while_away(i) {
    const why = because(i.away, i.place), who = i.who && (i.who === me?.id ? "You do" : `${person(i.who, i.place)?.name.split(" ")[0]} does`);
    return {
        waits: `Paused until ${last_day(i.away)}, ${why}`, before: `Do it before you leave ${on_day(i.away.starts)}`,
        passed: `${who} it this time, ${why}`, open: `Someone else has to do it, ${why}`,
    }[i.away.did];
}

function lists(place = own) {
    const all = place.sql`
        select l.id, t.name, l.kind, l.event, l.starts, l.ends, t.created_at, count(i.id)::int as things,
               count(i.done_at)::int as done, count(*) filter (where i.done_at is null and i.due < ${today}::date)::int as late,
               count(*) filter (where i.done_at is null and i.repeat is not null and i.due > ${today}::date)::int as later
        from to_do_lists l join entities t using (id) left join to_dos i on i.list = l.id
        group by l.id, t.name, t.created_at order by t.created_at, l.id limit 500`;
    // A trip can move in the calendar, and its list goes with it.
    const events = all.map(l => l.event).filter(Boolean);
    const found = events.length ? calendars(place).flatMap(run => run`
        select id, starts::date as starts, ends::date as ends, location from events where id = any(${events})`) : [];
    return all.map(l => {
        const event = found.find(e => e.id === l.event);
        return event ? { ...l, ...event, event: event.id, id: l.id, place } : { ...l, event: null, place };
    });
}
const is_over = trip => Boolean(trip.starts) && days_until(trip.ends || trip.starts) < 0;
// What repeats is never through, so it only counts when it is due.
const left = l => l.things - l.done - l.later;
const soonest = (a, b) => (a.starts || "9999").localeCompare(b.starts || "9999");

function when({ starts, ends }) {
    if (!starts) return "";
    const [from, to] = [day(starts), day(ends || starts)];
    if (from === to) return from;
    // The month and the year are only said once if they are the same.
    const [first, month, year] = from.split(" ");
    if (month && to.endsWith([" " + month, year].filter(Boolean).join(" "))) return `${first}–${to}`;
    return year && to.endsWith(` ${year}`) ? `${first} ${month} – ${to}` : `${from} – ${to}`;
}
const about = trip => [when(trip), trip.location].filter(Boolean).join(" · ");
// The lists that another one can begin with.
const earlier = (all, but) => all.filter(l => is_trip(l) && l.things && l.id !== but).reverse().slice(0, 50)
    .map(l => ({ value: l.id, label: l.name }));

// How much of what nobody has to do soon is shown at first.
const LATER = 8;
// What came from an email or a photo.
const from_somewhere = is_everything ? own.sql`select id from to_do_sources order by found_at desc limit 500`.map(s => s.id) : [];
// What is on one list, what has a day until then on all of them, or what nobody has to do until `after`. What was just
// ticked off can still be put back. Somebody's own page has everything that has a day after that. A task without a day is
// there as well, because whoever just added it looks for it. So is what came from somewhere, because people may not know
// which list it is on, and the hub may have found it.
const things = ({ list = null, until = null, after = null }, place = own) => place.sql`
    select i.*, p.name as person, i.done_at is not null as done,
        (select max((d.done_at at time zone ${zone})::date) from to_dos d where d.repeat_of = i.id) as last,
        s.kind as source_kind, s.source, s.title as source_title, coalesce(s.name is not null, false) as is_found
    from to_dos i join to_do_lists l on l.id = i.list left join to_do_sources s on s.id = i.id
    left join entities p on p.id = case when i.done_at is null then i.who else coalesce(i.done_by, i.who) end
    where (i.list = ${list}::uuid and (l.kind = 'packing' or i.done_at is null or i.done_at > now() - interval '7 days'))
       or (i.done_at is null or i.done_at > now() - interval '1 hour') and (i.due <= ${until}::date
           or ${after}::date is not null and l.kind <> 'packing' and (i.due > ${after}::date and ${is_everything}
               or (i.due is null or i.due > ${after}::date) and (s.id is not null or i.id = any(${from_somewhere}::uuid[]))
               or i.due is null and l.kind = 'tasks'))
    order by case when l.kind = 'packing' then p.name end nulls first, i.due nulls last, i.time nulls last,
        case when ${after}::date is null then i.created_at end, i.created_at desc, i.id limit 1000`.map(i => ({ ...i, place }));
// The others on a list do not see where somebody got a task from, so that is only in their own database.
function with_sources(all) {
    const away = all.filter(i => i.place !== own && !i.source_kind).map(i => i.id);
    const known = away.length ? own.sql`
        select id, kind as source_kind, source, title as source_title, name is not null as is_found from to_do_sources where id = any(${away}::uuid[])` : [];
    return known.length ? all.map(i => ({ ...i, ...known.find(one => one.id === i.id) })) : all;
}
const by_day = (a, b) => `${a.due || "9999"} ${a.time || "24"}`.localeCompare(`${b.due || "9999"} ${b.time || "24"}`);
// The same from everywhere, for whoever has to do it.
const my_things = things => with_sources(everywhere.flatMap(things).filter(i => !is_everything || is_mine(i))).sort(by_day);
// What the page says about the tasks that nobody has written down.
function who_added(all) {
    const found = all.filter(i => i.is_found), one = found.length === 1;
    const from = [...new Set(found.map(i => source(i)?.from).filter(Boolean))], last = from.pop();
    const who = found.every(i => i.place.audience === "private") ? [`Only you can see ${one ? "it" : "them"}.`] : [];
    const added = `The assistant added ${one ? "one" : found.length} of these tasks from ${from.length ? `${from.join(", ")} and ${last}` : last}.`;
    return last && text([added, ...who].join(" "), { size: "small" });
}

// The list that somebody has opened, or the one with the task that they came for, such as from the search.
function list_in({ list, task }) {
    if (list !== undefined || !task) return list;
    return everywhere.flatMap(place => place.sql`select list from to_dos where id = ${task}::uuid`)[0]?.list;
}

function view(state) {
    const all = everywhere.flatMap(lists), planned = in_the_calendar(all.map(l => l.event));
    const id = list_in(state), open = all.find(l => l.id === id) || state.trip && trip_in(state.trip, all, planned);
    if (open && state.past) return history(open, state);
    // With a single list there is nothing to choose.
    const is_enough = all.length === 1 && is_plain(all[0]) && !planned.length;
    if (is_enough && state.past) return history(all[0], state);
    if (is_enough) return [content(all[0], all, state, true), new_lists(all)];
    if (!open) return overview(all, planned, state);
    // Only a list has things.
    return "things" in open ? content(open, all, state) : changed_by(open, all);
}
// A trip in the calendar, whose packing list begins with the first thing on it, or an illness.
function trip_in(event, all, planned) {
    const trip = planned.find(e => e.id === event);
    return all.find(l => l.event === event) || trip && { ...trip, id: null, event, kind: "packing", things: 0, done: 0 } || away_now().find(a => a.event === event);
}

function overview(all, planned, state) {
    const line = l => ({
        title: l.name, text: [is_trip(l) && about(l), is_everything && l.place.name].filter(Boolean).join(" · "), icon: kind(l).icon, press: set({ list: l.id, who: "" }),
        tags: [
            l.late > 0 && { text: `${l.late} overdue`, color: "orange" },
            is_trip(l) && l.things > 0 && !left(l) && !is_over(l) && { text: "All packed", color: "green" },
        ],
        end: is_trip(l) ? l.things ? `${l.done} of ${l.things}` : "" : left(l) ? String(left(l)) : "",
        buttons: [button("Delete", drop(l), { icon: "delete" })],
    });
    const plain = all.filter(is_plain), trips = all.filter(is_trip);
    const coming = trips.filter(l => !is_over(l)).sort(soonest);
    const over = trips.filter(is_over).sort((a, b) => soonest(b, a)).slice(0, 50);
    const soon = my_things(place => things({ until: add_days(today, 7) }, place)), several = soon.some(i => i.list !== soon[0].list);
    const busy = is_everything ? [] : known().filter(p => soon.some(i => whose(i).includes(p.id)));
    const only = busy.length > 1 && busy.find(p => p.id === state.whose);
    const due = soon.filter(i => !only || whose(i).includes(only.id));
    const [now, next] = [due.filter(i => i.due <= today), due.filter(i => i.due > today)];
    const every = my_things(place => things({ after: add_days(today, 7) }, place)), later_lists = every.some(i => i.list !== every[0].list);
    const dated = every.filter(i => i.due);
    // What the others at home could do some day as well stays on its list, or somebody's own page would be full of it.
    const is_theirs = i => !is_everything || i.source_kind || i.place === own || me && whose(i).includes(me.id);
    // Whoever just added one finds it at the top, whichever list it is on.
    const undated = every.filter(i => !i.due && is_theirs(i)).sort((a, b) => `${b.created_at}`.localeCompare(`${a.created_at}`));
    const first = (all, has_all) => has_all ? all : all.slice(0, LATER);
    const [after, someday] = [first(dated, state.every_later), first(undated, state.every_undated)];
    const rows = some => some.map(i => row_for(i, all, { with_list: later_lists, is_overview: true }));
    return [
        plain.length > 0 && form(add_anywhere(plain), act_on(plain[0], "add", plain.length > 1 ? {} : { list: plain[0].id }), { button: "Add" }),
        busy.length > 1 && by_person(busy, today_of()),
        now.length > 0 && list(now.map(i => row_for(i, all, { with_list: several, is_overview: true })), { title: "Today" }),
        next.length > 0 && list(next.map(i => row_for(i, all, { with_list: several, is_overview: true })), { title: "Next 7 days" }),
        after.length > 0 && list(rows(after), { title: "Later" }),
        dated.length > after.length && button(`Show all ${dated.length}`, set({ every_later: true })),
        someday.length > 0 && list(rows(someday), { title: "No date" }),
        undated.length > someday.length && button(`Show all ${undated.length}`, set({ every_undated: true })),
        who_added([...due, ...after, ...someday]),
        ...all_trips(coming, planned, line),
        plain.length > 0 && list(plain.map(line), { title: "Lists" }),
        !all.length && empty("No lists", {
            icon: "chores", text: is_everything ? "Create one for yourself, everyone at home or a group." : WHO[audience].can,
        }),
        new_lists(all),
        over.length > 0 && list(over.map(line), { title: "Past trips" }),
    ];
}

// What changed because somebody is away or ill, with one press to have it all as planned.
function trips_now(place) {
    const all = absences(place), known = all.length ? place.sql`
        select away->>'event' as event, away->>'did' as did, count(*)::int as tasks from to_dos where away ? 'was' and done_at is null group by 1, 2` : [];
    return all.map(a => ({ ...a, at: place, place: a.is_shared ? family_at : place, did: known.filter(one => one.event === a.event) }));
}
function away_now() {
    // Several people can be on the same trip, and it can change what is on several lists.
    const trips = Object.values(Object.groupBy(everywhere.flatMap(trips_now), a => `${a.event}@${a.original || ""}`));
    const all = trips.map(same => ({
        ...same[0], starts: same.map(a => a.starts_on).sort()[0], back: same.map(a => a.back_on).sort().at(-1),
        did: everywhere.flatMap(place => same.find(a => a.at === place)?.did || []),
    }));
    const sum = (a, which) => a.did.filter(one => which.includes(one.did)).reduce((sum, one) => sum + one.tasks, 0);
    const says = (n, one, more) => n > 0 && (n === 1 ? `1 task ${one}` : `${n} tasks ${more}`);
    return all.filter(a => a.did.length || !a.counts).map(a => {
        const change = counts => act_on(a, "during", { event: a.event, original: a.original, counts });
        return {
            event: a.event, kind: a.kind, title: a.title, counts: a.counts, starts: a.starts, about: when({ starts: a.starts, ends: add_days(a.back, -1) }),
            changes: a.counts ? [
                says(sum(a, ["waits"]), "paused", "paused"), says(sum(a, ["before"]), "due before leaving", "due before leaving"),
                says(sum(a, ["passed", "open"]), "for someone else", "for someone else"),
            ].filter(Boolean) : ["Tasks go on as planned"],
            button: a.counts ? button("Keep all as planned", change(false), { icon: "undo", undo: change(true) }) : button("Pause tasks", change(true), { icon: "hourglass", undo: change(false) }),
        };
    });
}
const open_trip = trip => set({ trip, list: null, who: "" });
const in_calendar = event => button("Show in calendar", open_thing("event", event), { icon: "calendar" });
// Every task that is different because somebody is away or ill, whatever list it is on.
function changes(event, all) {
    const some = with_sources(everywhere.flatMap(place => place.sql`
        select i.*, p.name as person, false as done from to_dos i left join entities p on p.id = i.who
        where i.away->>'event' = ${event} and i.done_at is null order by i.created_at, i.id`.map(i => ({ ...i, place })))).sort(by_day);
    const those = (title, ...which) => {
        const rows = some.filter(i => which.includes(i.away.did)).map(i => row_for(i, all, { with_list: true, is_about_trip: true }));
        return rows.length > 0 && list(rows, { title });
    };
    return [those("Due before leaving", "ask", "before"), those("For someone else", "passed", "open"), those("Paused", "waits")];
}
// The same without a packing list, such as for an illness.
const changed_by = (away, all) => [
    row(button("All lists", set({ list: null, trip: null }), { icon: "back" }), away.button, in_calendar(away.event)),
    heading(away.title),
    text([away.about, ...away.changes].join(" · "), { size: "small" }),
    changes(away.event, all),
];
// Each trip once, with what is packed and what else changes because of it. `line` shows a list.
function all_trips(coming, planned, line) {
    const away = away_now(), of = trip => trip.event && away.find(a => a.event === trip.event), with_changes = (item, a) => a ? {
        ...item, text: [item.text, ...a.changes].filter(Boolean).join(" · "), buttons: [a.button, ...item.buttons],
    } : item;
    const rows = [
        ...coming.map(l => ({ ...l, item: with_changes(line(l), of(l)) })),
        ...planned.sort(soonest).slice(0, 4).map(e => ({ ...e, event: e.id, item: with_changes({
            title: e.name, text: about(e), icon: "suitcase", end: "No packing list", press: open_trip(e.id), buttons: [],
        }, of({ event: e.id })) })),
    ];
    const alone = a => ({ ...a, item: with_changes({ title: a.title, text: a.about, icon: a.kind === "away" ? "suitcase" : "medicine", press: open_trip(a.event), buttons: [] }, a) });
    const others = away.filter(a => !rows.some(trip => trip.event === a.event)).map(alone);
    const [trips, ill] = [[...rows, ...others.filter(a => a.kind === "away")].sort(soonest), others.filter(a => a.kind !== "away").sort(soonest)];
    return [
        ill.length > 0 && list(ill.map(a => a.item), { title: "Illness" }),
        trips.length > 0 && list(trips.map(trip => trip.item), { title: "Trips" }),
    ];
}

function new_lists(all) {
    // Things are only copied from a list that the same people see.
    const like = is_everything ? [] : earlier(all);
    const seen_by = is_everything && field("seen_by", "Who can see it", {
        kind: "choice", options: everywhere.map(place => ({ value: place.at || "private", label: place.name, at: place.at })), value: "private",
    });
    return row(
        button("New list", dialog([
            field("name", "Name"),
            field("kind", "Type", { kind: "choice", options: [{ value: "tasks", label: "Tasks" }, { value: "shopping", label: "Shopping" }], value: "tasks" }),
            seen_by,
        ], act("create"), { title: "New list", button: "Create" }), { icon: "add" }),
        button("New packing list", dialog([
            field("name", "Destination", { placeholder: "Lisbon, Grandma's…" }),
            field("starts", "From", { kind: "date", optional: true }),
            field("ends", "Until", { kind: "date", optional: true }),
            like.length > 0 && field("like", "Copy items from", {
                kind: "choice", options: [{ value: "", label: "None" }, ...like], optional: true,
            }),
            seen_by,
        ], act("create", { kind: "packing" }), { title: "New packing list", button: "Create" }), { icon: "suitcase" }),
    );
}
const drop = l => act_on(l, "drop", { id: l.id }, { confirm: `Delete “${l.name}”${l.things ? " and everything on it" : ""}?` });

// Whatever lasts at least a night and is not too far away.
// What is in the calendar of another home is their trip.
function in_the_calendar(known) {
    const all = is_everything ? everywhere.map(place => [place.sql, place]) : calendars(own).map(run => [run, own]);
    return all.flatMap(([run, place]) => run`
        select e.id, t.name, e.starts::date as starts, e.ends::date as ends, e.location
        from events e join entities t using (id) join calendars c on c.id = e.calendar_id
        where c.content->>'type' <> 'shared' and e.repeat is null and e.series_id is null and e.status <> 'cancelled'
          and e.ends - e.starts >= interval '18 hours' and e.ends::date > e.starts::date
          and e.ends::date >= ${today}::date and e.starts::date <= ${add_days(today, 120)}::date
        order by e.starts limit 30`.map(e => ({ ...e, place }))).filter(e => !known.includes(e.id));
}

// Faces to pick from. The ring around each one shows how much is done.
const faces = (name, some, all, of) => tabs(name, [
    { value: "", label: all, progress: of?.(null) },
    ...some.map(p => ({ value: p.id, label: p.name.split(" ")[0], person: p.name, progress: of?.(p.id) })),
]);
const by_person = (some, of) => some.length > 1 && faces("whose", some, "Everyone", of);
// How much of what was due until today is done, for one person or for everyone.
function today_of() {
    const all = sql`
        select coalesce(i.done_by, i.who) as who, count(i.done_at)::int as done, count(*)::int as things
        from to_dos i join to_do_lists l on l.id = i.list
        where l.kind <> 'packing' and ((i.done_at at time zone ${zone})::date = ${today}::date
            or i.done_at is null and i.due <= ${today}::date)
        group by 1`;
    return id => {
        const some = all.filter(one => !id || one.who === id), sum = what => some.reduce((sum, one) => sum + one[what], 0);
        return [sum("done"), sum("things")];
    };
}

// Who does it, in the line where it is added. Whoever adds it comes first. The others at home cannot see a private list, so
// it goes to one that they can see.
const family_at = everywhere.find(place => place.audience === "home");
const DOERS = (() => {
    const all = family_at ? people(family_at) : [], is_me = p => p.id === me?.id;
    return all.length > 1 ? [
        field("people", "", {
            kind: "people", optional: true, placeholder: "Assign to",
            options: [...all.filter(is_me), ...all.filter(p => !is_me(p))].map(p => ({ value: p.id, label: p.name, ...(family_at !== own && !is_me(p) && { at: family_at.at }) })),
        }),
        field("turns", "", { kind: "turns", value: "fair" }),
    ] : [];
})();
// The lists to add something to, beginning with where it goes if nobody chooses. What was on a list before belongs there
// again. The first task for everyone at home, or for somebody alone, makes a list for it.
const FIRST = "first", MY_FIRST = "my first";
function choose_list(some) {
    const choices = some.map(l => ({
        value: l.id, label: is_everything ? `${l.name} (${l.place.name})` : l.name, at: l.place.at,
        ...(l.kind === "shopping" ? { words: [...words_to_buy(), ...names_on(l)] } : { tasks: names_on(l) }),
    }));
    const has = place => some.some(l => l.place === place && l.kind === "tasks"), first = (value, place) => ({ value, label: `Tasks (${place.name})`, at: place.at });
    if (is_everything && !has(own)) choices.unshift(first(MY_FIRST, own));
    if (is_everything && family_at && !has(family_at)) choices.push(first(FIRST, family_at));
    return choices.length > 1 && field("list", "", { kind: "choice", value: choices[0].value, options: choices });
}
const names_on = l => l.place.sql`select lower(name) as name from to_dos where list = ${l.id}::uuid group by 1 order by max(created_at) desc limit 500`.map(i => i.name);
// Everything that has to be done can be added here, wherever it goes then.
const add_anywhere = some => [field("name", "", { placeholder: KINDS.tasks.add, reads: true }), choose_list(some), ...DOERS, ...DAYS];
// When something is due, in the line where it is added.
const DAYS = [
    field("due", "", { kind: "date", optional: true, placeholder: "Due date" }),
    // Only there if somebody types a time.
    field("time", "", { kind: "time", optional: true }),
    field("repeat", "", { kind: "repeat", optional: true, after_done: true }),
];

function row_for(i, all, { with_list = false, with_last = false, is_overview = false, is_about_trip = false } = {}) {
    const on = all.find(l => l.id === i.list), others = all.filter(l => is_plain(l) && l.place === i.place);
    const family = people(i.place), doer = doer_at(i.place);
    const mine = [i.who, ...(i.who ? [] : for_whom(i))].includes(doer), several = !i.done && for_whom(i).length > 1;
    // Everything among your own tasks is yours, so your portrait in front of each would say nothing. It says who else.
    const is_yours = is_overview && is_everything, others_too = is_yours && !i.repeat && for_whom(i).filter(id => id !== doer);
    return {
        title: i.name, person: is_yours ? undefined : i.person, people: several && !i.person && !is_yours ? named(i) : [],
        text: [
            !i.done && (i.away?.was ? while_away(i) : i.away?.starts ? `${sentence(because(i.away, i.place))} ${when({ starts: i.away.starts, ends: add_days(i.away.back, -1) })}`
                : is_in_between(i) && why_not(i)), with_list && on.name, with_list && is_everything && i.place.name, i.repeat && repeat_text(i.repeat, i.first_due || i.due || today),
            several && i.repeat && how_shared(i),
            several && others_too?.length > 0 && `With ${first_names({ ...i, people: others_too })}`,
            is_yours && i.place !== own && !i.done && !whose(i).length && "Not assigned to anyone",
            with_last && i.last && `Last done ${in_a_sentence(day(i.last))}`,
            i.notes.split("\n")[0],
        ].filter(Boolean).join(" · "),
        checked: i.done, check: act_on(i, "tick", { id: i.id, done: !i.done, due: i.due }),
        tags: [
            source(i) && { text: i.source_title || source(i).from, icon: source(i).icon, press: open_thing(i.source_kind, i.source) },
            i.away && !i.done && !is_about_trip && { text: i.away.title, icon: "calendar", press: open_thing("event", i.away.event) },
            is_due(i),
        ],
        attachments: i.id,
        press: dialog([
            field("name", "Name", { value: i.name }),
            is_trip(on) && family.length > 1 && field("who", "For", {
                kind: "choice", options: [{ value: "", label: "Everyone" }, ...options(family)], value: i.who || "", optional: true,
            }),
            is_plain(on) && family.length > 1 && field("people", "Assigned to", { kind: "people", options: options(family), value: in_turn(i), optional: true }),
            is_plain(on) && family.length > 1 && field("turns", "Turns", { kind: "turns", value: i.turns }),
            is_plain(on) && field("due", "Due date", { kind: "date", value: i.due, optional: true }),
            is_plain(on) && field("time", "Time", { kind: "time", value: i.time, optional: true, placeholder: "No reminder" }),
            is_plain(on) && field("repeat", "Repeat", { kind: "repeat", value: i.repeat, optional: true, after_done: true }),
            is_plain(on) && others.length > 1 && field("list", "List", { kind: "choice", options: options(others), value: i.list }),
            is_plain(on) && (i.repeat || i.away?.was || is_in_between(i)) && field("when_away", i.place.audience === "private" ? "While you're away" : "While everyone's away", {
                kind: "choice", options: [{ value: "", label: `Automatic (${ways(i)[when_away({ ...i, when_away: null })].toLowerCase()})` }, ...Object.entries(ways(i)).map(([value, label]) => ({ value, label }))],
                value: i.when_away || "", optional: true,
            }),
            field("notes", "Notes", { kind: "long", value: i.notes, optional: true }),
        ], act_on(i, "change", { id: i.id }), { title: kind(on).edit, button: "Save", attachments: i.id }),
        buttons: [
            doer && is_plain(on) && !i.done && !mine && take(i),
            is_in_between(i) && button("Pause until someone's back", act_on(i, "wait", { id: i.id }), { icon: "hourglass", undo: back(i) }),
            i.away?.was && !i.done && button("Keep as planned", act_on(i, "keep", { id: i.id }), { icon: "undo", undo: back(i) }),
            i.repeat && !i.done && skip(i),
            i.is_found && !i.done && button("Not a task", act_on(i, "dismiss", { id: i.id }), { icon: "not-allowed", undo: back(i) }),
            button("Delete", act_on(i, "remove", { id: i.id }), { icon: "delete", undo: back(i) }),
        ],
    };
}
const is_due = i => i.due && !i.done && { text: day(i.due), time: i.time, color: i.due < today ? "red" : i.due === today ? "orange" : "gray" };
const in_a_sentence = day => ["Today", "Tomorrow", "Yesterday"].includes(day) ? day.toLowerCase() : day;
const back = i => act_on(i, "restore", as_kept(i));
const take = i => button("I'll do it", act_on(i, "take", { id: i.id, who: doer_at(i.place || own) }), { icon: "hand", undo: back(i) });
const skip = i => button("Skip", act_on(i, "skip", { id: i.id, due: i.due }), { icon: "skip-next", undo: back(i) });

// Who did what, for a list of tasks.
function history(l, state) {
    const all = l.place.sql`
        select i.id, i.name, p.id as who, p.name as person, (i.done_at at time zone ${zone})::date as day
        from to_dos i left join entities p on p.id = coalesce(i.done_by, i.who)
        where i.list = ${l.id}::uuid and i.done_at is not null order by i.done_at desc, i.id limit 300`;
    const doers = known(l.place).filter(p => all.some(i => i.who === p.id));
    const only = doers.length > 1 && doers.find(p => p.id === state.whose);
    const months = Object.groupBy(all.filter(i => !only || i.who === only.id), i => i.day.slice(0, 7));
    return [
        row(button("Back", set({ past: null }), { icon: "back" })),
        heading(`History of ${l.name}`),
        by_person(doers),
        all.length ? Object.values(months).map(some => list(some.map(i => ({
            title: i.name, person: i.person, end: day(i.day), buttons: [button("Not done", act_on(l, "tick", { id: i.id, done: false }), { icon: "undo" })],
        })), { title: month(some[0].day) })) : empty("No completed tasks", { icon: "history" }),
    ];
}
const month = day => `${["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][day.slice(5, 7) - 1]} ${day.slice(0, 4)}`;

function content(l, all, state, is_only = false) {
    const { add, none, open: to_do, all: finished, done: ticked, icon } = kind(l), every = with_sources(things({ list: l.id }, l.place));
    const family = people(l.place), whom = WHO[l.place.audience];
    const for_one = is_trip(l) && family.length > 1 && [{ value: "", label: "Everyone" }, ...options(family)];
    const packers = for_one ? family.filter(p => every.some(i => i.who === p.id)) : [];
    const who = packers.some(p => p.id === state.who) ? state.who : "";
    const seen = every.filter(i => !who || i.who === who), done = seen.filter(i => i.done);
    const is_later = i => i.repeat && i.due > today;
    const open = seen.filter(i => !i.done && !is_later(i)), upcoming = seen.filter(i => !i.done && is_later(i));
    const into = l.id ? { list: l.id } : { event: l.event }, away = is_trip(l) && l.event && away_now().find(a => a.event === l.event);
    const like = earlier(all.filter(other => other.place === l.place), l.id), details = [when(l), l.location].filter(Boolean).join(", ");
    // Somebody can only do what they can see, so a new task can go to another list from here.
    const elsewhere = l.kind === "tasks" && l.place === own && is_everything
        && choose_list([l, ...all.filter(other => other.place === family_at && other.kind === "tasks")]);
    return [
        row(
            !is_only && button("All lists", set({ list: null, trip: null }), { icon: "back" }),
            is_trip(l) && button("Suggest items", ask(
                `Suggest what to pack for “${l.name}”${details && ` (${details})`} and put it on ${whom.packing}. `
                + "Consider the destination, the weather there, who is coming and what we took on past trips."), { icon: "assistant" }),
            l.kind === "tasks" && button("Suggest tasks", ask(
                `Suggest tasks that come up regularly for ${whom.tasks} “${l.name}”, such as cleaning and maintenance. `
                + "Consider our home and what is on our lists already, and say how often each should repeat. Add the ones I choose."), { icon: "assistant" }),
            l.kind === "tasks" && l.done > 0 && button("History", set({ past: true }), { icon: "history" }),
            away?.button,
            l.id && button("Edit", dialog([
                field("name", is_trip(l) ? "Destination" : "Name", { value: l.name }),
                // The calendar says when it is, for a trip that is there.
                is_trip(l) && !l.event && field("starts", "From", { kind: "date", value: l.starts, optional: true }),
                is_trip(l) && !l.event && field("ends", "Until", { kind: "date", value: l.ends, optional: true }),
            ], act_on(l, "rename", { id: l.id }), { title: "Edit list", button: "Save" }), { icon: "edit" }),
            l.id && button("Share", share(l.id, l.name), { icon: "share" }),
            is_trip(l) && l.event && in_calendar(l.event),
        ),
        is_trip(l) ? progress(l.things ? l.done / l.things : 0, {
            label: [l.name, when(l)].filter(Boolean).join(", "), end: l.things ? `${l.done} of ${l.things} packed` : "", color: "green",
        }) : heading(l.name),
        is_everything && text(l.place === own ? whom.sees : whom.can, { size: "small" }),
        form([
            field("name", "", { placeholder: add, reads: is_plain(l) }),
            elsewhere,
            ...(l.kind === "tasks" && (l.place === own || l.place === family_at) ? DOERS : []),
            ...(l.kind === "tasks" ? DAYS : []),
            for_one && field("who", "", { kind: "choice", options: for_one, value: who }),
        ], act_on(l, "add", elsewhere ? {} : into), { button: "Add" }),
        packers.length > 0 && faces("who", packers, "All", id => {
            const some = every.filter(i => !id || i.who === id);
            return [some.filter(i => i.done).length, some.length];
        }),
        open.length ? list(open.map(i => row_for(i, all, { with_last: true })), { title: upcoming.length ? to_do : null })
            : seen.length ? empty(finished, { icon })
            : empty(none, {
                icon, text: is_trip(l) ? "Add items above, or let the assistant suggest some." : "",
                button: is_trip(l) && like.length ? button("Copy from another list", dialog([
                    field("like", "List", { kind: "choice", options: like, value: like[0].value }),
                ], act_on(l, "copy", into), { title: "Copy from another list", button: "Copy" }), { icon: "copy" }) : null,
            }),
        upcoming.length > 0 && list(upcoming.map(i => row_for(i, all, { with_last: true })), { title: "Upcoming" }),
        done.length > 0 && list(done.map(i => row_for(i, all, { with_last: true })), { title: ticked }),
        away && [away.counts ? null : text(away.changes.join(" · "), { size: "small" }), ...changes(l.event, all)],
    ];
}

// Each list has a widget for the desktop. Whoever has some of their own has one with everything that they have to do, too.
const MINE = "mine";
const ON_DESKTOP = { shopping: "Check off items and add new ones.", tasks: "Check off tasks and add new ones.", packing: "Check off what you've packed and add items." };
function widgets() {
    const all = lists().filter(l => !is_over(l)), who = WHO[audience];
    return [
        is_everything && { id: MINE, name: everything, about: "See everything you have to do, from all lists. Check off tasks and add new ones." },
        ...Object.entries(ON_DESKTOP).flatMap(([which, can]) => all.filter(l => l.kind === which).sort(which === "packing" ? soonest : undefined).map(l => ({
            id: l.id, name: l.name, icon: kind(l).icon, about: `${can} ${who.sees}`, open: { list: l.id, who: "" },
        }))),
    ];
}
function widget(id) {
    const l = id !== MINE && lists().find(l => l.id === id);
    if (!l && id !== MINE) return null;
    const { add, none, all: finished, icon } = l ? kind(l) : KINDS.tasks;
    // What is due again later is not what anybody looks for there, so it comes last.
    const is_later = i => Boolean(i.repeat) && i.due > today;
    const open = l ? things({ list: id }).filter(i => !i.done).sort((a, b) => is_later(a) - is_later(b)) : my_things(to_do_at);
    const row = i => ({
        title: i.name, person: i.person, people: i.person ? [] : named(i), tags: [is_due(i)], checked: false,
        check: act_on(i, "tick", { id: i.id, done: true, due: i.due }), uncheck: act_on(i, "tick", { id: i.id, done: false }),
    });
    return [
        open.length ? list(open.map(row)) : empty(l && !l.things ? none : finished, { icon }),
        l ? form([field("name", "", { placeholder: add, reads: is_plain(l) }), ...(l.kind === "tasks" ? [...(is_everything ? [] : DOERS), ...DAYS] : [])], act("add", { list: id }), { button: "Add" })
            : form(add_anywhere(everywhere.flatMap(lists).filter(is_plain)), act("add"), { button: "Add" }),
    ];
}
// What has a day, or was found somewhere, wherever it is. What has none is only there if it is on somebody's own lists, because
// that is where they add it.
const to_do_at = place => place.sql`
    select i.*, p.name as person, false as done
    from to_dos i join to_do_lists l on l.id = i.list left join entities p on p.id = i.who
    where l.kind <> 'packing' and i.done_at is null
      and (i.due is not null or i.id = any(${from_somewhere}::uuid[]) or l.kind = 'tasks' and ${place === own})
    order by i.due nulls last, i.time nulls last, i.created_at, i.id limit 200`.map(i => ({ ...i, place }));

// Such as "Buy milk, eggs and bread". What to pack has no words before it.
const split_up = (text, kind) => things_in(text, words_to_buy().filter(word => kind === "shopping" || !word.endsWith(" ")));
const find = id => sql`select * from to_dos where id = ${id}::uuid`[0];
// The day it begins on. Something that repeats has to begin on one of its days.
function first_day(repeat, due) {
    if (!repeat) return due || null;
    const first = next_day(repeat, due || today);
    if (!first) throw new Error("There is no date before the end date");
    return first;
}
function go_on(i, due, who) {
    sql`update to_dos set first_due = coalesce(first_due, due), due = ${due}::date, moved_from = null, who = ${who}::uuid, turn_of = null,
        away = null, by_hand = false, done_at = null, done_by = null where id = ${i.id}::uuid`;
}
// Leaves a row that says it was done, and goes on with the next time. False if this was the last one, or the only one.
function complete(i, by, day = today, at = now) {
    // Whoever does it before they leave, or while the others are away, did the one that was paused.
    const at_first = i.away?.did === "waits" ? planned(i) : i, next = i.repeat && i.due && following(at_first, day);
    if (!next) return false;
    sql`insert into to_dos (list, name, notes, who, people, turns, turn_of, due, time, moved_from, away, by_hand, repeat_of, done_at, done_by) values
        (${i.list}::uuid, ${i.name}, ${i.notes}, ${i.who}::uuid, ${i.people}::uuid[], ${i.turns}, ${i.turn_of}::uuid, ${at_first.due}::date, ${i.time}::time, ${at_first.moved_from}::date,
         ${at_first.away}::jsonb, ${i.by_hand}, ${i.id}::uuid, ${at}::timestamptz, ${by}::uuid)`;
    go_on(i, next, next_turn(i));
    return true;
}

// The assistant writes to the table itself: it may have left out the first day or whose turn it is. And what was missed
// moves on to its newest day.
function caught_up(i) {
    const due = i.due ? missed(i) : next_day(i.repeat, today), is_open = !i.who && (!i.people || takes_turns(i));
    // In a fixed order the turn of a week that was missed is over.
    const passed = i.turns === "fixed" && takes_turns(i) && i.due && due > i.due ? repeat_days(i.repeat, i.first_due || i.due, add_days(i.due, 1), due).length : 0;
    // Whoever stepped in did so for that day only.
    const who = is_open ? for_whom(i)[0] || null : passed ? next_turn(i, passed) : due !== i.due && i.turn_of || i.who;
    return due && due !== i.due ? { ...i, due, who, first_due: i.first_due || i.due, moved_from: null, turn_of: null, by_hand: false } : { ...i, who };
}
const WHEN_AND_WHO = ["due", "who", "turn_of", "first_due", "moved_from"];
const some_of = (i, names) => Object.fromEntries(names.map(name => [name, i[name] ?? null]));
const is_like = (a, b, names) => JSON.stringify(some_of(a, names)) === JSON.stringify(some_of(b, names));
// Every task is as it should be after this, without anybody opening the page: what repeats has moved on if it was missed,
// and what somebody can't do while they are away is paused or passed on. Gives back what it did, in words.
function put_right() {
    const away = absences(own).filter(a => a.counts), is_somebody_away = away.length > 0;
    KIND_OF_TASK.ask(sql`
        select distinct i.name from to_dos i join to_do_lists l on l.id = i.list
        where i.done_at is null and i.when_away is null and l.kind <> 'packing' and i.away->>'did' is distinct from 'ask'
          and (i.repeat is not null or i.due < ${away.map(a => a.back_on).sort().at(-1) || null}::date)
        order by i.name`.map(i => i.name));
    const all = sql`
        select i.*, (i.done_at at time zone ${zone})::date as done_on from to_dos i join to_do_lists l on l.id = i.list
        where i.repeat is not null and (i.done_at is not null or i.due is null or i.due < ${today}::date or i.away is not null
            or i.who is null and i.people <> '{}' and i.turns <> 'together' or ${is_somebody_away} and l.kind <> 'packing')
          or i.repeat is null and i.done_at is null and l.kind <> 'packing' and (i.away ? 'was' or ${is_somebody_away} and i.due is not null and not i.by_hand and i.away is null)
        order by coalesce(i.away->'was'->>'due', i.due::text), i.id`;
    const did = { late: [], others: [], waits: [], before: [], passed: [], open: [], planned: [] }, to_be = [], back_on = {};
    for (const i of all) {
        if (i.done_at) {
            if (complete(i, i.done_by || i.who, i.done_on, i.done_at)) did.others.push(i.name);
            continue;
        }
        // Once they are back it goes on from how it is. And whoever changed it in the table had a reason.
        const is_changed = i.away && (i.due !== i.away.now.due || i.who !== i.away.now.who);
        const first = is_changed ? { ...i, away: null, by_hand: true } : i.away?.back <= today && i.away.did !== "open" ? { ...i, away: null } : planned(i);
        const base = i.repeat ? caught_up(first) : first, to = around(base);
        // What has no days of its own would all come on the day they are back.
        if (to.away?.did === "waits" && (!i.repeat || i.repeat.after_done)) to.due = add_days(to.due, Math.floor((back_on[to.due] = (back_on[to.due] ?? -1) + 1) / 2));
        if (to.away) to.away = { ...to.away, was: some_of(base, WHEN_AND_WHO), now: { due: to.due, who: to.who } };
        to_be.push(to);
        const is_same_away = is_like(to.away || {}, i.away || {}, ["did", "event", "title", "starts", "back", "kind", "who"]);
        if (is_same_away && is_like(to, i, [...WHEN_AND_WHO, "by_hand"])) continue;
        sql`update to_dos set due = ${to.due}::date, who = ${to.who}::uuid, turn_of = ${to.turn_of || null}::uuid, first_due = ${to.first_due || null}::date,
            moved_from = ${to.moved_from || null}::date, away = ${to.away}::jsonb, by_hand = ${to.by_hand} where id = ${i.id}::uuid`;
        if (to.away) did[to.away.did].push(i.name);
        else if (base.due !== first.due) did[first.due ? "late" : "others"].push(i.name);
        else if (base.who !== first.who) did.others.push(i.name);
        else if (i.away && !is_changed && i.away.back > today) did.planned.push(i.name);
    }
    find_someone(to_be);
    const says = (names, one, more) => names.length > 0 && `${names.length === 1 ? one : more.replace("#", names.length)}: ${names.join(", ")}`;
    return [
        says(did.waits, "Paused a task because someone is away", "Paused # tasks because someone is away"),
        says(did.before, "Moved a task to before a trip", "Moved # tasks to before a trip"),
        says([...did.passed, ...did.open], "Passed on a task because someone is away", "Passed on # tasks because someone is away"),
        says(did.planned, "Put a task back as planned", "Put # tasks back as planned"),
        says(did.late, "Rescheduled a missed task", "Rescheduled # missed tasks"),
        did.others.length > 0 && `Updated the due date or assignee of ${did.others.join(", ")}`,
    ].filter(Boolean).join(". ") || undefined;
}
function put_back(i, by_hand = false) {
    if (!i?.away?.was) return;
    const { due, who, turn_of, first_due, moved_from } = i.away.was;
    sql`update to_dos set due = ${due}::date, who = ${who}::uuid, turn_of = ${turn_of}::uuid, first_due = ${first_due}::date, moved_from = ${moved_from}::date,
        away = null, by_hand = ${by_hand} where id = ${i.id}::uuid`;
    return i;
}
// On a long trip somebody has to water the plants. It is one task for all of that, and whoever deletes it does not get it
// again.
function find_someone(all) {
    const trips = absences(own).filter(a => a.counts && a.kind === "away" && a.person === (audience === "private" ? me.id : null));
    // Every week is every seven days, whenever they leave. A little later than that does no harm.
    const is_too_long = (i, trip) => {
        const before = add_days(trip.starts_on, -1), first = i.first_due || i.due;
        const from = i.repeat.after_done ? before : next_day(i.repeat, first, before), next = from && next_day(i.repeat, first, from);
        const gap = next && days_until(next) - days_until(from);
        return gap && add_days(before, gap + Math.floor(gap / 2)) < trip.back_on;
    };
    const known = sql`select * from to_dos where away->>'did' = 'ask' and done_at is null`;
    for (const trip of trips) {
        const name = `${trip.event}@${trip.original || ""}`, there = known.find(i => i.away.trip === name);
        // Whoever has left can't ask the neighbor any more.
        const some = trip.starts_on > today && trip.starts_on <= add_days(today, 14) ? all.filter(i => i.repeat && when_away(i, own) === "someone" && !i.by_hand && is_too_long(i, trip)) : [];
        const what = some.map(i => `“${i.name}”`), last = what.pop(), title = `Find someone for ${what.length ? `${what.join(", ")} and ` : ""}${last}`;
        if (there) there.is_needed = some.length > 0 || trip.starts_on <= today;
        if (!last) continue;
        const away = { ...reason("ask", trip, audience === "private" ? [me.id] : null), trip: name, name: title };
        if (there) {
            // Unless somebody has given it another name.
            if (there.name === there.away.name && !is_like(there.away, away, ["name", "title", "starts", "back"])) sql`update to_dos set name = ${title}, away = ${away}::jsonb where id = ${there.id}::uuid`;
        } else if (sql`insert into to_do_trips (trip) values (${name}) on conflict do nothing returning trip`.length) sql`
            insert into to_dos (list, name, due, away) values (${some[0].list}::uuid, ${title}, ${later(today, add_days(trip.starts_on, -5))}::date, ${away}::jsonb)`;
    }
    const gone = known.filter(i => !i.is_needed);
    if (!gone.length) return;
    sql`delete from to_dos where id = any(${gone.map(i => i.id)}::uuid[])`;
    sql`delete from to_do_trips where trip = any(${gone.map(i => i.away.trip)}::text[])`;
}

function make({ name, kind = "tasks", event, starts, ends }) {
    if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
    const [{ id }] = sql`
        with made as (insert into entities (kind, name) values ('list', ${name}) returning id)
        insert into to_do_lists (id, kind, event, starts, ends)
        select id, ${kind}, ${event || null}::uuid, ${starts || null}::date, ${ends || null}::date from made returning id`;
    return id;
}

// Whoever puts something on a day of a trip that is known already means that day, such as cleaning the cabin.
const is_chosen = i => !i.repeat && Boolean(i.due) && !able(i, i.due);

// The packing list of a trip in the calendar, which may be the first time that anybody needs one.
function packing_for(event) {
    const [known] = sql`select id from to_do_lists where event = ${event}::uuid`;
    const [trip] = calendars(own).flatMap(run => run`
        select t.name, e.starts::date as starts, e.ends::date as ends from events e join entities t using (id) where e.id = ${event}::uuid`);
    if (!known && !trip) throw new Error("This trip is no longer in the calendar");
    return known ? known.id : make({ ...trip, event, kind: "packing" });
}

const actions = {
    create({ name, kind, starts, ends, like }, state) {
        state.list = make({ name, kind, starts, ends: ends || starts });
        if (like) actions.copy({ list: state.list, like });
    },
    copy({ list, event, like }, state) {
        if (event) list = state.list = packing_for(event);
        sql`insert into to_dos (list, name, who) select ${list}::uuid, name, who from to_dos where list = ${like}::uuid order by created_at, id`;
    },
    rename({ id, name, starts, ends }) {
        sql`update entities set name = ${name} where id = ${id}::uuid`;
        if (starts === undefined) return;
        if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
        sql`update to_do_lists set event = null, starts = ${starts}::date, ends = ${ends || starts}::date where id = ${id}::uuid`;
    },
    drop({ id }, state) {
        sql`delete from entities where id = ${id}::uuid`;
        state.list = state.past = state.trip = null;
    },
    // Without a list it goes on the first one, so that something else can add what somebody has to do.
    add({ list = null, event, name, who, people: chosen, turns, due, time, repeat }, state) {
        if (event) list = state.list = packing_for(event);
        if ([FIRST, MY_FIRST, ""].includes(list)) list = null;
        const [on] = sql`
            select l.id, l.kind from to_do_lists l join entities t using (id)
            where l.id = ${list}::uuid or (${list}::uuid is null and l.kind = 'tasks') order by t.created_at, l.id limit 1`;
        const { id, kind } = on || { id: make({ name: "Tasks" }), kind: "tasks" };
        const split = kind === "tasks" ? [name] : split_up(name, kind).map(thing => thing[0].toUpperCase() + thing.slice(1));
        const known = kind === "tasks" ? [] : sql`
            select id, lower(name) as name, done_at is not null as done from to_dos where list = ${id}::uuid and who is not distinct from ${who || null}::uuid`;
        const missing = split.filter((thing, at) => !known.some(i => i.name === thing.toLowerCase() && (!i.done || kind === "packing")) && split.indexOf(thing) === at);
        if (!missing.length) throw new Error("This is already on the list");
        due = first_day(repeat, due || (time ? today : null));
        const to = chosen ? assign({ people: [] }, chosen.filter(id => person(id)), repeat, turns) : { who: who || null, people: null, turns: "fair" };
        for (const thing of missing) {
            // What was bought last week is needed again.
            const again = known.filter(i => i.name === thing.toLowerCase()).map(i => i.id);
            if (again.length) sql`delete from to_dos where id = any(${again})`;
            sql`insert into to_dos (list, name, who, people, turns, due, time, repeat, by_hand) values
                (${id}::uuid, ${thing}, ${to.who}::uuid, ${to.people}::uuid[], ${to.turns}, ${due}::date, ${time || null}::time, ${repeat || null}::jsonb, ${is_chosen({ ...to, due, repeat })})`;
        }
        if (repeat) put_right();
    },
    change({ id, name, who, people, turns, due, time, repeat, list, notes, when_away }) {
        const [was] = sql`
            select *, due is not distinct from ${due || null}::date and repeat is not distinct from ${repeat || null}::jsonb as is_same
            from to_dos where id = ${id}::uuid`;
        if (!was) return;
        const to = people === undefined ? { who: who || null, people: null, turns: was.turns } : assign(was, people || [], repeat, turns || undefined);
        // While somebody is away the form shows who does it instead, and when. Whatever nobody touched there stays as planned.
        const is_same_who = is_like(to, was, ["who", "people", "turns"]), first = planned(was);
        const next = is_same_who ? first : to, plan = was.is_same ? { ...first, by_hand: was.by_hand } : { due: first_day(repeat, due), by_hand: (due || null) !== was.due && (repeat ? Boolean(was.away) : is_chosen({ ...next, due })) };
        sql`update to_dos set name = ${name}, list = coalesce(${list || null}::uuid, list), notes = coalesce(${notes}, notes),
                who = ${next.who}::uuid, people = ${next.people}::uuid[], turns = ${next.turns}, turn_of = ${next.turn_of || null}::uuid,
                due = ${plan.due}::date, time = ${plan.due ? time || null : null}::time, repeat = ${repeat || null}::jsonb, first_due = ${plan.first_due || null}::date, moved_from = ${plan.moved_from || null}::date,
                by_hand = ${plan.by_hand}, away = case when away->>'did' = 'ask' then away end,
                when_away = ${when_away === undefined ? was.when_away : when_away || null}
            where id = ${id}::uuid`;
        put_right();
    },
    // Only this time. What comes after it stays on its days.
    move({ id, day, time = null }) {
        const is_kept = is_chosen({ ...find(id), due: day });
        sql`update to_dos set due = ${day}::date, time = ${time}::time, first_due = case when repeat is not null then coalesce(first_due, due) end,
            moved_from = case when repeat is not null then coalesce(moved_from, due) end, by_hand = repeat is not null or ${is_kept},
            away = case when away->>'did' = 'ask' then away end where id = ${id}::uuid`;
    },
    // Whatever changed because somebody is away goes back, for this one or for everything during a trip.
    keep({ id }) {
        const i = put_back(find(id), true);
        if (i) return `“${i.name}” is due as planned`;
    },
    wait({ id }) {
        sql`update to_dos set when_away = 'waits' where id = ${id}::uuid`;
        put_right();
        const i = find(id);
        if (i?.away) return `“${i.name}” paused until ${in_a_sentence(day(i.due))}`;
    },
    during({ event, original, counts }) {
        const [trip] = sql`update absences set counts = ${counts} where event = ${event}::uuid and original is not distinct from ${original || null}::timestamp returning title`;
        own.absences = undefined;
        put_right();
        if (trip) return counts ? `Tasks wait during “${trip.title}”` : `Tasks go on as planned during “${trip.title}”`;
    },
    // Somebody adds it in the calendar.
    plan({ title, day, time, repeat }) {
        if (!title) throw new Error("Add a title");
        actions.add({ name: title, due: day, time, repeat });
    },
    // Of what repeats only this time, and then it is for the same people as before.
    take({ id, who }) {
        // It is due as planned if they are there then.
        put_back(find(id));
        sql`update to_dos set people = case when repeat is not null then coalesce(people, array_remove(array[coalesce(turn_of, who)], null)) end,
            turn_of = case when repeat is not null then coalesce(turn_of, who) end, who = ${who || null}::uuid where id = ${id}::uuid`;
        put_right();
        const i = who === doer && find(id);
        if (i) return `“${i.name}” assigned to you`;
    },
    skip({ id, due }) {
        const i = find(id);
        if (i && due && i.due !== due) return;
        // What had to be done before they leave can wait until they are back.
        const next = i && i.repeat && (i.away?.did === "before" ? following(i, add_days(i.away.back, -1)) : after_skipping(i));
        if (next === null) throw new Error("This was the last time");
        if (!next) return;
        go_on(i, next, i.turns === "fixed" ? next_turn(i) : i.turn_of || i.who);
        put_right();
        return `“${i.name}” skipped until ${in_a_sentence(day(next))}`;
    },
    tick({ id, done, due }) {
        const i = find(id);
        // Two people can check off the same one at the same time, and that is not the next one as well.
        const is_done = i && done && due && i.due !== due && sql`select from to_dos where repeat_of = ${id}::uuid and due = ${due}::date`.length;
        if (!i || is_done) return;
        if (done && complete(i, i.who || doer)) return void put_right();
        // Taking the tick away also takes back that it has moved on. In a notice only the one that goes on is known.
        const [last] = done || (i.done_at && !i.repeat_of) ? [] : sql`
            select d.*, not exists (select from to_dos o where o.repeat_of = t.id and o.done_at > d.done_at) and t.done_at is null as is_newest
            from to_dos d join to_dos t on t.id = d.repeat_of
            where t.repeat is not null and (d.id = ${id}::uuid or t.id = ${id}::uuid) order by d.done_at desc limit 1`;
        if (last) {
            if (last.is_newest) sql`
                update to_dos set due = ${last.due}::date, moved_from = ${last.moved_from}::date, who = ${last.who}::uuid,
                    people = ${last.people}::uuid[], turns = ${last.turns}, turn_of = ${last.turn_of}::uuid, away = ${last.away}::jsonb, by_hand = ${last.by_hand}, done_at = null where id = ${last.repeat_of}::uuid`;
            sql`delete from to_dos where id = ${last.id}::uuid`;
            put_right();
        } else sql`
            update to_dos set done_at = case when ${done} then now() end, done_by = case when ${done} then coalesce(who, ${doer}::uuid) end,
                repeat_of = case when ${done} then repeat_of end
            where id = ${id}::uuid`;
    },
    tick_all({ ids, done }) { sql`update to_dos set done_at = case when ${done} then now() end where id = any(${ids})`; },
    remove({ id }) {
        const [gone] = sql`delete from to_dos where id = ${id}::uuid returning name, repeat is not null and done_at is null as goes_on`;
        if (gone) return `“${gone.name}” ${gone.goes_on ? "and all future dates " : ""}deleted`;
    },
    // The hub found something that is nothing to do. The model that looks for tasks gets to read what it was.
    dismiss({ id }) {
        const [gone] = sql`delete from to_dos where id = ${id}::uuid returning name`;
        sql`update to_do_sources set is_wrong = true where id = ${id}::uuid`;
        if (gone) return `“${gone.name}” removed because it isn't a task`;
    },
    // Undoes one of the buttons. If it is still there, only when it is and whose turn it is go back to what they were.
    restore(was) {
        sql`insert into to_dos (id, list, name, notes, who, people, turns, turn_of, due, time, repeat, first_due, moved_from, away, by_hand, when_away, repeat_of, done_at, done_by, created_at)
            select id, list, name, coalesce(notes, ''), who, people, coalesce(turns, 'fair'), turn_of, due, time, repeat, first_due, moved_from, away, coalesce(by_hand, false), when_away, repeat_of, done_at, done_by, created_at
            from jsonb_populate_record(null::to_dos, ${was}::jsonb)
            on conflict (id) do update set who = excluded.who, people = excluded.people, turns = excluded.turns, turn_of = excluded.turn_of, due = excluded.due, time = excluded.time,
                first_due = excluded.first_due, moved_from = excluded.moved_from, away = excluded.away, by_hand = excluded.by_hand, when_away = excluded.when_away`;
        sql`update to_do_sources set is_wrong = false where id = ${was.id}::uuid and is_wrong`;
    },
};

const rules = { when: ["to_dos", "absences", "judgments"], every: "day", run: put_right };

// What is overdue or has nobody, and what is not packed the day before. Whoever has something to do today sees it among
// what is on.
function notices() {
    const open = sql`
        select i.*, i.who is null and (coalesce(i.people, '{}') = '{}' or i.away->>'did' = 'open') as is_open,
            s.kind as source_kind, s.source, s.title as source_title, s.name is not null as is_found
        from to_dos i left join to_do_sources s on s.id = i.id
        where i.done_at is null and i.due <= ${add_days(today, 1)}::date
          and (i.who is null and (coalesce(i.people, '{}') = '{}' or i.away->>'did' = 'open' or ${doer}::uuid = any(i.people)) or i.who = ${doer}::uuid)
        order by i.due, i.name limit 50`;
    const done = i => button("Done", act("tick", { id: i.id, done: true, due: i.due }), { undo: act("tick", { id: i.id, done: false }) });
    const since = i => days_until(i.due) === -1 ? "Was due yesterday" : `Was due ${day(i.due)}`;
    const early = open.filter(i => i.away?.did === "before" && i.due === today);
    const late = open.filter(i => days_until(i.due) < 0), soon = shared ? open.filter(i => i.is_open && days_until(i.due) >= 0) : [];
    // An email or a letter wants these, so nobody may have thought of them since.
    const found = shared ? [] : open.filter(i => source(i) && days_until(i.due) >= 0);
    const from = i => source(i) && i.source_title ? `. From ${source(i).an} ${i.source_title}` : "";
    const look = i => source(i) && open_thing(i.source_kind, i.source);
    const overdue = late.length > 2
        ? [{ id: `late-${late.map(i => i.id).join("-")}`, kind: "late", title: `${late.length} tasks are overdue`, text: late.map(i => i.name).join(", ") }]
        : late.map(i => ({
            id: `late-${i.id}-${i.due}`, kind: "late", title: i.name, text: since(i) + from(i), day: i.due, press: look(i),
            buttons: [done(i), i.repeat ? skip(i) : shared && i.is_open && take(i)],
        }));
    return [...leaving(), ...before_leaving(early), ...overdue, ...found.map(i => ({
        // Whoever puts it off the day before should hear of it on the last day.
        id: `found-${i.id}-${i.due}-${days_until(i.due)}`, kind: "due", weight: i.due === today ? "urgent" : "matters", day: i.due,
        title: i.name, text: `Due ${day(i.due).toLowerCase()}${from(i)}`, press: look(i), buttons: [done(i)],
    })), ...soon.map(i => ({
        id: `nobody-${i.id}-${i.due}`, kind: "nobody", title: i.name, text: `Due ${day(i.due).toLowerCase()}. Not assigned to anyone.`, day: i.due, buttons: [take(i)],
    }))];
}

// On the last day at home.
function before_leaving(all) {
    return Object.values(Object.groupBy(all, i => i.away.event)).map(([one, ...more]) => ({
        id: `before-${one.away.event}-${one.due}`, kind: "before", weight: "matters", day: one.due,
        title: more.length ? `${more.length + 1} tasks before you leave` : `${one.name} before you leave`,
        text: `${more.length ? `${[one, ...more].map(i => i.name).join(", ")}. ` : ""}${one.away.title} is ${in_a_sentence(day(one.away.starts))}.`,
        buttons: [!more.length && button("Done", act("tick", { id: one.id, done: true, due: one.due }), { undo: act("tick", { id: one.id, done: false }) })],
    }));
}

// From the day before they leave until the day they do, once for each trip.
function leaving() {
    const trips = lists().filter(l => is_trip(l) && left(l) && l.starts && [0, 1].includes(days_until(l.starts)));
    return trips.map(trip => {
        const open = things({ list: trip.id }).filter(i => !i.done), ids = open.map(i => i.id);
        const names = open.slice(0, 3).map(i => i.name).join(", "), more = open.length > 3 ? ` and ${open.length - 3} more` : "";
        const what = `${open.length} ${open.length === 1 ? "item" : "items"}${shared ? "" : " on your private list"}`;
        return {
            id: `leaving-${trip.id}-${trip.starts}`, kind: "leaving", day: trip.starts,
            weight: days_until(trip.starts) === 0 ? "urgent" : "matters",
            title: `${trip.name} is ${day(trip.starts).toLowerCase()}`,
            text: `${what} ${open.length === 1 ? "is" : "are"} not packed: ${names}${more}`,
            buttons: [button("All packed", act("tick_all", { ids, done: true }), { undo: act("tick_all", { ids, done: false }) })],
        };
    });
}

function glance() {
    const all = lists(), count = (which, says) => {
        const n = all.filter(l => l.kind === which).reduce((sum, l) => sum + left(l), 0);
        return n ? `${n} ${says}` : "";
    };
    // Only when it is time to pack. A list without a day counts for a month.
    const is_soon = l => l.starts ? !is_over(l) && days_until(l.starts) <= 14 : days_until(l.created_at) > -30;
    const [next] = all.filter(l => is_trip(l) && left(l) && is_soon(l)).sort(soonest);
    const [big, ...rest] = [
        count("tasks", KINDS.tasks.left), count("shopping", KINDS.shopping.left), next && `${left(next)} to pack for ${next.name}`,
    ].filter(Boolean);
    return big ? { big, small: rest.join(" · ") } : null;
}

function calendar(from, to) {
    const all = sql`
        select i.*, i.done_at is not null as done, p.name as person, l.kind from to_dos i
        join to_do_lists l on l.id = i.list left join entities p on p.id = case when i.done_at is null then i.who else coalesce(i.done_by, i.who) end
        where i.due <= ${to}::date and (i.due >= ${from}::date or i.repeat is not null and i.done_at is null) order by i.name limit 500`;
    const shown = (i, day, person) => ({
        title: i.name, day, person, people: takes_turns(i) || i.who ? [] : named(i), icon: kind(i).icon, checked: i.done,
        // A time is when somebody wants to hear of it.
        ...(i.time && { time: i.time, minutes: 30, remind: 0 }),
    });
    // The times after the next one are only to be seen. When something is due again after completion, nobody knows yet.
    const ahead = i => {
        // In a fixed order it is the turn of the others as if nobody had stepped in.
        const all = !takes_turns(i) ? [next_turn(i)] : i.turns === "fixed" ? [turns(i).at(-1), ...turns(i).slice(0, -1)] : in_turn(i);
        const days = repeat_days(i.repeat, i.first_due || i.due, add_days(scheduled(i), 1), to), goes_on = when_away(i, own) === "anywhere";
        return days.map((day, at) => ({ day, who: all[(at + 1) % all.length] })).filter(one => one.day >= from && (goes_on || able({ ...i, who: one.who }, one.day)))
            .map(({ day, who }) => shown(i, day, person(goes_on ? who : hand_over({ ...i, who }, day).who)?.name));
    };
    return all.flatMap(i => [
        i.due >= from && {
            ...shown(i, i.due, i.person), check: act("tick", { id: i.id, done: !i.done, due: i.due }), move: act("move", { id: i.id }),
        },
        ...(i.repeat && !i.done && !i.repeat.after_done ? ahead(i) : []),
    ]);
}
