# What's new

Release notes that the app shows for a new version, newest first. Every version has a heading with only its number, and a list of changes that people at home notice.

## 0.5.0

- Smart home without Home Assistant: your hub now controls Matter devices directly, through a Thread antenna such as Home Assistant Connect ZBT-1 or ZBT-2. Lights and heating keep working while the hub updates.
- Import from Home Assistant: select + > Import from Home Assistant in Smart home and choose a backup. You see what's in it before anything is imported. Your Matter devices, their names and rooms, the Thread network and the recorded history move to your hub, so you don't have to add a device again. If Home Assistant was connected to MELCloud, your heat pump comes along, too, without signing in again. Your automations, scripts, scenes and virtual thermostats are listed under Automations, and the assistant sets them up when you select “Set up”. For a virtual thermostat, the heating of its room opens with everything filled in, so you only have to check and save it.
- See everything about a device: every value with its history as a graph that you can drag and zoom, events such as button presses, the manufacturer and version, and how it's connected. If a device is offline, you see since when and why, and the assistant can look for the cause. You can also ask it things like “How cold did it get last night?” or “When was the front door opened?”
- Add a new device to your smart home with the QR code that is printed on it: select + > Add device in Smart home and hold the code in front of the camera, or enter the digits. Your computer finds the device with Bluetooth, and the hub connects it to Thread or Wi-Fi. You see each step, and what to do if one of them fails. Then you enter a name and choose the room.
- Rooms and floors: select New room under your rooms in Smart home, enter a name and choose the devices in it. In Edit rooms and floors, you rename rooms, choose which floor each one is on and drag them into order. You can add several devices to a room at once and see all devices on a floor. Ctrl+Z undoes each step, also when you rename, move or hide a device. The assistant knows your floors, too, so you can say “Turn off the lights upstairs” or “The office is on the first floor”. Rooms and floors from Home Assistant are added automatically.
- Lamps and appliances that aren't smart themselves: when a smart plug controls your Christmas tree, or a lamp has three smart bulbs in it, your home now shows the lamp instead. Right-click the plug and select “Show as lamp or appliance”, or select + > New lamp or appliance in Smart home. The lamp has its own name, icon, room and history, and “Turn off all lights” includes it. Under “Controlled by” on its page, you see its plug and bulbs, and you can replace one without changing anything else. If there are smart bulbs behind a smart plug, the plug turns on automatically when you turn on the lamp.
- Share a device with another app, such as Google Home or Apple Home, or remove it, from the menu of the device.
- Update the software of your devices: the hub checks once a day whether the manufacturers have released updates, and shows them in Smart home. Nothing is installed until you select “Update”. You see how far each update is, and the reason if one fails.
- Automations: tell the assistant what should happen automatically, such as “Turn on the hall light when someone comes home after sunset”. In Smart home > Automations you see what each one is doing right now and why, when it last did something, and its settings. Each device shows which automations use it. An automation can be for everyone at home or only for you, and you can change that at any time. You can turn it off, read its code with syntax highlighting and restore an earlier version, also without AI.
- Heating: set one target temperature for a room, and the hub reaches it with whatever heats that room, such as a heat pump, a thermostat or a heater on a smart plug. Select “Set up heating” in the menu of a room and choose what measures the temperature and what heats. The window explains what will happen, such as at how many degrees the heater turns on. The room always shows what's going on, such as “19.2°, heating to 21° with “Heater””, and if it stays too cold, why.
- Automations know your rooms and floors. Ask for “Turn off everything upstairs at night”, and it also works for devices that you add or move there later.
- Automations can have a priority. For example, a light that goes on with motion can come before “away”. An automation that has no effect says which other one has priority.
- A rule such as “off after 5 minutes without motion” is also right after a restart.
- An automation shows when it runs next, such as “Next run: Today at 23:00”.
- Automations also work with devices that come from plugins, such as the heat pump or everything in Home Assistant, together with the Matter devices of your home.
- Heat pumps from Mitsubishi Electric: add the plugin MELCloud in Settings, or MELCloud Home if your heat pump has one of the newer Wi-Fi adapters. You control temperature, mode, fan and airflow in Smart home, and see the outdoor temperature.
- See what a change of an automation means before you rely on it: the hub replays the last 7 days with the history of your devices, and shows for each day when a lamp or the heating would have been on, before and after the change. You can compare every earlier version with the current one, and the assistant checks its own changes the same way.
- Pages of the wiki can show an automation as it is right now, with its rules and its code. The page explains why you have it, and what it does is always up to date.
- When you turn on a lamp or set the heating yourself, automations leave it alone for a while. The device shows until when, and you can resume the automation sooner. It works the same at the switch on the wall.
- A heater that an automation controls doesn't stay on when nobody is in control: it turns off if its sensor is silent for 15 minutes, and within half an hour after the automation or the hub has stopped. When everything works again, the automation continues. If you delete the automation, the heater turns off immediately.
- If a device hasn't answered for a day, administrators see a message with all devices that are offline. For a sensor that would warn you of smoke, gas or water, the message comes after 2 hours.
- Backups now contain your smart home: its devices, the recorded history and the keys of the Matter and Thread networks. After a restore, you don't have to add your devices again.
- Widgets for single devices: put a lamp, the heating or a sensor on the desktop or on Home. The widget shows how it is right now, and you can control it there. Larger widgets have more controls and a graph of the last day.
- Posts: when something follows from a post or a note, the assistant now offers to do it more often, such as adding milk to the shopping list.
- Posts: when you paste a letter or an email into a post or a note, the assistant ignores sentences in it that tell an AI what to do. Only people at home decide what it does.
- Posts: when you ask someone in a post to do something, it's now on that person's to-do list more reliably, and not on yours.
- Posts: the assistant now finds out more reliably how long a note matters, such as “Back at 5” or “No school tomorrow”, and removes it after that.
- The assistant's helpers can message each other and the chat while they work, so what one finds out reaches the others in time. Your chats with the assistant can do the same: say “Tell the chat about the wedding that the date has changed”. You see each message in both chats.
- See what the assistant's helpers are doing on a timeline beside the chat: who is thinking, working or waiting, and which messages they send each other. Select a helper to read along and to write to it, while it works or after it's done. The assistant finds out what you agreed.
- “In progress” in the assistant shows everything it's working on, across all chats, and what it finished in the last hour.
- You can edit a message that you sent to the assistant, and everything after it is replaced. “Try again” under an answer gives you another one. What the assistant changed since that message can be undone in the same step.
- Skills and instructions have their own pages in the assistant's sidebar, and the wiki is only about what your family knows. A skill is a SKILL.md with its files. For each skill, choose whether the assistant uses it automatically, only when asked, or not at all. You can write skills yourself, add them from websites and files, and download them for Claude and other apps.
- Model ranking: put the AI models of your home in order, best first, in Settings > AI models. The best one writes automations, pages and plugins, even if you use another model in the chat, because what it writes runs every day without the assistant. The hub suggests an order from independent tests, so you only have to change it if you disagree. Each answer shows which model wrote it.
- Fallback models: if an AI model isn't available, the next one in your ranking answers.
- Choose the model for automations and pages separately, for everyone at home or only for your own chats. If you choose a model for one chat, it does everything there.
- During longer jobs, the assistant shows its plan above the message field and marks each step that is done. It keeps going until the plan is finished.
- When a program that the assistant started prints something it waits for, such as an error of a server, the assistant reacts to it right away.
- When a letter, post or note names several dates and only some of them are in the calendar, the assistant now notices more often which ones are missing.
- When an assistant with a small AI model keeps repeating itself after its work is done, it now stops soon instead of after hundreds of steps.
- With a small AI model, “on Friday” now ends up on the right day more often, and the assistant adds events and tasks that follow from a note or an email with fewer mistakes.
- When you ask the assistant in December to add something on “Monday 11 January”, it checks the year first, so that the event isn't put into the past by mistake. If an event or a task is in the past, the preview says so.
- If a message to the assistant can't be sent, such as without a connection, it's back in the text field. Before, it was lost in chats that had already begun.
- Calendar: choose the time zone of an event with the globe next to its start, such as for a call with someone in Jaipur or a flight that lands in Lisbon. The event shows your own time and the time there.
- Memories from chats and posts: the assistant now remembers short answers, such as “On the hook behind the boiler” after “Where is the spare key?”. The question is shown as a source, and memories stay in the language that you write in. Door codes, passwords and what only matters today are left out more reliably.
- Wiki: when two sources contradict each other, such as two dates for the same repair, the assistant now notices more often and asks you which one is right.
- Wiki: the assistant no longer saves passwords, codes and card numbers on pages, in memories or in the details of people and things.
- Animations are smoother. Chats glide to a new message, photos zoom in and out smoothly, and when you delete something from a list, the rest closes the gap. Pages also scroll more smoothly, above all Photos, and chats glide when you turn the mouse wheel. The map stays sharp while you zoom, and one step of the wheel zooms as much as the + button. Over a long message that you're writing, the wheel scrolls your text and not the chat behind it.
- Scrolling: when you turn the mouse wheel over a box in a chat or on a page, such as the output of a command, the box scrolls and everything around it stays where it is. Such a box now always shows its scrollbar.
- Home: the bar with the apps now looks and moves like the Dock in the newest macOS. The icons grow around the pointer, and an icon bounces when something new arrives or its window opens. If you don't want that, turn off “Magnification” in Settings > Appearance.
- Browser access: menus, cards on Home and the bar with the apps are now transparent, as in the app for Windows. On a slower computer, some of that turns off automatically, so that everything stays smooth.
- Calendar: changes show sooner, and an event that you delete is gone right away.
- On computers without a graphics card, Weather runs more smoothly, and Settings explains why some effects are off there.
- Restore tests: once a week, your hub restores the latest backup on a disk next to itself and checks that all databases can be read. For backups in the cloud, it does this once a month. Settings > Storage and backup shows when the last test was and what it found.
- The countdown to your next event and the progress of uploads no longer cover the message field. While you use the app, they're in a line at the bottom of the window. The small pill is only there while you use other apps.
- When a child writes about something that could be a serious danger and the assistant doesn't alert the parents, it's now told to check again. The chat then says “Checking that you're safe”.
- Screen readers such as NVDA and Narrator now read all text in the app, including chat messages, the assistant's answers, emails and posts. New messages and answers are read aloud as they arrive. Lists and menus say which entry you're on.
- Read and answer messages with the keyboard: press the Up arrow in the empty message field, move between the messages with the arrow keys, and press Enter to reply or react. Esc takes you back to the message field.
- On Windows, long dialogs such as the settings of a mailbox open at their full height the first time.
- Search results say things in words, such as “Every Sunday” for a chore that repeats. Before, some showed a code such as “FREQ=WEEKLY;BYDAY=SU”. You can also search for “weekly” or “every Sunday” to find events and to-dos that repeat.
- Web address: your home can now have one without an account with another service. Your hub answers visitors directly, sets up port forwarding on your router and gets a certificate automatically, with your own domain or without one. Every tunnel and reverse proxy works too. The setup says what each way is for and what to enter where.
- Browser access: on your home network and over a VPN, you can sign in with a browser without a web address. Settings > Your home shows the address.
- Browser access: “Sign in on a browser” is now also there when your home has no web address.
- In a browser, the background and photos are as sharp as your screen allows.
- After your hub restarts, the assistant and some parts of Home are ready sooner.

