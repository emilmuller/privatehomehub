# How to build a screen

A screen is a small JavaScript program that runs on the hub. All apps draw what it returns with their own controls, so you choose what is there and the app makes it beautiful. When its data changes, whoever caused it, every open app shows the new state at once. Do not write code for that.

```js
function view(state) {
    const open = sql`select id, name, buyer from shopping where not done order by created_at`;
    const done = sql`select id, name from shopping where done order by done_at desc limit 20`;
    return [
        form([field("name", "", { placeholder: "Add something" })], "add", { button: "Add" }),
        open.length
            ? list(open.map(i => ({
                title: i.name, person: i.buyer, checked: false, check: act("tick", { id: i.id, done: true }),
                press: dialog([field("name", "Name", { value: i.name })], act("rename", { id: i.id }), { title: "Change" }),
                buttons: [button("Remove", act("remove", { id: i.id }), { icon: "delete" })],
            })))
            : empty("Nothing to buy", { icon: "basket", text: "Add what you need, and everybody sees it." }),
        done.length && list(done.map(i => ({ title: i.name, checked: true, check: act("tick", { id: i.id, done: false }) })), { title: "In the basket" }),
    ];
}
const actions = {
    add({ name }) {
        if (sql`select 1 from shopping where not done and lower(name) = lower(${name})`.length) throw new Error("That is on the list already");
        sql`insert into shopping (name) values (${name})`;
    },
    rename({ id, name }) { sql`update shopping set name = ${name} where id = ${id}`; },
    tick({ id, done }) { sql`update shopping set done = ${done}, done_at = case when ${done} then now() end where id = ${id}`; },
    remove({ id }) { sql`delete from shopping where id = ${id}`; return "Removed"; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from shopping where not done`;
    return n ? { big: `${n} to buy`, small: "Shopping list" } : null;
}
```

- `view(state)` returns what is to be seen. It can only read. Return an array; `null` and `false` in it are left out, and plain text is fine.
- `actions` holds what people can do. An action gets one object with what you passed on and what was typed, and `state` second. It runs in one transaction, and `throw new Error("That is on the list already")` undoes it and shows the message. Returning a text shows it for a moment.
- `glance()` is optional: the one thing worth knowing on the Home page, or `null` when there is nothing to say.
- `state` is an object that stays while somebody looks at the screen, for each person on their own. Keep choices there, not data.

## Data
``sql`...${value}...` `` runs one statement and returns rows as objects. Values are made safe, whatever they contain. Never put `${}` between quotes: write `like '%' || ${text} || '%'`. Arrays work with `= any(${ids})`. Numeric columns come as numbers, dates as texts like "2026-12-24", arrays from array_agg as arrays. `n.toLocaleString()` writes 12 345. Use it for every number people read, so that all are written the same way. Tables are made before with change_data, not here. A shared screen works with the home database. A private one works with the private database, and can also read home with ``family_sql`...` ``.

`me` is `{ id, name }` of whoever looks; id is their row in people. `today` is "2026-12-24", `now` an exact time in UTC. `day(date)` says it in words, such as "Tomorrow" or "24 Dec". `days_until(date)`, `add_days(date, n)`.

## Parts
`more` is always an object and optional.
- `text(text, { size: "small" | "normal" | "heading" | "big", color })`, `heading(text)`, `markdown(text)`, `divider()`
- `row(part, part, …)` side by side. `grid([parts], { width: 220 })` as many side by side as fit.
- `card(title, [parts], { icon, color, press })`. Lists, forms, tables and charts stand on a surface of their own already, so use a card only to hold several things that belong together.
- `list([items], { title })`. An item is a text or `{ title, text, icon, color, person, checked, check, end, tags, press, buttons }`. `text` is a second line, `end` stands at the end such as an amount or a time, `person` is a name and shows their portrait, `tags` are texts or `{ text, color }`, `check` is what ticking does.
- `board([{ title, color, items, drop }])` lists side by side. Items with `drag: { id }` can be dragged; `drop: act("move", { to: "done" })` then gets the id too.
- `table(["Name", { title: "Price", number: true }], [["Milk", 12], …])`. A row can also be `{ cells: […], press }`.
- `stat(label, value, { note, icon, color })` one important number. Put several in a grid.
- `progress(0.4, { label, end: "4 of 10", color })`
- `chart("line" | "bar" | "donut", labels, [{ name, values, color }], { unit })`
- `empty(title, { icon, text, button: button(…) })` whenever there is nothing to show yet.
- `button(label, act, { icon, primary, danger })`
- `form([fields], act, { title, button })`. `field(name, label, { kind, value, options, placeholder, optional })`, kind is "text", "long", "number", "date", "time", "choice" or "switch". Options are texts or `{ value, label }`. Fields that are not optional have to be filled in.
- `tabs(name, [options])` and `search(name, placeholder)` keep their value in `state[name]`, and `state[name]` is undefined until somebody uses them.

## What a press does
`act("name", { … }, { confirm: "Delete it for good?" })` runs an action. `dialog([fields], act(…), { title, button })` opens a form, for adding with many details and for changing. `set({ … })` changes the state. `screen("Name")` opens another screen. `ask("…")` hands a task to the AI, such as "Suggest three dinners with what is in the pantry".

Colours: red, orange, yellow, green, teal, blue, purple, pink, gray.

Icons: home, messages, comment, assistant, calendar, photos, picture, album, files, folder, people, person, money, chores, basket, cart, settings, search-place, screen, info, success, warning, error, bell, lock, unlock, key, shield, star, pin, heart, idea, recent, bin, archive, phone, laptop, computer, devices, tablet, disk, server, chip, video, camera, tv, printer, router, headphones, microphone, battery, globe, link-place, sun, moon, weather, cloud, rain, storm, snow, wind, umbrella, temperature, fire, water, energy, plug, leaf, plant, flower, tree, christmas-tree, mountain, beach, tent, paw, bone, fish, bird, food, cooking, coffee, wine, beer, pizza, apple, carrot, egg, milk, bread, ice-cream, cookie, baby, school, backpack, bed, sofa, bath, laundry, fridge, door, cleaning, clothes, shoes, gift, cake, party, balloon, candle, smile, hand, health, medicine, doctor, vaccine, tooth, glasses, training, ball, trophy, game, puzzle, art, music, guitar, ticket, target, rocket, place, map, compass, car, bus, train, bike, plane, boat, fuel, suitcase, truck, road, flag, coins, bank, banknote, card, receipt, tag, percent, chart, growth, loss, pie, calculator, work, building, store, mail, mail-open, call-place, package, tools, paint-roller, alarm, hourglass, notes, book, newspaper, wish, robot, security-camera, vote, file. These are painted in full colour. For buttons there are also lines such as add, edit, delete, check, close, search, send, download, share, link, undo, refresh, copy, play.

## What makes a screen good
- It does the one thing people come for right away: what matters is on top, adding something takes one field and one press. Rare things go into a dialog.
- It says what is so in the words of the family, in their language, without explaining itself. No title at the top: the app shows the name.
- It is calm. One primary button at most, colour only where it means something, tags only when they help to decide.
- It works when there is nothing yet and when there are a thousand rows (use limit, search or tabs).
- Everything people add can be changed and removed again. Ask with `confirm` only before something that is lost for good.
- Connect it to what is there already: people instead of names typed again, the calendar for what has a date.
