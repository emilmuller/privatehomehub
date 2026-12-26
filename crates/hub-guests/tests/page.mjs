// Runs the scripts of the page outside a browser, so that `page.rs` can compare them with the apps. Every line that
// comes in is a question, `[what, ...with]`, and gets one line back. Bytes are text in both directions.

import { createInterface } from "node:readline";

import { guestId, openForMe, pack, readGuest, readLink, toBytes, toText, unpack } from "../page/link.js";
import { Keys, clock, putOn, takeOff } from "../page/seal.js";

const answers = {
  async link(code) {
    const link = await readLink(code);
    return link && { id: toText(link.id), door: toText(link.door), relay: link.relay };
  },
  async guest(code, seed, me) {
    const [link, guest] = [await readLink(code), await readGuest(null, toBytes(seed))];
    return { id: toText(await guestId(link, toBytes(me))), key: toText(guest.pair.publicKey) };
  },
  async seal(code, key, place, bytes, what) {
    return toText(await (await readLink(code)).keys[key].seal([place, toBytes(bytes)], await pack(what)));
  },
  async open(code, key, place, bytes, sealed) {
    return unpack(await (await readLink(code)).keys[key].open([place, toBytes(bytes)], toBytes(sealed)));
  },
  async room(code, seed, id, sealed) {
    const link = await readLink(code);
    return openForMe(link, await readGuest(link, toBytes(seed)), toBytes(id), toBytes(sealed));
  },
  async sealFrame(epoch, secret, part, kind, frame, time, back) {
    const keys = new Keys(toBytes(part));
    await keys.renew(epoch, toBytes(secret));
    return toText(await keys.seal(kind, toBytes(frame), time, back));
  },
  async openFrame(epoch, secret, part, all) {
    const keys = new Keys(new Uint8Array(16));
    await keys.renew(epoch, toBytes(secret));
    const frame = await keys.open(toBytes(all), () => toBytes(part));
    return frame && toText(new Uint8Array(frame));
  },
  /** What a stream says about pictures that come right away, by when they were filmed. */
  async times(first, all) {
    const read = clock();
    const began = performance.now();
    const now = () => Math.round((performance.now() - began) * 90);
    // The clock only sees what comes. So this waits until each of them is due.
    const times = [];
    for (const at of all) {
      while (now() < at) await new Promise((done) => setTimeout(done, 1));
      times.push(read((first + at) % 2 ** 32) - Math.round(began * 90));
    }
    return times;
  },
  putOn: async (isWhole, contents) => toText(putOn(isWhole, toBytes(contents))),
  takeOff: async (picture) => toText(takeOff(toBytes(picture))),
};

for await (const line of createInterface({ input: process.stdin })) {
  const [what, ...rest] = JSON.parse(line);
  const answer = await answers[what](...rest).catch((error) => ({ error: String(error) }));
  console.log(JSON.stringify(answer ?? null));
}
