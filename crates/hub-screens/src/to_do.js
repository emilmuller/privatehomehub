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
const whose = i => i.who ? [i.who] : i.people || [];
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
    if (!i.people) return i.who;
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
// ticked off can still be put back. Somebody's own page has everything that has a day after that. What came from
// somewhere is there even without one, because people may not know which list it is on, and the hub may have found it.
const things = ({ list = null, until = null, after = null }, place = own) => place.sql`
    select i.*, p.name as person, i.done_at is not null as done,
        (select max((d.done_at at time zone ${zone})::date) from to_dos d where d.repeat_of = i.id) as last,
        s.kind as source_kind, s.source, s.title as source_title, coalesce(s.name is not null, false) as is_found
    from to_dos i join to_do_lists l on l.id = i.list left join to_do_sources s on s.id = i.id
    left join entities p on p.id = case when i.done_at is null then i.who else coalesce(i.done_by, i.who) end
    where (i.list = ${list}::uuid and (l.kind = 'packing' or i.done_at is null or i.done_at > now() - interval '7 days'))
       or (i.done_at is null or i.done_at > now() - interval '1 hour') and (i.due <= ${until}::date
           or ${after}::date is not null and l.kind <> 'packing' and (i.due > ${after}::date and ${is_everything}
               or (i.due is null or i.due > ${after}::date) and (s.id is not null or i.id = any(${from_somewhere}::uuid[]))))
    order by case when l.kind = 'packing' then p.name end nulls first, i.due nulls last,
        case when ${after}::date is null then i.created_at end, i.created_at desc, i.id limit 1000`.map(i => ({ ...i, place }));
