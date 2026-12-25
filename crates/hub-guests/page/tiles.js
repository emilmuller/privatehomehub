// The pictures of the others, arranged so that each is as large as possible.

import { Meter } from "./media.js";

const SHAPE = 16 / 9;
const GAP = 8;
/** Above this, somebody speaks. */
const SPEAKS = 0.35;

/** The colors that stand for people, light and deep. They are the same as in the app, see `colors_of` in `hub-ui`. */
const PORTRAITS = [
  ["#c26a50", "#b35c43"],
  ["#3f8580", "#357772"],
  ["#7b68b3", "#6d5aa5"],
  ["#5675b8", "#4867aa"],
  ["#b4627c", "#a5546e"],
  ["#9c7a32", "#8d6c27"],
  ["#658548", "#58773c"],
  ["#3f7f9f", "#347191"],
  ["#b05a5a", "#a14c4d"],
  ["#8f7059", "#80634d"],
  ["#98609a", "#89528b"],
  ["#65738c", "#58667e"],
];

/** Two letters and a color that stand for somebody without a picture. `around` gets the color as well. */
export function dress(face, name, around = face) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const letters = [words[0], words.length > 1 ? words.at(-1) : ""].map((word) => [...(word ?? "")][0] ?? "");
  face.textContent = letters.join("").toUpperCase();
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(name)) hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  const [light, deep] = PORTRAITS[hash % PORTRAITS.length];
  around.style.setProperty("--light", light);
  around.style.setProperty("--deep", deep);
}

/** How wide and high every tile can be, and in how many columns. */
function best(count, width, height) {
  let found = { wide: 0 };
  for (let columns = 1; columns <= count; columns++) {
    const rows = Math.ceil(count / columns);
    const across = (width - GAP * (columns - 1)) / columns;
    const down = (height - GAP * (rows - 1)) / rows;
    // A single face may fill everything. Several look calmer in the shape of a camera.
    const wide = Math.min(across, down * SHAPE);
    if (wide > found.wide) found = { wide, high: wide / SHAPE, columns, rows, across, down };
  }
  return found;
}

function element(name, className, ...children) {
  const made = document.createElement(name);
  made.className = className;
  made.append(...children);
  return made;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `icons.svg#${name}`);
  svg.append(use);
  return svg;
}

function place(element, x, y, wide, high) {
  Object.assign(element.style, { left: `${x}px`, top: `${y}px`, width: `${wide}px`, height: `${high}px` });
}

class Tile {
  #sound;
  #meter;
  #gives = false;

  constructor(isScreen) {
    this.isScreen = isScreen;
    this.video = element("video", "");
    // The sound comes out of its own element, so that it goes on while the camera is off.
    Object.assign(this.video, { playsInline: true, autoplay: true, muted: true });
    this.video.onloadeddata = () => this.#light();
    this.face = element("span", "face");
    this.label = element("span", "name");
    this.muted = icon("mic-off");
    this.root = element("div", "tile", this.video, this.face, element("div", "who", this.muted, this.label));
    this.root.classList.toggle("screen", isScreen);
  }

  show(person, slot, context) {
    const { name, gives } = person;
    if (this.label.textContent !== name) {
      this.label.textContent = this.isScreen ? `${name}'s screen` : name;
      dress(this.face, name, this.root);
    }
    this.muted.toggleAttribute("hidden", this.isScreen || gives.voice);
    const picture = slot && (this.isScreen ? slot.screen?.picture : slot.picture);
    this.#gives = !!picture && (this.isScreen || gives.camera);
    this.root.classList.toggle("lost", !this.isScreen && !slot);
    if (this.video.srcObject !== (picture ?? null)) this.video.srcObject = picture ?? null;
    this.#light();
    const sound = slot && (this.isScreen ? slot.screen?.sound : slot.sound);
    if (sound && sound !== this.#sound?.srcObject) {
      this.#sound ??= Object.assign(new Audio(), { autoplay: true });
      this.#sound.srcObject = sound;
      this.#sound.play().catch(() => {});
      this.#meter = this.isScreen ? null : new Meter(context, sound);
    }
  }

  /** The face stays until there is something to see. */
  #light() {
    this.root.classList.toggle("dark", !this.#gives || this.video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA);
  }

