When no ready-made part shows something the way people would picture it, design it. ``html`…` `` is a part like the others: HTML with Tailwind classes and `<svg>`, which the app draws by itself in its theme, light and dark. A boarding pass, a board of departures, a timer, a recipe step, a score, a gauge, a family tree, a floor plan, a week at a glance: whatever fits the thing and not the page. Things of one kind to go through, tick off, sort or fill in belong in a `list`, `table`, `board` or `form`, which do more for people.
```js
html`<div class="flex items-center gap-6 rounded-2xl bg-card p-6">
  <svg viewBox="0 0 100 100" class="size-24 shrink-0">
    <circle cx="50" cy="50" r="45" fill="none" stroke-width="8" class="stroke-track" />
    <circle cx="50" cy="50" r="45" fill="none" stroke-width="8" stroke-linecap="round" class="stroke-orange-500" transform="rotate(-90 50 50)"
      pathLength="100" stroke-dasharray="100" stroke-dashoffset=${during(start, end, 0, 100)} />
  </svg>
  <div class="min-w-0 flex-1">
    <div class="text-sm text-quiet">Bread in the oven</div>
    <div class="text-4xl font-semibold">${countdown(end)}</div>
    <div class="mt-3 flex flex-wrap gap-2">${steps.map(step => html`<button class="rounded-full bg-subtle px-3 py-1 text-sm hover:bg-track" press=${set({ step: step.id })}>${step.name}</button>`)}</div>
  </div>
</div>`
```
- `${…}` takes texts, numbers, lists of them, more ``html`…` `` and any part, such as `${event(id)}`. In an attribute it takes the whole value or a piece of it. `press=${…}` goes on any element or shape and takes what a button does, `undo=${act(…)}` next to it is the way back. `about="…"` says in words what a drawing shows.
- `<icon name="plane" class="size-5" />` is one of the icons that `show` lists. It takes the colour that you give it or the words around it, and has colours of its own otherwise. `<photo id=${id} class="h-40 rounded-xl" />` is a photo of the family. Words on a photo are white, on a box with `bg-gradient-to-t from-black/85 via-black/55 to-transparent` that begins well above them (`pt-24`). No other pictures, fonts or scripts.
- People should know what it is before they read a word, so take over what makes the real thing look like itself: the flight path across a ticket, a dark board with amber minutes at a stop, the table with everybody around it, the winner in colour. If the thing has a ground of its own, use it (`bg-gradient-to-br from-sky-600 to-indigo-700 text-white`, `bg-zinc-900 text-amber-300`), and a plain `bg-card` if it has none.
- One thing is the largest, the one that people look for first: `text-3xl` to `text-5xl font-semibold`, with small quiet words around it. Two or three sizes are enough. Space keeps things apart, not lines: `p-5` or `p-6` outside, gaps of 2 to 6, `rounded-2xl` outside and `rounded-xl` inside. Leave out headings that repeat your answer, labels that explain what is obvious, and decoration that says nothing.
- Colours have names for what they are for: `bg-card`, `bg-subtle`, `bg-track`, `bg-selected`, `bg-accent` with `text-on-accent`, `text-quiet`, `text-faint`, `text-accent`, `text-critical`, `border-line`. The palette of Tailwind, tints such as `bg-emerald-50` too, fits itself to light and dark, so never write `dark:`. One strong colour or one gradient for what matters is enough. `#hex` stays as it is, so use it only for a colour that something really has.
- It is up to 640 points wide on a computer and 340 on a phone, and `sm:` and `md:` do nothing. What belongs together stays close on both, such as a name and its value, or the two numbers of a score. Do not push it to the edges with `justify-between` or `flex-1`: fill the room with a drawing or a second column, or make the whole smaller with `mx-auto max-w-sm`. Let things wrap: `flex-wrap`, `grid-cols-[repeat(auto-fit,minmax(150px,1fr))]`, `min-w-0 truncate` on long names. Never a fixed width for the whole.
- What changes moves to its new place, size and colour by itself. `animate-pulse` and `animate-spin` are only for what is going on right now.
- Time goes on while people look. `countdown(until)` and `ago(since)` are words that stay right, `countdown(until, "rough")` says `4 min` or `2 h 5 min` without the seconds, as for a bus, `countdown(until, "hours")` only that number for a box of its own, `clock("Asia/Tokyo")` a clock. `during(from, until, 0, 100)` is a number that goes from one to the other, for any style or attribute: `style="width: ${during(from, until, 0, 100)}%"`.
- A design that will be useful again can be saved with save_element. Every program and every answer can then use it as `<boarding-pass from="CPH" to="LHR" boards=${time} />`.
