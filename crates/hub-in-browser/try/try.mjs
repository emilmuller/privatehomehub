// Signs in to a test home with a page, the way somebody would do it, and looks at what is left afterwards.
//
// node try.mjs <address of the page> <address of the hub> <the example "browser" of hub-client> <folder for pictures>
//
// Start the hub with `homehub-test-home --site <what build.sh has made> --browsers-here`. It serves the page then, without
// encryption around it and only on this computer, at the address that it says, such as http://localhost:7481.
import { spawn } from "node:child_process";
import { createRequire } from "node:module";
import path from "node:path";
import { createInterface } from "node:readline";

const { chromium } = createRequire(process.env.PLAYWRIGHT ?? import.meta.url)("playwright");
const [HOME, hub, program, out] = process.argv.slice(2);
const [USER, PASSWORD] = [process.env.WHO ?? "bob", process.env.PASSWORD ?? "123"];

/// The other device, see the example.
const device = spawn(program, [hub, USER, "123"], { stdio: ["pipe", "pipe", "inherit"] });
const heard = createInterface({ input: device.stdout })[Symbol.asyncIterator]();
const hears = async () => JSON.parse((await heard.next()).value);
const tells = (line) => device.stdin.write(`${line}\n`);
const asks = (line) => (tells(line), hears());

// It draws with WebGPU, as most browsers do, also where there is no graphics card. With GL=1, it draws with WebGL instead.
const browser = await chromium.launch({ args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
  "--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan", "--use-vulkan=swiftshader",
  // Such as MAP localhost:7484 localhost:7485, to go through something that is as slow as a way through the internet.
  `--host-resolver-rules=${process.env.WAY ?? ""}`] });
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
// Without a graphics card, the app leaves out glass and other effects. With CARD=1, the page believes that there is one.
if (process.env.CARD) {
  await page.addInitScript(() => {
    if (globalThis.GPUAdapterInfo) Object.defineProperty(GPUAdapterInfo.prototype, "isFallbackAdapter", { value: false });
    const { getParameter } = WebGL2RenderingContext.prototype;
    WebGL2RenderingContext.prototype.getParameter = function (what) {
      const said = getParameter.call(this, what);
      return typeof said === "string" ? said.replaceAll(/swiftshader/gi, "Card") : said;
    };
  });
}
if (process.env.GL) await page.addInitScript(() => Object.defineProperty(navigator, "gpu", { value: undefined }));

/// Where things are in the pictures.
const AT = { username: [width / 2, 354], device: [width / 2, 523], account: [width - 28, 26], signOut: [width - 40, 102],
  photos: [224, 710], close: [width - 32, 34], bar: [width / 2, height - 47],
  ...JSON.parse(process.env.AT ?? "{}") };
const clicks = (what, how) => page.mouse.click(...AT[what], how);
const shot = async (name, clip) => {
  const taken = await page.screenshot({ path: path.join(out, `${name}.png`), clip });
  // For whoever only sees the log.
  if (process.env.TELL) console.log(`  picture ${name}: ${taken.toString("base64")}`);
};
const pause = (seconds) => page.waitForTimeout(seconds * 1000);
const open = async () => {
  await page.goto("about:blank");
  await page.goto(HOME);
  await page.waitForFunction(() => !document.getElementById("loading"), null, { timeout: 60000 });
  await pause(2);
};

const signIn = async (name, password) => {
  await clicks("username");
  await page.keyboard.type(name);
  await page.keyboard.press("Tab");
  await page.keyboard.type(password);
  await page.keyboard.press("Enter");
};

