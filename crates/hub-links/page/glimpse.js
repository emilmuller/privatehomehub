// Draws the few bytes that say roughly how a photo looks, so that there is something to see before it has arrived.
// The format is ThumbHash, https://evanw.github.io/thumbhash.

import { toBytes } from "./seal.js";

/** The size of what is drawn on its longer side. It is only ever shown blurred. */
const SIZE = 32;

function read(hash) {
  const head = hash[0] | (hash[1] << 8) | (hash[2] << 16);
  const more = hash[3] | (hash[4] << 8);
  const isWide = more >> 15 === 1;
  const hasAlpha = head >> 23 === 1;
  const count = Math.max(3, more & 7);
  const [across, down] = isWide ? [hasAlpha ? 5 : 7, count] : [count, hasAlpha ? 5 : 7];
  let at = hasAlpha ? 12 : 10;

  function waves(nx, ny, scale) {
    const all = [];
    for (let y = 0; y < ny; y++) {
      for (let x = y ? 0 : 1; x * ny < nx * (ny - y); x++) {
        const four = (hash[at >> 1] >> ((at & 1) << 2)) & 15;
        at++;
        all.push({ x, y, by: (four / 7.5 - 1) * scale });
      }
    }
    return all;
  }

  const light = { base: (head & 63) / 63, waves: waves(across, down, ((head >> 18) & 31) / 31) };
  const p = { base: ((head >> 6) & 63) / 31.5 - 1, waves: waves(3, 3, (((more >> 3) & 63) / 63) * 1.25) };
  const q = { base: ((head >> 12) & 63) / 31.5 - 1, waves: waves(3, 3, (((more >> 9) & 63) / 63) * 1.25) };
  return { light, p, q, shape: across / down };
}

const value = ({ base, waves }, across, down) =>
  waves.reduce((sum, { x, y, by }) => sum + by * across[x] * down[y] * 2, base);

/** The pixels of a glimpse, with their width and height. */
export function pixels(bytes) {
  const { light, p, q, shape } = read(bytes);
  const width = Math.round(shape > 1 ? SIZE : SIZE * shape);
  const height = Math.round(shape > 1 ? SIZE / shape : SIZE);
  const rgba = new Uint8ClampedArray(width * height * 4);
  const wave = (at, of) => Array.from({ length: 7 }, (_, n) => Math.cos((Math.PI / of) * (at + 0.5) * n));
  const columns = Array.from({ length: width }, (_, x) => wave(x, width));
  for (let y = 0, at = 0; y < height; y++) {
    const down = wave(y, height);
    for (let x = 0; x < width; x++, at += 4) {
      const [l, pp, qq] = [value(light, columns[x], down), value(p, columns[x], down), value(q, columns[x], down)];
      const blue = l - (2 / 3) * pp;
      const red = (3 * l - blue + qq) / 2;
      rgba.set([255 * red, 255 * (red - qq), 255 * blue, 255], at);
    }
  }
  return { rgba, width, height };
}

/** The same as a picture for a style. Empty if there is nothing to draw. */
export function glimpse(text) {
  try {
    const { rgba, width, height } = pixels(toBytes(text));
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [width, height];
    canvas.getContext("2d").putImageData(new ImageData(rgba, width, height), 0, 0);
    return `url(${canvas.toDataURL()})`;
  } catch {
    return "";
  }
}
