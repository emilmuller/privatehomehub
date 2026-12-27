# What's new

Release notes that the app shows for a new version, newest first. Every version has a heading with only its number, and a list of changes that people at home notice.

## 0.5.0

- Search finds pages, settings and buttons by what you call them, not only by their names. Type “bigger text”, “log out” or “stolen laptop”, in English or Norwegian. A typo in a long word is fine. If you put it another way, such as “nobody can hear me”, your hub works out what you mean. Search in Settings does the same.
- Write a whole event in its title, such as “Swimming with Leo every Tuesday at 17:00 at the pool”. The time, repeat, people and location are filled in below, where you can change them.
- “Send” for photos and files: right-click them and choose a person, a group or an email. If you have no chat with that person yet, one is started.
- Polls in chats: choose “Poll” next to the message field, or search for “New poll”. Everyone sees who voted for what and can change their vote. If the assistant is in the chat, it knows the result, too.
- Search for someone in another home to write to them, also if you have no chat yet.
- Attach photos that are on your hub to messages, posts, emails and chats with the assistant, without downloading them first. Choose “From Photos” when you attach something.
- Click a person under New chat to start the chat right away. Check several people for a group.
- When you make an album, you see who will be able to see it.
- Photos has its trash in the list on the left, and a photo in a large window shows its details, comments and people from the start.
- Answers you can use. When there's something left to do, the assistant builds what you need for it right in the chat, such as a list to check off, a calculation you can adjust, or buttons that add things or write to someone. It isn't limited to ready-made parts. What you check, pick or fill in is still there when you come back, also on your other devices, and the assistant takes it into account.
- Choosing how something repeats is easier: press the days, such as Mon, or type “every other Friday” or “3 months after it was last done”. The date changes to the first day that matches. It's the same for tasks and events.
- Choose who does a task where you add it, or type it: “Clean the bathroom every Sunday, me and Alice take turns”. People can take turns, keep a fixed order or do it together. You see whose turn it is next, also in the calendar. A task for someone else goes on a list they can see, and groceries go on your shopping list. You see where before you add them.
- Upload without choosing a folder. The assistant looks at the beginning of each file, puts it in the right folder and gives files like “scan_0042.pdf” a better name. You see where everything is and can undo it. Files stay private, and the assistant asks before it moves one to a shared folder. To choose the folder yourself, use the arrow next to “Upload”.
- Attachments for events, tasks, contacts and people: add files, photos, emails, wiki pages or web links, or drop files there. A file stays in Files, which shows what it's attached to. Only people who can see both, such as the event and the file, see the attachment. Pages that the assistant makes can have attachments too.
- When the assistant adds an event from a document, such as a flight from a PDF, it saves the document in Files and attaches it.
- “Organize automatically” does the same for files and folders that are on your hub already. Right-click them in Files.
- Documents from email, chats, letters and websites are organized the same way when the assistant saves them. If a document is in your files already, it isn't added again.
- Version history: a newer version of a document, such as a changed ticket, takes the place of the older one. Earlier versions are in the details of the file, where you can restore them.
- Pictures for contacts, and the logos of companies in Mail. A picture that you choose comes first, then the one that someone chose in their own home. The assistant can find missing ones online if you ask it to. A logo is only shown if the email really comes from that company.
- Python on your hub: the assistant can write a script to analyze a file or make a new one, also when you ask from your phone and your PC is off. Scripts have no internet and only see the files of their chat.
- The assistant knows which device you write on and which others you have, so it can tell you where something opens or runs.
- The assistant does what's obvious instead of suggesting it, such as moving an appointment when you write that the time has changed. It tells you about it, and you can undo it. It still asks before anything costs money, reaches someone outside your home or is deleted. “Helps out” under Autonomy is now the default for that, except for email and devices. To get suggestions only, choose “Suggests”.
- If a model that runs at home is removed, chats that used it stay at home: another model at home answers, or you choose a new one.
- The assistant can move work between your computers, also changes that aren't in git yet. You can undo it like any other change.
- Builds and tests that keep a computer busy run one after another there, even if several chats start them. The chat shows what a command is waiting for.
- Commands can use other folders after you allow a folder once. You can undo what they change there, too.
- A notification when the assistant has waited five minutes for a computer that is off.
- Large documents and data files: the assistant reads the beginning and an outline first, then opens the parts it needs.
- Ask the assistant how to do something in the app, or why your hub did something. It looks it up in the source code of your version instead of guessing, and tells you where to find it. It also checks there whether the app has a feature before it adds a feature request.
- Word and PowerPoint files from before 2007 and RTF files can be searched, and the assistant can read them.
- One list of everything you've told the assistant, under Instructions in the wiki. If an instruction needs a scheduled task or a mail rule, it's set up automatically and shown below the instruction. Delete one, and the other is deleted too. You can undo that in Activity.
- Restore what you deleted: files, photos, albums, and labels, rules and templates in Mail are now in Activity too, with Undo for 30 days. If other homes could see it, they can see it again. For something shared, everyone who could see it sees who deleted it.
- If the assistant wants to make a new table for everyone at home, it says what the table is for and shows what will be in it before you allow it.
- Export has more: scheduled tasks, the files of skills, and your labels, rules and templates for email are in it now, and another hub can import them. Imported tasks are paused until you turn them on.
- Your own relay: remote access no longer has to depend on free public relays, which are meant for testing. Settings > Your home shows how to turn a small rented server into a relay that only your home can use.
- The assistant does more with posts, notes and comments at home. It saves facts in the wiki, and adds tasks to people's to-do lists, events to the calendar, new contacts, and items to the shopping list. Everything it did is shown below the post, and you can undo it there.
- Signing in to a website again takes fewer steps: your hub repeats them, so you only enter a password or code, approve in your app or use a passkey.
- The assistant notes how a website works after it has used it, so it finds its way faster next time. Your hub checks that these notes contain nothing about you.
- Helpers use the model of the chat unless you name another one. To let a strong model plan and check while cheaper ones do the reading, add the skill “Orchestrator”.
- See which AI model the assistant uses and switch it right there: for a group chat, a task, your suggestions, mail, photos and the wiki. In a group chat, everyone sees who switched and where messages are sent.
- Share with any groups and people together, such as “Football, Parents and Emma”. The app shows by name who can see it in the end, and people who join one of the groups later can see it too.
- Photos, videos, email attachments and pictures from chats open in a window of their own, with all the others from the same place next to them. Close it, and you're back where you were.
- Browser access: use your hub on a phone or a computer without the app. Turn it on in Settings > Your home, then sign in with a passkey or approve the sign-in on another device. Chats and calls aren't available in a browser yet.
- Safer installing: if you install another version over your hub, it backs up your data and checks that the version works. If it doesn't, the hub returns to the previous one.
- One page for your computers: Settings > Computers shows which ones the assistant can work on, which folders it uses there, and what is running. Share a computer with a group or everyone at home, and each person's assistant gets a separate space there. Nobody can get to your files.
- Fields for anything: add an allergy, a shoe size or a paint color to a contact, an event, a place or a page, or let the assistant do it. Each field shows who can see it.
- The assistant reads long documents about your home, such as an inspection report, from the first page to the last and adds what matters to the wiki. To add any other file, choose “Add to wiki” in its menu.
- Tables in the wiki list each table once. The rows show who can see them, and “Show all tables” adds the ones that the hub uses itself.
- Sources in the wiki open where the information is: a memory, a version of a page, or the right page of a PDF.
- Change your password in Settings > Sign-in and security. If you forgot it, confirm with a passkey instead. The app offers to create one when you create your account.
- The start window shows more of your background: your apps are in even rows at the top, and everything you can create is under New.

