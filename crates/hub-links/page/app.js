// The page behind a link. What is after the `#` of the address stays in the browser: it is the key to what the hub sends.

import { Gallery } from "./gallery.js";
import { NeedsTap, save as keep } from "./keep.js";
import { aboutOf, iconOf, listOf } from "./files.js";
import { icon, make } from "./make.js";
import { Pictures } from "./pictures.js";
import { readLink, whole } from "./seal.js";
import { Viewer } from "./viewer.js";
import { count, momentOf, sizeOf, spanOf } from "./words.js";

const main = document.getElementById("main");
const progress = document.getElementById("progress");
const ALBUMS = "photos";
/** With fewer photos than this, one of them on top would only be there twice. */
const ENOUGH_FOR_A_COVER = 5;
/** How many pixels a large picture has. On top of the page, one can be wider than that. */
const LARGE = 1600;
const AGAIN = [2, 4, 8, 15, 30, 60];

const isMedia = ({ kind }) => kind === "photo" || kind === "video";
const byName = new Intl.Collator("en", { numeric: true, sensitivity: "base" });

/** The link, and what the hub said about it. */
let link;
let shared;
let pictures;
let viewer;
/** The folder that is open, or the album or file. */
let place;

const path = (item, what = "") => `lent/${shared.item}${item ? `/files/${item}` : ""}${what}`;
const say = async (at) => (await whole(link, at)).json();

/** All pages of a list. `each` gets what is there so far. */
async function read(at, each) {
  const items = [];
  for (let after = ""; after !== undefined; ) {
    const { items: more, next } = await say(at + (after && `?after=${encodeURIComponent(after)}`));
    items.push(...more);
    after = next ?? undefined;
    each(items, after === undefined);
  }
  return items;
}

function fileOf(item) {
  const stem = item.name.replace(/\.[^.]*$/, "");
  const { id, name, mime, size, taken_at } = item;
  const otherwise = item.has_preview
    ? { path: path(id, "/preview/large"), name: `${stem}.jpg`, mime: "image/jpeg" }
    : undefined;
  return { name, mime, size, date: new Date(taken_at), path: path(id, "/content"), otherwise };
}

/** All files in some folders and in the folders in them. */
async function filesIn(items, before = "") {
  const all = [];
  for (const item of items) {
    if (item.kind !== "folder") {
      all.push({ ...fileOf(item), name: before + item.name });
      continue;
    }
    const inside = await read(path(item.id, "/inside"), () => {});
    all.push(...(await filesIn(inside, `${before}${item.name}/`)));
  }
  return all;
}

// Downloads

let busy = false;

function tell(words, { part, act } = {}) {
  progress.hidden = !words;
  progress.replaceChildren(words, ...(act ? [act] : []));
  progress.style.setProperty("--part", part ?? 0);
}

async function save(items, name) {
  if (busy) return;
  busy = true;
  tell("Preparing the download…");
  try {
    const files = await filesIn(items);
    if (!files.length) return tell("There is nothing to download");
    const all = files.reduce((sum, { size }) => sum + size, 0);
    const says = ({ bytes }) => {
      if (bytes === undefined) return;
      tell(`Downloading ${sizeOf(Math.min(bytes, all))} of ${sizeOf(all)}`, { part: Math.min(bytes / (all || 1), 1) });
    };
    const left = await keep(link, files, files.length > 1 ? `${name}.zip` : files[0].name, says);
    if (left instanceof NeedsTap) await tapped(left);
    tell("Downloaded", { part: 1 });
  } catch {
    tell("The download stopped. Check your connection and try again.");
  } finally {
    busy = false;
    const words = progress.textContent;
    setTimeout(() => progress.textContent === words && tell(""), 5000);
  }
}

/** The file is here, but a phone wants to hear once more that somebody wants it. */
const tapped = (left) =>
  new Promise((done, failed) => {
    const act = make("button", { type: "button", class: "main", on: { click: () => left.share().then(done, failed) } }, "Save");
    tell("It’s ready", { part: 1, act });
  });

const downloads = (label, click) =>
  make("button", { type: "button", class: "main", on: { click } }, icon("download"), label);

// What there is to see

function footer() {
  return make(
    "footer",
    {},
    icon("lock"),
    make(
      "p",
      {},
      "Encrypted from this home hub to your browser. ",
      shared.until && `The link works until ${momentOf(shared.until)}. `,
      "Anyone with the link can open it, so ask before you pass it on.",
    ),
  );
}

const byWhom = () => (shared.by ? `Shared by ${shared.by}` : "Shared with you");