// The others on a list do not see where somebody got a task from, so that is only in their own database.
function with_sources(all) {
    const away = all.filter(i => i.place !== own && !i.source_kind).map(i => i.id);
    const known = away.length ? own.sql`
        select id, kind as source_kind, source, title as source_title, name is not null as is_found from to_do_sources where id = any(${away}::uuid[])` : [];
    return known.length ? all.map(i => ({ ...i, ...known.find(one => one.id === i.id) })) : all;
}
const by_day = (a, b) => (a.due || "9999").localeCompare(b.due || "9999");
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
    const id = list_in(state), open = all.find(l => l.id === id);
    if (open && state.past) return history(open, state);
    // With a single list there is nothing to choose.
    const is_enough = all.length === 1 && is_plain(all[0]) && !planned.length;
    if (is_enough && state.past) return history(all[0], state);
    if (is_enough) return [content(all[0], all, state, true), new_lists(all)];
    return open ? content(open, all, state) : overview(all, planned, state);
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
    const every = my_things(place => things({ after: add_days(today, 7) }, place)), after = state.every_later ? every : every.slice(0, LATER);
    const later_lists = every.some(i => i.list !== every[0].list);
    return [
        plain.length > 0 && form(add_anywhere(plain), act_on(plain[0], "add", plain.length > 1 ? {} : { list: plain[0].id }), { button: "Add" }),
        busy.length > 1 && by_person(busy, today_of()),
        now.length > 0 && list(now.map(i => row_for(i, all, { with_list: several, is_overview: true })), { title: "Today" }),
        next.length > 0 && list(next.map(i => row_for(i, all, { with_list: several, is_overview: true })), { title: "Next 7 days" }),
        after.length > 0 && list(after.map(i => row_for(i, all, { with_list: later_lists, is_overview: true })), { title: "Later" }),
        every.length > after.length && button(`Show all ${every.length}`, set({ every_later: true })),
        who_added([...due, ...after]),
        plain.length > 0 && list(plain.map(line), { title: "Lists" }),
        coming.length > 0 && list(coming.map(line), { title: "Packing" }),
        planned.length > 0 && list(planned.sort(soonest).slice(0, 4).map(e => ({
            title: e.name, text: about(e), icon: "calendar", end: "Create packing list", press: act_on(e, "begin", { event: e.id }),
        })), { title: "Upcoming trips" }),
        !all.length && empty("No lists", {
            icon: "chores", text: is_everything ? "Create one for yourself, everyone at home or a group." : WHO[audience].can,
        }),
        new_lists(all),
        over.length > 0 && list(over.map(line), { title: "Past trips" }),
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
// The lists to add something to, beginning with where it goes if nobody chooses. What was on a shopping list before belongs
// there again. The first task for everyone at home, or for somebody alone, makes a list for it.
const FIRST = "first", MY_FIRST = "my first";
function choose_list(some) {
    const choices = some.map(l => ({
        value: l.id, label: is_everything ? `${l.name} (${l.place.name})` : l.name, at: l.place.at,
        ...(l.kind === "shopping" && { words: [...TO_BUY, ...bought(l)] }),
    }));
    const has = place => some.some(l => l.place === place && l.kind === "tasks"), first = (value, place) => ({ value, label: `Tasks (${place.name})`, at: place.at });
    if (is_everything && !has(own)) choices.unshift(first(MY_FIRST, own));
    if (is_everything && family_at && !has(family_at)) choices.push(first(FIRST, family_at));
    return choices.length > 1 && field("list", "", { kind: "choice", value: choices[0].value, options: choices });
}
const bought = l => l.place.sql`select distinct lower(name) as name from to_dos where list = ${l.id}::uuid order by 1 limit 500`.map(i => i.name);
// What most families buy again and again, in English and Norwegian.
const TO_BUY = `buy |get |kjøp |kjøpe |handle |milk|bread|eggs|butter|cheese|yoghurt|yogurt|cream|sour cream|juice|orange juice|coffee|tea|sugar|flour|salt|pepper
rice|pasta|spaghetti|noodles|oats|cereal|muesli|jam|honey|oil|olive oil|vinegar|ketchup|mustard|mayonnaise|chicken|minced meat|beef|pork|bacon|ham|sausages|fish|salmon|tuna|shrimps
apples|bananas|oranges|lemons|limes|grapes|strawberries|blueberries|raspberries|pears|avocado|avocados|tomatoes|cucumber|lettuce|salad|onions|onion|garlic|potatoes|carrots|broccoli|peppers|mushrooms|spinach|corn|beans|peas|lentils
chocolate|ice cream|crisps|chips|cookies|biscuits|nuts|soda|water|beer|wine|pizza|tacos|toilet paper|paper towels|kitchen roll|tissues|napkins|soap|shampoo|toothpaste|toothbrushes|detergent|dishwasher tablets|washing powder|bin bags|nappies|diapers|wipes|batteries|light bulbs|cat food|dog food|candles
melk|brød|egg|smør|ost|brunost|yoghurt|fløte|rømme|juice|appelsinjuice|kaffe|te|sukker|mel|salt|pepper|ris|nudler|havregryn|syltetøy|honning|olje|olivenolje|eddik|sennep|majones|kylling|kjøttdeig|skinke|pølser|fisk|laks|tunfisk|reker
epler|bananer|appelsiner|sitroner|druer|jordbær|blåbær|bringebær|pærer|tomater|agurk|salat|løk|hvitløk|poteter|gulrøtter|brokkoli|paprika|sopp|spinat|mais|bønner|erter|linser|sjokolade|is|potetgull|kjeks|nøtter|brus|vann|øl|vin
dopapir|toalettpapir|tørkerull|servietter|såpe|sjampo|tannkrem|tannbørster|vaskemiddel|oppvasktabletter|søppelposer|bleier|våtservietter|batterier|lyspærer|kattemat|hundemat|stearinlys`.split(/[|\n]/);
// Everything that has to be done can be added here, wherever it goes then.
const add_anywhere = some => [field("name", "", { placeholder: KINDS.tasks.add, reads: true }), choose_list(some), ...DOERS, ...DAYS];
// When something is due, in the line where it is added.
const DAYS = [
    field("due", "", { kind: "date", optional: true, placeholder: "Due date" }),
    field("repeat", "", { kind: "repeat", optional: true, after_done: true }),
];

function row_for(i, all, { with_list = false, with_last = false, is_overview = false } = {}) {
    const on = all.find(l => l.id === i.list), others = all.filter(l => is_plain(l) && l.place === i.place);
    const family = people(i.place), doer = doer_at(i.place);
    const mine = [i.who, ...(i.who ? [] : for_whom(i))].includes(doer), several = !i.done && for_whom(i).length > 1;
    // Everything among your own tasks is yours, so your portrait in front of each would say nothing. It says who else.
    const is_yours = is_overview && is_everything, others_too = is_yours && !i.repeat && for_whom(i).filter(id => id !== doer);
    return {
        title: i.name, person: is_yours ? undefined : i.person, people: several && !i.person && !is_yours ? named(i) : [],
        text: [
            with_list && on.name, with_list && is_everything && i.place.name, i.repeat && repeat_text(i.repeat, i.first_due || i.due || today),
            several && i.repeat && how_shared(i),
            several && others_too?.length > 0 && `With ${first_names({ ...i, people: others_too })}`,
            is_yours && i.place !== own && !i.done && !whose(i).length && "Not assigned to anyone",
            with_last && i.last && `Last done ${in_a_sentence(day(i.last))}`,
            i.notes.split("\n")[0],
        ].filter(Boolean).join(" · "),
        checked: i.done, check: act_on(i, "tick", { id: i.id, done: !i.done, due: i.due }),
        tags: [
            source(i) && { text: i.source_title || source(i).from, icon: source(i).icon, press: open_thing(i.source_kind, i.source) },
            is_due(i),
        ],
        press: dialog([
            field("name", "Name", { value: i.name }),
            is_trip(on) && family.length > 1 && field("who", "For", {
                kind: "choice", options: [{ value: "", label: "Everyone" }, ...options(family)], value: i.who || "", optional: true,
            }),
            is_plain(on) && family.length > 1 && field("people", "Assigned to", { kind: "people", options: options(family), value: in_turn(i), optional: true }),
            is_plain(on) && family.length > 1 && field("turns", "Turns", { kind: "turns", value: i.turns }),
            is_plain(on) && field("due", "Due date", { kind: "date", value: i.due, optional: true }),
            is_plain(on) && field("repeat", "Repeat", { kind: "repeat", value: i.repeat, optional: true, after_done: true }),
            is_plain(on) && others.length > 1 && field("list", "List", { kind: "choice", options: options(others), value: i.list }),
            field("notes", "Notes", { kind: "long", value: i.notes, optional: true }),
        ], act_on(i, "change", { id: i.id }), { title: kind(on).edit, button: "Save" }),
        buttons: [
            doer && is_plain(on) && !i.done && !mine && take(i),
            i.repeat && !i.done && skip(i),
            i.is_found && !i.done && button("Not a task", act_on(i, "dismiss", { id: i.id }), { icon: "not-allowed", undo: back(i) }),
            button("Delete", act_on(i, "remove", { id: i.id }), { icon: "delete", undo: back(i) }),
        ],
    };
}
const is_due = i => i.due && !i.done && { text: day(i.due), color: i.due < today ? "red" : i.due === today ? "orange" : "gray" };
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
    const like = earlier(all.filter(other => other.place === l.place), l.id), details = [when(l), l.location].filter(Boolean).join(", ");
    // Somebody can only do what they can see, so a new task can go to another list from here.
    const elsewhere = l.kind === "tasks" && l.place === own && is_everything
        && choose_list([l, ...all.filter(other => other.place === family_at && other.kind === "tasks")]);
    return [
        row(
            !is_only && button("All lists", set({ list: null }), { icon: "back" }),
            is_trip(l) && button("Suggest items", ask(
                `Suggest what to pack for “${l.name}”${details && ` (${details})`} and put it on ${whom.packing}. `
                + "Consider the destination, the weather there, who is coming and what we took on past trips."), { icon: "assistant" }),
            l.kind === "tasks" && button("Suggest tasks", ask(
                `Suggest tasks that come up regularly for ${whom.tasks} “${l.name}”, such as cleaning and maintenance. `
                + "Consider our home and what is on our lists already, and say how often each should repeat. Add the ones I choose."), { icon: "assistant" }),
            l.kind === "tasks" && l.done > 0 && button("History", set({ past: true }), { icon: "history" }),
            button("Edit", dialog([
                field("name", is_trip(l) ? "Destination" : "Name", { value: l.name }),
                // The calendar says when it is, for a trip that is there.
                is_trip(l) && !l.event && field("starts", "From", { kind: "date", value: l.starts, optional: true }),
                is_trip(l) && !l.event && field("ends", "Until", { kind: "date", value: l.ends, optional: true }),
            ], act_on(l, "rename", { id: l.id }), { title: "Edit list", button: "Save" }), { icon: "edit" }),
            button("Share", share(l.id, l.name), { icon: "share" }),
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
        ], act_on(l, "add", elsewhere ? {} : { list: l.id }), { button: "Add" }),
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
                ], act_on(l, "copy", { list: l.id }), { title: "Copy from another list", button: "Copy" }), { icon: "copy" }) : null,
            }),
        upcoming.length > 0 && list(upcoming.map(i => row_for(i, all, { with_last: true })), { title: "Upcoming" }),
        done.length > 0 && list(done.map(i => row_for(i, all, { with_last: true })), { title: ticked }),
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
    order by i.due nulls last, i.created_at, i.id limit 200`.map(i => ({ ...i, place }));

// Such as "Buy milk, eggs and bread", which is only cut at "and" if that is not a single thing, such as mac and cheese.
function split_up(text, kind) {
    const to_buy = kind === "shopping" ? text.replace(/^\s*(buy|get|kjøpe?|handle)\s+/i, "") : text, is_known = thing => TO_BUY.includes(thing.toLowerCase());
    return to_buy.split(/[;\n]|,\s+/).map(thing => thing.trim().replace(/^(and|og)\s+/i, "")).filter(Boolean).flatMap(thing => {
        const parts = thing.split(/\s+(?:and|og|&)\s+/i);
        return parts.every(is_known) ? parts : [thing];
    });
}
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
        done_at = null, done_by = null where id = ${i.id}::uuid`;
}
// Leaves a row that says it was done, and goes on with the next time. False if this was the last one, or the only one.
function complete(i, by, day = today, at = now) {
    const next = i.repeat && i.due && following(i, day);
    if (!next) return false;
    sql`insert into to_dos (list, name, notes, who, people, turns, turn_of, due, moved_from, repeat_of, done_at, done_by) values
        (${i.list}::uuid, ${i.name}, ${i.notes}, ${i.who}::uuid, ${i.people}::uuid[], ${i.turns}, ${i.turn_of}::uuid, ${i.due}::date, ${i.moved_from}::date,
         ${i.id}::uuid, ${at}::timestamptz, ${by}::uuid)`;
    go_on(i, next, next_turn(i));
    return true;
}

