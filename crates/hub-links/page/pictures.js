// Gets the pictures of what is shared, a few at a time, and keeps those that were seen last.

import { whole } from "./seal.js";
import { glimpse } from "./glimpse.js";

const AT_ONCE = 8;
/** How many of the small and of the large ones stay in memory. */
const KEPT = { small: 500, large: 12, screen: 3 };

export class Pictures {
  #link;
  #thing;
  #here = { small: new Map(), large: new Map(), screen: new Map() };
  #glimpses = new Map();
  #waiting = [];
  #running = 0;

  constructor(link, thing) {
    this.#link = link;
    this.#thing = thing;
  }

  path(item, what) {
    return `lent/${this.#thing}/files/${item.id}/${what}`;
  }

  /** What there is to see right away. */
  glimpse(item) {
    if (!item.glimpse) return "";
    if (!this.#glimpses.has(item.glimpse)) this.#glimpses.set(item.glimpse, glimpse(item.glimpse));
    return this.#glimpses.get(item.glimpse);
  }

  /** The address of a picture that is here already. */
  here(item, size) {
    return this.#here[size].get(item.id + item.picture)?.url;
  }

  /** Gets a picture. Whoever asked last comes first, because that is where somebody is looking. */
  get(item, size, signal) {
    const kept = this.#here[size];
    const name = item.id + item.picture;
    const known = kept.get(name);
    if (known) {
      kept.delete(name);
      kept.set(name, known);
      return known.url;
    }
    return new Promise((done, failed) => {
      const job = async () => {
        const answer = await whole(this.#link, this.path(item, `preview/${size}`), { signal });
        const url = URL.createObjectURL(new Blob([await answer.arrayBuffer()], { type: "image/jpeg" }));
        kept.set(name, { url });
        for (const [old, { url }] of kept) {
          if (kept.size <= KEPT[size]) break;
          kept.delete(old);
          URL.revokeObjectURL(url);
        }
        return url;
      };
      this.#waiting.push({ job, signal, done, failed });
      this.#next();
    });
  }

  async #next() {
    if (this.#running >= AT_ONCE) return;
    const { job, signal, done, failed } = this.#waiting.pop() ?? {};
    if (!job) return;
    if (signal?.aborted) {
      failed(signal.reason);
      return this.#next();
    }
    this.#running++;
    await job().then(done, failed);
    this.#running--;
    this.#next();
  }
}
