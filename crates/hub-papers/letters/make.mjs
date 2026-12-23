// Turns the letters in this folder into what somebody would hand in: photos taken at a kitchen table, PDFs, Word files,
// emails and copied text. The results are in `made`, so this only has to run after a letter was changed.
//
//   npm install --prefix /tmp/letters playwright @fontsource/caveat
//   NODE_PATH=/tmp/letters/node_modules node make.mjs
import { createRequire } from "node:module";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");
const handwriting = readFileSync(require.resolve("@fontsource/caveat/files/caveat-latin-400-normal.woff2"));

const STYLE = `
  @font-face { font-family: Hand; src: url(data:font/woff2;base64,${handwriting.toString("base64")}); }
  * { box-sizing: border-box }
  .page { width: 794px; min-height: 1123px; padding: 70px 76px; background: #fdfcf8; color: #222;
    font: 17px/1.5 "Liberation Serif", serif }
  h1 { font-size: 28px } h2 { font-size: 20px; color: #456 }
  table { width: 100%; border-collapse: collapse; margin: 24px 0 }
  td, th { border: 1px solid #aaa; padding: 7px 9px; text-align: left; vertical-align: top }
  .num, .right { text-align: right }
  .row { display: flex; justify-content: space-between; gap: 24px }
  .slip { background: #fbeec2; padding: 18px; margin: 60px 0 16px; border-top: 1px dashed #777 }
  .cut { border: 0; border-top: 2px dashed #888; margin: 50px 0 20px }
  .hand { font: 34px/1.35 Hand; color: #234a9a }
  .party { text-align: center; font: 24px/1.7 "Liberation Sans"; padding: 60px 20px; border: 6px double #c58; }
  .receipt { width: 330px; margin: auto; font: 14px/1.5 "Liberation Mono" } .receipt td, .receipt th { border: 0; padding: 2px }`;

/** The same small irregularities every time, so that two runs measure the same pictures. */
function random(name) {
  let seed = [...name].reduce((sum, letter) => (sum * 31 + letter.codePointAt(0)) >>> 0, 7);
  return (from, to) => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return from + ((to - from) * seed) / 2 ** 32;
  };
}

async function photo(page, html, name) {
  const some = random(name);
  const turn = `rotateX(${some(3, 11)}deg) rotateY(${some(-8, 8)}deg) rotateZ(${some(-4, 4)}deg)`;
  await page.setViewportSize({ width: 960, height: 1280 });
  await page.setContent(`<style>${STYLE}
    body { margin: 0; height: 1280px; overflow: hidden; background: linear-gradient(${some(0, 180)}deg, #7a5a3c, #a98058);
      perspective: 2200px }
    .page { position: absolute; left: 83px; top: 78px; transform: ${turn}; box-shadow: 0 12px 40px #0009;
      filter: blur(${some(0.3, 0.8)}px) contrast(${some(0.75, 0.95)}) }
    .light { position: absolute; inset: 0; background:
      linear-gradient(${some(60, 200)}deg, #0000 35%, #0006 80%), radial-gradient(circle at ${some(20, 80)}% 20%, #fff3, #0000 50%) }
    </style><div class=page>${html}</div><div class=light></div>`);
  await page.evaluate(() => document.fonts.ready);
  return page.screenshot({ type: "jpeg", quality: 60 });
}

async function pdf(page, html) {
  await page.setContent(`<style>${STYLE}</style><div class=page>${html}</div>`);
  return page.pdf({ format: "A4", printBackground: true });
}

async function text(page, html) {
  await page.setContent(html);
  return (await page.evaluate(() => document.body.innerText)).trim() + "\n";
}

function mail(about, html) {
  const coded = (text) => `=?utf-8?B?${Buffer.from(text).toString("base64")}?=`;
  const [, name, address] = about.sender.match(/(.*) (<.*>)/);
  const date = new Date(about.sent).toUTCString().replace("GMT", "+0000");
  const body = Buffer.from(html).toString("base64").replace(/.{76}/g, "$&\r\n");
  return [
    `From: ${coded(name)} ${address}`, "To: kari@example.org", `Subject: ${coded(about.subject)}`, `Date: ${date}`,
    "MIME-Version: 1.0", "Content-Type: text/html; charset=utf-8", "Content-Transfer-Encoding: base64", "", body, "",
  ].join("\r\n");
}

function word(plain) {
  const folder = mkdtempSync(join(tmpdir(), "letter-"));
  const escaped = (line) => line.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
  const lines = plain.split("\n").map((line) => `<w:p><w:r><w:t xml:space="preserve">${escaped(line)}</w:t></w:r></w:p>`);
  mkdirSync(join(folder, "word"));
  mkdirSync(join(folder, "_rels"));
  const start = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>';
  const office = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
  writeFileSync(join(folder, "[Content_Types].xml"), `${start}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="${office}"/></Types>`);
  writeFileSync(join(folder, "_rels/.rels"), `${start}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`);
  writeFileSync(join(folder, "word/document.xml"), `${start}<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${lines.join("")}</w:body></w:document>`);
  execFileSync("zip", ["-qrX", "letter.docx", "[Content_Types].xml", "_rels", "word"], { cwd: folder });
  return readFileSync(join(folder, "letter.docx"));
}

mkdirSync("made", { recursive: true });
const browser = await chromium.launch();
// About as sharp as the hub shows a photo to the model.
const page = await browser.newPage({ deviceScaleFactor: 1.4 });
const makers = {
  photo: async (html, name) => ["jpg", await photo(page, html, name)],
  pdf: async (html) => ["pdf", await pdf(page, html)],
  text: async (html) => ["txt", await text(page, html)],
  mail: async (html, _, about) => ["eml", mail(about, html)],
  docx: async (html) => ["docx", word(await text(page, html))],
};
for (const file of readdirSync(".").filter((file) => file.endsWith(".html"))) {
  const name = file.replace(".html", "");
  const [head, html] = readFileSync(file, "utf8").split("</script>");
  const about = JSON.parse(head.replace(/<script.*>/, ""));
  const [ending, made] = await makers[about.shown_as](html, name, about);
  writeFileSync(join("made", `${name}.${ending}`), made);
}
await browser.close();
