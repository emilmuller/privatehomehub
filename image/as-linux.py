#!/usr/bin/env python3
"""Makes our U-Boot look like Linux, so that another U-Boot can start it: as-linux.py <u-boot.bin> <result>

U-Boot has to be at exactly the address that it was made for, and Linux begins with a header. So the header says that
Linux continues 2 MiB later, and that is where U-Boot is. See Documentation/arch/arm64/booting.rst in the sources of Linux.
"""

import struct
import sys

GAP = 2 * 1024 * 1024
# What U-Boot uses behind itself before it has moved to the end of the memory.
ROOM = 2 * 1024 * 1024
# The kernel may be anywhere in the memory, and has pages of 4 KiB.
ANYWHERE = 0b1010

code = open(sys.argv[1], "rb").read()
jump = 0x14000000 | GAP // 4
header = struct.pack("<IIQQQQQQ4sI", jump, 0, 0, GAP + len(code) + ROOM, ANYWHERE, 0, 0, 0, b"ARM\x64", 0)
open(sys.argv[2], "wb").write(header.ljust(GAP, b"\0") + code)
