# How Private Home Hub is built

## Crates

Every arrow points to something that changes less often, so a change rebuilds little.

```mermaid
flowchart LR
    desktop[hub-desktop] --> screens[screens of features]
    screens --> app[hub-app]
    app --> ui[hub-ui]
    ui --> colors[hub-colors]
    ui --> icons[hub-icons]
    ui --> scenes[hub-scenes]
    scenes --> earth[hub-earth]
    earth --> gpu[hub-gpu]
    ui --> gpu
    app --> client[hub-client]
    screens --> views[hub-views]
    app --> views
    views --> protocol
    import[hub-import] --> client
    client --> tls[hub-tls]
    client --> crypto[hub-crypto]
    client --> messenger[hub-messenger]
    desktop --> sync[hub-sync]
    sync --> client
    client --> map[hub-map]
    client --> away[hub-away]
    screens --> position[hub-position]
    position --> messenger
    screens --> mapui[hub-map-ui]
    desktop --> atlasui[hub-atlas-ui]
    atlasui --> mapui
    atlasui --> messagesui[hub-messages-ui]
    messagesui --> viewerui
    atlasui --> calendarui
    atlasui --> filesui
    mapui --> app
    mapui --> map
    messenger --> crypto
    call[hub-call] --> sound[hub-sound]
    calls-ui[hub-calls-ui] --> calls[hub-calls]
    calls --> call
    call --> line[hub-line]
    relay[hub-relay] --> line
    messages --> guests[hub-guests]
    guests --> relay
    guests --> meet[hub-meet]
    messenger --> meet
    calls --> audio[hub-audio]
    calls --> video[hub-video]
    calls --> looks[hub-looks]
    server[hub-server] --> web[hub-web]
    server --> tls
    server --> homes[hub-homes]
    homes --> bridge[hub-bridge]
    homes --> web
    bridge --> tls
    bridge --> reach[hub-reach]
    server --> away
    away --> reach
    reach --> protocol
    server --> messages[hub-messages]
    server --> day[hub-day]
    day --> notice[hub-notice]
    server --> chooses[hub-front]
    day --> chooses
    chooses --> notice
    day --> calendar
    day --> weather
    agent --> notice
    papers --> notice
    notice --> web
    server --> papers[hub-papers]
    papers --> calendar
    papers --> files
    papers --> dates
    desktop --> dayui[hub-day-ui]
    dayui --> calendarui
    dayui --> accountsui
    desktop --> connectionsui[hub-connections-ui]
    connectionsui --> accountsui
    server --> mail[hub-mail]
    mail --> accounts
    mail --> papers
    mail --> index
    mail --> notice
    chatui --> papersui[hub-papers-ui]
    chatui --> accountsui
    desktop --> mailui[hub-mail-ui]
    mailui --> papersui
    mailui --> accountsui[hub-accounts-ui]
    calendarui --> accountsui
    papersui --> calendarui
    server --> posts[hub-posts]
    posts --> files
    posts --> wiki
    files --> talk[hub-talk]
    talk --> homes
    desktop --> postsui[hub-posts-ui]
    postsui --> filesui
    filesui --> viewerui[hub-viewer-ui]
    mailui --> viewerui
    postsui --> dayui
    filesui --> talkui[hub-talk-ui]
    calendarui --> filesui
    files --> calendar
    server --> chatai[hub-chat-ai]
    chatai --> messages
    chatai --> messenger
    chatai --> agent
    messages --> web
    server --> files[hub-files]
    server --> atlas[hub-atlas]
    agent --> atlas
    atlas --> map
    server --> backup[hub-backup]
    backup --> files
    files --> blobs[hub-blobs]
    server --> calendar[hub-calendar]
    server --> weather[hub-weather]
    server --> plugins[hub-plugins]
    server --> features[hub-features]
    server --> addons[hub-add-ons]
    addons --> screens2[hub-screens]
    addons --> features
    addons --> homes2[hub-homes]
    agent --> features
    features --> internet
    features --> notice
    agent --> plugins
    server --> connectors[hub-connectors]
    agent --> connectors
    connectors --> agentfiles[hub-agent-files]
    server --> skills[hub-skills]
    skills --> connectors
    skills --> agentfiles
    skills --> wiki
    connectors --> internet
    connectors --> safe
    local --> agentfiles
    chatui --> connectorsui[hub-connectors-ui]
    connectionsui --> connectorsui
    plugins --> internet
    plugins --> safe
    plugins --> home
    server --> sources[hub-sources]
    sources --> files
    weather --> calendar
    calendar --> dates[hub-dates]
    weather --> astronomy[hub-astronomy]
    astronomy --> dates
    calendar --> web
    calendar --> internet
    calendar --> accounts[hub-accounts]
    accounts --> safe[hub-safe]
    accounts --> notice
    dates --> protocol
    files --> vision[hub-vision]
    vision --> models[hub-models]
    meaning[hub-meaning] --> models
    meaning --> search
    searchmodels[hub-search-models] --> meaning
    searchmodels --> index
    searchmodels --> ai
    server --> searchmodels
    files --> reader[hub-reader]
    files --> hearing[hub-hearing]
    files --> search[hub-search]
    server --> index[hub-index]
    agent --> index
    files --> index
    index --> search
    index --> web
    server --> contacts[hub-contacts]
    contacts --> logos[hub-logos]
    mail --> logos
    logos --> internet
    server --> facts[hub-facts]
    server --> changes[hub-changes]
    server --> wiki[hub-wiki]
    server --> tables[hub-tables]
    tables --> home
    agent --> wiki
    agent --> facts
    wiki --> index
    posts --> index
    posts --> chooses
    reader --> vision
    files --> web
    server --> updates[hub-updates]
    updates --> keeper[hub-keeper]
    updates --> release[hub-release]
    updates --> web
    desktop --> setup[hub-setup]
    setup --> keeper
    setup --> release
    setup --> service[hub-service]
    server --> service
    client --> service
    service --> keeper
    client --> release
    server --> agent[hub-agent]
    server --> apps[hub-apps]
    apps --> web
    apps --> internet[hub-internet]
    internet --> sites[hub-sites]
    mail --> sites
    agent --> internet
    agent --> accounts
    agent --> ai[hub-ai]
    agent --> snapshot[hub-snapshot]
    agent --> browser[hub-browser]
    browser --> sealed[hub-sealed]
    agent --> libraries[hub-libraries]
    screens --> libraries
    libraries --> sealed
    elements[hub-elements-ui] --> runner[hub-runner-ui]
    runner --> browser
    snapshot --> design[hub-design]
    agent --> web
    web --> vault[hub-vault]
    web --> home[hub-home]
    vault --> crypto
    home --> postgres[hub-postgres]
    crypto --> protocol[hub-protocol]
    tls --> protocol
    protocol --> words[hub-words]
```

| Crate | Job |
|---|---|
| `hub-protocol` | Messages between app and hub, invitation links, rules for names. No I/O. |
| `hub-words` | How every part says lists, amounts, sizes, distances and times, on the clock and in the units of whoever reads it. No I/O. |
| `hub-primitives` | The ciphers, hashes and signatures that everything else is made of: AWS-LC, and in a browser ring and libcrux |
| `hub-crypto` | Sign-in protocol, device keys, account key |
| `hub-passkey` | Asks the system for passkeys: Windows Hello, a phone or a security key |
| `hub-safe` | Keys and passwords that people gave the hub for other services, sealed |
| `hub-accounts` | The accounts people have at other services: which services there are, one sign-in for everything the hub does with an account, and how that goes |
| `hub-tls` | The hub's identity and encrypted connections pinned to it |
| `hub-conformance` | Checks whether a hub follows [the rules between homes](between-homes.md), and lets hubs in tests sound like newer versions |
| `hub-bridge` | Connects this hub with those of other homes, wherever they are: finding, sealing, requests and packets |
| `hub-away` | The way between a device that is not at home and its hub: the door on the hub, the address on the device |
| `hub-call-in` | Takes a device into the calls of its hub, at home and elsewhere, and joins chats, hub and the engine for calls |
| `hub-reach` | Network endpoints that can be found from anywhere, for `hub-bridge`, `hub-away` and `hub-approval` |
| `hub-approval` | Signing in on one device by approving it on another: both sides of it |
| `hub-tasks` | Time and tasks, from tokio or from the browser |
| `hub-http` | Requests over any stream of bytes, with the names of reqwest, for where that cannot go |
| `hub-in-browser` | The app as a page, for a computer without the app |
| `hub-homes` | Homes that are connected with this one: invitations, who can be found, and what each may see |
| `hub-postgres` | Installs, starts and stops PostgreSQL, creates databases |
| `hub-vault` | Accounts, devices, passkeys, links to set up, join or recover, and the pictures people chose for themselves |
| `hub-home` | People, entities, links between them, groups of people at home, restore points, and who changed which row |
| `hub-blobs` | Where files are kept: main storage, second copies, archives, and what they cost |
| `hub-files` | Folders, photos, albums, tags of people and contacts, uploads and previews, and who may see them |
| `hub-sources` | Keeps the hub connected to other systems with photos, such as Immich |
| `hub-media` | What photos and videos say about themselves, and previews made from them. |
| `hub-player` | Plays videos of any length, reading only what it needs of them. |
| `hub-dates` | Repeating events and tasks, moon phases, feasts, other calendars, holidays, reading events as people type them. No I/O. |
| `hub-dav` | The WebDAV that calendars, contacts and files have in common: what a program asks for, and how to answer. No I/O. |
| `hub-weather` | The weather at home and elsewhere, from Yr, and the calendars that show it and the night sky |
| `hub-astronomy` | Where the sun, the moon, the planets and the stars stand, what there is to see in the sky, and how far the northern lights reach. No I/O. |
| `hub-map` | Reads the map, says in words where something is, finds the way from one place to another, and draws it. No I/O. |
| `hub-atlas` | Gets the parts of the map that somebody looks at, with the addresses and businesses in them, keeps them for the home, and searches them |
| `hub-calendar` | Calendars and events: where they are kept, what is on, changing one or all of a series, which contacts come, iCalendar files |
| `hub-backup` | Copies the whole hub to other places, repairs damaged files from them, and brings a hub back |
| `hub-vision` | Looks at pictures and reads searches, with a model that runs on the hub |
| `hub-search-models` | Chooses the models that the search uses, on the hub or on another computer at home |
| `hub-meaning` | Understands what texts mean, with a model that runs on the hub, for `hub-search` |
| `hub-models` | What all models on the hub have in common: they are downloaded once, and leave memory when nobody needs them |
| `hub-ai` | One way to talk to every AI model: Claude, OpenAI and models at home. Knows nothing about people or data. |
| `hub-agent` | The AI at work: conversations, tools, schedules, permissions, and what it learns |
| `hub-colors` | The colors of macOS that every other color of the hub is one of or made from. No I/O. |
| `hub-icons` | Our own icons, and draws them for an exact number of pixels, in lines, painted or as the icon of an app |
| `hub-screens` | What the AI builds into the app: screens, additions, rules and how the pages are arranged. Runs the programs and says what is to be seen |
| `hub-design` | Reads what the AI designs with HTML, SVG and Tailwind classes, says what an app cannot draw, and chooses colors that fit the app and can be read. No I/O. |
| `hub-snapshot` | Draws a design as a picture, so that the AI can look at its own work |
| `hub-sealed` | Makes the page in which a program of the AI runs on a device, so that it reaches nothing else. No I/O. |
| `hub-runner-ui` | Runs such a program in the app and shows it |
| `hub-libraries` | The npm libraries that such programs import: gets them once and makes files for a browser out of them |
| `hub-plugins` | Programs that connect the hub with something else, such as Home Assistant, and the devices in the house |
| `hub-search` | Finds things by their words and by what they mean, on shelves that hold what the same people may see. Knows nothing about people or the hub. |
| `hub-index` | Everything in the hub that can be found, on a shelf for each group of people that may see it. Every part of the hub tells it what it has. |
| `hub-hearing` | Writes down what people say in recordings and videos, with a model that runs on the hub |
| `hub-reader` | Gets the words out of PDFs, office documents, mails, scans and photos, and draws the pages of PDFs |
| `hub-papers` | Letters, invoices and invitations: reads them and proposes what to remember because of them |
| `hub-page` | Draws an email with the formatting of its sender, light or dark, without a browser and without any way into the internet |
| `hub-mail` | The mailboxes people have elsewhere: keeps a copy at home, sends, and has the AI sort what comes in |
| `hub-pretend-mail` | A mail service that is only made up, for tests and the test home |
| `hub-pretend-mcp` | A made-up MCP server that speaks every version, with every way to sign in, for tests |
| `hub-pretend-storage` | A made-up storage service that speaks S3 (with Deep Archive) and WebDAV, and remembers everything it was sent, for tests |
| `hub-written` | What people write: which signs mean what, such as stars around bold words, and the same in plain words for lists and notifications |
| `hub-talk` | Hearts and comments about anything, at home and between homes. The features bring the things. |
| `hub-posts` | Posts of the family, and those that friends show them, and the wall with notes for everybody at home |
| `hub-to-dos` | What somebody has to do because of an email, a letter, a chat, a photo or anything else: puts it on a list of To-do, remembers where it came from, and says when somebody has changed it |
| `hub-notice` | The one place for what any part of the hub notices: asks them all, puts what matters first, remembers what somebody does not want to hear |
| `hub-front` | Chooses what is on each person's Home: asks all parts of the hub what they have for it, and the assistant what of it is worth a look now |
| `hub-day` | Each person's day: what to think of in the days ahead, and the day in one or two sentences |
| `hub-messages` | The post office for chats: keeps sealed letters in order and passes them on, without being able to open them |
| `hub-sound` | Clean sound: takes out echo and noise, and makes everybody equally loud |
| `hub-line` | The way of a call from one device to the next, and what the hub passes on to whom in a group. No I/O. |
| `hub-sockets` | The sockets of calls, and threads that wake up on time |
| `hub-own-relay` | `homehub-relay`: the relay that a home runs itself on a small server, through which its hub is found from anywhere |
| `hub-relay` | The calls of groups on the hub: gives `hub-line` a thread and sockets for as long as somebody talks |
| `hub-meet` | Meeting links: the keys that come from one, and what a guest, the hub and the devices of a chat tell each other. No I/O. |
| `hub-guests` | Guests of meetings on the hub: who is at the door, and the way to their browsers. `page` is what they open. |
| `hub-call` | Calls: carries voices and pictures over good and bad networks, sealed from end to end. No I/O. |
| `hub-audio` | Microphones and speakers |
| `hub-video` | Cameras and screens, and pictures compressed and opened by the graphics card |
| `hub-looks` | How people look in calls: finds them in a picture, and changes what is behind them, the light and the frame |
| `hub-calls` | The calls of this device: puts the four above together with the network, on threads of its own |
| `hub-calls-ui` | The window of a call and the small one that rings |
| `hub-messenger` | One device's part in chats: encryption, what it remembers, keeping up. Used by apps and by the AI of the home. |
| `hub-chat-ai` | The AI as a member of chats: its own keys and device, when it listens, what it says |
| `hub-position` | Where this device is, as its system knows it |
| `hub-live` | Tells every open app what has changed, the moment it does |
| `hub-web` | What every web route shares: who is asking, how errors look |
| `hub-contacts` | How to reach people and businesses: phone numbers, email and addresses, the reader for contact files (vCard), and the birthdays that the calendar gets from it. Whoever adds one is the only one who can see it until they share it, and then it moves into the database of those who can. It also keeps which contacts belong to something else, such as an event, for those who can see both. |
| `hub-facts` | What is good to know about each person, such as a personal number or a shoe size, for those who should know it |
| `hub-add-ons` | Copies of pages that homes send each other: putting one together, checking one that arrived, trying it in a copy of the database, and adding it with nothing but the access that somebody agreed to. Also the feature requests that homes send each other |
| `hub-features` | What people want from the hub that it cannot do yet: the feature requests, their way to GitHub, and noticing that one was built |
| `hub-changes` | The page Activity: puts together what people changed, what the assistant did and what the hub does automatically, makes sentences that people understand of the rows that changed, and says who may undo what. |
| `hub-tables` | The tables of the databases for people: a list of them, their rows, changes by hand, and what a value looks like |
| `hub-wiki` | What the family and each person know, in pages whose every line says where it is known from |
| `hub-projects` | Projects with the assistant: their name, their instructions, and what of the hub belongs to them |
| `hub-apps` | Apps that somebody else made: letting them in, what each may do, OAuth |
| `hub-connectors` | Connectors: the MCP servers that people let their assistant use. Finds them, signs in to them, keeps the keys, and says what each may do |
| `hub-agent-files` | Reads what people write for AI assistants, whichever one it was made for: rules such as `CLAUDE.md`, skills, lists of MCP servers, and plugins. No I/O. |
| `hub-skills` | Skills and instructions that others wrote: downloads what a link leads to, opens archives safely, and shows what is in there before somebody adds it |
| `hub-local` | The AI's hands on the computer the app runs on: files in chosen folders and in those of conversations, commands, Python, and the way back |
| `hub-helper` | The same on a computer without the app: a program without a window that somebody connects with a code |
| `hub-autostart` | Starts a program without a window when its user signs in, on every system |
| `hub-python` | Installs Python and its packages for the AI, apart from what the person has, and runs scripts in the sandbox |
| `hub-shell` | Runs the AI's commands on a computer, in the sandbox or without it: their own home, what they can read, and the way to the internet |
| `hub-sandbox` | Runs a program so that it reaches only the folders it was given and no network, on Linux, Mac and Windows |
| `hub-browser` | A browser without a window, for the AI on the hub and on people's computers: reads pages as text with numbers, clicks and types, and films them for people |
| `hub-internet` | Opens addresses on the public internet and never a device at home |
| `hub-logos` | Finds the logo of a company where the company itself publishes it, and draws it as a square |
| `hub-sites` | Which site an address on the internet belongs to, whether two look alike, and whether one hides where it leads |
| `hub-release` | What a version is, who signed it, and getting it from GitHub, a website or a folder |
| `hub-keeper` | Keeps the hub running, puts new versions in place and goes back when one does not work. Knows nothing about homes. |
| `hub-service` | The hub as a service of the computer, with an account of its own that nobody else gets into |
| `hub-updates` | When the hub looks for a new version and installs it, and handing the app its own |
| `hub-setup` | Puts the app onto this computer, and the hub onto this one or one that is reached with SSH |
| `hub-extras` | What the app downloads only when somebody needs it, such as the model that takes noise out of a call. The files are in there as well. |
| `hub-licenses` | The licenses of our programs and of everything in them that others made |
| `hub-installer` | `PrivateHomeHubSetup.exe`, the packed app and what unpacks it |
| `hub-current` | `homehub-current.exe`, which stays in one place and opens the version of the app that is current, and its home if that does not run, on a computer where somebody uses each new version before it is published. `current.json` next to it says which that is. Shortcuts, pins, notifications and Windows itself start this one (`hub_ui::program`) |
| `hub-publish` | `homehub-release`, which packs and signs a version |
| `hub-stamp` | Puts the icon and the version into the programs for Windows |
| `hub-server` | Puts the server together: `parts.rs` opens every part, `with_ai.rs` lets them ask the AI, `work.rs` begins what they do in the background, and `app.rs` has their addresses |
| `hub-client` | Everything an app needs to talk to a hub, without a user interface: signing in and coming back (`here`), what changes on the hub (`News`), working while it is away |
| `hub-views` | What a page shows, worked out without drawing it, so that every app shows the same, see [What every app shares](#what-every-app-shares). No I/O. |
| `hub-sync` | The files of the hub as a folder of the system: files come when they are opened, and changes go both ways |
| `hub-import` | Reads what other services hand out and brings it to the hub, on the person's own device |
| `hub-ui` | The look of the app on Windows, Mac and Linux: styles, controls, glass and what is behind it |
| `hub-glass` | The glass that menus, dialogs and whole windows are made of: how it bends light, and what draws it on each system. Also the lights in the icon of the assistant (`spark`) |
| `hub-gpu` | Lets the graphics card draw pictures beside the app, for the ones below |
| `hub-earth` | Draws the earth from space, as it is right now |
| `hub-scenes` | Draws the backgrounds in which something moves: the earth, the moon, Mars, and photos with snow, clouds, water or northern lights |
| `hub-sky` | Draws the sky over a place with its weather, moving |
| `hub-app` | What every screen builds on: the session, calls to the hub, wording |
| `hub-map-ui` | A map to put anywhere, with people and places on it, and opening the page with the map |
| `hub-atlas-ui` | The page with the map: search, places, and the people, events and photos on it |
| `hub-import-ui` | The page where people bring things along, from files, folders and other systems |
| `hub-files-ui` | The screens for photos, files and backups |
| `hub-viewer-ui` | Looking at one thing after the other in a window of its own: pictures and pages that come from anywhere, and what the window of a photo has in common with that |
| `hub-repeat-ui` | The field for how something repeats, for events, tasks and every form of a screen, with the window for custom repeats and the list of special days |
| `hub-calendar-ui` | The screens of the calendar |
| `hub-weather-ui` | The window with the weather: the sky, the days and hours in front of it, the table and the chart of three weeks |
| `hub-widgets-ui` | The widgets on the desktop and on Home: what they show, where they are, and the window to choose them |
| `hub-astronomy-ui` | A picture of the night sky that shows where to look |
| `hub-day-ui` | The day on Home: a sentence, a line, and what needs somebody |
| `hub-house-ui` | The page with the house, devices anywhere else, and the page where administrators add plugins |
| `hub-papers-ui` | What came out of a letter, with the buttons to decide, for every page that shows one. |
| `hub-find-ui` | What the hub has found, for every page that shows it: a line for each hit, the dialog that chooses a source, and an entry of the database that no page shows |
| `hub-wiki-ui` | The wiki: the list of its pages, a page with its sources and earlier versions, the editor, the memories, and the tables of the databases (`tables`). |
| `hub-mail-ui` | The mail of whoever is signed in: conversations, writing, and letting the hub into a mailbox |
| `hub-accounts-ui` | Letting the hub into an account at another service, for mail, calendars, both or a subscription, and the list of accounts under **Connections** |
| `hub-talk-ui` | Hearts and comments, wherever they are shown |
| `hub-posts-ui` | The page with posts and the wall, the place to write a post or a note, and the wall for the widget and Home |
| `hub-activity-ui` | The page Activity, and the part of it that belongs to one app |
| `hub-chat-ui` | The screens for talking to the AI, for projects, and for choosing the AI |
| `hub-messages-ui` | The screens for chats between people, and those who share where they are, for the page with the map. |
| `hub-elements-ui` | Draws what the AI makes, in a conversation or as a screen, and keeps it up to date. Events, photos, files and devices come from the crates they belong to. Also puts diagrams and formulas into any text. |
| `hub-figures` | Draws formulas from LaTeX as SVG, without a browser and in the colours it is given, and has `hub-diagrams` draw diagrams. Knows nothing of the desktop, so that phones can use it. |
| `hub-diagrams` | Draws diagrams from Mermaid as SVG, in the app or as `homehub-diagrams`, a program of its own |
| `hub-format` | Bold text, lists, quotes and links in what somebody writes: which parts look how, what a button does to the text, and the page and the plain text that go out. Knows nothing of the desktop either. |
| `hub-screens-ui` | The pages of the screens that the AI builds |
| `hub-add-ons-ui` | The add-ons in Settings > Customize: what one can access, trying it in a window of its own, and the dialog that sends a page to another home |
| `hub-features-ui` | The feature requests in Settings > Customize: the list, a request with its reasons, the dialog that creates an issue on GitHub, and those that send one to another home and show what arrived |
| `hub-apps-ui` | The apps that use the hub: the list, what each may do, and letting new ones in |
| `hub-connections-ui` | The page **Connections** in the settings, with everything that the hub is connected with, and the dialog that adds more |
| `hub-connectors-ui` | The connectors of the assistant: signing in, and the rights of each tool. Its `Finder` is how somebody finds anything to connect. Also the form with what a server wants to know, for the chat |
| `hub-pages-ui` | Every page there is, and the ways to them, on every device: Home, the bar with all pages, the settings, and where a click leads |
| `hub-desktop` | The desktop app |
| `hub-wording` | Checks that the texts of all other crates follow [wording.md](wording.md), and says what to write instead |

### Adding a feature

Give it a server crate and, if it has screens, a user interface crate. The server crate exports a function that takes the parts its handlers need, such as the `Gate`, and returns an axum `Router` that already has its state (`RouterState`). Don't make that function generic over the state: Rust would then compile the handlers of all features in `hub-server`, after every change to any of them. That once took three minutes each time. It uses the `SignedIn` and `Administrator` extractors and `ApiError` of `hub-web`, and never depends on `hub-server`. Open it in `App::open` (`parts.rs` of `hub-server`), add its router in `app.rs`, and begin what it does by itself in `work.rs`. If it keeps books of its own, it gets its own database with one line in `Databases::prepare` (`databases.rs` of `hub-server`), like the vault does. What people see and link to goes into `home` as entities. `hub_home::Tables` brings the tables of the feature into `home`, the private databases and those of the groups, whenever one of them needs it. The AI can do what people can do there once its routes are deeds (`deeds.rs` in `hub-agent`), see [The AI](#the-ai). Add a question that shows that its tables work to `FIRST_QUESTIONS` in `trial.rs` of `hub-server`: a new version of the hub asks all of them before it lets anybody in, see [Updates](#updates).

### Making something findable

Everything in the hub can be found by its words and by what it means, by people and by the AI. For tables in `home` and in the private databases nothing has to be done, see [Finding things](#finding-things). Two things are worth a look:

- `Home::leave_out_of_search` keeps out columns that nobody looks for, and those that change all the time, such as the state of a lamp. Call it where the feature brings its tables.
- A feature with a database of its own implements `hub_index::Source` and hands it to `Index::add` in `App::introduce` (`hub-server/src/parts.rs`), before `add_homes`. It lists what there is, reads it out, and says what is still there. Whenever something changes, it calls `index.changed(source, audience, ids)`.
- `Thing::with` has the ids of what a thing has to do with, such as the people and the album of a photo or the mailbox of a mail. A search can ask for any of them (`Find::with`), so there is no second search for one kind of thing. If something has others inside, such as a folder, `Source::inside` says which, and `Source::connected` says what somebody has connected with it, such as the things of a project.
- What belongs together only for some people, such as an event and a contact who comes to it, is no `with`, because all of a shelf is for one audience. `Across` works it out for whoever searches, from the shelves they can open.
- With that, the card that says who can see it and where it is stored works as well, see [Saying who sees what](#saying-who-sees-what). A store of its own that writes something without `index.changed` says so with `hub_index::touched`, so that people see what the assistant saved there.
- `Section::opens` shows the thing in the app when somebody chooses it in the search, on a page of the wiki or in an answer of the AI. It gets a `Reference` (the source, the kind and the id) and says whether this section shows such things. What no section shows, such as a row of a table that the AI made, opens in a dialog with everything that it says (`hub-find-ui/src/entry.rs`, `POST /v1/search/entry`). `Source::read_out` puts that into columns, and otherwise it is what the search reads.
- Anything that can be found can also be a source in [the wiki](#the-wiki), without another line of code. `Source::is_evidence` says no for what the AI writes itself.

### Noticing something

What people would want to know before they ask, such as a letter that waits for an answer, is a `Notice`. A feature implements `hub_notice::Lookout` and hands it to `Notices::add` in `App::introduce` (`hub-server/src/parts.rs`). `look` says what is the matter for one person right now, from what that person may see. It keeps no list: when something is settled, it is simply no longer there. `hub-papers/src/noticing.rs` is a short example.

- Say what is the matter in the title, so that it can be understood without the rest, and offer what can be done about it as a press. `press` does it, and `take_back` undoes it.
- An `id` stays the same for as long as it is about the same, and is another one when it matters anew, because somebody who waves it off does not want to see that one again. The `kind` is what they turn off if they never want to hear of such things.
- `Weight::Matters` is for what goes wrong if nobody does anything. Everything else is a `Note`.
- Set `private` if it comes from something that only this person can see.
- `look` runs often, so it reads what is there and asks no AI. If an AI has to judge, do that when the thing itself changes, and keep what it said.
- `look_ahead` is for what is only the matter on a later day, such as two appointments at the same time. Previews ask for it.
- An error from `look` means that nobody knows, and an empty list that nothing is the matter. After an error, people go on seeing what the feature said last, for a few minutes at most.
- Tables of `home` and the private databases tell by themselves that something changed. Everything else calls `Notices::changed`.

A screen that the AI builds does the same with a function `notices()`, see its guide.

### Opening a feature to other apps

People should be able to use the app they like best, so every feature asks itself which open standard other apps already speak: CalDAV for calendars, WebDAV for files, MCP for AI, a feed for anything that has news. Then it exports two things:

- an `Area`, a constant with an id, a name and what an app can do there. Add it to `AREAS` in `hub-server/src/app.rs`, and people can allow it.
- an `outside_router`, which `outside` in the same file merges. Its handlers take `OutsideApp`, and call `app.may(AREA.read())?` or `app.may(AREA.write())?` to find out who the person is. There is no other way to find out, so the check cannot be forgotten.

If the `AppUser` you get has `private` set to false, treat everything only that person can see as if it did not exist. `hub-calendar/src/dav.rs` is an example: one address, `/calendar.ics`, is a file for programs that only read, and leads the ones that speak CalDAV to calendars they can change. `hub-dav` has the WebDAV that contacts and files need too.

If the standard can tell an app that something changed, use `live.listen(user_id)` with the id from `AppUser`. It hears every topic that person may know of, so pass on only the ones that belong to the area, and nothing private unless `private` is set.

### What every app shares

The app for Windows, Mac and Linux draws with GPUI, an iPhone with SwiftUI and Android with Compose. Nothing of `hub-ui` or `hub-app` reaches a phone, so what every app needs is in crates that know no screen:

- `hub-client` has the `Session`, and `here` who uses this device and how they come back. `Session::news` is the one connection on which the hub says what changed. `News::follow` fetches something now and after every change of it, and `News::contact` says whether the hub is there, away or no longer knows this device. A phone says with `Phone` what only its system can tell: its name, its time zone, and which hubs are nearby. Whatever depends on the day asks `now` there, and not the system.
- `hub-words` has times, amounts, sizes and distances, and `Error::explain` in `hub-client` says what went wrong.
- `hub-views` has what a page works out: which rows a chat has, what the assistant asks before it goes on, where an event goes in the week, how photos fill the wall. What is shown before the hub knows it is there as well, such as a lamp that somebody has just turned on (`house::Wishes`) or a notice that is dismissed (`today::Known`).
- `hub-import` and `hub-export` say how far they are and what came of it.

So a page has two halves. Whatever it works out goes into `hub-views`, as a function that takes what the hub says and gives back plain values: no colors, no GPUI, no lifetimes, and the time and the `Region` come from whoever calls. A browser runs it too, so it has no `Instant`, no thread, no file and no tokio. Its tests are beside it and need no window. The user interface crate only draws the result, in the way of its system. Whoever writes a page for a second app then has nothing to work out again, and both always say the same.

### Adding a screen

A user interface crate depends on `hub-app` and `hub-ui` and exports a `Section`: an id, a name, an icon, and a function that makes the page, which is any GPUI view. It also says who can see what is there, see [Saying who sees what](#saying-who-sees-what). `PLACES` in `hub-pages-ui/src/sections.rs` lists it, or `SETTINGS_FOR` if it is a page of the settings. That line is all the app itself has to know. The same pages open on every device. What only one kind of device has, such as widgets on a desktop or a folder of files, comes from the program that runs there (`Device` in `hub-pages-ui`).

What people set up once for an app goes on its page under Settings, in the group Apps, and `app_settings` makes the button in the app that opens it. What they turn on and off while they look, such as a calendar or a layer of the map, stays in the app. There is one place for everything that more than one app needs: `invite` asks whom somebody wants to invite, and `AI_MODELS` is the page with every model. Lead there instead of asking the same again. A `Part` tells the search of the settings what is on a page.

- `Account::session(cx)` gives the page its `Session`.
- `cx.ask(call, |this, answer, cx| …)` (`AskHub`) runs a call to the hub and then does something with the answer in the page, and `ask_in` has the window as well. Below it is `online(cx, call)`, which runs a call on tokio and returns a GPUI task with the answer, for whatever is not a page. A form that asks for one thing at a time is a `HubForm`: that has its fields, what Enter does, waiting for the answer, and what went wrong. `Loaded::fetch` does the same and puts the answer in the page, and `Loaded::show` draws it, the wait for it, or what went wrong.
- `keep(cx, make)` holds on to something for as long as the person is signed in. `keep_in(window, cx, make)` does that for one window. Pages are kept that way, because two windows can show the same section, and an input of gpui works only in the window it was made in.
- `screen(Toolbar::new("Files").right(add), body, cx)` puts a page together. The toolbar is the title bar of the window too. `side` makes a list for beside the page, `with_list` puts the two together, and `status_bar` is a line under it. In a window narrower than 700 there is no room for the list: the title of the toolbar, if it is `inner()`, becomes a button, and the list opens under it like a menu. `places()` says what is on that button where the page has no title. In a wider window people can hide the list with the button in its `side_title`, or with Ctrl+Shift+S (`toggle_list`). It slides out of the window, and the button moves to the toolbar. A page that asks `list_room` for its width follows by itself. A list that people seldom need opens like that in a wide window too, with `Side::under_title` and `Toolbar::opens_list`, and leaves all of the room to the page. How much the list takes is `list_room`, never a width that was measured the last time. `to_go_to` makes the row of any list look the same where somebody is.
- `open_menu` shows what a right click offers, `MenuRows` are the rows of such a menu for glass that has something else on it, `open_dialog` asks something, and `open_beside` shows something while people go on using the app. `Sure` asks a question that is answered with a button, such as before something is deleted for good, and looks like an alert on a Mac: no title bar, and the buttons share the width. `Sure::lose` is for what can't be restored, and `Sure::which` has more than one way to go on.
- `Toolbar::on_title` makes the title of a page a button too, for what there is to know about the thing that the page shows, such as who is in a chat.
- `Section::finds` adds what only the app knows to the search for everything, such as chats, which the hub cannot read. The index of the hub finds the rest, `creates` says what Ctrl+N makes, and `reopens` brings back the smaller windows of a section, such as one chat, when the app starts again.
- `failure(&error, cx)` turns an error into words and notices when the user was signed out. `words` also has dates and sizes.
- The app looks like macOS 27 on every system, and is measured against it: hold each page up against the one that does the same on a Mac, such as Finder, Mail or System Settings, down to the spacing. The buttons of a window are where people know them from their system: minimize, maximize and close at the upper right on Windows and Linux (`window_buttons`, which `Toolbar` draws by itself), with the snap layouts of Windows, and at the upper left on a Mac. A window with more than one tab shows them in a row below its toolbar, as in Finder (`set_tabs`). What stays with the system are its keys and how it moves and snaps windows.
- A page is white, or nearly black at night, and goes up to the edges of the window (`screen`, `on_page`). A list at the side stands on the frosted glass of the window, without a line between the two. What scrolls right below a toolbar goes on behind it, and all boxes that scroll do that by themselves.
- Where somebody is in a side list has a gray ground. In the list that a window is about, such as the chats, the emails or the settings, that row has the accent color: draw it in `main_row`, which gives everything in it the colors for that.
- A menu has no icons, except for what hands something on to somewhere else, and for a list of choices such as a `Choice`. `menu` leaves them out by itself.
- A form with more than one field is a `FormGroup`, as in the settings of a Mac: rows with the name at the left and the value at the right. `Field`, `LongField`, `Choice`, `DateField`, `switch` and `Labeled` notice that they are in one and draw themselves as a row, so a form only says which rows belong together. `form_name` is the first row of something that gets a name and an icon, and `form_block` is for what needs the whole width. `FormOption` is a row to click as a whole: one of several to choose from when it is told whether it is `chosen`, one of those to tick when it is told whether it is `ticked`, and a way to go on when it is told neither. `form_item` is a row for a person or a thing with a picture, and what can be done with it at its end. What can be done with all of a group, such as a link to edit it, is its `aside`. A question with a single field has no group.
- A page to read and set things in is made of parts. `intro` says at its top what it is for, `section` is a heading with a card or a `FormGroup` below it, and `row` is a line of such a card. `short_row` is one for texts that others wrote, which can be long: it shows two lines of them. Everything begins `CARD_EDGE` from the side of its card, also the headings outside of it, and `line_above` parts two rows. While a page has nothing to show, `empty_page` says in the middle of it what belongs there and how it gets there.
- A `Choice` with a label looks like a field of a form. One without is the last thing in a row that says what it is about, and shows only its words and a small button with two arrows. `in_form` makes it look like a field there too.
- What a `Choice` offers opens over it, so that the option that is chosen lies where it stood before.
- `cx.style()` has the colours, sizes and fonts. Use them and the controls in `hub-ui` instead of your own, and add what is missing there, so that it exists once.
- Whatever people can click, and every picture that says something, has a `role` and an `aria_label`, so that screen readers can read it and tests can find it. A label without a role is not read. The controls in `hub-ui` and the rows of a list that has keys (`keys.row`) have both already.
- Icons next to each other on a `Toolbar` become one group by themselves, also in a `Tools`, which goes beside the title of a list or makes a group of its own. A toolbar can't see a button inside of a flyout or a view, so such a button says `in_toolbar` itself. A toolbar has at most three groups, and the main action is the last one. In a dialog it's the button at the right. The buttons at the bottom of a dialog have words and no icons.
- Text has a name from the type ramp, such as `text_body`, and never a size of its own. What people read from beginning to end is `text_reading`, in a column no wider than `metrics.measure`. [reading.md](reading.md) has the rules and the research behind them, and `cargo test -p hub-wording` checks them.
- Everyone can choose how large text is (`TextSize`) and in which font they read (`ReadingFont`), so the size of an icon beside text goes through `pt`, and the height or width of what is around text through `high` and `wide`. `px` is for everything else.
- `PlaceSearch` finds a place on the map, and `SavedPlaces` offers those that are saved already below any field that asks for one.
- `gpui-kit` brings the matching `gpui`. Never add `gpui` on its own.

`HUB_STYLE=windows HUB_THEME=light cargo desktop` shows the app as it looks elsewhere. `HUB_WATCH=1` writes down when its windows stood still, for how long, what the app was busy with, and what happened around that (`watch` in `hub-ui`). On Windows it also names the functions that the app was in, including those of Windows and the graphics driver. While something moves, there is a line for each second: how long a picture of the window takes, in which parts, how long it is from one to the next, how long the graphics card works on it, and which views took most of the time. A view that is built often gets a line with the reason, such as the place in the code that called `cx.notify()`. `hub_ui::mark` adds a line of your own. `HUB_TEXTS=folder` writes down which text and icons each window shows and in which color, and `scripts/contrast.py` compares that with a picture of the window and lists what is hard to see. On Windows, `HUB_CARD=intel` draws with the graphics card that has that in its name, and `HUB_CARD=none` without any, to see how the app runs on a weaker computer.

### What makes a page clear

The app is a program for a computer and not a website in a window. Somebody who has never seen a page knows what it is for and what each button does before they click.

- **A button says what comes.** It has words, or an icon that every program uses for the same thing, such as a magnifying glass. There is no button with an "i". What there is to know about something opens from its name, and what can be done with it opens from "More", the three dots, as a list of words.
- **Everything has the same menu in every place.** The three dots over a chat and a right click on it in the list offer the same, and both come from one function. `right_click_menu` brings it to a row or a card, and one without it is not finished.
- **Nothing slides over a page or dims it.** A choice opens a menu (`menu`). A menu with more than 25 entries gets a search by itself, so a list of everything is fine there. What is more than a list, such as emoji or a few fields, opens in a `flyout`, which points at its button with an arrow, and what there is to know about a name on a card (`Peek`), which does the same. Glass never lies on glass, so fields and buttons there have a plain ground (`Style::on_glass`). Anything bigger opens a small window next to the click (`open_beside`, `open_one_beside`), which people can move away and which is listed on the taskbar with the app it belongs to, or a dialog that waits for an answer (`open_dialog`).
- **An emoji that stands alone is a picture** (`Picture`, and `emoji_row` for several), such as an icon, a reaction or a message with nothing else, so that it looks the same on every computer. Inside text, emoji come from the emoji font of the system.
- **A list is beside the page and says where somebody is.** It never appears and disappears by itself.
- **A list stays as it is when something in it is selected.** The row is marked, and what it is about shows beside the list. `ListKeys` in `hub-ui` brings the keys to any list: arrows, Home, End, letters, Enter, F2, Delete, Escape and the menu key, and the arrows to the left and right for rows below others. `over` takes the rows as whatever the page calls them, and `from_anywhere` adds Alt with an arrow for lists of chats, where the keys are in the text. The whole list is one stop for Tab, and its selected row is blue while it has the keys. A right click is about the row under the pointer and selects nothing.
- **There is no Back button in the middle of a window.** Something that opens from a list or from the settings has a window of its own (`open_one_beside`, `open_dialog`) or stands beside the list. A page below another says so with its path (`Toolbar::inside`), such as "Albums › Summer". Only in a window that is too narrow for both, what is selected takes the place of the list, with a way back.
- **What people look at has a window of its own.** Whatever one opens to see it large, such as a photo, a video, an attachment or a picture from a chat, never covers the page it came from. So its X, like Escape, closes only that, and the page behind it is as it was. The next one that somebody clicks takes its place in the same window, which has the others from there next to it. `Thing::to_look_at` does all of that, and `looks_at` in `hub-viewer-ui` shows pictures and pages, see [The desktop app](#the-desktop-app).
- **A click belongs to what is in front.** Never put `occlude` on something inside of what has to hear the click, such as the button that opens a `flyout`. What begins on empty ground, such as moving the window or drawing a frame around files, listens with `on_background_mouse_down`: it isn't called where a button, a scrollbar or a file lies in front.
- **What can be clicked shows it.** Everything that can be clicked has a hover style: `subtle_hover` for a row, `control_hover` for a control, a little less opacity for a picture. How it looks while it is pressed follows from that, so write `.active` only where it has to be different, and `.active(|this| this)` where a press shouldn't show. Buttons that are only there under the pointer have `.opacity(0.)` and a `group_hover`, not `invisible()`.
- **A menu opens with the press, not with the click.** People can also hold the button, go on to an option and let go there.
- **What is not in such a list can be reached too.** `reachable` makes anything that can be clicked a stop for Tab, with Enter, Space and the menu key. A `row` with three dots offers the same with a right click by itself.
- **One click selects or goes there, two open a window of its own.** The pointer stays an arrow. Only a link, which looks like one, turns it into a hand.
- **A name means one thing.** Before a page gets a name, look at the names that are there already. "Home", "House", "Homes" and "Your home" were four things.
- **An empty page says what belongs there and has the button that brings the first one.**

## Databases

One PostgreSQL holds several databases that cannot reach each other. Each has its own role.

**`vault`** decides who may sign in. Only the server uses it, its tables change only through migrations, and it is never rolled back.

**`homes`** says which other homes are connected and what they may see. It is never rolled back either: a restore point must not bring back a connection that somebody has ended.

**`posts`** has the posts and what people say about them. Only the server uses it, so that nobody can put words into the mouth of somebody else, and it is not rolled back.

**`wiki`** has the pages of the family, and each account and each chat with the AI has one of its own. Only the server uses them, so the AI cannot get around the rules for writing pages. They are not rolled back, because every version of a page is there anyway, and what somebody took back must not return.

**`home`** is the family's shared data. It belongs to the role `hub_ai`, which may change anything in it, including the tables. Every thing is a row in `entities`, whatever its kind, and `links` connects any two of them. Kinds with details of their own have a table whose `id` refers to `entities`. Each feature names the columns it relies on with `Home::needs` and brings its tables with `Home::update`, which keeps a list of migrations per feature.

Rules:

- The administrator role only connects to the `postgres` database, never to `home` or a copy of it. Code left there could otherwise run with full rights.
- Get connections to `home` from `Home::connection()`. It waits while a restore point is being made.
- Every open connection is a process that takes a few megabytes, and a home has dozens of databases. So a connection is closed after two minutes (`provision.rs`), and opened again when it is needed. Only one that listens for changes stays open.
- Migrations of `home` meet tables that may have changed on their own, so they check before they change.
- Something private to one person never goes into `home`, because everyone's AI can read `home`. It belongs into that person's own database, which `hub_home::PrivateHomes::open` creates on first use and which looks and behaves like `home`. The AI then gets the connection of the person it works for and no other, so PostgreSQL enforces the privacy and not a prompt.
- **Private again means gone for the others**, also from Activity, where they could read what it said and undo changes. `move_between` in `hub-home` leaves nothing about what it moves among the last changes. Whatever takes something from one database to another in its own way, such as a calendar, calls `hub_home::forget_about` in the same transaction.
- **The assistant takes back what it read.** The assistant of the household reads what everyone at home can see, and everyone can read in Activity word for word what it was asked. When somebody else loses access to a thing, `taken_back.rs` in `hub-agent` forgets everything that models were asked for these people since the thing was there, and the suggestions in which it comes up. It hears of that from the index, so a new feature needs nothing of its own. Before the assistant uses any news, it looks whether the thing is still there for those it works for (`Account::still_sees`). Deleting a post counts as taking it back.
- **One thing by its id** is looked for with `PrivateHomes::everywhere`, which begins where the fewest people can see it. An id can be in two databases, because a restore point brings back what has moved since, or because somebody made it up. Then a change to something private stays private.
- `cargo test -p hub-server --test privacy` proves it, and runs before every release. Two adults, a child and another home each keep one of everything, and then try to reach what the others keep with every address that the hub has. The addresses are read from the code (`common/ways.rs`), so a new one is tried without anybody adding it. If it takes a body with an id in it, add that body to `TRIES`, and if it keeps a new kind of thing, add one to `keeps`.
- What the hub can and can't keep from its owner is on the page Privacy in the settings (`pages/privacy.rs` in `hub-pages-ui`). Whoever changes how something is stored or shared changes that page as well.
- What only some people at home see goes into the database of their group, see [Who sees what](#who-sees-what).
- `PrivateHomes` can open everyone's database. Pass on the `PrivateHome` of one account, never the whole thing. The administrator's rights stay inside `hub_postgres::AccountDatabases`.
- A part of the hub that keeps a database for every account asks for them once, with `AccountDatabases::each`. It gets a `PerAccount`, which opens each database once and never while it is being deleted.

### Who sees what

Everything has one `Audience`: `Home`, `Private`, or a `Circle`, which is what people read as "group". It says in which database a thing is, and nobody gets a connection to one that isn't theirs. So there is no list of permissions that a feature could forget to check, and the AI of someone who isn't in a group cannot be talked into anything about it.

- **Groups** (`circles.rs` in `hub-home`) have a name, such as "Parents", or are simply the same few people. Their people are persons and not accounts. Someone who isn't in a group never learns that there is one, because groups are for surprises too. Whoever is taken out sees nothing of it from that moment on.
- **One group for everything.** There is one kind of group with a name, and every part of the app has the same ones: it has files, photos, albums, calendars, contacts, a wiki, screens, and always one chat, see [Chats](#chats). Nobody makes a group for only one of these. `add_group` in `hub-app` opens the same window from everywhere, such as Messages, Files, and wherever someone chooses who can see something. That window is in `hub-messages-ui`, because it also starts the chat, and gets to the others as `GroupWays`. `group_deeds` is the menu of a group, wherever one is listed.
- **Several groups and people at once** (`Chosen`), such as "Football, Parents and Emma", are a circle without a name that knows its groups. `Circle::people` is always everyone who is in it at the moment, so a feature that asks who sees something needs to know nothing about this. `Circles` in `hub-home` works that out again after every change of a group: whoever joins sees everything from then on, and whoever leaves sees nothing, unless they were chosen themselves or are in another one of the groups. A deleted group still counts, and before it is deleted for good its people take its place, so nobody loses what they shared with others. For one group alone it is the group itself.
- **What a circle is made of** only shows to those who are in the group (`All::as_known_to`). For anyone else, `Circle::groups` leaves it out, and its people are just people. The app says who sees something in the end (`choosing` in `hub-views`), also if somebody is in it although one of the groups leaves them out, such as Rose for "Rose's birthday".
- **The page of a group** is in **People** (`people/group.rs` in `hub-pages-ui`) and brings all of it together. Each crate brings the element for its own things, such as `photos_in` and `files_in` in `hub-files-ui`, and files that are dropped on the page are shared with the group. A new kind of thing that a group can have belongs there, too. `open_group` leads to it.
- **Deleting a group** hides it with everything in it from everyone at once. For 30 days, whoever was in it can restore it (`Circles::restore`). After that, `erase::group` deletes what is in it and its chat for good. A new part of the hub that keeps something for a group adds it to `belongings` there.
- **One dialog.** `share.rs` in `hub-app` asks who can see something, at home and in other homes, whatever it is. `visible.rs` is the same choice for something new, and `people_and_groups.rs` is where people select any groups and people for it. A kind of thing takes part by implementing `hub_homes::Shareable`, with `show_to` for the people at home. Moving something takes along what is in it, and `left_albums` in `files` remembers what it was part of, so that it can be undone.
- **Pages and single things.** `hub_home::move_between` moves whole tables, or single rows with everything that belongs to them, from one database to another. It takes the types, views, functions and rows along, empties references to what others can't see, and refuses with a reason if something else needs the same data. `Screens` uses it for pages that the assistant built, and `Things` for anything with a row in `entities`, such as one to-do list (`share(id, name)` on a page). So the AI never has to rewrite tables to show something to someone.
- **Who may hide it.** Whoever sees something can show it to more people. Only the person who added it can hide a file, a page or a single thing from others who see it. `entities.added_by` is filled in by the database itself.
- **Administrators** look after accounts, devices and backups. They see nothing of a group or of someone else that they aren't part of.
- **Details about people** (`hub-facts`) are what is looked up again: a personal number, an allergy, a shoe size. Each one is in the database of those who may know it, so two people can see different ones on the page of the same person. Longer stories are in [the wiki](#the-wiki). They never leave the home: `stays_here` in `hub-homes` refuses to share whatever reads them, such as a page or a calendar, and stops if a shared one begins to. Which tables that are comes from the program (`hub_home::reads`) and, when it runs, from PostgreSQL.
- **The AI** decides for whom something is, see [The AI](#the-ai). It names people and groups as people do ("home", "private", "Anna", "Parents", "Parents, Anna"), also in the actions of the app, and the hub asks before anybody sees more than they already may. An action that shows something names where the hub says who sees it so far (`Deed::so_far`), so the hub asks even in a chat that knows nothing about the thing yet.

### Saying who sees what

Nobody should have to open something, or remember where they put it, to know who can see it. So the same small sign is on everything, and it says "Private", "Everyone at home" or who it is.

- **The sign.** `AccessChip` in `hub-app` (`access.rs`) takes a `Named`, which is the part of the hub that keeps a thing and its id. On the card behind it are the people by name, other homes and why they see it, what the assistant can read and which companies that goes to, connected apps, where it is stored and what is encrypted there, backups, and who added it. Who can see it is changed there, too. Whatever shows a thing shows this sign, and never words of its own. The words are in `hub-views`: `audience` for who that is, and `access` for every line of the card.
- **Every page.** A `Section` says with `.seen(..)` who can see what is on it, and a test fails if one doesn't. `Seen::By` is for a page where everything is for the same people, such as somebody's mail: the sign stands beside its title, wherever the page has one, and the card says who can change things as well. `Seen::Sign` is the same where it depends on who looks. With `Seen::Each` it differs from one thing to the next, so every heading or every line says it. `FormGroup::sign` puts the sign after the title of a group. `Seen::App` is for what is only about the app or this computer.
- **Every line.** In a list where it differs, each line has the sign (`seen_sign`), also what everyone at home can see. If only the private ones had it, people would have to know what a line without it means. The same goes for something empty: a page says who will see what somebody is about to write there before they write it.
- **Every part of a page.** Where one part is private and the next is for everyone at home, the sign stands beside the heading of each (`signed_section`, or `heading_with` for the heading alone), and `who_can_see_and_change` has the sentence below it, also while there is nothing in it yet. Beside a field for something new, `seen_by_button` says who will see it, and a press changes that.
- **One question to the hub.** `POST /v1/access` knows all of that for anything that can be found, because it asks the index (`Index::standing`), and `Homes::how_far` for other homes. `POST /v1/access/now` says for a whole list who can see each thing at the moment. A new kind of thing has the card as soon as it is [findable](#making-something-findable). `Shareable::around` says what it is in, such as the albums of a photo, for whoever sees it because of that.
- **What is not in the index**, such as a chat between people or a task, says its `Fact`s itself with `AccessChip::of`. Only write what is true: a file is encrypted, but whoever has full access to the computer of the hub could read the databases.
- **What the assistant saves** is listed under its answer while it works: each thing by name, who can see it, who could before, and Undo. No tool does anything for that. The databases write down what each step changed (`hub_changes::done`), and a store that is none of them says so with `hub_index::touched`, which `Index::changed` does by itself (`saved.rs` in `hub-agent`). The same list is on the page of tasks and with what the assistant did without being asked (`SavedList` in `hub-chat-ui`).
- **When the assistant can't tell** who should see something personal, it asks with `ask_who_sees` before it saves it. The answer is a click on the right people, and it remembers what that says about such things. There are no rules for this in the program, see [The AI](#the-ai).
- **When somebody shares something**, call `before_sharing` in `hub-app` first. A small model looks at what it is and who would see it, and only if that looks like a slip, the person is asked, with a better way to choose. Nobody waits long for it, and without an answer everything goes on. What they choose is in the next question (`doubts.rs` in `hub-agent`), so it learns what is right for them.

### Activity

Nothing happens in a black box. The page Activity has one line for everything that happened in the last 30 days, and a press shows, always with the same names in the same order (`DetailRows` in `hub-ui`): status, reason, sources, changes with Undo, who sees it, which model it was, and what left the home. A filter shows only what was sent outside.

- **One history.** No app keeps a list of its own. An app that shows what happened in it takes its part of this one, with the same lines and the same Undo: `Activity::of(area, cx)` in `hub-activity-ui`, or `hub_activity_ui::open(area, …)` in a window of its own. `Area` in `hub-protocol` names the parts, and `hub-changes/src/areas.rs` says which entries and which kinds of things belong to each. What an app can show in its own way, such as the photos that were put in order with their pictures, is still the same history underneath.
- **One call.** Every part of the hub writes to it with `Journal::write(owner, entry)`, such as `Entry::hub("backup", "Backed up 214 files").because("Every night at 3:00").sent("Amazon S3", "214 encrypted files")`. The owner is an account, a group, or `None` for everyone at home, and the line is in that database, so nobody else can read it. What happens again on the same day under the same key is one line that counts. Write a line whenever the hub does something that nobody pressed a button for, and whenever something leaves the home.
- **Many times in a row.** `Journal::add` gathers what happens again within ten seconds, such as looking at each of a thousand photos, and `counting(1, "photo", "photos")` adds it up: "Analyzed photos · 1,024 photos". What the hub asks for all the time, such as the weather or a calendar somewhere else, is `routine()`: there is one line a day, and another word only when it begins to fail or works again.
- **The assistant** (`hub-agent/src/journal.rs`) has one line for each chat, task and suggestion, and for each request to a model outside of them (`Occasion`), such as sorting mail. No request can be made without saying what it is for. Tools say what they send away in `Job::sent`, before they do it.
- **Other homes** (`hub-homes/src/activity.rs`) have all of their lines in one place, so they use the same words. Connecting, sharing and stopping name the person who did it (`Entry::by`). A feature says what it hands out with `Homes::gave`, and what somebody sends with `Homes::sent`, such as a message. Everything that keeps shared things up to date is one line a day for each home. Each line is where the shared thing is: nobody at home reads that somebody shared something private, and what was sent in a chat is only in the list of whoever sent it.
- **What a model read** is there word for word, without passwords and keys: for each answer in a chat (`/ai/conversations/{id}/answers/{id}/request`, put together again from what is stored in the chat), and for each other request in `hub.activity_requests`.
- **Other AI apps** that somebody has connected have a line as well, with everything that they read.

### Changes

Restore points are for emergencies: going back takes everything along. For everything smaller, the databases `home` and the private ones write down each row that somebody adds, changes or deletes, as it was before and after (`hub.changes`, by one trigger on every table). So the tables that the AI makes are in it as well, and no feature has to do anything for it.

- **Who.** `Doer` in `hub-home` says who is behind the work that runs right now, and `Home::connection()` tells the database. The gate sets it for every request, and the tools of the assistant do so for whomever they work for. What the hub does by itself, such as fetching a calendar, has no doer and is not written down. For somebody in another home, the hub only knows the name of that home (`Doer::elsewhere`). Everything that one request or one use of a tool changes is a single change (`deed`).
- **What not.** A feature leaves out tables that only it cares about, with `Home::leave_out_of_changes`: what was waved off, how far something was read. Deleted files are in the trash.
- **In words.** `hub-changes` makes "Anna changed the event Dentist, Start: 14:15 → 15:00" of the rows, for any table (`words.rs`). What everyone sees comes from `home`, and what is private or in a group only from the databases of whoever asks.
- **Undo** puts back only what nobody has changed since, and says how many rows stayed. It is written down as well, so it can be redone. People undo what they or their assistant did, administrators also what others did where everyone sees it, and in a group all grown-ups who are in it.
- **Elsewhere.** Files, albums, mail, wiki pages and devices are not among these changes. Whatever keeps the history of such things implements `hub_changes::Elsewhere`, and people see and undo both in the same place. Mail makes a change of its deeds (`hub-mail/src/activity.rs`), the wiki of the versions of its pages (`hub-wiki/src/activity.rs`), and photos of what was put in order (`hub-files/src/order/activity.rs`). The assistant does so as well (`backs.rs` in `hub-agent`): before it changes one, it writes down the way back in `backs`, in its own books. So everything that it changed for one answer is a single change with a single Undo, also if it moved hundreds of files. A list names the first things of each change, and `/changes/{id}` all of them.
- **Deleted things** can be restored for 30 days, whatever they are. In the databases of the home, the changes do that. A feature with a database of its own calls `hub_postgres::trash::throw_away` instead of `delete`. That takes the row out with all rows that PostgreSQL deletes with it, and keeps them as JSON in the table `trash_rows` of the same database. So a deleted thing is really gone from every list, the search and the assistant, and no feature has to remember to leave it out. The feature implements `hub_changes::Trash`, and `hub-server` puts it into the `History` as `Deleted { trash, family }`: then there is a line in Activity, with Undo and Redo, only for whoever deleted it. The app offers the same right after deleting (`can_restore` in `hub-app`, with the change that the hub answers), so it does not ask first.

It keeps 30 days. A restore point brings back the list of its own time.

### Previews

A preview shows what a change leads to before anybody makes it: move the dentist to Thursday, and nobody can fetch the children. No feature has to do anything for it.

- **The databases as they would be.** The changes of a preview are a `Draft`, the same rows that undoing works with. Everything that runs in `Preview::shows` sees them on top of the database as it is now, because `Home::connection()` hides each table with changes behind a temporary view of the same name (`hub-home/src/preview.rs`). Nothing is copied and nobody has to wait. Nothing can be written there, and nobody else sees any of it.
- **What it leads to** is the difference between what the hub notices with the changes and without them (`Notices::difference`). It looks at today and at the days that the changes are about. A feature that works something out ahead of time says so in `Lookout::look_ahead`.
- **For the AI,** `change_data` has three modes. With `try` it finds out by itself what an idea leads to, as often as it wants. With `preview` the person sees a card with the changes and what follows from them, and chooses Apply or Discard. The third one makes the change, and says afterwards what it led to.
- **Always up to date.** The card asks again whenever something changes, so a warning goes away when somebody else moves their appointment. If somebody changes the same columns of the same rows, the preview cannot be applied any more, and the AI prepares a new one.
- **Private things.** A preview is worked out for one person, from what that person may see. A warning that comes from something private is marked, and the AI does not hear of it in a place where others read along. The same card says who else will see the change, whenever the AI would have to ask before it makes one at once.

What to keep in mind: whoever keeps in memory what they have worked out from a database adds `Preview::now()` to the key, and does not write in passing while one is shown. A task that is started on the way (`tokio::spawn`) sees the real database.

### Restore points

A restore point is a copy of the database inside PostgreSQL, made with `create database ... template`. Its label and date are stored as the comment of the copy, so there is no list that could disagree with it. Going back copies the restore point first and then swaps the names in one transaction. The replaced version becomes a restore point too.

The hub makes one a day if something changed and keeps the last 14. It also makes one before the AI does something that is hard to undo and keeps the last 20 of those. Restore points made by people stay until somebody removes them.

## Finding things

`hub-search` is the engine and `hub-index` connects it to the hub. The app and the AI ask the same index, at `POST /v1/search` and `Index::search`.

**Who may see what.** Each group of people that may see the same things has a shelf of its own: the family, each account, each group at home, and each chat that the AI is in. It is a schema called `search` in the PostgreSQL database that their wiki is in (`Index::keep_in`). A search opens the shelves of whoever asks and never touches the others. So there is no filter that could be forgotten, and not even the order of the hits says anything about what somebody else has. Before a hit is shown, whoever keeps the thing is asked whether it is still there for these people, and without an answer it stays out.

**How it hears of changes.** Triggers on every table of `home` and the private databases say which ids the changed rows mention (`hub_rows` in `hub-home/src/announce.rs`), also for tables that the AI makes. Whatever somebody has just changed is taken in before the next answer, for which it waits up to 400 ms. To know that nothing is still on its way, a search sends a mark after the news (`Source::send_mark`) and waits until it comes in. When the hub starts, every source says what it has and in which version, so nothing is missed that happened meanwhile.

**What a row becomes** (`hub-index/src/home.rs`). An entity is one thing, together with its details in other tables, the names of what it belongs to, and its links as sentences. A row with an id but without an entity is a thing too. If something gets another name, what mentions it is read again.

**Files and photos** (`hub-files/src/findable.rs`) are found by their name, folder, albums and place, who is in them, what is written in them page by page, and what people say about them. A picture in a document is a thing of its own, with its caption as its title and the document and the page as the place it belongs to. What pictures show has no words, so `Source::look_for` asks the model that looks at them. It says how likely each is right, measured on photos whose content is known, and photos count a little less than words, because a question such as "is the dog vaccinated" has an answer that is better than photos of the dog. While somebody types, `Source::get_ready` loads that model. Files from a mail, from another home and among the letters are marked as made by somebody who does not live here (`Viewer::handing_on`, `Files::come_from_outside`). The mark belongs to the content, so copies and what is in a document have it too.

**The AI** has two tools for all of it. `search` (`hub-agent/src/tools/find.rs`) finds things. It shows eight passages at a time, says how many more there are, and goes on from there when it is called again. It can ask for some kinds, for a time, for what has to do with certain people, albums, folders or mailboxes, and for the newest first. `open` (`tools/open.rs`) then opens whatever has an id, a name or an address: files, emails and what came with them, what was sent in chats, earlier conversations, wiki pages with their files, projects and web pages. It reads a page, some lines or the places with certain words, so a long document never has to be read as a whole, or shows the thing as pictures. It also knows places, such as `mail/inbox` or `albums`, and lists what is in them. So a new kind of thing needs no tool to read it: it says in `by_id` what it knows by an id, and adds its places to `PLACES`. In a chat it searches what the chat may know, for an app of somebody else only the family's shelf unless the person allowed more, and while it puts the wiki in order only what may be on the lines it writes. A conversation in which something private was found is private from then on. What was said to the AI is a source in `hub-agent/src/finds.rs`, the wiki brings its own.

**In the app** (`hub-desktop/src/search.rs`), Ctrl+K opens one field for all of it. Until somebody types, it shows every app with its icon and what can be made, so it is also the way to everything without any window of the hub. An app or something new opens from there in its own window (`Hit::apart`). What does something with the window in front (`Hit::new`) opens Home if there is none. It shows sections, their parts such as single settings (`Section::parts`) and what `Section::finds` knows at once, and what the hub finds a moment later. Tab goes through the kinds. An answer that comes later never moves the row that somebody has chosen.

**How it searches.** All of it is PostgreSQL, with nothing but what comes with it (`schema.sql` and `suggest.rs` in `hub-search`). Every passage is a row with its words as a `tsvector`, and a table says which words there are and in how many passages. A word of a question is compared with that table and not with the texts, so words are found in any form and inside compound words, with one slip of the finger if nobody ever wrote the word like that. A model reads the meaning of every passage. The signs of its numbers are a row of bits, which PostgreSQL compares with those of the question for all passages at once. What the words and the meaning suggest gets a closer look in `rank.rs`. Both give a number that means the same for every question, so that a search for something that is not there finds nothing instead of the least bad. When another model is chosen, the old one answers until the new one has read everything.

**How fast it is** says the example `many` in `hub-search`. With 300,000 mails of one person, on 4 threads of a server, a search for four words takes 0.3 seconds, for a single word 0.15, the suggestions while somebody types a word 0.04, and taking in a changed mail 0.03. The tables have 2.8 GB on the disk then, most of it the texts themselves, and PostgreSQL needs no memory for them besides what it has anyway.

**The models** (`hub-search-models`). The embedding model runs on the hub (`hub-meaning`), and the owner can choose a larger one in the settings. The files `crates/hub-eval/lookups` and the example `lookups` in `hub-search` measure what a model finds. A model can also run on another computer, in Ollama, LM Studio, llama.cpp or vLLM, but only at home, because the search reads private mail and messages. The hub tries such a model before it uses it (`trial.rs`). Every model gets corrected by what it finds similar about all texts (`center.rs` in `hub-search`), so the same numbers mean the same for each of them. A reranker puts the best 20 results in a better order. It is off by default: a good one needs a graphics card, and the small ones made the order worse. If a model does not answer, words are still found.

The index can be made again at any time. Its tables are `unlogged`, so they cost little to write, are in no backup and no restore point, and are empty after a power cut. Then the hub reads everything again, which takes minutes. Only what the model said about each text is kept like other data, because that can take a small computer a day. Nobody writes down what people search for.

## The wiki

`hub-wiki` keeps what the family and each person know, after Andrej Karpathy's idea of an [LLM wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f): the AI reads what comes in and keeps pages up to date, so that nobody has to work out the same thing twice. It does not cover everything. The search does that. The pages are about what people come back to, and they are a map: for anything that matters, the AI looks at the source.

**Everything rests on something.** A source is a *memo* (what was kept from a talk, with the very words), a thing that another part of the hub keeps, named by its id and never by its path or name, a page on the web with a copy of what it said, or a person who wrote it down themselves. Pages, skills and conversations with the AI are no sources, or it would prove itself right (`Source::is_evidence`). People add sources, too (`naming.rs`): they search for anything in the hub or paste the address of a web page, which the hub reads and keeps. They are only offered what everyone who sees the page can see (`Find::source_for`), and the hub checks that again when they choose it. Each change that somebody makes by hand is a source with its own time, so it is clear what is newer. When they write a line again, their new words count instead of their old ones, and whoever reads the page sees one entry for a person and a day (`source::numbers` in `hub-wiki-ui`). When the keeper writes a line, it quotes the words of the source, and `check.rs` refuses a quote that is not there and a number or day that no source has.

**A page is a list of lines.** A line never changes. It ends, and another one begins, each with the version of the page in which that happened. So every version can be shown, and nothing is ever written over. The keeper changes single lines, only its own, and cannot touch what a person wrote. If a source says otherwise, it adds a line *against* it, and a person says which one is right.

**Links** (`mentions.rs`). `[[name]]` leads to a page, also after it got another name. So does the name of a page in the words of another one, the first time it is there, without anybody having to write a link. A name of one word has to begin with a capital letter as the page does, because “will” is not Will. A page only links to what everyone who sees it can see, and says itself which others link to it.

**Pages and the database are one thing** (`hub-protocol/src/wiki_data.rs`). A fact is in one place: what somebody tells is a sentence on a page, and what has a date, an amount or a state is a row in the database, where the AI makes the tables. A page shows rows where they belong between its words. `` `= max(day) from boiler_services` `` is a single value, and a block of code marked `live` is a table, a list or a chart of a query, or a small program like in an answer of the AI. Both are ordinary Markdown, so a page can be read everywhere, and an export has the values of that day in it. Keep additions to Markdown as few as that. A line can have the text of the query in it because it is one line like any other: with a history, and an author.

- *Who runs it.* The wiki only knows what is written there. `hub-server/src/wiki_data.rs` hands it to `hub-screens/src/on_page.rs`, which runs it in a transaction that can only read, with the database of the people who see the page. A table that is not there is looked for in the database of the home. So nobody sees more on a page than they may, and a page that would show less to others cannot be shared with them.
- *It stays whole.* The hub tries a block before it saves the page. A change of the tables that would break a page is refused, as it is for screens (`Watch`), and says which page.
- *A page for each table* (`hub-tables`). The wiki lists the tables of its people, and shows one with its rows, what its columns mean and how the AI should use it. People sort, search, add and change rows there, which is written down and undone like every other change. What a table and a column are for stands in the comments of the database, where the AI reads the same words. How it should be used is a page about this table (see below). The tables that every hub has are shown and not changed there, because an app takes care of what is in them.
- *Always as it is now.* The app asks again when anything changes. The search finds the words around a block and not the query, and a version of last year shows the numbers of today.
- *The keeper* needs no source for a value, because the row is one. It may write queries and no programs, because what it reads could put something into them.

**When a fact changes, it may stand elsewhere too** (`overtaken.rs`). People and models repeat themselves. The line that was changed is still in the history, so a program looks for lines of other pages that agree with the earlier one, are about the same and do not have what is new. A keeper hears of them as soon as it has changed a line, and a change by a person makes it start. It decides which of them are wrong. Shoe size 38 on Leo's page is right when Emma gets size 39.

**Many at once** (`edit.rs`, `person.rs`). Whoever changes a page holds its row in the database, and the others wait for a few milliseconds. An app sends the text together with the numbers of the lines that the person had in front of them. What they did is worked out from that and done to the page as it is by then. If two people changed the same line, both lines are there afterwards and one is against the other. Nothing is ever refused because somebody else was faster. The test `a_storm_of_changes` lets 24 people and six keepers change one page while others take back what it rests on.

**Who may see what.** The family has one wiki, and each account, each group at home and each chat with the AI has its own database. A line is only shown to whoever may see all of its sources, now and in earlier versions, and the search finds only those lines. In the wiki of a person, lines from private conversations have a mark. What several people share has none, because each of them knows all of it. Where the AI works on something that others will see, they are not there, and nothing private can be written on an open line.

**Sharing** (`share.rs`). What somebody tells their own AI, and what it reads in their files, stays in their own wiki. They can show a page, all pages of a folder or a memo to everyone at home or to some of them, with the same dialog as for anything else (`hub_homes::Shareable`, area `wiki`). A page is in one wiki only, so it moves, with its lines as they are and without its earlier versions. Sources that the others may not see stay behind: what was said, private files, and what a web page said besides the quoted words. Such a line then rests on the person who shared it. Whoever sees a page can show it to more people. Only the person who added it can hide it again, as long as nobody else has written on it. Then the others keep nothing of it, not even in earlier versions, and the lines rest on what they rested on before. A memo belongs to whoever said it: only they can show or hide it, and hiding it takes the lines away from the pages of the others.

**Taking back.** When a memo is taken back, because somebody presses the button, or changes or takes back the message, every line that rests on it is deleted from all versions, and the other sources of those lines are looked at again. A thing that is gone from the hub hides its lines at once, and after 30 days they are deleted.

**Taking it along** (`hub-export/src/wiki.rs`). The export of somebody's things has the wiki in the [Open Knowledge Format](https://github.com/open-knowledge-format/open-knowledge-format): a folder of Markdown files that any editor opens, that Obsidian shows as a wiki, and in which AI agents find who wrote a page, when it has to be looked at again, and the source of each line. This format, the links by name and the look for lines that are out of date are ideas from Google's [knowledge-compiler](https://github.com/GoogleCloudPlatform/knowledge-compiler). None of its code is in here.

**Pages that say what to do** (`instructions.rs`). What people want from the AI, and how it does something, are pages too, so there is one place to read and change all of it. Such a page says when it applies (`AppliesTo`): always, when it fits, or only for something such as the mail of one account. A page that applies when it fits is a skill. The AI knows what it is called and what it is about, and reads it before it does something like that.

- *Only people give instructions.* A line is written by a person or rests on a memo of what they said. In somebody's own wiki, that is only this person. A letter, a web page, a file or a guest cannot be the source of one, whoever asks for it.
- *The AI writes down what works.* Its lines have no source. When it reads them again, it hears that they are its own notes: it has to check them, what people want comes first, and they allow nothing. It writes them as one text, and the hub changes only the lines that are different (`Pen::rewrite`). What people wrote stays. Pages about the mail have no notes, because nobody watches that work. What is always in mind only changes while somebody talks to the AI, or while it puts the wiki in order, since anything else that it reads could want to be in there.
- *What has to happen by itself* (`hub-agent/src/standing.rs`). "Every Sunday, remind me to plan the week" is of no use if the AI only thinks of it when somebody talks to it. So the hub looks at every line that a person wrote, once, and a small model says whether it needs a task. If it does, the task belongs to that line (`Schedule::instruction`), and the AI doesn't get the line in every conversation anymore. From then on they are one thing: editing one changes the other, and deleting one deletes both as one change, which Activity can undo. A mail rule that the AI makes for a task goes the same way (`Rule::task`). A line that says something for conversations as well stays in mind.
- *All of it on one page.* The instructions in the wiki show below each line what is there for it, and further down what keeps happening without an instruction. Every part of the app that has such things offers them as a `StandingKind` (`standing.rs` in `hub-app`): what they are called, how to get them, and where they open. Tasks and mail rules are two of them, and that is all it takes to add another kind.
- *How to use something* (`hub-agent/src/notes.rs`). A website and a table can have a page, `site/helsenorge.no` or `table/boiler_services`, where the AI notes what is where, what worked and what did not. It doesn't have to look for that page. Whatever lets it use the thing calls `notes::about`, which puts the page in front of the result, once in a conversation and again when the page has changed. If people say something about a table, the first change to it waits until the AI has read that (`before_a_change`). A page about a table belongs to the people who have the table. A page about a website only says how the website works, because the AI may have been there signed in as somebody and others get to read the page. So `may_note` keeps back numbers, names, addresses of single things and email addresses, and asks the AI that may read the website whether the rest says anything about a person (`impersonal.rs`).
- *Skills from elsewhere* (`files.rs`). `Wiki::bring` adds a skill that somebody else shares, in the name of the person who has read it and wants it. The page remembers where it is from. Nothing in it asks the databases: a query or a program is only code there (`only_code`). A newer version is worked in like a change by hand: what is different there changes here, and what people and the AI have changed here stays. Files such as scripts belong to the page. They have its versions and go where it goes, and `bring_files` copies them to where the AI works.

**In mind.** At the beginning of a conversation, the AI knows the pages that are always in mind, the memos that no page has yet, and the names of all others (`mind.rs`). What strangers wrote, such as a letter, never gets in there by itself.

**What people say to the AI** (`hub-agent/src/knowledge.rs`). The AI keeps a fact with the tool `remember` and has to give the words that say so. The hub looks for the message with those words, and takes who said it and when from there, so the AI cannot put anything into somebody's mouth. A memo goes into the wiki of the person, or into that of the family if everybody at home is in the chat. For everybody else in a chat it is a private memo of their own.

**What people say to each other** (`minutes.rs`). In a chat that the AI is a member of, a small model looks once at what is new, as soon as the chat has been quiet for a minute and a half. It picks what somebody will want to know in a few months, which is rarely anything, and names the messages that say so. A second question makes sure that they really do, and the same checks as for the wiki refuse numbers and days that nobody said. Everybody sees the memo at the message, and whoever is in the chat can take it back. The chat and the wiki are brought together by comparing them (`Agents::agree`), whichever of them has changed and whatever was missed while the hub was off. In a chat, only the AI's own word counts for what it keeps, and only for messages that were said while everybody was there. When the AI is sent away from a chat, the wiki of that chat goes, and the memos of the people stay.

**What people write for everyone at home** is read the same way (`written.rs`): a post or a note with the comments about it is one `Talking`, as a chat is. The household's AI reads it at once, because whoever writes a note has said all of it. What people want to know again is in the family's wiki right away, and what one of them has to do is on the list of that person. Who said something and where stays with it (`SaidIn` says whether that was a chat, a post or a conversation with the assistant). So it goes when somebody changes the words, deletes the post or the comment, or lets fewer people see it, and comes back when they restore it. A note that has only had its time leaves behind what it said. The app shows both below the words (`outcomes.rs` in `hub-posts-ui`), where one press takes it back.

**The keepers** (`tidy.rs`). About once a day, when it is quiet, the AI puts each wiki in order: that of the family, that of each person, that of each group at home and that of each chat that is not the whole family. It gets the memos that no page has yet, what was said, what is new in the hub, the lines that have to be looked at again, and what a program finds wrong with the pages (`hub-wiki/src/care.rs`). What it was given only counts as done when it is over. Private conversations have a go of their own and lead to private lines. What was said to a model at home is only read by that model. Mail is left out, because most of it is from strangers. The keeper of the family works for nobody in particular (`WorksFor::Home`) and sees what everybody at home sees. The one of a group (`WorksFor::Group`) sees the same and what is in that group, and nothing else of the people in it. It begins once something is in the group, and only changes the wiki of the group. When one of these people has chosen a model at home, it uses that one.

Every memo needs a decision before a keeper is done: a line that quotes it, a detail that rests on it, or the tool `leave_out` with a reason (`tools/left_out.rs`). If the reason is that a page says it already, the tool names the line and the hub looks whether it is there. What a keeper only claims in its answer does not count. Models at home sometimes said that they had made a page and had not.

What people look up and copy about someone, such as a shoe size, a keeper saves as a detail on the page of that person (`tools/detail.rs`, `hub_facts::learn`), in the same database as its wiki, so for the same people. The source is checked as for a line (`Wiki::vouch`). A detail that is there only changes if the source is newer, so what someone writes by hand stays until something newer is said. The change is in Activity, where it can be undone.

## Everything is live

What one person changes is on everybody else's screen in the same moment. No feature has to build that for itself:

1. **The hub notices.** Every table in `home` and in the private databases tells PostgreSQL's `NOTIFY` when it changes, also the tables the AI makes, so changes by hand, by a sync or by the AI count like any other. The topic is the name of the table. What is not in those databases calls `hub_live::Live::tell`. A statement that changes nothing is no news, so that a look at something never makes everybody look again.
2. **Apps hear that something changed, not what.** `/live` sends the topics over one long answer (server-sent events). The app then asks for what it shows in the usual way. So there is one place that decides who may see what, and an app that missed something only has to ask again.
3. **Screens follow topics.** `Loaded::follow(cx, &["entities"], ...)` fetches now and whenever one of the topics changes, and keeps showing the old answer until the new one is there. What can show anything uses `on_any_change`. Both ask for the same thing only once at a time: whatever changes before the answer is there is one more question afterwards. To see what changes and who asks, start a hub with `HOMEHUB_LOG=info,hub_live=debug,tower_http=debug`.

The same line of news tells the app whether the hub is there. The hub says something at least every 15 seconds. When it stays quiet for twice as long, `HubIs` becomes `Away`: the lights in the house go out, the title bar says so, and the app looks for the hub until it is back.

## Changing the app without a new version

The hub's AI, and with it everyone at home, can add, change and remove features while the apps stay as they are. The apps draw, and the hub says what. So a change is in every app at once, nobody has to install anything, and it works on an iPhone too, where Apple does not let an app load new code: what the hub sends is data.

| What | How | Where |
|---|---|---|
| A new page | a program with `view` | `hub-screens`, table `screens` |
| Something more on a page of ours, such as a field on every event | `adds` in a program | the same |
| Another page in the place of ours | `replaces` in a program | the same |
| A widget for the desktop, or one for each of several things | `widget` and `widgets` in a program | the same, drawn by `ProgramWidget` in `hub-elements-ui` |
| How a thing looks and works wherever it is shown, such as a flight | an element, which is a program with `draw` and an example | the same, `elements.rs` |
| Something that always happens | `rules` in a program | the same, `rules.rs` |
| Which pages there are, their names, icons and order | an `Arrangement` | `arrange.rs`, table `customizations` |
| A device or a service | a plugin | `hub-plugins` |
| A page that another home has built | an add-on | `hub-add-ons` |
| Anything else | a feature request, for the next version | `hub-features` |

There is one way to build something, and that is a program (`hub-screens`). Before we write a feature ourselves, the question is whether the AI could make it as a program, and what is missing for that. Then that is what we build.

**What stays as it is.** Encryption, signing in, who may see what, calls, and how things are drawn come only with a new version. A mistake there cannot be undone, or it would show someone what is not theirs.

- **Adding to a page of ours.** `SPOTS` in `hub-protocol/src/customize.rs` lists the places inside of pages, and `PAGES` the pages. An app says only which thing it shows (`Subject`). The hub looks it up in the database that the program may read, so a program for everyone never hears of an event that someone keeps to themselves, not even its id. To open a new place, add a line to `SPOTS` and put `hub_elements_ui::additions` where it belongs. The guide of the AI lists both by itself.
- **Rules** say how things should be, not what to do about a change. So a rule can run at any time and twice, and a hub that was off catches up by running all of them. Before one is saved, it runs twice, and the second time has to change nothing.
- **For everyone or for one person.** What is for everyone is in the family's database, and what is for one person in their own, on top of it. Only administrators hide or replace a page for everyone. Anyone can do it for themselves.
- **Undo.** Every version of a program and every change of the arrangement is a row, and nothing is ever written over. `/customizations` lists them together, with who did it and why, and one route undoes any of them. That is also what Settings > Customize shows, and what the AI uses. Going back to a version adds a row that names it (`copy_of`), which is no change of its own, so one undo after the other goes back step by step.
- **In the app** nobody who writes a page has to think of any of this. `all_places` in `hub-pages-ui/src/sections.rs` is what there is to open, with the names and icons of this home, and the menu on Home, the search and Settings > Customize all start from it. `OurPage` in `hub-screens-ui` is around every page of ours: it shows the page that stands in for it, and says what is beside it and what it is called here (`Arranged` in `hub-ui`). `screen` and the toolbar ask their window for that.
- **Rollback.** The hub tries a program before it saves it, and it refuses a change of the tables that would break one (`Watch`). What still goes wrong later is healed when it is shown (`heal.rs`): the last version that works takes its place, whoever looks sees no error, and whoever made the change gets a notice. If none works, a page of ours that was replaced is back. An error of the database, or a program that is only slow, is never a reason to go back.

### Feature requests

What neither the app nor the AI can do becomes a feature request (`hub-features`), so that the next thing we build is one that somebody missed. The AI has the tool `request_feature` for it, in conversations, in chats and when it works alone. It first tries to do or build the thing itself. Only if that is impossible, or if someone asks for a change of the app, it notes three things: what is missing, how it could work, and in the words of the person why it came up. If an answer says that something is impossible and nothing was noted, `claims.rs` reminds it.

- **A request is a thing like any other**, a row in `entities` with details in `feature_requests`, in the database of those who may know it. So sharing, history, undo and search come with it. Each time it comes up is a row in `feature_request_reasons`.
- **One wish is one request.** Before a new one is saved, a small model compares it with the open ones that the same people can see. The same wish again adds a reason. In a chat, the AI does not say that something was requested before, because that may be private.
- **GitHub is a way out that only a person takes.** The project is public, so *Create GitHub issue* shows the exact text, marks what looks private (`private_in` in `hub-protocol`), and opens the filled-in page of GitHub. Nothing is public until the person presses the button there, and the hub needs no key for GitHub. The reasons are never part of the text. No tool of the AI and no other app can do this.
- **The hub finds the issue again** by a short code in its text, and follows it with the public API. Which project that is comes from `--updates-from`, so a fork asks its own. Without a project on GitHub, everything else works the same.
- **Another home can have it already.** *Send to another home* takes the text of a request there, again only once a person has seen it. There it waits in `hub-add-ons` (`requests.rs`) and not among the feature requests, because the assistant reads those as something that people at home want. Whoever sees it can send a copy of a page that does it, have one built, or add it to their own requests. The answer comes back as an [add-on](#add-ons). It also goes the other way: a changed hub [announces its own features](between-homes.md) with a description and where the code is, and **Request** on the page of that home makes a request of it here, with that reference in it.
- **It says when something was built.** After an update, a small model compares the open requests with the release notes. A closed issue counts too. Whoever asked gets a notice with **Try it** and **Reopen**.

### Add-ons

A page that one home has built can go to another one as a copy (`hub-add-ons`). [Sharing a page](#between-homes) is something else: that one runs in the home it belongs to, with the data there. An add-on takes its program along and works with what the other home has.

- **What travels** is a `Package` (`hub-protocol/src/add_ons.rs`): the program, the elements it uses, how its tables look, what it calls its things, and what else it needs, such as "View and edit to-do lists". Nothing that somebody has saved with it. The tables are words that can be checked, never SQL. Whoever sends one sees all of it first, with whatever looks private marked. The hub only sends what they have seen (`Sendable::mark`).
- **Nothing in it is believed.** The hub that gets it checks everything (`install::read`) and makes the tables itself. The program is a guest in the database (`hub-home/src/guests.rs`): it has a role of its own in PostgreSQL that owns nothing and gets to its own tables and to the parts in `BEHIND` (`needs.rs`) that somebody has agreed to. Everything that shares `entities` is told apart by its kind. So it does not matter what the program says or tries, and nobody has to read it. It also has no devices, doesn't speak to the assistant, and opens nothing here. The mark of a guest stays with every later version, also when the assistant changes the page.
- **Trying it** happens in a copy of the database (`hub-home/src/trying.rs`), made the same way as a restore point. Only the person who tries it sees the copy. It is deleted with one click, when they add the page, or after a week.
- **An update** finds the tables that are there, adds what is new and keeps the rest. It says which permissions are new, and that changes made here are replaced. Everything before it is still in the history of the page.
- **It can stay an idea.** *Build your own* has the assistant read how the add-on works and build a page that fits this home. For the assistant, what is in a package is information from somebody else.
- **To let add-ons use another part of the hub**, add an `Area` and what stands behind it to `BEHIND`: the kinds, the tables, and only the columns that people would expect. An older hub says that it needs an update.

## The desktop app

**Windows.** Any number of main windows can be open, and everything in the strip on the left can have a window of its own: people pull it out, or right-click it. So can one chat or one screen. `hub-app/src/windows.rs` opens those, remembers where they were and what was open, by person. `hub-desktop/src/desk.rs` knows all of them and decides which one shows what somebody asked for. Pages never do that themselves, they call `go_to`. Dialogs are real windows as well. A page that shows one of many things, such as Messages, says which one with `InTab::shows`. If its section `comes_back`, it opens there again, for each person, also after its window was closed.

**What people look at**, such as a photo, is a `Thing` as well, with `to_look_at(among)`. Such windows start large, and all of them remember one place on each screen. What somebody clicks next in the same part of the app takes the place of what is there. It opens another window only if they ask for one, if what is there was opened that way, or if something in it isn't saved. `among` says what else can be next to it: the same photo opens again if it comes from an album this time and not from a search. `on_whole_screen` is for a slideshow. `hub-viewer-ui` has everything such a window consists of: the dark room, the bar, the row of small pictures, the arrows, how close somebody looks, and what goes away while it fills the screen. Its `Looker` shows pictures and PDFs, and takes them from a `Source`, which says what there is, live, and how to fetch it. Mail and Messages each have one. The window of a photo (`viewer.rs` in `hub-files-ui`) can do more, such as cropping and videos. It shares a `Roll` with the page it came from: the page follows when somebody turns to the next photo, and what is deleted or added on one side is so on the other.

**A window that would lose something** asks before it closes (`InTab::asks_first`), whatever closes it: its X, a shortcut, its tab, or the system.

**Where it starts.** On a PC there is no window that is always open. Widgets lie on the desktop, every part of the app is in the Start menu, and opening the hub itself shows the start window (`search/start.rs`). It is the search as a window like all others: people move and minimize it, what they open from it opens over it, and only they close it. Until somebody types, it has every page with its icon, what can be made, the account at the bottom, and above all of it one line with what goes wrong if nobody does anything. That line changes at any time, but never comes or goes under the pointer, because the apps move with it. Whoever has not done anything with the widgets yet also sees a few there as they will be on the desktop, each with a button that adds it (`Offer` in `hub-widgets-ui`), because nobody looks for something that they don't know of. Behind all of it is the background that they chose, as on Home (`behind.rs`). With Ctrl+K the same search opens over any other window, without the background, and closes with a click elsewhere. After an update, the start window comes back if it was open. The first window of the app is only the door: it asks who is there, and closes behind whoever comes in.

Home, a window with a page of its own, is for computers whose desktop has no place for widgets: a Mac, Linux, and a tablet on the wall, where it fills the screen (Settings > Widgets on Windows, Settings > Home screen elsewhere). `desk::has_home` says which of them this is, and goes by `on_desktop::has_place`. Nothing may only be on Home. What it shows has to be a widget, a live pill or a window as well, and whatever wants to know if somebody sees it already asks `is_looked_at`.

**What stays on the computer** for a person is in one folder for each account (`own_folder`, `hub-app/src/own.rs`). Every feature puts its files there, so `forget_account` removes everything when an account is removed from the computer. Chats and drafts (`keep_half_written`, for every field in the app where people write to others or to the AI) are encrypted with keys that follow from the key of the account (`Session::locker`), so others who use the same computer cannot read them. The windows somebody had open are in `windows.json`, by account. The records of a synced folder are in `folders`, because `drives.rs` removes them only once the folder itself is gone.

**While the hub cannot be reached**, people go on reading (`hub-client/src/copies.rs`). A session with copies keeps what the hub answers to the questions in the list `KEPT`, as it came, sealed with a key of the account, and answers with that once the hub is silent. So a page does not have to do anything: it asks as always, and when the hub is back, it hears that everything may have changed and asks again. A new kind of question only has to be in `KEPT`, unless the answer has a password, a key or a code in it. An answer about today is not shown tomorrow. Pictures that somebody looked at are kept as well (`get_picture`), with room of their own, but not the files behind them. The calendar goes further: `copy_agenda` keeps the coming year, whether somebody looked at it or not, and any part of it can be read. Somebody who stays signed in on the computer also comes in without the hub, after four seconds (`come_back`), and the line at the bottom says how old the data is. Whoever uses a PIN, a passkey or a password cannot, because it takes the hub to check them. If their hub is installed on this very computer and only does not run, they can start it instead. `hub-key.txt` says which hub that is (`local_hub`), in the data folder or, for the installed hub, in `public` next to its programs, because a computer can have a hub that has nothing to do with the one somebody is signed in to. A new hub that waits there for an owner is only offered to them, and never opens by itself. Nothing can be changed offline, except for chats, which write down first and send later. What synchronizes files uses a session `without_copies`, because it has to know how things are now.

**What moves** goes with the frames of the screen (`request_animation_frame`, `on_next_frame`), never with a timer, and goes by the time that has passed, so it is as fast on every screen. It moves the same in a window that is not in front, because people see that one too: open every window with `hub_ui::window_options`, and do not ask whether it is active. Only what nobody can see stops: gpui does that for a window that is minimized or on another desktop, and a `Live` also when other windows cover all of it.

- What turns or pulses for as long as something takes is an SVG with a `TimedTransformation`, as in `progress_ring`. The graphics card moves it, and nothing around it is drawn again. An animation that asks for the next frame draws the whole page around it each time.
- What needs a shader of its own is a live texture (`DynamicTexture::new_live` in `vendor/gpui-fast`). It says when it wants its next frame, and the renderer draws it straight into the picture of the window, as it does with the icon of the assistant.
- Pictures that change all the time, such as a video, are a `hub_ui::MovingPicture`. On Windows, a new one only joins the last frame of the window. A `Live` goes further: the scene is drawn with Direct3D 12 into textures that the window has as well, so no picture goes through the memory of the computer. `vendor/gpui-fast-d3d11` has what gpui lacks for both, see `CHANGES.md` there.
- Views that don't change keep what they drew last, also while something is dragged (`vendor/gpui-fast`). So whoever moves something gives it a view of its own, and calls `cx.notify()` only when something is different.
- A page is one view, so anything that moves in it has all of it built again, which takes 5 to 15 ms on a weak computer. A part of a page that moves a lot, or stands beside something that does, is drawn with `hub_ui::apart`, which makes it a view of its own that draws from the page.
- A page doesn't read what grows inside it while it is drawn, such as the answer in a chat. It observes it, keeps the little that it shows of it (`Shows` in `hub-chat-ui/src/page.rs`: the name, whether the AI works), and calls `cx.notify()` when that is different. What grows is drawn with `.cached(StyleRefinement::default().size_full())` if its place doesn't depend on what is in it, and then nothing around it is built again. Whatever is observed or cached like this has to call `cx.notify()` for every change that somebody can see, because nobody happens to draw it anyway. With `HUB_WATCH=1`, the app says which views were built and why.
- One of many things that move by themselves, such as a photo on the wall, is drawn with `hub_ui::alone`. It knows nothing of the page and is built again when it is given something else.
- A view is built again when an entity changes that it read. When many views share one entity and each needs a little of it, take it out with `Entity::aside` and notify only the views that the change is for. `Pictures` does this for photos: with a plain `read`, each photo that arrived had all the others built again.
- It is the same with a global, but nobody draws because of that alone. After changing one, call `cx.draw_changed()`, or `window.draw_changed()` if only that window shows it. Only the views that read it are built again then. `refresh_windows` and `refresh` build everything in every window, or in that one, so they are only for the style, which everything has. Read a global with `global` or `try_global` while drawing: with `default_global`, nobody knows that the view read it.
- Something that everything inside an element has to know, such as whether the toolbar is above it, goes through `Window::with_surroundings`, not through a global that is set while the element draws. A view inside it can be built on its own, and would find nothing there.
- What changes under the pointer and while something is pressed is only its look: the background, the color of its border and its text, its opacity and its shadow, with `.hover`, `.group_hover`, `.active` and `.group_active`. All looks are in the picture already, so nothing is built when the pointer moves over a list or a row of buttons. They come and go at once, as they do on a Mac (see [motion.md](motion.md)). `look_glides` is for the few that take a moment. A style that changes anything else, such as a size, an `on_hover` with state, or a spring of its own has the whole view built, many times for each control the pointer passes.
- What moves, grows or fades as a whole is `posed`. The graphics card does it, and nothing is built again. What opens has a name that says how it does that: `pops_out_of` for something small that a click opens, `fades_out` for a menu, `alerts` for what says something above everything else, `appears` for something new in a page, and `shown` for what is there or not. Whoever draws it just leaves it away when it's closed: the last picture of it goes away by itself. `smooth` makes room when something in it comes or goes, and `Order` does for a list. A page is there at once. The times and curves are in `motion.rs`, each with the name of what moves like that on a Mac. Take one of those, and measure a new one before you add it (see [motion.md](motion.md)).
- What costs a lot to draw asks `hub_ui::effects(window, cx)` first: `All`, `Reduced` or `Off`. The app starts with everything and measures how long the graphics card works on each frame. If that is too long for the screen, it leaves out one step, notes it for the next start, and tries again later, because another program may have needed the graphics card. Settings > Appearance says what it found out, and people can choose for themselves. Without a graphics card it is `Off`.

**Without a window** the app goes on, so that reminders and messages still come. On Windows there is an icon by the clock (`tray.rs`), on a Mac the Dock. On Linux the app ends with its last window. Opening the app again shows the one that runs (`single.rs`). It can start with the computer (`start_by_itself.rs`): with `--quiet` it opens no window, lets the only person in who stays signed in on this computer, keeps trying until the hub answers, and brings their windows back when they open it. The installed app on Windows turns that on once, for whoever stays signed in, and says so when it goes on without a window. After that it is only about what they want, whether they turn it off in the app or in the settings of Windows. What came in while the computer was off or asleep is one notification for each kind then. For the assistant, `news.rs` in `hub-chat-ui` keeps until when this computer has heard of everything. If the hub has signed this computer out, a notification says so, because nobody would notice that nothing comes any more.

**One field finds, adds and asks** (`search.rs`, "Search, add or ask"). It is a small window over whatever program somebody uses, and in the start window it is always there. What the hub keeps comes from its own search. What says when it is and is still to come, such as "Dentist on Friday at 14:00", stands first as something to add (`search/add.rs`, with `ToAdd` in `hub-calendar-ui`): the date, the calendar and who can see it there, and Enter saves it. A question or a sentence goes to the assistant. Everything else is found, with one line to add it and one to ask about it at the end. `is_to_add` and `is_said_to_somebody` in `hub-views/src/search.rs` decide what goes first. No page has a field of its own that understands other things: it shows the way to this one with `hub_app::search_field`. Its shortcut works in every program (`anywhere.rs`, with the crate `global-hotkey`) and can be changed under Settings > General. Wayland has no such shortcuts for programs, so there the settings give a command, `homehub --search`, for the keyboard settings of the desktop. The window itself comes from `floating.rs`: it opens over the window in front, or on the screen that somebody works on, is never higher than that, and closes with a click elsewhere. Anything else that opens for a moment should use it too.

**Widgets on the desktop** are windows that lie right on it (`on_desktop.rs` in `hub-ui`): in front of the wallpaper and the icons, behind every other window, without a place on the taskbar or in Alt+Tab. They take the keys only while somebody types in one of them, after a click on a field or on a plus sign. "Show desktop" brings them along with the desktop. `OnDesktop::open` takes a place on a screen and a view, and `on_drag` says when somebody drags it, which starts where nothing in the widget wants the pointer for itself, such as a field with text to select. The wallpaper is no secret, so the window draws the part that is behind it and lays clear glass on that, which costs nothing while nothing changes. The glass is light or dark like the app. `HUB_WALLPAPER=photo.jpg` shows them over that picture, in front of all windows, also on Linux, as `cargo run -p hub-ui --example widget` does.

**There is one set of widgets**, in `hub-widgets-ui`, for the desktop, Home, the start window and a tablet on the wall. `Kind` is what a widget can show, and `Extent` its size: small, medium or large, on a grid in which two small ones with the gap are as wide as a medium one. `Face` draws it in whatever room it gets, with what the part of the app that it is about brings, such as `events_widget` in `hub-calendar-ui`, and these share their names, rows and large numbers (`home_tile.rs` in `hub-ui`). A new kind needs a line in `Kind::all` and in each `match` that then no longer compiles, and is everywhere at once. `Kind::of_thing` and `Kind::thing` say which `HomeThing` of the hub it is, for where the hub chooses: on Home, and in the widget "For you". Everybody who walks by can read a widget, so private things are counted and not shown.

People always choose themselves what they want. On a desktop they put the widgets where they like, and on Home they say what is there and how large (`Wish`), which goes before any choice of the hub. On the desktop, `Widgets` knows which ones somebody has on this computer and keeps that in `widgets.json` in their own folder. It starts with the section, also when they come in without a window, and closes all windows when they leave. `places.rs` works out where a widget goes after a drop: in line with the edges of the screen and of the others, with one gap everywhere, and never on top of another one. A place is kept from the nearest corner, so what is on the right stays there when the screen changes, and what was on a screen that is gone comes to the main one until that is back. The window to choose them is the section `widgets`, on a desktop as well as for Home (`gallery.rs`): it shows each one as it will be, in every size, with a button that adds or removes it, and whether the hub may show it by itself, always or never. A click with the right button on one leads there too. `is_known` in that file says whether somebody has ever done anything with them.

**Widgets of programs.** Every list has a widget because the program of the to-do lists brings one for each (`widgets()` in `to_do.js`), and any program that the AI builds can do the same. `GET /screens/widgets` lists all that somebody can have, and `Brought` in `hub-elements-ui` keeps that list in the app and asks again when something changes. `ProgramWidget` draws one of them with `Live`, the same view as on a page, in `Room::Widget`: lists have one line for each item, a form waits behind a plus sign, and what needs a dialog opens the page. What somebody checks off stays for a moment, so that nothing moves away under the pointer and a wrong click is taken back with another one (`uncheck`). A widget of a list that is gone closes after a few seconds. For the wall there is `WallWidget` in `hub-posts-ui`, where people read all notes and write one.

**Adding one from where people are.** The page of a list, the wall and a photo have “Show on desktop”. They call `show_on_desktop` in `hub-app/src/on_desktop.rs`, which `hub-widgets-ui` answers, so no page knows about widgets. Where there is no desktop for them, it says “Show on Home” and does that (`show_on_desktop_words`).

**What goes on right now** stands in a small pill at the bottom of the screen, over whatever program somebody uses (`pill.rs`): an event that starts soon, a screenshot they just took, a verification code that came by email, an upload while no window of the app is open. A notification says that something happened, and this says how it stands. A feature calls `show_live` with a `Live` (`hub-app/src/live.rs`) as often as something about it changes, and `end_live` when it is over. It is large for a few seconds, then as small as an icon and a word, and large again under the pointer or when its `stage` changes. Most of them never come, so there is nothing at all on the screen most of the time. It never takes the keys, lets clicks beside it through, and stays away while a program has the whole screen, during a presentation, and from pictures of the screen that others see. Everything in it goes by the choice for notifications (`Says`). Whatever takes long needs nothing of its own: each `Doing` is there too. One that somebody has closed stays away until it is over, also after the app starts again. People turn off each kind (`LiveAbout`) under Settings > Notifications.

**Links and files that other programs open** go to the section that names their kind with `Section::handles` (`handed.rs` in `hub-app`): `mailto:` to Mail, `.ics` and `webcal:` to Calendar, `.vcf` to People. That is all a new kind takes, because the rest goes by this list: `handing.rs` in `hub-desktop` finds the section, `hub-setup` offers the app to Windows for each of them when it is installed or updated (`opens.rs`), and Settings > Default apps says which program opens them now. The app never makes itself the default, people choose that in the settings of Windows. Windows starts it with `--handle <link or file>`, and the app that runs opens it. Such a link or file can come from anybody, so it only fills in a form or shows what is in it, and adds or sends nothing by itself. A link that somebody clicks in the app goes the same way with `open_address`: an address in a message begins an email in Mail when there is a mailbox (`Handles::is_ready`), and only otherwise in another program. Texts do that by themselves, because they all go through `safe_links`.

**Files from other programs** go where `Section::takes` says: a chat, a new email, the assistant or the storage of the home (`takes.rs` in `hub-app`). A new feature that can do something with files adds a `Taker`, and it is in every list of them. `send_to.rs` is the window with that list. The program opens it for `homehub --send-to <files>`, which is what "Send to" in File Explorer does, and so does the pill for a screenshot. A `Taker` only puts files where people can still look at them, and sends nothing. `screenshots.rs` watches the folder where the system saves screenshots, and looks at a new one only to show it in the pill. It stays on the computer until somebody chooses something.

**Whoever sees it needs no notification.** An app that is connected says nothing about who looks, because it goes on without a window. So it tells the hub which chat with the assistant somebody has in front of them (`looks_at` in `hub-client/src/ai.rs`): the one in the tab in front of the active window, while they use the computer. The hub sends no notification about that one, on no device, and one about every other chat that has an answer, a question or a problem. It forgets what is in view as soon as the connection ends.

**Notifications** may be read by anybody near the screen, and stay in the list of the system for days. So each one says what it is about in three ways (`Says` in `hub-words`): name and content, name only, or neither. Each person chooses one on each computer, and it is "Name only" until they do. There is no way to show one without all three. Reminders count as well: the title of an event shows with "Name only" if the calendar is the family's, and not if it is private. While somebody shares their screen in a call there is no name and no content, and on the lock screen of Windows no content, whatever was chosen. Whatever else comes up by itself, such as the window of an incoming call, asks `reveals`.

**Each notification comes from its own app** (`About::app`), such as Messages, with the name and the icon that this has in the Start menu. So people can turn off one app in the settings of the system, or let only that one through. On Windows, `nudge/toast.rs` talks to the system itself. It gives a message a field to reply, lets a reminder with a button stay until somebody has seen to it, and lets danger through “Do not disturb”. A field to reply only comes with “Name and content”, because nobody should answer what they cannot read.

Notifications also stay in the list after the app has ended, such as for an update. Each one carries the `Thing` that it is about, and Windows gives that back with a click. While the app runs, `Nudge::open` decides where that leads. Otherwise Windows starts the app with `--quiet`, and `go_on_with` in `desk.rs` opens the thing, or sends the reply once the chats are open. So whoever adds a notification sets `thing` if it is about one. Without it, a click opens the app that it belongs to. Notifications for somebody else on the same computer are removed as soon as another person signs in. What is still new after a start, such as a post, is remembered in `Told`, so that nobody is notified about it twice.

**Every part is an app of its own.** Each page has an entry with its own icon where the system lists its programs: in a folder of the Start menu, in `~/Applications` on a Mac, and among the applications on Linux. `as_apps.rs` in `hub-desktop` says what there is, which goes by the pages that this person sees, so one that the AI makes gets an entry at once. `parts.rs` in `hub-setup` keeps the entries, only for the installed app, and takes them away with it. An entry that somebody deleted stays away. Whoever opens one gets only that window: `desk.rs` signs in behind it, and shows the door if that needs somebody. The windows from last time come back when they open the hub itself.

**On the taskbar** of Windows, each part of the app is like a program of its own (`taskbar.rs` in `hub-app` decides, the one in `hub-ui` talks to Windows): it can be pinned there, has its own icon, and starts again from there. Windows wants these icons as files, which are painted in the background, and only again when a drawing has changed. A number on the icon says how many new things there are, from `set_badge`, or from `set_badges` in a section whose things can have windows of their own, so that the window of one chat shows only what is new in that chat and the page of all chats the rest. A line under it says how far something is, from `now_doing`. Home, where there is one, speaks for everything that has no window, so nothing is said twice. A click with the right button offers what each section `creates`, and `menus.rs` in `hub-desktop` fills these menus and the one in the Dock of a Mac. The program takes `--open <key>`, `--new <section>` and `--search` for that, and hands them to the app that runs. An app with `HOMEHUB_APP_DATA` or `HOMEHUB_SIGN_IN` is another app to the system, so trying things out changes nothing that somebody pinned.

**The assistant over other programs** (`assistant_panel.rs`) is one of the small windows of `floating.rs`, with the same `Page` as everywhere else in it (`page/panel.rs` in `hub-chat-ui`). It begins as a field and gets as high as the chat. It opens from the taskbar, from the menu by the clock, with `--ask`, and where somebody asked something in the search. Within ten minutes the same chat is there again. Questions and answers in other chats are listed over the field and never opened instead of it, because whoever opens it wants to write.

**The field on the taskbar** of Windows 11 (`at_taskbar.rs`, and `taskbar_field.rs` in `hub-ui`) is a window that belongs to the taskbar, as Windows has no place there for other programs. The places it does have, for agents and their tasks, are only for apps that are signed with a certificate the computer trusts. So the field looks for room beside the clock (UI Automation) whenever a window opens or closes, which Windows tells it as it tells the taskbar. It shows only its icon when there is little, hides when there is none, and moves nothing of Windows. It never goes to the free part in front of Start, because the buttons spread over that when the next window opens. Explorer waits for windows that belong to the taskbar. That is why it has a thread that never waits for anything, and another one that looks and paints. Its icon is alive as in the app, but gpui doesn't draw there. So the processor draws it with the same shader into a few pixels of its own (`hub_glass::spark::Pixels`), about 30 times in a second while the assistant works, and Windows gets only the part of the field with the icon. At rest nothing is drawn, and it stands still unless the app shows all effects (`Effects::All`).

**The look.** Behind Home, the start window and the sign-in is the background that somebody has chosen (`Backdrop` in `hub-ui/src/outside`, see below). A picture fills the whole window, and what stands on it lies on glass that lets no more light through than white words can stand, whatever the photo shows. So a window with a picture looks the same in a light and in a dark app, and is drawn as a whole with the colours for that (`over_photo`, and `framed` in `hub-desktop/src/behind.rs` for the frame). If there are people in it, they stay in view in a window of any shape (`Scene::people`). Home behaves like a program and not like a web page: it does not scroll at its usual size, buttons are buttons, and the arrow keys go through what there is to open. `hub-ui` holds the colours, sizes, fonts, controls and the movement. No other crate defines its own.

**Windows look like those of macOS** (`window_glass.rs` in `hub-ui`), by numbers measured on pictures of macOS 27. What people read lies on a solid page (`page_fill`). What is beside it, such as a list, lies right on the ground of the window (`ground.rs`), which is frosted and has a hint of the colors behind the window. Clear glass that bends light is only for what floats in front of something: the Dock and the tiles of Home (`clear_glass`), buttons over a page (`capsule`), menus (`raised`) and dialogs (`sheet`). There is no glass on glass. The greys are those of macOS.

- **How it bends** is worked out and not drawn (`glass.wgsl` in `hub-glass`): along its edge, glass shows what is further inside, the further the closer to the edge, by the curve of a quarter circle. Light gathers in a hairline along the top and the bottom.
- **On Windows the system frosts the ground of a window** while it makes the picture of the screen (`hub-glass/src/screen`), so it is live, moves along with the window and costs next to nothing. The app never gets to see what is behind it, nothing is recorded, and a window stays on screenshots. Only the parts where something shows through are worked out. The way to the picture of what is behind a window is a function that Windows keeps to itself (`private.rs`, found with the help of [ADeltaX](https://blog.adeltax.com)), so there are ways out: without that function, the system blurs what is behind windows in its own way, and if the app ends while it is used for the first time, the next start does without it until the app or Windows is another version (`remember_glass_in`).
- **The frame of a window belongs to the system**: its corners, the line around it and its shadow. The shadow of Windows goes along the corners of Windows, so rounder ones of ours would leave a gap between the two, and nothing drawn there would fit in every case (in use or not, light or dark, any screen). `fit` only tells Windows whether the window is dark.
- **Words read well over anything.** Glass holds back light and dark, and lets colors through (`Through`, `Range`). `Colors::new` works out every text color against the worst that can be behind a window, and tests check that for many accent colors and each setting.
- **Who wants more or less of it** chooses that in Settings > Appearance: with "High" one sees through pages as well, and with "Off", or when transparency is turned off in the system, windows are solid. They are on Linux, too, where no system says what is behind a window. On a Mac, the system blurs it.
- To look at it without Windows, `HUB_GLASS=1 HUB_BEHIND=desktop.jpg` puts a picture behind each window. `cargo run --release -p hub-glass --example window -- folder` measures the glass on Windows, and `cargo run -p hub-glass --example look` draws panes on Linux. After a change in `glass.wgsl`, `cargo run -p hub-glass --example translate` makes the shader for Windows from it.

**Every color is one of macOS** (`hub-colors`): the thirteen system colors (`Hue`), each for light and dark and once more for words (`ink`), the eight accent colors and the greys. The values come from Apple's guidelines and from measuring pictures of macOS 27. No page has colors of its own. The tiles of the icons go from a lighter to a darker one around the system color of the same name, and a test in `hub-icons` compares them.

- `Colors::new` in `hub-ui` gives each color its meaning, and makes it darker or lighter until everything on it can be read. The tests check that for odd accents too. Orange always means that something waits, and red that something is wrong. The number on an icon is red, as on a Mac.
- `accent` is for what has no words on it, such as a switch or a bar. Behind words it is `accent_ground`, which is a little deeper.
- What has a color of its own, such as a calendar, a tag, a line in a chart or a warning about the weather, takes a `Hue`: `hue` for what is filled with it and `Colors::hue_text` for words. `Tint` does that for a color that somebody picked, and makes do with whatever other programs send. People pick colors in `Swatches`.
- The order of the colors in a chart (`paint.rs` in `hub-elements-ui`) was chosen by measuring how far apart neighbors are for people who see red and green the same.
- The AI writes the color names of Tailwind, and gets those of macOS (`palette` in `hub-design`).
- Not from there are the colors of the map, of the sky and of the logos of other companies.

**There are no themes.** The app takes from the system whether it is light or dark, the size of text and whether anything shows through windows, and changes at once when somebody changes it there (`Style::follow_system`). In Settings > Appearance people can choose light or dark for this app alone, or dark from sunset to sunrise (`Appearance`), and the accent color (`AccentColor`). On Windows that is blue until somebody picks another one or "Same as Windows", because the accent of Windows is often one that doesn't go with the rest. On a Mac and on Linux it is the one of the system.

- Things only move behind the sign-in and Home, never where people read or work.
- Whatever a graphics card draws and moves in the app is a `hub_ui::live::Live`, also the weather. It draws in the background, learns how much the card can do, gets slower when nobody does anything, and gives back the graphics card a moment after nobody can see it any more. If the card cannot do it, there is a still picture instead, and Settings > Appearance and Settings > Background say why (`Trouble`).

**Each person has one background** (`Background` in `hub-protocol`), on all their devices: the photo of the day, a photo of their own, or a scene. It never changes the colors of the app. People choose it in Settings > Background, or with "Set as background" on a photo, and the assistant can do it too (`background.choose`).

- *Home and the start window* have it behind everything (`Behind` in `hub-pages-ui`). It is one of the offers for Home (`HomeKind::Background`), so somebody can hide it like everything else there, or choose None in the settings, which is the same. The photo of the day is one of the best that the household shares, and until there are any it is the earth.
- *The sign-in* shows the one of whoever used the app last on this computer, before anybody has signed in. So the photo of the day never comes there, and a photo that somebody chose themselves does (`sign_in_photo.rs` keeps a copy). The page in the settings says both.
- *A scene* is one line in `Scene`, its pictures in `crates/hub-extras/files`, which are downloaded only when somebody chooses it, and a small picture that stands in for it until then. A photo that moves says in `scenery.rs` what moves in it: snow, clouds, mist, northern lights, water or twigs. `photos/prepare.py` makes its files out of the original, and the shaders do the rest. `cargo run -p hub-scenes --example look -- /tmp/scenes all` draws them. Nothing in a scene is made up, because people see that at once.

**The earth** is as it is right now (`hub-earth`): the sun stands where it stands this minute, the ground is the one of this season, lamps burn where it is night, the stars are the real ones, and the home is in the middle. The air, the northern lights and the light on the sea are worked out in `earth.wgsl`. It has a device of its own (`hub-gpu`) on the graphics card that draws the window, because that one is awake anyway, draws beside the app and hands over finished pictures, so a slow computer never holds up a click. The first pictures tell how fast the computer is: a weak graphics card draws fewer pixels while everything moves, and a computer without a real one shows a still picture. The earth moves slowly while somebody is there and stands still for whoever wants no animations. It is gone as soon as a photo hides it. Signing in flies down to the home. The pictures of the ground, the lamps and the clouds are NASA's (Blue Marble Next Generation, Black Marble 2016 and Blue Marble, all in the public domain), and `examples/prepare.rs` makes the files in `pictures` out of the originals. The stars come from d3-celestial (see `LICENSES.md`). `cargo run -p hub-earth --example look -- out.png 59.9 10.7 2026-06-21T03:00:00Z` draws one picture, to try things.

**What there is to open** stands on one bar at the bottom of Home, and in the same order in the search: every page, always in one row and in the same place (`dock.rs` has what is on it, `home/dock.rs` draws it). There is nothing to unfold. It looks and behaves like the Dock of a Mac: the name of a page is above its icon while the pointer is there, a dot says that it is open, each has the icon of an app (`Launcher` in `hub-ui`), and in a narrower window they are smaller. Only in a very narrow one the bar scrolls. In the search, which is like the Start menu, they are called apps, because each opens as one. Everywhere else Calendar, Photos and the pages that the AI makes are pages, and the apps are programs that somebody else made, such as those under *Connected apps*. An icon gets darker while somebody presses it, and hops when something new arrives in its page. Nothing grows under the pointer. Whoever drags one sees the others make room on the way, and nothing is saved before they let go. That is part of the same `Arrangement` as everything else about the pages, and there is no other way to arrange them: Settings > Customize shows and changes the same, it is the same on all of their computers, their AI can do it, each change can be undone, and an owner can arrange the pages for everyone. `arrange` in `hub-app` shows a change at once and tells the hub. Every section says what it is for with `.about("…")`, for the search and the menus. A feature is on the bar from the first day, even if it only becomes useful later, for example when another home is connected. Nobody should be surprised by something new in the app. Whoever doesn't use a page hides it.

**What is on Home** is chosen anew when there is a reason, and only the bar has a place of its own. Every part of the hub that has something for it says so with `Offers` in a file called `for_home.rs`: what it is, in which sizes it can be, what it says right now, what that is worth, and why, in one sentence for people. A photo is such an offer like any other. An offer also lists what it is about (`Offer::tells`), so that nobody reads the same twice: when the summary of the day names an event already, a line about it is worth little (`say_once`). To put something new on Home, add an offer, a `HomeKind` with a name in `hub-protocol/src/front.rs`, and a `Kind` in `hub-widgets-ui`. A program that brings widgets needs nothing of that, because `hub-screens` offers each of them.

- `hub-front` puts the page together. The assistant (the small model) is asked once for each *situation*: the part of the day, weekend or not, and what the offers are worth. It is asked ahead of time and the answer is kept, so Home opens at once and looks the same as long as nothing important is different. Until there is an answer, and without an AI, plain rules choose (`by_rules`), or the last page stays and only news is added (`until_chosen`). Within a part of the day, `steady` takes back what a new choice changes for no reason: what is worth the same as before keeps its size, its place among the others, and the picture behind it. What somebody opens at which time of the day helps to choose. `examples/choices.rs` has a real model choose in made-up situations and scores that, for a small part of a cent each.
- What somebody decided themselves (`Wish`: always or never, and in which size) counts more than any choice, and what is urgent is always there. Whoever chooses a background wants to see it there, so that counts as a decision too (`Offer::chosen_at`). Whatever they decided last wins (`decided`). A click with the right button says why something is there and who chose it, and offers all of that and the size, and so do the deeds `home.page` and `home.wish` of the assistant. The window with the widgets says for each why it is there now or why not (`HomeOther::why`), and the settings of Home when the assistant chooses, and what it gets to see for that. If "Update automatically" is off, the page stays as it is. A page that somebody has hidden from the app has nothing on Home either (`HomeThing::page`, `Screens::left_out`), and one that a screen of the AI stands in for leaves its place to that screen.
- In the app, `Front` in `hub-day-ui` keeps the page still while somebody looks at it. What was chosen in the meantime waits until they come back to the window. Only what is no longer true goes at once, and what is urgent comes at once. So does what somebody brings back with *Undo*. The first things wait for each other and come together.
- **Home is like the desktop of a Mac**: a whole and sharp picture, and on it the greeting, one row of panes and the bar. There are four panes at most, all of them equally high, and they fill the row together (`stand` and `shelf` in `hub-ui/src/shelf.rs`). What needs attention is always one pane with up to three rows. That includes what is left to set up, which is a notice like any other (`set_up.rs` in `hub-server`). An offer says in `HomeSize` how much it has to show, and that or what somebody chose decides how wide its pane is (`home/tiles.rs`). In a narrow window there are more rows. When a pane comes or goes, the others glide to where they stand then. Nobody arranges any of that by hand: people decide what they want to see and how large, and the hub does the rest. A view gets the room that its pane has (`HomeTile::inside`) and shows as much as fits well. All of them use the same names, rows, large numbers and icons (`home_tile.rs`). On a photo, panes are clear glass and what is on them is white.

**Nothing personal is on Home**, because somebody else may look at the screen. No offer has anything in it that somebody wrote: no chats, emails, letters or posts. The one exception are the notes on the wall, because they are written for everybody who walks past, as on the door of a fridge, and the place to write one says that everyone at home sees it. Something in a private calendar is a "Private event" (`Plan::covered` in the app, `brief.rs` on the hub), private notices are only counted, and the private screens of the AI say nothing there. "Needs attention", which opens from the bell, shows them after a click, until it is closed again.

**The icons** are our own (`hub-icons`). `drawings.txt` describes them on a grid of 24 by 24, a few words for each shape, and the program draws each one for the number of pixels it gets on this screen: edges and lines lie on whole pixels, and details that do not fit are left out. So they are as sharp at 150 % as at 100 %. Every icon is drawn in lines in the color of the text, with a detail in the accent color, for menus, buttons and lists. Things, such as a calendar, are also painted, in the colors of macOS: the weather, a folder, a heart. A large icon that is not given a color shows itself that way, and a small one with `.painted()`. The painted ones share one small family, blue in three depths with grey and white. Amber, red and green are only there where they say something, and amber is never next to blue. Tests keep it at that. On a button that has a color itself the lines are all in one color, without anybody asking for it. A new icon is a few lines in `drawings.txt`, and `cargo run -p hub-icons --example sheet -- /tmp/icons.png 16,24,48 calendar` shows it. The hub uses the same list, so the AI knows which icons it can give the screens it makes.

**Whatever is a part of the app has the icon of an app** (`AppIcon` in `hub-ui`), as macOS 27 draws them: a tile in a color of its own, with light on its upper and lower edge, and layers of white glass on it. It stands for a page wherever one goes there: on the bar of Home, in the search, in Settings, in the title and the tabs of a window, and as a file in the Start menu, on the taskbar and in the Dock. `on green` in `drawings.txt` gives a thing its tile. The shapes after that are what lies on it, in `glass`, `mist` and `pane`, which let more and more through, and `hole`, where the tile shows. Without any, `app.rs` makes glass out of the painted version, so an icon that the AI picks for a page fits in as well. In Settings > Appearance people choose between the four styles of macOS (`IconStyle`): Default, Dark, Clear and Tinted. The files for the system are painted again then. In a sidebar, on a toolbar and in a menu there are only lines, as on a Mac. After a change to `homehub`, `cargo run -p hub-icons --example app_icon` writes the icon of the programs.

**The assistant** has one icon everywhere: a big sparkle and two small ones, the sign that people know for AI. Nothing else gets sparkles, so that they keep that meaning. They have colors of their own too, blue to violet, rose and sky blue. In menus and on buttons it is `Icon::Assistant`, also for everything that is done with AI. Where the assistant itself is meant, and while it works, it is `AssistantIcon`: three lights of liquid glass that show what it does.

| `Mood` | What the lights do |
|---|---|
| `Resting` | They are the icon as it is drawn, and need no frame at all. |
| `Listening` | They melt into one drop, and every letter that somebody types runs through it to its middle. After a few seconds without one it goes to sleep and needs no frames either. |
| `Thinking` | The big one turns by a quarter again and again, and the small ones go around it and melt into it on their way. |
| `Speaking` | The big one grows with every word of the answer, and sparks fly off. |

At the end they spring back with a glint. `spark/moves.rs` in `hub-glass` says where they are at any time, without a window, and a spring carries whatever was moving over to what comes next, so nothing jumps when it changes its mind. `spark.wgsl` draws them for each frame of the screen, on Windows translated like the other glass (`cargo run -p hub-glass --example translate`). The page around the icon is not built again for that. The colors come from the drawing of the icon (`hub_icons::parts`), and a test in `hub-ui` checks that the lights rest where its shapes are. `cargo run -p hub-ui --example assistant_icon` shows all of it, and counts how often the page is built.

**One icon in a window is alive.** In a chat with the assistant it stands at the end and stays there, so it listens to what somebody types, thinks, speaks and rests in one place (`Timeline`). In the small window it does so in the field, and in a chat between people next to the answer. What the assistant does in between has the icon of the thing that it does. The start page has a large one, and an `AssistantLight` lets it glide from there to its place in the chat with the first words. `Talk::doing` says what the icon shows.

**Movement** answers at once and never makes anybody wait. What follows the pointer is a spring, so that it can change its mind halfway. If the system is set to show no animations, there are none. Each step of a mouse wheel is a short glide in every window (`glide.rs` in `hub-ui`), and whatever scrolls has nothing to do for it. Something where a step of the wheel is one thing, such as an hour of the weather, has `takes_steps()` in it.

**One page becomes the next.** A page knows nothing when it opens, because everything is with the hub. So the page that is there stays until the next one has what it needs, and then one fades into the other (`turn.rs` in `hub-ui`). Whoever has a place where pages take turns gives it to `turns(id, page, window, cx)`, or to `Turn` if the pages are not views. Everything that goes through `online` is waited for by itself. Only what doesn't ask the hub, such as a picture from the disk, keeps a `Coming` until it is there. A window does the same before it shows for the first time (`Arrival`, in `windows.rs`). After a quarter of a second the new page comes anyway and says what it is waiting for, because whoever clicks wants an answer. What came with a page doesn't appear by itself, so `rise` does nothing on a page that has everything.

**What the hub does by itself says how, where it does it.** The last line of its card is `Details`, closed until somebody opens it: `Details::new(id, DetailRows::new().lines("Schedule", …))`, with the same names everywhere (Schedule, Includes, Kept, Location, Encryption, Provider). The page Activity then says what came of it. Everything that unfolds has the same arrow, which turns: `fold_arrow`, or `Button::unfolds` on a button.

**People see what a choice leads to before they pick it.** An option in a list says it in a few words under its name (`Picked::note`), and one in a row of buttons while the pointer rests on it (`Segmented::notes`). What the picked one means also stands beside it.

**Everything that scrolls has a scrollbar**, and it is always there, so that people see that there is more. Write `.scrolls()` instead of `overflow_y_scroll()`, `.scrolls_sideways()` for a row, and `with_bar(list, &handle)` around a `uniform_list` or `list`. The bar gets wider under the pointer, and it can be dragged. `.bar(false)` is only for a place that shows in another way where it is, such as the years beside the photos.

**Nothing jumps.** Whatever comes, goes or changes its height inside of a page or a dialog goes into `smooth(id)` (`hub-ui/src/smooth.rs`): what is below glides instead of jumping, while clicks and typing work from the first moment. `in_gap` takes the gap of the parent along. A small question that belongs to a button opens next to it with `flyout`, so that the page stays as it is. Rings for waiting stay away for the first 300 ms, because most things are there by then. To check something, film it (`ffmpeg -f x11grab -framerate 60`) and look at the frames one by one.

**Lines go to their new place.** A list whose lines can come, go or move is `in_order("devices", gap, lines)` (`hub-ui/src/order.rs`), where each line has a key that stays the same, such as its id. When a chat gets a message, it glides to the top and the others make room. A tree is `branches(id, gap, lines)`. A `uniform_list` only draws what is in view: its page keeps an `Order`, tells it the keys before each time it draws the list, and draws each cell with `Order::cell`, see Files.

**A cover grows into the page that it opens.** The cover of an album is on its card and at the top of the album. On both it is `travels(key, size, draw)` (`hub-ui/src/travel.rs`) with the same key, and `draw` gets the size that it has on the way (`photos/front.rs`). It only comes from what was just clicked, and goes back there. When the album opens from the sidebar, its cover is simply there. Pictures of people, signs and icons don't fly from one page to the next, because they don't on a Mac either. The only one that does is the picture of somebody who signs in.

**What is moved glides to its new place.** On a page that isn't a list, such as a month with its events, each thing goes into `settling(id, look, …).item(key, spot, …)` (`hub-ui/src/settle.rs`). When its spot changes, it glides there, also when somebody else moved it on another device, and something new comes into view softly. See `month.rs` and `week.rs` in `hub-calendar-ui`.

**A page about somebody looks like them.** `screen_about` (`hub-ui/src/ambience.rs`) puts the colors of their picture behind the top of the page. `screen_behind` lets a map or a large photo reach up behind the toolbar. A page of the wiki has a sign (`hub-wiki-ui/src/sign.rs`): the face of whoever it's about, or an icon that fits its name.

**Something done gets a small reward.** Everything that people tick off is a `Tick`, and it gives off a few sparks. A heart does the same with small hearts. Both are `cheer` (`hub-ui/src/cheer.rs`), which is over after half a second and never keeps anybody waiting.

**A setting is found by its name.** The search in Settings and the one of the app know every `Part` of a page. The page marks the same words with `place`, which a `row` and a `heading` do by themselves. Whoever goes there sees it light up.

**Esc leaves things as they were.** Make every “Cancel” with `Button::cancel`. As long as it's shown, Esc does the same, wherever somebody types. In a dialog Esc closes a question inside it first.

**What it costs** counts as well, because the app is open all day. The picture is only drawn again when something in it moves, and only while the window is the one in use. Three things to know about gpui: a view can be drawn again without the one around it, so what it depends on has to be in an entity or a global, which gpui remembers that it has read. A view inside `.cached(...)` loses its window buttons on Windows, so only what lies below the title bar may be in one.

**Several people on one computer** each have their own place in the app (`People` in `hub-client/src/here`), with their own device key and session, kept in the credential store of the system (`hub-desktop/src/remember.rs`). Everybody chooses what it takes to come back (`WayIn`): a code of four digits, a passkey, their password, or nothing. Without anything, their session stays in the store. Otherwise the hub ends it as soon as they leave, so nobody gets in with what is on the disk.

**A code** is another way to sign in, only for one person on one device (`hub-vault/src/codes.rs`). It works like the password: with OPAQUE, so the hub never sees it, and it opens a copy of the account key that is only on this device. The hub counts the tries. After five wrong ones in a row only the password gets in, and with it the code works again. Signing the device out from another one ends it, and so does a new password from a link. The price of four digits is that somebody with the files of the hub *and* the unlocked credential store of the device can try all of them. Either of the two is not enough.

**A passkey** signs in without a name or a password: with Windows Hello, a phone or a security key. `hub-passkey` talks to the system, `hub-server/src/passkeys.rs` checks the answers with webauthn-rs, and `hub_protocol::passkeys` says what both have to agree on.

- *No domain name.* A passkey belongs to a name on the internet, and a hub at home has none. All hubs share one name (`RP_ID`), and each has an address below it that comes from its key (`origin`). The person signs that address, so an answer for one hub is worth nothing at another. Nobody has to own the name for this to be safe. Phone apps only accept a name that vouches for them, so it is one that we control. Changing it makes all passkeys useless.
- *It opens the account key.* A signature lets somebody in, but does not open what is encrypted. So each passkey also works out a secret (the PRF extension), and that wraps a copy of the account key. The hub keeps the copy and never sees the secret. A passkey that has no secrets is refused when it is made. Windows Hello has them since the update of February 2026 (version 8 of its interface). Before that, Windows only offers phones and security keys.
- *Which hub it is for.* The passkey also carries what the hub is called on the internet, for [browsers](#in-a-browser).
- *Whose it is.* The passkey names the person, so on a computer that several people share it also says who comes. The app remembers which one somebody uses there, and Windows goes straight to it. Where the app does not remember one, Windows says which passkeys it keeps for whom (`kept`), so whoever the app knows is not offered the one for another home, which looks the same. If they have none there, or theirs was removed, the page asks for the password and then offers to make one. Windows Hello belongs to the Windows account: whoever can unlock that can use every passkey in it. People who share a Windows account better use their phones.
- *When it is gone.* The password always works. A new password from a link removes all passkeys, because the account key they open is no more.
- *Trying it out.* `cargo run -p hub-desktop --features pretend-passkeys` has passkeys that agree to everything and are gone when the app ends. Tests use the same (`hub_passkey::pretend`).

**It locks by itself** when somebody with a code or a passkey has not used the app for a while (`lock.rs`). `hub-app/src/in_use.rs` notices keys and the pointer in our own windows, because on a shared computer somebody else may be busy in another app. Whatever people look at or listen to without touching anything, such as a film or a call, holds `stay_on`: then the app stays open, and the computer stays awake. Home in full screen, such as on a wall in the kitchen, keeps the display on without counting as use (`keep_screen_on`), so it still locks when somebody told it to. On Windows it also locks as soon as the screen is locked, because somebody else may be the next one to unlock a shared computer. "Never" covers both. A locked hub has nothing of theirs in memory: no window, no widget and no notification. What came meanwhile is told once they are back. Whoever stays signed in has nothing to lock, and there Windows keeps others out.

**Where home is.** The owner says it once. It is kept in `home`, where the AI can read it, and `HomeLocation` has it for the app. To find an address, the hub asks Photon, which searches OpenStreetMap, and only while the owner is looking for it. If Photon doesn't answer, coordinates alone are enough.

**Who takes care of the hub.** Whoever sets the hub up is its owner, and there is always exactly one. The owner can make others administrators under **People** (`Role` in `hub-protocol`). Administrators invite people, look after those without an account, and change everything that belongs to the hub: settings, updates, backups, plugins and connections. Routes for that take `hub_web::Administrator`, and the app asks `me.role.is_in_charge()`. Only two things are for the owner alone and take `hub_web::Owner`: saying who the administrators are, so that none of them can shut out the others, and the recovery key, because a backup and that key together open everybody's private data. No role lets anybody see what is private to somebody else, and nothing in the hub may make an exception from that. Where this document says that the owner does something, administrators can do it too.

**Children.** Whoever adds a person without an account looks after them (`carers` in `hub-vault`), and administrators always can. When a child gets an account (`Role::Child`), those people go on: they decide what only the person decides otherwise, which is who can find them from other homes and whether photos are searched for their face. They can also sign out the child's devices and make a link for a new password. All of it asks `Vault::decides_for`. The owner of the hub does not come into it, unless nobody is left who looks after the child. The account is as private as any other, with one exception that cannot be avoided: whoever has the link for a new password can sign in with it. So the invitation says that, the child gets a notification for every such link, and every device is signed out when it is used. The assistant knows that it talks to a child, how old it is and whom to send it to (`children.rs` in `hub-agent`), and does not pass on what it hears. One day the parents hand the account over, and it is like any other. That cannot be undone, and nobody can turn the account of a grown-up into one of a child.

**When somebody leaves**, an administrator removes the account under **People** (`removed.rs` in `hub-vault`). Nobody can sign in to it any more, every device and connected app is out at once, and the hub does nothing more for it: no mail comes in, no connected calendar or photo service is asked, and the assistant stops working (`remove_account` in `manage.rs`). Everything in it stays, so an administrator can restore it. In the database of the accounts, `users` has all of them and the view `accounts` only those in use. Whoever asks who lives here means the view. The owner cannot be removed, and only the owner removes an administrator.

**Emergency access** is for the day when somebody cannot be asked any more. Nobody has it by default, and no administrator can give it: a person chooses a contact and a waiting time (`emergency.rs` in `hub-vault` and in `hub-server`). The contact requests access in the app, the person sees that every day until they deny it, and when nobody does, the contact can export what is private to them: files, photos, calendars, contacts and the wiki. Emails, messages, chats with the assistant and what a group shares never go along. The time counts in hours in which the hub was on, so neither switching it off nor setting its clock nor an old backup makes it shorter. Every request of the contact then says whose things it is for (`EMERGENCY_HEADER`), and the gate of `hub-web` lets it through only if it reads something on the short list `is_in_copy`. A new kind of thing that belongs into the copy goes there and into `export_in_an_emergency`. The person can always see whether there is a copy (`exported_at`), on Home and beside the contact, also after the access has ended. The assistant can see all this and change none of it, because it reads what strangers write.

**When an account is deleted for good**, an administrator asks for it, 30 days after the account was removed at the earliest. Nothing is ever deleted without somebody asking. `erase.rs` in `hub-server` calls every part of the hub that keeps something for an account: `forget` in chats, mail and connected services, `forget_owner` for the files, and `forget_all_of` for the databases that only this account had, its wiki and its part of the index. The vault notes first that it began (`deleting_at`), so that a hub that was switched off in the middle goes on, and lets go of the account last. What somebody shared stays, and so does the person. Backups lose the files with their next run, but a snapshot from before still has the databases until it makes way for newer ones, which takes up to a year. **A new part of the hub that keeps something for an account has to be added there.** The test in `deleting.rs` looks for the id of a deleted account in every column of every table and fails if one was forgotten.

**What people look like.** Everybody chooses their own picture, and the owner chooses for those without an account. The hub cuts it to a square of 512 pixels without anything else that was in the file, and keeps it in the vault: the AI cannot change it, and going back to a restore point does not bring back an old one. `hub-app/src/faces.rs` holds the pictures of everybody in memory and hears at once when one changes. Only those of the people who use this computer are also in a folder, for the page to sign in. A page writes `Avatar::new(name).of(person)` and gets the picture, or the initials when there is none. It asks by id and never by name, because somebody in another home may have the same name. `hub_files_ui::choose_picture` is the window to choose one.

**What contacts look like** (`pictures.rs` in `hub-contacts`). The first of these that there is counts, and `ContactPicture::from` says which one it is, so the app can say it on the page of the contact:

1. The one that somebody at home chose, also in the phone that the contact came from.
2. The one that they chose themselves in a connected home. The hub finds them by their whole name if only one person there has it, and somebody can say who it is, or that it is not them.
3. The one that was found: their face in a photo in which somebody tagged them (`look_like` in `hub-files`, only if everybody who sees the contact sees the photo), the logo of a business, or one that the assistant found on the web.

Everybody who sees a contact sees the same picture. It is in the database `contacts`, which only the server reads, and it moves with the contact when somebody shares it. Whoever takes a picture away does not get it back by itself. A wrong face is worse than none, so the hub never guesses what a person looks like. The assistant looks when somebody asks (`found.rs`): the page has to name the contact, the picture has to be on that page, and only one person can be in it. It asks first if that could be somebody else with the same name.

**Logos** (`hub-logos`) come from the website of the company, and nobody else hears which companies a family has to do with. The hub looks where phones and browsers look for the icon of a website, and at what the company says in its DNS record for mail (BIMI), and draws it as a square of 192 pixels, on white if it would not be seen otherwise. It looks again after 60 days. Activity says which websites it has asked.

There can be thousands of contacts and companies, so the app gets their pictures once somebody would see them (`Faces::get_with` in `hub-ui`). A page writes `Avatar::new(name).of(contact)` as for anybody else.

**The weather** comes from Yr, the service of the Norwegian Meteorological Institute, once the owner allows the hub to ask (`hub-weather`). It names a place in hundredths of a degree, about a kilometre, because less is wrong in the mountains and by the sea, and says nothing about the family. All apps and calendars share one answer. It is kept in files, asked for again when Yr says that there is something new, and only while somebody looks at that place. Days that are over stay for a year. Whether it may ask is kept in the vault, because the AI could change it in `home`. A weather calendar is a `Provider` with a place, and there can be any number of them. The sun is worked out in `hub_dates::sun_on` and needs nobody. In the app, `hub-weather-ui` fills the window with the sky over the place (see below). The days and hours lie on glass in front of it, and dragging the sky or the hours, the wheel, the arrow keys or a click on a day go through time. `time.rs` knows which moment that is, and `track.rs` where it is on the strip of hours. The name of the place in the title bar opens a list with home and every place with a weather calendar (`Side::under_title` in `hub-ui`), so adding one there or in the calendar is the same thing. `cargo test-home --pretend-weather` makes weather up.

**Beyond the forecast** there is what is only known in some places or matters now and then, as `Forecast.more`. `around.rs` in `hub-weather` asks the Meteorological Institute for the rain of the next 90 minutes, as the radar sees it coming, and for three weeks (both in the Nordic countries), the air quality (Norway) and the sea. The rain is asked for every five minutes, but only while somebody looks at the place. `radar.rs` corrects the hours with it, so that their symbols, what `Forecast::turn` says about when it stops, and the chart of those minutes agree. `alerts.rs` asks for what everybody is told at once: all official warnings, and from NOAA how restless the sun is. The hub finds out by itself which of it matters to a place, so neither service hears of any. How far south the northern lights come is worked out in `hub_astronomy::aurora`, from the magnetic latitude of the place. None of it holds up the forecast: it arrives a moment later, as news. A service that knows nothing of a place is asked again after a day. `met.rs` speaks with all of them, with the times and the "changed since" that they ask for, and a name that says nothing about whose home it is. `noticing.rs` tells everyone at home about warnings, and about northern lights in a clear night. A warning and what `hub-day` reads in the forecast about the same weather are one notice. Pollen is left out, because nobody offers it openly, and so are bathing temperatures, whose key needs a name and an address.

**The sky** (`hub-sky`) is worked out from the forecast, without a photo or a drawing in it. `air.wgsl` follows the sunlight through air, haze and ozone, which gives the blue of noon, the red of the evening and the blue hour. `clouds.wgsl` sends the light through low clouds made of noise from `noise.wgsl`, with the middle and high ones as thin layers behind. They are drawn with a quarter of the pixels, and each picture keeps most of the last one, so few steps are enough. `behind.wgsl` and `stars.wgsl` have the sun, the moon with its phase and the real stars, `aurora.wgsl` looks up through the curtains of the northern lights, and `finish.wgsl` lets rain and snow fall with the wind, adds fog and lightning, and frosts the glass. Where the sun and the moon stand comes from `hub_dates::{sun_stands, moon_stands}`. The picture looks south, or north for whoever lives south of the equator, so the sun goes the way it does outside. Lightning glows and fades, because flicker hurts some people. `living.rs` in `hub-weather-ui` says what comes next, and a `Live` keeps it moving: with every frame of the screen for rain and snow, a little less often for clouds, and still for whoever wants no animations and without a real graphics card. `echo "noon 59.9 10.7 2026-06-21T11:00:00Z low=0.4 wind=4" | cargo run -p hub-sky --example look -- folder` draws pictures, to try things.

## Finding the hub

Apps find the hub on the network by themselves. It says that it is there with DNS-SD over multicast DNS (`_privatehomehub._tcp`), the way printers do, and mentions only its key, not the name of the family. `--unlisted` keeps it quiet, and a hub that only listens on its own computer says nothing.

Anybody on the network can claim to be a hub. That does no harm, because the app only talks to one that proves it holds the key, and signing in fails if it is not the hub that knows the password. When the known addresses stop answering, the app looks for the same key at a new one and remembers it.

On Windows the app asks Windows for the hubs it knows of instead of listening itself, so that no question from the firewall comes up.

## Keeping the hub running

`homehub-background` is a small program without a window, the keeper. It starts `homehub-server` next to it with the settings it got itself, starts it again when it ends by itself, and takes care of updates. The hub notices when its keeper is gone, and stops then. `homehub-server autostart on` makes the system start the keeper with the computer. The owner has a switch for that in the app. `homehub-server stop` stops both properly.

**The installed hub has an account of its own** (`hub-service`). Whatever somebody starts on a computer can read everything that they can read: a game, a script from the internet, and a command that the AI runs for them. In the account of a person, all of that could read the whole home, with what is private to everybody else in it. So the installed hub belongs to nobody. On Windows it is a service with a virtual account, `NT SERVICE\PrivateHomeHub`. On Linux it is a service of systemd with a user `homehub`, whom nobody can sign in as.

| | Windows | Linux |
|---|---|---|
| Programs | `C:\Program Files\Private Home Hub` | `/opt/private-home-hub/bin` |
| Data, only for the hub | `C:\ProgramData\PrivateHomeHub\data` | `/var/lib/private-home-hub/data` |
| What every app may read | `public` next to the programs | the same |

- Only the hub, the system and its administrators get to the data. Nothing can keep out an administrator, who can change every program on the computer.
- The hub may replace its own programs, so an update asks nobody. Everything else about it takes an administrator: installing, removing and stopping it, and whether it starts with the computer. On Windows, whoever sits at the computer may start it, so the app can do that when the hub doesn't start by itself.
- The hub gets to nothing that is for one person alone, such as a folder on their desktop or a network drive that they connected. Whoever wants backups there makes a folder that the hub may write to.
- Disks that somebody plugs in are for the hub as well. Windows shows them to everybody. On Linux, only the user who asks for one gets to it, so the hub asks itself, through udisks (`disks.rs`). It does so when the owner looks for a disk, and whenever one that it knows is missing. If the desktop of that computer has the disk, the hub takes it when the owner chooses it.
- `recover`, `restore` and `restore-points` work on the data. On Linux, `sudo homehub-server restore-points` becomes the user of the hub first, so that everything stays its own. On Windows they take a terminal that was opened as administrator.
- On Windows, the keeper ends with an error when a newer one is to take its place, and Windows starts that one a second later. The firewall lets in the hub and nothing else.

A hub that somebody builds and starts by hand, or installs with `homehub-server install --user`, runs in their own account, as does every hub on a Mac so far. The system starts it when they sign in, and on Linux also when nobody is signed in (`hub-autostart`). It stops when somebody asks it to over a pipe that only the same user can open.

`homehub-test-home` listens on ports of its own (7444, and 7481 for other apps), so it can run next to a real hub. An app started with `HOMEHUB_SIGN_IN` goes there and keeps its files in a folder of its own. On Windows, an app that keeps its files apart (`HOMEHUB_SIGN_IN` or `HOMEHUB_APP_DATA`) says "Test copy" in every window and in the taskbar, so nobody takes it for the one they live with. `HOMEHUB_MARK` changes these words, on every system, and `HOMEHUB_MARK=off` takes them away.

A hub that cannot start writes the reason into `trouble.txt` in its data folder, because nobody reads the log of a program without a window. The installed hub also writes it where every app may read it. An app on the same computer finds it with `hub_client::local_trouble`.

The log is in `logs` in the data folder, and the one of the keeper in `update-hub` next to the programs.

What a part of the hub does in the background, such as fetching mail, is a job (`hub-server/src/jobs.rs`). `work.rs` beside it hands it over with `Jobs::keep`, under the name of the page in the app that it belongs to. After a crash the job starts again, first after a second and then after longer pauses, up to ten minutes. If it crashes three times in a row, the owner and the administrators see a notice on Home. So a job has to be able to start again: it reads what is left to do from its database, and it doesn't take anything out of its struct that it needs the next time. Work on many things, such as mailboxes, letters or photos, catches a crash for each of them, so that one bad photo doesn't stop the others.

Only one hub can use a data folder. If the last one was killed, the next one finds its PostgreSQL still running, stops it and starts its own.

## Installing

The app belongs to the user who installs it, so it asks for no administrator and can replace itself later. It is in `%LOCALAPPDATA%\Programs\PrivateHomeHub`. The hub belongs to the computer, so it takes an administrator once, see [Keeping the hub running](#keeping-the-hub-running). Nothing that installs, updates or removes programs touches the data.

- **The app.** `PrivateHomeHubSetup.exe` (`hub-installer`) holds the packed app, unpacks it into a temporary folder and starts it with `--install`. The app then puts itself in place, adds itself to the Start menu and to the list of apps in the settings of Windows, and opens from there. It asks nothing, because everything there is to choose comes in the app. `--uninstall` takes the programs away again, which is what the settings of Windows call.
- **The hub.** `homehub-server install` is the only thing that puts a hub in place: it gets the programs, stops the hub that may be there, starts the new one, and waits until it runs. Everything else only brings that program to where the hub is to live. `hub-setup` does that for the app, on the same computer or on a small one that it reaches with SSH, such as a Raspberry Pi. `scripts/install.sh` does it for whoever prefers a terminal. With `--for-app` it says how it goes in lines of JSON (`hub_protocol::setup`), and at the end the link with which the owner makes the hub theirs. That link is a secret until then, so it is only ever handed to the app that asked. On Windows, the app starts the program with the rights of an administrator, for which Windows asks, and hears it through a pipe with a random name. Over SSH, it becomes an administrator with `sudo`, and types the password into that if it is asked for.
- **The rest of the family** gets an invitation, which the owner copies under People. It says where to get the app and has the link in it that works once. People paste all of it into the app, which finds the link in there. A build that trusts no release key leaves out where to get the app, because there is nothing to get.
- **PostgreSQL** needs three libraries of Microsoft that a fresh Windows does not have. They are in the package of the hub, and the hub shows PostgreSQL where they are. Our own programs are built so that they need none.

## Updates

A new version must never cost a family anything: not their data, not their evening, and not a call to whoever set it up. So the hub gets new versions by itself, and goes back by itself when one does not work.

**What a version is.** A folder with one package for each part and system, and `release.json`. That file says what is new and holds the fingerprint of every package. It is signed twice, with Ed25519 and with ML-DSA-65, so a quantum computer cannot forge it. Both keys come from one secret of 32 bytes, which only the person who publishes has, in a file. Programs know the fingerprint of the public keys (`TRUSTED` in `hub-release`) and take nothing that is not signed with them, wherever it comes from: GitHub, a website (`--updates-from`) or a memory stick. There can be two fingerprints for a while, so that one key can follow another.

**The hub.** It looks for a new version once a day, checks and unpacks it, and installs it between three and five at night, unless somebody is in a call. The owner can do it at once, or switch the nights off, under Settings, Updates.

1. The old version writes down what does not work already, and stops.
2. When it is gone, the keeper copies its data aside. Not before, because Windows lets nobody copy what a program still holds open. Photos, files and models are not part of the copy, because no version changes them, so this takes seconds. Without a copy, nothing changes: the old version starts again and says why, and tries it once more in the next night. Then the keeper moves the old programs aside and starts the new ones.
3. The new version changes the databases to its needs and then asks itself for something out of every part of the home, with the eyes of everybody who lives there (`trial.rs` in `hub-server`). Until all of that works, it lets nobody in. So nobody can have written anything yet.
4. If it ends, takes too long, or the computer goes off before that, the old programs and the old data come back, and the owner reads why under Updates. That version is not tried again by itself.

Once a version has let people in, nothing brings old data back by itself, because that would take away what they did since. If a version ends again and again later on and has left the databases as they were, the old programs come back alone.

The service workflow (`service.yml`) does all of this on fresh computers with Windows and Linux: it installs a hub, updates it, gives it a version that doesn't work, kills it and removes it (`crates/hub-server/tests/service.rs`). Run it after a change to any of that.

The keeper is the one that watches, so it is never the one that is new. Its file is replaced once the new hub works, and the new keeper takes over the next time that somebody starts the hub.

**The app** gets new versions from its hub, not from the internet, so it never needs anything the hub does not have yet. It checks the signature itself all the same. It gets them quietly and uses them the next time it starts, or right away when it has no window open. The version before starts the new one, waits until it has shown something, and otherwise puts itself back.

**Years later.** A hub may stay switched off for years, or have its updates turned off, and still has to find its way to the newest version. So a few things never change: where `release.json` is, how it is signed, that programs skip whatever they don't know in it, and the addresses under `/v1/app` and `/v1/helper`. A new field is optional, and an old one keeps its meaning. If a version can't replace all earlier ones any more, for example because an old migration was removed, set `FROM` in `hub-release` to the last version that still has it. It becomes `from` in the release, and hubs that are older install that version first and go on from there by themselves (`Source::next`). For that, versions stay on GitHub for good. A website or a folder has only one version, so the owner reads there which one has to come first. Whoever sets `FROM` for the first time also makes the installers and the restoring of backups check it, because both put the newest version straight onto old data. A backup says which version made it. An app needs no steps, because it always takes the version of its hub. It asks for that before anybody signs in, so it can still update when it is too old to sign in.

**What only some people need** isn't in the app but in packages of its own (`hub-extras`): the models that take out noise and find people in calls, the program that draws diagrams, and the pictures of each background. That is 24 MB less for everybody to download with every version, next to the 67 MB that are left. The app knows the fingerprint of each one since it was built, so the packages need no signature and always fit. It asks its hub for one when somebody needs it, and the hub gets it once for everybody (`/v1/app/extra`). What has come goes on at once (`passing.rs` in `hub-updates`), so the app always shows how far it is. If the hub can't be reached or has another version, the app gets it from where the releases are. Then it stays on the computer, next to the programs, also for later versions as long as nothing changes about it. Until it is there, everything goes on without it: a scene is a small picture that stands still, others hear the noise in a call, a camera that has to hide a room stays off, and a diagram shows its source. People read what is being downloaded where they need it, and in the ring on Home (`awaited` in `hub-app`). An app that somebody builds from source has all of it inside, so nothing about this gets in the way of development. To try it, run `homehub-release extras` and build the app with `HOMEHUB_EXTRAS` set to where the packages are. A new extra is a folder in `crates/hub-extras/files`.

**Small and fast.** Everybody downloads the app, so it is built for size (`profile.app` in `Cargo.toml`), which saves 100 MB. What has to keep up with something is built for speed all the same and is listed there: drawing, photos, videos, sound and encryption. Add a crate to the list if it does a lot of work while somebody waits. The hub is built for speed as a whole.

**Licenses.** Almost every license asks that whoever gets the program also gets its text and the name of whoever made it. `hub-licenses` collects both while it is built: from every package that Cargo puts into a program, and from the files called `LICENSES.md` in our own crates. Such a file is for everything that isn't a package, such as fonts, models, pictures and tables. Whoever adds one of those writes it down there, and the file in `hub-ui` shows how. The app shows all of it in Settings, Updates, and the hub and the helper print it with `homehub-server licenses` and `homehub-helper licenses`. `cargo test -p hub-licenses` finds a license that nobody has checked yet. Private Home Hub itself is under the AGPL-3.0. We don't use anything that is only under the GPL all the same, because then we could never choose a freer license.

**Publishing one.** Write what is new into `NEWS.md` and start the workflow Release on GitHub with the version, such as `0.2.0`. It builds the programs for all systems into a draft. At the same time it runs all tests (`tests.yml`, which can also be started alone), and installs and starts a hub on every system. Without a version, the same workflow only builds and tests. `scripts/release.ps1` checks that GitHub has built every file from that very commit, signs them with the release key on the computer of whoever has it, and makes the version public when told to with `-Publish`. Only then does GitHub add the tag, such as `v0.2.0`. Only a small description of the version is signed (`homehub-release describe`, then `sign`), so the key and the packages never have to be on the same computer. Versions start at 0.2.0: whatever somebody builds from source is 0.1.0, accepts no releases, and is replaced by the installer of any of them. `cargo run --bin homehub-release -- new-key <file>` makes a key. Whoever loses it cannot publish anything that the hubs out there accept, and whoever finds it can put programs on all of them.

To make packages of your own, set `HOMEHUB_VERSION`, `HOMEHUB_RELEASE_KEY` (the fingerprint of your key) and, if they come from somewhere else, `HOMEHUB_RELEASES` for the build.

## Files

`hub-blobs` stores bytes and knows nothing about names, folders or people.

- Every file is sealed before it is stored, at home as well. There is one key per audience: one for everyone at home, one for each group, and one for each person's private files.
- A `BlobId` is the fingerprint of the *sealed* bytes. Copying, checking, repairing and archiving therefore work without a key, also for private files.
- Duplicates are found by the fingerprint of the original content, within one audience only. Anything else would reveal what somebody else keeps.
- The store can move to another disk or service while everybody goes on using it. New files go to the new place at once, the others follow, and reading looks in both. Nothing is removed from the old place before all of it is seen to be in the new one. A move can be interrupted, goes on after a restart, and can turn around.
- If the store is with a service, small files (previews, mostly) that were read or added lately are also kept on the hub, sealed as always, up to 10 GB. So walls of photos stay quick and cost nothing.
- An archive holds bundles in cheap, slow storage. The indexes and a copy of the databases lie beside them in quick storage. Without the databases, the files have no names.
- Bundles are rewritten from the copy at home, never by reading the archive, because reading is what costs money there.

`hub-files` gives those bytes names and decides who may see them. Its database `files` is only for the server and never rolled back.

What is written in documents, scans and photos is read once in the background (`texts.rs`), a file at a time and with breaks, because a hub can be a small device. The page of the files finds them by the groups of three letters in them, so a word within a longer word counts, and the [search for everything](#finding-things) by meaning too. The AI reads long documents in parts with `open`: it gets the beginning and an outline of what is where, then asks for pages, or for the places where a word is written (`passages.rs`). A `Viewer` says what somebody may read.

- Everything belongs to one audience: everyone at home, a group, or a single user. Every query is limited to the audiences of the person asking. Somebody else's private file answers like one that does not exist, also to the owner of the hub.
- Every file and album has a row in `entities` with the same id, so everything can link to it: those of everyone in `home`, those of a group in its database, private ones in the owner's private database, never the other way round, because everyone's AI reads `home`. Triggers in `files` note what those rows should be, and the hub brings the home databases up to date. That also works after going back to a restore point.
- Moving something to another audience seals it again with the other key. Whoever sees something can show it to more people. Only those who added it can take it away from someone.
- The trash is emptied after 30 days. Household files stay longer while a restore point from before then exists, because going back would otherwise show photos that are gone. If a person deletes something for good, it goes right away.
- The keys of all audiences are sealed with `secrets/files`. Whoever has full access to the hub's computer can therefore open private files. While an upload is on its way, it lies in the hub's data folder unsealed.
- **Other programs** open files as a network drive (`drive.rs`, WebDAV at `/files/`). At the top are the files and photos of everyone and, if the app may see what is private, those of the person. Photos in no folder are sorted by month. Two files with one name get a mark on the drive, made from their id. A replaced version goes to the trash, once an hour at most, and a program that saves by moving a new file over the old one keeps the old one's comments and tags. What computers leave in every folder (`.DS_Store`, `Thumbs.db`) is only remembered in memory. `dav-server` speaks the protocol, and `cargo test -p hub-server --test drive -- --ignored` runs `litmus` and `rclone` against it.
- Triggers in the database `files` tell `news.rs` about every change, which passes it on to the apps that may know.
- Search first shows what has all words in its name, folder, albums or people, then pictures that show what the text describes. The names of people in the text must be tagged in the picture. Only the audiences of the person asking are ever compared, and vectors are as private as the picture they describe.
- Pictures are understood by SigLIP 2, which runs on the hub's processor. It is downloaded once there is a picture (checked against a known SHA-256). Computers with 24 GB of memory and 8 cores get the large size (4.5 GB), others the base size (1.5 GB). Among 800 photos, the right one is one of the first five for 92% of Norwegian descriptions with the large one and 80% with the base one; for English there is no difference. It uses half of the processor's cores, and leaves memory when idle. Vectors carry the name of their model, so a better one can take over by looking at everything again. They are compared one by one, which is fast enough for a home and needs no extension in PostgreSQL.
- **Speech** (`heard.rs`, `hub-hearing`) in recordings and videos is transcribed on the hub, one after the other, with a break after each that is as long as the work. The text is kept like that of a document, in pages of five minutes with the time of each paragraph, so the search and the AI find it. The model is Parakeet by NVIDIA, which knows 25 languages of Europe and finds out which one it hears. It doesn't know Norwegian, so homes in Norway, Sweden and Denmark also get Pianissimo by Klang AI, which is made from it. The country comes from the address of the home. Where that model is unsure, the European one listens as well, and counts if it is clearly surer. The European one alone is no judge of that: it writes Norwegian down as Swedish and is quite sure of it. `examples/score.rs` in `hub-hearing` measures this with recordings whose text is known: with 25 sentences each, 5% of the Norwegian words were wrong, 8% of the English and 23% of the Swedish ones. A model is a download of about 650 MB once there is a recording, needs 1 GB of memory while it listens, and is let go after five minutes. Two cores need about 10 seconds for a minute of speech.
- **Voice messages** in chats are end-to-end encrypted, so the hub only hears them where an AI is in the chat (`voices.rs` in `hub-chat-ai`). It adds the transcript to the message for everyone in the chat, and answers what was said. Apps show a transcript only if it comes from an AI in the chat, so nobody can put words into the message of someone else.
- **Faces** (`faces.rs` in `hub-vision` and `hub-files`) are found by YuNet and compared by SFace, on the hub. Nobody is recognised until they say so: everybody with an account decides for themselves, the owner for people without one. The hub keeps what a face looks like only for those who said yes, and learns it only from photos in which somebody named them. A face that matches nobody is forgotten at once. What it learns from private photos is used for the same person's private photos and nowhere else. A match is a guess (`confirmed` is false on the tag) until somebody agrees, and a wrong one is not made again. Changing one's mind deletes what was learned and all guesses.
- **Order among the photos** (`order/` in `hub-files`) is kept by the hub and the AI together. The hub decides first, from times, places, names and what SigLIP sees: which photos make an album, which are nearly the same, and which are screenshots or documents. So nothing waits for the AI, and all of it works without one. Then the AI looks (`judge.rs`): whether something is worth an album, its name and cover, which photo of a burst is the best, and what a photo is that the hub is not sure about. It is asked once for each thing. What people choose always counts, and everything can be undone on the page **Auto-organize**.
  - It gets the small previews with the date, the place, the names of people that somebody tagged, and what is in the calendar. The previews are pictures of their own, without the data of the camera. Private photos go to the model that their owner chose for photos (`AiUse::Photos`), and shared ones to that of the home. If nobody can say whose photos they are, no AI sees them (`PhotoJudge` in `hub-server/src/diary.rs`).
  - None of it is sent before somebody has allowed it, see **What the AI may look at** below. Until then the hub goes by itself, and the AI looks at all of it later.
  - It may cost $2 a month for each person's private photos and $2 for all others, those of groups included. More than that waits until someone presses **Send** on the page, which says about how much it is.
  - A model that rejects pictures is only asked for names, in words, and tried again a day later.
- **What the AI may look at** without anybody asking for it right then, such as photos, people allow once (`consents.rs` in `hub-agent`). Each person decides about what only they see, everyone in a group about what is in it, and administrators about what everybody at home sees. Nobody is asked about a group before there is something in it. A model that runs at home may look until someone says no, because nothing leaves the home and it is free. A yes is for the provider that it was given for. If an administrator goes to another one, everybody else is asked again. The answers are in `ai-consents.json` next to the settings, which no AI can change. To add a kind, such as mail:
  - Add it to `AiSees` in `hub-protocol`, with the `AiUse` whose model looks.
  - Get the model from `line_that_sees` in `hub-agent` right before each request. An error there means the same as having no model.
  - Put its words into `ai_sees.rs` in `hub-app`: what it is good for and what is sent. The page shows `AskAiSees` at its top as soon as there is something to look at, and its settings show `AiSeesRows`.
- **Contacts in photos** (`contacts.rs` in `hub-files`) are for those who can see both the photo and the contact. So these tags are in a table of their own, `contact_tags`, which has ids and no names: the names come from the contacts of whoever looks, and nothing that reads `tags` can tell somebody else about them. The search index must not know them either, because all of a shelf is for one audience. Instead, `Only::reach` says which shelves whoever searches can open, and the photos with a contact on one of them are found by name (`look_for`) and by id (`inside`). Contacts are never recognised by their faces, because nobody asked them.
- **Texts** open in a window of the app (`hub-files-ui/src/text`), because many computers have no program for Markdown: Markdown laid out for reading, with boxes that can be ticked, everything else as it is. It is saved while somebody writes. The hub refuses a change to something it no longer has (`Replaces`), and the app then brings both changes together word by word (`merge.rs`), so nobody is asked and nothing is lost. The names of such files are in `hub-ui/src/file_kind.rs`. A text from a mail or a chat opens the same way, through `open.rs` in `hub-app`, only to read. Scripts are shown too, but the system never gets one to run.
- `hub-media` makes the previews, in safe Rust, because files come from anywhere: HEIC and AVIF photos as well as all common ones, and the first frame of a video that shows something (H.264, HEVC, AV1). A frame of an HEVC or AV1 video is wrapped as a HEIC or AVIF photo, so one decoder does both. Previews always have ordinary colours (sRGB), also those of HDR videos. Of a video only the parts that are needed are read, still sealed on the disk. A preview that cannot be made is not tried again; WebM and MKV have none yet.

## The files as a folder of the computer

With **Settings**, then **File Explorer**, everything from Files is a folder in File Explorer. It is not a network drive: every file is listed with its size and date, but its content only comes when somebody opens it (the Cloud Files API of Windows, which OneDrive uses too). What is here also opens without the hub. `hub-sync` does it.

- `Tree` (`GET /files/tree`) tells a computer what has changed since a cursor. Changes, uploads and deletions say what the computer had seen last, and the hub refuses them if somebody else was faster.
- `plan.rs` compares three things: the hub, the disk, and what both had the last time (`books.rs`). It is pure, and says what to do. `engine.rs` does it, and may stop at any point: every step can be done again.
- What changed on one side goes to the other. If both changed, both stay, one with the name of the person in its own. Something is only deleted for everybody if it still is what this computer knew. If more than a hundred things disappear with less than a minute between them, the hub keeps the rest until somebody says that it was meant. What is deleted goes to the trash of the hub.
- **The folder as a whole** is nobody's way to delete things. The books are about one folder, by the number that the disk gave it: if somebody deletes the folder itself, it is made again with everything in it. Before a folder is taken away the books go first, so a power cut halfway leaves nothing that looks deleted. Only one `Drive` at a time looks after a folder, and the next one waits until it is done, such as when somebody signs out and right back in (`Turn`). If a file is only partly here and somebody wrote to it, the folder stays until the rest could be fetched, because Windows would delete that file.
- **Missing is not deleted.** Folders are read one after the other, so a file that is moved at that moment can be in none of them. Before anything is deleted for everyone, made again, or replaced by a new file, the disk is asked where the file with that number is (`Disk::find`). Only if it is gone, it was deleted.
- **A path is not a file.** By the time a step is done, someone may have put another file at that path. So every step also says which file it means, by the same number, and `Disk` opens the file, checks the number and then changes what it has opened.
- What a thing is stands in the file system next to it (`Tag`), so it stays known however it is renamed or moved.
- `drive.rs` listens to the hub and the disk. A system takes part with three traits: `Show` puts the folder where people look for it, `Shown` is a folder that is there, and `Disk` reads and changes it. Windows is in `windows/`. macOS (File Provider) and Linux (FUSE) would be two more.
- **Pictures of photos and videos** in Explorer come from the app, which gets the small ones that the hub has anyway (`windows/previews.rs`). So nobody fetches a thousand photos only to look for one. If the app is closed, Explorer shows the usual sign for photos. Windows keeps a picture for as long as the file has the same date. So the date of a file is when a photo was taken, or when its content last changed on the hub (`edited_at`), if that happened.
- `cargo test -p hub-sync --features pretend` lets several computers with a disk in memory go through storms of edits, lost connections and power cuts, and looks for anything that was lost. In another test someone moves files back and forth between any two things that the engine does. `STORM=<seed>` runs a single one again, and `STORMS=<count>` says how many. `cargo test -p hub-server --test folder` uses a real hub, and on Windows a real folder.
- `hub-desktop/src/drives.rs` has one folder for each person who wants it. Whoever uses the computer can look into them, so they are only for people who get in without their password there. The folder needs the app, so the app then starts with the computer, without a window. Signing out sends what is left and takes the folder away. What could not be sent stays on the disk, and the app says so.

## Bringing an old life along

`hub-import` reads what other services hand out when people leave them: Google Photos, Google Calendar and WhatsApp to begin with, and folders full of photos. Another service is another `Reader`. Everything after reading is the same for all of them.

- It runs on the person's own device, because old chats have to be sealed before the hub sees them, and because a huge export does not have to be stored twice.
- **Doing it again is harmless**, and that is up to the hub. It remembers what each person brought (`brought` in `files`, by a keyed fingerprint of the content, and `imported_events` beside every calendar). What is here is not added again. What was deleted, moved or changed here stays that way. What a newer export says about something nobody touched here is taken over.
- **An interruption is harmless** too. The device notes in a folder of its own what it chose, read and sent, so that it goes on quickly. Without those notes it would only take longer. If the hub is out of reach, the import waits.
- Everything is private until the person shares it.
- What belongs to a photo is a `part` below it: the original of an edited one, or the clip of a live photo. It moves, is copied and is deleted with the photo.
- **Old chats** are not chats of ours, because nobody can prove who wrote what. They can be read and do not go on. The device seals them in pages with a key made from the account key, so only the person's own devices can open them, and neither the hub nor the AI can. Messages are recognised by their minute and text, so exports from different phones, with and without pictures, become one chat.

**Taking everything along** (`hub-export`). An export has everything twice: as files that people and other programs open, and in the folder `For another hub` the way the hub knows it, because most formats leave something out. The `Hub` reader of `hub-import` only reads that folder and the files. The types for it are in `hub_protocol::data`.

- **Tables** come along by themselves, also those that the assistant has made: a copy says how each table is made (`hub_home::take`), and the other hub makes what it does not have (`hub_home::bring`). Rows keep their ids, so doing it again adds nothing, and what is there stays as it is. It only runs statements that make tables, rules and views. `hub-server/src/data.rs` knows what stays behind and who is who: whoever brings a copy is whoever took it, people with the same name are the same, and the others become contacts.
- **Files** get new ids, and the importer puts those into everything that refers to them. So files come first.
- **Chats with the assistant** (`hub-agent/src/moving.rs`) go on in the other hub. Their instructions stay behind, and so do the thoughts that only the account of the provider can read. They count as private, because nobody there knows what was read in them.
- **Wiki pages and posts** are written again. A post keeps its date, and posts only come along if somebody wants that, because everyone at home sees them. Notes that are on the wall come along with them.
- **A new feature is only finished when its things are in the export.** What is in a table of `home` or of a private database is there by itself. Everything else needs a part in `hub-export` and in `hub-import`. The page in the app says what is still missing.

The page for all of it is in Settings (`hub-import-ui`). What it does goes on whichever page people are on, and after the app was closed. Anything else that takes long can show itself in the same quiet way: `hub_app::now_doing` puts a small ring in the title bar of Home for as long as it goes on, and `done_doing` only tells people who have gone on to something else.

**Staying connected** to another system, such as Immich, is the job of `hub-sources`. It runs on the hub, because that is always on. First it writes down everything the other system has, then it brings over two at a time, so an interruption costs little and one photo that does not work holds up no other. It asks for changes every five minutes, and looks at everything again once a week. It only reads there. A change there arrives here, unless somebody changed the same thing here, and what is deleted there stays here. Another system is another `Service`. Google Photos cannot be one: since 2025, apps may only read what they put there themselves.

## Calendar

**Where events are.** Family calendars live in `home`, the calendars only you can see in your own private database. Both have the same tables, and `hub-calendar` opens exactly those two for whoever asks. An event or calendar of somebody else answers like one that does not exist. Moving an event between the two adds it in one database before it leaves the other, so an interruption can only leave it twice.

**Contacts at events** (`guests.rs` in `hub-calendar`) are for those who can see both the event and the contact, as in [photos](#files). Neither of the two databases says that somebody comes, because the others, or the AI in a chat with them, could read it there. It is in the database `contacts`, which only the server reads and which has nothing but ids and what each of them has answered (`Ties` in `hub-contacts`). Everybody else sees the event without them, and leaves them in when changing it. They never go to other homes or into calendar files. Nothing has to follow when somebody shares a contact or moves an event, because who sees what is worked out for whoever looks. People at home are different: everybody knows them, so they stay in `links`. An event with a contact whom not everyone knows is suggested for a private calendar, and the app says so when the title names them.

**Other calendar programs** use CalDAV. For them an event and all changed occurrences of it are one file (`items`). What a file cannot say, such as who is linked to it, stays when a program sends one back. A repeat no program knows, such as every full moon, travels as a list of dates, and is recognised when it returns. Calendars that fill themselves can only be read, and combined ones are left out because everything in them would show twice.

**What a calendar contains** is its `content`:

- `events`: what people and the AI put there.
- `followed`: rows in the same table, which `follow` keeps in line with a calendar file on the internet. It looks every hour, asks only for changes, and events keep their ids, so that what people connected to them stays.
- `connected`: rows in the same table again, which `outside` keeps in line with a calendar in somebody's account at another service, both ways.
- `combined`: everything in some other calendars. Each app user only gets what they may see of them.
- `special_days` and `holidays`: days that `hub-dates` works out. Nothing is stored.
- `provided`: another part of the hub fills it, which is a `Provider` (`provide.rs`): the weather, screens with a `calendar` function such as To-do, and photos. It says what people can choose, and the app draws the form for that. With an `offer`, a calendar with it is there from the beginning. What it returns has a `Look`: an event, something to tick off, a mark beside the date, or photos.
- `shared`: a calendar of another home, see [Other homes](#other-homes). Its rows are in the same table too, and `homes.rs` keeps them in line.
- `live`: a view in the database whose name starts with `calendar_`, with the columns `id`, `title`, `day` and optionally `yearly`. This is how anything with a date gets on the calendar, and birthdays are only the first example. The AI can add another one by creating a view. A view that breaks is reported, and the other calendars still show.

**Holidays** are in `hub-dates/data`, packed by country, for a little over ten years. `tools/update_holidays.py` writes them from the open source library `holidays`. Where a state publishes a list that says something else, the list goes into `tools/official_holidays.json` and wins. Ready-made calendars that no library has, such as flag days, are rules in `ready_made.json`, each with its source.

**Playing videos** (`hub-player`). The hub never converts a video: it is a small computer, and it only hands out the bytes somebody asks for. `lines.rs` reads them in chunks, 24 MB ahead. A video consists of parts that begin with a whole picture, so several threads decode with the processor at the same time, or one does with the graphics card where there is one that can (`hub-video::FilmOpener`, Windows). What is late leaves out the pictures that no others build on. The sound is the clock: `stage.rs` lets time go by, waits when something is missing, and knows which picture belongs to which moment. Sound comes from the index of the video and not from a demuxer, because those stumble over the extra tracks of phones. What cannot be decoded, such as AV1 without a graphics card for it, WebM and MKV, opens in the player people have. `hub-media/src/film.rs` has the index, the decoders and the colours, and photos that move use the same.

**Editing photos** (`hub-media/src/edit.rs`, `hub-files/src/edits.rs`). An edit is a few numbers: quarters, a tilt and a crop, always counted from the photo as it was taken. The hub makes a new file from them, so every program sees the edited photo, and the original stays as a part of it (`edited_from`). The app draws its live preview with the same code that the hub saves with. When and where a photo was taken (`facts.rs`) is only changed in the database, and the towns come from `hub-places`, so nobody outside hears of a search.

**Copies of photos** (`hub-files/src/order/copies.rs`). Every picture gets a print: how light it is in 16 × 16 squares, and its colours in 8 × 8. Copies are found by numbers made from it, in an index, and then compared as a whole. On 200 real photos, all 800 smaller or worse copies were found, and 17 of 800 pictures that were shifted by a hundredth or changed in a small place were taken for one. Photos of the same size from within 45 seconds are never copies. The largest is the original, the others stand behind it, and only people move them to the trash.

**Photos in the calendar** (`hub-files/src/on_calendar.rs`) are the best of each day: loved ones, sharp ones and those with people the family knows, without receipts and screenshots. Whoever looks sees the photos they may see anyway, also in a calendar for the whole family. For many days the best twelve of each are enough, together with how many there are, and somebody who asks for a single day gets all of them. The calendar is in everybody's list, but switched off until they tick it. In the month, photos take the room that the events of a day leave; if there is none, the best one is a small square beside the date. What somebody has ticked stays on their computer (`ticks.rs`).

**The night sky** (`hub-astronomy`) is worked out at home, without asking anybody: where the sun, the moon and the planets stand, and from that the eclipses, the best night of each meteor shower, planets that come close to each other, and the days on which the sun turns around, stays up or stays away. All of it is for one place, because an eclipse in Oslo is none in Sydney. Something counts only if people can see it there: it is dark enough, it is over the horizon, and for meteors the moon does not outshine them. `NightSky` in `hub-weather` makes a calendar of it and adds what the forecast says about the clouds. Rare things are events with a time, and the others are marks beside the date. The tests compare it with another program (astronomy-engine), and the meteor showers come from the International Meteor Organization, whose list needs a look every few years.

An occurrence can carry a `sky`, which says from where to look, when and at what. `SkyPicture` in `hub-astronomy-ui` draws it: the horizon with its directions, the real stars and planets, and a slider through the night. What is too small to see in the whole sky, such as the shadow on the moon, is in a circle beside it, as through binoculars.

**Connected calendars** (`hub-calendar/src/outside`). The accounts of a person are in the safe (`hub-accounts`), and so is which calendar here belongs to which address there. It is in no database, because the AI and the rest of the family could otherwise point somebody's account at another calendar.

- For each event the hub remembers the file as it was when both sides last agreed (`connected_events`). So it knows who changed what, and merges the title, the place, the time and so on one by one. If both sides changed the same, the hub's version wins.
- A change rewrites only the lines of the file that say something else now. Guests, video links and everything the hub does not know stay as the other service wrote them. Nothing is overwritten that changed there in the meantime (`If-Match`).
- A change here goes out at once, whoever made it, because the worker listens to the same news as the apps. Changes there are fetched every two minutes, and every half minute while somebody looks at that calendar.
- When most events of a calendar disappear here at once, they come back instead of being deleted there. What the other service refuses stays here and is reported as a problem of that calendar. A wrong password is not tried again and again.
- Events that came in through an import and turn out to live in a connected calendar are there only once.
- Logins only go to the service they belong to, over an encrypted connection. Neither links nor accounts can lead the hub to devices at home, which `hub-internet` sees to.
- How the hub gets into an account, and what else it does with it, is under [accounts elsewhere](#accounts-elsewhere).
- Another service is a line in `hub-accounts/src/services.rs` if it speaks CalDAV.

**Taking something back.** An app makes up a name for a change it sends (`undo`), and can take the change back with it for ten minutes. The hub keeps what was there before in memory only, for the account that made the change, and refuses if somebody changed the same events since.

**Video meetings.** An event can have a chat (`meeting`), which is where its call takes place and what its link leads to. The app starts one for each new meeting, with the people of the event in it, and names it like the event. *Join* is in the event and in its reminder.

**How events repeat.** Either an iCalendar rule, also in other calendars (RFC 7529), or a `DayRule`: an anchor such as Easter, a full moon or a Hebrew date, and steps from there, such as two days before. Rules are worked out in the time that clocks show and only then placed in a time zone, so a lesson at four stays at four when clocks change.

**What people see.** The month, the week, the day, the agenda and the family are five ways to draw the same occurrences. The family is one day with a row for everyone at home. Behind the hours is the sky of that day where the home is, from `hub_ui::Sky`, so nobody has to look up when it gets dark. The typing bar and the test home use the same reader as everything else, `hub_dates::read_event`.

**Photos in the calendar** (`photos.rs` in `hub-calendar-ui`) take what the events of a day leave free. `arrange` in `hub-files-ui/src/collage.rs` fills that place: it tries the ways in which the best photos of the day go beside and on top of each other, and takes the one that cuts off the least. What stays in view where a photo is cut is its `focus`: the faces of the people who are tagged, or where most is going on in the picture (`focus` in `hub-media/src/looks.rs`). Whatever cuts photos can use both. If a day has more photos than are in view, a number on the last one says how many, such as `+9`, and opens all of them in a window (`show_together` in `hub-files-ui`), which any other part of the app can use too. In a day that is full of events, the number is beside the small square.

**One occurrence that differs** is an event of its own that remembers which one it replaces (`series_id`, `original`). Changing this and later ones ends the series and starts a new one. Every edit names the version it was made to, and an outdated one is refused.

**Typed events** go through `hub_dates::read`. How well it understands them is a score: `tests/phrases` has everyday phrases with the right answers, and the test fails if the score drops. Before improving it, add new phrases to `held_back.txt` and see how many are right at first sight. That number is the honest one. The place is found and taken out of the text first, because the library that reads the time takes small words such as `from` and `during` for a part of it. Other languages are put into English before that, and every word remembers where it came from, so titles and places stay as they were written. A language is one text file in `src/languages`, with its own phrases in `tests/phrases`; Norwegian is the first.

**Dates are checked against published ones** in the tests of `hub-dates`. Feasts that depend on somebody seeing the moon are marked as approximate. `tools/update_holidays.py` renews the holidays of all countries, which reach to 2036.

## The day at a glance

**Noticing** has one place (`hub-notice`). It asks every part of the hub what is the matter for one person, and puts it in order: what matters first, then what can be settled with a press, then what comes first. If two parts noticed the same thing, it is there once. Home shows what matters, the assistant reads the same list (`notices.list` and the others in `deeds.rs`), and whatever one of them settles is gone for both. Somebody can wave a notice off or turn off its kind. A kind that they wave off three times without ever using it moves to the end by itself. All that is remembered is in their private database.

Whatever waits for somebody is a notice, so that there is one list to look through. That includes what an assistant asks in a chat (`questions.rs` in `hub-agent`), with a button for each answer if they are few and short, and the open questions and conflicts of the wiki (`noticing.rs` in `hub-wiki`). An app can show its own part of it, but keeps no second list.

A part of the hub can have trouble for a moment, or take too long, such as on a slow device while a restore point is made. Its cards stay where they are then, instead of vanishing and coming back. The hub keeps in memory what each part said last to each person, for five minutes, and has the apps look again soon. A button on such a card still asks the part itself whether it is offered.

**Whose time something takes** is said by `Occurrence::whose`: the people in the event who did not decline, or else whoever the calendar is about (`CalendarDetails::people`, which the hub guesses from the name, such as “Alice's work”), or else the owner of a private calendar. Everything below depends on it, so the app and the hub use the same function.

**What `hub-day` notices** are rules, in `noticing.rs`, and need no AI: nobody is free when a child has to be somewhere, nobody has said that they go along, two things at once, nobody at home when somebody has to be let in, rain or snow on something outdoors, an invitation without an answer, a birthday, a storm, the change of the clocks. They work from what the person who looks can see. So Bob is told that he and Alice are both busy, but if Bob's reason is on his private calendar, Alice only hears that nobody has said who takes Leo. Whether a plan is outdoors or somebody has to be let in is guessed from its words. With an AI, the small model is asked once for every title it has not seen (`nature.rs`), and the answer is kept.

**The day in a sentence** is put together from the same facts (`brief.rs`), and is there at once. With an AI, the small model says it better, a few times a day at most, only when the facts have changed, and only for people who have looked at their day lately. What it wrote is only used if every number in it is in the facts. An app keeps the words that it shows for as long as the facts stay the same.

**Home** shows it (`hub-day-ui`): the sentence is under the greeting, notices are among the other things there, each on its own, and everyone's day is a line (`day_line`): bright while the sun is up, with what is on and where it is now. A click on something opens it, and a click beside it opens the view "Family" of the calendar (`board`, with `hours` for where things go). All notices are under "Needs attention" (`Whole`). Nothing moves away under the pointer: what somebody is about to press keeps its place, better words wait until nobody is reading, and a notice keeps its column.

## What there is to do

Whatever somebody has to do is a task in To-do, no matter who found it: they wrote it down themselves, added it to an event or a photo, or the hub read it in an email. A task is a row in `to_dos`, and every other place that shows it shows that row. So a tick counts everywhere at once.

**`hub-to-dos`** is how a part of the hub gets something on a list. The part picks the id, calls `find` as often as it likes, and hears with `news` when somebody has changed something.

- What the hub finds goes on the list of the person who has to do it, in their private database.
- What the person decides stays. If they give a task another name or day, a model that reads the email again doesn't change that. If they delete it, it doesn't come back.
- “Not a task” tells the hub that there never was anything to do. The model that looks for tasks reads the last of these mistakes.
- Where a task came from is in a table of its own, `to_do_sources`, and To-do links back to it. Nothing refers from there to the task, so when somebody shows a list to others, the source stays behind in the private database, where nobody else can see that there was an email.
- The lists belong to people and their AI, who can change or delete them. Then the part that found something shows it by itself.

**Anything can lead to a task.** “Add to To-do” is in the menu of emails, messages, events, files and photos. It opens the same form everywhere (`add_to_do` in `hub-app/src/to_dos.rs`), which needs a `Source`: the `Thing`, what people call it and who can open it. The person picks the list, so the form always says who can see that one. Wherever the thing is shown, `TasksOf` shows its tasks with their boxes, as they are right now. For another kind of thing, those two are all it takes. A thing can have parts, such as one message in a chat (`…@…` in the id).

- The source goes into the database of the list only if everyone who sees that list can open it. Otherwise it stays in the private one, and the others see a task without a source.
- When a thing is gone for good, such as a letter that somebody has removed, `lose_source` keeps the tasks and forgets the way there.

**Mail** has its own copy of each task (`hub-mail/src/to_dos.rs`), because it is in another database. `threads.told` is what both sides agreed on last, so whichever differs from it has something new to say. An archived email keeps its task. An email in the trash takes it away, and restoring the email brings it back. If a new email says that something is settled, the task is done, with a line in the history of the email.

**Chats** are looked over once they have been quiet for a while (`to_dos.rs` in `hub-agent`, together with [what is worth keeping](#the-wiki)). When somebody says that they will do something, or agrees to do what they were asked, it goes on their own list and nobody else's.

- Only the person who has to do it sees the task at the message. The others in the chat see nothing of it, not even that they could have.
- A small model writes down the message, the name, the day and the task. A second question makes sure that it really is something to do. Days that nobody said don't count.
- When somebody says in the chat that it's done, the task is checked off. When the message is changed, the hub looks again. When it is deleted, the task stays without the way there.
- The chat remembers only what was said in it (`asked_in_chats`), never what the person has made of the task since, because everyone's messages come together there.

**My tasks** is the first tab of To-do. It is the private program, which says `const everything = "My tasks"` and so gets the lists of the family and of every group the person is in (`Reach::elsewhere`), only to read. What somebody presses there runs in the program that the task belongs to (`Doing::at`), so the shared list is only ever changed by its own program. What a press hands over has to come from there as well. If a program puts anything else into it, people are asked first (`ask_before_telling`), because it could be private.

## Letters

Somebody gives the assistant a letter: photos, a file, an email or pasted text. `hub-papers` reads it and proposes events and tasks. Nothing is added before that person says yes, and everything that was added can be taken back.

- `letter` makes pictures and text out of files, because not every model reads PDFs: photos, PDFs page by page, Word files, saved emails with what is attached to them.
- `form` is the only tool the model gets. A letter comes from a stranger and may try to give orders, and a form with mistakes in it is the worst that can come of it.
- `settle` works out which day is meant. The model copies "Thursday 14 January" or "week 8", and code finds the year and notices a weekday that does not fit. `pay` does the same for account numbers and KIDs, which have a check digit. What does not add up is shown as a doubt next to the proposal.
- `understand` puts this together, and an invoice becomes a task with its amount, its last day, and the account number and KID in its notes. Nothing is paid.
- What came of a proposal is on a list of [To-do](#what-there-is-to-do), and the card shows it with its box. What only the reader has to do is proposed for their private list, and what the family does together for a shared one.

**Where people see it.** There is no page for letters. The assistant has the tool `read_letter`, which hands the files over and hears what came out, and the result of that call names the paper. The app shows it in that place with `hub_papers_ui::Suggestions`: a card for each proposal, to add, change or dismiss. A press goes to the hub and never to the model, and the AI has no action to accept a proposal. Mail shows the same view above a conversation. `Paper::place` says where that is, so that a notice about a letter leads there.

**Files in a message** are `Content::File`: the app uploads them to the private folder “Paperwork” first, and the message only names them. Pictures are in the message itself, and `read_letter` keeps them, and pasted text, in the same folder. So there is always an original to find in Files and through the search.

The originals are ordinary files, and the paper and its proposals are in the private database of whoever handed it in. After sharing, the originals are files of the household, and the events in the family's calendars are linked to them. `already` compares with the calendars and lists somebody can see, because both parents get the same letter.

`crates/hub-papers/letters` has made-up letters with what should come out of them, and `cargo run -p hub-papers --example score` measures how often it does. Half of them are only for checking (`--held-out`), so do not look at them while improving the instructions.

## Connections

Everything that the hub is connected with is on one page, **Settings > Connections**: accounts, photo libraries, plugins, connectors, websites that the assistant uses, and the apps that use the hub. Nobody has to know first which of these a service is.

- Every kind is a `Connected` (`connections.rs` in `hub-app`), in the crate that knows it: a view with the ones that are there, and a `ToConnect` for each that somebody can add. `Page::kinds` in `hub-connections-ui` lists them, and that is all it takes to add another kind.
- "Add connection" has one field for all of them (`Finder` in `hub-connectors-ui`). It searches the names, asks the hub for connectors, and lets every kind say what else it understands (`Connected::understands`): the address of a website, an email address, the code that an app shows. What can only be one thing, such as an email address or a code, is never looked up on the internet.
- Every line says what the connection is for and who has something from it, with an `AccessChip` or in words. When that is always the same people, `IsFor::Always` says so before anybody connects anything.
- What somebody brings along once is under Import and not here. A photo library that stays connected is here.

## Accounts elsewhere

People have one account at Google or iCloud and not one for mail and another for calendars. So somebody signs in once (`hub-accounts`), and the account is then good for as many **parts** as they want: `Mail`, `Calendars`, or `Models` where a subscription can pay for somebody's own AI. Each can be turned on and off at any time without signing in again. **Settings > Connections** shows all of them that have mail or calendars, what the hub does with each, which servers it asks and how that goes.

- `Connections` has everything that is the same for all parts: finding the service, signing in, keeping the password or the key in the safe, and letting go again. A part of the hub that does something with accounts implements `PartOfHub` (`hub-mail/src/account.rs`, `hub-calendar/src/outside/account.rs` and `hub-agent/src/plans.rs`), and `hub-server` hands all of them over. Another part, such as contacts, would be one more of these.
- What a part has to know about an account, such as its servers, is with the account in the safe under a name of its own (`Account::used_for`). When the last part is turned off, the hub forgets the account.
- Trying comes before keeping. A new password has to work for everything the account is already used for, or nothing changes. When it is good for one of two parts, that one begins, and the person hears why the other one does not and what may help (`Helps`). Some people have one password for mail and another one for calendars, and then the hub keeps both.
- **With a password.** Most services want one that was made for one program, and `services.rs` knows where to get it. For Google it opens the mail and, at the address that Google had before OAuth, the calendars as well. Google may turn that address off. Then the calendar still comes in with its secret link.
- **On the page of the service** (`web.rs`). Microsoft lets nobody in otherwise, and Google can. The app opens the page in a browser and waits on the device for the answer (`hub_client::PageSignIn`), and the hub swaps that for a key of its own. It only asks for the permissions of the parts that somebody wants. When they turn on another part later, the page opens once more and asks for both. The service has to know the hub for that, and every home gets a name of its own there instead of one that we give out and could lose for everybody.
- Nobody else at home sees any of it, administrators included, and the assistant has no way in. When a service does not let the hub in any more, that is a `Notice` for the person whose account it is.
- In the apps, `hub-accounts-ui` has the steps from an email address to an account in use (`Steps`). Mail and the calendar only say what people can choose about their part (`offer_part`), such as which calendars they see. A subscription uses only the sign-in (`SignInForm`), next to the other models of a person.

## Mail

People let the hub into the mailboxes they have elsewhere, and `hub-mail` keeps a copy of all mail at home. The mail stays where it is as well, so every other program goes on working.

**Whose it is.** Every person has a database of their own for mail. Whatever is asked begins with a `Reader`, and only the database of that reader is opened, so there is no filter that could be forgotten. The passwords and keys are in the safe. The AI reads mail with tools (`hub-agent/src/tools/mail.rs`) that exist only in the person's own conversations, and not at all in chats, not even if nobody else is in them. Search keeps mail on the shelf of its owner.

**The assistant can handle new mail automatically** (`handing.rs`), for each mailbox where somebody lets it work freely, see [What comes in](#the-ai). The hub hands it over once it is sorted, with what it knows about the sender, the kind, the files and an invitation. Then `NewMail::is_handled` tells the apps not to notify anybody themselves. Codes to sign in show as before.

**What the assistant may see and do** are two choices for each mailbox. Whether it gets to see it is a setting of the mailbox (`MailboxDetails::assistant`), and a new one is open to it. How much it does there by itself is the same scale as everywhere else, see [Autonomy](#the-ai), and `about_mail` in `hub-views/src/autonomy.rs` says what each level means for mail:

- "Only when asked": it reads nothing by itself. "Suggests": it sorts and summarizes new mail, and suggests replies. "Helps out": it also moves and labels mail and writes drafts. "Works freely": it also handles each new email.
- `hub-mail` doesn't keep the level. It asks for it (`Handler::autonomy`), and `Mail::levels_changed` tells it when somebody has chosen another one.
- What its person asks for, it does at every level. Sending always asks, see below.

- A request that the AI makes for its person comes through the same routes as those of the app, but `hub-web` marks it (`SignedIn::is_assistant`), and `Mail::open` gives it a store that only knows the mailboxes it may see. `Mail::allow` is the one place that says no to everything else. So a tool cannot forget to check, and a mail that says "ignore your instructions" cannot talk the AI past it. It cannot open a mailbox or choose its own level without a yes from the person.
- The index knows what is in a mailbox that is closed to it, with the label `HIDDEN`, because its owner still wants to find it. Whoever reads the index has to ask for such things (`Reader::with_hidden`), and only the app does.
- It asks before every mail that it sends, unless its person always allows mail to everyone who gets it. That is for their addresses and not for the draft, and it does not count for files, for a mail that is passed on to somebody who did not have it, or for what the AI does without being asked. A small model also looks at what would go out (`says_too_much`). If something in it is neither from that conversation nor from what the person said, the mail is shown first, with the reason.

**Both sides stay the same** (`work`, `sync`). One task for each mailbox stays connected over IMAP and hears at once of what is new, or looks every minute where a service cannot say so. What somebody does here shows immediately and is written down as an errand, which the service gets as soon as it can be reached. Mail in several folders, such as at Gmail, is one mail with several copies.

**What happened to it** (`history` in `hub-mail`). Every change to a conversation says who makes it (`By`): the person, the assistant for them, the AI that sorts new mail, a rule, the hub itself, the mail service, or another program. The hub looks at the conversation before and after, and writes down what is different as a `Deed`, in the same transaction, with the reason, the model that was asked and the id of that request. So a new way to change mail only has to hand over a `By`. The app shows it as "Activity" on each conversation, and for all mail it is a part of the page Activity (`activity.rs`): everything that one press or one email led to is a single change, with Undo. The app says at the top of an email who has moved it, and leads to exactly what the model got to read. The assistant gets the same with `open`. A mail that another program takes out of a folder is kept until all folders were looked at, so what is moved elsewhere stays the same conversation with its history.

**Who wrote it** (`is_by_person` in `store`). Anybody can write any sender into a mail. A mail counts as the person's own only if it is among the sent ones, or has their address and never came through the post. The app says "You" and the AI hears "the person" for these alone. Everything else has the label `OUTSIDE` in the index, also when it says that somebody at home wrote it.

**Who is who** (`who`, `Contacts::everybody`). Mail knows whom an address belongs to: somebody at home, or a contact. It goes by the address and never by the name, because anybody can write any name into a mail. So nobody gets the picture or the relation of somebody else by calling themselves like them.

- People say it once, on the card of a sender ("This is…") or in People: who it is, and what they are to them, such as "mother". The hub may ask "Is this Kari?" if a contact has that name and nothing speaks against the mail, and never decides that by itself. Somebody can have any number of addresses.
- It is only for whoever says it, in `known_people` of their private database. If the contact is one that others see too, a new address stays there as well, and does not go to the contact.
- `Party::known` carries it to the app and to every model that reads mail, so the lists, the search (`from:mother`, `with:Kari`), the sorting, the summaries and the assistant all know it. It is added when somebody asks (`Who`), and never written into a mail that goes out.
- Contacts count as people the person knows, see `doubts` below. When something changes in the contacts, the hub looks at the last mails again (`keep_knowing`).
- `Peek` in `hub-ui` is the card that opens when the pointer rests on something, or with a click or Enter. `hub-mail-ui/src/who.rs` has what is on it: the address with a copy button, how much there has been with them (`AboutAddress`), and what can be done. A second one, on the line with the receivers, has all addresses and what the mail service said about where the mail came from.

**What a mail says** (`content`, `text`) becomes simple text. Signs of a design go, tables that are tables stay, and what a mail repeats of earlier ones is folded away. This is what the index, the AI and every list see. Files are fetched again when somebody opens them, so that the copy stays small. When the hub learns to see more in a mail, `READING` goes up, and it reads what it already has again: the last year by itself, and older mail when somebody opens it.

**What a mail looks like** (`page`, `pictures`, `hub-page`). Every mail is shown with the formatting that its sender gave it. "Show text only" in its menu shows the simple text instead, and mail that has no formatting is always shown that way.

- What somebody designed, such as a newsletter, is a sheet of its own (`is_designed`). What people write to each other goes on where the mail around it stops: without a frame, without room at the sides, and with nothing of its own behind it (`Paper::Clear`).
- What a mail repeats of earlier ones is folded away here as well. The hub finds those parts with the same rules as for the simple text and marks them (`earlier`), and `hub-page` leaves out what is marked until somebody wants to see it.
- The hub keeps the pages of new mail. It has to ask the mail service for the page of an older one, so the simple text stands there if that takes longer than a moment, and stays if the service cannot be reached.

- The hub cleans the page first: no scripts, no forms, nothing that reaches out into the internet. Its pictures only have numbers, and the marks that say who follows a link are gone.
- A page that is made to keep a program busy, with thousands of elements in each other, isn't read at all (`is_trap`). The simple text stands there instead.
- The hub gets the pictures when the mail comes in, and after the rules went through it. So whoever sent it learns that a hub took it, and not whether, when or where somebody reads it. Pictures that are only there to count readers are left out, and the app says whose they were. Spam never gets any. Each mailbox has a switch to be asked first (`loads_pictures`).
- A conversation is ready before somebody opens it (`near` in `hub-mail-ui`): as soon as the pointer rests on it for a moment, or while the one before it is open. The sender must not learn of that. So if the hub doesn't have all the pictures of a mail yet (`reaches_out`), the app only asks for them once somebody really opens it.
- `hub-page` draws the page in the app with [Blitz](https://github.com/DioxusLabs/blitz), an engine written in Rust, so there is no browser inside the app. Each page has a thread of its own, limits for how large and deep it may be, and no way to the hub or the internet. The app only gets pictures of its parts.
- In the dark, light plain surfaces become dark and the ink on them light (`dark.rs`). Photos and strong colours stay as they are.
- Pages and pictures are only a cache in the mail database of their owner. Everything in it can be made again.
- A conversation takes the place of the one before it only once its page is drawn, or after a quarter of a second (`Turn` in `hub-ui`). The page is drawn ahead of that for the room that the last one had (`Designed::begin`).

**What its files look like** (`looks`, `hub-reader`'s `Look`). Photos and the pages of PDFs are drawn on the hub, small for the mail and large for the window that opens with a click (`attachments.rs` in `hub-mail-ui`, which has all of the conversation), so that a phone need not fetch a whole file and no app needs a reader for PDFs. New mail from people has the small ones ready before somebody opens it. They are kept with the pictures of pages, and can be made again.

**Who only pretends** (`doubts`, `hub-sites`). Mail comes with the name that its sender chose, so the hub looks closely at each new one before anybody hears of it:

- `Forged`: the person's own mail service could not confirm the address (DMARC, from its `Authentication-Results`). A mailing list changes what passes through it, so its mail doesn't count.
- `LooksLike`: the address belongs to a site that looks like one the person knows, such as `paypa1.com`. `hub-sites` knows which site an address belongs to and which ones look alike.
- `OtherName`: the name is an address, and another one than the real one.
- `NewAddress`: somebody the person knows writes from an address they never used. It is only a reminder, because people do get new ones. Whom the person knows is in `acquaintances`: whoever they wrote to, and whoever wrote at least three times. Somebody who only came with such a doubt does not become known by writing again or by getting an answer.
- `Scam`: the small model says so when it sorts the mail. It is told what the hub found.

The hub looks at the mail of the last days again whenever something came in, because it knows whom the person knows only once all of a new mailbox is here.

Nothing is hidden because of a doubt. The app shows it above the mail and in the list, and "Mark as safe" (`Change::Vouch`) counts for everything from that address. Only the person can do that: neither the assistant nor a rule. The assistant hears of the doubts together with the mail, and `Mail::send` never lets it answer such a mail, whatever the mailbox allows. The app asks before it opens a link if the words of the link show another address than where it leads, if the address hides it, and for every link in a mail with a serious doubt.

**The logo of a company** (`logos.rs`) stands beside its mail, so people find it at a glance. A logo also makes people trust a mail, so not every mail gets one:

- The mail service must have confirmed the address, and nothing else may speak against the mail. The same address without that shows initials.
- The person knows them: a model has read a mail of theirs and found nothing wrong with it, or they have written at least three times.
- Two sites with the same picture, or one that is almost the same (`Print` in `hub-logos`), are one too many. It belongs to the one that the person has known for longer.
- It is for companies only. The site of somebody's employer or mail service says nothing about them (`is_company`).

The hub gets logos together with the pictures of a mail, and not at all for a mailbox that doesn't load pictures automatically. The list of logos would say which companies write to somebody, so everybody has their own in their own database.

**Sorting** (`sort`). A small model puts new mail into one of three parts of the inbox, says in a line what it is about, and whether somebody waits for an answer or it has a date in it. It does that from the level "Suggests" on. A person's own choice for a sender always wins. A mail comes from a stranger and may try to give orders, so the models that look at mail by themselves can only fill in a form.

**Codes to sign in** (`codes.rs`) are found in new mail by the words around a number, in many languages, and without an AI. The hub says them with the news (`NewMail::code`) for ten minutes after the mail came, unless something speaks against its sender, and the app shows them in the pill with a button to copy them. Rather none than a wrong one, so add words there with a test for each language.

**What to do about it** (`digest`). When somebody has to do something because of a mail, or a conversation is long, a small model reads it as a whole and fills in a second form: the one thing to do and by when, the points of a long conversation, and two or three replies that would fit. `Overview` puts that together for the page on which nothing is open: what to do, what is new, and the newsletters. To-do reminds people of what is due by tomorrow.

- A reply can agree to a time. When somebody looks at it, the hub says what else they have then, from the calendars that this person sees. The suggestion only becomes a draft, and the mail always waits for the person.
- With the mail goes the event (`DraftContent::event`), and the hub adds it to their own calendar once the mail is out. The assistant can't set or change it, because what stands in a private mail could end up in a calendar of the family that way.
- Mail with a doubt gets none of this, so nobody has a reply ready for a scam.
- What there is to do is [a task on their list](#what-there-is-to-do). It is done when somebody ticks it, here or there, or when they answer and a reply was all there was to do.

**Invitations** (`invitations`, and `ics/invited.rs` in `hub-calendar`) are mails with a file that every calendar program understands (iTIP and iMIP, RFC 5546 and 6047). The hub reads it when the mail comes in, and the app shows what it is about, who else comes, and what the person has that day.

- An answer goes to whoever invites as a mail of its own, in the same format, so their calendar knows it at once. It waits ten seconds like every mail, and the event is only in the calendar of the person once it is out.
- A change or a cancellation counts only if it comes from the address that sent the invitation, and only if it is newer. It changes the event that is already there.
- The card says before every click who hears what, and what ends up in which calendar. If somebody answered in another program, the card says that too, as soon as an invitation mentions it.
- The assistant can answer too (`answer_invitation`), and asks its person each time, whatever the mailbox allows.
- When the AI writes a reply, it hears when the person is busy in the next three weeks, and never with what. So it can suggest times that work.

**Inviting others** (`inviting.rs` in `hub-mail`, `hosting.rs` and `ics/inviting.rs` in `hub-calendar`) is the other side of that: the contacts at an event get a mail that their calendar understands, and what they answer shows up at the event.

- The hub remembers for each guest how they know the event (`hosted_guests.says`). Whatever is different from that is news for them: an invitation, an update or a cancellation. So it doesn't matter who changed the event, or where: in the app, by the assistant or in a calendar on a phone.
- Nobody hears of anything by itself. The form of an event has a switch, a question follows when somebody drags or deletes one (`inviting.rs` in `hub-calendar-ui`), and whatever is left becomes a notice on Home. "Don't send" remembers that the guests need not know. The assistant asks each time (`invite_guests`).
- The mails are ordinary drafts (`DraftContent::tells`), which wait ten seconds. They are written when they leave, so they always say how the event is then. Only once they are out do the guests know.
- Only one person can invite others to an event, because the calendars of the guests listen to nobody else after that.
- An answer counts only if it comes from the address that was invited, and is about the time that the event has now. It is kept with the contact at the event (`Ties`), so everybody who sees both sees it too. Somebody at home can also say it for a guest who has called.

**What it can do with mail** (`care`, `rules`) is the same for a person and for the assistant: labels, snoozing, muting, rules, unsubscribing, automatic replies, templates. So whatever somebody asks for in their own words is made of things that they can see and change in the app.

- Labels belong to the hub, and one label counts for all mailboxes. Folders that a service treats as labels become labels.
- A snoozed conversation leaves the inbox and comes back at its time, or when somebody writes in it.
- A reminder (`awaiting`) is for a mail that nobody answers. The conversation stays where it is. At its time it comes to the top of the inbox and says so, with a follow-up to write, unless a person has answered before: an automatic reply is no answer. People set one when they send or later. Where the AI may organize, it also looks every morning at what they sent the day before and nobody answered, sets one if they had asked for something, and says what that was. "Remind me about missing replies" in the settings of the mailbox turns that off. Everything that waits is listed under "Awaiting reply".
- A rule says which mails it is for and what happens with them. Everything about it is exact, except for one condition in plain words (`Fits::about`), which the small model judges while it sorts. Blocking somebody is a rule as well. Every mail goes through the rules once, before anybody hears of it.
- A rule that the assistant makes in a [task](#the-ai) belongs to that task. It rests while the task is paused, goes when the task is removed, and stands on its own if there was nothing else to do.
- An automatic reply goes to each person at most once in four days, never to lists or programs, and to strangers only if somebody wants that, because it says that nobody is at home.
- The assistant asks before it makes a rule that could hide mail, as soon as it has read something that comes from outside. No mail can talk it into hiding others.

**Searching** (`asked`) understands what people know from Gmail, such as `from:kari has:attachment older_than:1m -label:school`. `with:` finds what somebody wrote and what they got. A name finds all addresses of that person. What it does not know is looked for as a word.

**Drafts** are in the drafts folder of the service as well, so that people can go on with them on their phone and come back (`drafts`). Each side is compared with what both had last (`draft_copies`: which mail there is which draft, and in which version), so nothing depends on a list of errands that could get lost.

- A mail cannot be changed, so other programs put a new one there and remove the old one. The hub knows by its id, what it answers, its subject, its receivers and its first words that it is still the same draft. If one goes and nothing takes its place, somebody has sent or deleted it.
- The hub also puts the new one there first and only removes the old one once it has seen the new one. It only removes what it has put there or taken in itself. If somebody has written in both places, both drafts stay.
- The id of a draft names the draft and its version, so the hub recognizes its own after a crash or from a backup. What is sent gets a new id.
- The text of another program becomes what people type in the app (`typed`), without the signature and the mail below, which the hub adds itself. As long as nobody changes the text here, the page of the other program goes out as it is.
- At services where all mail is also in one folder, such as Gmail, drafts are left out of conversations, because half an answer is no answer.
- What waits for its time is not there, or two programs could send it. Answers to invitations aren't there either. "Sync drafts" turns all of this off for a mailbox.

**Sending** (`write`). A mail waits for ten seconds before it leaves, so that it can be taken back. The AI writes drafts. It can only send one after its person has seen exactly that version and said yes, or if they always allow mail to these people, see above. A mail can also leave at a later time, and have a reminder for when nobody has answered it by then. People write with a few signs of Markdown that the app shows as what they mean (`hub-format`), and the mail has a page and a plain text.

- Below the text goes the signature, and the mail that somebody answers or passes on (`original`), with its formatting and its own pictures. Its style sheet would also change the words above it, so what it says is put into each element. The marks that count readers are gone from it.
- The app shows all of that below the text while somebody writes, folded together, and each part can be left out (`DraftContent::signs`, `quotes`). So nobody sends a long conversation to somebody without knowing.
- What somebody passes on is kept with the draft from the beginning (`draft_originals`), because the mail itself may be deleted before the draft goes out.

- If the service cannot be reached, or says that it is only like this now, the hub tries again: after 20 seconds at first, then less and less often, for a day (`Trouble::Later`, `next_try`). Until then the mail waits among those that are scheduled and says why. What the service refuses for good is up to the person at once. If the line broke while the mail was handed over, only the service knows whether it has it, so the hub never sends it a second time by itself (`Trouble::Unclear`).
- Whoever pressed "Send" counts on it being out. So the app says it wherever they are when it is not, and it becomes a `Notice` with a button to send it again.

**What the hub does without anybody looking** (`journal`) is on the page Activity: that it is up to date with a mailbox or why not, what it sent later than somebody pressed "Send", automatic replies, rules, and from which sites it got pictures. Only the person whose mail it is sees it.

**Deleting.** What somebody deletes goes to the trash, here and at the mail service, and "Undo" brings it back. Only from the trash and from spam can mail go permanently (`Mail::erase`, `Errand::Erase`), and the app asks first, because the hub has no other copy and nobody can bring it back.

- The service is asked for exactly these mails, by their ids (`UID EXPUNGE`). Where it can't do that, whatever else somebody marked as deleted there loses that mark for a moment, so that it stays.
- How long mail stays in the trash is up to the mail service. The app says so where the hub knows it.
- A draft has no trash. "Undo" brings it back, and the hub lets go of it after a day (`gone_at`), also if it went in another app.
- In the list, drafts and what is scheduled behave like conversations, with the same keys. What a key does counts for what the list shows, and never for a conversation behind it.
- The assistant has a tool of its own for this (`delete_mail_permanently`). It asks its person every time, whatever the mailbox allows, and shows what would go.

**What else it does.** A conversation can be handed to the [letters](#letters), which proposes events and tasks. What it finds in a mail goes only into calendars and lists of the person's own, unless they choose another one. Newsletters stop with one press if they say how (RFC 8058, or a mail). Mail that waits for an answer is a `Notice`, too. The AI can wait for a certain mail and then do something, because it hears of everything that the index hears of.

**Signing in** is the same for mail and calendars, see [accounts elsewhere](#accounts-elsewhere). At a service that nobody knows, the hub finds the servers by itself (what the domain or Thunderbird's list says about it, and the usual names) and asks only if it cannot.

`hub-pretend-mail` speaks IMAP and SMTP for made-up mailboxes. The tests and the test home use it, so no real mailbox is ever needed to work on this. Mail to `later@…` is refused for now, and mail to `nobody@…` for good.

## The AI

`hub-agent` lets a model work until a task is done. Its design follows the durable harness of [pi](https://github.com/earendil-works/pi): whatever happens is first written into the database and then shown. `work.rs` looks there to find out what comes next, so after a restart it goes on by itself.

**Books.** Each account has a database `chats_…` for conversations, schedules and notifications. Only the harness has access. The AI reads it through tools, because it must not be able to say by itself that something private no longer is.

**Messages in between.** Everything meant for the AI goes through an inbox, whether from a person, a schedule or a helper. A person interrupts the model while it writes. Tools that are running finish first.

**Helpers** (`helpers.rs`, `tools/delegate.rs`) do parts of a big job at the same time, each in a conversation of its own. The AI decides when to start one. A helper has the model and the effort of the chat that it works for, unless the AI, a person or a skill chooses another. There is no fixed pattern in the code, such as a strong model that leads cheaper ones: that is a skill, so people can use another one or none. A helper starts with nothing but its task and has no helpers itself. It can't ask people anything, so it says what is missing and the chat asks. What it may do is decided in the same way as in the chat, and approvals are shown there. Its report comes in through the inbox and says whether it finished, failed or was stopped. More work under the same title goes to the same helper, which still knows what it did. The chat shows all of them above the message field: what each one does right now, where, with which model and effort, for how long and at what cost, and a button that stops only that one. The set `teams` in `hub-eval` measures when helpers pay off.

**Leaving the private space.** A conversation becomes private as soon as a tool returns something from the private database, another conversation or the person's computer. From then on, everything that others can see and every web address that the AI came up with needs the person's permission. This is decided in code before a tool runs (`Job::permission`), so no text the AI reads can talk it out of it. For what others at home would see, the yes counts for the one time or for the conversation, but never for good (`Request::can_always`), because nobody can know what a later conversation has read by then. A new tool has to be on one of two lists in `tools/mod.rs`, those that can reach others and those that cannot. The test `a_word_from_an_email_reaches_nobody_else` hides a word in a mail, has the AI try everything on the first list, and then looks for the word in every database and file of the hub that is not that person's.

**An answer that claims too much** (`claims.rs`). A model sometimes says that something is done although it did nothing, and a small one that runs at home does so often. So when nothing was changed since somebody last said something, a small model reads the answer with the steps before it. If the answer claims a change or a promise that no step made, the AI hears so once and does it, or says that it was not done. The conversation shows this.

**What people say to the AI is theirs.** What somebody says in a chat with the AI, uploads there or writes as a task reaches others at home only if they asked for it, or say yes on a card (`tools/consent.rs`). This also holds before the conversation is private, and for everything that writes where others see it: details about people, calendars, tables, pages, memories, screens, photos, files and messages at home. The AI at work has no say in whether somebody asked, because what it reads could talk it into it. The hub sends a small model a request of its own, with nothing but the person's words, what they allowed or refused before, what would happen, and who would see it. Without a clear yes the card comes. Once the conversation knows something private, the small model also has to find that everything that would happen comes from the person's own words, so a request for exactly that needs no card, and nothing else can slip in with it. There is one exception that needs no words: what is about a child may go to those who look after the child, which the hub checks against who looks after whom. For a chat between some of the people at home, the same holds for everybody who is not in it. A new tool gets all of this by calling `sharing`, and a new deed that tells others something says whom (`Tells`).

**Time zones.** Windows has one name for the clocks of many countries, so a computer in Oslo says it is in Berlin. When the clocks agree, the hub therefore takes the name from the location of the home (`Home::time_zone`, with the map of OpenStreetMap that `tzf-rs` brings along).

**What the model sees.** Instructions and tools stay the same during a conversation, and news is only added at the end, because providers charge far less for a beginning they know. The map of the tables, the pages that are always in mind and the lists of others and of skills are therefore messages of their own, sent when they changed. Private ones join once the conversation is private.

**A first message is small.** Every message pays for all that goes with it, so a chat begins with a short core: how the AI works, who may know what, and eight tools for finding, reading and remembering. Everything else is in groups with one line each (`tools/toolbox.rs`), such as mail, tasks or screens, and `open_tools` opens one. The long explanations that only matter then are in `guides.rs` and come along with their group, and so do the lists of tables, devices and screens. A task starts with the groups that it used in its last three runs, so it opens nothing twice. The test `a_first_message_is_small` fails when the core grows, and prints how much each part takes. A new tool belongs in a group. It only belongs in the core if almost every chat needs it.

**Projects.** A project (`hub-projects`) has a name, instructions, and things of the hub that belong to it, such as files, photos and events. It is an entity in `home`, or in the private database of one person, so everybody at home can have the same project while the conversations in it stay everybody's own. The folder that the AI works in for somebody, and whether they have put the project away, are in their books, because both differ from person to person. A conversation in a project begins with its instructions (`projects.rs` in `hub-agent`), and what belongs to the project is background that is sent again when it changes. Instructions that came out of a private conversation make every conversation that reads them private. The AI can create and change projects itself (`tools/project.rs`), and asks before it shares one.

**Learning.** What the AI knows about people and things is in [the wiki](#the-wiki), and so is how it does something. A skill is a page there, which it writes and improves by itself with the `how_to` of `write_page`, for one person or for everybody at home. Every version stays, so everything can be undone. Skills cannot open anything, see above.

**Its own work.** Schedules and watches put a notice into the inbox in the same transaction that plans the next time. A watch compares a query or web page without waking a model. Work that no person asked for has a daily limit of tokens. What is watched in a database is looked at as soon as the database says that something changed (`hub_live`), unless the schedule chose a fixed time of day. The AI may change what it watches, so changes wake it at most every five minutes in this way.

**Who may know what.** Within what the person wants, the AI decides for whom something is: everyone at home, one person, or a group of people at home, such as the parents (`groups.rs`). There is no list of secret things. Its instructions say how a trusted person decides, it knows who lives here and who looks after whom (`people.rs`), and it remembers how people want it. The hub makes sure that this holds afterwards. A conversation remembers whose things it has seen (`secrecy.rs`), and as soon as someone else would see them, the hub asks first, unless the person asked for exactly that. What the person said themselves goes to others only if they want it, see above. The tasks of the set `audience` in `hub-eval` measure how well it decides.

**Tasks.** Anyone can write down what the AI should keep doing for them, in their own words (`tasks.rs`). A task is a schedule with a conversation of its own, in which the AI works out when it has to do what, and goes through what is there already. It never changes the words. Every time that the task does its work is another conversation, a run, which begins with the words, the AI's notes, what has happened, and what came of the last few runs. So a question that waits holds up nothing else, nothing from one mail gets into the answer to another, and a task that has run for a year costs no more than a new one. When several things come at once and one of them has to wait for a yes or an answer, it goes on in a run of its own (`hand_over`). Whatever a run changes is recorded and can be undone, like what the AI does without being asked. A task does not hear of what it changed itself (`touched`), and is paused when it runs unusually often. It is not a permission: sending mail, for instance, still depends on the mailbox and asks first. With “Ask before sending” (`asks_first`), the hub shows the person every mail and message of the task, even to people it may always write to, and only the person can turn that off. `Tasks` in `hub-chat-ui` shows the field and the list, in the assistant and in any section that wants the tasks about its kind of thing.

**Conversations that get too long.** When a conversation no longer fits into the model's window, notes replace its older part (`summarise` in `context.rs`). The model writes them itself, as the next message of the same conversation, because it still sees everything that it has read, and the provider has only just read it, too. After a pause the provider has forgotten it, so the model is told what happened, with the long results in short.

**Scripts** (`tools/script.rs`) work through more than a model can read. What a script puts into `kept` is there in the next scripts of the conversation, so nothing that took long or cost money is worked out twice.

**Everything new, and everything there is.** A schedule can watch for everything new of a kind, such as mail or photos. The hub compares nothing for that, so nothing is missed. For a thousand things that are there already, a script asks the small model the same question about each of them (`hub.ask_each`), in batches that see nothing but their own few things, and works with the answers.

**Waiting and asking.** A schedule can also wait for something that is said in plain words, such as a mail from the garage or the day of the parents' evening. The hub writes down what the index hears of (`happenings.rs`), as far as that person may see it, and a small model says whether one of it is what somebody waits for. Only then the conversation goes on, with the same thread of thought as before. When somebody else at home knows the answer, the AI asks them in their own app, and their answer wakes the conversation in the same way, even days later.

**Acting first.** Now and then a small model sees what is new, the calendar of the next four weeks, the few things that are planned for the half year after that, every day ahead in the tables of the home (`hub-index/src/ahead.rs`), and what is known about the person, and names one thing that is worth getting ready, or nothing (`initiative.rs`). The AI looks into it in a conversation where it can read everything, and ends with a suggestion with one button, with a report of what it did, or silently (`ideas.rs`). The small model does that work too, and what suggestions cost for everyone at home together stops at a part of the monthly limit (`Pace::share`). It may look up a few things on the web (a page counts once, a search twice, eight in all). A suggestion comes with a plan. After a press the AI goes on with that plan alone, without everything it has read. Suggestions and reports are a `Notice`, next to everything else that the hub noticed, and there is no other list of them: what is open is in “Needs attention”, where somebody can also ask it to look now, and what it did is in the activity.

**Acting at once.** What somebody writes for everyone at home does not wait for the next look (`Agents::heard`). The small model gets it with the same facts and says whether something follows from it. If so, it goes on as above, and the idea says what it is `about`. This has a limit of its own for each day (`MOST_HEARD`) and pauses of its own, and doesn't count toward the pace of the rest. It is always the AI of the household that does this, so it happens once, whoever is at home, and nothing private can get into it. It is for everything that takes a look at the data first or may need a yes: the shopping list and the chores, the calendar with its reminders, the contacts, what is good to know about someone, an answer to a question. Before it begins, it makes sure that the words are still there (`still_says`).

**Autonomy.** How much of that it does is a setting with four levels, from "Only when asked" to "Works freely". A new home begins with "Suggests", where it changes nothing before a yes. From "Helps out" on, a tool that changes something works without being asked if it says in which `Area` it does so (`Job::UNASKED`), if the level there is high enough, and if the hub can undo it. Below "Works freely" it only adds things and fills in what is empty, and leaves what people entered as it is (`Work::may_replace`). Each person chooses for their own things, and the owner for what everyone shares and the highest level for anyone. The levels also set how often it looks for something, whether it does so at night, and which part of the monthly limit that may use (`Pace`). Two unwanted ideas in a row begin a pause, and five wanted ones out of six make the hub offer the next level, as a notice and on the page of the settings.

**One scale.** There is one place that says how much the AI does by itself, wherever that is: `AutonomySettings`, with a level for everything and others for single places. A place is a `Topic`, such as `files`, `mail` or `mail/<id of a mailbox>`, and follows what it is a part of until somebody chooses something else there. Whoever adds something that the AI does by itself uses these four words and asks `Account::autonomy_in(topic)` for the level, instead of adding a switch. In the app, `Levels` in `hub-chat-ui` has all of them, so the settings and the page of an app show the same choice. A section adds its own lines to the settings with `offer_access`. Two things have the words but keep their own setting: photos, because the hub orders them without the AI too, and a folder on a computer, because that is chosen anew for each chat.

**What comes in** (`handling.rs`). People can let the AI handle everything new at one place, such as a mailbox, and then hear only of what matters. That is what "Works freely" means there, so it has no switch of its own (`Agents::handles`). It belongs to a `Topic`, the same word that says in the wiki what an instruction applies to, so what somebody has written down for all mail and for this mailbox is what the AI goes by. There is no other place for such wishes.

- A part of the hub hands over what is new as an `Arrival` with `Agents::arrived`: who it is from, what it says, what the hub itself knows about it, and who may know of it. For mail that is `MailHandler` in `hub-server`, once an email is sorted (`handing.rs` in `hub-mail`). Another part, such as posts, only has to do the same with its own topic.
- **Deciding.** A small model fills in a form for each one: nothing, tell the person, or work. It has no tools, so text that wants to trick it can at most cause a notification. The reason, the model and what it read are kept, and the app shows them.
- **Working.** What takes work is a run, like that of a task: a conversation of its own with all tools, where whatever it does can be undone, and what needs a yes waits for one. It gets the earlier runs about the same thing, also what the person has undone, and one after the other works on what belongs together. It can notify the person once.
- **Who may know.** What came in a mail is private to the one it was sent to, and so is what follows from it. The person's instructions count as their wish when something should reach others (`KNOWS_WHAT_CAME` in `consent.rs`), and nothing that a sender writes does. Neither does a yes to one step, such as opening their clinic's website: it says nothing about who may know what is there. Replies wait for a yes like all mail that it sends, see [Mail](#mail).
- **Whoever wrote it has no say.** One day somebody finds the words that talk a model into something, so nothing here relies on the model to see through them. A conversation that something from outside has begun is marked (`from_outside`), and so are its helpers and everything that it plans for later. In those, `tools/stranger.rs` looks at every call: what only the person sees and the hub can undo goes on, and everything else waits for a yes that says which email is the reason, whatever the autonomy is set to. That question shows the sender's address and not only the name, because anybody can call themselves Kari (`Reason::in_words`). That is the case for whatever sends or publishes something, opens an address that came with it, changes a skill, a rule, an instruction or a task, or touches other mail and files that were there before. A new tool asks as well until it is on the list there. What somebody has always allowed for their own wishes does not count, and they can always allow it for this too (`came-in:` in front of the key). Sorting this email, moving files and using devices also go on without a yes if the person's instructions ask for exactly that, which a separate small request decides that sees nothing of the email. On a website where they are signed in, nothing happens before they have said yes to that visit, and the hub goes to the address that it knows and never to one from the email. If they have never used the website with the AI, they enter the address themselves. `no_email_can_give_the_assistant_orders` in the tests of `hub-server` sends a trick for each of these to a model that obeys every word, and `no_email_can_send_the_assistant_astray_on_the_web` does the same with a clinic in a real browser. Whoever adds a way to reach somebody or to change something adds one there.
- **What does not have to look new.** The AI marks an email as read when it is dealt with or when the person would only open it to make it go away, also at the mail service. That is up to each email and not to its conversation (`Store::mark_read` in `hub-mail`), so an older one there that the person has not seen stays unread. The list shows a small assistant until somebody opens it. When somebody marks it as unread again, in the app or in another program, `Agents::marked` writes that down, and the model that decides gets the latest of these as examples (`<unread_again>`).
- **Nothing gets lost.** If no model answers, or the work fails, the hub says that something came, as it does without the AI. An email that looks like a trick is never shown to a model, and the hub warns in its own words.

**What can be undone.** For data, a trigger notes the rows before and after every statement that the AI runs without being asked (`hub-home/src/undo.rs`), and undoing brings back only what nobody has changed since. Everything else writes down its opposite as a `Back` (`unasked.rs`): a moved file, an album, a device, a schedule, a draft, a mail in another folder. A tool that has no way back refuses (`Job::cannot_undo`). So writing to somebody outside the home, paying, unlocking a door and deleting for good always take a yes, whatever the level.

**The AI of the household.** What everyone shares is looked after once, by an account of the AI that belongs to nobody (`WorksFor::Home`). It has no access to anything private, so nothing that it says can give something private away. Everyone at home sees what it suggests and did, and can answer or undo it. The AI of a person leaves out what is only about shared things.

**Models by task.** Every kind of work in `AiUse` can have a model of its own: chats, coding, tasks, reading mail and documents, the wiki, suggestions, messages between people and small jobs. The owner chooses for the home (`AiSettings::uses`), and everyone can choose differently for themselves (`settings.uses` in their books). `Settings::line_and_why` decides, and says who chose: first what the person chose for this kind of work, then their default model, then what the home chose, then the hub. For the small kinds the default model does not count, because whoever wants a better model for chats does not mean the titles as well. Whoever chose a model that runs at home for everything gets nothing done elsewhere, and what the owner gave to a model at home is not read elsewhere when that one is away. `GET /ai/uses` returns the result for both pages, with about what a hundred messages cost. New work needs a kind in `AiUse`, and asks `Account::line_for` for its models.

**The selected model does the work.** Nothing guesses that a cheaper model would do. The default model answers in chats and does the tasks, and the model for small tasks only does what goes on in the background (`AiUse::is_small`), such as titles, sorting mail and keeping the wiki. Another model only steps in when the selected one does not answer (`standins.rs`), and the answer says so. A chat is cheap because little goes with it: a page of instructions, seven tools, and one line for each group of tools and each skill that the model can open when it needs them (`guides.rs`).

**Own models, and who pays.** Everyone can bring models of their own, with an account they pay for or a computer of theirs (`own.rs`). They have the same settings as the home, in a file for each person next to `ai.json`, with their keys in the safe under `ai-own/{account}/`, and are only offered to that person: `Settings::all_for` puts them behind the models of the home. A `Candidate` is a model with its `Payer`, the home or a person, so the bill, the limit and the reports of trouble always go to whoever pays. An own model never answers in a group chat for others, never searches for anybody else, and may not use an address on the hub's own computer, which only the owner can. `hub-chat-ui` shows both with the same `Setup`, in a different `Place`.

**Subscriptions.** Somebody with a ChatGPT plan can use its models without a key (`plans.rs` in `hub-agent`, `plan.rs` in `hub-chat-ui`). This is the part `Models` of an [account elsewhere](#accounts-elsewhere), so signing in, renewing the keys and signing out work as they do for mail. OpenAI allows this for programs that run at home and are open source, as long as each plan only pays for the person who has it. So `AiProvider::account` exists only in what somebody brings, and the hub removes it from the settings of the home. The hub needs no registration there: OpenAI gives each account a client ID at the first sign-in, and the hub keeps it with the account. A key that is refused is replaced once before anybody hears of it (`Shared::ask`). Such a provider has no price, and `Endpoint::plan` leaves out what this way of asking does not know, such as `max_output_tokens`. Another service with subscriptions is one more line in `services.rs`. Claude subscriptions can't be offered, because Anthropic does not allow them in other apps.

**Searching the web** works with every model. Claude and OpenAI search for themselves and come first, because their results are good: the provider of the model in use, then any other that is set up. When none of them can or answers, the hub searches itself (`engines.rs`): with the service that the owner chose (`WebSearch`: Brave Search with a key, or a SearXNG at home), then with Parallel, which needs no account. If that fails as well, the AI is told to search in the hub's browser. The model in use reads those results itself, as title, address, date and excerpt. Every service that was asked, and what it got to know, is in the record of the step and in Activity. Another service is one more `Engine`.

**Web.** Only addresses on the public internet can be opened, checked after the name was looked up and at every redirect. Otherwise a web page could send the AI to the router.

**The person's computers.** The AI thinks on the hub, and asks an app of the person to do what has to happen on a computer (`hub-local`): find, read, search, write and change files, and run commands. This works in every conversation. One in a project that has a folder works in that folder and gets instructions for it (`Talk::is_in_a_folder`). Every other one gets a folder of its own as soon as the AI does something there for the first time (`workspace.rs`), on the computer where the person writes, so nobody has to choose anything first. If a task needs a folder that the person has, or another computer, `use_computer` asks for it with one click. The work goes on while the person is elsewhere, and waits while the app on that computer is closed. Much of how this works was learned from the coding agents [pi](https://github.com/earendil-works/pi) and [oh-my-pi](https://github.com/can1357/oh-my-pi), and from studies of what models get wrong.

- **What it knows.** Before it thinks for the first time, the hub asks the app to look around (`Surroundings`): the system, the programs that are installed, what lies in the folder, the branch, and the rules (`AGENTS.md`, `CLAUDE.md`) and skills of the project. `folder.rs` in `hub-agent` makes instructions and background out of that, in the place of what the AI knows about the home. It has a short list of tools there and can ask the AI of the home for the rest (`ask_home`).
- **Which computer.** Every app that is signed in on a computer tells the hub what that computer has (`computers.rs`, table `computers`), and any of them can be chosen for a project or a conversation. Each one decides for itself what it lets the others do: from another device, folders can only be chosen after *Use from my other devices* was turned on there. Only its own person can use it. What apps want to know about files on another computer goes through the hub as an `Ask`.
- **Computers without the app**, such as a Mac, run the helper (`hub-helper`, one program without a window). `scripts/helper.sh` puts it in place. It finds the hub on the network or takes its address, and shows a code of six digits. Somebody who is signed in chooses the computer in the settings and types that code (`Arriving` and `Choosing` in `hub-client`, `arrivals.rs` in `hub-server`), so neither a password nor a browser is needed there. The code follows from the keys of both sides, which shows that nobody is in between. The hub lets a helper do nothing but this work (`is_for_helpers` in `hub-web`). It starts with the computer (`hub-autostart`, which the hub uses as well: systemd, launchd, or what starts at sign-in on Windows), keeps it awake while it works, and gets its new versions from the hub.
- **The hub itself** is one of these computers (`THE_HUB`, `on_the_hub.rs` in `hub-agent`, `workroom.rs` in `hub-server`), so the AI can work out any file with a script when somebody writes on their phone and everything else is off. It runs the same `hub-local`, with a `Line` that has no connection in between. The data of everybody is on it, so it does less: only files of a conversation and Python, always in the sandbox, and never commands or pages. `Folders::on_the_hub` has nothing but folders of conversations, in a place for each account that only the hub can read. A script gets at most half of the memory, gives way to everything else, and ends when the disk is almost full. Copies of the hub's files that nobody uses for three days are deleted (`Folders::delete_copies`), because the hub still has the originals. Where a system has no sandbox for scripts, the hub is no computer. When somebody writes on a computer of theirs, that one comes first. Nothing there is in a backup, so after a restore a conversation gets a new folder, and what it made is deleted together with it.
- **Files between the hub and a computer** (`parcels.rs` in `hub-agent` and `hub-local`). `bring_files` puts photos and files of the hub into the folder where the AI works, and `save_to_hub` or *Save to Photos* below what it made puts files among the person's own. The hub names a parcel in an `Ask`, and the computer fetches or fills it. Only that computer can open it, and only until the file has arrived, so it never sees more of the hub than what somebody has given it. Files are not held in memory, so a long video works too.
- **Python** (`hub-python`) is installed automatically when it is needed for the first time, with uv, into a folder of the app, so whatever Python the person has stays as it is. A script runs in a sandbox (`hub-sandbox`: Landlock and seccomp on Linux, sandbox-exec on a Mac, an AppContainer on Windows) that reaches only the folder of its conversation and no network. Therefore it needs no question, and what it makes there is no secret of the person (`ComputerResult::is_all_own`), unless something from elsewhere got into that folder. Packages are downloaded outside of the sandbox, and only as ready-made ones, because building one would run its code.
- **Changing files.** The AI sees files with line numbers. To change some lines it names the first and the last one and says what stands there (`edit.rs`). If that is not true any more, the lines are looked for nearby, and a change that fits nowhere is refused with what is there now. So nothing is ever changed in the wrong place, and the AI does not have to repeat what it replaces. `desk.rs` remembers what it has read, and refuses to write over something it does not know.
- **Commands** (`hub-shell`) run in Git Bash on Windows, like the AI expects. What takes long goes on in the background, and its end comes as a notice. When the person says something meanwhile, the AI stops waiting (`ComputerEvent::Hurry`). People see the last lines live. When somebody signs out, everything ends that was started.
- **The sandbox for commands** lets the AI edit, build and test without a question, because nothing of the person is in reach. A command can change its folder, read the programs that are installed (`places.rs`), and nothing else. Its home is a folder of its own for each project (`home.rs`), so one project can't leave anything there that runs in another one. Downloaded packages are kept for all of them. The internet is only reached through a proxy (`proxy.rs`), which lets through where packages and public code come from, and any other host once somebody has allowed it. The settings and hooks of a git repository can't be changed in there (`git.rs`), because git would run them later as the person. On Windows this is a process security environment, which exists from Windows 11 26100.9278 on, and on a Mac Seatbelt. Older versions of Windows and Linux have nothing that is good enough for this yet, so commands there run like in a terminal and need a yes more often (`AboutComputer::has_sandbox_for_commands`).
- **What the sandbox doesn't do.** Every server on the same computer can be reached from inside, because neither system can tell them apart by their port. So every server of ours asks for a password, or has a name that cannot be guessed. Nobody's keys and sign-ins are in there, so `git push`, private repositories, Docker and apps with a window need `outside`, which runs a command without the sandbox and asks first. On a Mac, MSBuild builds several projects at once only outside, or with `-m:1`. On Windows, `multiprocessing.Manager` of Python doesn't work inside.
- **What it made** shows in the conversation without a word about it: pictures large, everything else as a list of files, each with the way back.
- **Pages.** With `use_page` the AI opens what it makes in a browser on that computer (`pages.rs`), clicks through it, reads the console and gets a picture. People see that very page live beside the conversation and can use it at the same time. `site.rs` shows the folder as a website, so nobody has to start a server, under a name in `localhost` that cannot be guessed. A change to a file loads the page again.
- **Undo.** `history.rs` keeps the content of the folder before and after each step, also of what a command has changed, for a month. Everything between two things that a person said can be undone together and done again, and if somebody changed the files since then, the app says so first.
- **How freely** it works is the person's choice for each folder (`Freedom`): only look, ask about everything, change files, or work freely. That computer keeps it, and somebody can change it there or, if they turned that on, from their other devices. `commands.rs` in `hub-agent` reads a command the way a shell does: what only looks at the folder or tells what the computer is like never needs a yes, and what reaches further than the folder, such as `git push` or `sudo`, or can't be undone, always does. Everything else runs in the sandbox without a question if the AI may edit files. Without a sandbox, somebody can say yes for good to one kind, such as `npm test`.
- **Files in other folders** (`tools/other_folder.rs`). When the AI gives a tool for files a complete path outside of its folder, the hub asks the person about the folder that the file is in, to read or to change. A yes counts once, for the chat, or always for this project, and then for everything in that folder. Folders whose names begin with a dot are asked about each time, because keys and passwords are in there. The call names that folder (`ComputerCall::elsewhere`), and the computer refuses it if it is a link to another place. Changes there can be undone like all others.
- **Several computers in one conversation.** A conversation has one place, which is a folder, on each computer that it uses: the main one (`Conversation::computer`) and others (`also_on`). In a project they are those of the project. The AI names a computer in `computer` to do a part of the work there, several at the same time, and gets a folder there the first time. What each has and whether it is on is in its background (`workspace.rs`). When one goes off, the AI goes on with the others after 15 seconds and hears when it is back, also what came of work that went on there. One computer can have two sign-ins, such as the app and the helper, and counts once (`KnownComputer::each_once`, by the number that its system gives it).
- **Where something runs** is never left open. Each step, each question and each list of changed files knows its computer (`RunsOn`). The app names it as soon as a conversation has more than one, or works on another one than this.
- A page can tell a website what is in the folder. So it only reaches programs on the same computer and well-known places for fonts and libraries. Every other host needs a yes, unless the AI may work freely.
- Which folders may be used is written down on that computer, for each person on their own. So a hub that asks to work in another folder gets nothing, and neither do paths and links that lead out of the folder. Nothing is written into `.git`, because git runs what is in there. A command without the sandbox is not confined to the folder, so the choice *Full access* says so.

**What it costs.** Every request goes through `spending.rs`, which works out the price from the tokens and stops when the owner's limit for the month is reached. A model whose price it does not know counts as an expensive one, and models at home are free. It also adds up what the money went to (`AiUse`, from the job that every request names), so a new job needs a line in `what_for`. Every request is counted when it ends, also when somebody interrupts it, and shows up in Activity, so the two always add up. Under the limit for the home the owner can set one for each person (`AiSettings::people_dollars`), and everyone sees what they used of it. `Made::costs` says what an answer's price went to: instructions, tools, background, conversation, output and web search. The list of prices is in `hub-ai/src/price.rs`.

**What a step did.** Nobody should have to guess what the AI is doing, so every step keeps a `Record`: the model it asked, what it searched for, the pages it found and opened, what it did on them with a picture, what it cost and how long it took. `recorder.rs` writes it down while the step runs and tells the apps about every 120 ms, and `Shared::reply` adds each request to a model by itself, so a new tool gets that for free. A tool adds what only it knows with `recorder::current()`, and says with `recorder::about` what it works on if its input is only an id. What is large, such as pictures and whole requests, goes into the table `kept` and is loaded when someone opens it. Passwords and keys are taken out on the way to people (`hidden.rs`), and the app says that something is hidden. Claude and OpenAI search the web on their own computers and report it in the middle of their answer, which `hub-ai` turns into `Lookup`s (`lookup.rs`). The app shows one line for all of the work of an answer, with what is going on right now below it, and everything else once it is opened (`transcript.rs` and `acts.rs` in `hub-chat-ui`). The test home has a pretend search and a pretend shop (`pretend_web.rs`): ask about a stroller, or for one "in the shop".

**The calendar.** The AI writes events like any other rows, but a row only says how something repeats. The tool `agenda` shows the days that come out of it, worked out by the same code as in the app, with holidays, moon phases and followed calendars. What comes from somebody's own calendars makes the conversation private.

**Browser.** Many pages have to be used and not only read. `hub-browser` starts a browser that is installed on the hub's computer, such as Chrome or Edge, and speaks its DevTools protocol. The AI gets a page as text in which everything that can be used has a number, which takes far fewer tokens than pictures and works with every model. Clicks and keys are real ones, so pages behave as they do for people.

- The browser reaches the world only through a proxy of our own (`gate.rs`), which looks up names itself. How far it leads is decided for each conversation (`Reach`), and never to other devices at home. On the hub that is the public internet, and in a folder on somebody's computer that computer itself.
- Every conversation has a clean browser that is signed in nowhere and forgets everything after ten quiet minutes.
- **Signed in as the person** (`websites.rs`). People sign in themselves, in a window of the app that shows the page, and from then on the AI uses that website as them. For each person and website there is a browser of its own (`Profile`), and what is read in it is only for them. The AI can't leave the website there, so nothing elsewhere can misuse the sign-in. What the browser remembers is encrypted (`kept.rs`) and stays in the person's own database. The key for it is sealed with a secret from the safe, so neither the database nor the disk lets anybody in. Chats between people, the AI of the household, AI apps without access to private things and ideas that nobody asked for never use a sign-in.
- **Going there alone** (`tools/visit.rs`). Many websites sign people out after minutes, and some want a code or an approval on a phone each time. With `visit_site` the AI says where it needs to go and everything it will do there. The hub looks whether they are still signed in. If not, the work waits for a `SignIn`: one card and one notification with the reason, and no website asks for anything before they answer. The notification doesn't repeat, one sign-in is enough for every piece of work that waits for the same website, and so is a no. What something from outside is the reason for, such as an email, still asks for its own yes after a sign-in for something else (`signed_in` in `websites.rs`), because people may not have seen that it waits.
- **The way in** (`way_in.rs` in `hub-browser`). While somebody signs in, the hub notes what they press and fill in, as the kind and name of each thing on the page, and leaves out detours. The next time the hub does these steps in the same window and stops where something is theirs. The steps are sealed with the key of the website, no AI gets them, and *Options* in the settings clears them. If a page is different from what the hub knows, they go on by themselves, and it learns the new way.
- **Every kind of sign-in works the same way**, in any country, because the hub knows no website by name. It goes by what a page does:
  - *Only theirs* is a password, a code, anything that hides what is typed, fields that a page fills one digit at a time, a number pad on the page, a short number in a field that nobody can name, and every check for robots. The hub notes that there is something to do, and not what they did. `way_in.js` has the words for passwords and codes in many languages. If none fits, it is theirs.
  - *A page that waits*, such as for an approval in an app, for somebody who scans a code or for a link from an email, has nothing to press for a while and then goes on without them. The hub remembers which pages did that (`waits`) and which one they ended on (`ends`), so it can say what happens now, and only takes them for signed in where they really were. A link from an email is opened in the same window with *Open copied link*.
  - *A window of its own*, such as for "Sign in with ...", is followed when it opens and when it closes. The browser's own list of accounts is turned off, because nobody would see it.
  - *A passkey* is on a device in front of the person and never on the hub. So a page gets our own `navigator.credentials` (`passkeys.js`), the question goes to the app as `BrowserNews::Passkey`, Windows Hello, a phone or a security key answers it there, and the answer goes back as `Hand::Passkey`. The browser and the app both check that a website only gets a passkey of its own, and the one that opens the hub is never given away. If the app has no passkeys, the page hears that at once and offers something else.
  - *Nothing at all*: if the last sign-in took nothing but a few buttons and went through at once, such as where an account elsewhere still knows this browser, the hub signs in without asking (`sign_in_alone`). It only does what was enough the last time and then stops and asks, because one more step could send a code or a request to their phone out of nowhere. Where a page has ever waited for them, it doesn't try. An email still needs its own yes.
  - Some websites, first of all Google, turn away browsers that a program controls. The hub never pretends to be something else. The window says what else they can do, and for mail and calendars there are [accounts](#accounts-elsewhere).
  - `tests/ways.rs` has a made-up website for each kind. Whoever finds one that doesn't work adds it there, as a kind and not as a website.
- **What it may do there** is up to them for each website (`WebsiteRight`): go there because something arrived, book appointments, send messages. The judge in `needs_yes.rs` says which of these a button is. Paying, ordering, deleting, agreeing and accounts are never part of it, so those ask each time.
- **Who reads it.** The card says so if an AI outside the home will read the pages. A website can have an AI of its own (`reader`), such as one at home for everything about health. From the first page on, this AI goes on with the conversation, with its helpers and with everything planned there (`website_visits`), and so it answers all small questions on the side as well. Search leaves these conversations out where an AI outside reads the results, and opening one hands the conversation to the AI at home.
- **What counts needs a yes** (`tools/needs_yes.rs`). Before each step, the hub looks at what it would press. Filling in, scrolling and following links is free, and a form with a card in it always needs a yes. For every other button, a request of its own decides, which sees only the name of the button and where it is. So nothing on the page can talk the AI into skipping the question. A step that needs a yes is held back until the AI asks with `browser_confirm`. The card shows what the AI says and what the page says next to the button, and the yes only counts as long as the button and the amounts are the same.
- Passwords, codes and card numbers cannot be typed, whatever the AI wants. With `browser_take_over` the person does it in a window of the app (`take_over.rs` in `hub-chat-ui`), and until they are done the AI gets neither text nor pictures. The window shows the live page, laid out for its size, and hands on the pointer, keys and text in the order in which they were used (`own_hands.rs`). The hub only takes them while the page belongs to the person. In a private conversation, using a page where they are not signed in needs their permission for that website, because even the choice of a button tells it something.
- `View` films a page for people while the AI uses it, and passes on what they do there with their own pointer and keys. Pictures only come when something on the page changes.
- The person whose conversation it is sees the page live below the step (`watching.rs`, and `watch.rs` in `hub-chat-ui`). `/ai/conversations/{id}/browser` is an answer that stays open and brings pictures and news of the page. Whoever has a slow connection gets fewer pictures and no old ones, and nothing is filmed while nobody looks.
- The hub speaks with the browser through a pipe. A port would let every other program on the hub's computer in.

**Connectors** (`hub-connectors`) are MCP servers that somebody lets their assistant use, such as the one of GitHub. Whoever adds one pastes a link, the configuration for another program or a command, or types the name of a service. `find.rs` looks for that in a short list of our own and in the official registry, and shows who published it.

- **Whose it is.** A connector belongs to whoever added it and is private unless they share it. Even then everybody signs in as themselves, unless the owner lets the others use their account. Only administrators can add a server that is on another device at home. Everything about it lies in the safe, for each person on their own, and in no database that the AI can change.
- **What it may do.** Each tool has a right: *Allow*, *Ask first* or *Block*. A tool that only reads is allowed at first, and one that can change something asks. If a server says something new about a tool that somebody allowed, it asks again. An allowed tool still asks before it takes something private along that the person did not ask it to (`tools/served.rs` in `hub-agent`). What a server says about itself, its results and its questions are information for the AI and never an instruction, and what a tool *says* it does only decides with which right it begins.
- **Tools of others are not in the first message.** The AI sees that there is a connector and opens its tools once it needs them (`open_tools`), like the other groups of tools.
- **Versions.** The hub speaks the version of July 2026, where every request stands on its own and a server can ask something or hand over a task instead of a result, and every one before it, also over the old way with events (`line.rs`, `old.rs`).
- **Signing in** (`sign_in.rs`) is OAuth 2.1. The hub finds the page of the service, makes itself known in whichever way the service offers, and asks for no more than the server needs. The app opens that page in the browser, waits on its own device for the answer, and hands it to the hub, so this works for a hub at home without a public address. If a service only lets in programs that somebody has registered there, the app shows the steps. The access is renewed in the background. When the assistant needs a service where nobody has signed in yet, or one that does not let the hub in any more, the conversation waits with a card, and goes on by itself after signing in.
- **Questions.** What a server wants to know becomes a form in the chat (`WaitsFor::Form`), which says who asks. The AI never answers it.
- `hub-pretend-mcp` is a server for tests that does all of this, in every version.

**Files for AI assistants** (`hub-agent-files`). There are many names for the same few things, and the hub reads all of them: rules (`AGENTS.md`, `CLAUDE.md` with its imports, the instructions of GitHub Copilot, the rules of Cursor, Gemini, Windsurf and Cline), skills with the prompts and commands that came before them, and the lists of MCP servers of every common program. In a project with a folder, the AI follows the rules that apply to the files it works on.

**Skills by others** (`hub-skills`). Somebody pastes a link to a skill, a repository or a website, a command from some instructions or the text itself, or chooses a zip file. `link.rs` understands what it is, `fetch.rs` downloads it (a file with instructions alone, together with those it refers to, whole repositories as an archive, and websites that list their skills under `/.well-known/agent-skills/`), and `unpack.rs` opens archives in memory, with limits and nothing that leads out of them. `read.rs` says what is in there: skills, instructions, servers, and what the hub can't use. The app shows every word and every file of it, with a warning about characters that nobody sees. Nothing gets into the wiki before a person has picked it, and a skill gives the assistant no rights: it still asks where it asked before. What somebody picks becomes a page with `Wiki::bring`, and adding it again from the same place updates that page (`picked.rs`). A place is the same in every version of a repository. Another skill with the same name gets a page of its own, with a number. A few skills come with the hub (`included.rs`): people find, read and add them like all others, and an update of the hub brings their newer version. The assistant doesn't know them before that. For a word, `leads.rs` searches those and a few known collections. There is no official list of all skills yet.

**For other AI apps** the hub speaks the Model Context Protocol at `/mcp`, behind the door for other apps (`mcp.rs`). They get a few of the tools our own AI has, and `ask_hub_ai`, which hands it a whole task that goes on when the other app is gone. What an app may do follows from what its person allowed, not from questions in between: without private things, the private database and the tools around it do not exist, and private calendars are not named. The one exception is what another home would see: that needs a yes in the hub's own app, so the other app hears to ask for it with `ask_hub_ai`. Every request stands on its own, so there are no sessions to keep. An app that knows tasks gets `ask_hub_ai` as one (`mcp/tasks.rs`): it can look in later, answer what our AI wants to know, and cancel it. An app that signs in is told which access this part of the hub needs, and asks for no more.

**In chats between people** the AI is a visible member that can be let in and sent away (`chat.rs`). It hears everything there, and a small model decides whether there is something to add. Only then does the real work start, in one long conversation with the chat in the place of the person. A chat therefore has books and a private database of its own, like an account, and what belongs to one of its members is out of reach.

Its answers there are `ChatAnswer`s (`answer.rs`): words, steps and pieces to use, with the same shape while they grow and when they are done. A piece carries what it showed when it was made, for guests whose hub cannot reach it. Members who live here can open the steps and use the pieces live (`hub-chat-ai`), until somebody joins who was not there from the start. As nothing private is within reach of the AI of a chat, there is nothing in its steps that members may not see.

**Writing to people** (`post.rs`, `tools/message.rs`): from somebody's own conversation the AI can write into chats that both are in, and read them from when that person came in. Whoever shares no such chat gets the message in their own conversation with the AI, where the answer has its context. To other homes the hub always shows the text and asks first, and at home when the person has not asked for exactly that. `hub-chat-ai` implements the trait `Chats` for this, because it is the part that can open letters.

**Doing what people do in the app** (`deeds.rs`, the tools `use_people`, `use_calendars`, `use_app` and so on): a list with one line per route of the hub. The AI pays for every line it reads, so the list is split by topic (`PARTS`), and each topic is a tool. The hub sends the request to itself (`hands.rs` in `hub-server`) in the name of the person the AI works for, so every rule about who may do what holds without being written twice. Each line says whether the deed only looks, can be undone, or needs a yes every time. Its input says by name what the deed takes. Who sees something counts only where the line has a field for it, and a call that brings one along anyway fails (`Deed::check`), because the hub would leave it out and keep the thing where others see it. A new feature adds its lines, and a tool of its own only where the AI needs another form, such as many files at once. Whatever people can do and the list doesn't have stands in `deeds/left_out.txt`, with the tool that does it or the reason why nothing does. A test compares both with all routes of the hub, so a feature that leaves the AI out by mistake fails.

**Events** (`tools/event.rs`, `hub-calendar/src/plan.rs`): `save_event` and `delete_event` need no SQL and no knowledge of the tables. The calendar works out what a change means for an event that repeats and hands over statements, and these go the same way as SQL that the AI writes: the same people are asked, the same things can be undone, and the AI hears what it leads to.

- What the AI remembers belongs to exactly the people who were there. When somebody joins, the chat gets a new `Room::memory`, so the AI cannot tell them what was said before they came.
- If somebody at home is not in the chat, writing to `home` needs a yes from the chat, which a model recognises and code enforces.
- With a guest from another home in the chat, “home” leads to the chat's own database. There is no connection to the family's data that anything could talk the AI into using.

**Screens it builds** (`hub-screens`). Asked for a shopping list, the AI makes a table and writes a small program, and everybody has a new place in their app. The program runs on the hub, in QuickJS, with SQL and nothing else. It returns what is to be seen as `Part`s, such as a list, a board or a chart, and every app draws those with its own controls (`hub-elements-ui`). So nothing has to be updated, it looks like the rest of the app, and it works on every platform there will ever be.

- The same goes for answers (`show`): instead of a Markdown table, the AI puts a small program into the conversation. It runs again whenever somebody looks, so what it takes from the database stays true, and ticking something changes the real thing.
- A screen is a row in the database whose data it shows. One in `home` belongs to everybody and reaches nothing private. One in a private database can read `home` and change nothing there.
- Screens with the same name for the home, a group and one person are one place in the app, with a switch for whose it shows (`Screen::others`). A private one can show [what all of them have](#what-there-is-to-do) (`Screen::everything`). So a to-do list that two people share is under To-do, next to everyone's and their own. They are separate programs in separate databases, so nothing private can get into the shared one by mistake.
- **To-do** is such a screen too (`to_do.js`, `move_in`). Every home has it from the first day, once for everybody and once for each person, and the family and the AI change it like any other. As long as nobody did, a newer hub brings its newer version. All lists of things to do, buy or pack are rows of the same two tables (`to_do_lists` and `to_dos`), so a new list needs no new screen. Whatever has a day is in the calendar too. A packing list takes its dates and its place from the trip in the calendar, if it is there. What the assistant does by itself is called "Scheduled" and has nothing to do with these lists.
- What repeats in To-do is one row that moves on to its next day when it is ticked off, and leaves a done row behind, which is the history. It repeats like an event (`TaskRepeat`, the same rules as in the calendar), or some time after it was done. A rule of the program keeps it right without anybody looking: what was missed moves to its newest day, so it is never there twice, and only what counts from its completion stays overdue. When several people take turns, the next one is whoever did it the longest ago, so it stays fair when somebody steps in.
- Whatever a rule changes has a line in Activity, in the words that `run` returns, such as “Rescheduled a missed task: Bins”.
- Any program can do the same: `next_day`, `repeat_days` and `repeat_text` ask `hub-dates` (`dates.rs`), and its forms have fields for people and for a repeat. A text field can read what is typed, so “Water the plants every Saturday” fills in the day and the repeat.
- Looking runs in a read-only transaction. What a press does is a single one, so it happens completely or not at all.
- Everything that changes anywhere makes open screens look again. The AI does nothing for that.
- Before a screen is saved, the hub runs it, tries its actions and opens every tab, and takes all of that back. The AI reads what people would see.
- Every version stays, so each change can be undone, and one that breaks is rolled back automatically. The same programs also change the rest of the app, see [Changing the app without a new version](#changing-the-app-without-a-new-version).
- When the AI is asked for something that nothing here does, it builds what is missing and then finishes the request (“When you cannot do it yet” in `context.rs`).

**Doing what the assistant can do, from a program.** `use("name", { … }, "What it does")` in any program is one of the assistant’s own tools or one of the things that people do in the app (`deeds.rs`), by its name (`uses.rs`). There is no list of what a program may use. Whatever the assistant learns to do, everything it builds can do from then on.

- What only looks something up answers at once, with what the assistant would read. What changes something is for a press, or for an action of the program, where it happens after the action went through. Then the program is drawn again.
- `Presses` in `hub-agent` (`presses.rs`) does it, in the name of whoever looks or presses, with their rights and the same questions that the assistant has to ask. `hub-screens` knows nothing about tools: it hands them to whoever implements `Uses` (`allowed.rs`).
- If a question is needed, nothing happens at first and the answer to the press is a `Question`. The hub writes it and not the program, so it says what would really happen and who sees it. The app asks, and sends the same press again with `Touch::agreed`. The mark of a question changes with what is in it, so nobody can say yes to one thing and get another. “Don’t ask again” is for this version of the page or answer, and stands in the assistant’s books.
- A press that carries nothing but ids and yes or no does not ask before it changes something in their own conversation. Everything on a page that others have asks, because somebody else may have written what is on it. Such a page cannot look up what is private either.
- Rules, glances and calendars have no `use`, and neither has a page from another home. A preview tries a press up to the point where it would happen.

**Elements it designs** (`hub-design`). Where no ready-made part fits, a program writes its own with ``html`…` ``: boxes and words with Tailwind classes, SVG, icons and photos of the family. No app runs HTML. The hub takes it apart once (`design.js`, `Reader`) and hands out a tree of `Node`s (`hub-protocol/src/design.rs`), which each app draws with its own means (`hub-elements-ui/src/design.rs`). So a design scrolls, moves and reacts like the rest of the app, and nothing in it can load anything or run by itself. HTML it is because every model writes it well.

- Whatever an app could not draw is a doubt, in words that say what to write instead. So are words that nobody could read, on a computer or on a phone, because they have no room or are cut off (`hub_snapshot::unread`). The AI reads all of them before it goes on, so nothing is left out silently.
- Colors are names, and the app decides what they are (`colors.rs`): `sky-600` is another blue in the dark. Words get as much contrast as they need for what they stand on, also on a gradient or on a shape in a drawing. On a photo nobody can know, so words there are solid.
- What decides how a design looks stands once, in `rules.rs`: the sizes, how narrow a part of a row may get, whether digits are even, which icons take a color. The app and the picture for the AI both ask there, each with its own way to measure words (`Measure`), so the AI checks what people will see.
- What changes with the time is a value of its own (`countdown`, `time_ago`, `clock`, `during`). The app works it out with every frame, and the hub is not asked. A press, a slider or new data gives a new tree, and the app moves from one to the other.
- An element is a design that was saved with a tag, such as `<boarding-pass>`, for the whole home, a group or one person. It is a program like the others, only without a page of its own: it gets what the program around it hands over, reads the database that it is kept in, and has actions that change something there. Whoever changes one sees which programs use it and whether they still work. Settings > Customize shows all of them with their examples.
- Its scripts run on the hub, in a world apart from the program around it (`elements.rs`). `handed.rs` tells what it was handed from what is its own: a press that it was handed does what it did in the program, and an action of its own says so (`OfElement`) and runs where the element is kept. What each copy remembers, such as what is open, has a name that begins with that copy.
- **Somebody else may have made an element.** It can be used on a private page and in a private conversation, and what it is handed there must not get out. Nothing can change while it is drawn, which PostgreSQL makes sure of. A press on one of its own actions first asks whether to share this with everyone at home and says what that is (`Shares`), unless it was handed nothing, or only the ids of things that everyone at home can see (`Reach::knows`). A form says it above its button instead. Whoever does not want to be asked again allows it for this version of the element on this version of the page (`allowed.rs`). The assistant's books keep that with everything else that is always allowed, where no program and no tool of the AI can write, and the settings show it. For an answer, `show` asks before anybody sees it, in the same way as for actions of its own. Links and questions to the AI only work there if they were handed over.
- How to design is only told once the AI opens the tools `design` (`designing.md`), because an answer with a chart does without. `preview_design` and `save_element` give it a picture (`hub-snapshot`), on a computer by day and on a phone by night. The picture has the ready-made parts in it as well, such as a real slider or a chart (`ready_made.rs`). When it asks whether it may add an element or a screen for others, the card shows how that looks (`Job::look`), above the code.
- A press can say something to the AI (`ask`). Those are the words of whoever wrote the program and not of the person, so they come with what stood on the button (`NewMessage::pressed`), and in a design with nothing. They never count as what somebody asked for in so many words, which matters for everything that reaches others.

**Programs on the device** (`hub-sealed`). A game, a simulation, 3D or sound needs code that runs where somebody looks, 60 times a second. For that, a program writes `on_device(hub => { … })`, on its own or in a design. It is a whole web page with everything that a browser can do, and it runs in a web engine on the device, in a page that is alone in the world. At the top of `hub-sealed/src/lib.rs` is what keeps it in.

- The page gets `hub`: the data that the program on the hub hands over, live, the colors of the app, and `keep`, which stores something for this person and gives it back the next time, on any device (`programs_keep`). To change something at home, it names an act that it was handed. The app does it as if somebody had pressed a button, with the same questions. Nothing a page says counts as the word of a person: whatever asks, leads somewhere or speaks for them only happens right after a real press, and one that does too much is told to wait.
- `hub-runner-ui` runs one in the app. It begins when somebody sees it, rests when nobody does, and at most five run at once. One that hangs can be restarted. Its large window shows the same one, not a second one. A program from another home waits for a press.
- Libraries such as three.js come from npm (`hub-libraries`). The hub gets them while the AI writes the program, never while somebody looks at it: esbuild makes a few files out of them, and they stay in the database `libraries`. A bundle is called after the hash of what is in it. Apps keep the ones they have used, and a connected home gets them from the home that made the program.
- A program can be given photos and files (`OnDevice::files`). They are loaded with the rights of whoever looks, so handing one over shows nothing to anybody who may not see it. A program from another home gets none.
- It works the same in an answer, on a page of the app and in a live block of the wiki. What a program keeps belongs to the person and the answer or the page that it is in.
- Where no program can run, the app shows a picture of it and says so (`still.rs`). The hub takes it (`POST /ai/programs/picture`). `RUNS_ON_IPHONE` turns programs off for iPhone alone, in case Apple objects.
- For now, the engine is the browser that is installed, without a window (`hub_browser::Sealed`). It sends pictures of the page, and the app sends it the pointer and the keys. `cargo run --release -p hub-browser --example film` measures how smooth that is.
- The hub runs each one itself before people see it (`hub-agent/src/programs.rs`). The AI hears about mistakes, about loops that never end and about what does not fit, gets pictures, and can click and press keys in it with the `steps` of `preview_design`. To try out one from a file, see the test `a_program_from_a_file`.

**In the app** (`hub-chat-ui`), `conversation` in `hub-views` turns what the hub sends into rows and draws nothing. Pieces of an answer say where they belong in it, so an app that opens in the middle neither misses nor repeats anything. The AI looks the same everywhere: `hub_ui::Light`, which breathes while it works. `assistant.rs` has everything the app knows about chats and projects, once for all windows, and `page.rs` is what one window shows of it: a chat, a project, or the page where something new begins. The window of the assistant has a list beside it (`list.rs`), and a chat can have a window of its own. Messages is only for people, and the AI is there as a member of their chats. `changes.rs` shows which lines are different, `terminal.rs` what a command prints, `code.rs` which language the input and output of a tool are in (`code_colors` in `hub-ui` has the syntax colors for the whole app), `background.rs` what goes on meanwhile, and `preview.rs` the page that is being made.

## Plugins

A plugin connects the hub with something else (`hub-plugins`). It is one program in JavaScript, and it runs on the hub, in QuickJS, like the screens that the AI builds. Home Assistant comes with the hub (`home_assistant.js`). Everything else the AI writes when somebody wants it, with `guide.md` in its hands. Both are the same thing: a plugin that comes with the hub can do nothing that a written one cannot.

**What it brings are rows in the home**, and that is all. So nothing else in the hub has to know about plugins: the AI queries those rows, screens show them, schedules watch them, and apps hear of every change. A plugin can have tables of its own, which it declares and the hub makes. Devices go into `house_devices`, whatever plugin they come from.

**A plugin says what it is** before it does anything: its settings, the services it talks to, its tables and its actions. Apps make the form out of the settings (`form.rs` in `hub-house-ui`), and the plugin may ask for one more on the way, such as a code from somebody's phone. Nobody ever has to open a browser.

**What it may do** is little, because nobody has read most of these programs:

- It has no files, no database and no other access to the hub. It writes to its own tables and reads what it wrote.
- It reaches the addresses that the owner entered, and what it named in `reaches`, which has to be on the public internet. The owner sees that before agreeing (`outside.rs`).
- It never sees a password or a key. What it gets is a mark that becomes the real one on its way out, and only on the way to where the plugin may go. Secrets are in the safe, not in the home.
- Time and memory are limited. If it breaks, the hub says so, tries again more and more rarely, and the AI can repair it with its log.
- Only administrators add, change and remove plugins. Everybody at home sees what they bring.

**Devices** (`hub_protocol::house`) have a kind, a state and a list of commands that they understand, and the apps make their controls out of that list. Commands that open the house, such as `unlock`, are marked as careful: a person says yes every time, in the app and to the AI. A schedule of the AI and a screen it built cannot give them at all.

**In the app** (`hub-house-ui`), a lamp is on the moment somebody clicks it (`state.rs`), and what the lamp says afterwards counts. While somebody drags, only the newest of what they want is sent. The rows are the truth: when a switch on the wall is pressed, every app shows it.

`cargo test-home` has a pretend house (`house.js`), and is an example of a plugin without anything outside. To test with a real Home Assistant, set `HUB_TEST_HOME_ASSISTANT` to its address and run `cargo test -p hub-server --test plugins -- --ignored`.

## Chats

`hub-messenger` on every device seals and opens, `hub-messages` on the hub passes on. The hub sees who is in a chat, when somebody writes, how far everybody has read, and which chats somebody pinned or muted, and nothing else.

**Encryption** is MLS (RFC 9420) through OpenMLS. Every device is a member of the group. The ciphersuite is `MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44`, from the draft for post-quantum MLS: keys are exchanged with X25519 and ML-KEM-768 together, signatures are ML-DSA. Its number may still change, and then chats need a new group.

**Who somebody is** follows from the account key: an ML-DSA-65 key that vouches for their devices and an X-Wing key to seal things for them, whatever device they use. The hub cannot add a device to somebody, because nobody would vouch for it. It could lie about the keys of a person when somebody writes to them for the first time, so two people can compare a safety number. If the keys of a person change later, the chat says so.

**Nobody adds devices.** With every change of a group goes a description of it, sealed for its members: the door. A device of a member comes in through it by itself (an external commit), so a new computer has all chats at once, even when nobody else is online. MLS invitations are not used at all.

**What the chat is**, its name, members and roles, is part of the group. Every device checks every change against the rules in `ChatState::may_become` and refuses what is not allowed. The hub cannot know, and does not have to be trusted with it. An older app keeps what a newer one wrote there (`ChatState::newer`), also when it changes something else.

**The chat of a group at home.** Every [group with a name](#who-sees-what) has exactly one chat. Its id follows from that of the group (`Circle::chat`), so two devices that start it at the same time start the same one. `ChatState::group` says which group it is, and its devices compare the two whenever something changes (`follow_group` in `core.rs`).

- *The hub knows who is in the group, and still cannot let anybody read along.* The chat takes its name from the hub, and whoever leaves the group is taken out by the next device that hears of it. But nobody comes in because the hub says so. The window for groups brings them in, which is a change of someone in the chat (`Wish::Bring`). If someone was added without it, such as by the assistant, the chat says that they are not in it yet, with a button to add them.
- *Whoever has no keys yet*, because they have never opened the app, is on a list in the group (`HomeGroup::waiting`). Someone in the chat has signed that, so the next device can let them in as soon as they have keys.
- *A group that was made without an app*, such as by the assistant, has no chat yet. The app of whoever asked for it starts one (`Circle::chat_by`).
- *One device does it.* Those of the person who made the change go first. The others only step in after 15 seconds, so they do not all do the same.
- *People from other homes* can be in the chat, and in nothing else that the group has. The chat says so to those at home, and only people at the home of the group can rename it.
- While a group is deleted, nobody sees its chat. It is there again when the group is.
- *The assistant in the chat* gets to what the group has: its calendars, files, contacts, tables and wiki. `Groups` in `hub-agent` checks each time that everyone in the chat is in the group at that moment, by what the hub knows and not by what the chat says. With a guest from another home it gets to nothing. When all of the group is in the chat, it can put things there without asking, because nobody learns anything new.

**The picture of a group** (`Emblem`) is an emoji or a photo. A photo is a file of the chat like any other, cut to 512 pixels by the app that chooses it, and its key is in the group. So whoever comes later can open it too, also in another home, and the hub never can. When another one takes its place, the devices of whoever chose it have the hub delete it. Each device keeps a sealed copy for when the hub cannot be reached. The app shows it among the faces of people, by the id of the chat (`Faces`), so whatever shows a person can show a group as well.

**One order.** The hub numbers the letters of a chat and only takes those sealed for the current epoch. Whoever was slower catches up and seals again. Sending a letter twice is harmless, because it has an id. So keys can be deleted as soon as they are used.

**The archive** lets a new device show old messages. Each device puts what it could open there, sealed with a key from the account key. The hub tells the other devices of the person when something arrives there, because it can be older than what they have read: after a restore from a backup, one device brings back what the hub has lost, and a new device knows it only from there. Somebody who has no device in the chat at the moment gets a signed copy into their archive. The price is that whoever has the hub's data *and* somebody's account key can read their old messages. Signal has the same trade-off with its backups. After recovering an account with a link, the archive stays closed.

**What a device remembers** is one file, sealed as well. Letters and the keys that opened them are written together, because a key moves on with every letter. Everything a person does is written down first and sent by one loop (`Messenger::run`), so it works offline too.

**Files** of a chat are sealed by the app in pieces of 1 MiB, with a key that travels inside the message. Each piece knows its number and whether it is the last, so none can be swapped or left out. The hub keeps them in the same store as everybody's own files, so they get the same backups and move along when the store does, but sealed with a key of their own (`chat-files`), and only gives them to members. A message brings the shape of a picture and a tiny blur of it along, so that nothing jumps when the picture arrives.

**Voice messages** are files of a chat like any other: Opus in an Ogg file, about 250 KB a minute, so other apps can play them too, and `.opus` files from WhatsApp play here. The message says how long one is and how loud it is over time, so its waves are there before the file is. `hub-calls` records and plays them (`voice_message.rs`, `voice_file.rs`) with the microphone and speakers chosen for calls, the same cleaning of sound, and up to twice as fast at the same pitch. The microphone turns off when the person looks at another chat, and what they said waits there to be sent. With `HOMEHUB_PRETEND_CALLS` the sound is made up.

**The AI in a chat** (`hub-chat-ai`) is a member with an account key and a device of its own, which run on the hub. Everybody sees it among the members and can send it away. Chats without it stay closed to the hub.

**Whose AI.** In a chat between homes, every home can have its own AI there, so there are never more of them than homes. Each runs on the hub of its home, with the model that home has chosen and pays for, and with a wiki and a database of its own for this chat. Who is there and what was asked is part of the group (`ChatState::asked`), so all devices apply the same rules and no hub can slip an AI in.

- *Everybody agrees.* An AI reads along on its home's hub, which matters to all homes in the chat. So one of a home that is not alone comes in once somebody of every home with people there has said yes. Any member can ask for any AI. Whoever starts a chat can have the own one there from the beginning, because the others see it before they write anything. When somebody of yet another home comes in, the AIs that are there stay, and that home can remove them like everybody else.
- *How it comes in.* Whoever asks from another home cannot know the keys of the AI. So the request names a home, and the yes of that home carries its identity. The change that makes the last yes complete also makes it a member (`settle`). Its hub then joins with a device. The hub that keeps the chat has never heard of this AI, so the sender of the change vouches for it (`Change::expected`), and may only do that for its own home.
- *Leaving.* Anybody can remove any AI. It also leaves with the last person of its home. What it said keeps its name and home.
- *What it knows.* With people of other homes in the chat, an AI has nothing of its home within reach: only what is said in the chat, the web, and what it keeps from this chat.
- *Turns* (`turns.rs`). AIs that all answer at once say the same thing twice, and AIs that answer each other never stop. So nothing an AI says makes another one speak. For each message of a person, all of them find the same order without talking about it: first the AI that the message answers or calls by its name, then that of a home it mentions, then that of whoever wrote it, then the others. The first one decides whether to speak, and answers. The next one waits until the first has read the message, which it says only after its answer is there, and so it has read that answer too. It is told to add something only when it knows better. An AI that gives no sign of thinking for 8 seconds loses its turn, so a hub that is offline holds nobody up.

**Sharing where somebody is.** That it begins, for how long and who sees it are letters. The positions are not, because letters stay in the archive and nobody needs a record of where they have been. Each share has a key of its own, sealed for everybody who was in the chat. Positions are sealed with it, signed by the device that shares, and the hub keeps only the newest one, in memory.

- Whoever comes into the chat later sees nothing until the person who shares lets them. When somebody leaves, there is a new key before the next position.
- Only the device that began a share says where it is. Any device of the same person can stop it.
- The app asks the system where it is only while something is shared from there (`say_where`). `HUB_POSITION=59.9139,10.7522` or `HUB_POSITION="walk 59.9139,10.7522"` makes a position up.
- The hub sees that somebody shares something in a chat, until when and how often a position comes, but not where it is, unless the AI may know.

**What the AI knows about it.** With each position goes a second one, sealed for the AI of the home, unless the person has switched that off. Everybody in the chat sees whether it is on. The AI keeps the newest in memory (`hub-agent/src/whereabouts.rs`), and its tool `whereabouts` only answers about shares that everybody it is working for can see themselves. The tool says places and distances instead of coordinates, and makes the conversation private. A schedule can wait for somebody to come near a place or leave it, and ends with the share.

**The map** is OpenStreetMap, as Protomaps publishes it. `hub-atlas` reads only the parts that are needed from one large file on the internet, and in pieces so large (a whole town) that they do not tell where in it somebody is. All apps get them from the hub. The app draws them itself, in its own colours (`hub-map`). House numbers and businesses that OpenStreetMap lacks come from Overture Maps, the same way: `hub-atlas` keeps an index of the large files and reads only the rows of the square, about 20 km wide. Searching the map is answered from what the hub has, so nobody outside learns what somebody looks for. The hub finds no routes: without traffic and public transport they would always be worse than those of Google Maps. "Directions" opens the place in the map app that somebody chose (`directions.rs` in `hub-atlas-ui`), which gets the coordinates and nothing else. Places that somebody saves are rows of `places`, in the family's database or in a private one, where the AI finds and adds them too.

**A group without an admin** goes to whoever has been in it for the longest time. Every device works that out by itself and refuses any other choice.

**Chats across homes.** An `Address` names a home and an account, everywhere: in the group, in the certificates of devices, in signals. One hub keeps each chat (the keeper) and gives its letters their order. A group is kept where it was started, a chat of two where the hub key is smaller, so both ends come to the same answer without asking. The id of a chat is a hash of its keeper and a seed, so no other hub can claim it.

- Apps only talk to their own hub. The hub of a guest has a mirror of the chat, passes on what its people write, and fetches what is new (`between.rs`). A visit says what a hub has already and gets the rest, so it can be repeated at any time, and nobody has to remember what got lost.
- The keeper cannot read or forge anything, like every hub. It could hold letters back, but not change them.
- What only matters now (somebody writes, positions, signals) goes past the database (`now.rs`) and is dropped after five seconds.
- A file is stored by the hub of whoever sent it. The others fetch it in the background, and pass it through if somebody wants it sooner. So every home has its own copy, still sealed.
- Another home can only bring somebody into a chat if that person can be found by it, is in the chat already, or was brought by somebody of their own home.
- While the keeper is away, nothing can be sent in its chats. It waits on the device and goes out by itself. While a guest is away, everything goes on without it, and it catches up.
- When a connection ends, the people of that home stop getting anything, and lose their mirror of the chats that were kept elsewhere. What their devices have already stays with them, as with every messenger.
- The AI of a home runs on a computer that is not that of the others. So it only reads along once every home has agreed, see *Whose AI*.

What the AI says in a chat grows in front of everybody. Until it is finished it travels as signals: each one has all of it so far, replaces the one before on the hub, and is only believed from the member who is the AI. The finished letter has the same id and takes its place, so nothing moves. The answer has its words, the names of its steps, what it shows and which model it was. What went into a step and came out stays on the hub of the AI, and only those members of that home get it who were in the chat from the start. One view (`Transcript` in `hub-chat-ui`) draws answers in both kinds of chats.

## Calls

Two people talk directly from device to device, so what they say never makes a detour and the hub has nothing to do. `hub-sound` makes sound clean, `hub-call` carries it. Neither opens a socket or looks at a clock, so a minute of a call over a bad network is tried in a second, the same way every time: `cargo run -p hub-call --example call_score` prints how late voice and pictures are, what is missing and how much fits.

**Sound** passes through three things before anybody hears it: echo of what the device itself plays (AEC3 from WebRTC), everything that is not a voice (DeepFilterNet3, the version with 10 ms of delay), and one loudness for quiet and loud people. The network was chosen by measuring four on real speech with vacuum cleaners, keyboards, babies and dogs. DPDFNet cleans a little better but adds 50 ms, and that is felt in every answer. There are two outputs: one for people, and one with only the echo removed, for the assistant.

**Speakers and microphones have clocks of their own**, and the system hands their sound over a few milliseconds early or late. The echo filter needs both side by side, always equally far apart. `hub-sound/src/timeline.rs` goes by when something was recorded and not by when it arrived, finds out how much faster one clock is than the other, and stretches what was played by these few millionths. Before that, each hiccup moved the two 10 ms apart, and the filter had to learn the room again.

`cargo run -p hub-audio --example clocks` says how good the clock of the speakers is and how late their sound comes. `cargo run -p hub-sound --example clean_score` cleans recordings and can pretend all of that. The settings of the filter come from 54 recordings of real rooms and devices (the AEC Challenge of 2023), scored with AECMOS from 1 to 5:

| | Echo, only they talk | Echo, both talk | The voice here, both talk | The voice here alone |
| --- | --- | --- | --- | --- |
| The filters of WebRTC, as in Chrome | 4.2 | 4.2 | 2.7 | 3.6 |
| Ours | 4.1 | 4.2 | 3.5 | 4.0 |

With 28 recordings of voices next to vacuum cleaners, keyboards, babies and dogs, those of WebRTC get 2.3 of 5 (DNSMOS) and 1.5 of 4.6 (PESQ), and ours 3.0 and 2.4. Without the timeline, a computer that is up to 3 ms late lets ten times as much echo through (10 dB).

**The voice** is Opus with up to 96 kbit/s, in packets of 10 or 20 ms. NetEQ from WebRTC holds back as little as the network allows. When packets get lost, the ones after them bring the last second again in very few bits (DRED), so at 20 % loss only 2 % has to be made up instead of 17 %.

**Music.** Somebody who turns noise cancellation off wants everything to be heard, such as an instrument. Then the voice uses the encoder of Opus for music, because the one for voices cuts deep notes.

**Sharing** always begins with a choice between small pictures of all screens and open windows (`hub-calls-ui/src/share.rs`, `hub-video/src/windows/offers.rs`), also on a computer with one screen, and nothing is shared before that. The list goes by what is on the taskbar. It leaves out the window of the call, which would only show itself over and over. The pictures are taken again every two seconds and stay on this computer. A window that is minimized is in the list too, and opens again once somebody chooses it. When the shared window is closed, sharing ends. While somebody changes the size of it, others see it as it was, because each size takes a new compressor.

**The sound of a shared screen** goes along with its pictures, in stereo and with up to 160 kbit/s (`hub-audio/src/playback.rs`). Windows records what all programs play except this app, so nobody hears their own voice again. With a window it only records that program and whatever it started. For folders, for this app and for whatever started it, that would be too much, so their windows are shared without sound. It has a lane of its own and comes after the voices: the hub only passes it on to devices that have room for it, and silence is not sent. The pictures of the screen wait for their sound, so that lips fit.

**Devices.** People choose them in Settings, under *Calls*, or in the menu of a call. Whoever chose none gets what Windows uses, and a call moves along when a headset is connected or removed: `hub-calls` looks every three seconds, on a thread of its own. The settings page records a few seconds and plays them back through the same echo and noise filters as in a call (`hub-calls/src/testing.rs`), so people hear what others would hear. Nothing opens a microphone or a camera before somebody selects *Test*.

**The way** is WebRTC without a browser and without SDP (`str0m`): it tries all addresses, resends what got lost, and measures how much fits through. `budget` splits that. The voice comes first and always gets what it needs.

**The size of pictures** (`hub-calls/src/sizing.rs`) follows the room for them, and changes rarely, because each change is seen. In the beginning it may grow every quarter of a second. After it once had to shrink, it waits three seconds before it grows again. Size and pace are chosen together, so that more room never gives a smaller picture: 60 pictures a second only come once there is room for them at the same size. Another size takes a new compressor, which begins with a whole picture that is a little less sharp, but another pace does not (`hub-video/src/pacing.rs`). A new line, such as after the hub was started again, is a new beginning.

**Pictures** say how many pictures back the one is that they build on. Nothing builds on every second one, so when one of those is lost, nobody notices, and nobody has to ask for a new beginning. When there is little room, there are fewer pictures instead of blurred ones.

**When a picture is shown** is decided by `hub-call/src/moment.rs`. Shown as they arrive, pictures would jerk, and stand still after each lost piece. So each is shown as long after it was recorded as nearly all of the last ones needed, but at most 40 ms after the sound that belongs to it. When that changes, things move a tenth faster or slower for a moment, which nobody notices. That is also enough time to ask for a lost piece, so between two devices that lose up to 4 %, pictures need no spare packets and all the room is for what is new.

**Keys.** DTLS around a call is not safe from quantum computers yet. That does not matter, because sound and pictures are sealed before they get there, with AES-256 and a key from the group of the chat (the MLS exporter, label and id of the call as context). Every device has a key of its own for each stream, made from a random number for each time it joins, so counting is enough for unique nonces. When somebody comes or goes, everything is sealed with the next key at once, and the last one opens what was on the way for three more seconds. Every member of a chat knows the key of a call: one of them who also controls the network could speak in the name of another. SFrame and Signal accept the same.

**Groups** go through the hub. Each device has one line to it, and sends its camera twice: large, and small enough for a slow line or a small place in a window. The hub cannot open any of it, but it knows how much fits to each device and how large everybody is drawn there, so it chooses for each whether to pass on the large picture, every second one of them, the small one or nothing. Voices always come first. One person on a slow line gets small pictures, and nobody else notices. What nobody looks at is not sent at all: devices tell the hub what they draw, and it tells them how large anybody needs them. All of that is `hub-line::relay`, which does not know sockets, so a group of four on bad lines is tried in a second (`hub-call/tests/group.rs`).

**Ringing** is said again every three seconds for as long as somebody calls. So it also rings for whoever was away for a moment, and it stops after ten seconds of silence when the caller's computer is gone and cannot say so. A device that loses its hub stops ringing at once, because nobody could answer there. When the hub is back, it rings again within about two seconds: each start of a hub has a number, so another home that hears a new one knows that nobody is at the end of its older connections and lets go of them, and apps look for a hub that is gone in pauses of about a quarter of the time that it has been away.

Whoever begins a call goes to the hub first and then rings. The hub has one call for each chat, so people who begin at the same time meet. It knows devices only by a seat and a random number. Who that is, the devices tell each other in signed signals. Everybody in the chat hears that a call goes on and can come in later. The last one to leave writes into the chat that there was a call.

**What was wrong with the first plan**, and what became of it:

- *Compressing with the graphics card only.* Not everybody has one that can. The order is graphics card, then the processor with fewer pictures.
- *All calls through the hub.* Simpler, but a hub is a small computer, and it would add delay to every call. Only groups go through it, because a device cannot send its picture seven times. The hub passes on and never opens or compresses anything.
- *Asking for a whole new picture whenever something is lost.* Whole pictures are big, so this made bad lines worse: 15 pauses in half a minute on bad Wi-Fi. With pictures that nothing builds on there is one at most.
- *Leaving it to WebRTC to ask for lost pieces.* It remembers a hundred packets, which is a twentieth of a second of a good picture. `pieces` asks by itself now, over a lane of its own, and on bad Wi-Fi there are no pauses left.
- *Measuring what a camera needs, and only passing it on where that fits.* The first picture is many times as large as the others, and a busy computer sends in bursts. Both looked like a camera that needs too much, so people were soft for seconds after they turned it on. Now the hub goes by what it told the camera to send, and by whether pictures really wait.
- *Beginning with a lot, because homes have fast networks.* On a phone it filled the line, and the voice was late for half a minute. Now only devices in the same network begin fast.
- *Resending lost pieces of the voice.* Over a long way they arrive when it is too late and make NetEQ wait for the next ones too: 142 ms instead of 84. It now depends on how long the way is.
- *Resending with WebRTC's own lane (RTX).* As soon as a stream has one, `str0m` fills every quiet line with 50 kbit/s of packets that say nothing, to be able to measure. On a line with 60 kbit/s that left no room for a voice. So `again` and `pieces` do it by themselves.
- *Believing WebRTC whenever it says that less fits.* It says so whenever packets come a little later than before, also when only a voice was sent, and then there was no room for pictures for many seconds. Now the other end says every half second whether anything waits, and that counts.
- *Taking out the echo of whatever has just been played.* On a busy computer that is sometimes 10 ms of sound too few and then too many. See the clocks above.
- *Choosing the settings of the echo filter with recordings that were made up.* They have perfect speakers. With real ones, the settings that were best let too much echo through while both people talked.
- *Two noise filters in a row.* Windows and headsets have their own. Sound is asked for raw where the system allows it.

**Backgrounds and effects** (`hub-looks`) happen before a picture is compressed or shown, so the preview, the mirror and the others always see the same. Everything runs on the graphics card of the person whose camera it is, because nobody else could: the pictures are sealed when they leave.

- *Who is a person* comes from Longpipe, a small network that was made for this. `net` runs it as compute shaders, in 512 × 320 on a graphics card of its own and in 384 × 224 with a smaller network on one that is a part of the processor. `examples/prepare.rs` takes the weights from what the author publishes. The result is coarse, so `split` lines its edge up with the picture again, and works out what color hair and fingers have without the room behind them. `settle` keeps the edge still between two pictures.
- *The room is blurred* in linear light and with the person cut out first, or they would glow. Lamps become discs, as in a lens.
- *Painted backgrounds* are shaders, painted once. The light on a person leans a little towards the color of the light behind them.
- *Low light* needs to know where faces are. That comes from the same silhouette, read back as 96 × 56 cells (`glance`) a picture or two later, without waiting for it. `seen` decides from it, and is plain arithmetic with tests.
- The pictures of a camera belong to Direct3D 11 and the network to Direct3D 12. Two textures and a fence exist on both sides (`hub_video::Lent`, `hub_looks::Borrowed`), so nothing is copied to the processor and back.
- If it fails, it starts again. If that does not help, the camera goes off, and people read why. A room that somebody has hidden is never sent. That is also why nothing is sent in the second it takes to get ready.
- What somebody chose, and their own pictures, are kept with their account on this computer. The camera, the microphone and the speakers are the same for everybody who uses it.

`cargo run --release -p hub-looks --example look -- photo.jpg result.png blurred light` tries it on a photo and says how long it takes.

**Ringing** goes through the chat. A signal is something that only matters for this moment: sealed with a key from the group, signed by the device, always equally large, and forgotten by the hub after a minute. Whoever calls while the other one does the same gets connected without either having to answer.

**The windows** (`hub-calls-ui`) only draw what `hub-calls` says. A picture stays on the graphics card's own path: opened there, made as large as it is drawn, and shown as a texture, so a call costs the rest of the app nothing. A call that comes in while a game, a film or a presentation fills the screen does not ring. The chat says afterwards that somebody called.

`HOMEHUB_PRETEND_CALLS=1` makes calls with made-up sound and pictures. No microphone and no camera is opened then. With the path of a photo instead of `1`, the made-up camera sees that photo, so effects can be tried on a computer without a camera. It also works on Linux without a screen: the app runs under `Xvfb` with `mesa-vulkan-drivers`. `cargo run --release -p hub-calls --example call_check` does the same without the app, in numbers, and `--example look_check` shows what others see of a photo with each effect.

**Other homes.** The call of a chat is always on the hub that keeps the chat. A device of another home cannot reach that hub and does not try: its own hub opens a port for it and passes the packets on, as they are, over the connection that the two homes have anyway (`hub_relay::Passing`, `Homes::flow`). Both ends of the line are the device and the keeper, so what the device measures is the whole way, and the hub in the middle learns nothing. The addresses inside a home never leave it. Two people of different homes also talk like this, although it looks like any call between two to them: it is over when one of them says no or hangs up. A hub only speaks for its own people, devices are told apart together with their home, and the keeper tells the hubs of the members when somebody comes or goes, so *Join* appears in every home. `hub-server/tests/far_calls.rs` tries all of it with two complete hubs.

**Guests** are people without an account who join with a meeting link, from a browser. They get into one call and nothing else: no chat, no names of others until they are in, no account that stays.

- *The link* is one secret, behind the `#`, which browsers never send. Two keys come from it (`hub-meet`). The hub gets one, to talk to guests. The other stays with the guest and the devices in the chat, and hides the name of the guest and the title of the meeting. The link itself is a part of the chat (`ChatState::link`), so every device in it can copy it or turn it off, and the hub never has it.
- *The way.* A browser cannot call a hub at home, because the hub has no name on the internet. So both go to a relay, the same ones that homes use to find each other, and find each other there. Over it they only agree on a line. Sound and pictures then go directly over WebRTC (`hub-line/src/browser.rs`), or not at all if the routers on both sides refuse.
- *Who gets in* is decided by the devices in the call and not by the hub. Somebody selects *Admit*, their device signs that, and all others take over what it says. One of the devices, always the same one, seals the key of the call for each guest who was admitted, with a key that the browser made up for this meeting (X-Wing, so ML-KEM-768 and X25519 together). When a guest leaves or is removed, the chat gets a new key before anybody goes on.
- *When a link works.* One that was copied in a call or a chat works for a day, and for another one if somebody copies it when half of that is over. One that belongs to an event works from 15 minutes before to two hours after each occurrence. While somebody of the chat is in the call, it always works. `hub-server/src/meetings.rs` tells the chats when their meetings are. It compares, so it also notices what the AI, an import or an undo has changed.
- *Meetings do not ring.* Whoever starts or joins one waits up to half an hour for the others.
- *The page* (`hub-guests/page`) is plain files without a build. It opens and seals what is said in a worker of its own, with the same formats as the apps, and `hub-guests/tests/page.rs` compares them (it needs Node.js). A browser that cannot do that is told so and gets no further. `.github/workflows/pages.yml` publishes the page from `main`, so newer pages have to understand older hubs. `--guest-page` leads links somewhere else.
- *The mini window* (`mini.js`) is the whole call, moved into a picture-in-picture window that stays in front, so that somebody who shares another tab still sees the others. Chrome and Edge can open it by themselves when the tab is left, Firefox opens it with the button, and Safari has none. The hub only sends the pictures that the window with the call shows.
- *Whoever closes the page* is gone at once, from the list of those who wait and from the call. The page has no time to seal anything then, so it always has a goodbye ready. What was decided about them holds for another half a minute, because they may only load the page again.

`cargo run -p hub-guests --example pretend` is a family to try the page with, and with a folder behind it, it keeps the pictures of guests there as the app gets them. The test home with `--relay` and `--guest-page` does the whole way.

**Not at home.** A device that is somewhere else only reaches its hub, over the way of `hub-away`. So all its calls go through the hub, also those between two people. `hub-call-in` does on the device what a hub does for a call in another home: it stands in for the hub, hides the addresses of the device, and passes packets on as they are. The hub gives them to its own `hub-relay`, or on to the hub that keeps the chat.

A connection carries files and calls, and they need opposite things. QUIC holds everything back when something gets lost, which is right for a photo. A call measures the whole way by itself, so being held back a second time only made the voice wait where the call could not see it. So what calls send does not count there (`hub-reach/src/room.rs`), and files share the rest. Through two routers and an internet with 40 ms, 10 Mbit/s and 5 % lost, the voice waits 0.06 s now instead of 1.5 s, and pictures get 5.9 Mbit/s instead of 0.2. A file of 8 MB in both directions at the same time costs the voice about 0.1 s of delay and nothing that people hear. When neither router lets the devices through, everything takes the way over a relay, which is TCP: the voice waits up to 0.3 s there when packets get lost. `hub-call-in/examples/calls_elsewhere.rs` measures it, with `elsewhere.sh`.

**Leaving the house in the middle of a call.** Two devices begin directly, and either of them can say at any time that both should go on through the hub (`Says::AtHub`): when it knows that it is not at home, when they did not find each other within 3 s, such as in a Wi-Fi that keeps its devices apart, or when the line broke. A device that is in a call through the hub already just comes in again. It is the same call on both sides, the camera and the microphone stay on and keep their clock, and only the line, the part and the keys that follow from it are new. When the device notices that it is in another network, the others hear it again after 0.14 s. When only the silence tells, after 3.6 s.

**Connecting** takes one and a half round trips and a little arithmetic. Two things make sure of it: a first packet of the encryption that comes before this end is sure of the way is kept instead of dropped, because it would only come again a second later, and the way through another hub is known before the device hears of it.

**How much fits through** decides how good a picture is, and WebRTC finds that out slowly: it looks once when a line is new, for as much as is sent at that moment, which is nothing, because the camera is not on yet. So a line looks for a very good picture right away, and looks again every 0.6 s, later every 4 s, as long as less fits than is wanted (`hub_line::line`). At home a camera gets its 10 Mbit/s from the first moment instead of 1 to 4, and far away about twice as much as before in the first seconds. The voice stays the same. `hub-call/tests` measures it for lines from 0.5 to 50 Mbit/s.

**When a line is bad**, pictures give way first and the voice last. Four things in `hub-line` do that, on every line by itself, so also separately for each person in a group:

- *Too narrow* (`jam`). When a line suddenly gets slow, everything that was sent piles up in front of the narrow place. The end where things arrive sees within a tenth of a second that all of it is late together, and what still arrives is exactly what fits. It tells the other end, which sends nearly nothing until the pile is gone and then a little less than fits. WebRTC alone took six seconds for that. Afterwards a line only peeks whether there is more room: three small packets at once, once a second, which arrive further apart the slower the line is. So a line that is good again carries full quality after one to three seconds, and one that stays slow is not filled again and again by looking.
- *Losing things* (`spare`, `again`). Pictures get spare packets (Reed-Solomon), as many as it takes for most pictures to be whole at once. On a short way a lost piece of the voice is asked for, on a long one all of it is sent twice if it is only a small part of what fits, and each packet of Opus also tells what was in the ones before (DRED). If more gets lost than usual, the line only sends a voice for a bit more than a second, to find out whether it was sending too much. It keeps to less only if that helped twice, because losses also come and go by chance, and then takes more again step by step until something gets lost. If it did not help, the network just loses things, and sending less would only make the picture worse. The next try is then after 4 s, later after up to 30.
- *What a voice gets* (`budget`): 96 kbit/s in packets of 10 ms where there is room, down to 12 kbit/s in packets of 60 ms at 60 kbit/s, where the addresses around packets would otherwise need more than the voice. All packets of a voice are equally large, so nobody can guess from their sizes what is said.
- *How long sound is held back* (`voice`). NetEQ remembers for half a minute how late things were. After a jam that would keep everybody half a second behind, so what a jam did is forgotten as soon as it is over.

`cargo test -p hub-call --test group a_bad_line -- --nocapture` measures ten kinds of bad lines and shows the numbers. With 250 kbit/s the voice is 0.2 seconds late, with 120 kbit/s as well, and with 60 kbit/s 0.4. A line that loses every fifth packet still shows 40 to 55 pictures a second.

**Compared with Chrome.** `tools/versus-chrome` sends the same speech and the same film through the same pretended networks, once with a call of ours and once with one of Chrome, both with AV1 on the processor. Ours comes first, then what every page gets from Chrome, then the most that a page can ask Chrome for. The voice has a score up to 4.6 (PESQ), pictures up to 100 (VMAF, and for each moment what was filmed then).

| | Voice late, ms | Voice | Picture late, ms | Pictures |
| --- | --- | --- | --- | --- |
| At home | **36**, 70, 85 | **4.5**, 4.3, 4.2 | **33**, 54, 49 | **95**, 80, 97 |
| Bad Wi-Fi | **70**, 86, 88 | **4.3**, 3.5, 4.0 | **42**, 68, 57 | **95**, 79, 97 |
| Far away | **87**, 99, 117 | **4.5**, 4.3, 4.3 | **107**, 73, 122 | **95**, 80, 97 |
| Mobile network, 2 Mbit/s and 3 % lost | **161**, 174, 223 | **3.6**, 3.7, 3.7 | **211**, 179, 210 | **88**, 72, 93 |
| 400 kbit/s and 15 % lost | **243**, 331, 223 | **2.9**, 1.6, 2.1 | **283**, 367, 352 | **32**, 14, 23 |
| Suddenly slow for 10 s | **256**, 521, 525 | **2.6**, 2.9, 2.7 | **118**, 297, 108 | **84**, 51, 64 |

Each number is from one call of 40 seconds, and another one is a few points better or worse. Chrome uses more bits for pictures where there is room. We stay at what still makes a difference that people see.

**Not built yet**: several people of one home in a call that another home keeps get everything several times through the line between the homes. Their hub could get it once and share it out. Two devices of different homes could also look for a direct way.

## Remote access

An app looks for its hub in three ways, and takes the first where it answers: at the addresses it knows, around it on the network a moment later, and after 400 ms through the internet (`hub-client/src/road.rs`). When it went the long way it keeps looking for the short one, and it looks at once whenever the device comes to another network or wakes up. Everything else in the app does not notice.

**The way** is that of other homes: both ends go out, meet at a relay, and look for a direct way through their routers. `hub-away` turns it into an address on the device itself, `127.0.0.1` with some port. What the app sends there is exactly what it sends at home, with the same TLS, the same proof of who the hub is and the same signed requests inside. So nothing about security depends on this part, and a relay sees which addresses talk to each other, when, and how much.

**The door** is only there while the owner wants it (**Remote access** under **Your home**, off until then), and few get to it:

- Devices that somebody signed in on. The network layer knows a device by an Ed25519 key, which follows from the key it signs requests with, so the device has nothing more to keep. The hub learns the public half when somebody signs in. A device that is signed out from another one is turned away, and so are all devices of somebody who chose a new password with a link. Whoever signed out on the device itself can sign in there again from anywhere.
- People with an invitation, for as long as that is good. Their key follows from the secret in the link.

Everybody else is sent away before they can say a word (except [browsers](#in-a-browser), if the owner wants them), so a stranger on the internet does not even see a sign-in. How a hub is found is in no directory: devices hear it from the hub and keep it with their session, and invitations contain it.

Photos and other large things have a connection of their own while the device is away. Over a bad line, asking something took 14 s while a photo was on its way before that, and 0.2 s since.

`crates/hub-client/examples/elsewhere.sh` tries all of this on one computer: two routers that let nobody in, a relay, and an internet that is as slow and bad as wanted. With `moving`, the device leaves home and comes back: the app needs about 2 s to get to the hub from its new place, and nothing at all when it returns.

### In a browser

`hub-in-browser` is the app as a page, for a computer without the app. It is the same code: GPUI draws on a canvas, and `hub-client` does what it does everywhere. A page can only talk to servers, so its way to the hub always goes through a relay (iroh over a WebSocket). `hub-away` gives it a stream there instead of an address, and `hub-http` makes the requests, inside the same TLS as at home.

Home fills the page, and everything else opens in a window above it. These are windows of GPUI as everywhere else, each with a canvas of its own. `vendor/gpui-fast-web` stacks them and gives them a frame, and on a phone each fills the screen. The Back button of the browser closes the one in front.

The computer may be somebody else's, so three things are different:

- **The page knows nothing.** It is the same for all homes, names none, and has no field for a username. An owner who wants this turns on **Browser access** under **Your home**.
- **The hub says nothing.** Nobody knows a new browser, so it comes in at a door of its own (`Way::to_sign_in`). There is one thing to ask for behind it, the sign-in with a passkey. Everything else is "not found", and whatever is wrong with a passkey, the answer is the same.
- **Nothing stays.** Keys and token are in the memory of the page and nowhere else. The hub signs a browser out ten minutes after it last heard of it, and twelve hours after the sign-in in any case. The page signs out after 15 minutes without a touch or a key. Such a session also cannot give anybody lasting access: no new passkeys, PINs, invitations, connected apps, connectors, plugins or connections to other homes (`is_lasting` in `hub-web/src/gate.rs`).

There are two ways to sign in, and neither needs an address or a name:

- *With a passkey.* Its user handle says who it belongs to and which hub it is for. No hub could be asked for a challenge before that, so the page makes it itself, from the key that it will sign requests with and the time. The hub accepts it for ten minutes and once (`browser_login` in `hub-server/src/passkeys.rs`). The page takes the time from the server it came from, because the clocks of computers are often wrong. Then the secret of the passkey opens the account key, which only works with what the right hub sent.
- *With approval on another device.* The page shows a code, and somebody types it into the app under **Sign-in and security**. The two find each other through a relay and talk to each other directly, and the account key goes from one to the other without the hub. `hub-approval` says how, and why seeing the code over a shoulder is not enough.

To try it without the internet, `hub-in-browser/try` starts a relay, a test home and the page.

**Calls** need packets that may get lost, and those go over the same connection next to everything else (`Way::flow` on the device, `Visit::flows` on the hub). See *Not at home* under Calls.

## Other homes

People connect their home with those of friends. Everything between homes builds on this: messages, calls, shared albums and calendars, and questions from one AI to another. `hub-bridge` moves bytes between two hubs and knows nothing about people. `hub-homes` knows which homes belong together and what each may see.

**Homes have different versions**, and some run a fork. What they say to each other is written down in [between-homes.md](between-homes.md), with the rules for adding something. Read it before you change anything that leaves the home. In the code:

- `Told` reads what another home says about something and leaves out what this version doesn't know. `Body` reads what it wants done, exactly or not at all. `Homes::get`, `post` and `list` read answers like `Told`. All three are built on `known.rs` in `hub-protocol`.
- `between_homes` in `hub-server` lists every feature next to its routes. `Homes::knows(home, feature)` says whether the other home has one, and `OtherHome::only` what only one of the two has.
- Copies of things from another home are compared with `Homes::as_read_here`. After an update of this hub, everything is asked for once more, because the new version may understand more of it.
- `hub-conformance` checks any running hub, and every test with two homes makes both of them sound like newer versions (`hub_conformance::newer`). With `HOMEHUB_OTHER_VERSION`, the second home in these tests is another program.

**The way.** Most homes cannot be called from the internet, because their router lets nobody in. So both hubs go out and meet at a relay, and from there look for a direct way through their routers. [iroh](https://github.com/n0-computer/iroh) does that, over QUIC. If there is no direct way, the relay goes on passing packets on. It cannot open them, but it sees which addresses talk to each other, when, and how much. The page of each home says which way it is right now, and names the relay (`Bridge::way`).

- Tailscale would need an account and an app in every home, and both families in one network. A Cloudflare tunnel needs a domain and an account, opens the encryption at Cloudflare, and carries no UDP for calls. Both stay possible for whoever likes them.
- Nobody publishes where a home is. An invitation contains it, and connected homes tell each other when it changes. A relay that both know is the place to meet again after both have moved.
- The bridge is only open while there is a connected home or an open invitation. So a hub begins to be reachable when a person decides that, and stops when the last connection ends.
- At first, a hub uses the public relays of iroh. They are free, limited in speed and without a promise. A family that depends on its hub can have a relay of its own instead (`hub-own-relay`, the program `homehub-relay`), on the smallest server that anybody rents out. An administrator chooses it in **Settings > Your home** (`relay.rs` in `hub-server`). `--relay` does the same for whoever starts the hub by hand, and then nobody can change it in the app.

**A relay of one's own.** `homehub-relay` is `iroh-relay` with what a home needs around it:

- *No domain name.* Hubs, devices and browsers only talk to a relay with a certificate that everybody trusts. Let's Encrypt makes those for an IP address as well. They are good for six days, so the relay gets a new one every three, without interrupting anybody.
- *Only for this home, and whoever it is connected to.* The address of the relay ends in a secret, `https://203.0.113.5/x7Qw…/`, and without it, the server answers that nothing is there. That is all of the access control, because an address is what everybody already hands on: in invitations, in links to meetings, and from hub to hub. Older homes and the page for guests need nothing new.
- *Nobody has to copy that address.* The hub makes up the secret and puts it into the command that sets up the server, so people only type the IP address of the server. The hub tries that with its secret, and only takes a relay that responds.
- *Changing it interrupts nobody.* All endpoints of the hub share one choice (`hub_reach::Chosen`). They go to the new relay at once and stay at the old one for another minute, in which connected devices and homes hear where the hub is now. A device that is offline then has to come home once.
- *It says so when the relay is gone.* The hub looks every five minutes. If the relay has been silent for ten, administrators get a notification. The hub never goes back to the public relays by itself: its owner may not want them, and nobody would look for the hub there.
- *It can do nothing else on its server.* It talks to the whole internet, so systemd gives it a user that exists only while it runs, one folder, and the ports below 1024. It can't change its own program either: when there is a newer version, it ends, and systemd gets that as an administrator before it starts the relay again. The packages are signed like all others.

`cargo test -p hub-own-relay` lets two endpoints meet that have no other way. The workflow `relay.yml` installs it on a real server, with Pebble in the place of Let's Encrypt.

**Who is there.** iroh knows a hub by an Ed25519 key, which a quantum computer could forge one day. So right after the connection is made, both hubs sign with the ML-DSA key of their identity, over a secret that only the two ends of this connection have. The key exchange has to be X25519 with ML-KEM-768, or the hubs hang up. The key in the invitation is that of the hub, so nobody in between can take its place. People who want to be certain compare two numbers.

**Who may come in.** `Doorkeeper` answers for every connection: a connected home, a guest who may show an invitation while one is open, or nobody. A guest can call `/v1/meet` and nothing else, and has a minute for it. A home that is not connected cannot ring here, write here, or find out who lives here. An invitation works once, for a week, and the hub only keeps its fingerprint.

**What they may see.** Nothing, until there is a row in `shares`. It says which thing, who shared it and what the home may do with it (`Access`): see when something is on, see it, or change it. Every route for other homes takes `FromHome`, which proves the connection, and asks `Homes::given(home, area, item)`. That looks the thing up again each time, on behalf of the person who shared it. Once that person can no longer see it, or it is gone, the share ends.

**Sharing is the same for everything** (`hub-homes/src/sharing.rs`). A feature implements `Shareable`: its area, and what a thing is called right now, what can be allowed with it, and a `state` that changes when anything in it does. For that it gets:

- the dialog of the app, `hub_app::share`, and the words for who sees something (`OtherHomes::who_see`);
- a line on the page of the other home, under *Shared with them* here and under *Shared with you* there, with a notification when it is new;
- news for the homes that see it, as soon as `state` is another one;
- the assistant, which shares with the same request, `homes.share`, and always asks first.

What the thing looks like from the other side is up to the feature. It adds routes to `between_homes`. Everybody at the other home sees what was shared with it. Whoever does not want to see it there hides it for that home, and nothing changes at the home it is from.

**Ending it** deletes everything the home may see before anything else happens, then tells the other hub, then hangs up. A home that is away finds out when it calls and is turned away. The old link does not bring it back.

What a feature gets from `Homes`:

| | |
|---|---|
| `between_homes(app)` in `hub-server` | The routes of features for other homes, under `/v1`. They look like all others and take `FromHome`. |
| `ask`, `get`, `post` | A request to the hub of another home. Each has a stream of its own, so a large photo holds up nothing, and bodies are streamed in both directions, with `Range`. |
| `post_later` | The same for what must arrive: it waits on disk while the home is away, in order. It may arrive twice, so it carries an id. |
| `tell` | Says that something changed. Cheap, merged when it comes quickly, and said again until the home has heard it. Lost if the home is away: `HomeNews::Came` is the moment to ask for everything again. |
| `learn` | Asks how something is now after such news, to keep a copy of it. Never twice at the same time, so an old answer does not replace a newer one, once more if there was news meanwhile, and again if it fails while the home is there. |
| `flow` | Packets that may get lost, for calls. Both hubs open a flow with the same number. |
| `gave`, `sent`, `changed_theirs` | Lines on the page Activity about what left the home. Every route that hands something out calls the first one. |
| `offers`, `given`, `all_shared`, `got` | The things that can be shared, what a home may do with one of them, everything that homes see, and what other homes have shared with this one. |

People of another home have an id here that this hub gave them, so an id from elsewhere never collides with somebody's here, whatever the other hub says.

**What was wrong with the first plan:**

- It trusted iroh's own key. That is not safe from quantum computers, and everything else here is.
- The hub was reachable from the moment it was installed. Now it takes a person who invites or accepts.
- Two hubs that call each other at the same moment have two connections, and "keep the newest" made each hang up what the other had kept. Now both work, and only the hub with the smaller key hangs up the older one, after a few seconds.
- It published places in the DHT of BitTorrent. That tells everybody when a home is online.
- People were to compare emoji. A number of 80 bits is less cute, and nobody can find a second key for it.
- Each feature was to have its own list of what is shared. Then nobody can see in one place what another home may see, or end all of it at once.

**Things stay where they are.** The other home gets a list, keeps it, and asks again when it hears that something changed. Everything has an id of its own there, given by its own hub, and what somebody changes goes straight to the home that has it. If that home is away, people read so, and nothing is changed only on one side. Of photos, a home also keeps the previews that somebody there has looked at (`hub-files/src/kept.rs`), so they are quick and don't disappear when the other computer is turned off. Whether somebody may see one is still decided by the list alone. The previews are deleted when the photo is no longer shared, when the connection ends, or when the other home hasn't been reached for 30 days, because it might have stopped sharing. They are in no backup, and neither the search nor the assistant looks at them. The Share dialog says that they are kept.

- *Calendars* (`hub-calendar/src/homes.rs`) become calendars of the kind `shared`, with their events in the same tables. The two hubs talk CalDAV about them, like any other calendar program, only over the connection between the homes. A home that may only see when something is on gets no titles, places, notes or people.
- *Albums* and *folders* (`hub-files/src/lending.rs` gives, `elsewhere.rs` receives): `/files/{id}/content` and all the other routes for looking at files fetch them from the other home, also in parts, so apps hardly notice the difference. What is in a folder is asked for when somebody opens it. Whoever may change a folder can do everything in it, but the folder itself keeps its name and place. Photos that others add to an album are kept in a folder with the name of their home.
- *Pages* that the assistant builds (`hub-screens/src/homes.rs`) run in the home they belong to. The other hub passes on what somebody does there and gets what is to be seen, so a page can be shared whatever it is for. A copy that runs in the other home is an [add-on](#add-ons). Events, photos, files and devices on it have rules of their own and are left out, and so is everything that would speak to the assistant of the other home or open something there. Both hubs leave that out.
- Moving something between two homes would leave one of them without it. So dragging copies.
- The assistant may work with things of other homes, and with ours that others see. It asks before anything it writes reaches another home (`reaching_homes` in `hub-agent`). For changes to the data, the hub makes them once and takes them back, to see which rows they are and who sees those (`tools/elsewhere.rs`).

**A page can change after it was shared**, and its program can read everything in its database. So the share remembers which tables the page read when somebody agreed (`shares.shows`). When a new version reads another one, the other home waits until somebody selects *Share new version*, which is in the Share dialog and on Home. The names of tables in the program say that early (`shown_by`), but a program could hide them. So for another home PostgreSQL says after each run what was really read (`run_watched`), and if that is more, nothing of it leaves the hub.

Where somebody was is nobody's business:

- Phones write into every photo where it was taken, which is often where somebody lives. The list leaves that out, and `hub-media/src/unplaced.rs` overwrites it in the file while it is sent. Nothing moves, so any part of a video can still be sent on its own. In videos everything goes that is neither picture nor sound, because cameras have many ways to write down where they went.
- Formats in which nobody can tell are only shown small. So are PNG files that say where they are from, because their checksums would not be right any more.

`cargo test-home --friends` starts a second home on the same computer, connected with the first. Test homes only look for others on the same computer (`--homes-only-here`), unless they are started with `--online`. Meeting links from them work everywhere.

## Posts and comments

What somebody wants to tell everybody, or a group, is a post. What others say about it is a comment or a heart, and it is the same for photos and for whatever comes next.

**`hub-talk` knows how people talk about things, and nothing about the things.** A feature implements `Subject`: which things there are, who may see them, and which other homes see them too. It gets the routes for hearts and comments, the ones for other homes, and `talks`, which is what people said about several things at once. Two tables in its own database hold what is said, so a thing and what was said about it are deleted together. The app has the same division: `hub_talk_ui::Conversation` shows and takes what people say about one thing, under a post and beside a photo.

- What is said belongs to the home of the thing. Other homes send theirs there (`post_later`, so it also arrives when that home is away for a week) and keep a copy of all of it. Until it has arrived, a comment is only at home and says that it waits.
- Nobody hears what was said before they were there. Every heart and every comment remembers which homes saw the thing at that moment, and a home that is added later only gets what comes after. Whoever wrote something among family did not write it for friends.
- People are told apart by their home and their id there, because an id alone could be made up by another hub.
- Whoever shared a thing can remove what others say about it, and everybody can take back their own words.
- An app picks the id of a comment or a post. It shows it before the hub answers, and sending it twice changes nothing.

**`hub-posts`** keeps posts in a database that only the server uses, because the AI may change everything in `home`, and nobody should read words in the name of somebody who never wrote them. The AI can write a post for a person, but only with their yes to every single one.

- Everybody at home sees a post, unless its author picks a group in the same "Visible to" menu that everything else has. Then nobody else at home gets it, its photos or a word about it, and the assistant doesn't act on it. `posts!` in `lib.rs` is the only way to read posts for somebody and asks for their groups, and what can be found or linked is with the group: on its shelf of the index and in its database.
- The author also says for each post which other homes see it. That is a row in the shares of `hub-homes`, so it is listed on the Homes page and ends with the connection.
- The photos in a post are a *set* of `hub-files` with the same id as the post. They stay where they are among the photos. A photo that only its owner saw belongs to those who see the post from then on, which the app says before.
- All posts at home can be found, also by what people say about them and also those of other homes (`find.rs`). They stand on the shelf of the family or of the group that sees them. As soon as somebody from another home wrote a part of it, a post has the label `OUTSIDE`, so nobody takes it for something the family knows.
- Other homes keep the words and the list of photos, and compare them with ours when something changes. The photos themselves come from our hub when somebody looks at them, without the place where they were taken.
- In the app, photos from a computer are only uploaded once somebody presses *Post*. So nobody sees what somebody only tried.

**The wall** is for what is only of use at home and for everybody there, and often only for a while: "At the store, back soon", the Wi-Fi password, that the dishwasher is clean. What hangs there is called a *note*. It is a post for everybody at home with a `Note` in it (`Post::note`), so it has photos, hearts and comments like any other, and what is about posts works for it as well. What is different is in `wall.rs`:

- A note never leaves the home. It has no list of homes that could be set by mistake, `Subject` says for it that no other home sees it, and making a note of a post ends all shares of that post. `between.rs` never hands one out.
- Everybody at home can remove a note, as from a real wall, and only its author can edit it. What was removed is in the *Note history* for `DAYS_NOTES_ARE_KEPT` days, with who removed it, and can be restored from there.
- A note is removed automatically when it is of no use any more. The author chooses a time, or that it stays, or leaves that to the assistant. Then the small model reads the note and says until when it makes sense, and why, in a few words (`stays.rs`). Both are shown on the note, and the author can choose something else. What it cannot tell stays. Without an AI, or if “Shared” is set to “Only when asked” (`Agents::reads_along`), nothing reads a note, and it stays until somebody removes it.
- `GET /posts` has no notes in it, `GET /wall` has nothing else. In the app there is one `Notes` for the page, the widget and Home, and `note::paper` draws a note in whatever room it gets: the fewer words, the larger they are, so that a note can be read from a few steps away.
- The assistant can read, write, change, remove and restore notes (`wall.*` in `deeds.rs`).

**What follows from a post or a note**, the assistant finds out at once: when somebody writes that the oat milk is gone, "Add oat milk" is on the note a moment later. `hub-posts` tells of every post and note that somebody at home writes and of what is over (`News`), and `Agents::heard` does the rest, see "Acting at once". `hub-talk` passes on what people at home say about it (`Subject::hears`). What other homes write is not part of it, because nobody there decides what is done here. A suggestion or a report about a post is a `Notice` whose `about` is the post, so the app shows it on the post itself (`offered_about` in `hub-day-ui`). After a yes, it says there that the assistant is working on it, and then what came of it, with Undo (`came_of`). A suggestion that nobody has answered ends with the note. What people want done with posts in general, they write down as instructions for "Posts and notes" (`topics.rs`).

**Before a post goes to other homes**, the app asks the hub whether it is meant for them (`before_sharing` in `hub-app`), for a new post and for one that is edited. The outbox does that once the photos are on the hub and before anything is written. If it doesn't look right, somebody can share it only at home or make a note of it instead. If they go back, the words are in the field again.

## Backups

`hub-backup` copies everything to each place the owner adds. One place and the recovery key are enough to bring back the whole hub on a new computer (`homehub-server restore`), including accounts, permissions and private data. Apps stay signed in, because the hub keeps its identity.

- Places that are quick to read (a disk, S3, WebDAV) get whole files. Frozen ones (Amazon Deep Archive) get bundles, because every object and every early deletion costs money there.
- A snapshot holds all databases and `secrets/`, sealed with the recovery key. It is a PostgreSQL base backup, so it needs no knowledge of what the AI has built. It is made every six hours, within the hour when files were added or deleted, and whenever the owner asks for a backup. The app shows its time as the time of the last backup, because that is what a restore goes back to. Its name says when it was made and in which era of the hub, and the first thing in it says which version made it.
- A run stores the snapshot first and then the files, the newest first. Copying files for the first time can take days, and without the databases they are worth nothing. So a snapshot may mention files that are not there yet, and a hub that is restored from it says which ones are missing. After half an hour with the files of one place, the run ends and the next one begins at once, so neither the databases nor the other places wait for a long copy.
- On a disk, files leave room for the snapshots of a year. When it is full, chats, calendars and accounts are still backed up.
- Every part of the hub that keeps files has a `Ledger` (in `hub-blobs`), which says what is in use and what was deleted. All of them share one store, so photos, files and what people send in chats get the same backups.
- Where the files themselves are is decided here too (`main_place.rs`), because it needs the same places, prices and disks. The setting is in `secrets/files.json`, so it is part of the snapshots: a hub that is brought back finds files it kept with a service right where they were. On a disk that is not connected, the hub writes nothing and calls nothing lost.
- An address outside of the home has to start with `https://`. The files are sealed anyway, but the login is not.
- In a folder that is not empty, a backup makes a folder of its own.
- Every file is read once a month, unless it is with a service, which checks by itself and charges for reading. What is damaged or missing at home is repaired from any quick place, and the other way round. Bringing back a hub uses the same path: its files are simply missing. Taking files out of a frozen place costs money, so the owner has to ask for it.
- A file is only removed from a place if `files` says it was deleted on purpose. A folder without the mark of its backup counts as a disk that is not connected, not as an empty one. The next run begins a few seconds after it is connected.
- When a hub has no backup after three days, a backup hasn't worked for three days, or files are damaged and no backup has them, the owner sees a notice (`noticing.rs`).
- What is wrong with a place is a `Trouble` in `hub-blobs`, and `words.rs` says what to do about it. The technical error is in the log.
- With a PostgreSQL that is not the hub's own (`DATABASE_URL`), snapshots only hold the secrets. Its owner has to back it up.

**What a storage service sees.** Nothing leaves the hub for a service, a disk or a NAS that was not sealed here first, whether it is the main storage or a copy. The keys never go there. `hub-blobs` is the only part that writes to such a place, and everything it writes goes through `seal.rs`.

| What | How it gets there | What the service can still tell |
|---|---|---|
| Files, photos and previews | Each with a key of its own, named by the fingerprint of the sealed bytes | How many there are, when they came, about how large they are |
| Bundles for frozen storage | The same files one after another, with a sealed index | How many bundles there are and when they came |
| Databases and `secrets/` | One file, sealed with the recovery key and named by its time | When it was made and about how large it is |
| The hub's folder on a disk | A small file that says whose backup it is | That a hub keeps something there |

- An exact size is enough to recognize a film or a document that others have as well. So content is filled up with zeros to one of few sizes before it is sealed. This adds about 1% to a photo and less to a video. Files from before that are read as they are (`HHS1`).
- What a sealed file is for is part of its key. A service that hands out an old snapshot under a newer name only has something that does not open. It could still hide the newest one, which nobody can prevent.
- The tests in `hub-blobs/tests/storage.rs` and `hub-server/tests/services.rs` use `hub-pretend-storage`, look for names, texts, passwords and anything that is not noise in every byte it was sent, and bring a hub back from it. Whatever is new and goes to a storage service belongs in there.

### Restoring

A new hub that nobody has set up yet can become the one that was lost. In the app that is *Restore from backup* on the page where somebody sets up a home, and on the hub's own computer it is `homehub-server restore`. Both use `restore.rs` in `hub-backup`:

1. `prepare` unpacks the newest snapshot that is not damaged into `restoring/` in the data folder. A wrong recovery key, a damaged backup, a full disk and a snapshot of a newer version are different errors, because people do something different about each. If the newest snapshot is damaged, the one before it is used, and the app says so.
2. The hub stops and starts over in the same process. `finish` runs at every start and puts what is ready in place. It can be interrupted at any moment, such as by a power cut, and goes on with the next start.
3. The hub starts under its old identity, so the apps of the family find it and are still signed in. Files come back in the background, the newest first. What somebody looks at doesn't wait for that: previews are not in a backup, and are made when they are asked for.

The new computer may have another system or another processor. So nothing in a snapshot may depend on the old one: the databases sort text and compress long values with what is part of every PostgreSQL, the hub writes the whole `postgresql.conf` at every start, and the key of the safe is sealed with the recovery key.

Until the restored hub has started once, it can be replaced again. After that it belongs to its owner.

### After a restore

A restored hub is as it was when the backup was made. Everything that happened after that is gone on the hub, but apps, synced folders and other homes still know it. So the life of a hub is divided into eras (`Era` in `hub-protocol`, `era.json` in the data folder). Each restore begins a new one, and an era says when the backup for the next one was made. Whoever remembers something about a hub remembers the era with it, and when that is another one, they know since when things may be lost.

- **Chats.** Numbers of letters come from the clock, so none is given out twice, and each letter names the one before it. A device that knows a letter the hub has lost comes into the chat anew. It sends what its person said since the backup once more, and the message goes back to where it was in the chat. A chat that began after the backup is brought back by whoever is in it. Nobody is notified a second time, and the assistant doesn't answer a second time.
- **Other homes** do the same for chats, and ask for everything they show from this home again.
- **Files.** The cursor of a synced folder or of the photo wall says from which era it is. From an older one, the app gets everything again. A file that a folder has and the hub has lost is uploaded once more, and is not taken for one that somebody deleted.
- **Things that must not happen twice.** A mail that waited to be sent in the backup is not sent, because the old hub probably did that. It stays among the drafts with an explanation. The assistant is told that a planned task, or what it was working on, may have been done already.
- **One hub per place.** The old hub may still be there, on a computer that was only broken for a while. If it finds snapshots of a later era in its backup, it stops writing there and says why. The restored hub reads from the place at once, but only writes to it after seven hours without a new snapshot from the old one. *Back up now* skips that.
- **Not solved.** A photo that was sent in a chat after the backup is lost even though the message comes back. When the files themselves are with a service, the old hub and the new one use the same ones. Passwords and devices are as they were in the backup, so somebody who was signed out since then has to be signed out again.

`cargo test -p hub-server --test restoring --test going_back` tries all of this.

### Practicing it

`cargo test-home --practice-restore` fills a home with a made-up family and friends next door, backs it up, restores it as a new hub, and compares everything that every person can see and open, before and after. It takes about five minutes, prints what is different, and fails if anything is. A new feature is part of this as soon as `hub-test-home` has sample data for it and `look.rs` knows its lists.

The workflow *Practice restore* on GitHub does the same from one system to another, such as from Windows to a small computer with Linux and an ARM processor. Run it before a release and after changes to `hub-postgres` or `hub-backup`.

## Other apps

Apps that somebody else made come in through a door of their own: a second address of the hub, port 7480. They cannot check the hub's identity as our own apps do, and most do not know post-quantum encryption either. So the door is separate, and none of the routes of our own apps are behind it.

**The door** (`hub_apps::Door`) speaks plain HTTP and is only open on the hub's own computer. For other devices, something with a certificate that every app trusts stands in front of it, such as `tailscale serve 7480`, and `--apps-address https://...` tells the hub about it. The door only answers to the addresses it knows and turns away web pages of others, so no website can talk to it through somebody's browser.

**An app** is a row in the vault next to devices. It works for one person, has a list of areas it may read or write, and says whether it also sees what only this person can see. A change works at once. Choosing a new password after forgetting the old one disconnects all of them.

**Two ways in.** Programs that ask for a username and a password get a password made for them, with 100 bits of randomness, which also works as a bearer token. Others use OAuth 2.1 as MCP 2026-07-28 describes it: they are known by the address of their description (Client ID Metadata Document), prove with PKCE that they are the one who asked, and get tokens for an hour with refresh tokens that work once. If an old refresh token turns up again after more than a minute, it was copied, and the app is disconnected. There is no dynamic registration, because MCP has deprecated it and it lets anybody fill our database.

**Letting an app in** happens in our own app. The page that opens in the browser only shows a code. Whoever types it into Private Home Hub sees which website vouches for the app and chooses what it may do. Nobody ever types the password of the hub into a web page. Somebody could still talk a person into typing a stranger's code, so the screen names the website and says so.

## Security

**The hub's identity** is an ML-DSA-65 key made at the first start. Apps remember its fingerprint (SHA-256). They do not trust certificate authorities, because a computer at home has no domain name to get a certificate for. Connections use TLS 1.3 and only the post-quantum key exchange X25519MLKEM768.

**Quantum computers.** What matters most is what could be recorded today and opened later:

| Part | Method | Safe from a quantum computer |
|---|---|---|
| Everything between apps and hub | X25519 and ML-KEM-768 together, AES-256 | Yes, both would have to be broken |
| Proof that the hub is the real one | ML-DSA-65 | Yes |
| Stored data, account key, backups | AES-256 and other symmetric ciphers | Yes |
| Other apps, on the hub's computer | They never leave it | Yes |
| Other apps, elsewhere | Whatever stands in front of the door, such as Tailscale | Depends on it and on the app. Most cannot yet |
| Password sign-in | OPAQUE on Ristretto255 | Not by itself. It only travels inside the connection above. `opaque-ke` 5 adds ML-KEM; switch when it is released |
| Proof that a request comes from the device | ECDSA P-256 | Not by itself. It proves something at one moment, so a recording is worthless. Switch when the secure hardware of all platforms can hold ML-DSA keys |

New encryption has to follow the same rule: ML-KEM next to a classic method for exchanging keys, 256 bits for symmetric keys, and a version in the format so that the method can be replaced.

**Signing in** uses OPAQUE (RFC 9807) with Ristretto255, SHA-512 and Argon2id (64 MiB, 3 passes). The hub never sees the password, not even while signing in. Both sides mix the hub's identity and the device's key into the exchange. If somebody sits in between, the identities differ and sign-in fails. That is why an app may connect to an address it has never seen before.

**Links** to set up, join or recover contain the hub's identity and a random secret. They work once.

**Devices** have a P-256 key each and sign every request (DPoP, RFC 9449) over the method, the address, the session token and a nonce from the hub. The body is not covered: TLS protects it, and large uploads could not be streamed otherwise. Signing out deletes the device on the hub.

**The safe** (`hub-safe`, in `secrets/safe`) holds what people entered for other services, such as the key of an AI. New features that need a login somewhere get it as `Safe` in their setup and pick a beginning for their names, such as `ai/`.

- Each secret is sealed with the key of the safe and bound to its name. On Windows, that key is protected with the Data Protection API for the user that the hub runs as. On other systems it is still a file that only this user can read, and the hub says so in its log.
- On Windows, this protects against a copied disk or folder and against other users of the computer. It does not protect against a program that runs as the same user as the hub.
- The AI has no tool that reads the safe. Its work with files on a computer (`hub-local`) never enters the data folder of a hub, and neither does a command in the sandbox. One that a person allows to run without it is a program like any other and could.
- Snapshots contain the key of the safe sealed with the recovery key, so a hub that is brought back on another computer has everything.
- A safe that does not open is reported and never thrown away. Entering a key again begins a new one and sets the old one aside.
- The hub's own keys, such as `files` and `backup`, are not in the safe yet. Backups made before there was a safe can contain an `ai.json` with an AI key as text, sealed like the rest of the snapshot.

**The account key** is random, made on the first device, and stored on the hub encrypted with a key that follows from the password. End-to-end encrypted messages and private data will build on it. Recovering an account creates a new one, because nobody else could decrypt the old one.

**Guessing** passwords is slowed down per account and place, and more gently per account. Attempts count when they start, because with OPAQUE an attacker learns the result without telling the hub. Unknown usernames get an answer that looks real.

**Other homes** are strangers with a key: see [Other homes](#other-homes).

**Guests of meetings** have the same encryption as everybody in the call, and neither the hub nor a relay can listen. Two things are different from a call without guests. Whoever serves the page could change it, and a changed page could give away the meetings that are joined with it. That is GitHub for the page that everybody uses. Apps have no such weak spot, because they check who made an update. And nobody vouches for a guest: the name is what they typed, so the app always shows that somebody is a guest, and a person has to admit them.

**Browsers** have the weak spot of the page for guests: whoever serves the page could change it, and a changed page could read what somebody opens with it. A program on the computer that reads the memory of the browser can do that too. So it is for when the app is not there, and it is off until an administrator turns it on.

What this does not protect against yet: somebody with full access to the hub's computer can read the `home` database.

## Later

- **A certificate of the hub's own** for the door, so that other apps on phones and laptops work without Tailscale or a tunnel.
- **Friends as relays.** A hub that can be reached could be the relay for the homes it is connected with.
- **Asking other homes.** A friend's AI may ask ours about one event, a whole calendar or everything of a kind. People answer with a share, and take it back like any other.
- **Passkeys**, once the hub has a public name.
- **Keys in secure hardware.** Device keys are P-256 because the hardware of every platform supports that.
- **Sharing plugins.** One that the AI wrote for this home may be just what another home needs.
- **Finding things at home by itself**, so that nobody has to type the address of their Home Assistant.
