// A week of something that somebody wants to keep up, such as reading. It has its own days in the database, so pressing
// one ticks it off wherever the week is shown.
const example = { habit: "Reading", who: me?.id };

function draw({ habit, who }) {
    const [person] = sql`select name from entities where id = ${who}`;
    const rows = sql`
        select day::text as day from habit_days
        where habit = ${habit} and person = ${who} and day > ${today}::date - 400`;
    const done = new Set(rows.map(row => row.day));
    let streak = 0;
    for (let at = done.has(today) ? today : add_days(today, -1); done.has(at); at = add_days(at, -1)) streak += 1;

    const weekday = (new Date(`${today}T00:00:00Z`).getUTCDay() + 6) % 7;
    const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map((name, n) => ({ name, at: add_days(today, n - weekday) }));
    const circle = at => {
        const size = "aspect-square w-full max-w-11 rounded-full";
        if (done.has(at)) return html`<div class=${[size, "grid place-items-center bg-orange-500 text-white"]}><icon name="check" class="size-5" /></div>`;
        return html`<div class=${[size, at < today ? "bg-subtle" : "border-2", at === today && "border-orange-500"]}></div>`;
    };
    return html`<div class="mx-auto max-w-md rounded-2xl bg-card p-6">
        <div class="flex items-center justify-between gap-4">
            <div class="min-w-0">
                <div class="text-sm text-quiet">${person?.name.split(" ")[0]}</div>
                <div class="text-2xl font-semibold">${habit}</div>
            </div>
            <div class="flex shrink-0 items-center gap-2">
                <icon name="fire" class="size-9" />
                <div>
                    <div class="text-3xl font-semibold leading-none">${streak}</div>
                    <div class="mt-1 text-xs text-quiet">${streak === 1 ? "day" : "days"} in a row</div>
                </div>
            </div>
        </div>
        <div class="mt-6 grid grid-cols-7 gap-2">
            ${days.map(({ name, at }) => html`<button class="flex flex-col items-center gap-2" about=${`${name}, ${done.has(at) ? "done" : "not done"}`}
                press=${at <= today && act("tick", { habit, who, day: at })}>
                ${circle(at)}
                <div class=${["text-xs", at === today ? "font-semibold" : "text-quiet"]}>${name}</div>
            </button>`)}
        </div>
    </div>`;
}

const actions = {
    tick({ habit, who, day }) {
        const [done] = sql`delete from habit_days where habit = ${habit} and person = ${who} and day = ${day} returning day`;
        if (!done) sql`insert into habit_days (habit, person, day) values (${habit}, ${who}, ${day})`;
    },
};
