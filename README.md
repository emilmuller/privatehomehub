# Private Home Hub

Private Home Hub keeps your family's calendar, messages, photos, files, posts and mail on your own computer, with an AI assistant that can work with all of it. This repository contains the server and the apps.

The project is in early development.

## Get started

You need [Rust](https://rustup.rs), and on Windows the C++ build tools of Visual Studio. The right Rust version is installed automatically.

```
cargo server
```

The first start downloads PostgreSQL 19 and sets up the database. Then start the app in another terminal:

```
cargo desktop
```

The app finds the hub automatically on the same computer and on your home network, even when its address changes. From other networks, use an invitation link or enter an address.

On Linux the app also needs `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libfontconfig-dev`, `libasound2-dev` and `libgdk-pixbuf-2.0-dev`. The server doesn't run as root, because PostgreSQL doesn't.

### Install on Windows

```
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

This installs or updates the version in this folder for your Windows user, so every program you run can read the hub's data. The app appears in the Start menu, and the hub runs in the background as soon as you sign in to Windows. The owner can turn that off in the app under **Settings**, then **Your home**. The log is in the `logs` folder of the hub's data.

| Option | Effect |
|---|---|
| `-NoAutomaticStart` | The hub only starts when you start it in the app |
| `-AppOnly` | Installs the app without a hub, for a computer that uses a hub on another one |
| `-Remove` | Uninstalls the programs and keeps your data |

You can also uninstall the app in the Windows settings.

There is no public release yet. Releases will come with an installer, `PrivateHomeHubSetup.exe`, and update automatically. See [Updates](docs/architecture.md#updates).

### Install on a Home Assistant Green

Either the hub runs from a microSD card, so Home Assistant stays as it is and starts again when you remove the card, or a microSD card or a USB stick installs the hub on the Green's own storage, which deletes Home Assistant. In the app, select **Set up a new hub**, then **Home Assistant Green**, and follow the steps. Every release will have the file for the card, `PrivateHomeHub-HomeAssistantGreen.img.xz`. Until then, the workflow "Card for small computers" makes it, see [A card with everything on it](image/README.md).

### Install on a small server

The hub needs no screen and no fast computer. With its database it uses about 450 MB of memory, plus more if photo search is turned on. A 64-bit Raspberry Pi or a small PC is enough. Build on a faster computer, for example on Ubuntu or Debian for 64-bit ARM:

```
rustup target add aarch64-unknown-linux-gnu
sudo apt install gcc-aarch64-linux-gnu g++-aarch64-linux-gnu
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
cargo build --release --target aarch64-unknown-linux-gnu --bin homehub-server --bin homehub-background --bin homehub-smart-home
```

Copy all three programs from `target/aarch64-unknown-linux-gnu/release` to a folder on the device and run `sudo ./homehub-server install` there. The hub gets a user of its own and starts with the device, and you get a link to set it up. To move an existing hub, restore its backup there with `sudo homehub-server restore`.

## Test home

```
cargo test-home
```

This runs a hub with a sample family. Sign in as `bob`, `alice`, `emma` or `rose` with the password `123`. Bob is the owner, and Alice is an administrator. The test home is only available on this computer. It has its own data and port (7444), so it can run next to a real hub.

- `--fresh` starts again with new data.
- `--friends` adds a second home that is connected to the first. Sign in there as `kari` or `nils`, for example with `HOMEHUB_SIGN_IN=kari:123@127.0.0.1:7446`.
- `--online` lets devices, browsers and other homes connect from the internet, to try remote access. Everyone knows the passwords of a test home, so only use it for a short time.
- `--friends --fork` lets this second home run a changed version, with features that the first one doesn't have. Use it to see how the app shows them.
- `--practice-restore` backs up a new home, restores it as a new hub, and lists what is different there.
- The assistant can use a sample shop and a sample clinic. Ask it to “order the stroller” to see how it signs in and asks before it orders.
- With `HOMEHUB_SIGN_IN=bob:123` the app signs in to the test home automatically and leaves the accounts of the real app unchanged.

To add sample data for a feature, add a module to `crates/hub-test-home`.

### On another computer

To try what is on `main` on a hub with Linux, such as a Home Assistant Green:

```
scripts\on-hub.ps1 update
```

GitHub builds the programs, and the hub checks the new version with a copy of its data before it uses it. If that fails, the version before continues. `back` installs the version before, `log -Follow` shows the logs, and `status` shows memory, temperature and more. Before the first start, insert the memory card into your computer and run `scripts\on-hub.ps1 card`, so that your computer can sign in to the hub.

## Your own version

You can change the hub and publish [your own version](docs/your-own-version.md), which updates from your repository and can still take over official versions. You stay connected with homes that run another version. [The protocol between homes](docs/between-homes.md) says how to add something so that nothing breaks on either side. To check a running hub, create an invitation in the app under *People > All homes* and run:

```
cargo run -p hub-conformance -- 'homehub://home/…'
```

## Features

### Projects

Open **Assistant** to ask about anything. For something that takes longer, such as a holiday or a new bathroom, create a **project**. It has its own chats, instructions that the assistant follows in all of them, and files and photos. A project is private, or shared with everyone at home. Your chats in a shared project stay private.

### Previews

For a change that affects other plans, the assistant shows a **preview** with what the change leads to, such as a schedule conflict or a child that nobody can pick up. It updates when something changes, and nothing happens until you select **Apply**.

### Projects with a folder

Connect a project to a folder on your computer, and the assistant works there. Describe what you want, such as a birthday page, a game for the kids or a program that sorts your invoices. The assistant writes the files, tests them and shows a preview next to the chat. It also works with existing code: it follows the rules in `AGENTS.md` and runs the tests.

For each folder you choose the assistant's permissions, from read only to full access. You can view and undo every change. The assistant runs on the hub, so it continues when you leave the page, and your data is only sent to the AI provider you chose.

### Connections

**Settings**, then **Connections** shows everything your hub is connected to, what it's used for and who can use it: your email and calendar accounts, photo libraries, smart home devices, services and websites for the assistant, and the apps that use your hub. Choose **Add connection** and type what you want to connect.

To use a program such as Thunderbird, choose **Add connection**, then **App that needs a password**. Create an app password and enter it in the program with the address shown there. Calendar programs with CalDAV support can also add and change events if you allow it. Each app only has the permissions you give it, and you can disconnect it at any time.

To see your files in File Explorer, open **Settings**, then **File Explorer**, and turn on **Show in File Explorer**. Files are downloaded when you open them, and changes sync to everyone with access.

On a Mac, on Linux and on a phone, files and photos are available as a network drive (WebDAV) for Finder, file managers and apps that upload photos. Finder only accepts addresses that start with `https://`.

AI apps that support MCP need the address that ends in `/mcp`. The app opens a page with a code. Choose **Add connection** and enter the code there.

These addresses only work on the hub's computer. To use them on other devices and with AI apps that run on external servers, such as Claude or ChatGPT on the web, set up a [web address](#web-address).

### Other calendars

To add an external calendar, select **+** in the calendar. Paste the link of a published calendar, such as a school calendar, or sign in to iCloud, Google, Fastmail, Yahoo, Zoho or another CalDAV provider. Changes sync both ways. Only you can see the calendar until you share it. Outlook calendars are read-only and use their published link.

### Mail

Open **Mail** and add a mailbox from Gmail, Outlook, iCloud or another IMAP provider. Your mail stays with your provider, and changes sync both ways, drafts included. If you want your calendars from the same account as well, turn on **Calendar** when you sign in. **Settings**, then **Accounts** shows all your accounts and what each is used for. The assistant sorts newsletters, summarizes messages, drafts replies and adds dates and bills to your calendar. Nobody else at home can see your mail, not even through the assistant.

### Plugins

To connect Home Assistant, open **Settings**, then **Plugins**, and enter its address, username and password. Its lamps, heating, locks and sensors appear under **Smart home** for everyone at home, and the assistant can control them. Opening a lock or a garage door always needs a person's approval.

To connect anything else, describe it on the same page. The AI writes the plugin, and you see what it can access before you add it.

### Feature requests

When the assistant can't do something because the app doesn't support it yet, it adds a feature request under **Settings** > **Customize**. You can add your own, and ask the assistant to try again later. To suggest one to the developers, select **Create GitHub issue**. You see the exact text first, and nothing is public until you create the issue on GitHub. When an update brings the feature, you get a notification.

### Groups

A group shares files, photos, calendars, contacts and a wiki, and has its own chat. If the assistant is in that chat, it can use what's shared with the group. To create a group, open **People** and select **New group**. You also find it in **Messages**, in **Files** and wherever you choose who something is visible to. To share something with a group, select **Share** and then the group, or drop files on the group's page. To share with several groups, or with a group and other people, select **People and groups**. You see by name who can see it in the end. People who join one of the groups later can see it too, and people who leave it can't any more. People who aren't in a group can't see that it exists. You can add friends from other homes to a group's chat, but they don't see its files or calendars. A deleted group can be restored for 30 days.

### Meeting links

Select **New meeting** in **Messages**, or turn on **Video meeting** in a calendar event, and copy the meeting link. Whoever has the link can ask to join in a browser, without an account. Someone in the call has to admit them. In Chrome, Edge and Firefox, guests can keep the call in a mini window while they use or share another tab.

Meeting links open a page on your hub, so your home needs a [web address](#web-address) first.

### Links to albums and files

Someone without an account can open an album, a folder or a file in a browser. Select **Share**, then **Create link**, and send them the link. They can view and download everything in it, also what you add later, but not where photos were taken. Everything is encrypted on its way from your hub to their browser. The link works until you turn it off in the same place, or until a date that you choose. **Settings** > **Privacy** lists all links and how often they were opened.

These links open a page on your hub, so your home needs a [web address](#web-address) first.

### Remote access

To use the app away from home, open **Settings**, then **Your home**, and turn on **Remote access**. It works without changes to the router and without another account. Devices that are signed in can then connect from anywhere, and people in other places can join with an invitation. Remote access is off by default.

### Web address

A web address lets anyone you choose reach your hub with a browser, without the app. It's needed for links to albums and files, meeting links, browser access away from home, and connected apps on other devices. To set one up, open **Settings**, then **Your home**, and select **Set up** next to **Web address**. You don't need an account with another service, and there are three ways:

- **Port forwarding**: your hub is connected directly to the internet. It sets up your router and gets a certificate automatically. Use your own domain, or go without one and use the IP address of your home. If your router doesn't allow automatic setup, the app shows what to enter there.
- **Tailscale** gives your home a free address such as `https://home.tail1234.ts.net`. You need a Tailscale account. Nothing has to be installed, and your router stays as it is.
- **Tunnel or reverse proxy**: use any that you like, such as Cloudflare Tunnel, Caddy or nginx. Send visitors to `http://localhost:7480` if it runs on the computer with your hub, or to `https://` followed by the IP address of that computer and `:7447` if it runs on another device.

If your internet provider shares one IP address between several homes, port forwarding doesn't work, but the other two do.

Web addresses are listed publicly, so choose a name that doesn't say who you are or where you live.

### Browser access

To use the hub on a phone or a computer without the app, turn on **Browser access** in **Settings**, then **Your home**. Open the web address of your home in a browser and sign in with your username and password. On your home network or over a VPN, you don't need a web address: open the address that the app shows below **Browser access**, such as `https://192.168.1.20:7447`. Your browser warns you about the certificate the first time, because your hub made it itself. A password that is easy to guess only works in the app. You can change yours under **Settings**, then **Sign-in and security**.

If you don't want to enter your password on someone else's computer, select **Approve on another device** and enter the code in the app under **Sign-in and security**, then **Sign in on a browser**.

The browser is signed out automatically after 15 minutes without activity, and nothing is stored on the device. Before you sign in, the page shows no names and nothing about your home. Chats, calls and folders on the computer aren't available in a browser yet.

### Connected homes

Open **People**, then **Other homes**, and invite another home. You get an invitation to send to your friends, and they paste it in the same place in their app. Connected homes only see the people who chose to be found, and what someone shares with them. The owner can disconnect a home at any time.

Connected homes can message and call each other, share albums, and see the posts you share with them.

Hubs and remote devices connect through a relay, which only sees encrypted data. The default is the public relays of [iroh](https://www.iroh.computer), which are free but meant for testing. To run your own, open **Settings**, then **Your home**, and choose **Change** next to **Relay**. The app shows a script that turns a small rented Linux server into your relay. The relay gets its certificate and its updates automatically, needs no domain name, and only works for people who know its address. If remote access is off and no home is connected, the hub only uses a relay for meeting links.

## Manage the hub

| Task | Command |
|---|---|
| Create a recovery code for the owner, or a link to reset a child's password | `cargo server recover <username>` |
| List restore points of the shared data | `cargo server restore-points` |
| Create a restore point | `cargo server restore-points create "Before the big change"` |
| Restore one | `cargo server restore-points restore <id>` |
| Stop the hub in the background | `cargo server stop` |
| Show all options | `cargo server --help` |

The hub stores all its data in one folder: `%LOCALAPPDATA%\PrivateHomeHub\server` on Windows, `~/.local/share/PrivateHomeHub/server` on Linux and `~/Library/Application Support/PrivateHomeHub/server` on macOS. Stop the hub before you copy this folder. Keep its `secrets` folder as safe as the data itself: without it, nobody can sign in with their password.

## Development

[docs/architecture.md](docs/architecture.md) describes how the parts fit together and the security rules. [docs/wording.md](docs/wording.md) has the rules for all text in the app. To test only what you change, name the crate:

```
cargo test -p hub-crypto
```

The TypeScript library in `packages/observable` has its own commands, see its [guide](packages/observable/README.md).

On Linux or a Mac, `scripts/check-windows.sh -p hub-desktop` checks whether the app also compiles for Windows.

After a push to `main`, but at most once an hour, GitHub checks in the background that the programs build and a hub starts. The result is shown next to the commit. All tests run only for a release.

The tests of `hub-server` run complete hubs. They download PostgreSQL for each one, unless `HOMEHUB_POSTGRES_PROGRAMS` points to a folder that already has it, such as `postgres/programs/19.0.0` in a hub's data folder.

## License

Private Home Hub is licensed under the [GNU Affero General Public License, version 3](LICENSE). You can use, change and share it for free. If you share a changed version or offer it to others as a service, you have to publish its source code under the same license.

Software, fonts, models and data made by others keep their own licenses. The app lists them under **Settings**, then **Updates**, and `homehub-server licenses` prints them. In this repository, they are in the files called `LICENSES.md` and in `vendor`.
