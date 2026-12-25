const adds = {
    calendar() {
        const open = sql`select id, name from shopping where not bought order by name`;
        return [
            heading("Shopping"),
            form([field("name", "", { placeholder: "Add an item" })], "add", { button: "Add" }),
            list(open.map(i => ({ title: i.name, checked: false, check: act("tick", { id: i.id }) }))),
        ];
    },
};
const actions = {
    add({ name }) { sql`insert into shopping (name) values (${name})`; },
    tick({ id }) { sql`update shopping set bought = true where id = ${id}`; },
};
