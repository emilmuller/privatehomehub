// The page of a guest: who they are, waiting until somebody lets them in, and the call.

import { Call, canSeal } from "./call.js";
import { Door } from "./door.js";
import { readLink, toBytes, toText } from "./link.js";
import { Media } from "./media.js";
import { MiniWindow, canBeMini } from "./mini.js";
import { Kind } from "./seal.js";
import { Tiles, dress } from "./tiles.js";

const found = {};
/** An element of the page, also while it is in the mini window. */
const $ = (id) => (found[id] ??= document.getElementById(id));
const GIVING = [...document.querySelectorAll("[data-gives]")];
const KINDS = { voice: Kind.Voice, camera: Kind.Camera, screen: Kind.Screen };
const NAMES = { voice: ["mic-on", "mic-off"], camera: ["video-call", "video-off"], screen: ["screen-share", "screen-share"] };
const LABELS = {
  voice: ["Turn off microphone", "Turn on microphone"],
  camera: ["Turn off camera", "Turn on camera"],
  screen: ["Stop sharing", "Share screen"],
};
/** How long a line may be broken before it is worth making another one, and how long one has to begin. */
const PATIENCE = 4_000;
const BEGINS = 12_000;

const media = new Media();
let door;
/** What the hub said last. */
let hub = {};
let card = {};
let room;
/** The call this guest is in, or is about to be. */
let going;
/** Whether the person asked to join, and has not left. */
let asks = false;
const mini = new MiniWindow($("call"), () => going?.tiles.settle());

// What is seen

function view(name) {
  document.body.dataset.view = name;
  mini.offer(name === "call");
  if (name !== "call") mini.close();
}

function message(title, text = "", button = "", then) {
  $("message-title").textContent = title;
  $("message-text").textContent = text;
  $("again").textContent = button;
  $("again").hidden = !button;
  $("again").onclick = then;
  view("message");
}

const name = () => $("name").value.trim();

function buttons() {
  for (const button of GIVING) {
    const kind = button.dataset.gives;
    const on = kind === "voice" ? media.gives.voice : !!media.tracks[kind];
    button.querySelector("use").setAttribute("href", `icons.svg#${NAMES[kind][on ? 0 : 1]}`);
    button.classList.toggle("off", !on && kind !== "screen");
    button.classList.toggle("on", on && kind === "screen");
    button.title = LABELS[kind][on ? 0 : 1];
    button.setAttribute("aria-label", button.title);
    button.hidden = kind === "screen" && !navigator.mediaDevices?.getDisplayMedia;
  }
  const { camera } = media.tracks;
  for (const video of [$("preview"), $("self")]) {
    if (video.srcObject?.getTracks()[0] !== (camera ?? undefined)) {
      video.srcObject = camera ? new MediaStream([camera]) : null;
    }
    video.parentElement.classList.toggle("dark", !camera);
  }
  for (const face of [$("own-face"), $("mine-face")]) dress(face, name() || "?");
}

function when(seconds) {
  const date = new Date(seconds * 1000);
  const isToday = date.toDateString() === new Date().toDateString();
  const time = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const day = date.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
  return isToday ? `at ${time}` : `on ${day} at ${time}`;
}

/** Shows how far this guest is. */
function show() {
  const { stage } = hub;
  $("title").textContent = card.title || "Join the meeting";
  $("call-title").textContent = room?.title || card.title || "";
  document.title = card.title || "Join a meeting";
  $("host").textContent = card.host ? `${card.host} invited you` : "";
  $("host").hidden = !card.host;

  const again = () => {
    view("lobby");
    show();
  };
  if (stage === "expired") {
    stop();
    return message("This meeting link has expired", "Ask the person who invited you for a new one.");
  }
  if (stage === "denied") {
    stop();
    return message("You can't join this meeting", "Someone in the meeting denied your request.");
  }
  if (stage === "removed") {
    stop();
    return message("You were removed from the meeting");
  }
  if (asks && stage === "full") {
    hang();
    return message("The meeting is full", "Try again when someone has left.", "Try again", ask);
  }
  if (asks && stage === "ended") {
    hang();
    asks = false;
    return message("The meeting has ended", "", "Join again", again);
  }
  if (asks && stage === "admitted" && going) return view("call");
  if (document.body.dataset.view !== "message" || asks) view("lobby");

  const isEarly = stage === "early";
  $("lobby").classList.toggle("waiting", asks);
  $("join").disabled = !stage || isEarly;
  $("join").textContent = stage ? "Ask to join" : "Connecting";
  const early = Math.round((hub.starts - hub.opens) / 60);
  const starts =
    isEarly && hub.starts
      ? `The meeting starts ${when(hub.starts)}. You can ask to join ${early} minutes before.`
      : "";
  $("waits").textContent = !asks
    ? ""
    : isEarly
      ? starts
      : stage === "admitted"
        ? "Waiting for the meeting to start"
        : hub.is_running
          ? "You'll join when someone lets you in"
          : "The meeting hasn't started yet. You'll join when someone lets you in";
  if (!asks && isEarly) $("host").textContent = [$("host").textContent, starts].filter(Boolean).join(". ");
  $("host").hidden = !$("host").textContent;
}

