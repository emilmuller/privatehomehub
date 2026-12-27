# How to build a screen

A screen is a small JavaScript program that runs on the hub. All apps draw what it returns with their own controls, so you choose what is there and the app makes it beautiful. When its data changes, whoever caused it, every open app shows the new state at once. Do not write code for that.

```js
function view(state) {
    const open = sql`select c.id, c.name, e.name as who from shopping c left join entities e on e.id = c.who where not bought order by c.created_at`;
    const done = sql`select id, name from shopping where bought order by bought_at desc limit 20`;
    return [
        form([field("name", "", { placeholder: "Add something" })], "add", { button: "Add" }),
        open.length
            ? list(open.map(i => ({
                title: i.name, person: i.who, checked: false, check: act("tick", { id: i.id, done: true }),
                press: dialog([field("name", "Name", { value: i.name })], act("rename", { id: i.id }), { title: "Edit" }),
                buttons: [button("Remove", act("remove", { id: i.id }), { icon: "delete" })],
            })))
            : empty("Nothing to buy", { icon: "basket", text: "Everyone at home can add items." }),
        done.length && list(done.map(i => ({ title: i.name, checked: true, check: act("tick", { id: i.id, done: false }) })), { title: "Bought" }),
    ];
}
const actions = {
    add({ name }) {
        if (sql`select 1 from shopping where not bought and lower(name) = lower(${name})`.length) throw new Error("This is already on the list");
        sql`insert into shopping (name) values (${name})`;
    },
    rename({ id, name }) { sql`update shopping set name = ${name} where id = ${id}`; },
    tick({ id, done }) { sql`update shopping set bought = ${done}, bought_at = case when ${done} then now() end where id = ${id}`; },
    remove({ id }) { sql`delete from shopping where id = ${id}`; },
};
function glance() {
    const [{ n }] = sql`select count(*)::int as n from shopping where not bought`;
    return n ? { big: `${n} to buy`, small: "Shopping" } : null;
}
function widget() {
    const open = sql`select id, name from shopping where not bought order by created_at`;
    return [
        open.length
            ? list(open.map(i => ({ title: i.name, checked: false, check: act("tick", { id: i.id, done: true }), uncheck: act("tick", { id: i.id, done: false }) })))
            : empty("Nothing to buy", { icon: "basket" }),
        form([field("name", "", { placeholder: "Add something" })], "add", { button: "Add" }),
    ];
}
```

- `view(state)` returns what is to be seen. It can only read. Return an array; `null` and `false` in it are left out, and plain text is fine.
- `actions` holds what people can do. An action gets one object with what you passed on and what was typed, and `state` second. It runs in one transaction, and `throw new Error("This is already on the list")` undoes it and shows the message. Return a text only for something that cannot be seen on the screen, such as that someone was told, or for what the button lets people undo, such as “Milk deleted”. Never return one that only says it worked.
- `glance()` is optional: the one thing worth knowing on the Home page, or `null` when there is nothing to say.
- `widget(id, state)` is optional, for what people want to see and do many times a day without opening anything: they can put it on the desktop of their PC. It returns parts like `view`, for a card about as large as three to eight lines of text, so return only what is open and nothing that is done. Everyone who walks by can see it. A list has one line for each item, with its title, tags, `end` and the person, and can be checked off right there. An item that somebody checked off stays for a moment, and `uncheck` is what clicking it again does. One form at most: it opens with a plus at the top, so give it one field, or two if they matter. What needs more room, such as a `dialog`, opens the page instead. If there is one for each of several things, such as each list, `widgets()` says which: it returns `[{ id, name, icon, about, open: set({ list: id }) }]`, and `widget` gets the `id`. `about` says in a sentence what people can do with it. `open` is the state that the page opens with from there. Whoever looks at a list or a number every day wants a widget, and hardly anybody wants one for settings.
- `calendar(from, to)` is optional, for a screen whose things have a day: whoever wants to can then see them in the calendar. It returns items like those of a list with `day: "2026-12-24"`, and if they have one `time: "17:00"` and `minutes`. `remind: 10` also reminds those who are on it (`person` or `people`, or everyone who sees it) so many minutes before that time, and 0 at the time itself. `check` is what ticking there does, and `move: act("move", { id })` is what dragging to another day does: the action gets the new `day`, and `time` if it has one. With an action named `plan({ title, day, time, repeat })`, people can also add something there. `repeat` is only there if it repeats. If you leave it out, people can only add what happens once. Return only what is between the two days, both included.
- `notices()` is optional, for what `me` should do something about: something is late, nobody has taken it on, a warranty ends soon. It appears in the overview of their day among what the rest of the hub noticed, so return only what really needs them and never what is merely new or going well. Usually that is nothing. Return objects with an `id` that stays the same while it is about the same, a `kind` such as "late", `title` and `text` in a few words, `weight` ("note" for most, such as a chore that is late, "matters" when something goes wrong if nobody does anything, "urgent" when that is today), and `day`, `time` and `person` if they apply. It opens this screen, or what it is about with `press: open_thing("mail", id)`. Up to two `buttons` take care of it with one press: `button("Done", act("tick", { id, done: true }), { undo: act("tick", { id, done: false }) })`. Say many of the same as one.
- `adds`, `replaces` and `rules` are optional as well, see “Changing the rest of the app”.
- `state` is an object that stays while someone looks at the screen, for each person on their own. Keep choices there, not data.

