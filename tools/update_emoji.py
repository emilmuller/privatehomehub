#!/usr/bin/env python3
"""Makes crates/hub-emoji/data. Run it again for a newer version of what is in there:

    npm pack @iconify-json/fluent-emoji-flat @iconify-json/circle-flags cldr-annotations-full \
        cldr-annotations-derived-full
    # unpack each into a folder of its own, then
    python3 tools/update_emoji.py <fluent-emoji-flat>/package <circle-flags>/package <cldr-annotations-full>/package \
        <cldr-annotations-derived-full>/package

Needs the program zstd.
"""

import json
import pathlib
import re
import subprocess
import sys

LANGUAGES = """af ar az bg bn ca cs cy da de el en en-001 es et eu fa fi fil fr ga he hi hr hu hy id is it ja ka kk ko lt
lv mk mn ms nl no pl pt pt-PT ro ru sk sl sq sr sv sw ta te th tr uk ur vi zh zh-Hant""".split()

HERE = pathlib.Path(__file__).parent.parent / "crates/hub-emoji/data"


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def plain(emoji):
    """Without the mark that asks for a picture in color, which some write and others do not."""
    return emoji.replace("\ufe0f", "")


def write(name, lines):
    path = HERE / name
    path.write_text("\n".join(lines), encoding="utf-8")
    subprocess.run(["zstd", "-19", "--ultra", "-22", "--rm", "-q", "-f", str(path)], check=True)


def pictures(fluent, flags):
    icons, chars = read(fluent / "icons.json"), read(fluent / "chars.json")
    lines = {}
    for code, name in chars.items():
        emoji = plain("".join(chr(int(part, 16)) for part in code.split("-")))
        # Hands and people come in one color, the one that is nobody's.
        if name in icons["icons"] and not re.search("[\U0001f3fb-\U0001f3ff]", emoji):
            lines[emoji] = f"{emoji}\t32\t{icons['icons'][name]['body']}"
    for name, icon in read(flags / "icons.json")["icons"].items():
        parts = name.split("-")
        if len(name) == 2:
            emoji = "".join(chr(0x1F1E6 + ord(letter) - ord("a")) for letter in name)
        elif parts[0] in ("gb",) and len(parts) == 2 and parts[1] in ("eng", "sct", "wls"):
            emoji = "\U0001f3f4" + "".join(chr(0xE0000 + ord(letter)) for letter in "gb" + parts[1]) + "\U000e007f"
        else:
            continue
        lines[emoji] = f"{emoji}\t512\t{icon['body']}"
    assert not any("\n" in line for line in lines.values())
    write("pictures.txt", lines.values())


def words(cldr, derived):
    for language in LANGUAGES:
        found = read(cldr / "annotations" / language / "annotations.json")["annotations"]["annotations"]
        lines = []
        for emoji, about in found.items():
            name = about.get("tts", [""])[0]
            lines.append("\t".join([plain(emoji), name, *about.get("default", [])]))
        # Names of flags are put together, such as "flag: Norway". Only the country is what people look for.
        found = read(derived / "annotationsDerived" / language / "annotations.json")["annotationsDerived"]["annotations"]
        for emoji, about in found.items():
            if re.match("[\U0001f1e6-\U0001f1ff]|\U0001f3f4\U000e0067", emoji) and "tts" in about:
                whole = about["tts"][0]
                country = re.split("[:：] ?", whole)[-1].strip()
                lines.append("\t".join([plain(emoji), country, whole, *about.get("default", [])]))
        write(f"words/{language}.txt", lines)


if __name__ == "__main__":
    fluent, flags, cldr, derived = map(pathlib.Path, sys.argv[1:])
    (HERE / "words").mkdir(exist_ok=True)
    pictures(fluent, flags)
    words(cldr, derived)
