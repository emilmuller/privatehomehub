// Seals what this guest says and shows, and opens what the others do. The same as `hub-call/src/keys.rs`, and
// `hub-line/src/disguise.rs` for how sealed pictures get through a browser. Runs where the frames are, in a worker.

export const Kind = { Voice: 0, Camera: 1, Screen: 2, ScreenSound: 3, Small: 4 };

const text = new TextEncoder();
const SALT = text.encode("private home hub, a call, version 1");
/** The epoch and the number in front of what is sealed. */
const HEAD = 5;
const PROOF = 16;
/** Whose it is, what it is and when it was recorded, in the open. */
const NOTE = 8;
/** Behind every picture is how it is compressed. The same numbers as in `hub-video/src/coding.rs`. */
const H264 = 0;

const isPicture = (kind) => kind === Kind.Camera || kind === Kind.Screen || kind === Kind.Small;

const START = [0, 0, 0, 1];
const SEQUENCE = [0x67, 0x42, 0xe0, 0x1f, 0xda, 0x01, 0x40, 0x16, 0xe4];
const PICTURE = [0x68, 0xce, 0x38, 0x80];
const WHOLE = [0x65, 0x88, 0x80];
const CHANGE = [0x41, 0x9a, 0x02];
const END = 0x80;

/** Dresses something sealed up as a picture, because browsers look into pictures before they send them. */
export function putOn(isWhole, contents) {
  const all = new Uint8Array(contents.length * 1.5 + 64);
  let at = 0;
  const add = (...parts) => parts.forEach((part) => (all.set(part, at), (at += part.length)));
  if (isWhole) add(START, SEQUENCE, START, PICTURE);
  add(START, isWhole ? WHOLE : CHANGE);
  let zeros = 0;
  for (let index = 0; index <= contents.length; index++) {
    const byte = index < contents.length ? contents[index] : END;
    if (zeros === 2 && byte <= 3) {
      all[at++] = 3;
      zeros = 0;
    }
    all[at++] = byte;
    zeros = byte === 0 ? zeros + 1 : 0;
  }
  return all.slice(0, at);
}

export function takeOff(picture) {
  const has = (at, bytes) => bytes.every((byte, index) => picture[at + index] === byte);
  let at = 0;
  while (at < picture.length && !(has(at, START) && (has(at + 4, WHOLE) || has(at + 4, CHANGE)))) at++;
  at += START.length + WHOLE.length;
  if (at >= picture.length) return null;
  const contents = new Uint8Array(picture.length - at);
  let [length, zeros] = [0, 0];
  for (; at < picture.length; at++) {
    const byte = picture[at];
    if (zeros === 2 && byte === 3) {
      zeros = 0;
      continue;
    }
    contents[length++] = byte;
    zeros = byte === 0 ? zeros + 1 : 0;
  }
  return contents[length - 1] === END ? contents.subarray(0, length - 1) : null;
}

function nonce(number) {
  const nonce = new Uint8Array(12);
  new DataView(nonce.buffer).setUint32(8, number);
  return nonce;
}

function followed(frame, byte) {
  const all = new Uint8Array(frame.byteLength + 1);
  all.set(new Uint8Array(frame));
  all[frame.byteLength] = byte;
  return all;
}

/**
 * Reads the time on the frames of one stream. Browsers begin to count anywhere, and somewhere else for each stream. The
 * others want one time for all of them, which begins at zero.
 */
export function clock() {
  let start = null;
  return (stamp) => {
    // Whatever took the least time to get here says best when that was.
    const began = (stamp - Math.round(performance.now() * 90)) | 0;
    if (start === null || ((began - start) | 0) > 0) start = began;
    return (stamp - start) >>> 0;
  };
}

/** What cannot be changed on the way although everybody can read it. */
function label(epoch, number, time, back) {
  const label = new DataView(new ArrayBuffer(HEAD + 5));
  label.setUint8(0, epoch);
  label.setUint32(1, number);
  label.setUint32(HEAD, time);
  label.setUint8(HEAD + 4, back);
  return label.buffer;
}

