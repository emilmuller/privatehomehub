// The remote control of one TV or speaker, for a phone at home. The hub says what the device is like and what it can do, and
// this page draws it. What somebody presses goes back to the hub. All that is kept here are the codes that somebody has
// scanned, see `known.js`.

import { forget, known, label, remember } from "./known.js";
import { Way, keyIn } from "./way.js";

/// The same as in the app.
const HELD_AFTER = 450;
const REPEATS_EVERY = 130;
const COMPLAINS = 7000;

const ARROWS = ["up", "right", "down", "left"];
const DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "channels", "0", "guide"];
const COLORS = ["red", "green", "yellow", "blue"];
const KEYS = {
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  Enter: "ok",
  Backspace: "back",
  Escape: "back",
  Home: "home",
  PageUp: "channel_up",
  PageDown: "channel_down",
  "+": "volume_up",
  "-": "volume_down",
  m: "mute",
};

const main = document.getElementById("main");
const trouble = document.getElementById("trouble");
const SVG = "http://www.w3.org/2000/svg";

function make(tag, { on = {}, ...has } = {}, ...inside) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(has)) {
    if (value === undefined || value === false) continue;
    if (name === "class") element.className = value;
    else element.setAttribute(name, value === true ? "" : value);
  }
  for (const [name, does] of Object.entries(on)) element.addEventListener(name, does);
  element.append(...inside.filter((part) => part !== undefined && part !== null));
  return element;
}

function icon(name) {
  const [svg, use] = ["svg", "use"].map((tag) => document.createElementNS(SVG, tag));
  use.setAttribute("href", `icons.svg#${name}`);
  svg.setAttribute("aria-hidden", "true");
  svg.append(use);
  return svg;
}

let now;
let way;
/// The device that this is about, and the `#` of its address.
let mine;
let shape;
let tab = "remote";
let complains;

/// Says for a moment that something didn't work.
function complain(problem) {
  if (!problem) return;
  trouble.textContent = problem;
  trouble.classList.add("shown");
  clearTimeout(complains);
  complains = setTimeout(() => trouble.classList.remove("shown"), COMPLAINS);
}

async function ask(name, to) {
  complain(await way.ask(name, to));
}

const can = (name) => now.can.includes(name);
/// A TV that is off has no use for its buttons.
const isOff = () => now.is_on === false && now.buttons.length > 0 && can("on");
const button = (name) => now.buttons.find((one) => one.name === name);

/// Somebody holds something down: it goes on, or means something else, as the hub says for each button.
let held;
function begin(name, element) {
  end();
  const about = button(name);
  if (!about) return;
  navigator.vibrate?.(8);
  held = { name, about, element };
  element?.classList.add("pressed");
  const mine = held;
  const press = () => ask("press", name);
  if (about.held !== "more") press();
  if (about.held === "nothing") return;
  mine.timer = setTimeout(async () => {
    mine.hasHeld = true;
    if (about.held === "more") {
      navigator.vibrate?.(16);
      return ask("hold", name);
    }
    // A slow TV doesn't go on after somebody has let go.
    while (held === mine) {
      await press();
      await new Promise((done) => setTimeout(done, REPEATS_EVERY));
    }
  }, HELD_AFTER);
}
function end() {
  if (!held) return;
  const { name, about, element, timer, hasHeld } = held;
  held = undefined;
  clearTimeout(timer);
  // So that a short touch can be seen, too.
  setTimeout(() => element?.classList.remove("pressed"), 90);
  if (about.held === "more" && !hasHeld) ask("press", name);
}
window.addEventListener("pointerup", end);
window.addEventListener("pointercancel", end);
window.addEventListener("blur", end);

/// A button of the remote control. Nothing if the device doesn't have it.
function key(name, { class: looks = "", says } = {}) {
  const about = button(name);
  if (!about) return undefined;
  const face = says ?? (about.icon ? icon(about.icon) : about.label);
  const touch = (event) => {
    if (event.button) return;
    event.preventDefault();
    begin(name, event.currentTarget);
  };
  // A screen reader or a keyboard presses it in its own way.
  const click = (event) => event.detail === 0 && ask("press", name);
  return make("button", { class: `key ${looks}`, "aria-label": about.label, on: { pointerdown: touch, click } }, face);
}

