function view() {
    const wins = sql`
        select e.id, e.name, count(*)::int as wins from games g join entities e on e.id = g.winner
        group by e.id order by wins desc, e.name`;
    const last = sql`
        select g.id, g.name, g.played::text as played, e.name as winner from games g left join entities e on e.id = g.winner
        order by g.played desc, g.id desc limit 10`;
    const people = sql`select id as value, name as label from entities join people using (id) where at_home order by name`;
    return [
        wins.length ? chart("bar", wins.map(w => w.name.split(" ")[0]), [{ name: "Wins", values: wins.map(w => w.wins) }]) : null,
        form([
            field("name", "Game", { placeholder: "Which game did you play?" }),
            field("winner", "Winner", { kind: "choice", options: people, placeholder: "Select" }),
        ], "add", { button: "Add" }),
        list(last.map(g => ({
            title: g.name, person: g.winner, text: `${g.winner ?? "Someone"} won`, end: day(g.played),
            buttons: [button("Delete", act("remove", { id: g.id }), { icon: "delete" })],
        })), { title: "Latest games" }),
    ];
}
const actions = {
    add({ name, winner }) { sql`insert into games (name, winner) values (${name}, ${winner})`; },
    remove({ id }) { sql`delete from games where id = ${id}`; },
};
function glance() {
    const [first] = sql`
        select e.name, count(*)::int as wins from games g join entities e on e.id = g.winner
        group by e.id order by wins desc, e.name limit 1`;
    return first ? { big: first.name.split(" ")[0], small: `Leads with ${first.wins} wins` } : null;
}
