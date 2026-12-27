"""Makes the maps of the moon and of Mars out of the originals, see LICENSES.md.

    pip install rasterio opencv-python-headless
    python prepare.py <folder with the originals>

The originals are at https://asc-pds-services.s3.us-west-2.amazonaws.com/mosaic/ and take 13 GB.
"""

import sys
from pathlib import Path

import cv2
import numpy as np
import rasterio
from rasterio.enums import Resampling

WIDTH = 4096
EXTRAS = Path(__file__).parents[2] / "hub-extras" / "files"


def read(name, bands, width):
    with rasterio.open(Path(sys.argv[1]) / f"{name}.tif") as original:
        return original.read(bands, out_shape=(len(bands), width // 2, width), resampling=Resampling.average)


def write(name, picture, quality):
    cv2.imwrite(str(EXTRAS / name.split(".")[0].split("-")[0] / name), picture, [cv2.IMWRITE_JPEG_QUALITY, quality, cv2.IMWRITE_JPEG_OPTIMIZE, 1])


def slopes(name, metres, radius, strong):
    """How steep the ground is towards the east and the north, as square roots, because most of it is gentle."""
    latitude = (0.5 - (np.arange(WIDTH // 2) + 0.5) / (WIDTH // 2)) * np.pi
    step = radius * 2 * np.pi / WIDTH
    east = (np.roll(metres, -1, 1) - np.roll(metres, 1, 1)) / (2 * step * np.maximum(np.cos(latitude), 0.08)[:, None])
    north = np.zeros_like(metres)
    north[1:-1] = (metres[:-2] - metres[2:]) / (2 * step)
    for side, slope in (("east", east), ("north", north)):
        slope = np.clip(slope * strong, -1, 1)
        root = np.sign(slope) * np.sqrt(np.abs(slope))
        write(f"{name}-{side}.jpg", np.uint8(np.round((root * 0.5 + 0.5) * 255)), 74)


def whole(picture):
    """Fills the gaps between the strips that the camera took. They are black in places where nothing else is."""
    gaps = np.uint8(picture < np.minimum(cv2.medianBlur(picture, 31) * 0.4, 16))
    gaps = cv2.dilate(gaps, cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (5, 5)))
    return cv2.inpaint(picture, gaps, 5, cv2.INPAINT_TELEA)


mars = read("Mars_Viking_ClrMosaic_global_925m", [3, 2, 1], WIDTH)
write("mars.jpg", mars.transpose(1, 2, 0), 82)
height = read("Mars_MGS_MOLA_DEM_mosaic_global_463m", [1], WIDTH)[0].astype(np.float32)
slopes("mars", height, 3_396_190, 4.0)

moon = read("Lunar_Clementine_UVVIS_750nm_Global_Mosaic_118m_v2.1", [1], WIDTH)[0]
write("moon.jpg", whole(moon), 84)
# Kept in halves of a metre.
height = read("Lunar_LRO_LOLA_Global_LDEM_118m_Mar2014", [1], WIDTH)[0].astype(np.float32) * 0.5
slopes("moon", height, 1_737_400, 2.5)
