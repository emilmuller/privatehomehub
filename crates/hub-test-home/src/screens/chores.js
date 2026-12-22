const COLUMNS = [["todo", "To do", "orange"], ["doing", "On it", "blue"], ["done", "Done", "green"]];
function view() {
    const all = sql`
        select c.id, c.name, c.state, c.due, c.minutes, e.name as who from chores c
        left join entities e on e.id = c.who order by c.due nulls last, c.name`;
    const people = sql`select e.id, e.name from people join entities e using (id) order by e.name`;
    const done = all.filter(c => c.state === "done").length;
    const fields = [
        field("name", "What"),
        field("who", "Who", { kind: "choice", options: people.map(p => ({ value: p.id, label: p.name })), optional: true }),
        field("due", "Until", { kind: "date", optional: true }),
    ];
    return [
        progress(all.length ? done / all.length : 0, { label: "This week", end: `${done} of ${all.length} done`, color: "green" }),
        board(COLUMNS.map(([state, title, color]) => ({
            title, color, drop: act("move", { to: state }),
            items: all.filter(c => c.state === state).map(c => ({
                title: c.name, person: c.who, drag: { id: c.id }, end: c.minutes && `${c.minutes} min`,
                tags: c.due && state !== "done" ? [{ text: day(c.due), color: days_until(c.due) <= 0 ? "red" : "gray" }] : [],
            })),
        }))),
        button("Add a chore", dialog(fields, "add", { title: "A new chore", button: "Add" }), { icon: "plus", primary: true }),
    ];
}
const actions = {
    add({ name, who, due }) { sql`insert into chores (name, who, due) values (${name}, ${who}::uuid, ${due}::date)`; },
    move({ id, to }) { sql`update chores set state = ${to} where id = ${id}`; if (to === "done") return "Well done!"; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from chores where state <> 'done'`;
    return n ? { big: `${n} chores left`, small: "This week" } : { big: "All done", small: "Chores of this week" };
}
