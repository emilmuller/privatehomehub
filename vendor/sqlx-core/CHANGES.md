# What is different here

This is [sqlx-core](https://github.com/launchbadge/sqlx) 0.9.1 from crates.io, which sqlx is built on. It is licensed under MIT or Apache 2.0.

## A pool uses the last connection first

`src/pool/inner.rs`: the connections of a pool took turns, and even looking after one counted as using it. So whatever a rush had opened stayed in use, and no limit on how long a connection may be idle ever closed one. The only way out was a short life for all of them, and then a home where nothing happens opened more than one a second, with a process of PostgreSQL for each. A small computer notices that.

Now the connection that was used last is the first to be used again, and the others rest until they are idle for too long. Whoever looks after them takes out only what has to be closed.

## A connection can have a note

`src/pool/connection.rs`: `PoolConnection::set_note` writes down what somebody has set on a connection, and `note` reads it, also when the connection was in the pool in the meantime, unless `after_release` has looked after it. The hub tells each connection who uses it, which was half of all that it asked the database. Now it only does so when that is somebody else.

## A pool tries again soon while the database starts

`src/pool/inner.rs`: whoever wants a connection while PostgreSQL is away tries again and again, with pauses that got as long as three seconds. So after PostgreSQL had started, everything went on waiting. Now no pause is longer than 200 milliseconds.
