// One photo or video over the whole window. Swipe or use the arrow keys for the next one, pinch or click twice to get
// closer, and swipe down to close it.

import { icon, make } from "./make.js";
import { play } from "./keep.js";
import { momentOf } from "./words.js";

const CLOSEST = 8;
/** How far a finger moves before it is a swipe. */
const SLOP = 8;
/** Photos that move, which a preview doesn't. */
const MOVES = ["image/gif", "image/apng"];
const LARGEST_MOVING = 40e6;
/** The controls of a video at its lower edge are not for swiping. */
const CONTROLS = 84;

/** One item in the row of them. */
class Slide {
  #stop = new AbortController();
  zoom = 1;
  x = 0;
  y = 0;

  constructor(viewer, item) {
    this.viewer = viewer;
    this.item = item;
    this.pane = make("div", { class: "pane" });
    this.element = make("div", { class: "slide" }, this.pane);
    this.pane.style.backgroundImage = viewer.pictures.glimpse(item);
    this.fit();
    if (item.has_preview) this.#picture();
    else if (item.kind !== "video") this.#say("There is no preview of this file. Download it to open it.");
  }

  /** As large as it goes without cutting anything off. */
  fit() {
    const [wide, high] = [innerWidth, innerHeight];
    const shape = this.item.width && this.item.height ? this.item.width / this.item.height : wide / high;
    // A small picture doesn't get larger than three times its size.
    this.wide = Math.min(wide, high * shape, 3 * (this.item.width || wide));
    this.high = this.wide / shape;
    Object.assign(this.pane.style, { width: `${this.wide}px`, height: `${this.high}px` });
    this.move(this.zoom, this.x, this.y);
  }

  async #picture() {
    const { pictures } = this.viewer;
    const { signal } = this.#stop;
    const show = async (url) => {
      const image = make("img", { alt: this.item.name, draggable: "false", src: url });
      await image.decode();
      if (signal.aborted) return;
      this.image?.remove();
      this.image = image;
      this.pane.prepend(image);
    };
    const small = pictures.here(this.item, "small");
    if (small) this.image = this.pane.appendChild(make("img", { alt: this.item.name, draggable: "false", src: small }));
    try {
      await show(await pictures.get(this.item, "large", signal));
      if (MOVES.includes(this.item.mime) && this.item.size < LARGEST_MOVING) {
        await show(await play(this.viewer.link, this.viewer.fileOf(this.item), signal));
      }
    } catch {
      if (!signal.aborted && !this.image) this.#say("This could not be loaded. Check your connection and try again.");
    }
  }

  /** More than fits on most screens, once somebody looks closer. */
  async #sharpen() {
    if (this.isSharp || this.item.kind === "video" || !this.item.has_preview) return;
    this.isSharp = true;
    try {
      const url = await this.viewer.pictures.get(this.item, "screen", this.#stop.signal);
      const image = make("img", { alt: this.item.name, draggable: "false", src: url });
      await image.decode();
      this.image?.replaceWith(image);
      this.image = image;
    } catch {
      this.isSharp = false;
    }
  }

  /** Once it is the one in the middle. */
  async enter() {
    if (Math.max(this.wide, this.high) * devicePixelRatio > 2000) this.#sharpen();
    if (this.item.kind !== "video" || this.film) return;
    const film = make("video", { controls: true, playsInline: true, preload: "metadata", "aria-label": this.item.name });
    film.addEventListener("error", () => {
      if (this.#stop.signal.aborted) return;
      film.remove();
      this.#say("This browser can't play this video. Download it to watch it.");
    });
    film.addEventListener("playing", () => this.viewer.hush(), { once: true });
    this.film = film;
    try {
      film.src = await play(this.viewer.link, this.viewer.fileOf(this.item), this.#stop.signal);
      this.pane.append(film);
      if (this.viewer.current === this) await film.play();
    } catch {
      // Some browsers only play a video after a click on it.
    }
  }

  leave() {
    this.film?.pause();
    this.move(1, 0, 0);
  }

  #say(words) {
    if (!this.pane.querySelector("p")) this.pane.append(make("p", { class: "says" }, words));
  }

  /** Keeps its edges outside of the window while it is larger than that. */
  move(zoom, x, y) {
    this.zoom = Math.min(Math.max(zoom, 1), CLOSEST);
    const room = (size, window) => Math.max(0, (size * this.zoom - window) / 2);
    const within = (at, most) => Math.min(Math.max(at, -most), most);
    this.x = within(x, room(this.wide, innerWidth));
    this.y = within(y, room(this.high, innerHeight));
    this.pane.style.transform = this.zoom === 1 ? "" : `translate(${this.x}px, ${this.y}px) scale(${this.zoom})`;
    if (this.zoom > 1.2) this.#sharpen();
  }

  /** Gets closer to a point of the window, which stays where it is. */
  zoomTo(zoom, at) {
    zoom = Math.min(Math.max(zoom, 1), CLOSEST);
    const [fromX, fromY] = [at.x - innerWidth / 2, at.y - innerHeight / 2];
    const by = zoom / this.zoom;
    this.move(zoom, fromX - (fromX - this.x) * by, fromY - (fromY - this.y) * by);
  }

  close() {
    this.#stop.abort();
    this.film?.removeAttribute("src");
    this.element.remove();
  }
}

