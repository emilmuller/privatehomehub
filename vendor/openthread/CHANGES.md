# What is different here

This is [openthread](https://github.com/esp-rs/openthread) 0.5.0 from crates.io, which runs OpenThread in Rust. It is licensed under MIT or Apache 2.0.

## A node can come back after a restart

`src/lib.rs`, `process_radio_config`: every node counts its messages, and the others ignore one whose count is lower than before, because somebody could be repeating what they have overheard. So OpenThread remembers its count over a restart and tells it to the radio. The crate told it before the keys, and radios such as those from Silicon Labs start at zero when they get keys. Such a node joined, but nobody read what it said from then on. Now the radio gets the count again after the keys, if its own is lower.
