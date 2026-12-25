const adds = {
    calendar() {
        const open = sql`
            select t.id, t.name from to_dos t join to_do_lists l on l.id = t.list
            where l.kind = 'shopping' and t.done_at is null order by t.name`;
        return [
            heading("Shopping"),
            form([field("name", "", { placeholder: "Add an item" })], "add", { button: "Add" }),
            list(open.map(i => ({ title: i.name, checked: false, check: act("tick", { id: i.id }) }))),
        ];
    },
};
const actions = {
    add({ name }) {
        sql`insert into to_dos (list, name) select id, ${name} from to_do_lists where kind = 'shopping' order by id limit 1`;
    },
    tick({ id }) { sql`update to_dos set done_at = now() where id = ${id}`; },
};
