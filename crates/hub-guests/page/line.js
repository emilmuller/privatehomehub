// The connection to the hub, which this page comes from. It is made again whenever it breaks.

import { ed25519 } from "./vendor/noble.js";
import { join } from "./link.js";

/** The same as in `hub-guests/src/door.rs`. */
const QUESTION = new TextEncoder().encode("private home hub, a guest, version 2");
const LONGEST_WAIT = 10_000;

export class Line {
  #secret;
  #socket;
  #heard;
  #tries = 0;
  #isOpen = false;
  #closed = false;
  /** This browser, as the hub knows it. */
  me;

  /** `heard` gets what comes. `opened` is called whenever the connection works again. */
  constructor(secret, { heard, opened }) {
    this.#secret = secret;
    this.#heard = heard;
    this.opened = opened;
    this.me = ed25519.getPublicKey(secret);
    this.#connect();
  }

  #connect() {
    const address = new URL("way", location.href);
    address.protocol = address.protocol === "http:" ? "ws:" : "wss:";
    const socket = new WebSocket(address);
    socket.binaryType = "arraybuffer";
    socket.onmessage = ({ data }) => this.#came(socket, new Uint8Array(data));
    socket.onclose = () => this.#socket === socket && this.#again();
    this.#isOpen = false;
    this.#socket = socket;
  }

  #again() {
    this.#isOpen = false;
    if (this.#closed) return;
    const wait = Math.min(500 * 2 ** this.#tries++, LONGEST_WAIT) * (0.75 + Math.random() / 2);
    setTimeout(() => !this.#closed && this.#connect(), wait);
  }

  #came(socket, data) {
    if (this.#isOpen) return this.#heard(data);
    // The first thing is a question that only this browser can answer, so nobody else can take its place.
    socket.send(join(this.me, ed25519.sign(join(QUESTION, data), this.#secret)));
    this.#isOpen = true;
    this.#tries = 0;
    this.opened?.();
  }

  send(data) {
    if (this.#isOpen && this.#socket.readyState === WebSocket.OPEN) this.#socket.send(data);
  }

  close() {
    this.#closed = true;
    this.#socket.close();
  }
}
