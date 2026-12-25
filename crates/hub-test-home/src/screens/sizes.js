const adds = {
    "people.person"(person) {
        const [sizes] = sql`select shoes, clothes, note from sizes where id = ${person.id}`;
        return [
            heading("Sizes"),
            fields([
                field("shoes", "Shoes", { value: sizes?.shoes, optional: true }),
                field("clothes", "Clothes", { value: sizes?.clothes, optional: true }),
                field("note", "Notes", { value: sizes?.note, optional: true }),
            ], act("save", { id: person.id })),
        ];
    },
};
const actions = {
    save({ id, shoes, clothes, note }) {
        sql`insert into sizes (id, shoes, clothes, note) values (${id}, ${shoes ?? null}, ${clothes ?? null}, ${note ?? null})
            on conflict (id) do update set shoes = excluded.shoes, clothes = excluded.clothes, note = excluded.note`;
    },
};
