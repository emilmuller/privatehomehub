// The folders and files of a folder, as a list.

import { icon, make } from "./make.js";
import { count, shortDayOf, sizeOf } from "./words.js";

const KINDS = [
  [/^(audio)\//, "music"],
  [/^(text)\//, "notes"],
  [/(zip|compressed|tar|7z|rar)/, "archive"],
];

export function iconOf({ kind, mime }) {
  if (kind === "folder") return icon("folder");
  if (kind === "photo") return icon("photos");
  if (kind === "video") return icon("video");
  return icon(KINDS.find(([is]) => is.test(mime))?.[1] ?? "file");
}

export const aboutOf = ({ kind, inside, size, taken_at }) =>
  kind === "folder" ? count(inside ?? 0, "item") : `${sizeOf(size)}, ${shortDayOf(taken_at)}`;

/** `open` is for folders, and for files that this page can show. `save` is for all files. */
export function listOf(files, pictures, { open, save }) {
  return make(
    "ul",
    { class: "files" },
    ...files.map((file) => {
      const picture = make("span", { class: "sign" }, iconOf(file));
      if (file.has_preview) {
        pictures.get(file, "small").then(
          (src) => picture.replaceChildren(make("img", { alt: "", src })),
          () => {},
        );
      }
      const isFolder = file.kind === "folder";
      const opens = isFolder || file.has_preview;
      const main = make(
        "button",
        { type: "button", class: "file", on: { click: () => (opens ? open(file) : save(file)) } },
        picture,
        make("span", { class: "names" }, make("b", {}, file.name), make("small", {}, aboutOf(file))),
        isFolder && icon("chevron-right"),
      );
      const label = `Download ${file.name}`;
      const keep = make(
        "button",
        { type: "button", class: "keep", title: "Download", "aria-label": label, on: { click: () => save(file) } },
        icon("download"),
      );
      return make("li", {}, main, !isFolder && keep);
    }),
  );
}
