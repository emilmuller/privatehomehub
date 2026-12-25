// A call of Chrome with itself, through the same bad network and with the same recording.
//
//     node chrome.cjs <versus-chrome> <weather> <film.yuv> <speech.wav> <results> [best]
//
// Without `best`, it is what every page gets that does not ask for anything else. With it, Chrome is asked for the most
// that it can do: AV1, more bits for the voice and the pictures, and a fast beginning.

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const readline = require("node:readline");
const { chromium } = require("playwright");

const [program, weather, film, speech, results, best] = process.argv.slice(2);
const SECONDS = 40;

async function main() {
  const wire = spawn(program, ["wire", weather], { stdio: ["pipe", "pipe", "inherit"] });
  const first = await new Promise((done) => readline.createInterface({ input: wire.stdout }).once("line", done));
  const doors = first.split(" ").map(Number);

  const pictures = fs.createWriteStream(path.join(results, "pictures"));
  const sound = fs.createWriteStream(path.join(results, "sound.f32"));
  const server = http.createServer((request, response) => {
    if (request.method === "POST") {
      const file = request.url === "/sound" ? sound : pictures;
      const parts = [];
      request.on("data", (part) => parts.push(part));
      request.on("end", () => file.write(Buffer.concat(parts), () => response.end()));
      return;
    }
    const files = { "/film": film, "/speech": speech };
    if (request.url === "/worklet.js") {
      response.setHeader("content-type", "text/javascript");
      return response.end(WORKLET);
    }
    if (files[request.url]) return fs.createReadStream(files[request.url]).pipe(response);
    response.setHeader("content-type", "text/html");
    response.end("<!doctype html><title>A call</title>");
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));

  const browser = await chromium.launch({
    args: [
      "--autoplay-policy=no-user-gesture-required",
      "--disable-features=WebRtcHideLocalIpsWithMdns",
      "--enable-blink-features=MediaStreamInsertableStreams",
      "--disable-background-timer-throttling",
      "--disable-renderer-backgrounding",
    ],
  });
  const page = await browser.newPage();
  page.on("console", (said) => console.log(said.text()));
  page.on("pageerror", (error) => console.log("error:", error.message));
  await page.exposeFunction("tell", (line) => wire.stdin.write(line + "\n"));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const stats = await page.evaluate(call, { doors, best, seconds: SECONDS });
  fs.writeFileSync(path.join(results, "stats.json"), JSON.stringify(stats, null, 1));
  await browser.close();
  wire.stdin.end();
  server.close();
  await Promise.all([pictures, sound].map((file) => new Promise((done) => file.end(done))));
}

// What was said on the left, what was heard on the right.
const WORKLET = `registerProcessor("recorder", class extends AudioWorkletProcessor {
  process([said, heard]) {
    const both = new Float32Array(256);
    for (let n = 0; n < 128; n++) {
      both[2 * n] = said[0]?.[n] ?? 0;
      both[2 * n + 1] = heard[0]?.[n] ?? 0;
    }
    this.port.postMessage(both, [both.buffer]);
    return true;
  }
});`;

