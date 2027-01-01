# Private Home Hub

- [docs/architecture.md](docs/architecture.md) explains how the parts fit together and where a new feature goes.
- [docs/between-homes.md](docs/between-homes.md) is the protocol between connected homes. They run different versions and forks, so read it before you change anything that one hub sends to another. The short version: only add optional fields, never change what exists, use `io.github.you.name` for your own things, and check that the other home has the feature.
- [docs/wording.md](docs/wording.md) has the rules for every text somebody reads: labels, buttons, errors, notifications, prompts and release notes. Read it before you write any. The short version: use the established term ("Query", "Undo", "Version history", "Turn on") instead of describing it ("What it did", "Take back", "How it came to this"), say "someone" and "automatically", and don't be cute. Check with `cargo test -p hub-wording`.
- [docs/reading.md](docs/reading.md) has the rules for how text looks: sizes, line width, fonts and contrast. The short version: use a name from the type ramp (`text_reading`, `text_body`, `text_caption`) and no sizes of your own. The same test checks it.
- Version 0.4.0 is the first one that people install, and from then on their data has to survive every change. Never change, rename or remove a migration that is in `crates/hub-server/released-migrations.txt`, add a new one instead. The hub doesn't build otherwise.
- Write what people notice into `NEWS.md`, under the highest version there.
- Commit messages follow the same rules: say what changed, in the imperative, in one line.
