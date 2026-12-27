// Stands between the page and the hub for what a browser has to get on its own: videos, of which it wants one part after
// the other, and downloads, which can be larger than the memory. It asks the page what an address means, because only
// the page has the link.

import { answer } from "./offers.js";

addEventListener("install", () => skipWaiting());
addEventListener("activate", (event) => event.waitUntil(clients.claim()));

addEventListener("fetch", (event) => {
  const [, shared, at, id] = new URL(event.request.url).pathname.split("/");
  if (shared === "shared" && at === "at") event.respondWith(give(id, event.request));
});

// The page says this now and then during a download. A browser would stop a worker that hears nothing for a while.
addEventListener("message", () => {});

async function give(id, request) {
  const pages = await clients.matchAll({ type: "window", includeUncontrolled: true });
  const offer = (await Promise.all(pages.map((page) => offered(page, id)))).find(Boolean);
  if (!offer) return new Response(null, { status: 404 });
  return answer(offer, request.headers.get("range") ?? "", (progress) => {
    for (const page of pages) page.postMessage({ id, progress });
  });
}

function offered(page, id) {
  return new Promise((done) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = ({ data }) => done(data);
    // Another page with this worker may be asleep.
    setTimeout(done, 3000);
    page.postMessage({ id }, [port2]);
  });
}
