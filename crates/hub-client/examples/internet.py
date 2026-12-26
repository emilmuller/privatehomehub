"""A pretend internet: carries packets between network namespaces, as slowly and badly as wanted.

internet.py <delay in ms, one way> <Mbit/s of every line> <packets lost in %> <namespace>=<address> ...

Every namespace gets a device called `wan`. Needs root. The kernel could do this with netem, if every kernel had that.
"""

import fcntl, heapq, os, random, struct, subprocess, sys, select, time

delay, rate, loss = float(sys.argv[1]) / 1000, float(sys.argv[2]) * 1e6 / 8, float(sys.argv[3]) / 100
# As much as a line keeps waiting before it drops something.
LONGEST = 0.1

lines, by_address = {}, {}
for argument in sys.argv[4:]:
    namespace, address = argument.split("=")
    own, there = os.open("/proc/self/ns/net", os.O_RDONLY), os.open(f"/run/netns/{namespace}", os.O_RDONLY)
    os.setns(there, os.CLONE_NEWNET)
    device = os.open("/dev/net/tun", os.O_RDWR | os.O_NONBLOCK)
    fcntl.ioctl(device, 0x400454CA, struct.pack("16sH", b"wan", 0x0001 | 0x1000))  # TUNSETIFF, IFF_TUN | IFF_NO_PI
    for command in (f"addr add {address}/24 dev wan", "link set wan mtu 1500 txqueuelen 1000 up"):
        subprocess.run(["ip", *command.split()], check=True)
    os.setns(own, os.CLONE_NEWNET)
    lines[device] = {"free up": 0.0, "free down": 0.0}
    by_address[bytes(int(part) for part in address.split("."))] = device
print("the internet is there", flush=True)

poll = select.epoll()
for device in lines:
    poll.register(device, select.EPOLLIN)
waiting, number = [], 0


def through(line, way, size, now):
    """When a packet has passed a line. Nothing if too many are waiting there."""
    begin = max(now, line[way])
    if begin - now > LONGEST:
        return None
    line[way] = begin + size / rate
    return line[way]


while True:
    timeout = max(0, waiting[0][0] - time.monotonic()) if waiting else 1
    for device, _ in poll.poll(timeout):
        try:
            for _ in range(64):
                packet = os.read(device, 65536)
                to = by_address.get(packet[16:20]) if packet[0] >> 4 == 4 else None
                if to is None or random.random() < loss:
                    continue
                now = time.monotonic()
                there = through(lines[device], "free up", len(packet), now)
                there = there and through(lines[to], "free down", len(packet), there)
                if there:
                    number += 1
                    heapq.heappush(waiting, (there + delay, number, to, packet))
        except BlockingIOError:
            pass
    now = time.monotonic()
    while waiting and waiting[0][0] <= now:
        _, _, to, packet = heapq.heappop(waiting)
        try:
            os.write(to, packet)
        except OSError:
            pass