export class Viewer {
  #slides = new Map();
  #fingers = new Map();
  #drag;
  #quiet;

  /** `fileOf` says how to get an item, `save` keeps one, and `close` goes back to where it was opened from. */
  constructor({ link, pictures, fileOf, save, go, close }) {
    Object.assign(this, { link, pictures, fileOf, go });
    const button = (name, label, click) =>
      make("button", { type: "button", class: `round ${name}`, title: label, "aria-label": label, on: { click } }, icon(name));
    this.track = make("div", { class: "track" });
    this.where = make("p", { class: "where" });
    this.when = make("p", { class: "when" });
    this.back = button("chevron-left", "Previous", () => this.step(-1));
    this.next = button("chevron-right", "Next", () => this.step(1));
    this.element = make(
      "dialog",
      { class: "viewer", "aria-label": "Photo", on: { cancel: (event) => (event.preventDefault(), close()) } },
      this.track,
      make("header", {}, button("close", "Close", close), this.where, button("download", "Download", () => save(this.item))),
      this.back,
      this.next,
      make("footer", {}, this.when),
    );
    this.close = close;
    this.track.addEventListener("pointerdown", (event) => this.#down(event));
    this.track.addEventListener("pointermove", (event) => this.#moves(event));
    for (const end of ["pointerup", "pointercancel"]) this.track.addEventListener(end, (event) => this.#up(event));
    this.track.addEventListener("dblclick", (event) => event.target.tagName !== "VIDEO" && this.#closer(event));
    this.track.addEventListener("wheel", (event) => this.#wheel(event), { passive: false });
    this.element.addEventListener("keydown", (event) => this.#key(event));
    this.element.addEventListener("pointermove", (event) => event.pointerType === "mouse" && this.wake());
    addEventListener("resize", () => {
      for (const slide of this.#slides.values()) slide.fit();
    });
  }

  get isOpen() {
    return this.element.open;
  }

  get current() {
    return this.#slides.get(this.index);
  }

  get item() {
    return this.items[this.index];
  }

  show(items, index) {
    this.items = items;
    if (!this.isOpen) {
      this.element.showModal();
      this.element.focus();
    }
    this.#to(index, false);
    this.wake();
  }

  hide() {
    for (const index of this.#slides.keys()) this.#drop(index);
    this.index = undefined;
    this.#fingers.clear();
    clearTimeout(this.#quiet);
    this.element.close();
  }

  step(by) {
    const index = this.index + by;
    if (index < 0 || index >= this.items.length) return this.#settle();
    this.#to(index, true);
    this.go(index);
  }

  /** Shows the buttons, and hides them once the mouse rests. */
  wake() {
    this.element.classList.remove("quiet");
    clearTimeout(this.#quiet);
    if (matchMedia("(hover: hover)").matches) this.#quiet = setTimeout(() => this.hush(), 2800);
  }

  hush() {
    if (!this.element.querySelector(".round:hover, .round:focus-visible")) this.element.classList.add("quiet");
  }

  #drop(index) {
    this.#slides.get(index).close();
    this.#slides.delete(index);
  }

  #to(index, glides) {
    if (index !== this.index) this.current?.leave();
    this.index = index;
    this.#settle(glides);
    for (const old of this.#slides.keys()) if (Math.abs(old - index) > 1) this.#drop(old);
    for (const at of [index, index + 1, index - 1]) {
      if (!this.items[at] || this.#slides.has(at)) continue;
      const slide = new Slide(this, this.items[at]);
      slide.element.style.transform = `translateX(${at * 100}%)`;
      this.#slides.set(at, slide);
      this.track.append(slide.element);
    }
    this.current.enter();
    const many = this.items.length > 1;
    this.where.textContent = many ? `${index + 1} of ${this.items.length}` : "";
    this.when.textContent = momentOf(this.item.taken_at);
    this.back.hidden = !index;
    this.next.hidden = index >= this.items.length - 1;
  }

  /** Puts the row where the current one is in the middle, or beside that while somebody drags it. */
  #settle(glides = true, { x = 0, y = 0 } = {}) {
    this.track.classList.toggle("glides", glides);
    this.track.style.transform = `translate(calc(${-100 * this.index}% + ${x}px), ${y}px)`;
    this.element.style.setProperty("--seen", String(1 - Math.min(Math.abs(y) / innerHeight, 0.7)));
  }

  #down(event) {
    if (event.button) return;
    const film = event.target.closest("video");
    if (film && event.clientY > film.getBoundingClientRect().bottom - CONTROLS) return;
    this.#fingers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    this.#begin(event);
  }

  #begin(event) {
    const { zoom, x, y } = this.current;
    this.#drag = { ...this.#middle(), zoom, x0: x, y0: y, began: event.timeStamp, how: this.#drag?.how };
  }

  /** The point between the fingers, and how far they are apart. */
  #middle() {
    const [one, two = one] = this.#fingers.values();
    return { x: (one.x + two.x) / 2, y: (one.y + two.y) / 2, apart: Math.hypot(one.x - two.x, one.y - two.y) };
  }

  #moves(event) {
    if (!this.#fingers.has(event.pointerId) || !this.#drag) return;
    this.#fingers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    const [drag, now] = [this.#drag, this.#middle()];
    const [x, y] = [now.x - drag.x, now.y - drag.y];
    if (this.#fingers.size > 1) {
      drag.how = "pinch";
      if (!drag.apart) return this.#begin(event);
      this.current.move(drag.zoom, drag.x0, drag.y0);
      this.current.zoomTo((drag.zoom * now.apart) / drag.apart, drag);
      return this.current.move(this.current.zoom, this.current.x + x, this.current.y + y);
    }
    if (!drag.how) {
      if (Math.hypot(x, y) < SLOP) return;
      const isDown = Math.abs(y) > Math.abs(x);
      drag.how = this.current.zoom > 1 ? "pan" : isDown ? "close" : "swipe";
      this.track.setPointerCapture(event.pointerId);
    }
    if (drag.how === "pan") this.current.move(this.current.zoom, drag.x0 + x, drag.y0 + y);
    if (drag.how === "close") this.#settle(false, { x: x / 2, y: Math.max(y, 0) });
    if (drag.how === "swipe") {
      const isEnd = !this.items[this.index - Math.sign(x)];
      this.#settle(false, { x: isEnd ? x / 3 : x });
    }
  }

  #up(event) {
    if (!this.#fingers.delete(event.pointerId) || !this.#drag) return;
    if (this.#fingers.size) return this.#begin(event);
    const { how, x, y, began } = this.#drag;
    this.#drag = undefined;
    const [across, down] = [event.clientX - x, event.clientY - y];
    const isQuick = event.timeStamp - began < 250;
    if (how === "swipe") {
      const isFar = Math.abs(across) > (isQuick ? 30 : innerWidth / 4);
      this.step(isFar && event.type === "pointerup" ? -Math.sign(across) : 0);
    } else if (how === "close") {
      if (down > (isQuick ? 50 : innerHeight / 6)) this.close();
      else this.#settle();
    } else if (!how && event.type === "pointerup" && !event.target.closest("video")) {
      this.#tap(event);
    }
  }

  /** A finger shows or hides the buttons, and two taps get closer. A mouse has its own way to click twice. */
  #tap(event) {
    if (event.pointerType === "mouse") return;
    if (this.tapped) {
      clearTimeout(this.tapped);
      this.tapped = undefined;
      return this.#closer(event);
    }
    this.tapped = setTimeout(() => {
      this.tapped = undefined;
      this.element.classList.toggle("quiet");
    }, 260);
  }

  #closer(event) {
    if (event.type === "dblclick" && !matchMedia("(hover: hover)").matches) return;
    this.#glide();
    if (this.current.zoom > 1) this.current.move(1, 0, 0);
    else this.current.zoomTo(2.5, { x: event.clientX, y: event.clientY });
  }

  #glide() {
    const { pane } = this.current;
    pane.classList.add("glides");
    setTimeout(() => pane.classList.remove("glides"), 260);
  }

  #wheel(event) {
    event.preventDefault();
    const { current } = this;
    if (event.ctrlKey) {
      current.zoomTo(current.zoom * Math.exp(-event.deltaY / 100), { x: event.clientX, y: event.clientY });
    } else if (current.zoom > 1) {
      current.move(current.zoom, current.x - event.deltaX, current.y - event.deltaY);
    } else if (event.timeStamp - (this.wheeled ?? -1000) > 350) {
      const way = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      if (Math.abs(way) < 20) return;
      this.wheeled = event.timeStamp;
      this.step(Math.sign(way));
    }
  }

  #key(event) {
    const { key } = event;
    const middle = { x: innerWidth / 2, y: innerHeight / 2 };
    const { current } = this;
    const film = current.film;
    if (key === "ArrowLeft" && current.zoom === 1) this.step(-1);
    else if (key === "ArrowRight" && current.zoom === 1) this.step(1);
    else if (key === "Home" || key === "End") this.step(key === "Home" ? -this.index : this.items.length - 1 - this.index);
    else if (key === "+" || key === "=") current.zoomTo(current.zoom * 1.5, middle);
    else if (key === "-") current.zoomTo(current.zoom / 1.5, middle);
    else if (key === " " && film && event.target === this.element) film.paused ? film.play() : film.pause();
    else return;
    event.preventDefault();
    this.wake();
  }
}
