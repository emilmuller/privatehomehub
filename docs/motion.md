# How things move

Everything moves as it does in the newest macOS. This page has what we measured, and which part of `hub-ui` does it. Take the numbers from here and not from memory: a lot is faster than people think, and much of it doesn't move at all.

## Where the numbers come from

`tools/mac-motion` is a small program that opens windows, sheets, menus, popovers and controls on a real Mac, and goes through Calendar, Finder and System Settings. GitHub lends us one with macOS 27.0.1, and `.github/workflows/mac-motion.yml` runs the program there. It notes where each layer is with every picture of the screen, takes pictures of the screen as well, and writes both into the log. We measured on 2026-12-26 with 60 pictures per second.

To measure something new, add a step to `main.swift` and push it to a branch.

Whether ours is as smooth is another question. `crates/hub-ui/examples/opens.rs` opens and closes a popover, a menu, a list, the words about a button and a dialog by itself, and says when each picture came to the screen. `.github/workflows/opens.yml` runs it on Windows without a graphics card, and compares it with an earlier version.

## The rules behind it

- **What somebody does shows at once.** Hover, press, letting go, selecting a row, choosing a tab, opening a page: the next picture has it. Nothing fades in under the pointer.
- **What opens a place of its own moves for about a quarter of a second.** Sheets, alerts, popovers, sidebars.
- **What goes is not faster than what comes**, but nobody waits for it: clicks already go to what is below.
- **What makes room glides, and what is new fades in.** Nothing rises, bounces or comes one after the other.
- **Something begins to move once its first picture is there**, however long that took. A Mac shows a popover 80 to 100 ms after the click if it has never been open, and then goes through all of its sizes. In the app, `fast/glide_clock.rs` does this for everything that moves: after a picture that took long, the movement goes on where it was instead of jumping ahead.

## What we measured

A curve has four numbers, as in CSS. A spring has its response in seconds and its damping, where 1 doesn't go too far. The last column has the name in `motion.rs`. Where it's empty, the look of the control does it, or nothing has to move.

### Controls

| What | How it moves | Name |
| --- | --- | --- |
| Buttons, checkboxes, radio buttons, segments: hover, press, let go | At once | |
| Row in a sidebar, a list or a menu, chosen or under the pointer | At once | |
| Glass button and what shares a piece of glass in a toolbar, pressed | The glass gets 2.5 points wider whatever its size, and higher by the same share, spring 0.24 / 0.65. It lights up from where it is pressed | `swells` |
| The same, let go | Goes back on the same spring, and the light fades in 300 ms | `swells` |
| Window buttons, pointer comes | Colors at once, signs fade in within 100 ms | |
| Window button, pressed | Grows to 1.14 of its size | |
| Switch | The knob glides on a spring 0.46 / 0.7, and the color changes in 250 ms | `KNOB`, `TINT` |
| Switch, pressed | The knob turns to clear glass, 1.6 times as large, in 125 ms, and back to white in 230 ms | `PRESS` |
| Slider, pressed | The same, but from 20 × 16 points to 25 × 20 | `PRESS` |
| Focus ring | Closes in around the field in 250 ms | `FOCUS` |
| Text cursor | Shown for 0.65 s, away for 0.35 s, and fades for 150 ms in between | |
| Progress bar | 500 ms, curve 0.42 0 0.58 1 | `PROGRESS` |

### What opens above a window

| What | Comes | Goes | Name |
| --- | --- | --- | --- |
| Menu | At once | Fades, 250 ms, curve 0.25 0.1 0.25 1 | `fades_out` |
| Row in a menu, chosen | Off after 30 ms, on again after 180 ms, and the menu goes after 310 ms | | |
| Popover | Grows from nothing out of the tip of its arrow and fades in, spring 0.32 / 0.8. The tip stays where it is | Shrinks to nothing into the tip, spring 0.35 / 0.85 | `pops_out_of` |
| Sheet | Fades in and moves down a little, 250 ms | Fades out, 260 ms, evenly | |
| Alert on a window | Fades in and grows from 0.9 of its size, 250 ms | Fades out, 200 ms | `alerts` |
| Line that says what just happened, where the buttons for it were | The same, 350 ms, curve 0.6 0 0.2 1. The buttons are gone after 100 ms | Fades out, 200 ms | `says`, `MAKES_WAY` |
| The window behind a sheet or an alert | Gets darker by a fifth, 250 ms, evenly | The same back | `DIMS` |
| Preview with the space key | Grows out of its small picture, 250 ms, slower at the end | Goes back into it, 230 ms, curve 0.42 0 0.58 1 | `PHOTO_OPENS`, `PHOTO_CLOSES` |
| Tooltip | At once, after 1.5 s | After 0.6 s, fades for 400 ms. With a press at once | `TOOLTIPS` |
| Tooltip of the next button, while the last one is there | At once, after 350 ms, and the last one is there until then | | `TOOLTIPS` |

### The Dock

Ours is `home/dock.rs` in `hub-pages-ui`. `wave.rs` beside it has the sizes, and `jump.rs` the jumps.

