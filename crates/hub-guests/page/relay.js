// A connection to a relay of iroh. The hub at home cannot be called from the internet, but it can call out, so both
// meet there. The relay passes on small packets to whoever has a key, and understands nothing of what is in them.
//
// This is the part of the relay's protocol that a guest needs (iroh-relay, `protos/`). It is spoken over a WebSocket.

import { blake3, ed25519 } from "./vendor/noble.js";
import { join } from "./link.js";

const text = new TextEncoder();
const Frame = { Challenge: 0, Auth: 1, Confirmed: 2, Denied: 3, Send: 4, Come: 6, ComeMany: 7, Ping: 9, Pong: 10 };
const PROTOCOLS = ["iroh-relay-v3", "iroh-relay-v2"];
const CHALLENGE = "iroh-relay handshake v1 challenge signature";
/** The same for relays that want to know that nobody passes the answer on to another one. */
const CHALLENGE_HERE = "iroh-relay handshake v3 challenge signature";
const LONGEST_WAIT = 10_000;

export class Relay {
  #url;
  #secret;
  #socket;
  #heard;
  #tries = 0;
  #closed = false;
  /** This browser, as the relay knows it. */
  me;

  /** `heard` gets what comes, and from whom. `opened` is called whenever the connection works again. */
  constructor(url, secret, { heard, opened }) {
    this.#url = new URL(url);
    this.#secret = secret;
    this.#heard = heard;
    this.opened = opened;
    this.me = ed25519.getPublicKey(secret);
    this.#connect();
  }

  #connect() {
    const address = new URL("relay", this.#url);
    address.protocol = this.#url.protocol === "http:" ? "ws:" : "wss:";
    const socket = new WebSocket(address, PROTOCOLS);
    socket.binaryType = "arraybuffer";
    socket.onmessage = ({ data }) => this.#frame(socket, new Uint8Array(data));
    socket.onclose = () => this.#socket === socket && this.#again();
    this.#socket = socket;
  }

  #again() {
    if (this.#closed) return;
    const wait = Math.min(500 * 2 ** this.#tries++, LONGEST_WAIT) * (0.75 + Math.random() / 2);
    setTimeout(() => !this.#closed && this.#connect(), wait);
  }

  #frame(socket, data) {
    const [kind, rest] = [data[0], data.subarray(1)];
    if (kind === Frame.Challenge) {
      const signature = ed25519.sign(this.#answer(socket.protocol, rest), this.#secret);
      socket.send(join([Frame.Auth], this.me, [signature.length], signature));
    } else if (kind === Frame.Confirmed) {
      this.#tries = 0;
      this.opened?.();
    } else if (kind === Frame.Ping) {
      socket.send(join([Frame.Pong], rest));
    } else if (kind === Frame.Come) {
      this.#heard(rest.slice(0, 32), rest.slice(33));
    } else if (kind === Frame.ComeMany) {
      const [size, all] = [(rest[33] << 8) | rest[34], rest.slice(35)];
      for (let at = 0; size && at < all.length; at += size) this.#heard(rest.slice(0, 32), all.slice(at, at + size));
    }
  }

  #answer(protocol, challenge) {
    if (protocol !== PROTOCOLS[0]) return blake3(challenge, { context: text.encode(CHALLENGE) });
    const { protocol: scheme, hostname, port, pathname } = this.#url;
    const path = pathname.endsWith("/") ? pathname : `${pathname}/`;
    const here = `${scheme}//${hostname.replace(/\.$/, "")}${port && `:${port}`}${path}`;
    return blake3(join(challenge, text.encode(here)), { context: text.encode(CHALLENGE_HERE) });
  }

  send(to, data) {
    if (this.#socket.readyState === WebSocket.OPEN) this.#socket.send(join([Frame.Send], to, [0], data));
  }

  close() {
    this.#closed = true;
    this.#socket.close();
  }
}