/// Something that isn't on a remote control, but that the device can do.
function act(name, label, sign, looks = "") {
  if (!can(name)) return undefined;
  const does = () => {
    navigator.vibrate?.(8);
    ask(name);
  };
  return make("button", { class: `key ${looks}`, "aria-label": label, "data-act": name, on: { click: does } }, icon(sign));
}

function ring() {
  if (!ARROWS.every(button)) return undefined;
  const quarters = ARROWS.map((name) => key(name, { class: `quarter ${name}` }));
  return make("div", { class: "ring" }, ...quarters, key("ok", { class: "ok" }));
}

function row(names, looks) {
  const keys = names.map((name) => key(name)).filter(Boolean);
  return keys.length ? make("div", { class: looks }, ...keys) : undefined;
}

/// Two buttons for more and less in one piece, with what they are about between them.
function rocker(more, less, label, middle) {
  const [up, down] = [key(more, { class: "more" }), key(less, { class: "less" })];
  if (!up || !down) return undefined;
  return make("div", { class: "rocker", role: "group", "aria-label": label }, up, middle ?? make("span", {}, label), down);
}

function slider() {
  if (!can("level")) return undefined;
  const input = make("input", { type: "range", min: 0, max: 100, step: 1, "aria-label": "Volume" });
  let waits;
  let isSending = false;
  // One after the other, and only the newest one.
  const send = async () => {
    if (isSending) return;
    isSending = true;
    while (waits !== undefined) {
      const value = waits;
      waits = undefined;
      await ask("level", value);
    }
    isSending = false;
  };
  input.addEventListener("input", () => {
    input.touched = Date.now();
    input.style.setProperty("--share", `${input.value}%`);
    waits = Number(input.value);
    send();
  });
  return make("div", { class: "slider" }, icon("volume"), input);
}

/// Goes to the TV while somebody types.
function field() {
  const input = make("input", {
    id: "text",
    type: "text",
    placeholder: "Type on the TV",
    "aria-label": "Text on the TV",
    autocomplete: "off",
    autocapitalize: "off",
    autocorrect: "off",
    spellcheck: "false",
    enterkeyhint: "done",
  });
  let wait;
  const send = () => ask("type", input.value);
  input.addEventListener("input", () => {
    clearTimeout(wait);
    wait = setTimeout(send, 120);
  });
  input.addEventListener("keydown", async (event) => {
    event.stopPropagation();
    if (event.key !== "Enter") return;
    clearTimeout(wait);
    await send();
    input.blur();
    ask("press", "ok");
  });
  return make("div", { class: "field" }, icon("keyboard"), input);
}

/// What plays and stops. The buttons of a remote control come first, because they also work in apps that say nothing.
function plays() {
  const keys = ["rewind", "forward", "play", "pause"].map((name) => key(name)).filter(Boolean);
  if (keys.length) return make("div", { class: "plays" }, ...keys);
  return undefined;
}

function numbers() {
  const digits = DIGITS.map((name) => key(name) ?? make("i"));
  const colors = COLORS.map((name) => key(name, { class: `color ${name}`, says: "" })).filter(Boolean);
  return make(
    "div",
    { class: "numbers" },
    make("div", { class: "digits" }, ...digits),
    colors.length ? make("div", { class: "row" }, ...colors) : undefined,
    row(["info", "exit", "stop", "source"], "row"),
  );
}

function apps() {
  const open = (name) => make("button", { class: "app", "data-app": name, on: { click: () => ask("app", name) } }, name);
  return make("div", { class: "apps" }, ...now.apps.map(open));
}

function choose(name) {
  tab = name;
  shape = undefined;
  draw();
}

function tabs() {
  const all = [["remote", "Remote"]];
  if (button("1")) all.push(["numbers", "Numbers"]);
  if (now.apps.length) all.push(["apps", "Apps"]);
  if (!all.some(([name]) => name === tab)) tab = "remote";
  if (all.length < 2) return undefined;
  const one = ([name, label]) =>
    make("button", { role: "tab", "aria-selected": String(tab === name), on: { click: () => choose(name) } }, label);
  return make("nav", { role: "tablist" }, ...all.map(one));
}

function power() {
  if ((!can("on") && !can("off")) || isOff()) return undefined;
  const turn = () => {
    navigator.vibrate?.(16);
    ask(now.is_on ? "off" : "on");
  };
  return make("button", { id: "power", on: { click: turn } }, icon("power"));
}

