const FOR_ONE = [["Flour", 60, "g"], ["Milk", 150, "ml"], ["Eggs", 0.75, ""], ["Butter", 10, "g"], ["Blueberries", 40, "g"]];

function needed(state) {
    const people = state.people ?? 8, has = state.has ?? {};
    return FOR_ONE.map(([name, amount, unit]) => {
        const all = unit ? Math.ceil(amount * people / 50) * 50 : Math.ceil(amount * people);
        return { name, amount: `${all.toLocaleString()} ${unit}`.trim(), has: !!has[name] };
    });
}

function view(state) {
    const all = needed(state), missing = all.filter(one => !one.has);
    const list = use("to_dos.lists").find(list => list.name === "Shopping");
    const names = missing.map(one => `${one.name.toLowerCase()} (${one.amount})`).join(", ");
    return html`<div class="rounded-2xl bg-card p-6">
        <div class="flex items-end justify-between gap-4">
            <div><div class="text-sm text-quiet">Still to buy</div><div class="text-4xl font-semibold">${missing.length} of ${all.length}</div></div>
            <div class="w-56">${slider("people", { label: "Pancakes for", least: 1, most: 16, value: state.people ?? 8, unit: "people" })}</div>
        </div>
        <div class="mt-5">
            ${ticks(all, state.has ?? {})}
        </div>
        <div class="mt-5 flex flex-wrap gap-2">
            ${button(`Add ${missing.length} to ${list.name}`, act("buy", { list: list.id, items: missing.map(one => `${one.name}, ${one.amount}`) }), { primary: true })}
            ${button("Ask Alice to buy them", use("send_message", { to: "Alice", text: `Can you buy ${names} for the pancakes on Sunday?` }, "Ask Alice to go shopping"))}
            ${button("Copy", copy(missing.map(one => `${one.name}, ${one.amount}`).join("\n")), { icon: "copy" })}
        </div>
    </div>`;
}

const ticks = (all, has) => list(all.map(one => ({
    title: one.name, end: one.amount, checked: one.has, check: set({ has: { ...has, [one.name]: !one.has } }),
})));

const actions = {
    buy({ list, items }) {
        for (const name of items) use("to_dos.add", { list, name }, "Add what is missing");
        return `Added ${items.length} items`;
    },
};
