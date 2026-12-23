function view() {
    const all = sql`select id, name, packed from packing order by packed, name`;
    const done = all.filter(i => i.packed).length;
    return [
        progress(all.length ? done / all.length : 0, { label: "Packed", end: `${done} of ${all.length}`, color: "green" }),
        form([field("name", "", { placeholder: "Add something to take along" })], "add", { button: "Add" }),
        list(all.map(i => ({
            title: i.name, checked: i.packed, check: act("tick", { id: i.id, packed: !i.packed }),
            buttons: [button("Remove", act("remove", { id: i.id }), { icon: "delete" })],
        }))),
    ];
}
const actions = {
    add({ name }) { sql`insert into packing (name) values (${name})`; },
    tick({ id, packed }) { sql`update packing set packed = ${packed} where id = ${id}`; },
    remove({ id }) { sql`delete from packing where id = ${id}`; return "Removed"; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from packing where not packed`;
    return n ? { big: `${n} to pack`, small: "For the cabin" } : { big: "All packed", small: "For the cabin" };
}
