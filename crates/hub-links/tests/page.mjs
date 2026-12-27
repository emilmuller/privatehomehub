// Runs the scripts of the page outside a browser, for `page.rs` and for the tests of the hub. The question comes as
// JSON, `[what, ...with]`, and the answer goes out the same way. Bytes are base64url in both directions. A long question
// comes through the standard input, because an argument can't be longer than 32 KB on Windows.

import { text } from "node:stream/consumers";

import { layOut } from "../page/layout.js";
import { pixels } from "../page/glimpse.js";
import { ask, opened, readLink, toBytes } from "../page/seal.js";
import { streamOf, zip } from "../page/zip.js";

const toText = (bytes) => Buffer.from(bytes).toString("base64url");
const streamOfBytes = (bytes) => new Blob([bytes]).stream();
const all = async (stream) => toText(await new Response(stream).arrayBuffer());

const answers = {
  async known(code) {
    return (await readLink(code))?.known ?? null;
  },
  /** What was sealed for a question, or nothing if somebody changed it. */
  async open(code, what, sealed) {
    const { key } = await readLink(code);
    return all(opened(streamOfBytes(toBytes(sealed)), key, what)).catch(() => null);
  },
  /** Asks a hub, as the page does. */
  async get(hub, code, path, range = "") {
    const { fetch } = globalThis;
    globalThis.fetch = (at, how) => fetch(new URL(at, hub), how);
    try {
      const { status, part, body } = await ask(await readLink(code), path, { range });
      return { status, part, body: await all(body) };
    } catch (error) {
      return { status: error.status ?? String(error) };
    }
  },
  async glimpse(text) {
    const { rgba, width, height } = pixels(toBytes(text));
    return { rgba: toText(rgba), width, height };
  },
  async zip(files) {
    const date = new Date(2026, 6, 14, 12, 30, 10);
    return all(streamOf(zip(files.map(([name, bytes]) => ({ name, date, open: () => streamOfBytes(toBytes(bytes)) })))));
  },
  async layout(shapes, wide, high, gap) {
    return layOut(shapes, wide, high, gap);
  },
};

const [what, ...given] = JSON.parse(process.argv[2] ?? (await text(process.stdin)));
process.stdout.write(JSON.stringify(await answers[what](...given)));
