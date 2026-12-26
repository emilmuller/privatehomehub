# How things move

Everything moves as it does in the newest macOS. This page has what we measured, and which part of `hub-ui` does it. Take the numbers from here and not from memory: a lot is faster than people think, and much of it doesn't move at all.

## Where the numbers come from

`tools/mac-motion` is a small program that opens windows, sheets, menus, popovers and controls on a real Mac. GitHub lends us one with macOS 27.0.1, and `.github/workflows/mac-motion.yml` runs the program there. It notes where each layer is with every picture of the screen, takes pictures of the screen as well, and writes both into the log. We measured on 2026-12-26 with 60 pictures per second.

To measure something new, add a step to `main.swift` and push it to a branch.

## The rules behind it

- **What somebody does shows at once.** Hover, press, letting go, selecting a row, choosing a tab, opening a page: the next picture has it. Nothing fades in under the pointer.
- **What opens a place of its own moves for about a quarter of a second.** Sheets, alerts, popovers, sidebars.
- **What goes is not faster than what comes**, but nobody waits for it: clicks already go to what is below.
- **What makes room glides, and what is new fades in.** Nothing rises, bounces or comes one after the other.

## What we measured

A curve has four numbers, as in CSS. A spring has its response in seconds and its damping, where 1 doesn't go too far.

### Controls

| What | How it moves |
| --- | --- |
| Buttons, buttons in a toolbar, checkboxes, radio buttons, segments: hover, press, let go | At once |
| Row in a sidebar or list, chosen | At once |
| Glass button, pressed | Grows to 1.025 of its size in 130 ms, spring 0.2 / 0.8, and lights up from where it is pressed |
| Glass button, let go | Goes back in 250 ms |
| Window buttons, pointer comes | Colors at once, signs fade in within 100 ms |
| Window button, pressed | Grows to 1.14 of its size |
| Switch | The knob glides on a spring 0.46 / 0.7, and the color changes in 250 ms |
| Switch and slider, pressed | The knob turns to glass and grows, from 16 to 20 points in 125 ms, and back in 150 ms |
| Focus ring | Closes in around the field in 250 ms |
| Text cursor | Shown for 0.65 s, away for 0.35 s, and fades for 150 ms in between |
| Progress bar | 500 ms, curve 0.42 0 0.58 1 |

### What opens above a window

| What | Comes | Goes |
| --- | --- | --- |
| Menu | At once | Fades, 250 ms, curve 0.25 0.1 0.25 1 |
| Row in a menu, chosen | Off for 150 ms, on again for 130 ms, then the menu goes | |
| Popover | Grows out of what opened it and fades in, spring 0.3 / 0.79 | Shrinks back into it, spring 0.35 / 0.86 |
| Sheet | Fades in and moves down a little, 250 ms, while the window behind it gets darker by a fifth | Fades out, 260 ms, evenly |
| Alert on a window | Fades in and grows, 250 ms | Fades out, 200 ms |
| Tooltip | At once, after 1.6 s | After 0.6 s, fades for 400 ms |

### Lists and pages

| What | How it moves |
| --- | --- |
| Row comes, goes or makes room | 200 ms, curve 0 0 0.58 1. The new one fades in meanwhile |
| Row moves to another place | 400 ms, curve 0 0 0.58 1 |
| Group in a sidebar opens or closes | 210 ms, curve 0 0 0.58 1 |
| Group in a form opens or closes, and something comes or goes in a page | Spring 0.5 / 1, and the content fades with it |
| Sidebar comes or goes | 250 ms, curve 0.42 0 0.58 1 |
| Inspector comes or goes | 220 ms, curve 0.42 0 0.58 1 |
| Tab, or page in a window | At once |

### Windows

| What | How it moves |
| --- | --- |
| Window opens | At once, and grows from 0.97 to its size in 100 ms |
| Window closes | Fades and shrinks a little, 130 ms |
| Panel closes | Fades, 150 ms, evenly |
| Window zooms | 350 ms, curve 0.42 0 0.58 1 |
| Window goes to the Dock | 370 ms, slowly at first |
| Window comes from the Dock | 390 ms, curve 0.25 0.1 0.25 1 |
| Full screen | Spring, there after 500 ms |

On Windows the system itself moves the windows of the app.

## What is only ours

The icon of the assistant moves in its own way, because it shows what the assistant does: listen, think, speak or rest. `hub-glass/src/spark/moves.rs` has its springs and paths, and [architecture.md](architecture.md) explains it under "The assistant".
