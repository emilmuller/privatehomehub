# What is different here

This is [rs-matter](https://github.com/project-chip/rs-matter) 0.5.1 (commit `55c1a9059`), which speaks Matter. It is made of 21 crates, licensed under Apache 2.0, and each has its `LICENSE`. They are the packages from crates.io, whose checksums were compared.

It is a copy so that whatever doesn't work can be fixed here at once. Each fix gets a section below that says what was wrong and which files it changes. A fix that helps others is worth sending to the project as well.

## The crates find each other in this folder

Each `Cargo.toml` has a `path` for the other crates of rs-matter. The `Cargo.toml` of this folder makes them a workspace of their own, so `cargo test` in here runs their tests. Many of these need a network with IPv6.

## Connecting to a device works if a message gets lost

A controller connects with three messages, and the last one is `Sigma3`. If no answer comes, it is sent again. The code built it anew each time, with a key that depends on everything said so far. The second time, that had the first `Sigma3` in it already, so the key was a wrong one and the device refused with `InvalidParameter`. In a Thread network with devices that sleep, this happened to every third connection. The key is now computed once.

A device that says that it is busy is now told apart from one that refuses.

Changed: `rs-matter-sc/src/case/casep.rs`, `rs-matter-sc/src/case/initiator.rs`.

## Adding a device goes on after a wrong code

A controller and a new device prove to each other that both know the code. When the controller found out that the code was wrong, it said nothing, and the device waited for the next message for a minute and refused everybody else until then. The controller now says so (`InvalidParameter`), and the device ends an attempt that was interrupted.

A device that says that it is busy is now told apart from one that has another code.

Changed: `rs-matter-sc/src/pase/initiator.rs`, `rs-matter-sc/src/pase/responder.rs`.

## Sessions can begin with another number than 1

After a restart, devices go on for a while in the sessions that they had before. The new ones got the same numbers again, from 1, so such a message was taken for one of a new session, and the log said `InvalidData` because it couldn't be opened. Whoever uses this can now say with `Sessions::count_from` where to begin.

Changed: `rs-matter-transport/src/session.rs`.

## A device that misses one message doesn't have to prove again who it is

When a conversation was given up while its last message was still being sent again, the whole session was closed, and both sides had to prove anew who they are. A device that sleeps takes half a minute for that. A conversation that this side began in a session with certificates now ends alone, and whoever began it decides whether the session goes on.

Changed: `rs-matter-transport/src/lib.rs`.

## Whoever connects hears when the device has begun to answer

`CaseInitiator::perform_telling` says when the device takes part in the handshake. From then on it refuses every other attempt as busy, so waiting for this one is better than beginning another.

Changed: `rs-matter-sc/src/case/initiator.rs`.

## Sessions can be resumed with more than 16 devices

With `case-resumption`, 16 sessions at most were remembered, which is right for a device but not for a controller. With `max-sessions-64` there is now one for each session.

Changed: `rs-matter-sc/src/case/resumption.rs`.

## A conversation can limit how long it waits for an answer

Sending is over when the other side has confirmed the message, and then the code waited for the answer for as long as the caller let it. A device that sleeps may need minutes to confirm, but its answer comes within seconds or not at all: it gives up when nobody confirms it. With `Exchange::answers_within`, the time for the answer begins when the message is confirmed, and ends with `RxTimeout`.

Changed: `rs-matter-transport/src/exchange.rs`.

## A busy device is no error in the log

After a restart, many devices are asked at once, and some say that they're busy. They are asked again a moment later, so nobody has to read about it.

Changed: `rs-matter-sc/src/case/initiator.rs`.

## A session can go on after a restart

`Sessions::keep` returns what is needed for that, and `Sessions::go_on` takes it: the keys, the numbers of both sides, and the counters in both directions. The device doesn't notice anything. That's only safe if nobody sends anything between the two, and if each is used once, because no two messages with the same key may ever have the same counter.

Changed: `rs-matter-transport/src/session.rs`, `rs-matter-transport/src/dedup.rs`.
