// What to take along, with a list for each trip. Everybody has the shared one and one of their own, and both run this.
const calendars = shared ? [sql] : [sql, family_sql];

function trips() {
    const all = sql`
        select l.id, t.name, l.event, l.starts, l.ends, t.created_at,
               count(i.id)::int as things, count(i.packed_at)::int as packed
        from packing_lists l join entities t using (id) left join packing_items i on i.list = l.id
        group by l.id, t.name, t.created_at order by t.created_at desc limit 300`;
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

function when({ starts, ends }) {
    if (!starts) return "";
    const [from, to] = [day(starts), day(ends || starts)];
    if (from === to) return from;
    // The month and the year are only said once if they are the same.
    const [first, month, year] = from.split(" ");
    if (month && to.endsWith([" " + month, year].filter(Boolean).join(" "))) return `${first}–${to}`;
    return year && to.endsWith(` ${year}`) ? `${first} ${month} – ${to}` : `${from} – ${to}`;
}
// The lists that another one can begin with.
const earlier = all => all.filter(l => l.things).slice(0, 50).map(l => ({ value: l.id, label: l.name }));
const about = trip => [when(trip), trip.location].filter(Boolean).join(" · ");

function view(state) {
    const all = trips();
    const open = all.find(l => l.id === state.list);
    return open ? one(open, all, state) : overview(all);
}

function overview(all) {
    const line = l => ({
        title: l.name, text: about(l), icon: "suitcase", press: set({ list: l.id, who: "" }),
        tags: l.things && l.things === l.packed && !is_over(l) ? [{ text: "All packed", color: "green" }] : [],
        end: l.things ? `${l.packed} of ${l.things}` : "",
        buttons: [button("Delete", act("drop", { id: l.id }, { confirm: `Delete the list for “${l.name}”?` }), { icon: "delete" })],
    });
    const soon = (a, b) => (a.starts || "9999").localeCompare(b.starts || "9999");
    const coming = all.filter(l => !is_over(l)).sort(soon);
    const over = all.filter(is_over).sort((a, b) => soon(b, a)).slice(0, 50);
    const planned = in_the_calendar(all.map(l => l.event)).sort(soon).slice(0, 4);
    const like = earlier(all);
    const start = button("New list", dialog([
        field("name", "Where to", { placeholder: "Such as Lisbon, or Grandma's" }),
        field("starts", "From", { kind: "date", optional: true }),
        field("ends", "Until", { kind: "date", optional: true }),
        like.length && field("like", "Begin with the things of", {
            kind: "choice", options: [{ value: "", label: "Nothing, it starts empty" }, ...like], optional: true,
        }),
    ], act("create"), { title: "New packing list", button: "Make the list" }), { icon: "add", primary: true });
    return [
        coming.length ? row(start) : empty("Where are you off to?", {
            icon: "suitcase", button: start,
            text: shared ? "Make a list for any trip, and everybody at home can add to it and tick things off."
                : "A list that only you see, for a trip of your own or for your things on one with the others.",
        }),
        coming.length && list(coming.map(line)),
        planned.length && list(planned.map(e => ({
            title: e.name, text: about(e), icon: "calendar", end: "Make a list", press: act("begin", { event: e.id }),
        })), { title: "Trips in the calendar" }),
        over.length && list(over.map(line), { title: "Earlier trips" }),
    ];
}

// Whatever lasts at least a night and is not too far away.
function in_the_calendar(known) {
    return calendars.flatMap(run => run`
        select e.id, t.name, e.starts::date as starts, e.ends::date as ends, e.location
        from events e join entities t using (id)
        where e.repeat is null and e.series_id is null and e.status <> 'cancelled'
          and e.ends - e.starts >= interval '18 hours' and e.ends::date > e.starts::date
          and e.ends::date >= ${today}::date and e.starts::date <= ${add_days(today, 120)}::date
        order by e.starts limit 30`).filter(e => !known.includes(e.id));
}

function one(trip, trips, state) {
    const all = sql`
        select i.id, i.name, i.who, i.packed_at is not null as packed, p.name as person
        from packing_items i left join entities p on p.id = i.who
        where i.list = ${trip.id} order by p.name nulls first, i.created_at, i.id limit 1000`;
    const people = shared ? sql`select e.id, e.name from people join entities e using (id) order by e.name` : [];
    const whose = people.length > 1 && [{ value: "", label: "For everybody" }, ...people.map(p => ({ value: p.id, label: p.name }))];
    const packers = people.filter(p => all.some(i => i.who === p.id));
    const who = packers.some(p => p.id === state.who) ? state.who : "";
    const seen = all.filter(i => !who || i.who === who);
    const row_for = i => ({
        title: i.name, person: i.person, checked: i.packed, check: act("tick", { id: i.id, packed: !i.packed }),
        press: dialog([
            field("name", "What", { value: i.name }),
            whose && field("who", "For", { kind: "choice", options: whose, value: i.who || "" }),
        ], act("change", { id: i.id }), { title: "Change", button: "Save" }),
        buttons: [button("Remove", act("remove", { id: i.id }), { icon: "delete" })],
    });
    const left = seen.filter(i => !i.packed), packed = seen.filter(i => i.packed);
    const like = earlier(trips);
    const details = [when(trip), trip.location].filter(Boolean).join(", ");
    const suggest = button("Suggest what to pack", ask(
        `Suggest what to pack for “${trip.name}”${details && ` (${details})`} and put it on ${shared ? "our packing list" : "my packing list, the one only I see"}. `
        + "Think of the place, the weather there, who comes along and what we took on earlier trips."), { icon: "assistant" });
    return [
        row(
            button("All lists", set({ list: null }), { icon: "back" }), suggest,
            button("Change", dialog([
                field("name", "Where to", { value: trip.name }),
                // The calendar says when it is, for a trip that is there.
                !trip.event && field("starts", "From", { kind: "date", value: trip.starts, optional: true }),
                !trip.event && field("ends", "Until", { kind: "date", value: trip.ends, optional: true }),
            ], act("rename", { id: trip.id }), { title: "Change the list", button: "Save" }), { icon: "edit" }),
        ),
        progress(all.length ? trip.packed / all.length : 0, {
            label: [trip.name, when(trip)].filter(Boolean).join(", "), end: all.length ? `${trip.packed} of ${all.length} packed` : "", color: "green",
        }),
        form([
            field("name", "", { placeholder: "Add things, such as passports, sun cream" }),
            whose && field("who", "", { kind: "choice", options: whose, value: who }),
        ], act("add", { list: trip.id }), { button: "Add" }),
        packers.length > 0 && tabs("who", [{ value: "", label: "Everything" }, ...packers.map(p => ({ value: p.id, label: p.name.split(" ")[0] }))]),
        left.length ? list(left.map(row_for))
            : seen.length ? empty("Everything is packed", { icon: "suitcase", text: "Have a good trip." })
            : empty("Nothing on the list yet", {
                icon: "suitcase", text: "Add things above, several at once with commas between them, or let the AI suggest some.",
                button: like.length ? button("Take the things of another trip", dialog([
                    field("like", "Which one", { kind: "choice", options: like, value: like[0].value }),
                ], act("copy", { list: trip.id }), { title: "The things of another trip", button: "Take them" }), { icon: "copy" }) : null,
            }),
        packed.length > 0 && list(packed.map(row_for), { title: "Packed" }),
    ];
}

function make({ name, event, starts, ends }) {
    if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
    const [{ id }] = sql`
        with made as (insert into entities (kind, name) values ('packing list', ${name}) returning id)
        insert into packing_lists (id, event, starts, ends)
        select id, ${event || null}::uuid, ${starts || null}::date, ${ends || null}::date from made returning id`;
    return id;
}

const actions = {
    create({ name, starts, ends, like }, state) {
        state.list = make({ name, starts, ends: ends || starts });
        if (like) actions.copy({ list: state.list, like });
    },
    copy({ list, like }) {
        sql`insert into packing_items (list, name, who) select ${list}::uuid, name, who from packing_items
            where list = ${like} order by created_at, id`;
    },
    begin({ event }, state) {
        const [known] = sql`select id from packing_lists where event = ${event}`;
        const [trip] = calendars.flatMap(run => run`
            select t.name, e.starts::date as starts, e.ends::date as ends from events e join entities t using (id) where e.id = ${event}`);
        if (!known && !trip) throw new Error("This trip is not in the calendar any more");
        state.list = known ? known.id : make({ ...trip, event });
    },
    rename({ id, name, starts, ends }) {
        sql`update entities set name = ${name} where id = ${id}`;
        if (starts === undefined) return;
        if (starts && ends && ends < starts) [starts, ends] = [ends, starts];
        sql`update packing_lists set event = null, starts = ${starts}::date, ends = ${ends || starts}::date where id = ${id}`;
    },
    drop({ id }, state) {
        sql`delete from entities where id = ${id}`;
        state.list = null;
    },
    add({ list, name, who }) {
        const things = name.split(/[;\n]|,\s+/).map(thing => thing.trim()).filter(Boolean)
            .map(thing => thing[0].toUpperCase() + thing.slice(1));
        const known = sql`select lower(name) as name from packing_items where list = ${list} and who is not distinct from ${who || null}::uuid`
            .map(i => i.name);
        const missing = things.filter((thing, at) => !known.includes(thing.toLowerCase()) && things.indexOf(thing) === at);
        if (!missing.length) throw new Error("That is on the list already");
        for (const thing of missing) sql`insert into packing_items (list, name, who) values (${list}, ${thing}, ${who || null}::uuid)`;
    },
    change({ id, name, who }) { sql`update packing_items set name = ${name}, who = ${who || null}::uuid where id = ${id}`; },
    tick({ id, packed }) { sql`update packing_items set packed_at = case when ${packed} then now() end where id = ${id}`; },
    tick_all({ ids, packed }) { sql`update packing_items set packed_at = case when ${packed} then now() end where id = any(${ids})`; },
    remove({ id }) { sql`delete from packing_items where id = ${id}`; },
};

// From the day before they leave until the day they do, once for each trip.
function notices() {
    const leaving = trips().filter(l => l.packed < l.things && l.starts && [0, 1].includes(days_until(l.starts)));
    return leaving.map(trip => {
        const left = sql`select id, name from packing_items where list = ${trip.id} and packed_at is null order by created_at, id`;
        const ids = left.map(i => i.id), names = left.slice(0, 3).map(i => i.name).join(", ");
        const more = left.length > 3 ? ` and ${left.length - 3} more` : "";
        const what = `${left.length} ${left.length === 1 ? "thing" : "things"}${shared ? "" : " on your own list"}`;
        return {
            id: `leaving-${trip.id}-${trip.starts}`, kind: "leaving", day: trip.starts,
            weight: days_until(trip.starts) === 0 ? "urgent" : "matters",
            title: `${trip.name} is ${day(trip.starts).toLowerCase()}`,
            text: `${what} ${left.length === 1 ? "is" : "are"} not packed yet: ${names}${more}`,
            buttons: [button("All packed", act("tick_all", { ids, packed: true }), { undo: act("tick_all", { ids, packed: false }) })],
        };
    });
}

// Only when it is time to pack. A list without a day counts for a month.
function glance() {
    const is_soon = l => l.starts ? !is_over(l) && days_until(l.starts) <= 14 : days_until(l.created_at) > -30;
    const [next] = trips().filter(l => l.packed < l.things && is_soon(l))
        .sort((a, b) => (a.starts || "9999").localeCompare(b.starts || "9999"));
    return next ? { big: `${next.things - next.packed} to pack`, small: next.name } : null;
}
