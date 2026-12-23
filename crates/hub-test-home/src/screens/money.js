function view(state) {
    const months = sql`
        select to_char(month, 'Mon') as name, sum(amount)::float as spent from spending
        group by month order by month`;
    const kinds = sql`
        select kind, sum(amount)::float as spent from spending
        where month = (select max(month) from spending) group by kind order by 2 desc`;
    const split = sql`
        select kind, array_agg(amount::float order by month) as spent from spending
        where kind in ('Food', 'Fun', 'Travel') group by kind order by kind`;
    const last = months.at(-1).spent, before = months.at(-2).spent;
    const change = Math.round((last / before - 1) * 100);
    const names = months.map(m => m.name);
    return [
        tabs("look", ["Overview", "Over time"]),
        grid([
            stat("This month", `${last.toLocaleString("en")} kr`, { note: `${change > 0 ? "+" : ""}${change}% since last month`, icon: "wallet" }),
            stat("Saved this year", `${(18400).toLocaleString("en")} kr`, { note: `Goal: ${(24000).toLocaleString("en")} kr`, icon: "piggy-bank", color: "green" }),
            stat("Biggest part", kinds[0].kind, { note: `${kinds[0].spent.toLocaleString("en")} kr`, icon: "chart-pie", color: "purple" }),
        ]),
        ...(state.look === "Over time"
            ? [
                chart("line", names, [{ name: "Spent", values: months.map(m => m.spent) }], { unit: "kr" }),
                chart("bar", names, split.map(s => ({ name: s.kind, values: s.spent })), { unit: "kr" }),
            ]
            : [
                heading("Where it went"),
                chart("donut", kinds.map(k => k.kind), [{ name: "Spent", values: kinds.map(k => k.spent) }], { unit: "kr" }),
                table(["What", "Share", { title: "Spent", number: true }],
                    kinds.map(k => [k.kind, `${Math.round(k.spent / last * 100)}%`, `${k.spent.toLocaleString("en")} kr`])),
            ]),
    ];
}
const actions = {};
function glance() {
    const [{ spent }] = sql`select sum(amount)::float as spent from spending where month = (select max(month) from spending)`;
    return { big: `${spent.toLocaleString("en")} kr`, small: "Spent this month" };
}
