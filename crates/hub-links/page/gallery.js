// The photos and videos of an album or a folder. Only those near what is on the screen exist, so there can be thousands.

import { between, layOut, shapeOf } from "./layout.js";
import { icon, make } from "./make.js";
import { lengthOf, momentOf } from "./words.js";

const GAP = 4;

export class Gallery {
  #pictures;
  #open;
  #items = [];
  #rows = [];
  #shown = new Map();
  #wide = 0;

  /** `open` is called with the number of the item that somebody clicks on. */
  constructor(pictures, open) {
    this.#pictures = pictures;
    this.#open = open;
    this.element = make("div", { class: "gallery" });
    new ResizeObserver(() => this.#wide !== this.element.clientWidth && this.#layOut()).observe(this.element);
    addEventListener("scroll", () => this.#show(), { passive: true });
    addEventListener("resize", () => this.#show(), { passive: true });
  }

  set items(items) {
    this.#items = items;
    for (const index of this.#shown.keys()) this.#remove(index);
    this.#layOut();
  }

  tile(index) {
    return this.#shown.get(index)?.element;
  }

  /** Makes sure that somebody who comes back from the viewer sees where they were. */
  reveal(index) {
    const row = this.#rows.find(({ tiles }) => tiles.some((tile) => tile.index === index));
    if (!row) return;
    const top = this.element.getBoundingClientRect().top + row.top;
    if (top < 60 || top + row.height > innerHeight) scrollBy({ top: top - (innerHeight - row.height) / 2 });
    this.#show();
  }

  #layOut() {
    this.#wide = this.element.clientWidth;
    if (!this.#wide) return;
    const high = Math.min(Math.max(this.#wide / 4.6, 118), 270);
    const { rows, height } = layOut(this.#items.map(shapeOf), this.#wide, high, GAP);
    this.#rows = rows;
    this.element.style.height = `${height}px`;
    this.#show();
  }

  #show() {
    const top = -this.element.getBoundingClientRect().top;
    const rows = between(this.#rows, top - innerHeight, top + 2 * innerHeight);
    const wanted = new Map(rows.flatMap((row) => row.tiles.map((tile) => [tile.index, { row, tile }])));
    for (const index of this.#shown.keys()) if (!wanted.has(index)) this.#remove(index);
    for (const [index, { row, tile }] of wanted) {
      const { style } = this.tile(index) ?? this.#add(index);
      style.transform = `translate(${tile.left}px, ${row.top}px)`;
      style.width = `${tile.width}px`;
      style.height = `${row.height}px`;
    }
  }

  #remove(index) {
    const { element, stop } = this.#shown.get(index);
    stop.abort();
    element.remove();
    this.#shown.delete(index);
  }

  #add(index) {
    const item = this.#items[index];
    const isFilm = item.kind === "video";
    const kind = isFilm ? "Video" : "Photo";
    const element = make("button", {
      type: "button",
      class: "tile",
      "aria-label": `${kind}, ${momentOf(item.taken_at)}`,
      on: { click: () => this.#open(index) },
    });
    element.style.backgroundImage = this.#pictures.glimpse(item);
    if (isFilm) element.append(make("span", { class: "length" }, icon("play"), item.seconds ? lengthOf(item.seconds) : ""));
    const stop = new AbortController();
    this.#shown.set(index, { element, stop });
    // Next to the others, so that the keyboard goes through them in their order.
    const next = [...this.#shown.keys()].filter((other) => other > index).sort((a, b) => a - b)[0];
    this.element.insertBefore(element, this.tile(next) ?? null);
    if (item.has_preview) this.#fill(element, item, stop.signal);
    else element.prepend(icon(isFilm ? "video" : "photos"));
    return element;
  }

  async #fill(element, item, signal) {
    const known = this.#pictures.here(item, "small");
    try {
      const image = make("img", { alt: "", draggable: "false", src: known ?? (await this.#pictures.get(item, "small", signal)) });
      if (!known) {
        image.className = "comes";
        await image.decode();
      }
      element.prepend(image);
    } catch {
      // Its glimpse stays. The next time it comes into view it is asked for again.
    }
  }
}