// What was missed moves on to its newest day, without anybody opening the page. The assistant writes to the table itself:
// it may have marked something as done, or left out the first day or whose turn it is. Gives back what it did, in words.
function catch_up() {
    const all = sql`
        select *, (done_at at time zone ${zone})::date as done_on from to_dos
        where repeat is not null and (done_at is not null or due is null or due < ${today}::date or who is null and people <> '{}' and turns <> 'together')`;
    const late = [], others = [];
    for (const i of all) {
        if (i.done_at) {
            if (complete(i, i.done_by || i.who, i.done_on, i.done_at)) others.push(i.name);
            continue;
        }
        const due = i.due ? missed(i) : next_day(i.repeat, today), is_open = !i.who && (!i.people || takes_turns(i));
        // In a fixed order the turn of a week that was missed is over.
        const passed = i.turns === "fixed" && takes_turns(i) && i.due && due > i.due ? repeat_days(i.repeat, i.first_due || i.due, add_days(i.due, 1), due).length : 0;
        // Whoever stepped in did so for that day only.
        const who = is_open ? for_whom(i)[0] || null : passed ? next_turn(i, passed) : due !== i.due && i.turn_of || i.who;
        if (due && due !== i.due) {
            go_on(i, due, who);
            (i.due ? late : others).push(i.name);
        } else if (who !== i.who) {
            sql`update to_dos set who = ${who}::uuid where id = ${i.id}::uuid`;
            others.push(i.name);
        }
    }
    if (late.length) return `Rescheduled ${late.length === 1 ? "a missed task" : `${late.length} missed tasks`}: ${late.join(", ")}`;
    if (others.length) return `Updated the due date or assignee of ${others.join(", ")}`;
}

