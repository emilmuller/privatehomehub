// What a browser gets on its own, for the worker in `through.js` and for a page without one.
//
// An offer is `{ link, files, name, saves }`. A file is `{ name, path, mime, size, date, otherwise }`, and `otherwise`
// is a smaller version for the case that the hub doesn't give away the original, because it may include the location.

import { Refused, ask } from "./seal.js";
import { streamOf, zip } from "./zip.js";

const NOT_ALLOWED = 403;

async function open(link, file, range) {
  try {
    return { ...(await ask(link, file.path, { range })), file };
  } catch (error) {
    if (!file.otherwise || error.status !== NOT_ALLOWED) throw error;
    return { ...(await ask(link, file.otherwise.path)), file: { ...file, size: null, ...file.otherwise } };
  }
}

async function* counted(body, says) {
  let bytes = 0;
  let said = 0;
  for (const reader = body.getReader(); ; ) {
    const { done, value } = await reader.read().catch((error) => {
      says({ failed: true });
      throw error;
    });
    if (done) break;
    bytes += value.length;
    // Often enough for somebody who waits.
    if (Date.now() - said > 200) {
      said = Date.now();
      says({ bytes });
    }
    yield value;
  }
  says({ bytes, done: true });
}

/** Everything in one ZIP file. `says` hears how far it is. */
export const together = ({ link, files }, says) =>
  counted(
    streamOf(
      zip(files.map((file) => ({ ...file, open: async () => (await open(link, file, "")).body }))),
    ),
    says,
  );

/** The name for people, and once more for programs that only know a few letters. */
function attachment(name) {
  const plain = name.replace(/[^\x20-\x7e]|["\\%]/g, "_");
  const all = encodeURIComponent(name).replace(/['()*]/g, (char) => `%${char.charCodeAt(0).toString(16)}`);
  return `attachment; filename="${plain}"; filename*=UTF-8''${all}`;
}

/** The answer to the browser that asked for an offer. */
export async function answer(offer, range, says) {
  // Whatever is in the file, it can do nothing here.
  const headers = new Headers({
    "cache-control": "no-store",
    "content-security-policy": "default-src 'none'; sandbox",
    "x-content-type-options": "nosniff",
  });
  if (offer.files.length > 1) {
    headers.set("content-type", "application/zip");
    headers.set("content-disposition", attachment(offer.name));
    return new Response(streamOf(together(offer, says)), { headers });
  }
  try {
    const { status, part, body, file } = await open(offer.link, offer.files[0], offer.saves ? "" : range);
    headers.set("content-type", offer.saves ? "application/octet-stream" : file.mime);
    if (offer.saves) {
      headers.set("content-disposition", attachment(file.name));
      if (file.size != null) headers.set("content-length", file.size);
      return new Response(streamOf(counted(body, says)), { headers });
    }
    headers.set("accept-ranges", "bytes");
    if (part) {
      const [, from, to] = part.match(/(\d+)-(\d+)/);
      headers.set("content-range", part);
      headers.set("content-length", to - from + 1);
    }
    return new Response(body, { status, headers });
  } catch (error) {
    says({ failed: true });
    return new Response(null, { status: (error instanceof Refused && error.status) || 502 });
  }
}
