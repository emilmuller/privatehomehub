// Scenes that the home has made itself.

import { Scene } from "./kinds.ts";
import type { Room } from "./rooms.ts";

/**
 * Sets several devices at once, each time that somebody starts it:
 *
 *     export const movieNight = new VirtualScene("Movie night", () => {
 *       ceiling.turnOff();
 *       shelf.dimTo(percent(20));
 *     });
 *
 * People start it in the app, and so can a button or a rule with `movieNight.start()`.
 */
export class VirtualScene extends Scene {
  readonly #action: () => void;

  constructor(name: string, action: () => void, room?: Room) {
    super(name, room);
    this.#action = action;
  }

  start(): void {
    this.#action();
  }
}
