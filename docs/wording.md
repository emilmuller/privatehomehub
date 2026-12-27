# How Private Home Hub words things

For every text someone reads: labels, buttons, messages, errors, notifications, setup pages, release notes, the README, and what the assistant writes. `cargo test -p hub-wording` finds the most common slips, in Rust and in JavaScript. If it finds a text that is right as it is, add it to `RIGHT` in `crates/hub-wording/tests/all_texts.rs`.

The aim is that nobody can tell that an AI wrote it. There are two ways to give that away.

## 1. Describing a thing that has a name

This is the one that happens here all the time. An AI that is told to write plainly starts to paraphrase: "What it did" and "What came back" where every other app says **Query** and **Result**. It is not easier to read. People have to work out which familiar thing is meant.

- **Use the term that Windows, Google, Apple, WhatsApp or Claude use for the same thing.** Look it up if you are not sure. If a person would search the internet for "how to turn on split view", the button says "Split view".
- **A label is a noun, a button is a verb.** "Version history", not "How it came to this". "Restore", not "Go back to this".
- **Do not play house.** A hub does not sleep, rest, wake up, wait by the clock or look after things. It is offline, paused, or running in the background. Nothing "goes away", "comes along", "is on its way" or "lives" somewhere.
- **Do not reassure or explain what nobody asked.** One short sentence under a setting is enough, and many need none. Leave out "Nothing gets lost", "You can change this at any time" and the reason why it was built this way.
- **Errors say what failed and what to do.** "Couldn't save the photo. Check your connection and try again." Not "That did not work" and not "The hub has had enough for now".
- **Contractions are normal:** can't, couldn't, doesn't, isn't, you're.

## 2. The phrases everybody knows from AI

- **Words:** delve, seamless, effortless, robust, crucial, pivotal, leverage, harness, foster, unlock, elevate, empower, streamline, showcase, underscore, testament, tapestry, landscape, realm, journey, vibrant, meticulous, intricate, comprehensive, holistic, cutting-edge, game-changer, genuinely, truly, quietly, simply, load-bearing.
- **Openers and joints:** "Here's the thing", "Here's what I found", "Let's dive in", "It's worth noting", "Moreover", "Furthermore", "Additionally", "That said", "In conclusion", "At its core".
- **Service voice:** "Great question!", "Certainly!", "Absolutely!", "You're absolutely right", "I'd be happy to", "I hope this helps", "Let me know if", "Feel free to".
- **Contrasts nobody asked for:** "It's not just X, it's Y", "not X, but Y", "No X. No Y. Just Z."
- **Threes by reflex:** "fast, simple and secure". Say the one that matters.
- **A question answered by itself:** "The result? ..."
- **Verbs that avoid "is" and "has":** serves as, stands as, boasts, features, offers.
- **Endings that sum up or cheer up** what was just said.
- **Dashes** ( — ) to join thoughts, bold in the middle of sentences, headings and lists in a short answer, an emoji as decoration.

## The words we use

One thing has one name, everywhere.