/// Its name. Whoever has scanned the codes of several devices chooses another one here, in the way their phone has for it.
function title() {
  const all = known();
  if (!all.some(({ id }) => id !== mine.id)) return make("h1", {}, now.name);
  const option = (one) => make("option", { value: one.id, selected: one.id === mine.id }, label(one, all));
  const change = ({ currentTarget }) => open(known().find(({ id }) => id === currentTarget.value));
  const choice = make("select", { "aria-label": "Device", on: { change } }, ...all.map(option));
  return make("h1", { class: "choice" }, make("span", { id: "name" }, now.name), icon("chevron-down"), choice);
}

function head() {
  const about = make("div", {}, title(), make("p", { id: "how" }));
  return make("header", {}, make("span", { class: "sign" }, icon(now.is_tv ? "tv" : "speaker")), about, power());
}

/// A speaker, or a TV that only plays what somebody sends to it.
function player() {
  const play = make("button", { id: "play", class: "key large", on: { click: () => ask(now.is_playing ? "pause" : "play") } });
  return make(
    "div",
    { class: "player" },
    make("div", { id: "cover" }),
    make("div", { class: "song" }, make("b", { id: "title" }), make("span", { id: "by" })),
    make(
      "div",
      { class: "row" },
      act("previous", "Previous", "skip-back"),
      can("play") || can("pause") ? play : undefined,
      act("next", "Next", "skip-next"),
    ),
    slider(),
  );
}

function notice(title, words, ...more) {
  return make("div", { class: "notice" }, make("h2", {}, title), make("p", {}, words), ...more);
}

function remote() {
  const middle = { remote: ring, numbers, apps }[tab]();
  const volume = rocker("volume_up", "volume_down", "Volume", key("mute", { class: "middle" }));
  const channel = rocker("channel_up", "channel_down", "Channel", undefined);
  return [
    make("div", { id: "media" }, make("div", { id: "cover" }), make("div", { class: "song" }, make("b", { id: "title" }), make("span", { id: "by" }))),
    now.types ? field() : undefined,
    make("section", { class: tab }, middle),
    tab === "remote" ? row(["back", "home", "settings"], "row") : undefined,
    make("div", { class: "deck" }, volume, plays(), channel),
    volume ? undefined : slider(),
  ];
}

/// What turns the TV on. Opening an app does that as well.
function off() {
  const turn = async ({ currentTarget }) => {
    navigator.vibrate?.(16);
    currentTarget.classList.add("busy");
    await ask("on");
    currentTarget.classList.remove("busy");
  };
  const words = "Turn on the TV to use the remote control.";
  const more = now.apps.length ? " Opening an app also turns it on." : "";
  const power = make("button", { class: "key large", "aria-label": "Turn on", on: { click: turn } }, icon("power"));
  const below = now.apps.length ? make("section", { class: "apps" }, apps()) : undefined;
  return [make("div", { class: "off" }, power, make("p", {}, words + more)), below];
}

/// Everything that stays where it is until the device can do something else.
function build() {
  const nav = tabs();
  const inside = () => {
    if (!now.reachable) return [notice(`${now.name} is offline`, "Check that it has power and is connected to your network.")];
    if (now.needs_permission && !now.buttons.length) {
      return [notice("Allow access on the TV", "Open the TV in the app of your hub to see what to do."), slider()];
    }
    if (isOff()) return off();
    return now.buttons.length ? [...remote(), nav] : [player()];
  };
  const typed = document.getElementById("text");
  const [text, isTyping] = [typed?.value, document.activeElement === typed];
  main.replaceChildren(head(), ...inside().filter(Boolean));
  const field = document.getElementById("text");
  if (field && typed) field.value = text;
  if (field && typed && isTyping) field.focus();
}

function set(id, does) {
  const element = document.getElementById(id);
  if (element) does(element);
}

