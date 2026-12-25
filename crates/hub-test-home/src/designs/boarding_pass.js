// A ticket for a flight. The plane is where the real one is, and until then the time left to board counts down.
function draw({ from, from_city, to, to_city, departs, arrives, boards, flight, gate, seat, who, press }) {
    const time = at => at.slice(11, 16);
    const fact = (label, value) => value && html`<div>
        <div class="text-xs text-white/70">${label}</div>
        <div class="text-lg font-semibold tabular-nums">${value}</div>
    </div>`;
    return html`<div class="overflow-hidden rounded-3xl bg-gradient-to-br from-sky-500 via-blue-600 to-indigo-700 text-white" press=${press}>
        <div class="p-6">
            <div class="flex items-center justify-between text-sm text-white/80"><span>${who}</span><span>${day(departs.slice(0, 10))}</span></div>
            <div class="mt-5 flex items-center gap-5">
                <div class="shrink-0">
                    <div class="text-5xl font-semibold">${from}</div>
                    <div class="mt-1 text-sm text-white/80">${from_city} ${time(departs)}</div>
                </div>
                <svg viewBox="0 0 200 60" class="min-w-0 flex-1" about="${from_city} to ${to_city}">
                    <path d="M8 52 Q100 -20 192 52" fill="none" stroke="white" stroke-opacity="0.35" stroke-width="2" stroke-dasharray="1 7" stroke-linecap="round" />
                    <path d="M8 52 Q100 -20 192 52" fill="none" stroke="white" stroke-width="2.5" stroke-linecap="round"
                        pathLength="100" stroke-dasharray="100" stroke-dashoffset=${during(departs, arrives, 100, 0)} />
                    <circle cx="8" cy="52" r="4" fill="white" /><circle cx="192" cy="52" r="4" fill="white" />
                    <g transform="translate(100 16) rotate(90)" fill="white"><path d="M0 -13 C2 -13 2.6 -9 2.6 -5 L13 2 L13 5 L2.6 2 L2 9 L5 12 L5 14 L0 12.5 L-5 14 L-5 12 L-2 9 L-2.6 2 L-13 5 L-13 2 L-2.6 -5 C-2.6 -9 -2 -13 0 -13 Z" /></g>
                </svg>
                <div class="shrink-0 text-right">
                    <div class="text-5xl font-semibold">${to}</div>
                    <div class="mt-1 text-sm text-white/80">${to_city} ${time(arrives)}</div>
                </div>
            </div>
        </div>
        <div class="flex flex-wrap items-center gap-x-8 gap-y-3 bg-black/15 px-6 py-4">
            ${fact("Flight", flight)}${fact("Gate", gate)}${fact("Seat", seat)}
            <div class="ml-auto text-right">
                <div class="text-xs text-white/70">Boarding in</div>
                <div class="text-2xl font-semibold tabular-nums">${countdown(boards)}</div>
            </div>
        </div>
    </div>`;
}
const example = {
    from: "OSL", from_city: "Oslo", to: "LIS", to_city: "Lisbon", who: "Alice and Bob", flight: "TP 761", gate: "D7", seat: "14A, 14B",
    boards: `${add_days(today, 1)}T09:40`, departs: `${add_days(today, 1)}T10:20`, arrives: `${add_days(today, 1)}T13:35`,
};