## 0.4.0

- The first release: calendar, to-do lists, messages, calls, photos, files, mail, posts, map, weather, wiki and the assistant.
- A wall in Posts for notes at home, such as “Back at 5”. Notes that are no longer needed are removed automatically.
- The assistant reads new posts and notes at home and suggests what to do about them, such as adding what's missing to the shopping list. To turn this off, set “Shared” under Autonomy to “Only when asked”.
- Before a post goes to other homes, the assistant asks you if it looks like it's only meant for your home.
- The assistant can handle new email automatically, mark as read what you don't have to look at, and notify you only when it matters. Set a mailbox to “Works freely” for that, in Mail under Autonomy.
- The assistant can use websites as you, such as your health service, a shop or your bank. It asks before you have to sign in, and next time you only approve in your app. Choose in Settings what it can do on each website, and which AI model reads it.
- Helpers for big jobs: the assistant can hand parts of a job to several helpers at the same time. The chat lists what each one is doing, with its model and cost.
- Connectors: let your assistant use other services, such as Notion or Todoist. Add a service by its name or a link in Settings > Connections, sign in to it, and choose what the assistant can do there without asking. Every service with an MCP server works.
- Add skills from others: choose “Add skill” in Wiki > Instructions, then paste a link or choose a file. You see every word and every file before you add it. Skills are pages in your wiki, where you can change them. Instructions such as CLAUDE.md work too.
- In a code project, the assistant follows the instructions that are in the folder for other AI apps too, such as CLAUDE.md, AGENTS.md, Copilot instructions and skills.
- One page for everything your hub is connected to: accounts, photo libraries, your smart home, services for the assistant, and the apps that use your hub. “Add connection” in Settings > Connections finds all of them by name, address or code.
- Choose how hard the assistant thinks, from Low to Max, in the menu with the models.
- Groups with their own chat, files, photos, calendars and wiki, the same in every part of the app.
- Everything shows who can see it. The assistant asks before you share something with more people than it seems meant for, and Settings > Privacy shows what the owner of the hub can and can't see.
- One place for everything you have to do: what the assistant finds in your email, letters and messages goes on your list in To-do, you can add tasks from photos, files, events and messages, and a checkmark counts everywhere.
- Photos organized into albums automatically. AI only looks at your photos if you allow it, or if it runs at home.
- A wiki that the assistant keeps up to date from what you tell it and from your documents. Every line has its source, and numbers such as a registration have a button to copy them.
- Instructions in one place: tell the assistant what to do in general, for a mailbox, a project or a table. All of them are in the wiki under Instructions, together with its skills, and you can change them there.
- A page for every table that the assistant makes. Change its rows there, see what each of them is from, and show live values and charts from it on other pages.
- The assistant learns from its work: it writes down how a website or a table works, and suggests an instruction when you do the same thing again and again.
- Feature requests: what the assistant can't do yet is added to a list in Settings > Customize. You get a notification when it's available, and you can create a GitHub issue from it.
- Transcripts of voice messages, below the message in the chat. Recordings and videos in Files can be found by what people say in them. The hub transcribes them itself, so nothing is sent to the cloud.
- Meeting links, so that people without an account can join a call in their browser.
- Backgrounds for the start window, Home and the sign-in, such as falling snow around a church, or a photo of your own. Choose one in Settings > Background, or None.
- One field to search, add or ask: type “Dentist on Friday at 14:00” for an event, “Buy milk” for a task, or a question for the assistant. It opens over any program with a keyboard shortcut.
- Widgets on the desktop, and every page as an app in the Start menu. The same widgets are on Home, where you can choose what is shown and how large.
- Notifications for messages, reminders and questions from the assistant while every window is closed. The app starts with Windows for that, unless you turn it off in Settings.
- Reply to messages right in the notification on Windows.
- Automatic updates for the hub and the app.
- Backgrounds and call effects are downloaded the first time you use them.
