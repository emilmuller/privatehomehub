// Stands between the camera and the network, and between the network and the screen. Frames only pass sealed on one
// side and open on the other. Whatever cannot be sealed or opened does not pass at all.

import { Keys, Kind, clock, putOn, takeOff } from "./seal.js";

let keys;
/** By seat: which part of the call sits there. */
let seats = new Map();

self.onmessage = async ({ data }) => {
  if (data.part) keys = new Keys(data.part);
  if (data.seats) seats = new Map(data.seats);
  if (data.key) await keys.renew(data.key.epoch, data.key.secret);
  // Browsers that do not know the transforms of the standard yet give the two ends themselves.
  if (data.readable) pass(data);
};

self.onrtctransform = ({ transformer }) =>
  pass({ readable: transformer.readable, writable: transformer.writable, ...transformer.options });

function pass({ readable, writable, kind }) {
  const transform = kind === undefined ? open : seal(kind);
  readable.pipeThrough(new TransformStream({ transform })).pipeTo(writable).catch(() => {});
}

const isPicture = (frame) => "type" in frame && frame.type !== undefined;

function seal(kind) {
  // How many pictures ago the last one was that others build on.
  let since = 0;
  const read = clock();
  return async (frame, passed) => {
    const about = frame.getMetadata();
    let time = (about.rtpTimestamp ?? frame.timestamp) >>> 0;
    let back = 0;
    if (kind !== Kind.Voice && kind !== Kind.ScreenSound) {
      const isSpare = (about.temporalIndex ?? 0) > 0;
      since += 1;
      if (frame.type !== "key") back = Math.min(since, 255);
      if (!isSpare) since = 0;
      time = read(time);
    }
    const sealed = await keys?.seal(kind, frame.data, time, back);
    if (!sealed) return;
    frame.data = (isPicture(frame) ? putOn(back === 0, sealed) : sealed).buffer;
    passed.enqueue(frame);
  };
}

async function open(frame, passed) {
  const data = new Uint8Array(frame.data);
  const opened = await keys?.open(isPicture(frame) ? takeOff(data) : data, (seat) => seats.get(seat));
  if (!opened) return;
  frame.data = opened;
  passed.enqueue(frame);
}