| What | How it moves | Name |
| --- | --- | --- |
| Pointer comes over the bar | The icons around it grow in 90 to 160 ms, longer the more they grow, slowly at both ends | `GROWS` |
| Pointer goes along the bar | They follow it at once | |
| Pointer leaves | They shrink in the same time, and still go along with the pointer meanwhile | `GROWS` |
| Name of the icon under the pointer | At once, also from one icon to the next. After the pointer has left, it fades for 300 ms | `NAME_GOES` |
| Icon, pressed | Gets darker at once | |
| App opens | Its icon jumps for 700 ms, a quarter of the way to the next icon high, again and again until the app is there. The name goes up with it | `Why::Opens` |
| App wants attention | Three jumps in one second, each half as high as the one before: 505, 328 and 214 ms. The first is as high as the way to the next icon | `Why::News` |
| Menu of an icon | At once, above the icon, with an arrow to its middle. The name goes at once. The icon stays dark and all of them stay as large as they are until it's closed | `open_menu_above` |
| Dot under an open app | Fades in and out in 490 ms, slowly at both ends | `DOT` |
| Badge | At once | |

A jump is a parabola, as that of a ball.

**What grows** is worked out from the places between the icons. A place that is `x` from the pointer moves away from it by `sin(90° · x / r) · m`, where `r` is as wide as three icons, and everything further away moves by `m`. An icon is as wide as what is between its two places then, and it grows from its lower edge. `m` is as large as it has to be for the icon with the pointer in its middle to get the size that was chosen in System Settings. How high the pointer is on the bar doesn't matter. The Dock tells programs for people who can't see where its icons are, so this is exact to 0.05 points in all 71 places where we had the pointer.

**Sizes**, for icons that stand on tiles of `s` points (64 on a new Mac): from one to the next `s + 4`, the bar `s + 20` high and 5 above the edge of the screen, its corners `0.34 · s + 3.4` round, the icon that one sees `0.8125 · s` large. The dot is 4 large and 4 above the lower edge. The name is 28 high, and the tip of its arrow is 10 above the icon. A badge is 0.42 of the icon + 2.7 high, and reaches 0.13 of the icon above it and 0.11 beside it. Two digits fit into the circle, and a longer number reaches further to the left. The arrow of a menu ends 14 above the tile of its icon, and the menu begins at the left edge of the icon.

On a new Mac nothing grows until somebody turns on magnification. We have it on from the start, up to 1.5 times and never more than there is room for. The setting has the same name.

### Lists and pages

| What | How it moves | Name |
| --- | --- | --- |
| Row comes, goes or makes room | 200 ms, curve 0 0 0.58 1. The new one fades in meanwhile. One that goes is away after half of that, before the next one lies over it | `ROOM`, `MAKES_WAY` |
| Row moves to another place, and so do an event in Calendar, a note on the wall and a widget on the desktop | 400 ms, curve 0 0 0.58 1. Events that only make room in their day take 200 ms, so they're ahead of it | `MOVES`, `settling`, `in_lanes` |
| Group in a sidebar opens or closes | 210 ms, curve 0 0 0.58 1 | `ROOM` |
| Group in a form opens or closes, and something comes or goes in a page | Spring 0.5 / 1, and the content fades with it | `USUAL`, `appears`, `shown` |
| Sidebar comes or goes | 250 ms, curve 0.42 0 0.58 1 | `SIDEBAR` |
| Inspector comes or goes | 220 ms, curve 0.42 0 0.58 1 | `INSPECTOR` |
| Tab, or page in a window, also in System Settings. A step in a dialog is a page as well | At once | |
| Tab comes or goes in a window, and with it the bar they are on | At once | |
| Other days in Calendar, and from the week to the month | At once | |
| Folder in Finder, up or back, and from the list to the icons | At once | |

### Windows

| What | How it moves |
| --- | --- |
| Window opens | At once, and grows from 0.98 to its size in 100 ms |
| Window closes | Fades and shrinks a little, 130 ms |
| Panel closes | Fades, 150 ms, evenly |
| Window zooms | 350 ms, curve 0.42 0 0.58 1 |
| Window goes to the Dock | 370 ms, slowly at first |
| Window comes from the Dock | 390 ms, curve 0.25 0.1 0.25 1 |
| Full screen | Spring, there after 500 ms |

On Windows the system itself moves the windows of the app.

## Which one to use

- **Lines below each other**, such as in a list, a card or a form: `in_order` or `FormGroup::in_order`, with a key for each line. A list where somebody can add or delete something always has one.
- **Something that comes and goes in a page**, such as a notice or a part of a form: `smooth` around its place.
- **Things that have places of their own**, such as events in a month or photos on a wall: `settling`. It also fades out what was deleted.

## What is only ours

A Mac has nothing like these, or nobody could measure them:

- Photos on the wall get another size in 300 ms, slower at the end (`ZOOMS`). The wall goes on growing or shrinking while it fades out, and the new one comes out of it, as in Apple's Photos. The photo that somebody looks at stays at the same height, and to the left and right the point under the pointer does (`hub-files-ui/src/zoom.rs`).
- When a photo comes or goes, it fades, and the others go to their new places and grow or shrink on the way. They take as long as an icon in Finder that moves (`MOVES`, `settling(..).together()`). One that has to go to the other end of the next row doesn't cross all the others. It fades out where it was, and in where it is now (`in_rows`).
- The names of the months above them stay as large as they are, and glide with the wall.
- An emoji that somebody puts on a message, and the heart on a photo, grow from nothing on a spring 0.32 / 0.65, which goes a little too far (`pops`).
- The light behind a message that somebody was led to is there at once and takes 1.6 s to go (`shines`).
- A chat goes up to its new message on a spring 0.3 / 1, and is there after about 250 ms (`fast/list_follow.rs`). An answer of the assistant makes room for each new line as a row does, and the icon below it stays where it is. Messages on a Mac moves in a similar way, but it can't be measured without an account.

The icon of the assistant moves in its own way, because it shows what the assistant does: listen, think, speak or rest. `hub-glass/src/spark/moves.rs` has its springs and paths, and [architecture.md](architecture.md) explains it under "The assistant".
