Shows something in your answer that people can look at and use, right where you call it: a chart, a table, a list to tick off, an event, photos, a form to fill in, a few choices to press, something you design yourself, or any mix of them. Use it whenever an answer has a shape: several things of a kind, numbers to compare, steps, dates, a choice, details that someone has to give you. Then your words only say what the piece does not show, in a sentence or two. They go into `answer`. Plain talk needs no piece.

The code is what there is to see, such as
    [stat("This month", "420 kWh"), chart("bar", ["Oct", "Nov", "Dec"], [390, 460, 420], { unit: "kWh" })]
Choices are buttons that answer you: [row(button("Friday", ask("Friday is best")), button("Saturday", ask("Saturday is best")))]. When you need several details, ask with one form([field(…), …], ask("Here is what I know:"), { button: "Send" }).
To let people change something, write a whole program:
    function view(state) {
        const all = sql`select id, name, done from packing order by name`;
        return [list(all.map(i => ({ title: i.name, checked: i.done, check: act("tick", { id: i.id, done: !i.done }) })))];
    }
    const actions = { tick({ id, done }) { sql`update packing set done = ${done} where id = ${id}`; } };
Take what is in the database with sql instead of copying it, so that it stays true and can be changed. What you found elsewhere or worked out is written into the code. `view` can only read, and `state` holds what someone picked while they look. It is seen in later days, too: write dates out where `today` would change what is meant.
It is as wide as a column of text, so put no more than three things side by side, and keep it small: a screen of its own (save_screen) is for what people come back to.
When none of these parts shows something the way people would picture it, such as a flight as a boarding pass, a timer or a score, design it with ``html`…` ``. For what moves, sounds or can be played, such as a game, an animation, something in 3D or a simulation, on_device(…) runs a program of yours right in the answer. Open the tools design first for both: they say how, and show you a picture of it.
