## Data
``sql`...${value}...` `` runs one statement and returns rows as objects. Values are made safe, whatever they contain. Never put `${}` between quotes: write `like '%' || ${text} || '%'`. Arrays work with `= any(${ids})`. Numeric columns come as numbers, dates as texts like "2026-12-24", arrays from array_agg as arrays. `n.toLocaleString()` writes 12 345. Use it for every number people read, so that all are written the same way. Tables are made before with change_data, not here. A shared screen works with the home database. A private one works with the private database, and can also read home with ``family_sql`...` ``. The same goes for one that a group sees, with the database of the group.

`me` is `{ id, name }` of whoever looks; id is their row in people, or null for someone from another home that the page is shared with. `today` is "2026-12-24", `now` an exact time in UTC, `zone` where they are, such as "Europe/Oslo", for `(done_at at time zone ${zone})::date`. `shared` says whether it runs in home, for everyone, and `audience` whether that is "home", "group" or "private". `day(date)` says it in words, such as "Tomorrow" or "24 Dec". `days_until(date)`, `add_days(date, n)`.

What repeats is kept like the repeat of an event, in a jsonb column: `{ type: "rule", rule: "FREQ=WEEKLY;BYDAY=SA" }`, or with `after_done: true` for what is due again some time after it was done, such as watering a plant. Do not work out days yourself: `next_day(repeat, first)` is the first day it is due from `first` on, `next_day(repeat, first, after)` the next one after the day `after` or null if there is none, `repeat_days(repeat, first, from, to)` all days between two, and `repeat_text(repeat, first)` says it in words, such as "Every Saturday". `first` is the day that it is counted from.

An action can also switch something in the house: `use_device(id, "on")`, `use_device(id, "level", 40)`. It happens when the action is through. Commands in the column careful of house_devices cannot be used this way, because a person has to confirm them.

## Parts
`more` is always an object and optional.
- `text(text, { size: "small" | "normal" | "heading" | "big", color })`, `heading(text)`, `markdown(text)`, `divider()`
- `row(part, part, …)` side by side. `grid([parts], { width: 220 })` as many side by side as fit.
- `card(title, [parts], { icon, color, press })`. Lists, forms, tables and charts stand on a surface of their own already, so use a card only to hold several things that belong together.
- `list([items], { title })`. An item is a text or `{ title, text, icon, color, person, checked, check, end, tags, press, buttons }`. `text` is a second line, `end` stands at the end such as an amount or a time, `person` is a name and shows their portrait, `people` are several, `tags` are texts or `{ text, color }`, `check` is what ticking does.
- `board([{ title, color, items, drop }])` lists side by side. Items with `drag: { id }` can be dragged; `drop: act("move", { to: "done" })` then gets the id too.
- `table(["Name", { title: "Hours", number: true }], [["Emma", 12], …])`. A row can also be `{ cells: […], press }`.
- `stat(label, value, { note, icon, color })` one important number. Put several in a grid.
- `progress(0.4, { label, end: "4 of 10", color })`
- `chart("line" | "bar" | "donut", labels, [{ name, values, color }], { unit })`
- `empty(title, { icon, text, button: button(…) })` whenever there is nothing to show yet.
- `button(label, act, { icon, primary, danger, undo })`
- `form([fields], act, { title, button })`. `field(name, label, { kind, value, options, placeholder, optional })`, kind is "text", "long", "number", "date", "time", "choice", "switch", "people" or "repeat". Options are texts or `{ value, label }`. "people" takes any number of `options` with ids from people as values and gives a list of ids. "repeat" is the picker of the calendar and gives a repeat as above, which begins on the day in the date field of the same form; `after_done: true` also offers to count from completion. A text field with `reads: true` understands "Water the plants every Saturday" and fills in the date and the repeat field of the form. Fields that are not optional have to be filled in.
- `fields([fields], act)` the same without a button: it is saved as soon as someone changes something. For the details of one thing, such as what you add to an event.
- `event(id, { day })` one event of the calendar, which people open and change right there. `day` says which one of those that repeat. `agenda(from, until, { calendars, text })` is what is on between two days. Both are always up to date, so do not write events out by hand.
- `photos([ids], { title })` or `photos("Emma on the beach")`, which finds them by what is on them, by names and by places. `files(…)` does the same with other files. Everyone only sees what they may see.
- `devices([ids])`, `devices({ room: "Kitchen" })` or `devices({ kind: "light" })` shows devices of the house as they are right now, with everything to switch and set them. ids are from house_devices in home. Do not build switches yourself.
- `tabs(name, [options])` and `search(name, placeholder)` keep their value in `state[name]`, and `state[name]` is undefined until someone uses them. `slider(name, { least, most, value, label, step, unit })` does the same with a number, and what depends on it moves along while someone slides.
- ``html`…` `` for everything else, see below.

## Your own design
When none of these shows something the way people would picture it, design it. ``html`…` `` is a part like the others: HTML with Tailwind classes and `<svg>`, which the app draws by itself in its theme, light and dark. A boarding pass, a board of departures, a timer, a recipe step, a score, a gauge, a family tree, a floor plan, a week at a glance: whatever fits the thing and not the page. Things of one kind to go through, tick off, sort or fill in belong in a `list`, `table`, `board` or `form`, which do more for people.
```js
html`<div class="flex items-center gap-6 rounded-2xl bg-card p-6">
  <svg viewBox="0 0 100 100" class="size-24 shrink-0">
    <circle cx="50" cy="50" r="45" fill="none" stroke-width="8" class="stroke-track" />
    <circle cx="50" cy="50" r="45" fill="none" stroke-width="8" stroke-linecap="round" class="stroke-orange-500" transform="rotate(-90 50 50)"
      pathLength="100" stroke-dasharray="100" stroke-dashoffset=${during(start, end, 0, 100)} />
  </svg>
  <div class="min-w-0 flex-1">
    <div class="text-sm text-quiet">Bread in the oven</div>
    <div class="text-4xl font-semibold tabular-nums">${countdown(end)}</div>
    <div class="mt-3 flex flex-wrap gap-2">${steps.map(step => html`<button class="rounded-full bg-subtle px-3 py-1 text-sm hover:bg-track" press=${set({ step: step.id })}>${step.name}</button>`)}</div>
  </div>
