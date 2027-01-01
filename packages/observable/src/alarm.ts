import { comes, isWatched, read, Source } from "./graph.ts";
import { Timer } from "./time.ts";

/** Changes when a certain time has come. */
export class Alarm extends Source {
  /** When it comes, while somebody waits for it. */
  at = Infinity;
  #timer: Timer | undefined = undefined;

  constructor() {
    super(0, undefined);
  }

  /** Whether it is this time already. If not, whoever asks is worked out again when it is. */
  hasCome(at: number): boolean {
    const isOver = comes(at);
    if (isOver !== undefined) return isOver;
    const count = read(this) as number;
    const left = at - Date.now();
    if (left <= 0) return true;
    if (isWatched() && this.at !== at) {
      this.#timer?.stop();
      this.at = at;
      this.#timer = new Timer(left, () => {
        this.at = Infinity;
        this.set(count + 1, at);
      });
    }
    return false;
  }

  override unwatched(): void {
    this.#timer?.stop();
    this.at = Infinity;
  }
}
