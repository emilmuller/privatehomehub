// What this guest and the hub know of each other. Both always say everything that is true now and count what they say.
// They say it again until the other one has heard it, because a connection can break at any moment.

import { Line } from "./line.js";
import { guestId, openForMe, pack, readGuest, toBytes, toText, unpack } from "./link.js";

const VERSION = 1;
const AGAIN = 900;
const ALIVE = 8_000;
/** The hub says something at least this often. */
const SILENCE = 20_000;

const isSame = (one, other) => one.length === other.length && one.every((byte, index) => byte === other[index]);

/** Knocks at the hub and keeps in touch with it. Events: `stage`, `card`, `answer`, `room`, `reach`. */
export class Door extends EventTarget {
  #link;
  #guest;
  #line;
  #id;
  #says = { number: 1, heard: 0 };
  /** The last of ours that the hub has heard. */
  #known = 0;
  #saidAt = 0;
  #hub = {};
  #heardAt = performance.now();
  #isThere;
  /** What says that the page was closed, ready to go. */
  #goodbye = {};
  #clock = new Worker(new URL("clock.js", import.meta.url));

  static async open(link, seed) {
    const door = new Door();
    door.#link = link;
    door.#guest = await readGuest(link, seed);
    door.#line = new Line(door.#guest.identity, {
      heard: (data) => door.#heard(data).catch(() => {}),
      opened: () => door.#say(),
    });
    door.#id = await guestId(link, door.#line.me);
    door.#clock.onmessage = () => door.#look();
    return door;
  }

  #tell(what, detail) {
    this.dispatchEvent(new CustomEvent(what, { detail }));
  }

  #reach(isThere) {
    if (this.#isThere !== isThere) this.#tell("reach", (this.#isThere = isThere));
  }

  #look() {
    if (performance.now() - this.#heardAt > SILENCE) this.#reach(false);
    const waits = this.#known < this.#says.number ? AGAIN : ALIVE;
    if (performance.now() - this.#saidAt > waits) this.#say();
  }

  async #seal(says) {
    const { id, keys } = this.#link;
    const sealed = await keys.door.seal(["to the hub", this.#line.me], await pack(says));
    return new Uint8Array([VERSION, ...id, ...sealed]);
  }

  async #say() {
    this.#saidAt = performance.now();
    this.#line.send(await this.#seal(this.#says));
    // Sealing takes a moment, and a page that is closed does not have one. So this is ready before.
    const { heard, number } = this.#says;
    if (this.#goodbye.after === number) return;
    this.#goodbye = { after: number, packet: await this.#seal({ number: number + 1, heard, closes: true }) };
  }

  async #heard(packet) {
    // The hub does not know this link, or has forgotten it.
    if (packet.length === 1) return this.#tell("stage", { stage: "expired" });
    if (packet[0] !== VERSION || !isSame(packet.subarray(1, 17), this.#link.id)) return;
    const { door, room } = this.#link.keys;
    const says = await unpack(await door.open(["to the guest", this.#line.me], packet.subarray(17)));
    this.#heardAt = performance.now();
    this.#reach(true);
    this.#known = Math.max(this.#known, says.heard);
    if (says.heard > this.#says.number) {
      // The hub knows this guest from before the page was loaded again.
      this.#says.number = says.heard + 1;
      this.#say();
    }
    if (says.number <= this.#says.heard) return;
    this.#says.heard = says.number;
    const before = this.#hub;
    this.#hub = says;
    this.#say();
    if (says.card && says.card !== before.card) {
      this.#tell("card", await unpack(await room.open(["card"], toBytes(says.card))));
    }
    if (says.room && says.room !== before.room) {
      this.#tell("room", await openForMe(this.#link, this.#guest, this.#id, toBytes(says.room)));
    }
    if (says.answer && says.answer.part !== before.answer?.part) {
      // It is large, and has done what it was for.
      if (says.answer.part === this.#says.join?.part) this.#says.join = undefined;
      this.#tell("answer", says.answer);
    }
    this.#tell("stage", says);
  }

  #change(change) {
    Object.assign(this.#says, change, { number: this.#says.number + 1 });
    return this.#say();
  }

  /** Says who this is, sealed for the family, and asks to join. With an offer, also how to connect. */
  async introduce(visitor, offer) {
    const packed = await pack({ ...visitor, key: toText(this.#guest.pair.publicKey) });
    const sealed = await this.#link.keys.room.seal(["visitor", this.#id], packed);
    await this.#change({ leaves: false, visitor: toText(sealed), ...(offer && { join: { part: visitor.part, offer } }) });
  }

  async leave() {
    await this.#change({ leaves: true, join: undefined, visitor: undefined });
    this.#hub = {};
  }

  /** The page is about to be closed. */
  close() {
    if (this.#goodbye.packet) this.#line.send(this.#goodbye.packet);
    this.#clock.terminate();
    this.#line.close();
  }
}
