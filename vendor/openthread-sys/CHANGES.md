# What is different here

This is [openthread-sys](https://github.com/esp-rs/openthread) 0.5.0 from crates.io, which brings [OpenThread](https://openthread.io) along and builds it. The crate is licensed under MIT or Apache 2.0, OpenThread under the BSD 3-Clause License (`openthread/LICENSE`), and Mbed TLS under Apache 2.0.

## Left out

`libs`, finished libraries for small processors, and those `openthread/tools` that aren't built for us.

## It builds for Windows

- `gen/builder.rs`: Mbed TLS included `windows.h`, which the headers in `gen/sysroot` don't have. OpenThread asks us for everything that an operating system does, so its code doesn't have to know that it is on Windows.
- `openthread/include/openthread/platform/toolchain.h` and the files in `openthread/src/core` that used `OT_TOOL_WEAK`: on Windows, the linker doesn't find a weak definition in a library. What the crate `openthread` doesn't define itself is now `OT_TOOL_FALLBACK`, which is an ordinary definition there. If a new version of the crate defines more of them, the linker says that something is defined twice, and that one becomes `OT_TOOL_WEAK` again.

## It says what it does

`gen/builder.rs`: `OT_LOG_LEVEL` is `INFO` instead of `NOTE`, so that a problem in the network can be found later. The hub only writes it down when somebody asks for that, with `openthread=debug`. There are no keys in it.
