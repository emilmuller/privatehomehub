# Private Home Hub

- [docs/architecture.md](docs/architecture.md) explains how the parts fit together and where a new feature goes.
- [docs/wording.md](docs/wording.md) has the rules for every text somebody reads: labels, buttons, errors, notifications, prompts and release notes. Read it before you write any. The short version: use the established term ("Query", "Undo", "Version history", "Turn on") instead of describing it ("What it did", "Take back", "How it came to this"), say "someone" and "automatically", and don't be cute. Check with `cargo test -p hub-wording`.
- Commit messages follow the same rules: say what changed, in the imperative, in one line.
- GitHub builds and tests main after every push, on Linux and Windows. Before you push, test only the crates you changed. Before your next push, and when your work is done, run `python scripts/main.py`: it says what is broken on main and which changes came before it. If one of them is yours, fix it before anything else.
