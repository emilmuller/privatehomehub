function view() {
    const loans = sql`
        select l.id, e.name, l.borrower, l.since::text as since from loans l join entities e using (id)
        where l.back is null order by l.since, e.name`;
    const add = dialog([
        field("name", "What", { placeholder: "Drill" }),
        field("borrower", "Who has it", { placeholder: "Erik" }),
        field("since", "Since", { kind: "date", value: today }),
    ], "add", { title: "Add something you lent out", button: "Add" });
    if (!loans.length) return [empty("Nothing is lent out", { icon: "handshake", button: button("Add", add, { icon: "add", primary: true }) })];
    return [
        list(loans.map(loan => ({
            title: loan.name, icon: "handshake", color: days_until(loan.since) <= -30 ? "orange" : "blue",
            text: `${loan.borrower}, since ${day(loan.since)}`,
            buttons: [button("Returned", act("back", { id: loan.id }), { icon: "check", undo: act("lend", { id: loan.id }) })],
        }))),
        button("Add", add, { icon: "add" }),
    ];
}
const actions = {
    add({ name, borrower, since }) {
        sql`with new as (insert into entities (kind, name) values ('loan', ${name}) returning id)
            insert into loans (id, borrower, since) select id, ${borrower}, ${since} from new`;
    },
    back({ id }) { sql`update loans set back = ${today} where id = ${id}`; },
    lend({ id }) { sql`update loans set back = null where id = ${id}`; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from loans where back is null and since <= ${today}::date - 30`;
    return n ? { big: String(n), small: "Lent out for over a month" } : null;
}
