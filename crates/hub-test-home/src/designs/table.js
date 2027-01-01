function view(state) {
    const names = sql`select split_part(e.name, ' ', 1) as name from people p join entities e using (id) where p.at_home order by p.birthday nulls last limit 6`.map(p => p.name);
    const seats = state.seats ?? names;
    const colors = ["rose", "sky", "amber", "emerald", "violet", "orange"];
    const pick = index => state.first === undefined
        ? set({ first: index })
        : set({ first: undefined, seats: seats.map((name, at) => at === index ? seats[state.first] : at === state.first ? seats[index] : name) });
    const spot = index => [150 + 104 * Math.cos((index / seats.length - 0.25) * 2 * Math.PI), 110 + 78 * Math.sin((index / seats.length - 0.25) * 2 * Math.PI)];
    return html`<div class="rounded-2xl bg-card p-5">
        <svg viewBox="0 0 300 220" class="mx-auto w-full max-w-[460px]" about="Who sits where at the table">
            <ellipse cx="150" cy="110" rx="76" ry="50" class="fill-amber-100 stroke-amber-300" stroke-width="1.5" />
            <text x="150" y="114" text-anchor="middle" font-size="12" class="fill-quiet">Christmas dinner</text>
            ${names.map((name, index) => {
                const seat = seats.indexOf(name), [x, y] = spot(seat), color = colors[index % colors.length];
                return html`<g transform="translate(${x.toFixed(1)} ${y.toFixed(1)})" press=${pick(seat)} about=${name}>
                    <circle r=${state.first === seat ? 25 : 22} class="fill-${color}-500" />
                    <text y="4" text-anchor="middle" font-size="11" font-weight="600" fill="white">${name}</text>
                </g>`;
            })}
        </svg>
        <div class="text-center text-sm text-quiet">${state.first === undefined ? "Select two people to swap their seats" : `Select who swaps with ${seats[state.first]}`}</div>
    </div>`;
}
