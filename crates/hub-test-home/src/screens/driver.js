const adds = {
    "calendar.event"(event) {
        const people = sql`
            select id as value, name as label from entities join people using (id)
            where at_home and (birthday is null or birthday < current_date - interval '18 years') order by name`;
        const [drive] = sql`select who, seats from drives where id = ${event.id}`;
        return [fields([
            field("who", "Driver", { kind: "choice", options: people, value: drive?.who, placeholder: "Select", optional: true }),
            field("seats", "Free seats", { kind: "number", value: drive?.seats, optional: true }),
        ], act("save", { id: event.id }))];
    },
};
const actions = {
    save({ id, who, seats }) {
        sql`insert into drives (id, who, seats) values (${id}, ${who || null}, ${seats ?? null})
            on conflict (id) do update set who = excluded.who, seats = excluded.seats`;
    },
};
