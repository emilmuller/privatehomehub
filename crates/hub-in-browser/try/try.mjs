// Signs in to a test home with a page, the way somebody would do it, and looks at what is left afterwards.
//
// node try.mjs <folder with the page> <address of the hub> <relay> <the example "browser" of hub-client> <folder for pictures>
//
// Instead of a folder it can be the address of a page that is online. An empty relay means those that every home uses.
import { execFileSync, spawn } from "node:child_process";
import { createHash, X509Certificate } from "node:crypto";
import { createReadStream, mkdtempSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:https";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const { chromium } = createRequire(process.env.PLAYWRIGHT ?? import.meta.url)("playwright");
const [folder, hub, relay, program, out] = process.argv.slice(2);
// Passkeys belong to this name, so the page has to seem to come from there.
const isOnline = folder.startsWith("https:");
const HOME = isOnline ? folder : "https://emilmuller.github.io/hub/";
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm" };

/// The other device, see the example.
const device = spawn(program, [hub, process.env.WHO ?? "bob", "123"], { stdio: ["pipe", "pipe", "inherit"] });
const heard = createInterface({ input: device.stdout })[Symbol.asyncIterator]();
const hears = async () => JSON.parse((await heard.next()).value);
const tells = (line) => device.stdin.write(`${line}\n`);
const asks = (line) => (tells(line), hears());

// It comes from a server on this computer, because a page is too large to hand it to the browser piece by piece.
const secret = path.join(mkdtempSync(path.join(tmpdir(), "page-")), "tls");
execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "2",
  "-subj", `/CN=${new URL(HOME).host}`, "-addext", `subjectAltName=DNS:${new URL(HOME).host}`, "-keyout", `${secret}.key`,
  "-out", `${secret}.crt`], { stdio: "ignore" });
const [key, cert] = [readFileSync(`${secret}.key`), readFileSync(`${secret}.crt`)];
const known = new X509Certificate(cert).publicKey.export({ type: "spki", format: "der" });
const server = createServer({ key, cert }, (asked, answer) => {
  const name = path.normalize(new URL(asked.url, HOME).pathname).slice(new URL(HOME).pathname.length) || "index.html";
  const file = path.join(folder, name);
  const found = statSync(file, { throwIfNoEntry: false });
  if (!found?.isFile()) return answer.writeHead(404).end();
  answer.writeHead(200, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream", "content-length": found.size });
  if (asked.method === "HEAD") return answer.end();
  createReadStream(file).pipe(answer);
});
await new Promise((listens) => server.listen(0, "127.0.0.1", listens));

const browser = await chromium.launch({
  args: [...(isOnline ? [] : [`--host-resolver-rules=MAP ${new URL(HOME).host} 127.0.0.1:${server.address().port}`,
    `--ignore-certificate-errors-spki-list=${createHash("sha256").update(known).digest("base64")}`]), "--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist",
    "--disable-features=LocalNetworkAccessChecks,LocalNetworkAccessChecksWebSockets"],
});
// The page draws on a canvas, so whoever runs this reads from the pictures what a step has to know.
const typed = createInterface({ input: process.stdin })[Symbol.asyncIterator]();
const reads = async (what) => {
  console.log(`>> ${what}`);
  return (await typed.next()).value.trim();
};
const [width, height] = (process.env.SIZE ?? "1000x760").split("x").map(Number);
const context = await browser.newContext({ viewport: { width, height }, userAgent: process.env.AGENT,
  colorScheme: process.env.DARK ? "dark" : "light", hasTouch: width < 600, isMobile: width < 600 });
const page = await context.newPage();
page.on("console", (said) => console.log(`page ${said.type()}: ${said.text().slice(0, 600)}`));
page.on("pageerror", (error) => console.log(`page fails: ${String(error.stack ?? error).slice(0, 900)}`));
if (process.env.NET) {
  page.on("websocket", (socket) => {
    console.log(`socket ${socket.url()}`);
    socket.on("close", () => console.log(`socket closed ${socket.url()}`));
    socket.on("socketerror", (error) => console.log(`socket fails ${error}`));
    socket.on("framesent", ({ payload }) => console.log(`sent ${payload.length}`));
    socket.on("framereceived", ({ payload }) => console.log(`received ${payload.length}`));
  });
  page.on("requestfailed", (asked) => console.log(`request fails ${asked.url()} ${asked.failure().errorText}`));
}
if (process.env.GL) await page.addInitScript(() => Object.defineProperty(navigator, "gpu", { value: undefined }));

const steers = await context.newCDPSession(page);
await steers.send("WebAuthn.enable");
await steers.send("WebAuthn.addVirtualAuthenticator", {
  options: { protocol: "ctap2", ctap2Version: "ctap2_1", transport: "internal", hasResidentKey: true, hasUserVerification: true,
    isUserVerified: true, hasPrf: true, automaticPresenceSimulation: true },
});

/// What a browser does with a question of the example.
const answers = (asked) => page.evaluate(async (asked) => {
  const bytes = (text) => Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (one) => one.charCodeAt(0));
  const text = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
  const { rp, user, only, rpId, secretFor } = asked.create ?? asked.ask;
  const extensions = { prf: { eval: { first: bytes(secretFor) } } }, challenge = new Uint8Array(32), userVerification = "required";
  const made = asked.create
    ? await navigator.credentials.create({ publicKey: { rp, user: { ...user, id: bytes(user.id) }, challenge, extensions,
        pubKeyCredParams: [{ type: "public-key", alg: -7 }], attestation: "none", authenticatorSelection: { residentKey: "required", userVerification } } })
    : await navigator.credentials.get({ publicKey: { rpId, challenge, extensions, userVerification, allowCredentials: only.map((id) => ({ type: "public-key", id: bytes(id) })) } });
  const secret = made.getClientExtensionResults().prf?.results?.first;
  return { id: text(made.rawId), attestation: made.response.attestationObject && text(made.response.attestationObject), secret: secret && text(secret) };
}, asked);

