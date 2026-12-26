"""Makes the photographs in hub-extras out of the original ones, see LICENSES.md for where they come from.

    python3 prepare.py <folder with the originals> [name ...]

Every photograph becomes three files. `<name>.jpg` is what people see. `<name>-air.jpg` is only the sky, as if nothing
stood in front of it and, where there are stars, without them, so that the sky can move behind the rest. Where mist hangs
it is the whole photograph out of focus, because mist has the color of what is around it.
`<name>-parts.jpg` says in small what moves: red is air, green is water or leaves, and blue is lamps.
"""

import io
import sys
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageCms

WIDTH, AIR, PARTS = 3200, 1600, 800
EXTRAS = Path(__file__).parents[2] / "hub-extras" / "files"


def developed(file):
    """Reads a photograph, with the colors that its camera or its photographer meant."""
    photo = Image.open(file)
    profile = photo.info.get("icc_profile")
    if profile:
        meant = ImageCms.ImageCmsProfile(io.BytesIO(profile))
        photo = ImageCms.profileToProfile(photo, meant, ImageCms.createProfile("sRGB"), outputMode="RGB")
    return cv2.cvtColor(np.asarray(photo.convert("RGB")), cv2.COLOR_RGB2BGR)


def polygon(size, places):
    """White inside of the places, which are parts of the width and the height."""
    height, width = size
    mask = np.zeros(size, np.uint8)
    points = np.array([(x * width, y * height) for x, y in places], np.int32)
    cv2.fillPoly(mask, [points], 255)
    return mask


def corners(words):
    """Corners in the order in which they are written: how far to the right, and how far down."""
    numbers = [float(word) for word in words.split()]
    return list(zip(numbers[::2], numbers[1::2]))


def above(size, line, by):
    """White above of a line from the left to the right that is moved down by so much."""
    return polygon(size, [(0, 0), *((x, y + by) for x, y in corners(line)), (1, 0)])


def refined(small, sure, maybe):
    """Finds the exact edge of something: what is `sure` belongs to it, and what is not even `maybe` does not."""
    mask = np.full(sure.shape, cv2.GC_BGD, np.uint8)
    mask[maybe > 0] = cv2.GC_PR_FGD
    mask[sure > 0] = cv2.GC_FGD
    cv2.grabCut(small, mask, None, np.zeros((1, 65)), np.zeros((1, 65)), 4, cv2.GC_INIT_WITH_MASK)
    return np.where((mask == cv2.GC_FGD) | (mask == cv2.GC_PR_FGD), 255, 0).astype(np.uint8)


def places(size):
    """How far down and how far to the right every pixel is, from 0 to 1."""
    down, right = np.mgrid[0 : size[0], 0 : size[1]].astype(np.float32)
    return down / size[0], right / size[1]


def soft(mask, by):
    return cv2.GaussianBlur(mask, (0, 0), by)


def smaller(mask, by):
    return cv2.erode(mask, cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (2 * by + 1, 2 * by + 1)))


def far_from_edges(air):
    """Lets clouds stand still beside a tree or a mountain, because nobody knows what the sky behind it looks like.
    `picture.wgsl` moves them by almost a twentieth of the width to both sides."""
    reach = round(air.shape[1] * 0.05) + 14
    wide = cv2.getStructuringElement(cv2.MORPH_RECT, (2 * reach + 1, 27))
    return np.minimum(soft(cv2.erode(air, wide), 9), soft(smaller(air, 1), 1.2))


