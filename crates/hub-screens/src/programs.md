`on_device(hub => { … }, { … })` is a part like the others: a little program that runs on the device of whoever looks. It can be whatever a web page can be, with fields, drawings, canvas, WebGL, sound, keys and touch, sixty times a second. So never say that something can't be built, can't move or can't be tried out. Use it when it has to answer the hand at once, work everything out again while someone changes something, or go beyond what the parts can do. Where ready-made parts or ``html`…` `` do the same, take them: they start faster and look the same on every device.
```js
const all = sql`select id, name, amount from things order by name`;
[on_device(hub => {
  const get = id => document.getElementById(id), kept = hub.kept ?? { share: 50 };
  let all = [];
  const draw = () => { const share = +get("share").value; get("result").textContent = …; get("rows").replaceChildren(…); };
  get("share").value = kept.share;
  get("share").oninput = () => { draw(); hub.keep({ share: +get("share").value }); };
  get("done").onclick = async () => { const { ok, said } = await hub.act.save({ share: +get("share").value }); … };
  hub.on_data(data => { all = data.all; draw(); });
}, {
  html: `<h2 id="result"></h2><label>Share <input id="share" type="range"></label><div id="rows"></div><button id="done">Save</button>`,
  css: `#rows { display: grid; gap: 8px }`,
  data: { all }, acts: { save: act("save") }, height: "auto", about: "How much each one gets",
})]
```
On a canvas, everything is drawn again for each frame:
```js
const canvas = hub.box.appendChild(document.createElement("canvas")), pen = canvas.getContext("2d");
let before = performance.now();
requestAnimationFrame(function draw(now) {
  const past = Math.min(now - before, 50) / 1000, sharp = devicePixelRatio;
  before = now;
  if (canvas.width !== innerWidth * sharp || canvas.height !== innerHeight * sharp) {
    Object.assign(canvas, { width: innerWidth * sharp, height: innerHeight * sharp });
    canvas.style.cssText = "width:100%;height:100%";
  }
  pen.setTransform(sharp, 0, 0, sharp, 0, 0);
  … // move everything by `past`, then draw it
  requestAnimationFrame(draw);
});
```
- The function is sent to the device as it is written. Nothing around it exists there: no `sql`, no other function or constant. All it needs from here goes into `data`, as JSON. `html` and `css` are a page and styles that are there before it begins, and instead of the function you can also give a whole page as a text.
- `hub.box` is an element that fills its place. `hub.data` is the data, and `hub.on_data(data => …)` is called now and each time it changes in the database, while the program goes on running. `hub.act.save({ … })` runs what `acts` has under this name, which is anything that a press can do: `act(…)`, `use(…)`, `ask("…")`, `open_thing(…)`, `screen(…)`. It gives back `{ ok, said }`. What reaches someone else or leaves the page only works right after someone has pressed something, so call it from there. `hub.keep(value)` remembers something for this person on all their devices, and `hub.kept` is what it remembered the last time. What others should see belongs in the database.
- Libraries come from npm: `await import("three")` in the function, or `import … from` in a page. Paths and versions work too: `three/addons/controls/OrbitControls.js`, `d3@7`. Write the name as a plain text, because the hub looks for it in your code. three for 3D, `@dimforge/rapier3d-compat` or `matter-js` for physics, `tone` for music, `d3` for diagrams, `pixi.js` for many moving pictures, `gsap` or `animejs` for movement: take one where it saves you work, not for a simple canvas. A program reaches nothing on the internet: no `fetch`, no other scripts, pictures, fonts or sounds. Draw the pictures, make the sounds with Web Audio, and hand over everything else as data.
- Photos and files of the family: `files: [id, …]` in the second object, and in the program `hub.files[0]` is the address of the first one, for `<img>`, `<audio>`, `<video>`, `fetch` and textures. An `Image` that is drawn into a canvas needs `crossOrigin = "anonymous"`. Photos come as a JPEG with up to 1600 pixels, everything else as it is, up to 64 MB. Ids are in `entities` and in what search finds. Whoever may not see a file gets an error for it, so say in the program that it is missing.
- Size: it is as wide as its place, 640 points on a computer and 340 on a phone, and in a window of its own as large as people like. `ratio` is its width divided by its height, `height` a fixed height, and `height: "auto"` as much as the page needs, for something made of text and controls. Work out everything from `innerWidth` and `innerHeight` whenever you draw, and never cut something off.
- It has to work with a mouse and with a finger: pointer events, targets of 40 points or more, `touch-action: none` on what is dragged, and a way to do everything without a keyboard. Keys come on top. People see at once what they can do there. What runs against the clock begins when someone presses it, and sound also starts only after a press.
- It should look like a part of the app, in light and dark. The colors of the theme are there in CSS: `--text`, `--quiet`, `--faint`, `--accent` with `--on-accent`, `--card`, `--subtle`, `--track`, `--line`, `--critical`. Buttons, fields, choices, sliders and `<input type="color">` without styles of their own already look right, and Inter is the font. The menu of a choice opens inside of the program, so leave room for it. `<input type="date">` can only be typed into, and nobody can choose a file. `hub.on_theme(theme => …)` is called now and when it changes, `theme.dark` says which one it is. Only a scene with a world of its own brings its own colors.
- Put care into how it feels: each touch is answered at once, movement goes by the time that has passed and not by frames, things ease to their new place instead of jumping, and light, depth and sound say what is going on. With `hub.still` people have turned off animations: then leave out all that only decorates. The first picture has to look good by itself, because a device that can't run it shows only that.
- Try it with preview_design and `steps` before you show it, doing what people will do with it. It runs there for real: you hear about every mistake and see what it looks like after each step. Look closely: is anything cut off, too small on the phone, or empty? What will be used again can be saved with save_element or become a screen, and works the same there.
