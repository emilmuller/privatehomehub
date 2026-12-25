# Private Home Hub

- [docs/architecture.md](docs/architecture.md) explains how the parts fit together and where a new feature goes.
- [docs/wording.md](docs/wording.md) has the rules for every text somebody reads: labels, buttons, errors, notifications, prompts and release notes. Read it before you write any. The short version: use the established term ("Query", "Undo", "Version history", "Turn on") instead of describing it ("What it did", "Take back", "How it came to this"), say "someone" and "automatically", and don't be cute. Check with `cargo test -p hub-wording`.
- Commit messages follow the same rules: say what changed, in the imperative, in one line.