function make({ name, kind = "tasks", event, starts, ends }) {
    if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
    const [{ id }] = sql`
        with made as (insert into entities (kind, name) values ('list', ${name}) returning id)
        insert into to_do_lists (id, kind, event, starts, ends)
        select id, ${kind}, ${event || null}::uuid, ${starts || null}::date, ${ends || null}::date from made returning id`;
    return id;
}

const actions = {
    create({ name, kind, starts, ends, like }, state) {
        state.list = make({ name, kind, starts, ends: ends || starts });
        if (like) actions.copy({ list: state.list, like });
    },
    copy({ list, like }) {
        sql`insert into to_dos (list, name, who) select ${list}::uuid, name, who from to_dos where list = ${like}::uuid order by created_at, id`;
    },
    begin({ event }, state) {
        const [known] = sql`select id from to_do_lists where event = ${event}::uuid`;
        const [trip] = calendars(own).flatMap(run => run`
            select t.name, e.starts::date as starts, e.ends::date as ends from events e join entities t using (id) where e.id = ${event}::uuid`);
        if (!known && !trip) throw new Error("This trip is no longer in the calendar");
        state.list = known ? known.id : make({ ...trip, event, kind: "packing" });
    },
    rename({ id, name, starts, ends }) {
        sql`update entities set name = ${name} where id = ${id}::uuid`;
        if (starts === undefined) return;
        if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
        sql`update to_do_lists set event = null, starts = ${starts}::date, ends = ${ends || starts}::date where id = ${id}::uuid`;
    },
    drop({ id }, state) {
        sql`delete from entities where id = ${id}::uuid`;
        state.list = state.past = null;
    },
    // Without a list it goes on the first one, so that something else can add what somebody has to do.
    add({ list = null, name, who, people: chosen, turns, due, repeat }) {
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
        due = first_day(repeat, due);
        const to = chosen ? assign({ people: [] }, chosen.filter(id => person(id)), repeat, turns) : { who: who || null, people: null, turns: "fair" };
        for (const thing of missing) {
            // What was bought last week is needed again.
            const again = known.filter(i => i.name === thing.toLowerCase()).map(i => i.id);
            if (again.length) sql`delete from to_dos where id = any(${again})`;
            sql`insert into to_dos (list, name, who, people, turns, due, repeat) values
                (${id}::uuid, ${thing}, ${to.who}::uuid, ${to.people}::uuid[], ${to.turns}, ${due}::date, ${repeat || null}::jsonb)`;
        }
        if (repeat) catch_up();
    },
    change({ id, name, who, people, turns, due, repeat, list, notes }) {
        const [was] = sql`
            select *, due is not distinct from ${due || null}::date and repeat is not distinct from ${repeat || null}::jsonb as is_same
            from to_dos where id = ${id}::uuid`;
        if (!was) return;
        const to = people === undefined ? { who: who || null, people: null, turns: was.turns } : assign(was, people || [], repeat, turns || undefined);
        sql`update to_dos set name = ${name}, who = ${to.who}::uuid, people = ${to.people}::uuid[], turns = ${to.turns}, turn_of = ${to.turn_of || null}::uuid, list = coalesce(${list || null}::uuid, list),
                notes = coalesce(${notes}, notes)
            where id = ${id}::uuid`;
        if (!was.is_same) sql`
            update to_dos set due = ${first_day(repeat, due)}::date, repeat = ${repeat || null}::jsonb, first_due = null, moved_from = null
            where id = ${id}::uuid`;
        if (repeat) catch_up();
    },
    // Only this time. What comes after it stays on its days.
    move({ id, day }) {
        sql`update to_dos set due = ${day}::date, first_due = case when repeat is not null then coalesce(first_due, due) end,
            moved_from = case when repeat is not null then coalesce(moved_from, due) end where id = ${id}::uuid`;
    },
    // Somebody adds it in the calendar.
    plan({ title, day, repeat }) {
        if (!title) throw new Error("Add a title");
        actions.add({ name: title, due: day, repeat });
    },
    // Of what repeats only this time, and then it is for the same people as before.
    take({ id, who }) {
        sql`update to_dos set people = case when repeat is not null then coalesce(people, array_remove(array[who], null)) end,
            turn_of = case when repeat is not null then coalesce(turn_of, who) end, who = ${who || null}::uuid where id = ${id}::uuid`;
        const i = who === doer && find(id);
        if (i) return `“${i.name}” assigned to you`;
    },
    skip({ id, due }) {
        const i = find(id);
        if (i && due && i.due !== due) return;
        const next = i && i.repeat && after_skipping(i);
        if (next === null) throw new Error("This was the last time");
        if (!next) return;
        go_on(i, next, i.turns === "fixed" ? next_turn(i) : i.turn_of || i.who);
        return `“${i.name}” skipped until ${in_a_sentence(day(next))}`;
    },
    tick({ id, done, due }) {
        const i = find(id);
        // Two people can check off the same one at the same time, and that is not the next one as well.
        const is_done = i && done && due && i.due !== due && sql`select from to_dos where repeat_of = ${id}::uuid and due = ${due}::date`.length;
        if (!i || is_done) return;
        if (done && complete(i, i.who || doer)) return;
        // Taking the tick away also takes back that it has moved on. In a notice only the one that goes on is known.
        const [last] = done || (i.done_at && !i.repeat_of) ? [] : sql`
            select d.*, not exists (select from to_dos o where o.repeat_of = t.id and o.done_at > d.done_at) and t.done_at is null as is_newest
            from to_dos d join to_dos t on t.id = d.repeat_of
            where t.repeat is not null and (d.id = ${id}::uuid or t.id = ${id}::uuid) order by d.done_at desc limit 1`;
        if (last) {
            if (last.is_newest) sql`
                update to_dos set due = ${last.due}::date, moved_from = ${last.moved_from}::date, who = ${last.who}::uuid,
                    people = ${last.people}::uuid[], turns = ${last.turns}, turn_of = ${last.turn_of}::uuid, done_at = null where id = ${last.repeat_of}::uuid`;
            sql`delete from to_dos where id = ${last.id}::uuid`;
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
        sql`insert into to_dos (id, list, name, notes, who, people, turns, turn_of, due, repeat, first_due, moved_from, repeat_of, done_at, done_by, created_at)
            select id, list, name, coalesce(notes, ''), who, people, coalesce(turns, 'fair'), turn_of, due, repeat, first_due, moved_from, repeat_of, done_at, done_by, created_at
            from jsonb_populate_record(null::to_dos, ${was}::jsonb)
            on conflict (id) do update set who = excluded.who, people = excluded.people, turns = excluded.turns, turn_of = excluded.turn_of, due = excluded.due,
                first_due = excluded.first_due, moved_from = excluded.moved_from`;
        sql`update to_do_sources set is_wrong = false where id = ${was.id}::uuid and is_wrong`;
    },
};

const rules = { when: ["to_dos"], every: "day", run: catch_up };

// What is overdue or has nobody, and what is not packed the day before. Whoever has something to do today sees it among
// what is on.
function notices() {
    const open = sql`
        select i.*, i.who is null and coalesce(i.people, '{}') = '{}' as is_open,
            s.kind as source_kind, s.source, s.title as source_title, s.name is not null as is_found
        from to_dos i left join to_do_sources s on s.id = i.id
        where i.done_at is null and i.due <= ${add_days(today, 1)}::date
          and (i.who is null and (coalesce(i.people, '{}') = '{}' or ${doer}::uuid = any(i.people)) or i.who = ${doer}::uuid)
        order by i.due, i.name limit 50`;
    const done = i => button("Done", act("tick", { id: i.id, done: true, due: i.due }), { undo: act("tick", { id: i.id, done: false }) });
    const since = i => days_until(i.due) === -1 ? "Was due yesterday" : `Was due ${day(i.due)}`;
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
    return [...leaving(), ...overdue, ...found.map(i => ({
        // Whoever puts it off the day before should hear of it on the last day.
        id: `found-${i.id}-${i.due}-${days_until(i.due)}`, kind: "due", weight: i.due === today ? "urgent" : "matters", day: i.due,
        title: i.name, text: `Due ${day(i.due).toLowerCase()}${from(i)}`, press: look(i), buttons: [done(i)],
    })), ...soon.map(i => ({
        id: `nobody-${i.id}-${i.due}`, kind: "nobody", title: i.name, text: `Due ${day(i.due).toLowerCase()}. Not assigned to anyone.`, day: i.due, buttons: [take(i)],
    }))];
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
    });
    // The times after the next one are only to be seen. When something is due again after completion, nobody knows yet.
    const ahead = i => {
        // In a fixed order it is the turn of the others as if nobody had stepped in.
        const all = !takes_turns(i) ? [next_turn(i)] : i.turns === "fixed" ? [turns(i).at(-1), ...turns(i).slice(0, -1)] : in_turn(i);
        const days = repeat_days(i.repeat, i.first_due || i.due, add_days(scheduled(i), 1), to);
        return days.map((day, at) => shown(i, day, person(all[(at + 1) % all.length])?.name)).filter(one => one.day >= from);
    };
    return all.flatMap(i => [
        i.due >= from && {
            ...shown(i, i.due, i.person), check: act("tick", { id: i.id, done: !i.done, due: i.due }), move: act("move", { id: i.id }),
        },
        ...(i.repeat && !i.done && !i.repeat.after_done ? ahead(i) : []),
    ]);
}
