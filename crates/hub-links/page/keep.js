// Videos and downloads, which a browser gets on its own through the worker in `through.js`. Where there is no worker,
// such as in the browsers that are a part of other apps, everything goes through the memory.

import { answer, together } from "./offers.js";
import { streamOf } from "./zip.js";

const offers = new Map();
const isApple = navigator.vendor?.startsWith("Apple") ?? false;
/** An iPhone or iPad, where photos get into the library with the share sheet and in no other way. */
const hasShareSheet = isApple && navigator.maxTouchPoints > 1 && Boolean(navigator.canShare);

const worker = (async () => {
  const workers = navigator.serviceWorker;
  if (!workers) return false;
  workers.addEventListener("message", ({ data: { id, progress }, ports: [port] }) => {
    if (progress) offers.get(id)?.says(progress);
    else port?.postMessage(offers.get(id)?.offer ?? null);
  });
  try {
    await workers.register("through.js", { type: "module" });
    if (workers.controller) return true;
    const taken = new Promise((done) => workers.addEventListener("controllerchange", () => done(true), { once: true }));
    // Somebody who reloads a page with Shift wants it without a worker.
    return await Promise.race([taken, new Promise((done) => setTimeout(done, 3000, false))]);
  } catch {
    return false;
  }
})();

function address(offer, says) {
  const id = crypto.randomUUID();
  offers.set(id, { offer, says });
  return { id, url: `/shared/at/${id}/${encodeURIComponent(offer.name)}` };
}

/** An address for a video or a sound. `signal` says when nobody needs it any more. */
export async function play(link, file, signal) {
  const offer = { link, files: [file], name: file.name };
  if (await worker) {
    const { id, url } = address(offer, () => {});
    signal.addEventListener("abort", () => offers.delete(id));
    return url;
  }
  const all = await (await answer(offer, "", () => {})).blob();
  const url = URL.createObjectURL(all);
  signal.addEventListener("abort", () => URL.revokeObjectURL(url));
  return url;
}

function click(url, name) {
  const link = document.createElement("a");
  [link.href, link.download] = [url, name];
  link.click();
}

/** Something that is ready, but needs one more tap: a phone only shares what somebody just asked for. */
export class NeedsTap {
  constructor(files) {
    this.files = files;
  }

  async share() {
    await navigator.share({ files: this.files }).catch((error) => {
      if (error.name !== "AbortError") throw error;
    });
  }
}

/** Saves files, several of them as one ZIP file. `says` hears how far it is. */
export async function save(link, files, name, says) {
  const offer = { link, files, name, saves: true };
  if (!isApple && (await worker)) {
    return new Promise((done, failed) => {
      const { id, url } = address(offer, (progress) => {
        says(progress);
        if (!progress.done && !progress.failed) return;
        clearInterval(awake);
        frame.remove();
        offers.delete(id);
        if (progress.done) done();
        else failed(new Error("The download stopped"));
      });
      const awake = setInterval(async () => (await navigator.serviceWorker.ready).active.postMessage(""), 10_000);
      const frame = document.createElement("iframe");
      frame.hidden = true;
      frame.src = url;
      document.body.append(frame);
    });
  }
  let stopped = false;
  const hears = (progress) => {
    stopped ||= Boolean(progress.failed);
    says(progress);
  };
  const made = files.length > 1 ? new Response(streamOf(together(offer, hears))) : await answer(offer, "", hears);
  if (!made.ok || stopped) throw new Error("The download stopped");
  const type = files.length > 1 ? "application/zip" : files[0].mime;
  const all = new File([await made.blob()], name, { type });
  if (hasShareSheet && navigator.canShare({ files: [all] })) {
    const share = new NeedsTap([all]);
    try {
      return await share.share();
    } catch {
      return share;
    }
  }
  const url = URL.createObjectURL(all);
  click(url, name);
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
