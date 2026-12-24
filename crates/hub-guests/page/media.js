// The microphone, the camera and the screen of this guest.

const CAMERA = { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30 }, facingMode: "user" };
const VOICE = { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 };

const NAMES = { voice: "microphone", camera: "camera", screen: "screen" };

/** Why there is no picture or sound, in words, or nothing if somebody only changed their mind. */
function reason(kind, error) {
  const name = NAMES[kind];
  if (error.name === "NotAllowedError") {
    return kind === "screen" ? null : `Your ${name} is blocked. Allow it for this page in your browser.`;
  }
  if (error.name === "NotFoundError") return `Couldn't find a ${name}.`;
  if (error.name === "NotReadableError") return `Couldn't use your ${name}. Another app might be using it.`;
  return `Couldn't use your ${name}.`;
}

/** Events: `change` whenever something goes on or off, `trouble` with a text or nothing. */
export class Media extends EventTarget {
  tracks = { voice: null, camera: null, screen: null };
  /** What the person wants to give. */
  wants = { voice: true, camera: true, screen: false };
  #context;
  #quiet;
  #meter;

  #changed(kind) {
    this.dispatchEvent(new CustomEvent("change", { detail: kind }));
  }

  /** What the others should know about. */
  get gives() {
    const { voice, camera, screen } = this.tracks;
    return { voice: !!voice && this.wants.voice, camera: !!camera, screen: !!screen };
  }

  async set(kind, on) {
    this.wants[kind] = on;
    let trouble = null;
    if (kind === "voice" && this.tracks.voice) {
      // It stays open, so that it is there at once.
      this.tracks.voice.enabled = on;
    } else if (on && !this.tracks[kind]) {
      try {
        const track = await this.#open(kind);
        if (this.wants[kind] && !this.tracks[kind]) this.#take(kind, track);
        else track.stop();
      } catch (error) {
        this.wants[kind] = false;
        trouble = reason(kind, error);
      }
    } else if (!on && this.tracks[kind]) {
      this.tracks[kind].stop();
      this.tracks[kind] = null;
    }
    this.dispatchEvent(new CustomEvent("trouble", { detail: trouble }));
    this.#changed(kind);
  }

  async #open(kind) {
    const devices = navigator.mediaDevices;
    if (!devices) throw new Error("this browser has none");
    if (kind === "screen") {
      const [track] = (await devices.getDisplayMedia({ video: { frameRate: { ideal: 30 } } })).getVideoTracks();
      track.contentHint = "detail";
      return track;
    }
    const stream = await devices.getUserMedia(kind === "voice" ? { audio: VOICE } : { video: CAMERA });
    return stream.getTracks()[0];
  }

  #take(kind, track) {
    this.tracks[kind] = track;
    // Somebody pulled it out, or stopped sharing in the browser.
    track.onended = () => {
      if (this.tracks[kind] !== track) return;
      this.tracks[kind] = null;
      this.wants[kind] = false;
      this.#changed(kind);
    };
    if (kind === "voice") this.#listen(track);
  }

  /** The browser only lets sound begin once somebody pressed something. */
  start() {
    this.#context ??= new AudioContext();
    this.#context.resume();
    if (this.tracks.voice) this.#listen(this.tracks.voice);
    return this.#context;
  }

  /** Something that says nothing, for somebody without a microphone. Otherwise it would look as if their line broke. */
  get quiet() {
    if (!this.#quiet) this.#quiet = this.start().createMediaStreamDestination().stream.getAudioTracks()[0];
    return this.#quiet;
  }

  #listen(track) {
    if (this.#context) this.#meter = new Meter(this.#context, new MediaStream([track]));
  }

  /** How loud the person is, from 0 to 1. */
  get level() {
    return this.gives.voice ? (this.#meter?.level ?? 0) : 0;
  }

  close() {
    for (const kind of Object.keys(this.tracks)) {
      this.tracks[kind]?.stop();
      this.tracks[kind] = null;
    }
  }
}

/** Measures how loud something is. */
export class Meter {
  #analyser;
  #samples = new Float32Array(1024);

  constructor(context, stream) {
    this.#analyser = context.createAnalyser();
    this.#analyser.fftSize = this.#samples.length;
    context.createMediaStreamSource(stream).connect(this.#analyser);
  }

  get level() {
    this.#analyser.getFloatTimeDomainData(this.#samples);
    const power = this.#samples.reduce((sum, sample) => sum + sample * sample, 0) / this.#samples.length;
    // From -60 decibels, which nobody hears, to -20, which is a clear voice.
    return Math.min(1, Math.max(0, (10 * Math.log10(power + 1e-9) + 60) / 40));
  }
}
