# What is different here

This is [rs-matter](https://github.com/project-chip/rs-matter) 0.5.1 (commit `55c1a9059`), which speaks Matter. It is made of 21 crates, licensed under Apache 2.0, and each has its `LICENSE`. They are the packages from crates.io, whose checksums were compared.

It is a copy so that whatever doesn't work can be fixed here at once. Each fix gets a section below that says what was wrong and which files it changes. A fix that helps others is worth sending to the project as well.

## The crates find each other in this folder

Each `Cargo.toml` has a `path` for the other crates of rs-matter. The `Cargo.toml` of this folder makes them a workspace of their own, so `cargo test` in here runs their tests. Many of these need a network with IPv6.

## Connecting to a device works if a message gets lost

A controller connects with three messages, and the last one is `Sigma3`. If no answer comes, it is sent again. The code built it anew each time, with a key that depends on everything said so far. The second time, that had the first `Sigma3` in it already, so the key was a wrong one and the device refused with `InvalidParameter`. In a Thread network with devices that sleep, this happened to every third connection. The key is now computed once.

A device that says that it is busy is now told apart from one that refuses.

Changed: `rs-matter-sc/src/case/casep.rs`, `rs-matter-sc/src/case/initiator.rs`.
