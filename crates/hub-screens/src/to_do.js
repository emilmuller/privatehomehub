// What to do, buy and pack, in lists. Everybody has the shared ones and some of their own, and both run this.
const WHO = {
    home: { can: "Everyone at home can add things and check them off.", packing: "our packing list" },
    group: { can: "Everyone in the group can add things and check them off.", packing: "the packing list of our group" },
    private: { can: "Only you can see these lists.", packing: "my private packing list" },
}[audience];
const calendars = shared ? [sql] : [sql, family_sql];
const KINDS = {
    tasks: { icon: "chores", left: "to do", add: "Add a task", edit: "Edit task", none: "No tasks", all: "All done", done: "Done" },
    shopping: { icon: "cart", left: "to buy", add: "Add items, separated by commas", edit: "Edit item", none: "No items", all: "Nothing left to buy", done: "Bought" },
    packing: { icon: "suitcase", left: "to pack", add: "Add items, separated by commas", edit: "Edit item", none: "No items", all: "All packed", done: "Packed" },
};
const kind = l => KINDS[l.kind] || KINDS.tasks;
const is_trip = l => l.kind === "packing";
const is_plain = l => !is_trip(l);
// The keys are what the database makes of them.
const REPEATS = { "1 day": "Every day", "7 days": "Every week", "14 days": "Every 2 weeks", "1 mon": "Every month", "1 year": "Every year" };
const repeats = every => every ? REPEATS[every] || `Every ${every}` : "";

function lists() {
    const all = sql`
        select l.id, t.name, l.kind, l.event, l.starts, l.ends, t.created_at, count(i.id)::int as things,
               count(i.done_at)::int as done, count(*) filter (where i.done_at is null and i.due < ${today}::date)::int as late
        from to_do_lists l join entities t using (id) left join to_dos i on i.list = l.id
        group by l.id, t.name, t.created_at order by t.created_at, l.id limit 500`;
    // A trip can move in the calendar, and its list goes with it.
    const events = all.map(l => l.event).filter(Boolean);
    const found = events.length ? calendars.flatMap(run => run`
        select id, starts::date as starts, ends::date as ends, location from events where id = any(${events})`) : [];
    return all.map(l => {
        const event = found.find(e => e.id === l.event);
        return event ? { ...l, ...event, event: event.id, id: l.id } : { ...l, event: null };
    });
}
const is_over = trip => Boolean(trip.starts) && days_until(trip.ends || trip.starts) < 0;
const left = l => l.things - l.done;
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
const people = () => shared ? sql`select e.id, e.name from people join entities e using (id) order by e.name` : [];
const options = all => all.map(one => ({ value: one.id, label: one.name }));

// What is on one list, or what has a day until then on all of them. There, what was just ticked off can still be put back.
const things = ({ list = null, until = null }) => sql`
    select i.id, i.list, i.name, i.who, i.due, i.every::text as every, p.name as person, i.done_at is not null as done,
        i.first_due, i.repeat_of, i.done_at, i.created_at
    from to_dos i join to_do_lists l on l.id = i.list left join entities p on p.id = i.who
    where (i.list = ${list}::uuid and (l.kind = 'packing' or i.done_at is null or i.done_at > now() - interval '7 days'))
       or (i.due <= ${until}::date and (i.done_at is null or i.done_at > now() - interval '1 hour'))
    order by case when l.kind = 'packing' then p.name end nulls first, i.due nulls last, i.created_at, i.id limit 1000`;

function view(state) {
    const all = lists(), planned = in_the_calendar(all.map(l => l.event));
    const open = all.find(l => l.id === state.list);
    // With a single list there is nothing to choose.
    const is_enough = all.length === 1 && is_plain(all[0]) && !planned.length;
    if (is_enough) return [content(all[0], all, state, true), new_lists(all)];
    return open ? content(open, all, state) : overview(all, planned);
}

