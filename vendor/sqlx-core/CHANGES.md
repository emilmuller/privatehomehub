# What is different here

This is [sqlx-core](https://github.com/launchbadge/sqlx) 0.9.1 from crates.io, which sqlx is built on. It is licensed under MIT or Apache 2.0.

## A pool uses the last connection first

`src/pool/inner.rs`: the connections of a pool took turns, and even looking after one counted as using it. So whatever a rush had opened stayed in use, and no limit on how long a connection may be idle ever closed one. The only way out was a short life for all of them, and then a home where nothing happens opened more than one a second, with a process of PostgreSQL for each. A small computer notices that.

Now the connection that was used last is the first to be used again, and the others rest until they are idle for too long. Whoever looks after them takes out only what has to be closed.
