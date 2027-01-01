# What is different here

This is [openthread-sys](https://github.com/esp-rs/openthread) 0.5.0 from crates.io, which brings [OpenThread](https://openthread.io) along and builds it. The crate is licensed under MIT or Apache 2.0, OpenThread under the BSD 3-Clause License (`openthread/LICENSE`), and Mbed TLS under Apache 2.0.

## Left out

`libs`, finished libraries for small processors, and those `openthread/tools` that aren't built for us.

## It builds for Windows

- `gen/builder.rs`: Mbed TLS included `windows.h`, which the headers in `gen/sysroot` don't have. OpenThread asks us for everything that an operating system does, so its code doesn't have to know that it is on Windows.
- `openthread/include/openthread/platform/toolchain.h` and the files in `openthread/src/core` that used `OT_TOOL_WEAK`: on Windows, the linker doesn't find a weak definition in a library. What the crate `openthread` doesn't define itself is now `OT_TOOL_FALLBACK`, which is an ordinary definition there. If a new version of the crate defines more of them, the linker says that something is defined twice, and that one becomes `OT_TOOL_WEAK` again.

## It says what it does

`gen/builder.rs`: `OT_LOG_LEVEL` is `INFO` instead of `NOTE`, so that a problem in the network can be found later. The hub only writes it down when somebody asks for that, with `openthread=debug`. There are no keys in it.

## It hears all neighbors after a restart

`openthread/src/core/thread/mle.cpp`, `mle.hpp` and `mle_ftd.cpp` (`PrevRoleRestorer::IsAnswer`): a router that was away asks its neighbors whether it still has its place. OpenThread took the first answer and refused all others, because it has its place back then. Until such a neighbor spoke up by itself, which took up to half a minute, the radio threw away everything that it sent. So its answers, and those of the devices behind it, were lost. Now every answer to the question counts that comes in the next two seconds.

## It looks for missing devices more often

`gen/builder.rs`: a node that wants to send something to a device asks the whole network where it is. When nobody knows, OpenThread waits 15 seconds until it may ask again, then 30, 60 and 120, and drops every message to that device meanwhile. So a device that was without power or has changed its router could be out of reach for two more minutes, although it was there. It is 5 to 20 seconds now (`OPENTHREAD_CONFIG_TMF_ADDRESS_QUERY_INITIAL_RETRY_DELAY` and `OPENTHREAD_CONFIG_TMF_ADDRESS_QUERY_MAX_RETRY_DELAY`). In OpenThread's simulator, a battery device that came back after 125 seconds was reached 28 seconds later instead of 125. A home has few enough devices for that.