function whatIsIn(items) {
  const photos = items.filter(({ kind }) => kind === "photo").length;
  const videos = items.filter(({ kind }) => kind === "video").length;
  const others = items.length - photos - videos;
  const parts = [photos && count(photos, "photo"), videos && count(videos, "video"), others && count(others, "item")];
  return parts.filter(Boolean).join(", ");
}

function datesOf(items) {
  const times = items.map(({ taken_at }) => Date.parse(taken_at)).filter(Number.isFinite);
  if (!times.length) return "";
  const [from, to] = times.reduce(([from, to], at) => [Math.min(from, at), Math.max(to, at)], [times[0], times[0]]);
  return spanOf(from, to);
}

/** The same one as in the app. */
const coverOf = (photos) =>
  photos.length < ENOUGH_FOR_A_COVER
    ? undefined
    : (photos.find(({ is_cover, has_preview }) => is_cover && has_preview) ?? photos.findLast(({ has_preview }) => has_preview));

function head({ title, about, cover, act, back }) {
  const words = [make("h1", {}, title), make("p", { class: "about" }, about)];
  const said = make("div", { class: "said" }, back, make("p", { class: "by" }, byWhom()), ...words, act);
  if (!cover) return make("header", { class: "head" }, said);
  const picture = make("div", { class: "cover" });
  picture.style.backgroundImage = pictures.glimpse(cover);
  const size = innerWidth * devicePixelRatio > LARGE ? "screen" : "large";
  pictures.get(cover, size).then(
    async (src) => {
      const image = make("img", { alt: "", class: "comes", src });
      await image.decode();
      picture.append(image);
    },
    () => {},
  );
  return make("header", { class: "head over" }, picture, said);
}

/** An album, or a folder. Photos and videos are in a gallery, and everything else in a list above it. */
function showMany(title, items, isWhole, { back } = {}) {
  const media = items.filter((item) => isMedia(item) && (item.has_preview || shared.area === ALBUMS));
  const others = items.filter((item) => !media.includes(item));
  others.sort((a, b) => (b.kind === "folder") - (a.kind === "folder") || byName.compare(a.name, b.name));
  const cover = shared.area === ALBUMS ? coverOf(media) : undefined;
  const hasFiles = items.some(({ kind, inside }) => kind !== "folder" || inside);
  const act = hasFiles && isWhole && downloads(items.length > 1 ? "Download all" : "Download", () => save(items, title));
  const about = [whatIsIn(items), shared.area === ALBUMS && datesOf(media)].filter(Boolean).join(" · ");
  const top = head({ title, about: about || "There is nothing in here yet", cover, act, back });

  if (place.media && place.gallery) {
    // More of the same. Whoever looks at something already stays there.
    place.top.replaceWith(top);
    place.gallery.items = media;
  } else {
    place.gallery = new Gallery(pictures, (index) => openAt(index));
    place.gallery.items = media;
    main.replaceChildren(top, place.list = make("div"), place.gallery.element, footer());
  }
  Object.assign(place, { top, media, title });
  place.list.replaceChildren(
    ...(others.length ? [listOf(others, pictures, { open: openFile, save: (file) => save([file], file.name) })] : []),
  );
  document.title = title;
}

/** A single file. */
function showOne(item) {
  const act = downloads("Download", () => save([item], item.name));
  const about = isMedia(item) ? `${momentOf(item.taken_at)} · ${sizeOf(item.size)}` : aboutOf(item);
  const picture = make("div", { class: "alone" });
  if (item.has_preview) {
    picture.style.backgroundImage = pictures.glimpse(item);
    if (item.width && item.height) picture.style.aspectRatio = item.width / item.height;
    picture.style.setProperty("--shape", item.width && item.height ? item.width / item.height : 0.75);
    const open = make("button", { type: "button", "aria-label": "Open", on: { click: () => openAt(0) } });
    if (item.kind === "video") open.append(make("span", { class: "round" }, icon("play")));
    picture.append(open);
    pictures.get(item, "large").then(
      (src) => open.prepend(make("img", { alt: item.name, class: "comes", src })),
      () => {},
    );
  } else {
    picture.classList.add("sign");
    picture.append(iconOf(item));
  }
  main.replaceChildren(head({ title: item.name, about, act }), picture, footer());
  Object.assign(place, { media: [item], title: item.name });
  document.title = item.name;
}

// Where somebody is. The address stays the same, because it is the link.

const now = () => history.state ?? { folders: [] };

