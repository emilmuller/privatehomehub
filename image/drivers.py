#!/usr/bin/env python3
"""Checks that Linux has a driver for every part of a board, and early enough to start from a card or a stick. Nobody sees
what is missing otherwise until the board doesn't start.

usage: drivers.py <device tree> <Linux> <folder of the modules> <list of files in the initrd> <driver>...

The drivers at the end are those that the description of the board doesn't name, because they belong to a part of a part.
"""

import gzip
import os
import re
import subprocess
import sys

# What Linux needs before it can read its own disk, by the folders of the drivers.
EARLY = {"bus", "clk", "gpio", "i2c", "mfd", "mmc", "phy", "pinctrl", "pmdomain", "regulator", "reset", "soc", "usb"}
# What a hub can't do without, by the beginning of the name in the description of the board.
NEEDED = ("ethernet@", "mmc@", "usb@", "watchdog@", "rtc@", "pmic@")


def nodes(tree):
    """Every part that is turned on, with the names it goes by."""
    text = subprocess.run(["dtc", "-q", "-I", "dtb", "-O", "dts", tree], capture_output=True, text=True, check=True).stdout
    stack = []
    for line in map(str.strip, text.splitlines()):
        if line.endswith("{"):
            stack.append({"name": line[:-1].split(":")[-1].strip(), "names": [], "on": True})
        elif line.startswith("};"):
            node = stack.pop()
            if node["names"] and node["on"] and all(above["on"] for above in stack):
                yield node["name"], node["names"]
        elif line.startswith("compatible ="):
            stack[-1]["names"] = re.split(r'\\0|", "', line.split('"', 1)[1].rsplit('"', 1)[0])
        elif line.startswith("status ="):
            stack[-1]["on"] = '"ok' in line


def main(tree, linux, modules, initrd, *others):
    def read(name):
        path = os.path.join(modules, name)
        with open(path, errors="replace") as file:
            return file.read().splitlines()

    def key(path):
        return os.path.basename(path).split(".ko")[0].replace("-", "_")

    # Such as `kernel/drivers/mmc/host/dw_mmc.ko.xz: kernel/drivers/mmc/core/mmc_core.ko.xz`.
    paths = [line.split(":")[0].split("/") for line in read("modules.dep")]
    folders = {key(path[-1]): path[2] for path in paths if path[1] == "drivers"}
    with open(initrd) as file:
        early = {key(line.strip()) for line in file if ".ko" in line}
    drivers = {}
    for line in read("modules.alias"):
        _, alias, module = line.split(None, 2)
        # Such as `of:N*T*Crockchip,rk3568-dwcmshcC*`.
        if alias.startswith("of:") and "C" in alias:
            drivers.setdefault(alias.split("C", 1)[1].removesuffix("C*").rstrip("*"), set()).add(module.replace("-", "_"))
    # The names of the parts that it always has a driver for are just somewhere in it.
    with open(linux, "rb") as file:
        linux = file.read()
    if linux[4:8] == b"zimg":
        # It unpacks itself, see drivers/firmware/efi/libstub/zboot-header.S.
        start, size = (int.from_bytes(linux[at : at + 4], "little") for at in (8, 12))
        linux = gzip.decompress(linux[start : start + size])
    if b"arm,armv8-timer\0" not in linux:
        sys.exit("This isn't a Linux that says which drivers it has")
    wrong = []
    for name, names in nodes(tree):
        found = {module for one in names for module in drivers.get(one, ())}
        late = {module for module in found if folders.get(module) in EARLY and module not in early}
        if any(one.encode() + b"\0" in linux for one in names):
            says = "always there"
        elif not found:
            says = "no driver"
            if name.startswith(NEEDED):
                wrong.append(f"{name} has no driver")
        else:
            says = ", ".join(f"{module} ({'late' if module in late else 'ok'})" for module in sorted(found))
            # One of several is enough, and which one only the board itself shows.
            if late == found:
                wrong.append(f"{name} needs {' or '.join(sorted(found))}, which isn't in the initrd")
        print(f"{name:32} {names[0]:40} {says}")
    builtin = {key(path) for path in read("modules.builtin")}
    for one in others:
        says = "always there" if key(one) in builtin else "ok" if key(one) in early else "no driver"
        if says == "no driver":
            wrong.append(f"{one} isn't in the initrd")
        print(f"{'':32} {one:40} {says}")
    for one in wrong:
        print(f"This board wouldn't work: {one}", file=sys.stderr)
    return 1 if wrong else 0


if __name__ == "__main__":
    if len(sys.argv) < 5:
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
