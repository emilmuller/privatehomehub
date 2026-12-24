function view() {
    const all = sql`select id, name, bought from shopping order by bought, name`;
    const done = all.filter(i => i.bought).length;
    return [
        progress(all.length ? done / all.length : 0, { label: "Bought", end: `${done} of ${all.length}`, color: "green" }),
        form([field("name", "", { placeholder: "Add something to buy" })], "add", { button: "Add" }),
        list(all.map(i => ({
            title: i.name, checked: i.bought, check: act("tick", { id: i.id, bought: !i.bought }),
            buttons: [button("Remove", act("remove", { id: i.id }), { icon: "delete" })],
        }))),
    ];
}
const actions = {
    add({ name }) { sql`insert into shopping (name) values (${name})`; },
    tick({ id, bought }) { sql`update shopping set bought = ${bought} where id = ${id}`; },
    remove({ id }) { sql`delete from shopping where id = ${id}`; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from shopping where not bought`;
    return n ? { big: `${n} to buy`, small: "Shopping" } : null;
}