/// Where things are in the pictures.
const AT = { passkey: [width / 2, 390], device: [width / 2, 440], account: [width - 28, 26],
  signOut: [width - 40, 102], photos: [224, 710],
  ...JSON.parse(process.env.AT ?? "{}") };
const clicks = (what) => page.mouse.click(...AT[what]);
const shot = (name) => page.screenshot({ path: path.join(out, `${name}.png`) });
const pause = (seconds) => page.waitForTimeout(seconds * 1000);
const open = async () => {
  await page.goto("about:blank");
  await page.goto(relay ? `${HOME}#relay=${relay}` : HOME);
  await page.waitForFunction(() => !document.getElementById("loading"), null, { timeout: 60000 });
  await pause(2);
};

const steps = {
  async open() {
    if (process.env.STEPS?.includes("idle")) await page.clock.install();
    await open();
    await shot("1-sign-in");
  },
  async passkey() {
    console.log(await asks("browsers"));
    let said = await asks("passkey");
    while (said.create || said.ask) {
      tells(JSON.stringify(await answers(said)));
      said = await hears();
    }
    console.log(said);
    await clicks("passkey");
    await pause(1);
    await shot("2-passkey");
    await pause(5);
    await shot("3-inside");
    console.log(await asks("devices"));
  },
  async home() {
    // How long Home and the photos take, for a connection that is slower than this one.
    for (const at of [1, 3, 6, 10]) await pause(at === 1 ? 1 : 3), await shot(`home-${at}`);
    await clicks("photos");
    for (const at of [2, 5, 10, 20]) await pause(at === 2 ? 2 : at / 2), await shot(`photos-${at}`);
  },
  async approve() {
    await clicks("device");
    await pause(4);
    await shot("4-code");
    const code = await reads("The code in 4-code.png:");
    console.log(await asks(`approve ${code}`));
    await pause(1);
    await shot("5-digits");
    console.log(await asks(await reads("allow or deny, if 5-digits.png shows the same number:")));
    await pause(4);
    await shot("6-inside");
    console.log(await asks("devices"));
  },
  async alone() {
    // The same without anybody who looks: the code is what the page made of 8 random bytes, see `new_code` in hub-crypto.
    console.log(await asks("browsers"));
    await page.addInitScript(() => {
      const [fills, made] = [crypto.getRandomValues.bind(crypto), (globalThis.codes = [])];
      Crypto.prototype.getRandomValues = (bytes) => {
        fills(bytes);
        if (bytes.byteLength === 8) {
          const letters = [...new Uint8Array(bytes.buffer, bytes.byteOffset, 8)].map((byte) => "abcdefghijkmnpqrstuvwxyz23456789"[byte % 32]);
          made.push(`${letters.slice(0, 4).join("")}-${letters.slice(4).join("")}`);
        }
        return bytes;
      };
    });
    await open();
    await clicks("device");
    await pause(10);
    await shot("4-code");
    let said;
    for (const code of (await page.evaluate(() => globalThis.codes)).reverse()) {
      said = await asks(`approve ${code}`);
      console.log(code, said);
      if (said.name) break;
    }
    await pause(2);
    await shot("5-digits");
    console.log(await asks("allow"));
    await pause(8);
    await shot("6-inside");
    console.log(await asks("devices"));
  },
  async app() {
    // The same with the app as the other device, which somebody has to use.
    await clicks("device");
    await pause(4);
    await shot("4-code");
    await reads("Enter the code in 4-code.png in the app, then press Enter here.");
    await shot("5-digits");
    await reads("Allow it there, then press Enter here.");
    await pause(4);
    await shot("6-inside");
  },
  async out() {
    const loaded = page.waitForEvent("load");
    await clicks("account");
    await pause(1);
    await clicks("signOut");
    await loaded;
    await page.waitForFunction(() => !document.getElementById("loading"), null, { timeout: 60000 });
    await pause(2);
    await shot("7-signed-out");
    console.log(await asks("devices"));
  },
  async offline() {
    await reads("Stop the home, then press Enter.");
    await clicks("passkey");
    await pause(20);
    await shot("9-offline");
  },
  async idle() {
    // Nobody does anything for as long as it takes, on a clock that goes faster.
    await page.clock.fastForward("14:30");
    await pause(3);
    await shot("8-soon");
    const loaded = page.waitForEvent("load");
    await page.clock.fastForward("00:40");
    await loaded;
    console.log(await asks("devices"));
  },
  async use() {
    // One line for each thing that somebody does there: click 100 200, type words, key Escape, drag 1 2 3 4, wheel 1 2 300,
    // tap 100 200, back, wait 2, shot name. An empty line ends it.
    const does = {
      click: (x, y) => page.mouse.click(+x, +y),
      twice: (x, y) => page.mouse.dblclick(+x, +y),
      right: (x, y) => page.mouse.click(+x, +y, { button: "right" }),
      move: (x, y) => page.mouse.move(+x, +y),
      drag: async (x, y, toX, toY) => {
        await page.mouse.move(+x, +y);
        await page.mouse.down();
        await page.mouse.move(+toX, +toY, { steps: 12 });
        await page.mouse.up();
      },
      wheel: async (x, y, by) => {
        await page.mouse.move(+x, +y);
        await page.mouse.wheel(0, +by);
      },
      tap: (x, y) => page.touchscreen.tap(+x, +y),
      back: () => page.goBack({ timeout: 1000 }).catch(() => {}),
      type: (...words) => page.keyboard.type(words.join(" ")),
      key: (key) => page.keyboard.press(key),
      size: (width, height) => page.setViewportSize({ width: +width, height: +height }),
      wait: (seconds) => pause(+seconds),
      shot: (name) => shot(name),
    };
    for (let line; (line = await reads("next")); ) {
      const [what, ...how] = line.split(" ");
      await Promise.resolve(does[what]?.(...how)).catch((error) => console.log(String(error)));
    }
  },
  async left() {
    // Whatever a page can keep.
    console.log("kept:", await page.evaluate(async () => ({
      local: localStorage.length, session: sessionStorage.length, cookies: document.cookie,
      databases: await indexedDB.databases(), caches: await caches.keys(), history: history.state,
    })));
  },
};
try {
  for (const step of (process.env.STEPS ?? "open,passkey,left").split(",")) {
    console.log(`-- ${step}`);
    await steps[step]();
  }
} finally {
  device.stdin.end();
  process.stdin.destroy();
  await browser.close();
  server.close();
}