def filled(picture, known):
    """Goes on with the picture where it is not known, softly, from whatever is around."""
    known = (known > 0).astype(np.float32)[..., None]
    levels, picture = [], picture.astype(np.float32) * known
    while min(picture.shape[:2]) > 2:
        levels.append((picture, known))
        size = (picture.shape[1] // 2, picture.shape[0] // 2)
        picture = cv2.resize(picture, size, interpolation=cv2.INTER_AREA)
        known = cv2.resize(known, size, interpolation=cv2.INTER_AREA)[..., None]
    usual = levels[0][0].sum((0, 1)) / levels[0][1].sum()
    whole = np.where(known > 1e-3, picture / np.maximum(known, 1e-3), usual)
    for picture, known in reversed(levels):
        whole = cv2.resize(whole, (picture.shape[1], picture.shape[0]), interpolation=cv2.INTER_CUBIC)
        whole = picture + whole * (1 - known)
    return np.clip(whole, 0, 255).astype(np.uint8)


def northern_lights(small):
    size = small.shape[:2]
    ridge = """0 .625  .1 .63  .19 .585  .25 .565  .3 .615  .345 .67  .36 .695  .5 .69  .62 .68  .7 .64  .78 .575
        .83 .515  .9 .465  .96 .385  1 .32"""
    air = refined(small, above(size, ridge, -0.03), above(size, ridge, 0.02))
    # Clouds belong to the sky, but the peaks below them do not.
    closed = cv2.morphologyEx(air, cv2.MORPH_CLOSE, cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (41, 9)))
    air = np.where(above(size, ridge, -0.03) > 0, closed, air)
    water = polygon(size, [(0, 0.8), (0.3, 0.805), (0.66, 0.812), (0.72, 0.875), (0.79, 0.95), (0.83, 1), (0, 1)])
    return air, water, np.zeros(size, np.uint8)


def winter_forest(small):
    size = small.shape[:2]
    trees = """0 .56  .14 .56  .2 .59  .3 .62  .365 .63  .38 .55  .41 .54  .43 .62  .6 .62  .62 .57  .65 .555  .675 .6
        .69 .49  .705 .5  .72 .56  .74 .55  .76 .61  .84 .59  .85 .52  .89 .45  .9 .35  .93 .27  .96 .2  .99 .15  1 .15"""
    air = refined(small, above(size, trees, -0.015), above(size, trees, 0.05))
    # The valley behind the trees stands still.
    fade = np.clip((0.6 - np.linspace(0, 1, size[0])) / 0.06, 0, 1)[:, None]
    return (air * fade).astype(np.uint8), np.zeros(size, np.uint8), np.zeros(size, np.uint8)


def cherry_blossoms(small):
    size = small.shape[:2]
    y, x = places(size)
    # Twigs move, and the closer to the ground the less.
    leaves = np.clip((0.56 - y) / 0.4, 0, 1) * 255
    sun = np.exp(-(((x - 0.58) / 0.16) ** 2 + ((y - 0.25) / 0.22) ** 2)) * 255
    return np.zeros(size, np.uint8), leaves.astype(np.uint8), sun.astype(np.uint8)


def lofoten(small):
    size = small.shape[:2]
    ridge = """0 .05  .04 .1  .1 .14  .14 .1  .16 .11  .2 .24  .27 .345  .29 .315  .3 .33  .33 .31  .4 .33  .425 .325
        .45 .36  .51 .325  .52 .33  .56 .26  .6 .23  .65 .18  .68 .175  .7 .24  .74 .255  .77 .24  .8 .255  .82 .28
        .86 .3  .875 .345  .9 .33  .94 .28  .97 .26  1 .28"""
    air = refined(small, above(size, ridge, -0.02), above(size, ridge, 0.02))
    shore = """.27 .45  .45 .43  .62 .43  .7 .465  .695 .55  .68 .59  .6 .6  .595 .7  .52 .75  .45 .77  .35 .785  .26 .8
        .21 .76  .19 .7  .15 .7  .1 .73  .05 .7  .03 .63  0 .63  0 .565  .15 .55  .24 .52"""
    return air, smaller(polygon(size, corners(shore)), 3), np.zeros(size, np.uint8)