  listen() {
    this.root.classList.toggle("speaks", (this.#meter?.level ?? 0) > SPEAKS);
  }

  place(...where) {
    place(this.root, ...where);
    this.high = where[3];
  }

  remove() {
    if (this.#sound) this.#sound.srcObject = null;
    this.root.classList.add("gone");
    setTimeout(() => this.root.remove(), 200);
  }
}

export class Tiles {
  #place;
  /** The picture of the guest themselves. It floats above the others, or stands in line with them. */
  #mine;
  #tiles = new Map();
  #seats = new Map();
  #context;
  #wished;
  #unsettle;

  /** `wished` hears which pictures are drawn and how large. */
  constructor(place, context, wished) {
    this.#place = place;
    this.#mine = place.querySelector(".mine");
    this.#context = context;
    this.#wished = wished;
    this.settle();
  }

  get #window() {
    return this.#place.ownerDocument.defaultView;
  }

  /** Watches the window with the pictures. To be called when that is another one. */
  settle() {
    this.#unsettle?.();
    // Nothing happens in the page as long as nobody looks at it, so the window with the pictures does all this itself.
    const view = this.#window;
    const look = () => this.arrange();
    const watch = new view.ResizeObserver(look);
    watch.observe(this.#place);
    view.document.addEventListener("visibilitychange", look);
    const timer = view.setInterval(() => this.#tiles.forEach((tile) => tile.listen()), 120);
    this.#unsettle = () => {
      watch.disconnect();
      view.document.removeEventListener("visibilitychange", look);
      view.clearInterval(timer);
    };
    this.arrange();
  }

  /** `people` are the others, and `slots` has the sound and the pictures of each by seat. */
  show(people, slots) {
    const there = new Set();
    this.#seats.clear();
    for (const person of people) {
      const slot = slots.get(person.seat);
      for (const isScreen of person.gives.screen ? [true, false] : [false]) {
        const key = `${person.part} ${isScreen}`;
        there.add(key);
        this.#seats.set(key, person.seat);
        if (!this.#tiles.has(key)) {
          const tile = new Tile(isScreen);
          this.#tiles.set(key, tile);
          this.#place.append(tile.root);
        }
        this.#tiles.get(key).show(person, slot, this.#context);
      }
    }
    for (const [key, tile] of this.#tiles) {
      if (there.has(key)) continue;
      tile.remove();
      this.#tiles.delete(key);
    }
    this.arrange();
  }

  arrange() {
    const all = [...this.#tiles.values()];
    const [width, height] = [this.#place.clientWidth, this.#place.clientHeight];
    if (!width || !height) return;
    const screens = all.filter((tile) => tile.isScreen);
    const faces = all.filter((tile) => !tile.isScreen);
    // The mini window has no room for one's own picture next to those of the others.
    const isMini = this.#window !== window;
    this.#mine.classList.toggle("unseen", isMini && all.length > 0);
    this.#mine.classList.toggle("floats", !screens.length && faces.length > 0);
    if (screens.length) {
      // What somebody shows is large, and the faces are next to it.
      const isWide = width > height;
      const strip = isWide ? Math.min(240, width * 0.24) : Math.min(140, height * 0.24);
      const [w, h] = isWide ? [width - strip - GAP, height] : [width, height - strip - GAP];
      this.#grid(screens, 0, 0, w, h);
      const line = isMini ? faces : [...faces, { place: (...where) => place(this.#mine, ...where) }];
      if (isWide) this.#grid(line, w + GAP, 0, strip, height);
      else this.#grid(line, 0, h + GAP, width, strip);
    } else {
      this.#mine.removeAttribute("style");
      this.#grid(faces, 0, 0, width, height);
    }
    this.#wish();
  }

  #grid(tiles, left, top, width, height) {
    if (!tiles.length) return;
    let { wide, high, columns, rows, across, down } = best(tiles.length, width, height);
    // A little cut off is better than black edges.
    if (!tiles[0].isScreen) [wide, high] = [Math.min(across, high * 2), Math.min(down, wide * 1.4)];
    const full = GAP * (rows - 1) + high * rows;
    tiles.forEach((tile, index) => {
      const row = Math.floor(index / columns);
      const inRow = Math.min(columns, tiles.length - row * columns);
      const start = left + (width - inRow * wide - GAP * (inRow - 1)) / 2;
      const y = top + (height - full) / 2 + row * (high + GAP);
      tile.place(start + (index % columns) * (wide + GAP), y, wide, high);
    });
  }

  #wish() {
    const [cameras, screens] = [[], []];
    // Nobody looks at a page in the background.
    for (const [key, tile] of this.#window.document.hidden ? [] : this.#tiles) {
      const seat = this.#seats.get(key);
      if (seat === undefined) continue;
      if (tile.isScreen) screens.push(seat);
      // Counts in what the screen really has.
      else cameras.push([seat, Math.round(tile.high * this.#window.devicePixelRatio)]);
    }
    this.#wished(cameras, screens);
  }

  close() {
    this.#unsettle();
    this.#tiles.forEach((tile) => tile.remove());
    this.#tiles.clear();
  }
}
