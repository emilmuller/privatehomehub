// node bench.mjs URL OUT [ready=NAME] [cpu=N] [net=mbit] [w=1280 h=800 scale=1] [settle=S] [click=x,y;x,y] [at=x,y] [channel=msedge]
// Opens the page in a fresh browser and measures it: bytes, time until each mark, pictures per second while something scrolls,
// how long a press of a key takes until the next picture, and memory.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
let pw; try { pw = await import("playwright-core"); } catch { pw = createRequire("/opt/node22/lib/node_modules/")("playwright"); }
const chromium = pw.chromium ?? pw.default.chromium;
const [url, out, ...rest] = process.argv.slice(2);
const o = Object.fromEntries(rest.map((one) => { const at = one.indexOf("="); return [one.slice(0, at), one.slice(at + 1)]; }));
const width = +(o.w ?? 1280), height = +(o.h ?? 800), ready = o.ready ?? "first picture";
const soft = [...(process.env.GL ? ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"] : []), "--enable-unsafe-webgpu", "--use-vulkan=swiftshader", "--enable-features=Vulkan,VulkanFromANGLE,DefaultANGLEVulkan", "--use-angle=vulkan", "--disable-vulkan-surface", "--ignore-gpu-blocklist"];
const browser = await chromium.launch(o.channel ? { channel: o.channel, headless: !o.shown, args: ["--enable-gpu", "--ignore-gpu-blocklist", "--force_high_performance_gpu", `--window-size=${width + 20},${height + 140}`], ignoreDefaultArgs: ["--disable-gpu"] } : { args: soft });
const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: +(o.scale ?? 1), hasTouch: !!o.touch });
const page = await context.newPage();
const cdp = await context.newCDPSession(page);
await cdp.send("Network.enable");
let bytes = 0; const by = {}, names = new Map();
cdp.on("Network.requestWillBeSent", (e) => names.set(e.requestId, new URL(e.request.url).pathname));
cdp.on("Network.dataReceived", (e) => { bytes += e.encodedDataLength; const n = names.get(e.requestId); by[n] = (by[n] ?? 0) + e.encodedDataLength; });
if (o.net) await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: 40, downloadThroughput: +o.net * 125000, uploadThroughput: 1250000 });
if (o.cpu) await cdp.send("Emulation.setCPUThrottlingRate", { rate: +o.cpu });
const said = [];
page.on("console", (m) => said.push(m.text().slice(0, 600))); page.on("pageerror", (e) => said.push(`error: ${String(e).slice(0, 600)}`));
const served = async () => (await fetch(new URL('/served', url))).json().catch(() => null);
await served();
const t0 = Date.now();
await page.goto(url);
const result = { url, about: await page.evaluate(async () => { const a = await navigator.gpu?.requestAdapter(); return { ua: navigator.userAgent, cores: navigator.hardwareConcurrency, isolated: crossOriginIsolated, gpu: a ? [a.info.vendor, a.info.architecture, a.info.description].join(" ") : null, gl: (() => { const g = document.createElement('canvas').getContext('webgl2'); return g?.getParameter(g.getExtension('WEBGL_debug_renderer_info')?.UNMASKED_RENDERER_WEBGL ?? g.RENDERER); })() }; }) };
const until = async (f, arg, ms) => page.waitForFunction(f, arg, { timeout: ms, polling: 50 }).then(() => true, () => false);
result.ready = await until((name) => window.failed || window.times?.[name] !== undefined, ready, +(o.wait ?? 90) * 1000);
result.bytesAtReady = bytes; result.servedAtReady = await served();
const pause = (s) => page.waitForTimeout(s * 1000);
await pause(+(o.settle ?? 2));
const shot = async (n) => { try { await page.screenshot({ path: `${out}-${n}.png`, timeout: 20000 }); } catch (e) { said.push(String(e).slice(0, 200)); } };
await shot("ready");
for (const [i, spot] of (o.click ?? "").split(";").filter(Boolean).entries()) {
  const [x, y] = spot.split(",").map(Number);
  const from = await page.evaluate(() => performance.now());
  await page.mouse.click(x, y); await pause(+(o.settle ?? 2)); await shot(`click${i + 1}`);
  result[`after click ${i + 1}`] = await page.evaluate((from) => { const later = stats.at.filter((t) => t > from); return { first: Math.round((later[0] ?? NaN) - from), pictures: later.length }; }, from);
}
const about = (gaps) => { gaps.sort((a, b) => a - b); const p = (q) => +(gaps[Math.min(gaps.length - 1, Math.floor(gaps.length * q))] ?? 0).toFixed(1); return { n: gaps.length, median: p(0.5), p95: p(0.95), worst: p(1) }; };
if (o.at) {
  const [x, y] = o.at.split(",").map(Number);
  await page.mouse.move(x, y); await pause(0.5);
  // Scrolls for four seconds, once for each frame of the browser.
  const from = await page.evaluate(() => { window.raf = []; const f = (t) => { raf.push(t); if (raf.length < 2000) requestAnimationFrame(f); }; requestAnimationFrame(f); return performance.now(); });
  const end = Date.now() + 4000; let way = 1, steps = 0;
  while (Date.now() < end) { await page.mouse.wheel(0, 40 * way); if (++steps % 60 === 0) way = -way; await new Promise((r) => setTimeout(r, 8)); }
  const scrolled = await page.evaluate((from) => { const at = stats.at.filter((t) => t > from), to = performance.now(); return { at, raf: raf.slice(), ms: to - from }; }, from);
  const gaps = (all) => all.slice(1).map((t, i) => t - all[i]).filter((g) => g > 1);
  const drawn = gaps(scrolled.at);
  result.scroll = { perSecond: +(1000 * (drawn.length + 1) / scrolled.ms).toFixed(1), pictures: about(drawn), browser: about(gaps(scrolled.raf)) };
  await shot("scrolled");
}
if (o.type) {
  const [x, y] = o.type.split(",").map(Number);
  await page.mouse.click(x, y); await pause(0.8);
  // From the moment the page hears of a key until the app has drawn the next picture after it.
  await page.evaluate(() => { window.keys = []; addEventListener("keydown", () => keys.push(performance.now()), { capture: true }); });
  for (const key of "hello there") { await page.keyboard.press(key === " " ? "Space" : key); await pause(0.2); }
  const waits = await page.evaluate(() => keys.map((at) => stats.at.find((t) => t > at) - at));
  result.typing = about(waits.filter((w) => w === w)); await shot("typed");
}
const { processInfo } = await (await browser.newBrowserCDPSession()).send("SystemInfo.getProcessInfo");
const pids = processInfo.map((p) => p.id);
try {
  result.memoryMB = process.platform === "win32"
    ? Object.fromEntries(processInfo.map((p) => [p.type + p.id, Math.round(+execFileSync("powershell", ["-NoProfile", "-c", `(Get-Process -Id ${p.id}).PrivateMemorySize64`]).toString() / 1e6)]))
    : Object.fromEntries(processInfo.map((p) => [p.type + p.id, Math.round(+execFileSync("sh", ["-c", `awk '/^Pss:/{print $2}' /proc/${p.id}/smaps_rollup`]).toString() / 1e3)]));
  result.memoryAllMB = Object.values(result.memoryMB).reduce((a, b) => a + b, 0);
} catch (e) { result.memory = String(e).slice(0, 200); }
Object.assign(result, await page.evaluate(() => ({ times: window.times, commits: window.stats?.commits, frames: window.stats?.frames, wasmMB: window.memory ? Math.round(window.memory() / 1e6) : null, failed: window.failed, lines: window.lines?.slice(-25) })));
result.bytes = bytes; result.servedLater = await served(); result.by = Object.fromEntries(Object.entries(by).sort((a, b) => b[1] - a[1]).slice(0, 12)); result.said = said.slice(0, 15); result.took = Date.now() - t0;
writeFileSync(`${out}.json`, JSON.stringify(result, null, 1)); console.log(JSON.stringify(result, null, 1));
await browser.close();