function state(text) {
  $("state").textContent = text;
}

// What happens

const visitor = () => ({ name: name(), part: going ? toText(going.part) : null, gives: media.gives, opens: ["h264"] });

/** The person wants to join. */
async function ask() {
  if (!name()) return $("name").focus();
  localStorage.setItem("name", name());
  media.start();
  asks = true;
  view("lobby");
  buttons();
  if (hub.stage === "admitted") await connect();
  else await door.introduce(visitor());
  show();
}

/** Makes a line to the hub, or another one if the last one broke. */
async function connect() {
  const before = going;
  going?.call.close();
  const part = crypto.getRandomValues(new Uint8Array(16));
  const call = new Call({ part, servers: hub.servers ?? [] });
  const now = { part, call, seats: new Map(), slots: new Map(), limits: {}, wasConnected: false };
  going = now;
  now.tiles = new Tiles($("tiles"), media.start(), (cameras, screens) => call.wish(cameras, screens));
  before?.tiles.close();
  now.again = setTimeout(() => going === now && connect(), BEGINS);
  call.addEventListener("way", ({ detail }) => going === now && way(now, detail));
  call.addEventListener("others", ({ detail }) => going === now && others(now, detail));
  give();
  const offer = await call.offer();
  if (going !== now) return;
  state(before ? "Reconnecting" : "Connecting");
  await door.introduce(visitor(), offer);
}

function way(now, state_) {
  clearTimeout(now.again);
  if (state_ === "connected") {
    now.wasConnected = true;
    state("");
    people();
  } else if (state_ !== "closed") {
    if (now.wasConnected) state("Reconnecting");
    const wait = state_ === "failed" ? 500 : now.wasConnected ? PATIENCE : BEGINS;
    now.again = setTimeout(() => going === now && connect(), wait);
  }
}

/** Sends what the person gives, and tells the others. */
function give() {
  if (!going) return;
  const { voice, camera, screen } = media.tracks;
  going.call.give(KINDS.voice, voice ?? media.quiet);
  going.call.give(KINDS.camera, camera);
  going.call.give(Kind.Small, camera);
  going.call.give(KINDS.screen, screen);
}

/** The hub says who sits where, and how much of this guest's camera anybody can use. */
function others(now, { seats, slots, notice }) {
  now.seats = new Map([...seats].map(([seat, part]) => [toText(new Uint8Array(part)), seat]));
  now.slots = slots;
  now.call.knows([...seats]);
  limit(now, Kind.Camera, notice?.camera, 2_500_000, notice?.height);
  limit(now, Kind.Screen, notice?.screen, 3_000_000);
  people();
}

function limit(now, kind, bits, most, height) {
  if (bits === undefined) return;
  const maxBitrate = Math.min(most, Math.max(150_000, bits));
  const active = height === undefined || height > 0;
  const { height: full = 720 } = media.tracks.camera?.getSettings() ?? {};
  // Nobody needs more lines than somebody draws. Whole steps look best.
  const scaleResolutionDownBy = height > 0 ? [3, 2, 1.5].find((step) => full / step >= height) ?? 1 : 1;
  const before = now.limits[kind];
  const isSame = before && before.active === active && before.scaleResolutionDownBy === scaleResolutionDownBy;
  if (isSame && Math.abs(before.maxBitrate - maxBitrate) < before.maxBitrate / 7) return;
  now.limits[kind] = { maxBitrate, active, ...(height !== undefined && { scaleResolutionDownBy }) };
  now.call.limit(kind, now.limits[kind]);
}

