Saves something you designed with html as an element with a tag of its own, so that it looks and works the same wherever it is used: in your answers, on screens and in what screens add to pages. Changing it later changes it everywhere. Save a design when it will come up again, such as how a trip, a match, a recipe or a child's week looks in this home, and use the ones that exist before you design another one. People see all of them in Settings, Customize, and can delete them there.

The code is a function that draws what it is given, and an example of that:
    function draw({ from, to, boards, press }, state) {
        return html`<div class="flex items-center justify-between rounded-2xl bg-card p-5" press=${press}>
            <div class="text-3xl font-semibold">${from}</div> … <div class="text-sm text-quiet">${countdown(boards)}</div>
        </div>`;
    }
    const example = { from: "CPH", to: "LHR", boards: `${add_days(today, 1)}T09:40` };
Give it names for what a thing is and not for how it looks, let it work when something is missing or long, and write the example with made-up data. `children` is what stands between its tags.

It can bring its own data and actions. Then `<water-today goal=${8} />` is all that an answer or a screen has to write, it is always up to date, and it works wherever it stands:
    function draw({ goal = 8 }) {
        const [{ n }] = sql`select count(*)::int as n from glasses where person = ${me?.id} and day = ${today}`;
        return html`<button class="flex gap-1 rounded-2xl bg-card p-5" press=${act("drink")} undo=${act("spill")}>…</button>`;
    }
    const actions = {
        drink() { sql`insert into glasses (person, day) values (${me.id}, ${today})`; },
        spill() { … },
    };
    const example = { goal: 8 };
Data, actions, `me` and what a press does are the same as on a screen, and `sql` works with the database of its place. Drawing changes nothing, only actions do. Make the tables with change_data first, and try every action once with `trials`. If it can be handed what is private and saves where others see it, people are asked before each press, so let it take the id of a thing and look up the rest itself.

`set`, `tabs`, `search` and `slider` remember for each copy by itself. In a list, tell the copies apart with `key=${trip.id}`. What someone chooses for the program around it, such as a number of stars, goes under the `name` that it was given: `set({ [name]: 4 })`, and the program finds it in `state[name]`.