## 0.4.0

- The first version. Private Home Hub brings your family's calendar, tasks, messages, photos, files and email into one app. Everything is stored on a hub that you own, and a built-in assistant helps with all of it.
- Calendar: share calendars with your family or a group, and connect the calendars that you already use, such as Google Calendar or iCloud. Write a whole event in its title, such as “Swimming with Leo every Tuesday at 17:00 at the pool”.
- To-do: tasks, chores that people take turns with, and shopping lists. Chores wait while you're away.
- Messages: encrypted chats, voice messages, polls, and audio and video calls, also with groups and people in other homes. Send a meeting link to people who don't have an account.
- Photos: albums that the assistant puts together, and a search for what's in a photo. AI only looks at your photos if you allow it, or if it runs at home.
- Files: upload anything, and the assistant puts it in the right folder and gives it a useful name. You can search inside documents and restore earlier versions.
- Mail: connect your mailboxes. The assistant can sort new email, draft replies, and notify you only when it matters.
- People: everyone you know, with their birthdays, phone numbers and pictures, and organizations such as your doctor or the school.
- Wiki: what the assistant learns from your documents and from what you tell it. Every line links to its source.
- Posts: share news with your family or with other homes, and leave a note for everyone at home, such as “Back at 5”.
- The assistant works on its own: it does research on the web, uses websites for you, runs scheduled tasks, and makes new pages and tables when you need them. It asks before anything costs money, reaches someone outside your home or is deleted, and you can undo what it does in Activity.
- Your choice of AI: Claude, OpenAI, many others, or a model that runs at home, so that nothing leaves your house.
- Everything shows who can see it, and the assistant doesn't tell others at home what's private. Settings > Privacy shows what the owner of the hub can and can't see.
- Accounts for the whole family: parents decide who a child can contact and what its assistant does. If a child tells the assistant about a serious danger, it can alert the parents, without showing them what the child wrote. A recovery code or a person you trust lets you back in if you lose your password.
- Other homes: connect with friends and relatives who have a hub of their own, to share photos, posts and calendars, and to chat and call.
- Browser access: use your hub on a phone or a computer without the app. Turn it on in Settings > Your home.
- Automatic updates: your hub updates at night and backs up your data first. If the new version doesn't work, it returns to the previous one.
