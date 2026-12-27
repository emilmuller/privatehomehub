Puts something into your answer that people use right there. Call it whenever something is left to do, decide, work out, keep track of or pass on once they have read your answer.

Build exactly the thing with which people do what comes next, not a picture of your answer. Before you call it, go through it in their place:
- What do they do first? That stands at the top, one press away, with everything in it. Nobody types or starts anything by hand.
- What would they have to work out, count or keep in mind? The code does it, and begins with what is known.
- What do they know better, want otherwise or only learn later, such as a no? They pick it there, and everything that depends on it follows.
- What has to happen later, and who has to hear of it? Set it up, or put the press for it there.
- Does every day, number, name and rule agree with what you found? Work it out again.
- Does something stand there twice, also in `answer`, or change nothing for them? Leave it out.

`code` is JavaScript: the parts to show as an array, or a program if anything in it changes:
    function view({ amount = 4, done = {} }) {
        return [
            slider("amount", { least: 1, most: 20, value: 4, label: "…" }),
            list(all.map(one => ({ title: one.name, end: `${one.each * amount} …`, checked: !!done[one.name], check: set({ done: { ...done, [one.name]: !done[one.name] } }) }))),
            button("…", use("…", { … }, "…"), { primary: true }),
        ];
    }
`view` gets the state: what people picked, ticked, filled in or set. It stays with your answer on all their devices, and you hear of it when they write again.

Parts (`{ … }` is optional):
- text(text, { size: "small" | "heading" | "big", color }), markdown(text), divider(), stat(label, value, { note, icon }), progress(0.4, { label, end }), chart("line" | "bar" | "donut", labels, [{ name, values }], { unit }), table(["Name", { title: "Hours", number: true }], [["Emma", 12], …])
- row(part, part), grid([parts]), card(title, [parts], { icon })
- list([{ title, text, end, icon, tags, checked, check, press, buttons }], { title }): `text` is a second line, `check` is what ticking does
- button(label, press, { icon, primary })
- message_to("Name", text, { phone, email, subject, send: text => use(…) }): a message for anyone, which people can change first. It opens as a text message, also if you know no number, or as an email. `send` is for a tool that reaches them.
- form([fields], press, { title, button }), and fields([fields], press) without a button, for what follows each change. field(name, label, { kind: "text" | "long" | "number" | "date" | "time" | "choice" | "switch", value, options, optional })
- tabs(name, [options]), slider(name, { least, most, value, step, label, unit }): what is picked is state[name]
- What is in the home, always up to date: event(id), agenda(from, until), photos([ids]), files([ids]), devices({ room })

What a press does. What was filled in goes along:
- set({ … }) changes the state.
- use("name", { … }, "What it does") does whatever you can do yourself: any of your tools, and any action that a tool lists. Open the tools that it belongs to before you write it. The hub asks people first where that is needed. In `view` it answers at once if it only looks something up.
- link("…") opens an address: https, or tel, mailto and sms. copy("…") puts a text on the clipboard.
- ask("…") says something to you, act("name", { … }) runs `const actions = { name(values, state) { … } }`, and open_thing("mail", id) opens something in the app.

``sql`select … where id = ${id}` `` reads the database. Take from there what is in it instead of copying it, so that it stays true. Only actions can change it.

You are not limited to these. When none is exactly what is needed, open the tools design: they describe all there is, and how you draw whatever you want with ``html`…` `` or write a program with on_device(…) that can do what any app can.
It is as wide as a column of text: at most three things side by side. It is read on later days too, so write dates out.