## What to build
Begin with the person, not with the parts. What do they want to get done, and what will they do next: decide, compare, plan, work something out, do it step by step, keep track, understand, pass it on? Build exactly the thing with which they do that, not a picture of the answer.
- What they would have to work out, look up, count or keep in mind, the code does. It begins with what is known about them, filled in already.
- What they know better than you or may want otherwise, they can change right there, and everything that depends on it follows at once. Say what you assumed, and let them change that too.
- What comes next is one press away, with everything in it: `use(…)` does whatever you can do. Nobody copies or types anything twice.
- What decides stands first and is the largest. What changes nothing for them is left out.
You are not limited to a set of things. A ready-made part is the quickest where it does exactly what is needed. Everything else you design with ``html`…` `` or write as a program with `on_device(…)`. They all work inside each other.

## What makes a screen good
- It does the one thing people come for right away: what matters is on top, adding something takes one field and one press. Rare things go into a dialog.
- It says what is so in the words of the family, in their language, without explaining itself. Buttons, headings and empty lists use the words that every app uses: Add, Edit, Delete, Undo, Settings, “No items”. A button is a verb, a heading is a noun. No title at the top: the app shows the name.
- It is practical. A plain list that people really use beats a clever system: no points, prizes, levels or rules nobody asked for.
- It is calm. One primary button at most, colour only where it means something, tags only when they help to decide.
- It works when there is nothing yet and when there are a thousand rows (use limit, search or tabs).
- Everything people add can be changed and removed again. Ask with `confirm` only before something that is lost for good.
- Connect it to what is there already: people instead of names typed again, the calendar for what has a date.
- When people want something both together and each for themselves, make a shared and a private screen with the same name, and the same in a group for what only some of them share. In the app they are one place with a switch between who sees it. They are still programs of their own with tables of their own: a change to one leaves the others as they are, so change all of them if it is good for all. If people want to see all of it at once, such as everything they have to do, the private one says `const everything = "My tasks"`, which is the name of its tab. That tab comes first, and the program finds all of them in `everywhere`, its own first: `{ at, audience, name, sql }`, where name says who sees it, such as "Everyone at home". So ``everywhere.flatMap(place => place.sql`select …`.map(row => ({ ...row, place })))`` is everything there is. It can only read there. To change something, use `act("tick", { id }, { at: row.place.at })`, which runs the action of the screen that has it, as if someone had pressed it there. In a form, an option of a choice can have `at` as well, so that people choose where it is saved: `{ value: list.id, label: list.name, at: list.place.at }`. Hand over ids and what comes from there. If it is anything else, people are asked before the others see it. In every other screen `everywhere` is only its own data, so the same code works for all of them.
- People can share a page with other homes. Everyone there sees what it shows, and a new version that reads other tables only after someone has shared it again. So do not show more than the page needs, and leave out events in the calendars of other homes (`calendars.content->>'type' = 'shared'`) unless it is about them.

## Changing the rest of the app
A program does not need a page of its own. Leave out `view` when something belongs to what the app shows already, or happens in the background.

`adds` puts something into the pages of the app. Each function gets the thing people are looking at and returns parts like `view` does, or nothing if there is nothing to say. Its actions are those of the program.

```js
const adds = {
    "calendar.event"(event) {
        const people = sql`select id as value, name as label from entities join people using (id) where at_home order by name`;
        const [drive] = sql`select who from drives where id = ${event.id}`;
        return [fields([field("who", "Driver", { kind: "choice", options: people, value: drive?.who, optional: true })], act("drive", { id: event.id }))];
    },
};
const actions = {
    drive({ id, who }) { sql`insert into drives (id, who) values (${id}, ${who || null}) on conflict (id) do update set who = excluded.who`; },
};
const rules = {
    when: ["drives", "events"],
    run() {
        sql`delete from links where relation = 'drives to' and not exists (select 1 from drives where id = to_id and who = from_id)`;
        sql`insert into links (from_id, relation, to_id) select who, 'drives to', id from drives where who is not null on conflict do nothing`;
    },
};
```

Where it can add something:
{spots}
- A whole page, by its id. What you return stands beside it. The pages are {pages}.

The thing has `id`, `name`, `kind`, `day` and `place`, which is "home", or "private" for what only those who have the program can see. Keep what people enter in a table whose id refers to entities, so that it goes when the thing goes. A shared program is only asked about things in home, because it must not know of anything private. For things that are private or in a group, make one there as well.

`const replaces = "weather";` makes `view` stand in for that page. The page people know comes back when the program is removed or breaks. Prefer `adds` when only something is missing. For everyone, only the owner of the home can do this.

`rules` puts something right in the background, whether or not someone has the app open: `when` lists tables, and it runs whenever one of them changes; `every: "minute" | "hour" | "day"` is for what depends on the time, and a day begins at midnight at home. `run` says how things should be, not what to do about one change: it has to find by itself what is not right yet, and change nothing when all is well. The hub runs it twice to check that. If it has changed something, it can return what in a few words, such as “Rescheduled a missed task: Bins”, which people see on the page Activity. `me` is null in a shared rule. A rule can use devices, but not `use`, and neither can `glance` or `calendar`: it needs someone who looks. What is about the world outside of this home needs a schedule instead.

If something depends on what the words of many things mean, such as whether a task can wait, do not keep lists of words. `const can_wait = judgment({ title: "Checked which tasks can wait", question: "These are tasks in a household. Can they wait for a week?", answers: { yes: "Nothing happens if it is a week late.", no: "Someone would miss it." } })` has an AI answer that once for each of them. In `run` of a rule with "judgments" in `when`, call `can_wait.ask(names)` with all of them, every time. Everywhere, `can_wait.of(name)` is "yes" or "no", and undefined until there is an answer, which can be never in a home without an AI, so always say what happens then. People read `title` on the page Activity.

When a program breaks later, the hub goes back to the version before and tells whoever made it. People can undo every change under Settings > Customize.

To pin, hide or rename pages, use the actions app.pages and app.change. That needs no program.
