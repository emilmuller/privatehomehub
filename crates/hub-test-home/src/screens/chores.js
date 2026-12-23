function view() {
    const all = sql`
        select c.id, c.name, c.due, c.who, c.done, e.name as person from chores c
        left join entities e on e.id = c.who order by c.due nulls last, c.name`;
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
    add({ name }) { sql`insert into chores (name) values (${name})`; },
    change({ id, name, who, due }) { sql`update chores set name = ${name}, who = ${who}::uuid, due = ${due}::date where id = ${id}`; },
    tick({ id, done }) { sql`update chores set done = ${done} where id = ${id}`; },
    remove({ id }) { sql`delete from chores where id = ${id}`; return "Deleted"; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from chores where not done`;
    return n ? { big: `${n} to do`, small: "Chores" } : null;
}
