# The protocol between homes

Connected homes run different versions. One family updates today and another one next year, and anybody can change the code and run their own version. This page says what every hub can rely on, and what to do so that something new doesn't break a home that doesn't have it.

It is for whoever adds a feature that works between homes, for forks, and for anybody who writes another hub. It describes version 1 of the protocol, which begins with Private Home Hub 0.4.0. How our own code is built is in [architecture.md](architecture.md#other-homes).

## The rules

1. **Read what you know and skip the rest.** An unknown field is ignored. An entry of a list that can't be read is left out, and the other entries stay. An unknown value in an optional field counts as no value.
2. **Read a command exactly, or refuse it.** Half of a command can be a different command. If a hub can't read all of what it is asked to do, it answers with status 400 and does nothing. Unknown fields are the exception: they are ignored here too, so a new field must never change what the rest of the command means. If it would, it needs a new request.
3. **Never change what exists.** A field keeps its name, its type and its meaning. A required field stays required. What works differently gets a new name, and the old one keeps working for as long as there are homes that use it.
4. **Use names that can't collide.** Names without a dot belong to this page. Everybody else starts with a domain that they own, reversed, such as `io.github.anna.recipes`. This holds for features, areas, requests, fields and everything else that is added. A name consists of parts separated by dots, with the characters `a-z`, `0-9`, `_` and `-`, starts with a letter, and has at most 100 characters.
5. **Ask only for what the other home has.** Every hub [announces its features](#features). If the other home doesn't have one, the app says so before somebody tries to use it.
6. **Send words along.** Whatever is new inside a message, a post or a page has a text that says what it is. Hubs that don't know it show the text.
7. **Trust nothing.** The other home can run anything. It proves who it is, and everything else it says is a claim. Every hub checks sizes, names, order and permissions itself, limits how much it keeps, and never waits or repeats without end because of an answer.
8. **Keep what you don't understand.** Whoever passes something on or stores a new version of it leaves in what they can't read. Otherwise an old hub would delete what a newer one added.

## Adding something

| To add | Do this |
|---|---|
| Information about something that exists | Add an optional field. Say what its absence means. |
| A new kind of thing that can be shared | Choose an area name, which is also the name of the feature. Older homes see that the thing is there, its name, and that their hub doesn't support it. |
| A new request | Give it a path that starts with the name of its feature, such as `/v1/add-ons` or `/v1/io.github.anna.recipes/today`, and announce the feature. |
| Something inside a message or a post, such as a poll | Add an [extra](#extras). |
| A new kind of message | Add content with a `text`, see [Messages](#messages). |
| A new part of a page | Add it. Older hubs leave it out and say that something is missing. |
| A new rule for who may change a chat | List its name in [`needs`](#chats). |
| Another value for something with a fixed set of values | Fixed sets are `access`, `role`, `kind` of a chat and `kind` of a letter. They never get new values. Send the closest existing one, and the exact one in a field of its own. All other sets can grow, and a hub that doesn't know a value treats it like an absent one. |
| Something that isn't compatible with any of this | It needs a new version of the protocol, see [Versions](#versions). |

Some objects have a single field that names their kind, such as `{ "signal": { … } }`. New fields go inside, never next to it.

## The connection

**An invitation** is a link, `homehub://home/` followed by JSON in base64url without padding:

| Field | |
|---|---|
| `n` | Name of the home that invites |
| `k` | Key of its hub: the SHA-256 hash of its public key (ML-DSA-65, as SubjectPublicKeyInfo) |
| `s` | A secret. It works for one home |
| `p` | [Where the hub is](#where-a-hub-is) |
| `x` | When it expires, in seconds since 1970 |

**The transport** is QUIC through [iroh](https://github.com/n0-computer/iroh), with the application protocol `homehub/home/1`. The key exchange has to be safe from quantum computers: `X25519MLKEM768`, `secp256r1MLKEM768` or `secp384r1MLKEM1024`. Otherwise both sides close the connection. If the two hubs have no application protocol in common, people read that one of them has to be updated.

**The first stream** is opened by the hub that calls. Both hubs prove who they are on it. Each sends one JSON object of at most 16 KB and then ends its side of the stream.

- The caller sends `{ "key", "signature", "run" }`.
- The other one answers `{ "hello": { "key", "signature", "run" }, "welcome": … }`. `welcome` is `home` for a connected home, `guest` for one that may show an invitation now, and `nobody` for all others.
- `key` is the public key of the hub, and `run` is a new UUID each time a hub starts.
- `signature` signs `Private Home Hub, from home to home, version 1: `, then `calls` or `answers`, then 32 bytes that both ends export from the connection with the label `EXPORTER-homehub-bridge` and an empty context (RFC 5705).

A guest can send `POST /v1/meet` and nothing else. If two hubs call each other at the same moment, both connections work, and the hub with the smaller key closes the older one after a few seconds.

**Requests** are HTTP/1.1, each on a stream of its own, in both directions. All paths start with `/v1`. Bodies are JSON unless a request says otherwise.

**Packets** for calls are QUIC datagrams.

### Values

- IDs are UUIDs, and times are in the format of RFC 3339. Bytes and keys are base64url without padding.
- **A list** is always an object: `{ "items": [ … ], "next": "…" }`. `next` is only there if there are more entries. The same request with `?after=` and this value returns the next ones. What the value means is up to the hub that sent it. A new field for the whole list goes next to `items`.
- **An address** of a person is `{ "home", "account" }`: the key of their hub and their ID there.

### Errors

A hub that refuses something answers with a status of 400 or higher and `{ "status", "code", "title" }`. The status decides what it means. `code` says more for programs and can be unknown, and `title` is in English for whoever develops something. The app that shows an error writes its own text.

| Status | Meaning | What the other hub does |
|---|---|---|
| 400 | The request makes no sense, or isn't possible | Doesn't repeat it |
| 403 | These homes aren't connected, or this isn't allowed | Doesn't repeat it |
| 404 | There is no such thing, or this home can't see it. Both look the same | Deletes its copy |
| 409 | Something changed in the meantime | Gets the current state and tries again |
| 501 | This hub doesn't know the request. It says nothing about the thing | Keeps its copy, and asks again after one of the two was updated |
| 500, 503 | Something is broken | Tries again later, with longer and longer breaks |

An unknown path, an unknown method and an unknown version of the protocol all get status 501, never 404. Otherwise a home would delete things because the other one has an older version.

Each home can send 2000 requests at once and then 200 per second. After that, answers take longer.

## Requests of every hub

| Request | |
|---|---|
| `POST /v1/meet` | `{ "secret", "card" }` shows an invitation. The answer is the card of the other home |
| `POST /v1/ready` | The home that was invited has saved the card. From now on, both can ask for everything |
| `POST /v1/card` | Sends the card and gets the other one. Both hubs do so whenever they connect, so they notice updates |
| `POST /v1/changed` | `{ "topics": [ … ] }` says that something is different, such as `photos` or `chats/<id>`. At most 100 topics. Unknown ones are ignored |
| `GET /v1/shared` | A list of everything that this home can see |
| `POST /v1/goodbye` | Ends the connection |

After `changed`, the other home asks for the current state. What changed is never in the message itself. If a home was offline, it asks for everything again when it is back.

**A card** is `{ "name", "place", "hub" }`:

- `name` is what the home is called.
- `place` is [where the hub is](#where-a-hub-is).
- `hub` is `{ "software": { "name", "version", "source" }, "features": [ … ] }`. A fork uses its own name for `software`, and `source` is the address of its code. This is shown to people. No hub ever decides by the name or the version what the other one can do. It uses the features for that.

**An entry of `shared`** is `{ "area", "item", "name", "icon", "access", "by", "since" }`. `area` says what kind of thing it is, `item` is its ID in that area, and `by` is the person who shared it. `access` is `busy` (only see when somebody is busy), `read` or `edit`. It is for display, because the home of the thing checks every request again.

### Where a hub is

`{ "e", "r", "a" }`: the key of the hub in iroh, the addresses of its relays, and its own addresses. None of it has to be true, because only the hub with the right key is accepted.

## Features

A card announces every feature that the hub has, also the ones from this page:

```json
{ "name": "photos" }
{
  "name": "io.github.anna.recipes",
  "title": "Recipes",
  "about": "Shares recipes with the ingredients and the steps. Imports them from web pages.",
  "source": "https://github.com/anna/privatehomehub/tree/recipes"
}
```

`title`, `about` and `source` are for features that aren't on this page. People read them on the page of the other home, under *Different features*, and their assistant can tell them what it is. `source` can be a repository, a branch or a commit, so somebody can add the feature to their own hub. Nobody ever runs code only because another home named it.

When a feature becomes a part of this page, it gets a name without a dot. A hub can announce both names for a while.

| Feature | What it adds |
|---|---|
| `people` | `GET /v1/people`: who can be found, `{ "id", "account", "name", "picture" }`. `GET /v1/people/{id}/picture` is a JPEG |
| `photos` | Albums, see [Albums and folders](#albums-and-folders) |
| `files` | Files and folders |
| `calendars` | `/v1/calendars/{id}/…` is CalDAV (RFC 4791) for a calendar that was shared. What is new in an event is a property with `X-` |
| `screens` | Pages that the assistant builds, see [Pages](#pages) |
| `add-ons` | Copies of pages, see [Add-ons](#add-ons) |
| `posts` | See [Posts](#posts) |
| `talk` | Hearts and comments, see [Comments](#comments) |
| `chats` | See [Chats](#chats) |
| `calls` | Audio and video calls in chats |
| `guests` | Meeting links for people without an account, in chats that another home keeps |

## Albums and folders

Everything that was shared is a `thing`: an album, a folder or a file. It gives access to everything in it.

| Request | |
|---|---|
| `GET /v1/albums` | The albums, `{ "id", "name", "version" }`. `version` is different whenever something in it is |
| `GET /v1/lent/{thing}` | What is in it, as a list with `next` |
| `GET /v1/lent/{thing}/files/{file}` | About one file |
| `GET …/files/{file}/inside` | What is in a folder |
| `GET …/content`, `…/motion`, `…/preview/{size}` | The file, the video of a live photo, and a JPEG. `Range` works for the first two |
| `POST …/files?about=…` | Adds a file. `about` is JSON with `name`, `mime` and `size`, and the body is the content |
| `POST …/folders`, `PATCH` and `DELETE …/files/{file}` | For homes with the access `edit` |

A file has at least `id`, `taken_at` and `added_at`. An unknown `kind` is shown as a file that can be downloaded.

## Posts

`GET /v1/posts` is a list of `{ "id", "version" }`. `POST /v1/posts` with a list of up to 25 IDs returns these posts: `{ "id", "author", "name", "text", "at", "edited", "photos", "extras" }`. A home only asks for posts with a version that it doesn't have.

`text` has at most 20,000 characters, and a post has at most 200 photos.

## Comments

What people say about a thing is kept by the home of the thing. `{area}` is `posts` or `photos`.

- `GET /v1/talk/{area}` is a list of `{ "item", "version" }`, and `POST` with a list of up to 100 IDs returns the comments and hearts.
- `POST /v1/talk/{area}/{id}` adds or removes one: `{ "person", "name", "act" }`. `act` is `{ "do": "say", "id", "text", "at" }`, `{ "do": "unsay", "id" }` or `{ "do": "heart", "on" }`. A hub can send the same one twice, and the ID shows that it is the same.

A comment has at most 2000 characters. `text` has to be readable without anything that a newer version adds next to it.

## Extras

Something in a message or a post that isn't on this page is an extra:

```json
{
  "text": "Where do we eat?",
  "extras": [
    { "name": "io.github.anna.polls", "text": "Poll: pizza or tacos?", "data": { "options": ["Pizza", "Tacos"] } }
  ]
}
```

`text` is required and says what it is or contains, with at most 2000 characters. `data` is anything, at most 32 KB. There can be 10 extras in one message or post. A hub that knows the name shows it in its own way, and all others show `text` in a box with a note that their version doesn't support it.

## Pages

`POST /v1/screens/{id}` with `{ "touch", "name" }` runs a page in the home that it belongs to and returns what it shows: `{ "parts": [ … ], "state": { … } }`. Each part names its kind in `part`.

Unknown parts, lines without anything that is known, and unknown colors are left out, and a line at the end says that something is missing. What can't be read in a button takes away the button and nothing else.

## Add-ons

`POST /v1/add-ons` with `{ "note", "package" }` sends a copy of a page. `note` has at most 1000 characters, and `package` at most 512 KB:

| Field | |
|---|---|
| `format` | 1. A hub that knows only older ones says that it needs an update |
| `id` | The same for every version of a page. A newer version replaces the one that is waiting |
| `name`, `icon`, `about` | For people |
| `program` | The code, in the language of the pages that the assistant builds |
| `elements` | The elements that it uses: `name`, `tag`, `program` and `example` |
| `tables` | What it saves: `name`, `columns`, `key`, `unique`, `indexes` and `refers`. A column has `name`, `holds`, `many`, `required`, `at_first` and `one_of` |
| `kinds` | What it calls its own things, such as `plant` |
| `needs` | What it uses of the home: `area` is `people`, `birthdays`, `calendar` or `to_dos`, and `changes` says whether it also edits them |
| `libraries` | What its programs import from npm, one list for each program |

- A package never has data of the home that sends it, and nothing that anybody saved on the page.
- Tables are described and never written as SQL. The hub that gets a package creates them itself.
- The hub shows people what a package needs, runs it only after somebody said yes, and gives it access to that and nothing else. What the code says about itself doesn't count.
- A hub refuses the whole package if it doesn't know a value of `area`, `holds`, `at_first` or `when_deleted`. Something new that an older hub can't ignore needs a new `format`.
- A hub can send the same package twice.

`POST /v1/add-ons/requests` with `{ "id", "title", "missing", "idea" }` says what somebody would like to have, so that people in the other home can send it if they have built it, or build it. `title` has at most 120 characters, `missing` and `idea` have at most 2000 each, and both can be empty. Another text with the same `id` replaces the first one. There is no answer to it. Whoever builds it sends an add-on.

## Chats

One hub keeps each chat: the one of the person who started a group, and in a chat of two the one with the smaller key. The hubs of the others visit it.

| Request | |
|---|---|
| `GET /v1/chats` | Chats that this hub keeps with somebody from the other home, `{ "chat", "version" }` |
| `POST /v1/chats` | Starts a chat. The ID is the start of the SHA-256 hash of the key of the keeper and `seed`, so nobody can take the ID of another chat |
| `GET /v1/chats/people` | Keys of people who can be written to |
| `POST /v1/chats/{id}/visit` | Says how far the hub is and what is new with its people, and gets everything after that |
| `POST /v1/chats/{id}/letters` | Sends a message or a change of the group |
| `POST /v1/chats/{id}/now` | Something that only matters now: somebody is typing, a signal of a call, a position |
| `GET /v1/chats/{id}/files/{file}` | An encrypted file |
| `POST …/files/{file}/taken-back` | Deletes one |
| `GET /v1/chats/calls`, `POST …/call`, `…/call/left` | Calls |
| `GET /v1/chats/guests`, `POST …/guests`, `…/guests/door` | Guests with a meeting link |

A hub speaks only for its own people. Whatever it passes on for somebody has `by` with their address, and a hub refuses an address of another home. The one exception is the keeper of a chat, who passes on what all others say with `now`.

**Letters** are encrypted from device to device, and hubs can't read them. Their `kind` is `change` if the group changed, and `message` for everything else. A letter that a hub doesn't understand is passed on like all others, because the devices of other people may know it. `more` is an object of up to 4 KB that hubs pass on with a letter as it is. Hubs can read it.

**Encryption** is MLS (RFC 9420) with the suite `MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44`. The state of the group is the group context extension `0xF0C1`, as JSON. Devices announce made-up values among their capabilities (GREASE, RFC 8701), so an implementation that stumbles over unknown ones is noticed early. A chat can't change its suite. Another one needs a feature of its own, and new chats.

**The state** has `kind`, `title`, `emoji`, `photo`, `members`, `asked`, `link`, `group`, `changed` and `needs`. Everything that is new about a group belongs here, as a field next to these. Extensions of MLS don't work for that, because devices that don't know them could no longer join. Every device leaves unknown fields as they are when it changes something else.

- `role` of a member is `admin`, `member` or `ai`.
- Every device checks every change by itself: who made it, and whether they may. The hub can't allow anything.
- If somebody made a change that isn't allowed, everybody still follows it, because the encryption depends on it. The chat says who it was, and the next device of an admin restores the state from before. So a changed app can disturb a group for a moment, and can't take it over.
- `needs` lists features with their own rules for who may change what. A device that doesn't know one of them goes on reading and writing, doesn't restore anything, and doesn't change the group except for new keys. Only an admin can change `needs`.

### Messages

The content of a message is JSON, and `type` says what it is: `{ "type": "text", "text": "Hello" }` or `{ "type": "react", "message": "<id>", "emoji": "👍" }`. The list of all types is `Content` in `hub-messenger`.

A new type has a `text`: `{ "type": "io.github.anna.dice", "text": "Rolled a 4", "rolled": 4 }`. Older apps show the text. If it is empty, they show nothing, which is right for something like a new kind of reaction. If there is no `text`, they say that their version doesn't support the message.

Devices keep what they can't read. After an update, they read it again.

An AI in a chat says which models it uses there with `{ "type": "ai_models", "text": "…", "model": { … }, "sends_to": ["Claude"], "by": { … } }`. `sends_to` names everyone outside its home who gets to read the messages, and is empty if its models run at home. `by` is the person who chose the model, and is missing if the home has changed something. An AI sends this before somebody new gets to read what is said, and other members' apps believe it only from the AI itself. An AI that doesn't send it is shown as one that uses models chosen by its home.

## Versions

There are three numbers, and only the first one can separate two homes.

- **The application protocol**, `homehub/home/1`, covers the first stream and what a request is. A hub that knows a newer one offers both.
- **The path**, `/v1`, covers the requests of every hub. A second one would be added next to the first.
- **The version of the software** is for people.

Whatever was in a release stays readable. The first version that this holds for is 0.4.0. To drop something, stop using it first, and wait until no home needs it.

## Checking a hub

**A running hub.** Create an invitation in the app and give it to this program. It connects as a home called “Conformance check”, goes through the rules, answers nonsense to everything that the hub asks, and ends the connection.

```
cargo run -p hub-conformance -- 'homehub://home/…'
```

**Newer homes.** All tests with two hubs run with `hub_conformance::newer`, which adds unknown fields and entries to all JSON that the two say to each other. Whoever adds a request gets this test without doing anything.

**Another version.** With the path of another `homehub-server`, the same tests use it for the second home. It can be an older release or a fork.

```
HOMEHUB_OTHER_VERSION=/path/to/homehub-server cargo test -p hub-server --test sharing --test posts --test other_homes
```
