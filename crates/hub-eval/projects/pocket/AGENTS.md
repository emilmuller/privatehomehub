# Working on this

- Whatever people read is in `src/texts.rs`, in English and in Norwegian. Never write such words anywhere else.
- Money is whole øre in an `i64`. Never use floating point numbers for it, not even in between.
- No dependencies.
- `CHANGES.md` has one line for every change that people notice, the newest first.
- `cargo test` has to pass, and so does `cargo clippy --all-targets -- -D warnings`.
