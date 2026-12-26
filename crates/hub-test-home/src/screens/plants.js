function view() {
    const plants = sql`
        select p.id, e.name, p.spot, p.every, p.watered::text as watered, (p.watered + p.every)::text as next, w.name as who
        from plants p join entities e using (id) left join entities w on w.id = p.who
        order by p.watered + p.every, e.name`;
    const people = sql`select id as value, name as label from entities join people using (id) order by name`;
    const dry = plants.filter(plant => days_until(plant.next) <= 0);
    const add = dialog([
        field("name", "Plant", { placeholder: "Monstera" }),
        field("spot", "Where", { placeholder: "Living room", optional: true }),
        field("every", "Water every … days", { kind: "number", value: 7 }),
        field("who", "Who waters it", { kind: "choice", options: people, placeholder: "Select", optional: true }),
    ], "add", { title: "Add a plant", button: "Add" });
    if (!plants.length) return [empty("No plants", { icon: "plant", button: button("Add a plant", add, { icon: "add", primary: true }) })];
    return [
        grid([
            stat("To water today", dry.length, { icon: "water", color: dry.length ? "blue" : "green" }),
            stat("Plants", plants.length, { icon: "plant", color: "green" }),
        ]),
        list(plants.map(plant => ({
            title: plant.name, person: plant.who, icon: "leaf", color: days_until(plant.next) <= 0 ? "orange" : "green",
            text: [plant.spot, `every ${plant.every} days`].filter(Boolean).join(", "),
            end: days_until(plant.next) <= 0 ? "Today" : day(plant.next),
            buttons: [
                button("Watered", act("water", { id: plant.id }), {
                    icon: "water", undo: act("dry", { id: plant.id, watered: plant.watered }),
                }),
                button("Delete", act("remove", { id: plant.id }), { icon: "delete" }),
            ],
        }))),
        button("Add a plant", add, { icon: "add" }),
    ];
}
const actions = {
    add({ name, spot, every, who }) {
        sql`with new as (insert into entities (kind, name) values ('plant', ${name}) returning id)
            insert into plants (id, spot, every, who) select id, ${spot || null}, ${every}, ${who || null} from new`;
    },
    water({ id }) { sql`update plants set watered = ${today} where id = ${id}`; },
    dry({ id, watered }) { sql`update plants set watered = ${watered} where id = ${id}`; },
    remove({ id }) { sql`delete from entities where id = ${id} and kind = 'plant'`; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from plants where watered + every <= ${today}`;
    return n ? { big: String(n), small: n === 1 ? "Plant to water" : "Plants to water" } : null;
}