function draw() {
  const wants = JSON.stringify([tab, now.name, now.can, now.buttons, now.apps, now.reachable, now.types, now.needs_permission, isOff()]);
  if (wants !== shape) {
    shape = wants;
    build();
    cover();
  }
  document.title = now.name;
  document.body.classList.toggle("on", now.is_on === true);
  document.body.classList.toggle("has-song", Boolean(now.title));
  set("how", (how) => (how.textContent = [now.how, now.app].filter(Boolean).join(" · ")));
  set("title", (title) => (title.textContent = now.title ?? ""));
  set("by", (by) => (by.textContent = now.by ?? ""));
  set("power", (power) => power.setAttribute("aria-label", now.is_on ? "Turn off" : "Turn on"));
  set("play", (play) => {
    play.replaceChildren(icon(now.is_playing ? "pause" : "play"));
    play.setAttribute("aria-label", now.is_playing ? "Pause" : "Play");
  });
  for (const mute of document.querySelectorAll('[aria-label="Mute"]')) mute.classList.toggle("lit", now.is_muted === true);
  for (const app of document.querySelectorAll("[data-app]")) app.classList.toggle("lit", app.dataset.app === now.app);
  for (const input of document.querySelectorAll(".slider input")) {
    // Not under the finger of whoever moves it.
    if (now.volume === undefined || Date.now() - (input.touched ?? 0) < 1500) continue;
    input.value = now.volume;
    input.style.setProperty("--share", `${now.volume}%`);
  }
}

let picture;
function cover() {
  const url = picture && now?.cover === picture.of ? `url(data:image/jpeg;base64,${picture.picture})` : "";
  set("cover", (cover) => {
    cover.style.backgroundImage = url;
    cover.classList.toggle("empty", !url);
  });
  document.body.style.setProperty("--cover", url || "none");
}

function hears(said) {
  if (said.picture) picture = said;
  else now = said;
  if (!now) return;
  const { device, name, room } = now;
  if (mine.name !== name || mine.room !== room) {
    Object.assign(mine, { device, name, room });
    remember(mine);
  }
  draw();
  cover();
}

document.addEventListener("keydown", (event) => {
  if (!now || isOff() || event.ctrlKey || event.metaKey || event.altKey) return;
  let name = /^[0-9]$/.test(event.key) ? event.key : KEYS[event.key];
  if (event.key === " ") name = now.is_playing ? "pause" : "play";
  // A button that Tab has led to takes these for itself.
  if (["Enter", " "].includes(event.key) && document.activeElement?.tagName === "BUTTON") return;
  if (!name || !button(name)) return;
  event.preventDefault();
  if (event.repeat && way.asked.size) return;
  ask("press", name);
});
// Holding a button down opens no menu.
document.addEventListener("contextmenu", (event) => event.target.closest?.("input") || event.preventDefault());

function gone() {
  if (mine) forget(mine.id);
  document.body.className = "";
  document.body.style.setProperty("--cover", "none");
  const all = known();
  const one = (other) => make("button", { class: "app", on: { click: () => open(other) } }, label(other, all));
  const others = all.length ? make("div", { class: "others" }, ...all.map(one)) : undefined;
  const words = "In the app of your hub, open the TV or speaker. Select “Use phone as remote” and scan the new code.";
  main.replaceChildren(notice("This code no longer works", words, others));
}

function stands(how) {
  document.body.classList.toggle("waits", how === "closed");
  if (how === "unknown") gone();
  if (how === "closed" && !now && way?.tries > 2) {
    main.replaceChildren(notice("Can't reach your hub", "Connect your phone to the Wi-Fi at home. This page continues automatically."));
  }
}

/// Shows the device that an address leads to.
function start(path, hash) {
  const secret = keyIn(hash);
  const id = path.split("/").find(Boolean);
  way?.leave();
  [now, way, mine, picture, shape, tab] = [undefined, undefined, undefined, undefined, undefined, "remote"];
  if (!secret || !id) return gone();
  mine = { id, hash };
  const address = new URL(`/${id}/way`, location.href);
  address.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  address.hash = "";
  way = new Way(address, secret, { hears, stands });
}

/// Another one. The address changes as well, so that this is the one that is there the next time.
function open(one) {
  if (!one) return;
  history.replaceState(null, "", `/${one.id}${one.hash}`);
  document.body.classList.add("waits");
  set("name", (name) => (name.textContent = one.name));
  start(location.pathname, location.hash);
}

// Somebody has scanned another code in this browser, or opens one where this page already is.
window.addEventListener("storage", () => {
  shape = undefined;
  if (now) draw();
});
window.addEventListener("hashchange", () => start(location.pathname, location.hash));
start(location.pathname, location.hash);
