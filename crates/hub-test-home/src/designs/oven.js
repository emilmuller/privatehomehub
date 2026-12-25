function view(state) {
    const start = new Date(new Date("NOW").getTime() - 9 * 60000), end = new Date(start.getTime() + 35 * 60000);
    const steps = [
        ["Steam", "Pour water into the hot tray"], ["Turn", "Turn the loaf after 20 minutes"], ["Check", "It sounds hollow when it's done"],
    ];
    const step = state.step ?? 1;
    return html`<div class="flex flex-wrap items-center gap-7 rounded-2xl bg-card p-6">
        <div class="relative size-32 shrink-0">
            <svg viewBox="0 0 100 100" class="size-full">
                <circle cx="50" cy="50" r="45" fill="none" stroke-width="7" class="stroke-track" />
                <circle cx="50" cy="50" r="45" fill="none" stroke-width="7" stroke-linecap="round" class="stroke-orange-500" transform="rotate(-90 50 50)"
                    pathLength="100" stroke-dasharray="100" stroke-dashoffset=${during(start, end, 0, 100)} />
            </svg>
            <div class="absolute inset-0 flex flex-col items-center justify-center">
                <div class="text-3xl font-semibold tabular-nums">${countdown(end)}</div>
                <div class="text-xs text-quiet">left</div>
            </div>
        </div>
        <div class="min-w-[220px] flex-1">
            <div class="text-lg font-semibold">Sourdough</div>
            <div class="text-sm text-quiet">230 degrees, bottom shelf</div>
            <div class="mt-4 flex flex-col gap-1">${steps.map(([name, text], index) => html`
                <button class="flex items-center gap-3 rounded-xl px-3 py-2 text-left ${index === step ? "bg-selected" : "hover:bg-subtle"}" press=${set({ step: index })}>
                    <span class="flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-semibold ${index < step ? "bg-emerald-500 text-white" : index === step ? "bg-accent text-on-accent" : "bg-track text-quiet"}">${index < step ? html`<icon name="check" class="size-3.5" />` : index + 1}</span>
                    <span class="min-w-0"><b class="font-semibold">${name}</b> <span class="text-quiet">${text}</span></span>
                </button>`)}</div>
        </div>
    </div>`;
}
