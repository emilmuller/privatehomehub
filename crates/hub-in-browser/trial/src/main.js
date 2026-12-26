import { createKernel, wispBackend, checkSupport } from "unkernel/web";
import { createStreamLink, createWland } from "wland/client";
const wlandWasm = "/lib/wland/wland.wasm";

const q = new URLSearchParams(location.search);
const flag = (name, otherwise) => (q.has(name) ? q.get(name) !== "0" : otherwise);
const number = (name, otherwise) => Number(q.get(name) ?? otherwise);
const times = (window.times = { page: performance.now() });
const lines = (window.lines = []);
const log = (line) => { lines.push(`${Math.round(performance.now())} ${line}`); if (flag("log", false)) console.log(line); };
const mark = (name) => { times[name] ??= Math.round(performance.now()); log(`# ${name}`); };
window.stats = { commits: 0, at: [], extImages: 0, extMs: 0, shmReads: 0 };

const XRGB8888 = 0x34325258, XBGR8888 = 0x34324258;

async function start() {
  const support = await checkSupport();
  if (!support.ok) throw new Error(support.problems.join("\n"));
  const isolated = crossOriginIsolated;
  const cpus = number("cpus", isolated ? 4 : 1);
  const worker = flag("worker", isolated);
  const vk = flag("vk", true), gl = flag("gl", false);
  const wisp = `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/wisp/`;
  const base = {
    distro: new URL("/images/debian.erofs", location.href).href,
    memoryMiB: number("mem", 1024),
    shm: true, vk, gl, gpu: gl,
    log,
    onProgress: (p) => mark(`kernel:${p.stage}`),
  };
  const app = new URL("/images/hub.erofs", location.href).href;
  const vm = (window.vm = await createKernel(worker
    ? { ...base, worker: true, cpus, disks: [{ kind: "http", url: app, readOnly: true }], net: { kind: "net", backend: { kind: "wisp", servers: wisp } } }
    : { ...base, disks: [{ kind: "http", url: app, readOnly: true }], net: wispBackend(wisp) }));
  mark("kernel");
  const decoder = new TextDecoder();
  vm.onOutput?.((bytes) => log(`console: ${decoder.decode(bytes)}`));
  const wl = (window.wl = await createWland({
    container: document.getElementById("desktop"),
    wasm: wlandWasm,
    link: createStreamLink(vm.vsock.listen(1023)),
    buffers: {
      open: (handle) => vm.shm.openId(handle.id),
      view(file, offset, length) {
        try { return file.inPlace ? file.views(offset, length) : null; } catch { return null; }
      },
      read: async (file, offset, dst) => { stats.shmReads++; dst.set(await file.read(offset, dst.length)); },
      close: (file) => void file.close(),
    },
    gpu: {
      ...(vm.gl?.gpu && { resolve: (ref) => ref.offset ? null : vm.gl.gpu.image(ref.resource, {
        width: ref.width, height: ref.height, opaque: ref.format === XRGB8888 || ref.format === XBGR8888, flipY: (ref.flags & 1) !== 0,
      }) }),
      ...(vm.vk && { resolveExternal: (ref) => {
        const from = performance.now();
        const image = vm.vk.externalImage(ref);
        stats.extMs += performance.now() - from; stats.extImages++;
        return image;
      } }),
      release: (image) => image.close(),
    },
    onEvent(event) {
      if (event.type === "commit") {
        stats.commits++;
        stats.at.push(performance.now());
        if (stats.at.length > 5000) stats.at.splice(0, 1000);
        if (stats.commits === 1) mark("first picture");
      } else if (event.type === "error" || event.type === "log") { if (event.type === "error" || flag("wire", false)) log(`wland: ${event.detail ?? event.line}`); }
    },
    onWindowsChange: () => { if (flag("fill", true)) for (const w of wl?.windows() ?? []) if (!w.maximized && !w.parent) w.setMaximized(true); log(`windows: ${wl?.windows().map((w) => w.title).join(" | ")}`); },
  }));
  mark("wland");
  const run = (window.run = (script, options = {}) => vm.exec("sh", ["-c", script], { timeout: 600000, maxBuffer: 1 << 26, ...options }));
  await run("mkdir -p /opt/hub && mount -t erofs -o ro /dev/wdb /opt/hub", { user: "root" }).then((r) => log(`mount: ${r.exitCode} ${r.stderr}`));
  mark("mounted");
  if (flag("start", true)) {
    const extra = q.get("env") ?? "";
    window.app = run(`cd /tmp && ${extra} exec /opt/hub/start 2>&1 | tee /tmp/hub.log | head -c 200000`).then((r) => { log(`app ended: ${r.exitCode} ${r.stdout.slice(-4000)} ${r.stderr}`); window.appEnded = r; });
  }
}
start().catch((error) => { console.error(error); log(`failed: ${error?.stack ?? error}`); window.failed = String(error); });
