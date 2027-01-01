import { refuseInComputed } from "../../observable/src/inside.ts";
import { currentFile } from "./file.ts";
import { host } from "./host.ts";
import { noteMessage } from "./tests.ts";

/** Everybody at home, by name. The hub fills this in, so that a name that nobody has is an error. */
export interface People {}
type Person = keyof People extends never ? string : keyof People;

/** Sends a message to somebody at home, or to everyone: `tell("everyone", "The washing is done")`. */
export function tell(whom: Person | "everyone", words: string): void {
  refuseInComputed("tell");
  noteMessage(whom, words);
  host().tell(currentFile()?.name ?? "", whom, words);
}
