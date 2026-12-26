// Serves the trial page, with byte ranges, brotli, cross-origin isolation, and a way to the one hub it is for.
import { createServer } from "node:http";
import { createReadStream, existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { brotliCompressSync, constants } from "node:zlib";
import { createHash } from "node:crypto";
import net from "node:net";
import path from "node:path";
import { WebSocketServer } from "ws";

const here = import.meta.dirname, port = Number(process.argv[2] ?? 8480), hub = process.argv[3] ?? "127.0.0.1:7444";
const [hubHost, hubPort] = hub.split(":");
const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".mjs": "text/javascript", ".wasm": "application/wasm", ".erofs": "application/octet-stream", ".json": "application/json", ".ttf": "font/ttf" };
const roots = [["/lib/unkernel/", "node_modules/unkernel/dist/"], ["/lib/wland/", "node_modules/wland/dist/"], ["/images/", "images/"], ["/web/", "web/"], ["/phone/", "phone/"], ["/", "src/"]];
const small = new Map();
function squeezed(file) {
  const stamp = `${file}:${statSync(file).mtimeMs}`;
  if (small.has(stamp)) return small.get(stamp);
  if (existsSync(`${file}.br`)) { small.set(stamp, readFileSync(`${file}.br`)); return small.get(stamp); }
  const kept = path.join(here, "br", createHash("sha1").update(stamp).digest("hex"));
  mkdirSync(path.join(here, "br"), { recursive: true });
  if (!existsSync(kept)) {
    const plain = readFileSync(file);
    writeFileSync(kept, brotliCompressSync(plain, { params: { [constants.BROTLI_PARAM_QUALITY]: plain.length > 2e7 ? 9 : 10, [constants.BROTLI_PARAM_SIZE_HINT]: plain.length, [constants.BROTLI_PARAM_LGWIN]: 24 } }));
  }
  const bytes = readFileSync(kept);
  small.set(stamp, bytes);
  return bytes;
}
// How much went out since the last look, because a page can't count what its workers fetch.
let served = 0, asked = 0;
const server = createServer((request, response) => {
  if (request.url === "/served") { response.end(JSON.stringify({ served, asked })); served = asked = 0; return; }
  asked++;
  const write = response.write, end = response.end;
  response.write = function (some, ...more) { served += some?.length ?? 0; return write.call(this, some, ...more); };
  response.end = function (some, ...more) { if (some && typeof some !== "function") served += some.length; return end.call(this, some, ...more); };
  const address = new URL(request.url, "http://x");
  let name = decodeURIComponent(address.pathname);
  if (name.endsWith("/")) name += "index.html";
  const [at, folder] = roots.find(([at]) => name.startsWith(at));
  const file = path.join(here, folder, path.normalize("/" + name.slice(at.length)));
  if (!existsSync(file)) return response.writeHead(404).end();
  const { size, mtimeMs } = statSync(file);
  const headers = { "Content-Type": types[path.extname(file)] ?? "application/octet-stream", "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp", "Cross-Origin-Resource-Policy": "same-origin", "Cache-Control": "no-cache", ETag: `"${size}-${mtimeMs}"`, "Accept-Ranges": "bytes" };
  if (request.headers["if-none-match"] === headers.ETag) return response.writeHead(304, headers).end();
  const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? "");
  if (range) {
    const from = Number(range[1]), to = range[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
    response.writeHead(206, { ...headers, "Content-Range": `bytes ${from}-${to}/${size}`, "Content-Length": to - from + 1 });
    if (request.method === "HEAD") return response.end();
    return createReadStream(file, { start: from, end: to }).pipe(response);
  }
  if (/\.(m?js|wasm|html|json)$/.test(file) && /br/.test(request.headers["accept-encoding"] ?? "")) {
    const bytes = squeezed(file);
    response.writeHead(200, { ...headers, "Content-Encoding": "br", "Content-Length": bytes.length });
    return response.end(request.method === "HEAD" ? undefined : bytes);
  }
  response.writeHead(200, { ...headers, "Content-Length": size });
  if (request.method === "HEAD") return response.end();
  createReadStream(file).pipe(response);
});
// Wisp v1, https://github.com/MercuryWorkshop/wisp-protocol, for the one address of the hub and nothing else.
const wisp = new WebSocketServer({ noServer: true }), tunnel = new WebSocketServer({ noServer: true });
const ROOM = 128;
wisp.on("connection", (socket) => {
  const streams = new Map();
  const send = (type, id, body) => { const b = Buffer.alloc(5 + body.length); b[0] = type; b.writeUInt32LE(id, 1); body.copy(b, 5); socket.send(b); };
  const more = (id, n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); send(3, id, b); };
  more(0, ROOM);
  socket.on("message", (data) => {
    const type = data[0], id = data.readUInt32LE(1), body = data.subarray(5);
    if (type === 1) {
      const to = Number(body.readUInt16LE(1)), host = body.subarray(3).toString();
      if (to !== Number(hubPort)) { console.log("refused", host, to); return send(4, id, Buffer.from([0x48])); }
      const one = net.connect(Number(hubPort), hubHost); one.setNoDelay(true);
      streams.set(id, { one, since: 0 });
      one.on("data", (bytes) => { send(2, id, bytes); if (socket.bufferedAmount > 4 << 20) { one.pause(); const wait = setInterval(() => { if (socket.bufferedAmount < 1 << 20) { clearInterval(wait); one.resume(); } }, 5); } });
      one.on("close", () => { if (streams.delete(id) && socket.readyState === 1) send(4, id, Buffer.from([0x02])); });
      one.on("error", () => {});
    } else if (type === 2) {
      const stream = streams.get(id); if (!stream) return;
      stream.one.write(body);
      if (++stream.since >= ROOM / 2) { stream.since = 0; more(id, ROOM); }
    } else if (type === 4) { const stream = streams.get(id); streams.delete(id); stream?.one.destroy(); }
  });
  socket.on("close", () => { for (const { one } of streams.values()) one.destroy(); });
});
// One connection to the hub in one WebSocket, for the app that draws in the browser itself.
tunnel.on("connection", (socket) => {
  const one = net.connect(Number(hubPort), hubHost); one.setNoDelay(true);
  one.on("data", (bytes) => socket.send(bytes));
  one.on("close", () => socket.close()); one.on("error", () => socket.close());
  socket.on("message", (bytes) => one.write(bytes)); socket.on("close", () => one.destroy());
});
server.on("upgrade", (request, socket, head) => {
  const to = request.url === "/wisp/" ? wisp : request.url === "/hub" ? tunnel : null;
  if (!to) return socket.destroy();
  to.handleUpgrade(request, socket, head, (one) => to.emit("connection", one, request));
});
server.listen(port, "127.0.0.1", () => console.log(`http://localhost:${port}/ to ${hub}`));
