## Data
``sql`...${value}...` `` runs one statement and returns rows as objects. Values are made safe, whatever they contain. Never put `${}` between quotes: write `like '%' || ${text} || '%'`. Arrays work with `= any(${ids})`. Numeric columns come as numbers, dates as texts like "2026-12-24", arrays from array_agg as arrays. `n.toLocaleString()` writes 12 345. Use it for every number people read, so that all are written the same way. Tables are made before with change_data, not here. A shared screen works with the home database. A private one works with the private database, and can also read home with ``family_sql`...` ``. The same goes for one that a group sees, with the database of the group.

`me` is `{ id, name }` of whoever looks; id is their row in people, or null for someone from another home that the page is shared with. `today` is "2026-12-24", `now` an exact time in UTC. `shared` says whether it runs in home, for everyone, and `audience` whether that is "home", "group" or "private". `day(date)` says it in words, such as "Tomorrow" or "24 Dec". `days_until(date)`, `add_days(date, n)`.

An action can also switch something in the house: `use_device(id, "on")`, `use_device(id, "level", 40)`. It happens when the action is through. Commands in the column careful of house_devices cannot be used this way, because a person has to confirm them.

## Parts
`more` is always an object and optional.
- `text(text, { size: "small" | "normal" | "heading" | "big", color })`, `heading(text)`, `markdown(text)`, `divider()`
- `row(part, part, …)` side by side. `grid([parts], { width: 220 })` as many side by side as fit.
- `card(title, [parts], { icon, color, press })`. Lists, forms, tables and charts stand on a surface of their own already, so use a card only to hold several things that belong together.
- `list([items], { title })`. An item is a text or `{ title, text, icon, color, person, checked, check, end, tags, press, buttons }`. `text` is a second line, `end` stands at the end such as an amount or a time, `person` is a name and shows their portrait, `tags` are texts or `{ text, color }`, `check` is what ticking does.
- `board([{ title, color, items, drop }])` lists side by side. Items with `drag: { id }` can be dragged; `drop: act("move", { to: "done" })` then gets the id too.
- `table(["Name", { title: "Hours", number: true }], [["Emma", 12], …])`. A row can also be `{ cells: […], press }`.
- `stat(label, value, { note, icon, color })` one important number. Put several in a grid.
- `progress(0.4, { label, end: "4 of 10", color })`
- `chart("line" | "bar" | "donut", labels, [{ name, values, color }], { unit })`
- `empty(title, { icon, text, button: button(…) })` whenever there is nothing to show yet.
- `button(label, act, { icon, primary, danger })`
- `form([fields], act, { title, button })`. `field(name, label, { kind, value, options, placeholder, optional })`, kind is "text", "long", "number", "date", "time", "choice" or "switch". Options are texts or `{ value, label }`. Fields that are not optional have to be filled in.
- `fields([fields], act)` the same without a button: it is saved as soon as someone changes something. For the details of one thing, such as what you add to an event.
- `event(id, { day })` one event of the calendar, which people open and change right there. `day` says which one of those that repeat. `agenda(from, until, { calendars, text })` is what is on between two days. Both are always up to date, so do not write events out by hand.
- `photos([ids], { title })` or `photos("Emma on the beach")`, which finds them by what is on them, by names and by places. `files(…)` does the same with other files. Everyone only sees what they may see.
- `devices([ids])`, `devices({ room: "Kitchen" })` or `devices({ kind: "light" })` shows devices of the house as they are right now, with everything to switch and set them. ids are from house_devices in home. Do not build switches yourself.
- `drawing("<svg viewBox=…>…</svg>", "what it shows")` for what no other part can show, such as a floor plan or who sits where. Use `currentColor` for lines and text, so that it can be read by day and by night. No scripts, styles from elsewhere or links to pictures.
- `tabs(name, [options])` and `search(name, placeholder)` keep their value in `state[name]`, and `state[name]` is undefined until someone uses them.

## What a press does
`act("name", { … }, { confirm: "Delete it for good?" })` runs an action. `dialog([fields], act(…), { title, button })` opens a form, for adding with many details and for changing. `set({ … })` changes the state. `screen("Name")` opens another screen. `share(id, name)` lets people choose who can see a thing, such as a list: it moves with everything that belongs to it, so give each thing that people could want to share an id in entities. `ask("…")` says something to the AI, such as "Suggest three dinners with what is in the pantry". As the act of a form or dialog it also passes on what was filled in.

Colours: red, orange, yellow, green, teal, blue, purple, pink, gray.

Icons: home, homes, messages, comment, posts, assistant, apps, calendar, photos, picture, album, files, folder, people, group, person, money, chores, basket, cart, settings, search-place, screen, info, success, warning, error, bell, lock, unlock, key, shield, star, pin, heart, idea, recent, bin, archive, phone, laptop, computer, devices, tablet, disk, server, chip, video, live-photo, camera, tv, printer, router, headphones, microphone, battery, globe, link-place, sun, moon, weather, cloud, rain, storm, snow, snowfall, showers, sleet, fog, sunrise, sunset, weather-night, wind, umbrella, temperature, fire, water, energy, plug, leaf, plant, flower, tree, christmas-tree, mountain, beach, tent, paw, bone, fish, bird, food, cooking, coffee, wine, beer, pizza, apple, carrot, egg, milk, bread, ice-cream, cookie, baby, school, backpack, bed, sofa, bath, laundry, fridge, door, cleaning, clothes, shoes, gift, cake, party, balloon, candle, smile, hand, health, medicine, doctor, vaccine, tooth, glasses, training, ball, trophy, game, puzzle, art, music, guitar, ticket, target, rocket, place, map, compass, car, bus, train, bike, plane, boat, fuel, suitcase, truck, road, flag, coins, bank, banknote, card, receipt, tag, percent, chart, growth, loss, pie, calculator, work, building, store, mail, mail-open, call-place, package, tools, paint-roller, alarm, hourglass, notes, book, newspaper, wish, robot, smart-home, blinds, garage, speaker, motion, fan, thermostat, security-camera, vote, file. These are painted where they are large, all in the same few colours, and are lines next to words. For buttons there are also add, edit, delete, check, close, search, send, download, share, link, undo, refresh, copy, play.
