"""Makes sites.bin again: the websites with pornography or gambling, for `hub-adult-sites`.

Run it from time to time, because new ones come up every day: python3 make.py
"""

import hashlib
import pathlib
import urllib.request

LISTS = "https://raw.githubusercontent.com/StevenBlack/hosts/master/alternates/{}/hosts"
# So many bytes of each hash are enough. One other website out of ten million would be taken for one of these.
LENGTH = 5
# Should somebody ever put these on a list: most of what is there is for everybody.
FOR_EVERYBODY = {"itch.io", "tumblr.com", "reddit.com", "blogspot.com", "wordpress.com", "angelfire.com"}


def names(text):
    for line in text.splitlines():
        parts = line.split("#")[0].split()
        if len(parts) == 2 and parts[0] == "0.0.0.0" and "." in parts[1]:
            yield parts[1].lower().strip(".").removeprefix("www.")


def above(name):
    parts = name.split(".")
    return (".".join(parts[at:]) for at in range(1, len(parts) - 1))


def main():
    found = set()
    for kind in ["porn-only", "gambling-only"]:
        with urllib.request.urlopen(LISTS.format(kind)) as answer:
            found.update(names(answer.read().decode()))
    found -= FOR_EVERYBODY
    # Everything below a website counts with it.
    sites = {name for name in found if not any(site in found for site in above(name))}
    hashes = sorted(hashlib.sha256(name.encode()).digest()[:LENGTH] for name in sites)
    pathlib.Path(__file__).with_name("sites.bin").write_bytes(b"".join(hashes))
    print(f"{len(sites)} websites")


main()
