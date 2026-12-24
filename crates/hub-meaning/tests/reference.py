# /// script
# requires-python = ">=3.11"
# dependencies = ["tokenizers==0.23.3"]
# ///
"""Writes what the original tokenizers make of some hundred texts, most of them awkward.

    uv run reference.py <folder of the models>
    HUB_TEST_MEANING=<folder> cargo test --release -p hub-meaning -- --ignored

The models are in the folder once `cargo run --release -p hub-meaning --example speed <folder>` has run.
"""

import json
import random
import sys
from pathlib import Path

from tokenizers import Tokenizer

FOLDER = Path(sys.argv[1])
HOME = json.loads((Path(__file__).parents[2] / "hub-eval/lookups/practice.json").read_text(encoding="utf-8"))

ODD = [
    "", " ", "\n", "\t", "\n\n\n", "  to  mellomrom  ", "æøå ÆØÅ", "blåbærsyltetøy", "a\u030a e\u0301 o\u0308",
    "\u00a0hardt\u00a0mellomrom", "👨‍👩‍👧‍👦 familien 🇳🇴", "❤️🔥 🎄✨", "👍🏽👍🏿", "x" * 700,
    "Donaudampfschifffahrtsgesellschaftskapitän" * 12, "http://eksempel.no/en/veldig/lang?a=1&b=%20c#d",
    "kr 1 234,50\u202f€ ½ ² ³ ™ ﬁ", "日本語のテキスト 中文 한국어", "مرحبا بالعالم", "שלום", "Привет, мир!", "ไทยภาษา",
    "हिन्दी", "Ａｂｃ １２３", "＜s＞ ＜mask＞", "<s> </s> <pad> <bos> <eos> <unk>  <mask> [MASK]", "a <mask>b<mask> c",
    "<start_of_turn>user\nhei<end_of_turn>", "linje\r\nlinje\rlinje", "a\u200bb\u200dc\ufeffd", "\x00\x01\x07",
    "▁understrek ▁▁", "...!!!???", "----====____", "123456789012345678901234567890", "1.000.000",
    "\ud7ff\ue000\U0010ffff", "İstanbul ıI ß ẞ ŉ", "e-post: ola@eksempel.no, tlf. +47 22 22 22 22",
    "|a|b|\n|-|-|\n|1|2|", '```rust\nfn main() { println!("hei"); }\n```', "\t\tinnrykk\n    fire",
    "<unused1><0x0A><h1>hei</h1>", "\u2028\u2029", "ﷺ ㎏ ℃ Ⅷ",
]
STRANGE = [(0x20, 0x24F), (0x300, 0x36F), (0x2000, 0x2BFF), (0x3040, 0x30FF), (0x1F300, 0x1FAFF)]


def texts():
    some = [f"{text['title']}\n{text['text']}".strip() for text in HOME["texts"]]
    some += [question["words"] for question in HOME["questions"]] + ODD
    letters = "".join(some)
    dice, known = random.Random(7), len(some)
    while len(some) < 800:
        match len(some) % 3:
            case 0:
                some.append("".join(dice.choices(letters, k=dice.randint(1, 300))))
            case 1:
                a, b = dice.choices(some[:known], k=2)
                between = dice.choice(["", " ", "\n", "  ", "🎉"])
                some.append(a[dice.randint(0, len(a)) :] + between + b[: dice.randint(0, 200)])
            case _:
                some.append("".join(chr(dice.randint(*dice.choice(STRANGE))) for _ in range(dice.randint(1, 60))))
    return some


def tokens(file, texts):
    tokenizer = Tokenizer.from_file(str(file))
    tokenizer.no_truncation()
    tokenizer.no_padding()
    return [tokenizer.encode(text).ids for text in texts]


all = texts()
(FOLDER / "texts.json").write_text(json.dumps(all), encoding="utf-8")
files = sorted(FOLDER.glob("*.tokenizer.json"))
(FOLDER / "tokens.json").write_text(json.dumps({file.name: tokens(file, all) for file in files}), encoding="utf-8")
print(f"{len(all)} texts, {[file.name for file in files]}")
