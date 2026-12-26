// The call in a small window in front of everything else, for somebody who shares another tab or looks something up.
// Chrome opens it by itself when they leave the tab.

const SIZE = { width: 420, height: 260 };

export const canBeMini = "documentPictureInPicture" in window;

export class MiniWindow {
  #what;
  /** Where it was in the page. */
  #home = document.createComment("the call");
  #moved;
  #window;

  /** `what` goes into the window, and `moved` is called whenever it is somewhere else. */
  constructor(what, moved) {
    this.#what = what;
    this.#moved = moved;
  }

  /** Whether the browser may open the window by itself. */
  offer(may) {
    try {
      navigator.mediaSession?.setActionHandler("enterpictureinpicture", may && canBeMini ? () => this.open() : null);
    } catch {
      // Not every browser does so.
    }
  }

  async open() {
    if (this.#window) return;
    const mini = await documentPictureInPicture.requestWindow(SIZE).catch(() => undefined);
    if (!mini) return;
    this.#window = mini;
    mini.addEventListener("pagehide", () => this.#window === mini && this.close());
    const { body, head, documentElement } = mini.document;
    const style = Object.assign(mini.document.createElement("link"), { rel: "stylesheet" });
    style.href = new URL("style.css", document.baseURI);
    await new Promise((done) => {
      style.onload = style.onerror = done;
      head.append(style);
    });
    if (this.#window !== mini) return;
    documentElement.lang = document.documentElement.lang;
    mini.document.title = document.title;
    body.className = "mini";
    body.dataset.view = "call";
    this.#what.replaceWith(this.#home);
    body.append(this.#what);
    document.body.classList.add("away");
    this.#moved();
  }

  /** The call goes back into the page. */
  close() {
    const mini = this.#window;
    if (!mini) return;
    this.#window = undefined;
    if (this.#home.isConnected) {
      this.#home.replaceWith(this.#what);
      document.body.classList.remove("away");
      this.#moved();
    }
    mini.close();
  }
}
