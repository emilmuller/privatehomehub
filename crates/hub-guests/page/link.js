// The link to a meeting, its keys, and what travels under them. The same as the crate `hub-meet`.

import { xwing } from "./vendor/noble.js";

const text = new TextEncoder();
const SALT = text.encode("private home hub, a guest, version 1");
const VERSION = 1;
const NONCE = 12;
/** What is in front of something for this guest alone. */
const WRAPPED = 1120;
/** The same order as in `hub-meet/src/link.rs`. */
const RELAYS = ["euc1-1", "use1-1", "usw1-1", "aps1-1"].map((name) => `https://${name}.relay.n0.iroh.link./`);
const OWN = 255;

export function join(...parts) {
  const all = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

export function toText(bytes) {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

export function toBytes(text) {
  return Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (char) => char.charCodeAt(0));
}

/** Derives as many bytes as asked for from a secret, for one purpose. */
export async function derive(secret, purpose, length = 32) {
  const key = await crypto.subtle.importKey("raw", secret, "HKDF", false, ["deriveBits"]);
  const how = { name: "HKDF", hash: "SHA-384", salt: SALT, info: join(...purpose.map(asBytes)) };
  return new Uint8Array(await crypto.subtle.deriveBits(how, key, length * 8));
}

const asBytes = (part) => (typeof part === "string" ? text.encode(part) : part);

export class Key {
  #key;

  static async new(bytes) {
    const key = new Key();
    key.bytes = bytes;
    key.#key = await crypto.subtle.importKey("raw", bytes, "AES-GCM", false, ["encrypt", "decrypt"]);
    return key;
  }

  async seal(place, data) {
    const iv = crypto.getRandomValues(new Uint8Array(NONCE));
    const how = { name: "AES-GCM", iv, additionalData: join(...place.map(asBytes)) };
    return join(iv, new Uint8Array(await crypto.subtle.encrypt(how, this.#key, data)));
  }

  /** Throws if somebody else sealed it, or for something else. */
  async open(place, sealed) {
    const iv = sealed.subarray(0, NONCE);
    const how = { name: "AES-GCM", iv, additionalData: join(...place.map(asBytes)) };
    return new Uint8Array(await crypto.subtle.decrypt(how, this.#key, sealed.subarray(NONCE)));
  }
}

const through = async (bytes, stream) =>
  new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
export const pack = (what) => through(text.encode(JSON.stringify(what)), new CompressionStream("deflate-raw"));
export const unpack = async (packed) =>
  JSON.parse(new TextDecoder().decode(await through(packed, new DecompressionStream("deflate-raw"))));

/** Reads the part of the address behind the `#`. Returns nothing if that is no link to a meeting. */
export async function readLink(code) {
  let bytes;
  try {
    bytes = toBytes(code);
  } catch {
    return null;
  }
  if (bytes[0] !== VERSION || bytes.length < 66) return null;
  const relay = bytes[65] === OWN ? new TextDecoder().decode(bytes.subarray(66)) : RELAYS[bytes[65]];
  if (!relay || !URL.canParse(relay)) return null;
  const secret = bytes.slice(1, 33);
  const keys = await Promise.all([derive(secret, ["door"]).then(Key.new), derive(secret, ["room"]).then(Key.new)]);
  return { id: await derive(secret, ["id"], 16), door: bytes.slice(33, 65), relay, keys: { door: keys[0], room: keys[1] } };
}

/** This browser, for as long as the tab is open. Everything comes from one seed, so it is the same after a reload. */
export async function readGuest(link, seed) {
  const [identity, own] = await Promise.all([derive(seed, ["relay"]), derive(seed, ["key"])]);
  return { identity, pair: xwing.keygen(own) };
}

/** What only this guest can open. */
export async function openForMe(link, guest, id, sealed) {
  const secret = xwing.decapsulate(sealed.subarray(0, WRAPPED), guest.pair.secretKey);
  const key = await Key.new(await derive(join(secret, link.keys.room.bytes), ["for one guest"]));
  return unpack(await key.open(["room", id], sealed.subarray(WRAPPED)));
}

/** The number by which the hub knows a guest. */
export const guestId = (link, identity) => derive(join(link.id, identity), ["guest"], 16);
