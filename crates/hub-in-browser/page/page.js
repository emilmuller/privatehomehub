// Loads the app and starts it. What it needs to know about this browser, it hears from here.
import start, { run } from "./hub_in_browser.js";

const says = document.getElementById("says");
const bar = document.getElementById("bar");

/// What people call this browser, such as "Chrome on Windows". The list of devices shows it.
function name() {
  const agent = navigator.userAgent;
  const find = (all) => all.find(([part]) => agent.includes(part))?.[1];
  const browser = find([
    ["Edg", "Edge"],
    ["OPR/", "Opera"],
    ["SamsungBrowser", "Samsung Internet"],
    ["Firefox", "Firefox"],
    ["FxiOS", "Firefox"],
    ["CriOS", "Chrome"],
    ["Chrome", "Chrome"],
    ["Safari", "Safari"],
  ]);
  const system = find([
    ["Windows", "Windows"],
    ["iPhone", "iPhone"],
    ["iPad", "iPad"],
    ["Android", "Android"],
    ["CrOS", "Chromebook"],
    ["Mac OS", "Mac"],
    ["Linux", "Linux"],
  ]);
  return `${browser ?? "Browser"}${system ? ` on ${system}` : ""}`;
}

/// How many milliseconds the clock of this computer is behind. Hubs only accept a passkey that was used just now.
async function behind() {
  try {
    const answer = await fetch("page.css", { method: "HEAD", cache: "no-store" });
    const right = Date.parse(answer.headers.get("date"));
    return Number.isNaN(right) ? 0 : right - Date.now();
  } catch {
    return 0;
  }
}

/// The app, and how much of it is here meanwhile.
async function app() {
  const answer = await fetch("hub_in_browser_bg.wasm");
  if (!answer.ok) throw new Error(`The app couldn't be loaded (${answer.status}).`);
  // How much it is once it is unpacked, which is what arrives here.
  const all = Number(document.documentElement.dataset.size);
  let loaded = 0;
  const counts = new TransformStream({
    transform(part, on) {
      loaded += part.length;
      if (all) bar.value = Math.min(1, loaded / all);
      on.enqueue(part);
    },
  });
  return new Response(answer.body.pipeThrough(counts), { headers: { "Content-Type": "application/wasm" } });
}

// A browser may keep a page that somebody has left, with everything in it.
addEventListener("pageshow", (shown) => shown.persisted && location.reload());

try {
  // Another page could show this one and lead somebody to press something in it.
  if (top !== self) throw new Error("The app doesn't open inside another page.");
  const [late] = await Promise.all([behind(), start({ module_or_path: app() })]);
  // Only for a home that has relays of its own.
  const relays = new URLSearchParams(location.hash.slice(1)).getAll("relay");
  run(name(), late, relays);
  const canvas = new MutationObserver(() => {
    if (!document.querySelector("canvas")) return;
    canvas.disconnect();
    document.getElementById("loading").remove();
  });
  canvas.observe(document.body, { childList: true, subtree: true });
  if (document.querySelector("canvas")) document.getElementById("loading").remove();
} catch (error) {
  console.error(error);
  says.textContent = "Couldn't load the app. Check your connection and reload the page.";
  bar.remove();
}
