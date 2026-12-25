// The way of sound and pictures between this browser and the hub.

import { Kind } from "./seal.js";

/** As many others as fit into a call. */
const PEOPLE = 15;
const SCREENS = 2;
const NAMES = Object.keys(Kind);

export const canSeal =
  "RTCRtpScriptTransform" in window || "createEncodedStreams" in (window.RTCRtpSender?.prototype ?? {});

const isStandard = "RTCRtpScriptTransform" in window;

/** Only what the apps of the hub can read. */
function codecs(kind, prefers) {
  const all = RTCRtpReceiver.getCapabilities(kind)?.codecs ?? [];
  if (kind === "audio") return all.filter((codec) => codec.mimeType === "audio/opus");
  const pictures = all.filter((codec) => /H264/.test(codec.mimeType) && /packetization-mode=1/.test(codec.sdpFmtpLine));
  const rank = (codec) => (codec.sdpFmtpLine.includes(`profile-level-id=${prefers}`) ? 0 : 1);
  pictures.sort((one, other) => rank(one) - rank(other));
  return [...pictures, ...all.filter((codec) => codec.mimeType === "video/rtx")];
}

export class Call extends EventTarget {
  #line;
  #worker;
  #words;
  #senders = new Map();
  #slots = { people: [], screens: [] };
  #wish = "";

  /** `part` names this guest in the call, and `servers` tell a browser how it looks from outside. */
  constructor({ part, servers }) {
    super();
    this.#worker = new Worker(new URL("worker.js", import.meta.url), { type: "module" });
    this.#worker.postMessage({ part });
    this.#line = new RTCPeerConnection({
      iceServers: servers.length ? [{ urls: servers }] : [],
      bundlePolicy: "max-bundle",
      ...(!isStandard && { encodedInsertableStreams: true }),
    });
    this.#line.onconnectionstatechange = () =>
      this.dispatchEvent(new CustomEvent("way", { detail: this.#line.connectionState }));
    this.#words = this.#line.createDataChannel("words");
    this.#words.onopen = () => this.#words.send(this.#wish);
    this.#words.onmessage = ({ data }) => this.#hears(JSON.parse(data));

    this.#gives(Kind.Voice, "audio", [{ maxBitrate: 40_000, priority: "high", networkPriority: "high" }]);
    this.#gives(Kind.Camera, "video", [{ maxBitrate: 1_500_000, maxFramerate: 30, scalabilityMode: "L1T2" }]);
    this.#gives(Kind.Small, "video", [
      { maxBitrate: 160_000, maxFramerate: 15, scaleResolutionDownBy: 4, priority: "medium" },
    ]);
    this.#gives(Kind.Screen, "video", [{ maxBitrate: 2_500_000, maxFramerate: 30, scalabilityMode: "L1T2" }]);
    for (let slot = 0; slot < PEOPLE; slot++) this.#slots.people.push(this.#gets());
    for (let slot = 0; slot < SCREENS; slot++) this.#slots.screens.push(this.#gets());
  }

  #gives(kind, type, sendEncodings) {
    let way;
    try {
      way = this.#line.addTransceiver(type, { direction: "sendonly", sendEncodings });
    } catch {
      // Not every browser can leave out every second picture.
      sendEncodings.forEach((encoding) => delete encoding.scalabilityMode);
      way = this.#line.addTransceiver(type, { direction: "sendonly", sendEncodings });
    }
    way.setCodecPreferences(codecs(type, "42e0"));
    this.#seals(way.sender, { kind });
    this.#senders.set(kind, way);
  }

  /** Room for the sound and the picture of somebody else. */
  #gets() {
    const ways = ["audio", "video"].map((type) => {
      const way = this.#line.addTransceiver(type, { direction: "recvonly" });
      way.setCodecPreferences(codecs(type, "6400"));
      this.#seals(way.receiver, {});
      return way;
    });
    const [sound, picture] = ways.map((way) => new MediaStream([way.receiver.track]));
    return { ways, sound, picture };
  }

  #seals(end, options) {
    if (isStandard) {
      end.transform = new RTCRtpScriptTransform(this.#worker, options);
    } else {
      const { readable, writable } = end.createEncodedStreams();
      this.#worker.postMessage({ readable, writable, ...options }, [readable, writable]);
    }
  }

  /** What the hub has to know to answer. */
  async offer() {
    const { type, sdp } = await this.#line.createOffer();
    // The computer that shares its screen sends what it plays in stereo. Browsers make mono of it unless they are told.
    await this.#line.setLocalDescription({ type, sdp: sdp.replaceAll("useinbandfec=1", "useinbandfec=1;stereo=1") });
    await new Promise((done) => {
      const look = () => this.#line.iceGatheringState === "complete" && done();
      this.#line.addEventListener("icegatheringstatechange", look);
      look();
      // Some networks never tell.
      setTimeout(done, 2000);
    });
    const mids = ({ ways }) => ways.map((way) => way.mid);
    return {
      sdp: this.#line.localDescription.sdp,
      gives: [...this.#senders].map(([kind, way]) => [NAMES[kind], way.mid]),
      people: this.#slots.people.map(mids),
      screens: this.#slots.screens.map(mids),
    };
  }

  async answer(sdp) {
    await this.#line.setRemoteDescription({ type: "answer", sdp });
  }

  /** Everybody else, by seat, and the key of the call. */
  knows(seats, key) {
    this.#worker.postMessage({ seats, key });
  }

  /** Sends this from now on, or nothing. */
  async give(kind, track) {
    await this.#senders.get(kind).sender.replaceTrack(track);
  }

  async limit(kind, change) {
    const { sender } = this.#senders.get(kind);
    const how = sender.getParameters();
    if (!how.encodings?.length) return;
    Object.assign(how.encodings[0], change);
    await sender.setParameters(how).catch(() => {});
  }

  /** Which pictures are drawn, and how large. The hub does not send any others. */
  wish(cameras, screens) {
    const wish = JSON.stringify({ cameras, screens });
    if (wish === this.#wish) return;
    this.#wish = wish;
    if (this.#words.readyState === "open") this.#words.send(wish);
  }

  #hears({ notice, people, screens }) {
    const seats = new Map(notice?.seats ?? []);
    const slots = new Map();
    people.forEach((seat, index) => seat !== null && slots.set(seat, { ...this.#slots.people[index] }));
    screens.forEach((seat, index) => {
      if (slots.has(seat)) slots.get(seat).screen = this.#slots.screens[index];
    });
    this.dispatchEvent(new CustomEvent("others", { detail: { seats, slots, notice } }));
  }

  stats() {
    return this.#line.getStats();
  }

  close() {
    this.#line.close();
    this.#worker.terminate();
  }
}
