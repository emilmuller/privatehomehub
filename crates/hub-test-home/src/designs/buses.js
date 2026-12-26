function view() {
    const at = minutes => new Date(new Date("NOW").getTime() + minutes * 60000);
    const buses = [
        ["31", "Fornebu", 4, "bg-red-600", "On time"], ["21", "Tjuvholmen", 7, "bg-red-600", "2 min late"],
        ["5", "Vestli", 9, "bg-orange-500", "On time"], ["31", "Snarøya", 14, "bg-red-600", "On time"],
    ];
    return html`<div class="rounded-2xl bg-card p-2">
        <div class="flex items-center justify-between px-4 pb-2 pt-3">
            <div class="flex items-center gap-2"><icon name="bus" class="size-5" /><span class="font-semibold">Torshov</span></div>
            <div class="text-sm text-quiet">${clock()}</div>
        </div>
        ${buses.map(([line, to, minutes, color, state], index) => html`<div class="flex items-center gap-4 rounded-xl px-4 py-3 ${index === 0 && "bg-subtle"}">
            <span class="flex h-8 w-11 shrink-0 items-center justify-center rounded-lg text-base font-bold text-white ${color}">${line}</span>
            <div class="min-w-0 flex-1">
                <div class="truncate font-medium">${to}</div>
                <div class="text-xs ${state === "On time" ? "text-emerald-600" : "text-amber-600"}">${state}</div>
            </div>
            <div class="shrink-0 text-xl font-semibold">${countdown(at(minutes), "rough")}</div>
        </div>`)}
    </div>`;
}