| Write | Not |
|---|---|
| Query, Input / Result, Output | What it did / What came back |
| Undo | Take back |
| Restore, Restore this version | Bring back, Go back to this |
| Delete for everyone; "This message was deleted" | Take back (a message) |
| Reply, Reply all, Forward, Cc, Bcc | Answer, Answer everybody, Pass on, Copy, Hidden |
| Edit; edited | Change (what someone wrote); changed later |
| automatically | by itself, on its own |
| Turn on, Turn off | Switch on, Switch off |
| Sign in, Sign out | Get in, let in |
| PIN | Code (on this computer) |
| Allow, Deny | Let it in, Turn away |
| Offline, Online, Last seen | Away, Here now, Was here last |
| Can't connect to your hub | The hub is out of reach, does not answer |
| Encrypted | Sealed |
| Import | Bring along, bring home |
| Upload, Download | Bring home, get, fetch, arrive |
| Sync, Up to date, Syncing | Catching up, Nothing gets lost |
| Backup | A copy, a copy somewhere else |
| Remote access | Away from home |
| Restore point | (as it is) |
| Recovery key (opens the backups of a hub) | Backup password, Recovery code |
| Memory | What it knows, What I know about you |
| Skills | How it does things |
| Permissions | What it may do |
| Tasks | What I do for you |
| Fallback | Steps in when others don't answer |
| Usage limit | It rests until next month |
| Thinking: Low, Medium, High, Max; Thought process | How much it thinks before it answers; Thought about it |
| Context window, Base URL, API key | How much it reads at once, Address, Key |
| Version history | How it came to this |
| New window, New tab, Split view, Full screen, Always on top | Its own window, twice side by side, fill the screen, on top of everything else |
| Read only, Can edit | Only looks, Can change |
| Organize | Put in order |
| Details, Info | More about, What to do with |
| Owner | Whoever runs the hub |
| Administrator | The hub's owner, for what every administrator can do |
| Child account, Emergency contact, Passkey | (as they are) |
| Managed by | Looked after by |
| Visible to; Private; Everyone at home | Who sees it; Only you can see this, Only me; Everybody |
| Everyone at home, Everyone in this chat, Everyone who can see it: always say who, because other homes are connected, too | Everyone, everybody |
| Members, Contact info | Who is in it, About this person |
| Share location | Where you are |
| Auto-organize | What it does by itself with photos |
| Name of a list with nothing in it: "No events", "No results" | Nothing here yet, Nothing found |
| Page (what the assistant builds for the app, and what people reorder under Customize) | Screen, which is what a computer has |
| Task (an entry in To-do); Scheduled task (what the assistant does later or again and again) | To-do for an entry, Task for both |
| Wall; Note, New note, Note history | Fridge, Board, Sticky; Take down, Hang up |
| New text file (in Files) | New note, which is what people add to the wall |
| Reset, Clear, Dismiss, Skip, Discard | As it was, Choose nothing, Take it off my list, Leave it out, Throw away |
| someone, everyone, anyone | somebody, everybody, anybody |
| Something went wrong | That did not work |
| Couldn't load / save / send ... | could not be loaded, did not make it |
| Loading, Sending, Uploading ... | On its way |

Pages and settings are called: Home, Assistant, Calendar, Messages, Mail, Photos, Files, Posts, People, Map, Weather, Wiki, Smart home and Other homes; under Settings the groups You, Apps, This computer, AI and Your hub, with Appearance, Customize, Sign-in and security, Connections, Notifications, File Explorer, Your home (with remote access), AI models, Storage and backup (with the restore points), Import, Export and Updates.

## Lists, times and amounts

Never put these together yourself. `hub-words` has them for the hub and all apps, and `hub_app::words` has them for the screens, on the clock of the computer: `listed` ("Alice, Bob and Leo"), `capital`, `count`, `many` ("3 photos"), `size`, `length`, `ago`, `at`, `until`, `time`, `short_time` and `day_name`. A time written with `%H:%M` is wrong for everyone whose clock counts to 12. What an error says is `Error::explain` in `hub-client`.

## The assistant

Its prompts carry the same rules in short (`hub-agent`, the part about how to write). When you write a tool, its title is what people see as a step in the chat: a verb and the thing, such as "Searching your mail" or "Creating an event".

## Sources

[Signs of AI writing](https://en.wikipedia.org/wiki/Wikipedia:Signs_of_AI_writing) by the editors of Wikipedia, [the 2026 list of Zavus](https://zavus.ai/guides/signs-of-ai-writing/), [AI tells by Here Forward](https://www.hereforward.ai/learn/ai-tells), [the writing style for Windows apps](https://learn.microsoft.com/windows/apps/design/style/writing-style) and [the older, more detailed one](https://learn.microsoft.com/windows/win32/uxguide/text-style-tone) by Microsoft.