function openFile(file) {
  if (file.kind === "folder") {
    history.pushState({ folders: [...now().folders, { id: file.id, name: file.name }], top: 0 }, "");
    return arrive();
  }
  place.media = place.media.includes(file) ? place.media : [...place.media, file];
  openAt(place.media.indexOf(file));
}

/** The photo grows out of the gallery and back into it, where the browser can do that. */
function morph(change) {
  if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) return change();
  const pictureOf = () => (viewer.isOpen ? viewer.current?.pane : place.gallery?.tile(viewer.last));
  const from = pictureOf();
  if (from) from.style.viewTransitionName = "photo";
  const transition = document.startViewTransition(() => {
    if (from) from.style.viewTransitionName = "";
    change();
    place.to = pictureOf();
    if (place.to) place.to.style.viewTransitionName = "photo";
  });
  transition.finished.finally(() => place.to && (place.to.style.viewTransitionName = ""));
}

function openAt(index) {
  history.pushState({ ...now(), at: index }, "");
  viewer.last = index;
  morph(() => viewer.show(place.media, index));
}

function close() {
  history.back();
}

async function arrive() {
  const { folders, at } = now();
  const id = folders.at(-1)?.id ?? shared.item;
  if (place?.id !== id) {
    place = { id };
    const here = place;
    scrollTo(0, 0);
    try {
      await look(here);
    } catch (error) {
      if (place === here) failed(error);
      return;
    }
    if (place !== here) return;
  }
  if (at !== undefined && place.media?.[at]) {
    if (!viewer.isOpen) viewer.show(place.media, at);
  } else if (viewer.isOpen) {
    viewer.last = viewer.index;
    place.gallery?.reveal(viewer.last);
    morph(() => viewer.hide());
  }
}

async function look(here) {
  const each = (title, how) => (items, isWhole) => {
    // Somebody who sees all of it already doesn't want to see less while it is read once more.
    if (place !== here || (!isWhole && items.length < here.count)) return;
    here.count = items.length;
    showMany(title, items, isWhole, how);
  };
  if (shared.area === ALBUMS) return read(path(), each(shared.name));
  const { folders } = now();
  if (!folders.length) {
    const item = await say(path(shared.item));
    if (item.kind !== "folder") return place === here && showOne(item);
    return read(path(shared.item, "/inside"), each(item.name));
  }
  const over = folders.at(-2)?.name ?? shared.name;
  const back = make("button", { type: "button", class: "back", on: { click: close } }, icon("chevron-left"), over);
  return read(path(folders.at(-1).id, "/inside"), each(folders.at(-1).name, { back }));
}

// When it doesn't work

function note(title, words, act) {
  viewer?.isOpen && viewer.hide();
  document.title = title;
  main.replaceChildren(make("section", { class: "note" }, icon("link"), make("h1", {}, title), make("p", {}, words), act));
}

function failed(error, tries = 0) {
  place = undefined;
  if (error?.status === 404) {
    return note("This link doesn’t work anymore", "It has expired or was turned off, or what it led to isn’t there anymore. Ask the person who sent it for a new one.");
  }
  // The address is known, but nobody answers or somebody on the way does.
  const seconds = AGAIN[Math.min(tries, AGAIN.length - 1)];
  const again = () => {
    clearTimeout(timer);
    start(tries + 1);
  };
  const timer = setTimeout(again, seconds * 1000);
  const act = make("button", { type: "button", class: "main", on: { click: again } }, "Try again");
  note("The home hub can’t be reached", "It may be turned off, or without internet. This page keeps trying.", act);
}

async function start(tries = 0) {
  try {
    shared = await say("");
    pictures ??= new Pictures(link, shared.item);
    if (!viewer) {
      const go = (at) => history.replaceState({ ...now(), at }, "");
      viewer = new Viewer({ link, pictures, fileOf, save: (item) => save([item], item.name), go, close });
      document.body.append(viewer.element);
    }
  } catch (error) {
    return failed(error, tries);
  }
  arrive();
}

/** Whoever comes back to the page sees what is new. */
let left = 0;
document.addEventListener("visibilitychange", async () => {
  if (document.hidden) return void (left = Date.now());
  if (!place?.media || viewer.isOpen || busy || Date.now() - left < 30_000) return;
  await look(place).catch((error) => error.status === 404 && failed(error));
});

addEventListener("popstate", () => shared && arrive());
addEventListener("hashchange", () => location.reload());
history.scrollRestoration = "manual";

link = await readLink(location.hash.slice(1));
if (link) start();
else note("This link is incomplete", "Copy all of it, or ask the person who sent it to send it again.");
