`on_device(hub => { … }, { … })` is a part like the others: a little program that runs on the device of whoever looks. It can be whatever a web page can be, with canvas, WebGL, sound, keys and touch, sixty times a second. So never say that something can't move, make a sound or be played. Use it for what moves, sounds or answers the hand at once: a game, an animation, a simulation, something in 3D to turn around, an instrument, a drawing board, a diagram to explore, a tool with sliders. A list, a form or a table is better with the ready-made parts, and a drawing that stands still or only counts time is better as ``html`…` ``: these start faster and look the same on every device.
```js
const all = sql`select name, born, color from planets order by born`;
[on_device(async hub => {
  const { default: confetti } = await import("canvas-confetti");
  const canvas = hub.box.appendChild(document.createElement("canvas")), pen = canvas.getContext("2d");
  const color = name => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`);
  let planets = [], best = hub.kept?.best ?? 0, before = performance.now();
  hub.on_data(data => { planets = data.all; });
  addEventListener("pointerdown", async event => { … if (won) { confetti(); hub.keep({ best }); await hub.act.save({ score }); } });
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
}, { data: { all }, acts: { save: act("save") }, ratio: 16 / 10, about: "The planets around the sun, to turn and to visit" })]
```
- The function is sent to the device as it is written. Nothing around it exists there: no `sql`, no other function or constant. All it needs from here goes into `data`, as JSON. `html` and `css` are a page and styles that are there before it begins, and instead of the function you can also give a whole page as a text.
- `hub.box` is an element that fills its place. `hub.data` is the data, and `hub.on_data(data => …)` is called now and each time it changes in the database, while the program goes on running. `hub.act.save({ … })` runs what `acts` has under this name, which is anything that a press can do, such as `act(…)`, `ask("…")`, `open_thing(…)` or `screen(…)`. It gives back `{ ok, said }`. What reaches someone else or leaves the page only works right after someone has pressed something, so call it from there. `hub.keep(value)` remembers a high score, a drawing or a setting for this person on all their devices, and `hub.kept` is what it remembered the last time. What others should see belongs in the database.
- Libraries come from npm: `await import("three")` in the function, or `import … from` in a page. Paths and versions work too: `three/addons/controls/OrbitControls.js`, `d3@7`. Write the name as a plain text, because the hub looks for it in your code. three for 3D, `@dimforge/rapier3d-compat` or `matter-js` for physics, `tone` for music, `d3` for diagrams, `pixi.js` for many moving pictures, `gsap` or `animejs` for movement: take one where it saves you work, not for a simple canvas. A program reaches nothing on the internet: no `fetch`, no other scripts, pictures, fonts or sounds. Draw the pictures, make the sounds with Web Audio, and hand over everything else as data.
- Photos and files of the family: `files: [photo.id, song.id]` in the second object, and in the program `hub.files[0]` is the address of the first one, for `<img>`, `<audio>`, `<video>`, `fetch` and textures. An `Image` that is drawn into a canvas needs `crossOrigin = "anonymous"`. Photos come as a JPEG with up to 1600 pixels, everything else as it is, up to 64 MB. Ids are in `entities` and in what search finds. Whoever may not see a file gets an error for it, so say in the program that it is missing.
- Size: it is as wide as its place, 640 points on a computer and 340 on a phone, and in a window of its own as large as people like. `ratio` is its width divided by its height, `height` a fixed height, and `height: "auto"` as much as the page needs, for something made of text and controls. Work out everything from `innerWidth` and `innerHeight` whenever you draw, and never cut something off.
- It has to work with a mouse and with a finger: pointer events, targets of 40 points or more, `touch-action: none` on what is dragged, and a way to play without a keyboard. Keys come on top. Show in the program itself what to do, in a few words, and begin when someone presses it, so that nobody loses a game that they have not seen yet. Sound also starts only after a press.
- It should look like a part of the app, in light and dark. The colors of the theme are there in CSS: `--text`, `--quiet`, `--faint`, `--accent` with `--on-accent`, `--card`, `--subtle`, `--track`, `--line`, `--critical`. Buttons, fields and sliders without styles of their own already look right, and Inter is the font. `hub.on_theme(theme => …)` is called now and when it changes, `theme.dark` says which one it is. A scene with a world of its own, such as space or a green table, brings its own colors.
- Put the care into it that a good game has: movement by the time that has passed and not by frames, easing instead of jumps, light and shadow, particles, a little shake or a sound when something happens. With `hub.still` people have turned off animations: then leave out all that only decorates. The first picture has to look good by itself, because a device that can't run it shows only that.
- Try it with preview_design and `steps` before you show it, such as clicking Start and holding ArrowRight for 2 seconds. It runs there for real: you hear about every mistake and see what it looks like after each step. Look closely: is anything cut off, too small on the phone, or empty? What will be used again can be saved with save_element or become a screen, and works the same there.
