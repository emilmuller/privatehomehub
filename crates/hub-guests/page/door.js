// What this guest and the hub know of each other. Both always say everything that is true now and count what they say.
// They say it again until the other one has heard it, because a relay may lose something.

import { guestId, openForMe, pack, readGuest, toBytes, toText, unpack } from "./link.js";
import { Relay } from "./relay.js";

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
  #relay;
  #id;
  #says = { number: 1, heard: 0 };
  /** The last of ours that the hub has heard. */
  #known = 0;
  #saidAt = 0;
  #hub = {};
  #heardAt = performance.now();
  #isThere;
  #clock = new Worker(new URL("clock.js", import.meta.url));

  static async open(link, seed) {
    const door = new Door();
    door.#link = link;
    door.#guest = await readGuest(link, seed);
    door.#relay = new Relay(link.relay, door.#guest.identity, {
      heard: (from, data) => isSame(from, link.door) && door.#heard(data).catch(() => {}),
      opened: () => door.#say(),
    });
    door.#id = await guestId(link, door.#relay.me);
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

  async #say() {
    this.#saidAt = performance.now();
    const { id, keys, door } = this.#link;
    const sealed = await keys.door.seal(["to the hub", this.#relay.me], await pack(this.#says));
    this.#relay.send(door, new Uint8Array([VERSION, ...id, ...sealed]));
  }

  async #heard(packet) {
    if (packet[0] !== VERSION || !isSame(packet.subarray(1, 17), this.#link.id)) return;
    const { door, room } = this.#link.keys;
    const says = await unpack(await door.open(["to the guest", this.#relay.me], packet.subarray(17)));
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

  close() {
    this.#clock.terminate();
    this.#relay.close();
  }
}
