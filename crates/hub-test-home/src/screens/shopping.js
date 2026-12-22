function view(state) {
    const open = sql`
        select i.id, i.name, i.amount, i.shop, i.buyer as buyer_id, e.name as buyer from shopping i
        left join entities e on e.id = i.buyer
        where not i.done and (${state.shop ?? "All"} in ('All', i.shop)) order by i.created_at desc`;
    const done = sql`select id, name from shopping where done order by done_at desc limit 8`;
    const shops = sql`select distinct shop from shopping order by shop`.map(s => s.shop);
    const people = sql`select e.id, e.name from people join entities e using (id) order by e.name`;
    const details = i => [
        field("name", "What", { value: i.name }),
        field("amount", "How much", { value: i.amount, optional: true }),
        field("shop", "Where", { value: i.shop }),
        field("buyer", "Who buys it", {
            kind: "choice", optional: true, value: i.buyer_id, options: people.map(p => ({ value: p.id, label: p.name })),
        }),
    ];
    return [
        form([field("name", "", { placeholder: "What do we need?" })], "add", { button: "Add" }),
        shops.length > 1 && tabs("shop", ["All", ...shops]),
        open.length
            ? list(open.map(i => ({
                title: i.name, text: i.amount, tags: [i.shop], person: i.buyer,
                checked: false, check: act("tick", { id: i.id, done: true }),
                press: dialog(details(i), act("change", { id: i.id }), { title: "Change" }),
                buttons: [button("Remove", act("remove", { id: i.id }), { icon: "trash" })],
            })))
            : empty("Nothing to buy", { icon: "shopping-basket", text: "Add what you need, and everybody sees it at once." }),
        done.length && list(done.map(i => ({
            title: i.name, checked: true, check: act("tick", { id: i.id, done: false }),
        })), { title: "In the basket" }),
    ];
}
const actions = {
    add({ name }) { sql`insert into shopping (name) values (${name})`; },
    change({ id, name, amount, shop, buyer }) {
        sql`update shopping set name = ${name}, amount = ${amount}, shop = ${shop}, buyer = ${buyer}::uuid where id = ${id}`;
    },
    tick({ id, done }) {
        sql`update shopping set done = ${done}, done_at = case when ${done} then now() end where id = ${id}`;
    },
    remove({ id }) { sql`delete from shopping where id = ${id}`; return "Removed"; },
};
function glance() {
    const names = sql`select name from shopping where not done order by created_at desc`.map(i => i.name);
    return names.length ? { big: `${names.length} to buy`, small: names.slice(0, 3).join(", ") } : null;
}
