// Where the photos of a gallery go: in rows of the same width, each photo in its own shape.

/** A panorama or a long screenshot would leave no room for the others. It is cut off in the gallery, and whole when open. */
const NARROWEST = 0.55;
const WIDEST = 2.6;

export const shapeOf = ({ width, height }) =>
  width && height ? Math.min(Math.max(width / height, NARROWEST), WIDEST) : 1;

/** Rows are never lower than this part of what they should be, so there is an end to how many photos go into one. */
const LOWEST = 0.5;
/** How bad it is that the last row ends before the others, compared with rows that are too high or too low. */
const HOLE = 0.3;

/**
 * Lays out photos with these shapes, which are widths divided by heights, for rows about `high` pixels high.
 * Returns the rows with their photos, and how high everything is together. Of all ways to break them into rows, it takes
 * the one where the rows are closest to that height.
 */
export function layOut(shapes, wide, high, gap) {
  // The best way for the first photos, for every number of them: how bad it is, and where its last row begins.
  const best = [{ cost: 0 }];
  for (let to = 1; to <= shapes.length; to++) {
    best[to] = { cost: Infinity };
    for (let [from, sum] = [to - 1, 0]; from >= 0; from--) {
      sum += shapes[from];
      const full = (wide - gap * (to - from - 1)) / sum;
      if (full < LOWEST * high && best[to].cost < Infinity) break;
      let [cost, height] = [Math.log(full / high) ** 2, full];
      if (to === shapes.length && full > high && cost > HOLE) [cost, height] = [HOLE, high];
      cost += best[from].cost;
      if (cost < best[to].cost) best[to] = { cost, from, height };
    }
  }
  const rows = [];
  for (let to = shapes.length; to > 0; to = best[to].from) rows.unshift({ ...best[to], to });
  let top = 0;
  for (const [at, { from, to, height }] of rows.entries()) {
    let left = 0;
    const tiles = shapes.slice(from, to).map((shape, more) => {
      const tile = { index: from + more, left, width: shape * height };
      left += tile.width + gap;
      return tile;
    });
    rows[at] = { top, height, tiles };
    top += height + gap;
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