/** Which numbers came already, so that nobody can play a recording of an earlier moment into the call. */
class Seen {
  next = 0;
  recent = new Set();
  add(number) {
    if (number < this.next - 128 || this.recent.has(number)) return false;
    this.recent.add(number);
    this.next = Math.max(this.next, number + 1);
    if (this.recent.size > 512) this.recent.forEach((old) => old < this.next - 128 && this.recent.delete(old));
    return true;
  }
}

/** Everybody in the call seals with a key of their own, and all of them come from the one of the group. */
export class Keys {
  /** By epoch: the secret that all others come from. */
  #secrets = new Map();
  #keys = new Map();
  #epoch = null;
  #numbers = new Map();
  #seen = new Map();
  #part;

  /** `part` is this guest. */
  constructor(part) {
    this.#part = part;
  }

  /** Somebody came or went. Earlier keys still open what is on its way. */
  async renew(epoch, secret) {
    if (this.#epoch === epoch && this.#secrets.has(epoch)) return;
    this.#secrets.set(epoch, await crypto.subtle.importKey("raw", secret, "HKDF", false, ["deriveKey"]));
    this.#epoch = epoch;
    for (const key of this.#keys.keys()) if (key.startsWith(`${epoch} `)) this.#keys.delete(key);
    for (const old of [...this.#secrets.keys()].slice(0, -4)) this.#secrets.delete(old);
  }

  #key(epoch, part, kind) {
    const name = `${epoch} ${kind} ${part}`;
    if (!this.#keys.has(name)) {
      const secret = this.#secrets.get(epoch);
      if (!secret) return null;
      const how = { name: "HKDF", hash: "SHA-384", salt: SALT, info: new Uint8Array([...part, kind]) };
      const key = crypto.subtle.deriveKey(how, secret, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
      this.#keys.set(name, key);
    }
    return this.#keys.get(name);
  }

  /** Returns the note and the sealed frame, or nothing before there is a key. */
  async seal(kind, frame, time, back) {
    if (this.#epoch === null) return null;
    const epoch = this.#epoch;
    const key = await this.#key(epoch, this.#part, kind);
    const number = this.#numbers.get(kind) ?? 0;
    this.#numbers.set(kind, number + 1);
    const how = { name: "AES-GCM", iv: nonce(number), additionalData: label(epoch, number, time, back) };
    const packed = isPicture(kind) ? followed(frame, H264) : frame;
    const sealed = new Uint8Array(await crypto.subtle.encrypt(how, key, packed));
    const all = new Uint8Array(NOTE + HEAD + sealed.length);
    const view = new DataView(all.buffer);
    view.setUint8(2, kind);
    view.setUint8(3, back);
    view.setUint32(4, time);
    view.setUint8(NOTE, epoch);
    view.setUint32(NOTE + 1, number);
    all.set(sealed, NOTE + HEAD);
    return all;
  }

  /** The frame, or nothing if it is not from whom it says. `partOf` knows who sits where. */
  async open(all, partOf) {
    if (!all || all.length < NOTE + HEAD + PROOF) return null;
    const view = new DataView(all.buffer, all.byteOffset, all.byteLength);
    const [whose, kind, back] = [view.getUint16(0), view.getUint8(2), view.getUint8(3)];
    const [time, epoch, number] = [view.getUint32(4), view.getUint8(NOTE), view.getUint32(NOTE + 1)];
    const part = partOf(whose);
    const key = part && (await this.#key(epoch, part, kind));
    if (!key) return null;
    const how = { name: "AES-GCM", iv: nonce(number), additionalData: label(epoch, number, time, back) };
    try {
      const frame = await crypto.subtle.decrypt(how, key, all.subarray(NOTE + HEAD));
      const stream = `${kind} ${part}`;
      if (!this.#seen.has(stream)) this.#seen.set(stream, new Seen());
      if (!this.#seen.get(stream).add(number)) return null;
      if (!isPicture(kind)) return frame;
      return new Uint8Array(frame).at(-1) === H264 ? frame.slice(0, -1) : null;
    } catch {
      return null;
    }
  }
}
