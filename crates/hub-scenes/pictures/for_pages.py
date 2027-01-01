"""Makes the pictures of the scenes for the web app, which has none that move.

    cargo run --release -p hub-scenes --example small -- <folder>
    pip install pillow
    python for_pages.py <folder>
"""

import sys
from pathlib import Path

from PIL import Image

INTO = Path(__file__).parent / "scenes"
# The same as in `src/small.rs`. A picture with fewer pixels is seen at the size of those, so it needs more care.
WIDTHS = {3840: 62, 1920: 70}

INTO.mkdir(exist_ok=True)
for file in sorted(Path(sys.argv[1]).glob("*.png")):
    with Image.open(file) as picture:
        for width, quality in WIDTHS.items():
            sized = picture.convert("RGB").resize((width, width * 9 // 16), Image.Resampling.LANCZOS)
            into = INTO / f"{file.stem}-{width}.avif"
            sized.save(into, quality=quality, speed=3)
            print(into.name, into.stat().st_size // 1024, "KB")
