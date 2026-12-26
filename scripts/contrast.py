#!/usr/bin/env python3
"""Finds the text and icons of the app that are hard to see.

    HUB_TEXTS=/tmp/texts cargo desktop        the folder has to exist
    scripts/contrast.py /tmp/texts/4294967297.tsv window.png

While HUB_TEXTS is set, each window writes down what it shows and in which color whenever all of it is drawn anew, such as
when its size changes. This compares that with a picture of the window, taken right after. Needs numpy and Pillow.
"""
import argparse

import numpy as np
from PIL import Image

# How far a pixel may be from the color of a text and still belong to it. The edges of letters are softened.
NEAR = 0.22
# What docs/reading.md asks for is stricter for some text. Below these, WCAG calls it too little.
LEAST_TEXT = 4.5
LEAST_ICON = 3.0


def luminance(color):
    linear = np.where(color <= 0.04045, color / 12.92, ((color + 0.055) / 1.055) ** 2.4)
    return float(linear @ np.array([0.2126, 0.7152, 0.0722]))


def contrast(one, other):
    low, high = sorted((luminance(one), luminance(other)))
    return (high + 0.05) / (low + 0.05)


def ground_of(pixels, ink):
    """The color that most of the pixels around the letters have."""
    around = pixels[np.abs(pixels - ink).max(1) > NEAR]
    if len(around) < 0.12 * len(pixels):
        around = pixels
    steps = (around * 24).round().astype(int) @ np.array([10000, 100, 1])
    kinds, counts = np.unique(steps, return_counts=True)
    if counts.max() > 0.3 * len(around):
        return around[steps == kinds[counts.argmax()]].mean(0)
    return np.median(around, axis=0)


def in_hex(color):
    return "#%02x%02x%02x" % tuple(int(value * 255) for value in color)


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("texts", help="what the window wrote down")
    options.add_argument("picture", help="a picture of the window without its frame, pixel for pixel")
    options.add_argument("--least", type=float, default=LEAST_TEXT, help="the contrast that text should have")
    options.add_argument("--after", default="", help="leave out what was drawn before this text, such as a page behind a photo")
    options.add_argument("--most", type=int, default=20, help="how many lines to show")
    options = options.parse_args()

    picture = np.asarray(Image.open(options.picture).convert("RGB"))
    height, width = picture.shape[:2]
    with open(options.texts, encoding="utf-8") as file:
        rows = [line.rstrip("\n").split("\t", 9) for line in file if line.strip()]
    if options.after:
        rows = rows[next(at for at, row in enumerate(rows) if row[9].startswith(options.after)):]

    looked_at, covered, weak = 0, 0, []
    for kind, *numbers, what in rows:
        left, top, right, bottom = (max(0, int(number)) for number in numbers[:4])
        right, bottom = min(right, width), min(bottom, height)
        *color, alpha = (float(number) for number in numbers[4:])
        if alpha < 0.02 or right - left < 3 or bottom - top < 3:
            continue
        looked_at += 1
        pixels = picture[top:bottom, left:right].reshape(-1, 3) / 255
        ground = ground_of(pixels, np.array(color))
        ink = np.array(color) * alpha + ground * (1 - alpha)
        if np.abs(pixels - ink).max(1).min() > 0.16:
            covered += 1
            continue
        seen = contrast(ink, ground)
        if seen < (options.least if kind == "text" else LEAST_ICON):
            weak.append((seen, f"{seen:5.2f}  {in_hex(ink)} on {in_hex(ground)}  {left},{top}  {what[:70]}"))

    print(f"{looked_at} looked at, {covered} covered by something else, {len(weak)} with too little contrast")
    for _, line in sorted(weak)[: options.most]:
        print(line)


main()
