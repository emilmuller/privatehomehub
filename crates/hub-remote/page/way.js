// The way to the hub: one WebSocket, in which everything is sealed with the key from the code that somebody scanned. The
// other end is `src/seal.rs`. Browsers only have ciphers of their own for pages with a certificate, which a hub at home
// can't have, so the cipher comes with the page.

import { cipher } from "./cipher.js";

const HELLO = 16;
const NONCE = 12;
/// What a code begins with.
const VERSION = 1;
const [OF_HUB, OF_PHONE] = [1, 2];
/// Nobody wants a press from a moment ago once the hub is there again.
const STALE = 2500;
/// The hub closes with this if the code doesn't work (any more).
const UNKNOWN = 4001;

/// The key behind the `#` of the address. Nothing if it isn't one.
export function keyIn(hash) {
  const text = hash.replace(/^#/, "").replaceAll("-", "+").replaceAll("_", "/");
  try {
    const bytes = Uint8Array.from(atob(text), (letter) => letter.charCodeAt(0));
    return bytes.length === 33 && bytes[0] === VERSION ? bytes.slice(1) : undefined;
  } catch {
    return undefined;
  }
}

/// Seals what one side says and opens what the other one says. Each message only fits in its place of this one talk, so
/// nobody can say something again that they have recorded.
export class Seal {
  constructor(key, hub, phone, side = OF_PHONE) {
    Object.assign(this, { key, side, said: 0, heard: 0 });
    this.hellos = new Uint8Array([...hub, ...phone]);
  }

  place(side, number) {
    const place = new Uint8Array(this.hellos.length + 9);
    place.set(this.hellos);
    place[this.hellos.length] = side;
    new DataView(place.buffer).setBigUint64(this.hellos.length + 1, BigInt(number));
    return place;
  }

  seal(what) {
    const nonce = crypto.getRandomValues(new Uint8Array(NONCE));
    const plain = new TextEncoder().encode(JSON.stringify(what));
    const sealed = cipher(this.key, nonce, this.place(this.side, this.said++)).encrypt(plain);
    const message = new Uint8Array(NONCE + sealed.length);
    message.set(nonce);
    message.set(sealed, NONCE);
    return message;
  }

  /// Throws if it isn't from the other side.
  open(message) {
    const other = this.side === OF_PHONE ? OF_HUB : OF_PHONE;
    const place = this.place(other, this.heard++);
    const plain = cipher(this.key, message.slice(0, NONCE), place).decrypt(message.slice(NONCE));
    return JSON.parse(new TextDecoder().decode(plain));
  }
}

export class Way {
  /// `hears` gets how the device is. `stands` gets `open`, `closed` or `unknown`.
  constructor(address, key, { hears, stands }) {
    Object.assign(this, { address, key, hears, stands, number: 0, tries: 0, waits: [], asked: new Map() });
    document.addEventListener("visibilitychange", () => this.comesBack());
    window.addEventListener("online", () => this.begin());
    this.begin();
  }

  /// A phone that was in a pocket has lost its connection, and often doesn't know it yet.
  comesBack() {
    if (document.visibilityState === "hidden") {
      this.left = Date.now();
    } else if (!this.seal || Date.now() - (this.left ?? 0) > 5000) {
      this.begin();
    }
  }

  /// Nobody needs it any more.
  leave() {
    this.isOver = true;
    clearTimeout(this.again);
    const before = this.socket;
    this.socket = undefined;
    before?.close();
    this.ends();
  }

  begin() {
    if (this.isOver) return;
    clearTimeout(this.again);
    const before = this.socket;
    this.socket = undefined;
    before?.close();
    this.ends();
    const socket = new WebSocket(this.address);
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    // One that leads nowhere says so only after a minute.
    const waits = setTimeout(() => socket === this.socket && !this.seal && this.begin(), 4000 + 2000 * this.tries);
    socket.addEventListener("message", ({ data }) => {
      if (socket !== this.socket) return;
      const message = new Uint8Array(data);
      if (!this.seal) {
        const phone = crypto.getRandomValues(new Uint8Array(HELLO));
        this.seal = new Seal(this.key, message, phone);
        const hello = this.seal.seal({});
        const first = new Uint8Array(HELLO + hello.length);
        first.set(phone);
        first.set(hello, HELLO);
        socket.send(first);
        return;
      }
      try {
        this.hear(this.seal.open(message));
      } catch {
        socket.close();
      }
    });
    socket.addEventListener("close", ({ code }) => {
      clearTimeout(waits);
      if (socket !== this.socket) return;
      this.ends();
      if (code === UNKNOWN) {
        this.isOver = true;
        return this.stands("unknown");
      }
      this.tries += 1;
      this.stands("closed");
      if (document.visibilityState === "visible") {
        this.again = setTimeout(() => this.begin(), Math.min(250 * 2 ** this.tries, 4000));
      }
    });
  }

  ends() {
    this.seal = undefined;
    this.isOpen = false;
    for (const done of this.asked.values()) done();
    this.asked.clear();
  }

  hear({ now, done, problem }) {
    if (now) {
      if (!this.isOpen) {
        [this.isOpen, this.tries] = [true, 0];
        this.stands("open");
        const waits = this.waits.splice(0).filter(({ at }) => Date.now() - at < STALE);
        for (const { command, done } of waits) this.send(command, done);
      }
      this.hears(now);
    }
    if (done !== undefined) {
      this.asked.get(done)?.(problem);
      this.asked.delete(done);
    }
  }

  send(command, done) {
    const number = this.number++;
    this.asked.set(number, done);
    this.socket.send(this.seal.seal({ number, ...command }));
  }

  /// Ends when it's done, with what went wrong if something did.
  ask(name, to) {
    const command = to === undefined ? { do: name } : { do: name, to };
    return new Promise((done) => {
      if (this.isOpen) this.send(command, done);
      else {
        this.waits.push({ command, done, at: Date.now() });
        this.comesBack();
      }
    });
  }
}
