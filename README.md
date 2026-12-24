# Private Home Hub

A home for your family's digital life that runs on your own computer: calendar, messages, photos, posts and an AI that helps, without handing any of it to a company. This repository holds the server and the apps.

It is at the very beginning. Today you can run a hub, set it up, sign in, invite people, and go back to an earlier version of the shared data. The family calendar is there too: type an event the way you would say it, or let it follow Easter, the full moon or another day that moves around. The hub also keeps photos and files, whose screens are on their way.

## Run it

You need [Rust](https://rustup.rs), and on Windows the C++ build tools of Visual Studio. The right Rust version installs itself.

```
cargo server
```

The first start downloads PostgreSQL 19 and sets everything up. Then start the app in another terminal:

```
cargo desktop
```

The app finds the hub by itself, on the same computer and on others at home, and keeps finding it when its address changes. From elsewhere, use an invitation link or type an address.

On Linux the app also needs `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libfontconfig-dev`, `libasound2-dev` and `libgdk-pixbuf-2.0-dev`. The server refuses to run as root, because PostgreSQL does.

### Keep it on Windows

```
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

This installs what you have in this folder for your Windows user, or updates it. The app is then in the Start menu, and the hub runs without a window from the moment you sign in to Windows. The owner can switch that off in the app, under Settings, Your home. Its log is in the `logs` folder of its data. Add `-NoAutomaticStart` if the hub should only start when you ask the app for it, and `-AppOnly` on a computer that uses the hub of another one. To take the programs away again, use the settings of Windows like for any other app, or `-Remove`. Your data stays where it is either way.

There is no version to download yet. Once there is one, everybody else only opens `PrivateHomeHubSetup.exe`, the app sets up the hub, and both keep themselves up to date. How that works is in [docs/architecture.md](docs/architecture.md#updates).

### Keep it on a small device

The hub does not need a screen or a fast computer. Without the search for what photos show it takes about 450 MB of memory together with its database, and a 64-bit Raspberry Pi or a small PC is enough. Building on such a device takes long, so build for it elsewhere. On Ubuntu or Debian, for 64-bit ARM:

```
rustup target add aarch64-unknown-linux-gnu
sudo apt install gcc-aarch64-linux-gnu g++-aarch64-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
cargo build --release --target aarch64-unknown-linux-gnu --bin homehub-server --bin homehub-background
```

Copy both programs from `target/aarch64-unknown-linux-gnu/release` to one folder on the device and run `./homehub-server install` there, as a user that is not root. The hub then runs whenever the device is on, and you get the link that makes it yours. To move a home that exists already, bring it back there from its backup with `homehub-server bring-back`.

## Try things out

```
cargo test-home
```

This runs a hub with a family in it instead: sign in as `bob`, `alice`, `emma` or `rose` with the password `123`. Bob owns the hub. Only this computer can reach it, and it runs next to a real hub, with data and a port (7444) of its own. Add `--fresh` to start again with a new family; apps keep recognising the hub. With `HOMEHUB_SIGN_IN=bob:123` the app goes there and signs in by itself, and leaves the people that the real app knows alone.

Add `--friends` for a second home on the same computer that is connected with it. There you sign in as `kari` or `nils`, for example with `HOMEHUB_SIGN_IN=kari:123@127.0.0.1:7446`.

A feature that wants something to show adds a module to `crates/hub-test-home`.

## Make things

In the **Workshop**, the assistant works in a folder on your own computer. Say what you want, such as a page for a birthday, a game for the kids or a program that sorts your invoices, and it writes the files, tries them out and shows the result beside the conversation, where you can use it at once. It works in projects that you have already, too, also in large ones: it finds its way around, keeps to the rules in an `AGENTS.md`, runs the tests and leaves them passing.

You decide for each folder how freely it may work, from only looking to doing everything by itself. Every change can be seen and undone. The thinking happens on the hub, so it goes on while you are elsewhere in the app, and nothing is sent to anybody but the AI that your home has chosen.

## Use the apps you already like

Open **Settings**, then **Connected apps**, in Private Home Hub, make a password for a program such as Thunderbird, and enter it there with the address you are shown. Calendar programs that speak CalDAV can also add and change events, if you let them. Each app may only do what you allow, and you can disconnect it at any time.

To have your files in Windows Explorer, switch on **Settings**, then **Files on this computer**. They only take up space once you open them, and what you change goes to everybody who may see it.

For other programs and systems, files and photos also open as a normal network drive in Windows Explorer, Finder, file managers and apps that upload the photos of a phone (WebDAV). Explorer and Finder only accept an address that starts with `https://`.

The other way around works too: calendars that live elsewhere can show up here. Press **+** in the calendar and choose **Elsewhere**. Paste the link of a calendar that somebody publishes, such as a school, or sign in to iCloud, Fastmail, Yahoo, Zoho or any other service that speaks CalDAV. What you change here then changes there, and the other way around. Only you see such a calendar until you share it. Google and Outlook calendars can be read right away, with their secret or published link. To change Google calendars from here too, the owner makes the hub known to Google once, which the app explains.

Your mail can live here too. Open **Mail** and add the mailbox you have, such as Gmail, Outlook, iCloud or any other that speaks IMAP. It stays where it is, and what you do here happens there as well. The assistant puts newsletters aside, says in a line what a mail is about, writes answers with you, and puts dates and bills into your calendar. Nobody else at home can see your mail, not even by asking the assistant.

An AI app that speaks MCP only needs the address ending in `/mcp`. It opens a page with a code, which you type in under **Connected apps**.

These addresses work on the computer that runs the hub. To use them on other devices, let something with a certificate lead there, for example `tailscale serve 7480`, and start the hub with `--apps-address https://<name>.ts.net`. An AI app that runs on somebody else's servers, such as Claude or ChatGPT on the web, can only reach an address that is open to the whole internet, for example with `tailscale funnel 7480`.

## Connect your smart home, and anything else

Open **Settings**, then **Plugins**, and connect your Home Assistant with its address and the username and password you use there. Its lamps, heating, locks and sensors are then under **House**, for everybody at home, and you can ask the AI to use them. Opening a lock or a garage always needs a click from a person.

For anything else, say on the same page what you want to have. The AI writes the plugin, and you see what it may reach before it starts.

## Use the app away from home

Open **Settings**, then **Your home**, and switch on **Away from home**. Nobody has to change a router or make an account anywhere. From then on the app finds the hub from everywhere, on every device that somebody signed in on, and people who live elsewhere can use an invitation. Nobody else gets as far as the sign-in. It is off until the owner switches it on.

## Connect with the homes of friends

Open **Homes** in the app and invite a home. You get a message to send to your friends, and they paste it under **Homes** in theirs. Nobody has to change a router or make an account anywhere. Each home sees nothing of the other but the people who want to be found, until somebody shares something with it, and the owner can end a connection at any time.

Then you can write to each other, call each other, and share albums. Under **Posts**, everybody at home reads what you write, and you choose for each post whether the homes of friends do too.

Hubs, and devices that are not at home, find each other through a relay, which sees only sealed packets. Until you name one of your own with `--relay https://relay.example.com`, these are the public ones of [iroh](https://www.iroh.computer), which are meant for trying things out. With `iroh-relay` you can run one on any small server. A hub that never invited or accepted a home, and whose owner did not switch on **Away from home**, does not go out into the internet for this at all.

## Look after it

| Task | Command |
|---|---|
| Someone forgot their password | `cargo server recover <username>` |
| See restore points of the shared data | `cargo server restore-points` |
| Make one | `cargo server restore-points create "Before the big change"` |
| Go back to one | `cargo server restore-points restore <id>` |
| Stop the hub that runs in the background | `cargo server stop` |
| All settings | `cargo server --help` |

Everything the hub stores is in one folder: `%LOCALAPPDATA%\PrivateHomeHub\server` on Windows, `~/.local/share/PrivateHomeHub/server` on Linux, `~/Library/Application Support/PrivateHomeHub/server` on a Mac. Stop the hub before you copy that folder as a backup. The `secrets` folder in it is as valuable as the data: without it, nobody can sign in with their password any more.

## Work on it

[docs/architecture.md](docs/architecture.md) explains how the parts fit together and the rules that keep the hub safe. To test only what you are changing, name the crate:

```
cargo test -p hub-crypto
```

The tests of `hub-server` run complete hubs. They download PostgreSQL for each one, unless `HOMEHUB_POSTGRES_PROGRAMS` points to a folder that already has it, such as `postgres/programs/19.0.0` in a hub's data folder.
