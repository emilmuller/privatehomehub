Saves something you designed with html as an element with a tag of its own, so that it looks the same wherever it is used: in your answers, on screens and in what screens add to pages. Changing it later changes it everywhere. Save a design when it will come up again, such as how a trip, a match, a recipe or a child's week looks in this home, and use the ones that exist before you design another one. People see all of them in Settings, Customize, and can delete them there.

The code is a function that draws what it is given, and an example of that:
    function draw({ from, to, boards, press }, state) {
        return html`<div class="flex items-center justify-between rounded-2xl bg-card p-5" press=${press}>
            <div class="text-3xl font-semibold">${from}</div> … <div class="text-sm text-quiet">${countdown(boards)}</div>
        </div>`;
    }
    const example = { from: "CPH", to: "LHR", boards: `${add_days(today, 1)}T09:40` };
Give it names for what a thing is and not for how it looks, let it work when something is missing or long, and write the example with made-up data. `children` is what stands between its tags. An element has no sql, no actions and no `me`: the program that uses it hands over what it shows and what a press does, and `set` is the only thing it can do by itself.
