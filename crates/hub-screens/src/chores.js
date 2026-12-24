function view() {
    const all = sql`
        select c.id, t.name, c.due, c.who, c.done_at, c.done_at is not null as done, p.name as person from chores c
        join entities t using (id) left join entities p on p.id = c.who
        where c.done_at is null or c.done_at > now() - interval '7 days' order by c.due nulls last, t.name limit 200`;
    const people = sql`select e.id, e.name from people join entities e using (id) order by e.name`;
    const fields = c => [
        field("name", "Name", { value: c.name }),
        field("who", "Assigned to", { kind: "choice", options: people.map(p => ({ value: p.id, label: p.name })), value: c.who, optional: true }),
        field("due", "Due", { kind: "date", value: c.due, optional: true }),
    ];
    const row = c => ({
        title: c.name, person: c.person, checked: c.done, check: act("tick", { id: c.id, done: !c.done }),
        tags: c.due && !c.done ? [{ text: day(c.due), color: days_until(c.due) <= 0 ? "orange" : "gray" }] : [],
        press: dialog(fields(c), act("change", { id: c.id }), { title: "Edit chore", button: "Save" }),
        buttons: [button("Delete", act("remove", { id: c.id }), {
            icon: "delete", undo: act("restore", { id: c.id, name: c.name, who: c.who, due: c.due, done_at: c.done_at }),
        })],
    });
    const open = all.filter(c => !c.done), done = all.filter(c => c.done);
    return [
        form([field("name", "", { placeholder: "Add a chore" })], "add", { button: "Add" }),
        open.length ? list(open.map(row)) : empty("No chores", { icon: "chores" }),
        done.length && list(done.map(row), { title: "Done" }),
    ];
}
const actions = {
    add({ name }) { sql`with chore as (insert into entities (kind, name) values ('chore', ${name}) returning id) insert into chores (id) select id from chore`; },
    change({ id, name, who, due }) {
        sql`update entities set name = ${name} where id = ${id}`;
        sql`update chores set who = ${who || null}::uuid, due = ${due || null}::date where id = ${id}`;
    },
    move({ id, day }) { sql`update chores set due = ${day}::date where id = ${id}`; },
    take({ id, who }) { sql`update chores set who = ${who || null}::uuid where id = ${id}`; },
    tick({ id, done }) { sql`update chores set done_at = case when ${done} then now() end where id = ${id}`; },
    remove({ id }) {
        sql`delete from entities where id = ${id}`;
        return "Chore deleted";
    },
    restore({ id, name, who, due, done_at }) {
        sql`with chore as (insert into entities (id, kind, name) values (${id}::uuid, 'chore', ${name}) returning id)
            insert into chores (id, who, due, done_at)
            select id, ${who}::uuid, ${due}::date, ${done_at}::timestamptz from chore`;
    },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from chores where done_at is null`;
    return n ? { big: `${n} to do`, small: "Chores" } : null;
}

// Only what is late or has nobody. Whoever has something to do today sees it among what is on.
function notices() {
    const open = sql`
        select c.id, t.name, c.due, c.who from chores c join entities t using (id)
        where c.done_at is null and c.due <= ${add_days(today, 1)}::date and (c.who is null or c.who = ${me.id}::uuid)
        order by c.due, t.name limit 50`;
    const done = c => button("Done", act("tick", { id: c.id, done: true }), { undo: act("tick", { id: c.id, done: false }) });
    const mine = c => button("I'll do it", act("take", { id: c.id, who: me.id }), { undo: act("take", { id: c.id, who: null }) });
    const since = c => days_until(c.due) === -1 ? "Was due yesterday" : `Was due ${day(c.due)}`;
    const late = open.filter(c => days_until(c.due) < 0), soon = open.filter(c => !c.who && days_until(c.due) >= 0);
    const all = late.length > 2
        ? [{ id: `late-${late.map(c => c.id).join("-")}`, kind: "late", title: `${late.length} chores are overdue`, text: late.map(c => c.name).join(", ") }]
        : late.map(c => ({ id: `late-${c.id}-${c.due}`, kind: "late", title: c.name, text: since(c), day: c.due, buttons: [done(c), !c.who && mine(c)] }));
    return [...all, soon.map(c => ({
        id: `nobody-${c.id}`, kind: "nobody", title: c.name, text: `Due ${day(c.due).toLowerCase()}. Not assigned to anyone.`, day: c.due, buttons: [mine(c)],
    }))];
}

function calendar(from, to) {
    return sql`
        select c.id, t.name, c.due, c.done_at is not null as done, p.name as person from chores c
        join entities t using (id) left join entities p on p.id = c.who
        where c.due between ${from}::date and ${to}::date order by t.name limit 500`
        .map(c => ({
            title: c.name, day: c.due, person: c.person, icon: "chores", checked: c.done,
            check: act("tick", { id: c.id, done: !c.done }), move: act("move", { id: c.id }),
        }));
}
