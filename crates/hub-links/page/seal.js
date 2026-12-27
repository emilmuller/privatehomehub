// What the hub encrypts for whoever has the link, and how to open it. The other side is `src/seal.rs`.

const text = new TextEncoder();
const SALT = text.encode("private home hub, a link, version 1");
const VERSION = 1;
/** What an answer begins with, how long each piece of it is, and what follows each piece. */
const HEAD = 32;
const PIECE = 64 * 1024;
const TAG = 16;

const hash = "SHA-512";
const read = (secret, uses) => crypto.subtle.importKey("raw", secret, "HKDF", false, uses);

async function derive(secret, purpose) {
  const how = { name: "HKDF", hash, salt: SALT, info: text.encode(purpose) };
  return new Uint8Array(await crypto.subtle.deriveBits(how, await read(secret, ["deriveBits"]), 256));
}

export const toBytes = (code) =>
  Uint8Array.from(atob(code.replaceAll("-", "+").replaceAll("_", "/")), (char) => char.charCodeAt(0));

/**
 * Reads the part of the address behind the `#`. `known` is what the hub finds the link by. The key stays here, and
 * scripts can only use it, not read it. Returns nothing if that is no link.
 */
export async function readLink(code) {
  let bytes;
  try {
    bytes = toBytes(code);
  } catch {
    return null;
  }
  if (bytes[0] !== VERSION || bytes.length !== 33) return null;
  const secret = bytes.slice(1);
  const [known, key] = await Promise.all([derive(secret, "id"), derive(secret, "key")]);
  const id = Array.from(known.subarray(0, 16), (byte) => byte.toString(16).padStart(2, "0")).join("");
  return { known: id, key: await read(key, ["deriveKey"]) };
}

function join(some, more) {
  if (!some.length) return more;
  const all = new Uint8Array(some.length + more.length);
  all.set(some);
  all.set(more, some.length);
  return all;
}

/**
 * Opens the answer to `what`, piece by piece as it arrives. It fails if anybody on the way has changed something, left
 * something out, or cut it off.
 */
export function opened(sealed, key, what) {
  const from = sealed.getReader();
  let left = new Uint8Array(0);
  let number = 0;
  let own;

  /** Reads on until there are this many bytes, or no more. */
  async function fill(length) {
    if (left.length >= length) return;
    const parts = [left];
    for (let count = left.length; count < length; ) {
      const { done, value } = await from.read();
      if (done) break;
      parts.push(value);
      count += value.length;
    }
    left = parts.reduce(join);
  }

  return new ReadableStream(
    {
      async pull(to) {
        if (!own) {
          await fill(HEAD);
          const how = { name: "HKDF", hash, salt: left.slice(0, HEAD), info: text.encode(what) };
          own = await crypto.subtle.deriveKey(how, key, { name: "AES-GCM", length: 256 }, false, ["decrypt"]);
          left = left.subarray(HEAD);
        }
        // With one byte more than a piece it is clear that this one is not the last.
        await fill(PIECE + TAG + 1);
        const isLast = left.length <= PIECE + TAG;
        const iv = new Uint8Array(12);
        iv[0] = isLast ? 1 : 0;
        new DataView(iv.buffer).setBigUint64(4, BigInt(number++));
        const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, own, left.subarray(0, PIECE + TAG));
        left = left.subarray(PIECE + TAG);
        if (plain.byteLength) to.enqueue(new Uint8Array(plain));
        if (isLast) to.close();
      },
      cancel: (why) => from.cancel(why),
    },
    { highWaterMark: 0 },
  );
}

/** What the hub says to somebody with a link, or how it refused: `status` is 0 if it could not be reached. */
export class Refused extends Error {
  constructor(status) {
    super(`The hub answered ${status}`);
    this.status = status;
  }
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/** Asks the hub for something behind the link, and returns its answer with a body that is open. */
export async function ask({ known, key }, path, { range = "", signal } = {}) {
  const headers = range ? { range } : {};
  for (let tries = 0; ; tries++) {
    let answer;
    try {
      answer = await fetch(`/shared/in/${known}${path && `/${path}`}`, { headers, signal });
    } catch (error) {
      if (signal?.aborted) throw error;
      throw new Refused(0);
    }
    // Many people look at once. There is room again in a moment.
    if (answer.status === 429 && tries < 6) {
      await wait(300 * 2 ** tries * (0.5 + Math.random()));
      continue;
    }
    if (!answer.ok) throw new Refused(answer.status);
    const body = opened(answer.body, key, path && `${path} ${range}`);
    return { status: answer.status, part: answer.headers.get("content-range"), body };
  }
}

export const whole = async (link, path, how) => new Response((await ask(link, path, how)).body);