function overview(all, planned) {
    const line = l => ({
        title: l.name, text: is_trip(l) ? about(l) : "", icon: kind(l).icon, press: set({ list: l.id, who: "" }),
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
    const due = things({ until: add_days(today, 7) }), several = due.some(i => i.list !== due[0].list);
    return [
        plain.length > 0 && form([
            field("name", "", { placeholder: "Add to a list" }),
            field("list", "", { kind: "choice", options: options(plain), value: plain[0].id }),
        ], "add", { button: "Add" }),
        due.length > 0 && list(due.map(i => row_for(i, all, several)), { title: "Due soon" }),
        plain.length > 0 && list(plain.map(line), { title: "Lists" }),
        coming.length > 0 && list(coming.map(line), { title: "Packing" }),
        planned.length > 0 && list(planned.sort(soonest).slice(0, 4).map(e => ({
            title: e.name, text: about(e), icon: "calendar", end: "Create packing list", press: act("begin", { event: e.id }),
        })), { title: "Upcoming trips" }),
        !all.length && empty("No lists", {
            icon: "chores", text: WHO.can,
        }),
        new_lists(all),
        over.length > 0 && list(over.map(line), { title: "Past trips" }),
    ];
}

function new_lists(all) {
    const like = earlier(all);
    return row(
        button("New list", dialog([
            field("name", "Name"),
            field("kind", "Type", { kind: "choice", options: [{ value: "tasks", label: "Tasks" }, { value: "shopping", label: "Shopping" }], value: "tasks" }),
        ], act("create"), { title: "New list", button: "Create" }), { icon: "add" }),
        button("New packing list", dialog([
            field("name", "Destination", { placeholder: "Lisbon, Grandma's…" }),
            field("starts", "From", { kind: "date", optional: true }),
            field("ends", "Until", { kind: "date", optional: true }),
            like.length > 0 && field("like", "Copy items from", {
                kind: "choice", options: [{ value: "", label: "None" }, ...like], optional: true,
            }),
        ], act("create", { kind: "packing" }), { title: "New packing list", button: "Create" }), { icon: "suitcase" }),
    );
}
const drop = l => act("drop", { id: l.id }, { confirm: `Delete “${l.name}”${l.things ? " and everything on it" : ""}?` });

// Whatever lasts at least a night and is not too far away.
// What is in the calendar of another home is their trip.
function in_the_calendar(known) {
    return calendars.flatMap(run => run`
        select e.id, t.name, e.starts::date as starts, e.ends::date as ends, e.location
        from events e join entities t using (id) join calendars c on c.id = e.calendar_id
        where c.content->>'type' <> 'shared' and e.repeat is null and e.series_id is null and e.status <> 'cancelled'
          and e.ends - e.starts >= interval '18 hours' and e.ends::date > e.starts::date
          and e.ends::date >= ${today}::date and e.starts::date <= ${add_days(today, 120)}::date
        order by e.starts limit 30`).filter(e => !known.includes(e.id));
}

function row_for(i, all, with_list) {
    const on = all.find(l => l.id === i.list), family = people(), others = all.filter(is_plain);
    const more = every => ({ kind: "choice", optional: true, value: every || "", options: [
        { value: "", label: "Does not repeat" },
        ...Object.entries({ ...REPEATS, ...(every && { [every]: repeats(every) }) }).map(([value, label]) => ({ value, label })),
    ] });
    return {
        title: i.name, text: [with_list && on.name, repeats(i.every)].filter(Boolean).join(" · "), person: i.person,
        checked: i.done, check: act("tick", { id: i.id, done: !i.done }),
        tags: i.due && !i.done ? [{ text: day(i.due), color: days_until(i.due) <= 0 ? "orange" : "gray" }] : [],
        press: dialog([
            field("name", "Name", { value: i.name }),
            family.length > 1 && field("who", is_trip(on) ? "For" : "Assigned to", {
                kind: "choice", options: [{ value: "", label: is_trip(on) ? "Everyone" : "No one" }, ...options(family)], value: i.who || "", optional: true,
            }),
            is_plain(on) && field("due", "Due", { kind: "date", value: i.due, optional: true }),
            is_plain(on) && field("every", "Repeat", more(i.every)),
            is_plain(on) && others.length > 1 && field("list", "List", { kind: "choice", options: options(others), value: i.list }),
        ], act("change", { id: i.id }), { title: kind(on).edit, button: "Save" }),
        buttons: [button("Delete", act("remove", { id: i.id }), { icon: "delete", undo: act("restore", {
            id: i.id, list: i.list, name: i.name, who: i.who, due: i.due, every: i.every, first_due: i.first_due,
            repeat_of: i.repeat_of, done_at: i.done_at, created_at: i.created_at,
        }) })],
    };
}

function content(l, all, state, is_only = false) {
    const { add, none, all: finished, done: ticked, icon } = kind(l), every = things({ list: l.id });
    const family = people();
    const whose = is_trip(l) && family.length > 1 && [{ value: "", label: "Everyone" }, ...options(family)];
    const packers = whose ? family.filter(p => every.some(i => i.who === p.id)) : [];
    const who = packers.some(p => p.id === state.who) ? state.who : "";
    const seen = every.filter(i => !who || i.who === who), open = seen.filter(i => !i.done), done = seen.filter(i => i.done);
    const like = earlier(all, l.id), details = [when(l), l.location].filter(Boolean).join(", ");
    return [
        row(
            !is_only && button("All lists", set({ list: null }), { icon: "back" }),
            is_trip(l) && button("Suggest items", ask(
                `Suggest what to pack for “${l.name}”${details && ` (${details})`} and put it on ${WHO.packing}. `
                + "Consider the destination, the weather there, who is coming and what we took on past trips."), { icon: "assistant" }),
            button("Edit", dialog([
                field("name", is_trip(l) ? "Destination" : "Name", { value: l.name }),
                // The calendar says when it is, for a trip that is there.
                is_trip(l) && !l.event && field("starts", "From", { kind: "date", value: l.starts, optional: true }),
                is_trip(l) && !l.event && field("ends", "Until", { kind: "date", value: l.ends, optional: true }),
            ], act("rename", { id: l.id }), { title: "Edit list", button: "Save" }), { icon: "edit" }),
            button("Share", share(l.id, l.name), { icon: "share" }),
        ),
        is_trip(l) ? progress(l.things ? l.done / l.things : 0, {
            label: [l.name, when(l)].filter(Boolean).join(", "), end: l.things ? `${l.done} of ${l.things} packed` : "", color: "green",
        }) : heading(l.name),
        form([
            field("name", "", { placeholder: add }),
            l.kind === "tasks" && field("due", "", { kind: "date", optional: true }),
            whose && field("who", "", { kind: "choice", options: whose, value: who }),
        ], act("add", { list: l.id }), { button: "Add" }),
        packers.length > 0 && tabs("who", [{ value: "", label: "All" }, ...packers.map(p => ({ value: p.id, label: p.name.split(" ")[0] }))]),
        open.length ? list(open.map(i => row_for(i, all)))
            : seen.length ? empty(finished, { icon })
            : empty(none, {
                icon, text: is_trip(l) ? "Add items above, or let the assistant suggest some." : "",
                button: is_trip(l) && like.length ? button("Copy from another list", dialog([
                    field("like", "List", { kind: "choice", options: like, value: like[0].value }),
                ], act("copy", { list: l.id }), { title: "Copy from another list", button: "Copy" }), { icon: "copy" }) : null,
            }),
        done.length > 0 && list(done.map(i => row_for(i, all)), { title: ticked }),
    ];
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
        const [trip] = calendars.flatMap(run => run`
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
        state.list = null;
    },
    // Without a list it goes on the first one, so that something else can add what somebody has to do.
    add({ list = null, name, who, due }) {
        const [on] = sql`
            select l.id, l.kind from to_do_lists l join entities t using (id)
            where l.id = ${list}::uuid or (${list}::uuid is null and l.kind = 'tasks') order by t.created_at, l.id limit 1`;
        const { id, kind } = on || { id: make({ name: "Tasks" }), kind: "tasks" };
        const split = kind === "tasks" ? [name] : name.split(/[;\n]|,\s+/).map(thing => thing.trim()).filter(Boolean)
            .map(thing => thing[0].toUpperCase() + thing.slice(1));
        const known = kind === "tasks" ? [] : sql`
            select id, lower(name) as name, done_at is not null as done from to_dos where list = ${id}::uuid and who is not distinct from ${who || null}::uuid`;
        const missing = split.filter((thing, at) => !known.some(i => i.name === thing.toLowerCase() && (!i.done || kind === "packing")) && split.indexOf(thing) === at);
        if (!missing.length) throw new Error("This is already on the list");
        for (const thing of missing) {
            // What was bought last week is needed again.
            const again = known.filter(i => i.name === thing.toLowerCase()).map(i => i.id);
            if (again.length) sql`delete from to_dos where id = any(${again})`;
            sql`insert into to_dos (list, name, who, due) values (${id}::uuid, ${thing}, ${who || null}::uuid, ${due || null}::date)`;
        }
    },
    change({ id, name, who, due, every, list }) {
        // Something that repeats has to begin on some day.
        const from = every && !due ? today : due || null;
        sql`update to_dos set name = ${name}, who = ${who || null}::uuid, list = coalesce(${list || null}::uuid, list),
            first_due = case when due is not distinct from ${from}::date and every is not distinct from ${every || null}::interval then first_due end,
            due = ${from}::date, every = ${every || null}::interval where id = ${id}::uuid`;
    },
    // Only this time. What comes after it stays on its days.
    move({ id, day }) { sql`update to_dos set first_due = coalesce(first_due, due), due = ${day}::date where id = ${id}::uuid`; },
    // Somebody adds it in the calendar.
    plan({ title, day }) {
        if (!title) throw new Error("Add a title");
        actions.add({ name: title, due: day });
    },
    take({ id, who }) { sql`update to_dos set who = ${who || null}::uuid where id = ${id}::uuid`; },
    tick({ id, done }) {
        const [thing] = sql`select due, every is not null and due is not null as goes_on, repeat_of from to_dos where id = ${id}::uuid`;
        if (!thing) return;
        if (done && thing.goes_on) {
            sql`insert into to_dos (list, name, who, due, repeat_of, done_at) select list, name, who, due, id, now() from to_dos where id = ${id}::uuid`;
            sql`update to_dos t set first_due = coalesce(first_due, due), due = (
                    select min((coalesce(t.first_due, t.due) + t.every * n)::date) from generate_series(1, 5000) n
                    where (coalesce(t.first_due, t.due) + t.every * n)::date > greatest(t.due, ${today}::date)
                ) where id = ${id}::uuid`;
            return;
        }
        // Taking the tick away also takes back that it has moved on. In a notice only the one that goes on is known.
        const [last] = done ? [] : sql`
            select d.id, d.due, d.repeat_of from to_dos d join to_dos t on t.id = d.repeat_of
            where t.every is not null and (d.id = ${id}::uuid or t.id = ${id}::uuid) order by d.done_at desc limit 1`;
        if (last) {
            sql`update to_dos set due = ${last.due}::date where id = ${last.repeat_of}::uuid`;
            sql`delete from to_dos where id = ${last.id}::uuid`;
        } else sql`update to_dos set done_at = case when ${done} then now() end where id = ${id}::uuid`;
    },
    tick_all({ ids, done }) { sql`update to_dos set done_at = case when ${done} then now() end where id = any(${ids})`; },
    remove({ id }) {
        const [gone] = sql`delete from to_dos where id = ${id}::uuid returning name`;
        if (gone) return `“${gone.name}” deleted`;
    },
    restore({ id, list, name, who, due, every, first_due, repeat_of, done_at, created_at }) {
        sql`insert into to_dos (id, list, name, who, due, every, first_due, repeat_of, done_at, created_at) values
            (${id}::uuid, ${list}::uuid, ${name}, ${who}::uuid, ${due}::date, ${every}::interval, ${first_due}::date,
            (select id from to_dos where id = ${repeat_of}::uuid), ${done_at}::timestamptz, ${created_at}::timestamptz)
            on conflict (id) do nothing`;
    },
};

// What is overdue or has nobody, and what is not packed the day before. Whoever has something to do today sees it among
// what is on.
function notices() {
    const open = sql`
        select i.id, i.name, i.due, i.who from to_dos i
        where i.done_at is null and i.due <= ${add_days(today, 1)}::date and (i.who is null or i.who = ${me.id}::uuid)
        order by i.due, i.name limit 50`;
    const done = i => button("Done", act("tick", { id: i.id, done: true }), { undo: act("tick", { id: i.id, done: false }) });
    const mine = i => button("I'll do it", act("take", { id: i.id, who: me.id }), { undo: act("take", { id: i.id, who: null }) });
    const since = i => days_until(i.due) === -1 ? "Was due yesterday" : `Was due ${day(i.due)}`;
    const late = open.filter(i => days_until(i.due) < 0), soon = shared ? open.filter(i => !i.who && days_until(i.due) >= 0) : [];
    const overdue = late.length > 2
        ? [{ id: `late-${late.map(i => i.id).join("-")}`, kind: "late", title: `${late.length} tasks are overdue`, text: late.map(i => i.name).join(", ") }]
        : late.map(i => ({ id: `late-${i.id}-${i.due}`, kind: "late", title: i.name, text: since(i), day: i.due, buttons: [done(i), shared && !i.who && mine(i)] }));
    return [...leaving(), ...overdue, ...soon.map(i => ({
        id: `nobody-${i.id}-${i.due}`, kind: "nobody", title: i.name, text: `Due ${day(i.due).toLowerCase()}. Not assigned to anyone.`, day: i.due, buttons: [mine(i)],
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
    return sql`
        select i.id, i.name, i.due, i.done_at is not null as done, p.name as person, l.kind from to_dos i
        join to_do_lists l on l.id = i.list left join entities p on p.id = i.who
        where i.due between ${from}::date and ${to}::date order by i.name limit 500`
        .map(i => ({
            title: i.name, day: i.due, person: i.person, icon: kind(i).icon, checked: i.done,
            check: act("tick", { id: i.id, done: !i.done }), move: act("move", { id: i.id }),
        }));
}
