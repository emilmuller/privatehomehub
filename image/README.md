# A card with everything on it

`build.sh` makes one file that somebody writes onto a microSD card. A small computer that starts from the card is a hub:
no system to install, no commands to type. There are two ways, and the app asks which one:

- **From the card.** What was on the computer before stays as it is, and starts again when the card is taken out. That is
  good for trying a hub, but databases write a lot, and a card is slow and doesn't last forever.
- **In the computer.** The card only brings the system: before there is a hub, it copies itself into the storage of the
  computer, deletes what was there, such as Home Assistant, and restarts from there. Then it is no longer needed. The app
  asks for it with an empty file `own-storage.txt` on the card. If it doesn't work, the hub runs from the card.

The app helps with that under "Set up a new hub", "Home Assistant Green": it recognizes the card while it is in the
computer with the app (`card.json`), and writes a secret onto it (`owner.txt`). The new hub shows on the network that it
has the same secret, without saying it, so the app finds it and makes its user the owner. Nobody needs a screen or a
keyboard for the Green. Without the app, the screen shows a link for the owner.

On the card is a small [Debian](https://www.debian.org), and the programs of the hub. At the first start, the hub
installs itself the same way as on any other Linux computer (`homehub-server install`), so there is only one way to look
after it, and it updates itself from then on.

Nobody looks after the system, so it does that itself:

- Fixes for security come from Debian every day. If one needs a restart, that happens at night.
- A new version of Linux has three tries. If it doesn't start, the version before does. `systemd-boot` counts the tries
  in the names of files, which U-Boot can rename. Debian often writes a fix over the version that runs, so
  `10-homehub-keep.install` puts the files of the last good one aside first.
- If everything hangs, a timer in the chip restarts the computer.

A hub that already runs from a card can still move into the computer: `/usr/lib/homehub/move-in` shows what would be
deleted there, and with `--delete` it copies everything and turns the computer off. Without the card, the hub goes on
from there. The card keeps its copy, but the hub on it stays off until somebody runs `move-in --undo`, because there
must never be two. The Green still looks at a card first after that, so a card with Home Assistant OS brings Home
Assistant back.

Somebody who develops the hub can sign in to it from their computer: `scripts/on-hub.ps1 card` puts a key onto the card.
The same script then replaces the hub, goes back and shows the logs.

## Parts of the card

| What | Why |
| --- | --- |
| Boot loader | Where the chip of the board looks for its first program. Only on boards that need it |
| `START` | Read before Linux runs: systemd-boot, and the newest versions of Linux |
| `HOMEHUB` | The only part that Windows and macOS show. For what the first start should know |
| `homehub` | The system and your data. It grows to the end of the card at the first start |

## Another board

Each board has a folder in `boards`, with a `board.sh` that says which description of the hardware Linux gets and how the
boot loader is built. Everything else is the same for all of them.

## Trying it

`try.sh` starts the card on a simulated computer, waits until the hub has installed itself, restarts it with a new
version of Linux, and then with one that is broken. Then it moves everything into the computer and starts it without the
card. With `own`, it tries the other way, where the card only brings the system. The workflow "Card for small computers"
does all of it after every change in this folder. The workflow "Release" does
the same with the programs of each version. What only the real board can show is whether its own boot loader and
hardware description work.