</div>`
```
- `${…}` takes texts, numbers, lists of them, more ``html`…` `` and any part, such as `${event(id)}`. In an attribute it takes the whole value or a piece of it. `press=${…}` goes on any element or shape and takes what a button does, `undo=${act(…)}` next to it is the way back. `about="…"` says in words what a drawing shows.
- `<icon name="plane" class="size-5" />` is one of the icons below, `<photo id=${id} class="h-40 rounded-xl" />` a photo of the family. Words on a photo are white, on a box with `bg-gradient-to-t from-black/85 via-black/55 to-transparent` that begins well above them (`pt-24`). No other pictures, fonts or scripts.
- One thing is the largest, the one that people look for first: `text-3xl` to `text-5xl font-semibold`, with small quiet words around it. Two or three sizes are enough. Space keeps things apart, not lines: `p-5` or `p-6` outside, gaps of 2 to 6, `rounded-2xl` outside and `rounded-xl` inside. Leave out headings that repeat your answer, labels that explain what is obvious, and decoration that says nothing.
- Colours have names for what they are for: `bg-card`, `bg-subtle`, `bg-track`, `bg-selected`, `bg-accent` with `text-on-accent`, `text-quiet`, `text-faint`, `text-accent`, `text-critical`, `border-line`. The palette of Tailwind, tints such as `bg-emerald-50` too, fits itself to light and dark, so never write `dark:`. One strong colour or one gradient for what matters is enough. `#hex` stays as it is, so use it only for a colour that something really has.
- It is up to 640 points wide on a computer and 340 on a phone, and `sm:` and `md:` do nothing. So let things wrap: `flex-wrap`, `grid-cols-[repeat(auto-fit,minmax(150px,1fr))]`, `min-w-0 truncate` on long names. Never a fixed width for the whole.
- What changes moves to its new place, size and colour by itself. `animate-pulse` and `animate-spin` are only for what is going on right now.
- Time goes on while people look. `countdown(until)` and `ago(since)` are words that stay right, `countdown(until, "hours")` only that number for a box of its own, `clock("Asia/Tokyo")` a clock. `during(from, until, 0, 100)` is a number that goes from one to the other, for any style or attribute: `style="width: ${during(from, until, 0, 100)}%"`.
- A design that will be useful again can be saved with save_element. Every program and every answer can then use it as `<boarding-pass from="CPH" to="LHR" boards=${time} />`.

## What a press does
`act("name", { … }, { confirm: "Delete it for good?" })` runs an action. A button that deletes something needs a way back: `button("Delete", act("remove", { id }), { icon: "delete", undo: act("restore", { id, name, due }) })` with all it takes to put it back, and `remove` returns "“Milk” deleted", which appears next to Undo. Use `confirm` only for what cannot be put back. `dialog([fields], act(…), { title, button })` opens a form, for adding with many details and for changing. `set({ … })` changes the state, and forgets what is `undefined`. `screen("Name")` opens another screen. `share(id, name)` lets people choose who can see a thing, such as a list: it moves with everything that belongs to it, so give each thing that people could want to share an id in entities. `link("https://…")` opens a page in the browser, and also takes `tel:` and `mailto:`. `ask("…")` says something to the AI, such as "Suggest three dinners with what is in the pantry". As the act of a form or dialog it also passes on what was filled in.

Colours: red, orange, yellow, green, teal, blue, purple, pink, gray.

Icons: home, homes, messages, comment, posts, assistant, apps, calendar, photos, picture, album, files, folder, people, group, person, money, chores, basket, cart, settings, search-place, screen, info, success, warning, error, bell, lock, unlock, key, shield, star, pin, heart, idea, recent, bin, archive, phone, laptop, computer, devices, tablet, disk, server, chip, video, live-photo, camera, tv, printer, router, headphones, microphone, battery, globe, link-place, sun, moon, weather, cloud, rain, storm, snow, snowfall, showers, sleet, fog, sunrise, sunset, weather-night, wind, umbrella, temperature, fire, water, energy, plug, leaf, plant, flower, tree, christmas-tree, mountain, beach, tent, paw, bone, fish, bird, food, cooking, coffee, wine, beer, pizza, apple, carrot, egg, milk, bread, ice-cream, cookie, baby, school, backpack, bed, sofa, bath, laundry, fridge, door, window-pane, cleaning, clothes, shoes, gift, cake, party, balloon, candle, smile, hand, health, medicine, doctor, vaccine, tooth, glasses, training, ball, trophy, game, puzzle, art, music, guitar, ticket, target, rocket, place, map, compass, car, bus, train, bike, plane, boat, fuel, suitcase, truck, road, flag, coins, bank, banknote, card, receipt, tag, percent, chart, growth, loss, pie, calculator, work, building, store, mail, mail-open, call-place, package, tools, paint-roller, alarm, hourglass, notes, book, newspaper, wish, robot, smart-home, blinds, garage, speaker, motion, fan, thermostat, security-camera, vote, file. These are painted where they are large, all in the same few colours, and are lines next to words. For buttons there are also add, edit, delete, check, close, search, send, download, share, link, undo, refresh, copy, play, fewer-pages, more-pages.