/** Shows everybody else. */
function people() {
  if (!going || !room) return;
  const me = toText(going.part);
  const all = room.people.filter(({ part }) => part !== me);
  going.tiles.show(all.map((person) => ({ ...person, seat: going.seats.get(person.part) })), going.slots);
}

/** Leaves the call, but not the page. */
function hang() {
  clearTimeout(going?.again);
  going?.tiles.close();
  going?.call.close();
  going = undefined;
}

function stop() {
  hang();
  asks = false;
  media.close();
}

async function leave() {
  hang();
  asks = false;
  // Whoever comes back is somebody new for the hub.
  [hub, room] = [{ ...hub, stage: "open" }, undefined];
  await door.leave();
  message("You left the meeting", "", "Join again", () => {
    media.set("camera", media.wants.camera);
    media.set("voice", media.wants.voice);
    view("lobby");
    show();
  });
  media.close();
  buttons();
}

async function told({ detail }) {
  hub = detail;
  // The hub has forgotten this guest, because it started again or heard nothing for a while.
  if (asks && hub.stage === "open") await door.introduce(visitor());
  if (asks && hub.stage === "admitted" && hub.is_running && !going) await connect();
  show();
}

async function knows({ detail }) {
  room = detail;
  room.people.forEach((person) => (person.gives ??= {}));
  await going?.call.knows(undefined, { epoch: room.epoch, secret: toBytes(room.key) });
  people();
  show();
}

// The beginning

async function begin() {
  const link = await readLink(location.hash.slice(1));
  if (!link) {
    return message("This meeting link isn't complete", "Copy the whole link from the invitation and open it again.");
  }
  if (!canSeal) {
    return message(
      "Your browser can't encrypt this meeting",
      "Update it, or open the link in Chrome, Edge, Firefox or Safari.",
    );
  }
  $("name").value = localStorage.getItem("name") ?? "";
  view("lobby");
  show();
  buttons();
  media.set("camera", true).then(() => media.set("voice", true));

  // As long as this tab is open, it is the same guest, also after a reload.
  const place = `guest ${toText(link.id)}`;
  const seed = sessionStorage.getItem(place) ?? toText(crypto.getRandomValues(new Uint8Array(32)));
  sessionStorage.setItem(place, seed);
  door = await Door.open(link, toBytes(seed));
  door.addEventListener("card", ({ detail }) => {
    card = detail;
    show();
  });
  door.addEventListener("stage", told);
  door.addEventListener("room", knows);
  door.addEventListener("answer", ({ detail }) => {
    if (going && detail.part === toText(going.part)) going.call.answer(detail.sdp).then(() => way(going, "connecting"));
  });
  door.addEventListener("reach", ({ detail }) => {
    document.body.classList.toggle("unreachable", !detail);
    if (!detail && !going) $("waits").textContent = "Can't connect to the meeting. Trying again";
    else show();
  });
}

$("form").onsubmit = (event) => {
  event.preventDefault();
  ask();
};
$("name").oninput = buttons;
$("cancel").onclick = () => {
  asks = false;
  hub = { ...hub, stage: hub.stage === "waiting" ? "open" : hub.stage };
  door.leave();
  show();
};
$("leave").onclick = leave;
$("mini").hidden = !canBeMini;
$("mini").onclick = () => mini.open();
$("back").onclick = () => mini.close();
for (const button of GIVING) {
  const kind = button.dataset.gives;
  button.onclick = () => media.set(kind, kind === "voice" ? !media.gives.voice : !media.tracks[kind]);
}
media.addEventListener("change", () => {
  buttons();
  give();
  if (asks) door?.introduce(visitor());
});
media.addEventListener("trouble", ({ detail }) => {
  $("trouble").textContent = detail ?? "";
  if (going) state(detail ?? "");
});
setInterval(() => document.body.style.setProperty("--level", media.level.toFixed(2)), 100);
addEventListener("pagehide", () => {
  going?.call.close();
  door?.close();
});
// Everything was closed when the person left the page. The browser may still show it as it was.
addEventListener("pageshow", ({ persisted }) => persisted && location.reload());
addEventListener("hashchange", () => location.reload());
begin();
