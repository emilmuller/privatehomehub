# A card with everything on it

`build.sh` makes one file that somebody writes onto a microSD card. A small computer that starts from the card is a hub:
no system to install, no commands to type. What was on the computer before stays as it is, and starts again when the card
is taken out.

On the card is a small [Debian](https://www.debian.org), and the programs of the hub. At the first start, the hub
installs itself the same way as on any other Linux computer (`homehub-server install`), so there is only one way to look
after it, and it updates itself from then on.

Nobody looks after the system, so it does that itself:

- Fixes for security come from Debian every day. If one needs a restart, that happens at night.
- A new version of Linux has three tries. If it doesn't start, the version before does. `systemd-boot` counts the tries
  in the names of files, which U-Boot can rename. Debian often writes a fix over the version that runs, so
  `10-homehub-keep.install` puts the files of the last good one aside first.
- If everything hangs, a timer in the chip restarts the computer.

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
version of Linux, and then with one that is broken. The workflow "Card for small computers" does both after every change
in this folder. The workflow "Release" does the same with the programs of each version. What only the real board can show
is whether its own boot loader and hardware description work.