def beech_forest(small):
    size = small.shape[:2]
    y, x = places(size)
    # The mist hangs where it is bright between the trees.
    bright = soft(cv2.cvtColor(small, cv2.COLOR_BGR2GRAY), 26) / 255
    mist = np.clip((bright - 0.28) / 0.3, 0, 1) * np.clip((0.86 - y) / 0.25, 0, 1) * 255
    leaves = np.clip((0.95 - y) / 0.5, 0, 1) * 255
    return mist.astype(np.uint8), leaves.astype(np.uint8), np.zeros(size, np.uint8)


def snowy_church(small):
    size = small.shape[:2]
    y, x = places(size)
    # The mist hangs along the edge of the forest.
    along = 0.47 - 0.36 * x
    mist = np.exp(-(((y - along) / 0.15) ** 2)) * np.clip((0.86 - x) / 0.2, 0, 1) * 255
    blue, _, red = [part.astype(np.float32) for part in cv2.split(small)]
    lamps = np.where((red - blue > 70) & (red > 190), 255, 0).astype(np.uint8)
    return mist.astype(np.uint8), np.zeros(size, np.uint8), lamps


def udaipur(small):
    size = small.shape[:2]
    shore = "0 .505  .2 .495  .45 .488  .65 .472  .85 .465  1 .46"
    bright = cv2.cvtColor(small, cv2.COLOR_BGR2HSV)[..., 2]
    # A wall in the light of a lamp is bright too, but does not flicker.
    alone = cv2.morphologyEx(bright, cv2.MORPH_TOPHAT, cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (11, 11)))
    lamps = np.where((bright > 225) & (alone > 60) & (above(size, shore, -0.02) > 0), 255, 0).astype(np.uint8)
    return np.zeros(size, np.uint8), 255 - above(size, shore, 0), lamps


PHOTOS = {
    "northern-lights": northern_lights,
    "winter-forest": winter_forest,
    "cherry-blossoms": cherry_blossoms,
    "lofoten": lofoten,
    "beech-forest": beech_forest,
    "snowy-church": snowy_church,
    "udaipur": udaipur,
}
# Looks better with the church beside the words than behind them.
MIRRORED = {"snowy-church"}
STARRY = {"northern-lights"}
CLOUDY = {"winter-forest", "lofoten"}
MISTY = {"beech-forest", "snowy-church"}
QUALITY = {"cherry-blossoms": 80, "lofoten": 80, "beech-forest": 80}


def main(folder, names):
    for name in names or PHOTOS:
        photo = developed(Path(folder) / f"{name}.jpg")
        if name in MIRRORED:
            photo = photo[:, ::-1].copy()
        height, width = photo.shape[:2]
        fit = lambda to: cv2.resize(photo, (to, round(to * height / width)), interpolation=cv2.INTER_AREA)
        save = lambda end, picture, *options: cv2.imwrite(str(EXTRAS / name / f"{name}{end}.jpg"), picture, options)
        save("", fit(WIDTH), cv2.IMWRITE_JPEG_QUALITY, QUALITY.get(name, 86))

        air, gives, lamps = PHOTOS[name](fit(PARTS))
        if name in MISTY:
            save("-air", soft(fit(PARTS), 24), cv2.IMWRITE_JPEG_QUALITY, 90)
            air = soft(air, 6)
        elif air.max() > 0:
            sky = fit(AIR)
            # Whatever is close to an edge has something of what stands there in it, such as the tip of a branch.
            known = smaller(cv2.resize(air, sky.shape[1::-1], interpolation=cv2.INTER_NEAREST), 18)
            if name in STARRY:
                sky = soft(cv2.medianBlur(sky, 21), 3)
            save("-air", filled(sky, known), cv2.IMWRITE_JPEG_QUALITY, 88)
            air = far_from_edges(air) if name in CLOUDY else soft(smaller(air, 1), 1.2)
        parts = cv2.merge([soft(lamps, 2.5), soft(gives, 3), air])
        exact = (cv2.IMWRITE_JPEG_SAMPLING_FACTOR, cv2.IMWRITE_JPEG_SAMPLING_FACTOR_444)
        save("-parts", parts, cv2.IMWRITE_JPEG_QUALITY, 90, *exact)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
