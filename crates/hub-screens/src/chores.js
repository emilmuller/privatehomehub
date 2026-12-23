function view() {
    const all = sql`
        select c.id, t.name, c.due, c.who, c.done_at is not null as done, p.name as person from chores c
        join entities t using (id) left join entities p on p.id = c.who
        where c.done_at is null or c.done_at > now() - interval '7 days' order by c.due nulls last, t.name limit 200`;
    const people = sql`select e.id, e.name from people join entities e using (id) order by e.name`;
    const fields = c => [
        field("name", "What", { value: c.name }),
        field("who", "Who", { kind: "choice", options: people.map(p => ({ value: p.id, label: p.name })), value: c.who, optional: true }),
        field("due", "When", { kind: "date", value: c.due, optional: true }),
    ];
    const row = c => ({
        title: c.name, person: c.person, checked: c.done, check: act("tick", { id: c.id, done: !c.done }),
        tags: c.due && !c.done ? [{ text: day(c.due), color: days_until(c.due) <= 0 ? "orange" : "gray" }] : [],
        press: dialog(fields(c), act("change", { id: c.id }), { title: "Change", button: "Save" }),
        buttons: [button("Delete", act("remove", { id: c.id }), { icon: "delete" })],
    });
    const open = all.filter(c => !c.done), done = all.filter(c => c.done);
    return [
        form([field("name", "", { placeholder: "Add something to do" })], "add", { button: "Add" }),
        open.length ? list(open.map(row)) : empty("Nothing to do", { icon: "chores", text: "Enjoy it." }),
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
    tick({ id, done }) { sql`update chores set done_at = case when ${done} then now() end where id = ${id}`; },
    remove({ id }) { sql`delete from entities where id = ${id}`; return "Deleted"; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from chores where done_at is null`;
    return n ? { big: `${n} to do`, small: "Chores" } : null;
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
