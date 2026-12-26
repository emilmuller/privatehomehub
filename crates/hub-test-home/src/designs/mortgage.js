function view(state) {
    const owed = 2400000, years = state.years ?? 20, rate = (state.rate ?? 4.9) / 100;
    const monthly = (term) => owed * (rate / 12) / (1 - (1 + rate / 12) ** (-12 * term));
    const pays = monthly(years), interest = pays * 12 * years - owed;
    const left = year => owed * (1 + rate / 12) ** (12 * year) - pays * ((1 + rate / 12) ** (12 * year) - 1) / (rate / 12);
    const points = Array.from({ length: 41 }, (_, step) => {
        const year = years * step / 40;
        return `${(year / 30 * 300).toFixed(2)} ${(100 - Math.max(0, left(year)) / owed * 90).toFixed(2)}`;
    });
    const kr = number => `${Math.round(number).toLocaleString()} kr`;
    const legend = (color, name, sum) => html`<div class="flex items-center gap-2 text-sm">
        <span class="size-2.5 rounded-full ${color}"></span><span class="text-quiet">${name}</span><span class="font-medium">${kr(sum)}</span>
    </div>`;
    return html`<div class="rounded-2xl bg-card p-6">
        <div class="text-sm text-quiet">Every month</div>
        <div class="text-5xl font-semibold">${kr(pays)}</div>
        <svg viewBox="0 0 300 104" class="mt-5 w-full" about="What is left of the loan over ${years} years">
            <defs><linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="accent" stop-opacity="0.35" /><stop offset="1" stop-color="accent" stop-opacity="0" /></linearGradient></defs>
            ${[10, 20, 30].map(year => html`<line x1=${year * 10} x2=${year * 10} y1="4" y2="100" class="stroke-line" stroke-width="0.6" />`)}
            <path d="M${points.join(" L")} L${years * 10} 100 L0 100 Z" fill="url(#fade)" />
            <path d="M${points.join(" L")}" fill="none" class="stroke-accent" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
            <circle cx=${years * 10} cy="100" r="3.2" class="fill-accent" />
        </svg>
        <div class="flex justify-between text-xs text-faint"><span>Today</span><span>10 years</span><span>20 years</span><span>30 years</span></div>
        <div class="mt-5 flex h-2.5 gap-1">
            <div class="rounded-full bg-accent" style="width: ${owed / (owed + interest) * 100}%"></div>
            <div class="flex-1 rounded-full bg-rose-500"></div>
        </div>
        <div class="mt-2.5 flex flex-wrap gap-x-6 gap-y-1">${legend("bg-accent", "The loan", owed)}${legend("bg-rose-500", "Total interest", interest)}</div>
        <div class="mt-5 grid grid-cols-[repeat(auto-fit,minmax(220px,1fr))] gap-6">
            ${slider("years", { label: "Paid off in", least: 5, most: 30, value: years, unit: "years" })}
            ${slider("rate", { label: "Interest rate", least: 2, most: 8, step: 0.1, value: state.rate ?? 4.9, unit: "%" })}
        </div>
    </div>`;
}
