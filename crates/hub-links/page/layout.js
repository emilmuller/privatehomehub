// Where the photos of a gallery go: in rows of the same width, each photo in its own shape.

/** A panorama or a long screenshot would leave no room for the others. It is cut off in the gallery, and whole when open. */
const NARROWEST = 0.55;
const WIDEST = 2.6;

export const shapeOf = ({ width, height }) =>
  width && height ? Math.min(Math.max(width / height, NARROWEST), WIDEST) : 1;

/**
 * Lays out photos with these shapes, which are widths divided by heights, for rows about `high` pixels high.
 * Returns the rows with their photos, and how high everything is together.
 */
export function layOut(shapes, wide, high, gap) {
  const rows = [];
  let top = 0;
  let from = 0;
  let sum = 0;
  const heightOf = (count, sum) => (wide - gap * (count - 1)) / sum;

  function close(to, height) {
    let left = 0;
    const tiles = shapes.slice(from, to).map((shape, at) => {
      const tile = { index: from + at, left, width: shape * height };
      left += tile.width + gap;
      return tile;
    });
    rows.push({ top, height, tiles });
    top += height + gap;
    [from, sum] = [to, 0];
  }

  shapes.forEach((shape, at) => {
    const count = at - from;
    const [without, within] = [count ? heightOf(count, sum) : Infinity, heightOf(count + 1, sum + shape)];
    // One more makes the row lower than it should be. It ends before or after this one, whichever is closer.
    if (within < high && without / high < high / within) {
      close(at, without);
      sum = shape;
    } else if (within < high) {
      close(at + 1, within);
    } else {
      sum += shape;
    }
  });
  // The last row stays as high as the others, unless it is nearly full.
  if (from < shapes.length) {
    const full = heightOf(shapes.length - from, sum);
    close(shapes.length, full < high * 1.35 ? full : high);
  }
  return { rows, height: Math.max(0, top - gap) };
}

/** The rows that lie between these heights. */
export function between(rows, from, to) {
  const first = (is) => {
    let [low, high] = [0, rows.length];
    while (low < high) {
      const middle = (low + high) >> 1;
      if (is(rows[middle])) high = middle;
      else low = middle + 1;
    }
    return low;
  };
  return rows.slice(first((row) => row.top + row.height > from), first((row) => row.top >= to));
}