/* global tell */
async function call({ doors, best, seconds }) {
  const [WIDTH, HEIGHT, PACE] = [1280, 720, 30];
  const SIZE = (WIDTH * HEIGHT * 3) / 2;
  const film = await (await fetch("/film")).arrayBuffer();
  const all = film.byteLength / SIZE;
  // To its end and backwards again, so that it never jumps.
  const picture = (n) => {
    n %= 2 * all - 2;
    return new Uint8Array(film, (n < all ? n : 2 * all - 2 - n) * SIZE, SIZE);
  };

  const audio = new AudioContext({ sampleRate: 48000 });
  await audio.audioWorklet.addModule("/worklet.js");
  const speech = await audio.decodeAudioData(await (await fetch("/speech")).arrayBuffer());
  const talking = (offset) => {
    const source = new AudioBufferSourceNode(audio, { buffer: speech, loop: true });
    const line = new MediaStreamAudioDestinationNode(audio, { channelCount: 1 });
    source.connect(line);
    return { source, line, start: () => source.start(0, offset) };
  };
  const [one, other] = [talking(0), talking(speech.duration / 2)];
  const camera = new MediaStreamTrackGenerator({ kind: "video" });
  camera.contentHint = "motion";

  const sides = [0, 1].map(() => new RTCPeerConnection({ bundlePolicy: "max-bundle" }));
  const mine = new MediaStream([one.line.stream.getAudioTracks()[0], camera]);
  mine.getTracks().forEach((track) => sides[0].addTrack(track, mine));
  sides[1].addTrack(other.line.stream.getAudioTracks()[0], other.line.stream);
  if (best) {
    const { codecs } = RTCRtpReceiver.getCapabilities("video");
    const isIt = (it) => it.mimeType === "video/AV1";
    const video = sides[0].getTransceivers().find((it) => it.sender.track === camera);
    video.setCodecPreferences([...codecs.filter(isIt), ...codecs.filter((it) => !isIt(it))]);
  }
  sides.forEach((side, n) => {
    side.onicecandidate = async ({ candidate }) => {
      if (!candidate?.candidate || candidate.protocol !== "udp" || candidate.address.includes(":")) return;
      await tell(`${n} ${candidate.address}:${candidate.port}`);
      const parts = candidate.candidate.split(" ");
      // The other side sees the door that stands for this one.
      parts[5] = doors[1 - n];
      sides[1 - n].addIceCandidate({ ...candidate.toJSON(), candidate: parts.join(" ") });
    };
  });
  const connected = Promise.all(
    sides.map((side) => new Promise((done) => {
      side.onconnectionstatechange = () => { if (side.connectionState === "connected") done(); };
    })),
  );

  let began;
  const arrived = new Promise((done) => {
    const theirs = new MediaStream();
    sides[1].ontrack = ({ track }) => {
      theirs.addTrack(track);
      if (theirs.getTracks().length === 2) done(theirs);
    };
  });
  // Without somebody who listens, Chrome does not play it.
  const listen = (track) => {
    const element = new Audio();
    element.srcObject = new MediaStream([track]);
    element.volume = 0;
    element.play();
  };
  sides[0].ontrack = ({ track }) => listen(track);

  console.log("ready");
  const start = performance.now();
  // Chrome only listens to these wishes when they come from the other side.
  const wish = ({ type, sdp }) => {
    if (!best) return { type, sdp };
    const wishes = { opus: ";maxaveragebitrate=96000", AV1: ";x-google-start-bitrate=2000;x-google-max-bitrate=6000" };
    const kinds = Object.fromEntries([...sdp.matchAll(/a=rtpmap:(\d+) (\w+)/g)].map(([, id, name]) => [id, name]));
    const lines = sdp.split("\r\n").map((line) => line + (wishes[kinds[line.match(/^a=fmtp:(\d+) /)?.[1]]] ?? ""));
    return { type, sdp: lines.join("\r\n") };
  };
  await sides[0].setLocalDescription();
  await sides[1].setRemoteDescription(wish(sides[0].localDescription));
  await sides[1].setLocalDescription();
  await sides[0].setRemoteDescription(wish(sides[1].localDescription));
  const theirs = await arrived;
  // Nothing draws the pictures, because without a graphics card that would keep the whole computer busy.
  listen(theirs.getAudioTracks()[0]);
  await connected;
  console.log(`connected after ${Math.round(performance.now() - start)} ms`);

  const recorder = new AudioWorkletNode(audio, "recorder", { numberOfInputs: 2, channelCount: 1, channelCountMode: "explicit" });
  one.source.connect(recorder, 0, 0);
  audio.createMediaStreamSource(new MediaStream(theirs.getAudioTracks())).connect(recorder, 0, 1);
  recorder.connect(audio.destination);
  const recorded = [];
  recorder.port.onmessage = ({ data }) => recorded.push(data);

  // What is seen. The number of a picture is found by when it was filmed.
  const filmed = [];
  const seen = [];
  (async () => {
    const pictures = new MediaStreamTrackProcessor({ track: theirs.getVideoTracks()[0], maxBufferSize: 60 }).readable;
    const reader = pictures.getReader();
    for (;;) {
      const { value: frame, done } = await reader.read();
      if (done) return;
      const at = performance.now() - began;
      const [width, height] = [frame.codedWidth, frame.codedHeight];
      const record = new Uint8Array(28 + (width * height * 3) / 2);
      const head = new DataView(record.buffer);
      const { visibleRect: rect } = frame;
      const layout = [
        { offset: 28, stride: width },
        { offset: 28 + width * height, stride: width / 2 },
        { offset: 28 + (width * height * 5) / 4, stride: width / 2 },
      ];
      await frame.copyTo(record, { rect: { x: rect.x, y: rect.y, width, height }, layout });
      frame.close();
      const n = readNumber(record.subarray(28), width, height);
      head.setUint32(0, n, true);
      head.setFloat64(4, filmed[n] ?? -1, true);
      head.setFloat64(12, at, true);
      head.setUint32(20, width, true);
      head.setUint32(24, height, true);
      // Sending them right away would keep the computer busy, and Chrome would compress fewer pictures.
      seen.push(record);
    }
  })();

  /// Eleven squares in the corner are black or white.
  function readNumber(light, width, height) {
    let n = 0;
    for (let bit = 0; bit < 11; bit++) {
      const x = Math.round(((bit + 0.5) * 32 * width) / WIDTH);
      const y = Math.round((16 * height) / HEIGHT);
      if (light[y * width + x] > 128) n |= 1 << bit;
    }
    return n;
  }
  function writeNumber(picture, n) {
    const out = picture.slice();
    for (let bit = 0; bit < 11; bit++) {
      const light = (n >> bit) & 1 ? 235 : 16;
      for (let y = 0; y < 32; y++) out.fill(light, y * WIDTH + bit * 32, y * WIDTH + bit * 32 + 32);
    }
    return out;
  }

  await tell("begin");
  one.start();
  other.start();
  began = performance.now();
  const writer = camera.writable.getWriter();
  for (let n = 0; n < seconds * PACE; n++) {
    const due = began + (n * 1000) / PACE;
    const wait = due - performance.now();
    if (wait > 0) await new Promise((done) => setTimeout(done, wait));
    const data = writeNumber(picture(n), n);
    filmed.push(performance.now() - began);
    const frame = new VideoFrame(data, { format: "I420", codedWidth: WIDTH, codedHeight: HEIGHT, timestamp: Math.round(due * 1000) });
    writer.write(frame);
  }
  await new Promise((done) => setTimeout(done, 1000));
  const stats = [];
  for (const side of sides) stats.push(...(await side.getStats()).values());
  recorder.port.onmessage = null;
  // Many at once, because one request for each takes longer than the call.
  while (seen.length) await fetch("/pictures", { method: "POST", body: new Blob(seen.splice(0, 32)) });
  await fetch("/sound", { method: "POST", body: new Blob(recorded) });
  return stats.filter((it) => /outbound-rtp|media-source|inbound-rtp|codec|candidate-pair/.test(it.type));
}

main().then(() => process.exit(0));
