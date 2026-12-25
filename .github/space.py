"""Says which crates take how much of a program for Windows, from the map that the linker writes."""
import collections, os, re, sys

exe, path = sys.argv[1:]
STD = set("core alloc std hashbrown tokio futures_util futures_core futures_channel serde serde_json serde_core anyhow tracing tracing_core tracing_subscriber smallvec indexmap once_cell parking_lot lock_api async_task bytes itertools either rayon rayon_core bitflags thiserror slotmap slab arrayvec crossbeam_epoch crossbeam_channel flume async_channel event_listener pin_project_lite tokio_util memchr foldhash rustc_hash equivalent phf bytemuck n0_future tower tower_service typenum generic_array hybrid_array digest crypto_common subtle zeroize".split())
root = re.compile(r"Cs[0-9a-zA-Z]*_(\d+)_?([A-Za-z_][A-Za-z0-9_]*)")
symbols, sections = [], {}
for line in open(path, errors="replace"):
    if match := re.match(r"\s*([0-9a-f]{4}):([0-9a-f]{8})\s+([0-9a-f]+)H\s+(\S+)", line):
        sections[(int(match[1], 16), int(match[2], 16))] = (int(match[3], 16), match[4])
    elif match := re.match(r"\s*([0-9a-f]{4}):([0-9a-f]{8})\s+(\S+)\s+[0-9a-f]{16}", line):
        symbols.append((int(match[1], 16), int(match[2], 16), match[3]))
print("size", os.path.getsize(exe), "symbols", len(symbols))
for place, (size, name) in sorted(sections.items()):
    if size > 100_000:
        print(f"section {place[0]} {name} {size / 1e6:.1f} MB")
symbols = sorted(set(symbols))
code, copies, cleaning = collections.Counter(), collections.Counter(), 0
for (section, start, name), (other, end, _) in zip(symbols, symbols[1:]):
    if section != 1 or other != section:
        continue
    size = end - start
    if "dtor$" in name or "catch$" in name or "cleanup" in name:
        cleaning += size
    crates = [crate[: int(length)] for length, crate in root.findall(name)]
    crate = next((crate for crate in crates if crate not in STD), None)
    crate = crate or ("std:" + crates[0] if crates else "C:" + re.split(r"[_0-9.]", name.lstrip("_?"))[0][:12])
    code[crate] += size
    copies[crate] += 1
print(f"code {sum(code.values()) / 1e6:.1f} MB, of that cleaning up after a panic {cleaning / 1e6:.1f} MB")
for crate, size in code.most_common(260):
    print(f"SPACE {size / 1e6:.2f} {crate} {copies[crate]}")
