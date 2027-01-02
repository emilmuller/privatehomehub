// Answers what `page.rs` asks, with the scripts of the page.

import { Seal, keyIn } from "../page/way.js";

let question = "";
for await (const part of process.stdin) question += part;
const [hash, hub, phone, sealed] = JSON.parse(question);

const bytes = (text) => new Uint8Array(Buffer.from(text, "base64url"));
const key = keyIn(hash);
const seal = key && new Seal(key, bytes(hub), bytes(phone));
let answer = null;
try {
  const opened = sealed.map((message) => seal.open(bytes(message)));
  const said = [{}, { number: 0, do: "press", to: "up" }].map((what) => Buffer.from(seal.seal(what)).toString("base64url"));
  answer = { opened, said };
} catch {
  // It isn't for this key, or not in its place.
}
console.log(JSON.stringify(answer));