/// Says how long the page works on each picture while something moves, and how much time is from one to the next. Without a
/// graphics card, all the rest takes much longer than on a computer that people have, so look at the work.
const smooth = async (name, moves) => {
  await page.evaluate(() => {
    const [ask, took] = [window.requestAnimationFrame, (globalThis.took = [])];
    globalThis.untimed = ask;
    window.requestAnimationFrame = (draw) => ask.call(window, (at) => {
      const began = performance.now();
      draw(at);
      took.push([began, performance.now() - began]);
    });
  });
  await moves();
  const took = await page.evaluate(() => ((window.requestAnimationFrame = globalThis.untimed), globalThis.took));
  const [work, apart] = [took.map(([, work]) => work), took.slice(1).map(([at], index) => at - took[index][0])];
  const say = (all) => {
    const sorted = all.toSorted((one, other) => one - other);
    return [0.5, 0.95, 1].map((share) => (sorted[Math.ceil(sorted.length * share) - 1] ?? 0).toFixed(1)).join(" / ");
  };
  console.log(`${name}: ${took.length} pictures, ms of work ${say(work)}, ms apart ${say(apart)} (half / 95 % / all)`);
};

const steps = {
  async open() {
    console.log(await asks("browsers"));
    if (process.env.STEPS?.includes("idle")) await page.clock.install();
    await open();
    await shot("1-sign-in");
  },
  async wrong() {
    // Nobody can tell a name that doesn't exist from a wrong password.
    for (const [name, password] of [[USER, "124"], ["nobody", PASSWORD]]) {
      await signIn(name, password);
      await pause(4);
      await shot(`2-wrong-${name}`);
      await open();
    }
  },
  async password() {
    await signIn(USER, PASSWORD);
    await pause(1);
    await shot("2-password");
    await pause(5);
    await shot("3-inside");
    console.log(await asks("devices"));
  },
  async home() {
    // How long Home and the photos take, for a connection that is slower than this one.
    for (const at of [1, 3, 6, 10]) await pause(at === 1 ? 1 : 3), await shot(`home-${at}`);
    await clicks("photos");
    for (const at of [2, 5, 10, 20]) await pause(at === 2 ? 2 : at / 2), await shot(`photos-${at}`);
    await clicks("close");
    await pause(1);
  },
  async bar() {
    // The pointer comes to the bar at the bottom of Home, goes along it and leaves, and a menu opens there.
    const [y, clip] = [height - 47, { x: 0, y: height - 330, width, height: 330 }];
    const goes = async (from, to) => {
      for (let x = from; x !== to; x += Math.sign(to - from) * 5) await page.mouse.move(x, y), await page.waitForTimeout(8);
    };
    await pause(8);
    await shot("bar", clip);
    await smooth("comes for the first time", async () => (await page.mouse.move(width / 2, y), await pause(1)));
    await shot("bar-large", clip);
    await clicks("bar", { button: "right" });
    await pause(1);
    await shot("bar-menu", clip);
    await page.keyboard.press("Escape");
    for (const time of ["first", "second"]) {
      await page.mouse.move(width / 2, height / 2);
      await pause(1);
      await smooth(`comes, ${time} time`, async () => (await page.mouse.move(width * 0.3, y), await pause(0.5)));
      await smooth(`goes along, ${time} time`, () => goes(width * 0.3, width * 0.3 + 500));
      await smooth(`leaves, ${time} time`, async () => (await page.mouse.move(width * 0.7, height / 2), await pause(0.7)));
    }
    // If that was too much for the graphics card, the app has turned off some of its effects by now.
    await pause(2);
    await shot("bar-after", clip);
  },
  async approve() {
    await clicks("device");
    await pause(4);
    await shot("4-code");
    const code = await reads("The code in 4-code.png:");
    console.log(await asks(`approve ${code}`));
    console.log(await asks(await reads("allow or deny:")));
    await pause(4);
    await shot("6-inside");
    console.log(await asks("devices"));
  },
  async alone() {
    // The same without anybody who looks: the code is what the page made of 8 random bytes, see `new_code` in hub-crypto.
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
    await signIn(USER, PASSWORD);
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
    // tap 100 200, back, wait 2, shot name. "device address" and so on is what the other device does. An empty line ends it.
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
      device: async (...words) => console.log(JSON.stringify(await asks(words.join(" ")))),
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
  for (const step of (process.env.STEPS ?? "open,password,left").split(",")) {
    console.log(`-- ${step}`);
    await steps[step]();
  }
} finally {
  device.stdin.end();
  process.stdin.destroy();
  await browser.close();
}
