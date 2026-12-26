const [photo] = sql`select id, name from entities where kind = 'photo' and name in ('IMG_4250.jpg', 'IMG_4249.jpg', 'IMG_4252.jpg') order by name = 'IMG_4250.jpg' desc, name`;
photo ? on_device(async hub => {
  const { default: confetti } = await import('canvas-confetti');
  const COLUMNS = 6;
  hub.box.innerHTML = `<style>
    canvas { position: absolute; inset: 0; touch-action: none }
    #bar { position: absolute; inset: auto 14px 12px 14px; display: flex; gap: 8px; align-items: center }
    #said { margin-right: auto; color: var(--quiet) }
  </style><canvas></canvas><div id="bar"><span id="said"></span>
    <button id="hint">Show photo</button><button id="again">Shuffle</button></div>`;
  const $ = words => hub.box.querySelector(words);
  const canvas = $('canvas'), pen = canvas.getContext('2d'), said = $('#said');
  const color = name => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`);
  const photo = await new Promise((done, failed) => {
    const image = new Image();
    Object.assign(image, { crossOrigin: 'anonymous', onload: () => done(image), onerror: failed, src: hub.files[0] });
  });
  const shape = photo.width / photo.height, ROWS = Math.max(2, Math.round(COLUMNS / shape));

  // Whether the edge to the right of a piece, and the one below it, goes in or out. Always the same ones for this photo.
  const side = (column, row, way) => ((column * 7 + row * 13 + way * 5) * 31 >> 2) % 2 ? 1 : -1;
  const edge = (path, [ax, ay], [bx, by], way) => {
    const [dx, dy] = [bx - ax, by - ay];
    const at = (along, out) => [ax + dx * along + dy * out * way, ay + dy * along - dx * out * way];
    if (!way) return path.lineTo(bx, by);
    const curve = (...points) => path.bezierCurveTo(...points.flatMap(point => at(...point)));
    curve([0.25, 0.02], [0.45, 0.05], [0.41, 0.06]);
    curve([0.34, 0.16], [0.38, 0.25], [0.5, 0.25]);
    curve([0.62, 0.25], [0.66, 0.16], [0.59, 0.06]);
    curve([0.55, 0.05], [0.75, 0.02], [1, 0]);
  };
  const outline = ({ column, row }, wide, high) => {
    const path = new Path2D(), last = [COLUMNS - 1, ROWS - 1];
    path.moveTo(0, 0);
    edge(path, [0, 0], [wide, 0], row ? -side(column, row - 1, 1) : 0);
    edge(path, [wide, 0], [wide, high], column < last[0] ? side(column, row, 0) : 0);
    edge(path, [wide, high], [0, high], row < last[1] ? side(column, row, 1) : 0);
    edge(path, [0, high], [0, 0], column ? -side(column - 1, row, 0) : 0);
    path.closePath();
    return path;
  };

  // Places count from the top left of the board, in widths and heights of it.
  let pieces = [], board, dirty = true, held, shows = 0, sound;
  const place = piece => [piece.column / COLUMNS, piece.row / ROWS];
  const shuffle = () => {
    const order = Array.from({ length: COLUMNS * ROWS }, (_, at) => at).sort(() => Math.random() - 0.5);
    const per_side = Math.ceil(order.length / 2), lines = Math.ceil(per_side / 2);
    pieces = order.map((number, at) => {
      const [on_right, line, second] = [at >= per_side, Math.floor((at % per_side) / 2), at % 2];
      const jitter = () => (Math.random() - 0.5) * 0.04;
      const [column, row] = [number % COLUMNS, Math.floor(number / COLUMNS)];
      const x = (on_right ? 1.055 : -0.41) + second * 0.19 + jitter() / 2;
      return { column, row, x, y: -0.16 + line / lines * 1.24 + jitter(), done: false, from: null };
    });
    dirty = true;
  };
  const cut = piece => {
    const { wide, high, sharp } = board, room = Math.max(wide, high) * 0.3;
    const it = new OffscreenCanvas(Math.ceil((wide + room * 2) * sharp), Math.ceil((high + room * 2) * sharp));
    const pen = it.getContext('2d'), path = outline(piece, wide, high);
    pen.setTransform(sharp, 0, 0, sharp, room * sharp, room * sharp);
    pen.save();
    pen.clip(path);
    pen.drawImage(photo, -piece.column * wide, -piece.row * high, wide * COLUMNS, high * ROWS);
    for (const [by, light] of [[1, '#ffffff8c'], [-1, '#00000073']]) {
      pen.save();
      pen.translate(by * 0.8, by * 0.8);
      pen.lineWidth = 1.6;
      pen.strokeStyle = light;
      pen.stroke(path);
      pen.restore();
    }
    pen.restore();
    Object.assign(piece, { picture: it, room, path });
  };
  const layout = () => {
    const [width, height, sharp] = [innerWidth, innerHeight, devicePixelRatio], free = height - 46;
    Object.assign(canvas, { width: width * sharp, height: height * sharp });
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    const high = Math.min(free * 0.8, width * 0.52 / shape), wide = high * shape;
    board = { x: (width - wide) / 2, y: (free - high) / 2 + 4, width: wide, height: high, wide: wide / COLUMNS, high: high / ROWS, sharp };
    pieces.forEach(cut);
    dirty = true;
  };
  const count = () => {
    const done = pieces.filter(piece => piece.done).length;
    said.textContent = done === pieces.length ? 'Done!' : done ? `${done} of ${pieces.length}` : 'Drag the pieces onto the board';
  };
  const keep = () => hub.keep(pieces.map(({ column, row, x, y, done }) => [column, row, +x.toFixed(3), +y.toFixed(3), +done]));

  const click = tone => {
    sound ??= new AudioContext();
    const at = sound.currentTime, gain = new GainNode(sound, { gain: 0.18 });
    const osc = new OscillatorNode(sound, { type: 'triangle', frequency: tone });
    gain.gain.exponentialRampToValueAtTime(0.001, at + 0.09);
    osc.connect(gain).connect(sound.destination);
    osc.start(at);
    osc.stop(at + 0.1);
  };
  const under = ({ clientX, clientY }) => pieces.findLast(piece => !piece.done && pen.isPointInPath(piece.path,
    (clientX - board.x - piece.x * board.width) , (clientY - board.y - piece.y * board.height)));
  const at = event => [(event.clientX - board.x) / board.width, (event.clientY - board.y) / board.height];
  canvas.onpointerdown = event => {
    pen.resetTransform();
    const piece = under(event);
    if (!piece) return;
    canvas.setPointerCapture(event.pointerId);
    const [x, y] = at(event);
    held = { piece, by: [piece.x - x, piece.y - y] };
    pieces.splice(pieces.indexOf(piece), 1);
    pieces.push(piece);
    dirty = true;
  };
  canvas.onpointermove = event => {
    if (!held) {
      pen.resetTransform();
      return void (canvas.style.cursor = under(event) ? 'grab' : 'default');
    }
    canvas.style.cursor = 'grabbing';
    const [x, y] = at(event), { piece, by } = held;
    [piece.x, piece.y] = [x + by[0], y + by[1]];
    dirty = true;
  };
  canvas.onpointerup = canvas.onpointercancel = () => {
    if (!held) return;
    const { piece } = held, [x, y] = place(piece);
    held = null;
    if (Math.hypot((piece.x - x) * board.width, (piece.y - y) * board.height) < Math.min(board.wide, board.high) * 0.32) {
      Object.assign(piece, { from: [piece.x, piece.y, performance.now()], done: true, x, y });
      // What lies on the board is below everything else.
      pieces.splice(pieces.indexOf(piece), 1);
      pieces.unshift(piece);
      const done = pieces.filter(piece => piece.done).length;
      click(420 + done * 18);
      if (done === pieces.length && !hub.still) {
        for (const x of [0.2, 0.5, 0.8]) confetti({ particleCount: 70, spread: 80, origin: { x, y: 0.75 }, disableForReducedMotion: true });
      }
    }
    count();
    keep();
    dirty = true;
  };
  $('#again').onclick = () => (shuffle(), pieces.forEach(cut), count(), keep());
  const hint = $('#hint');
  hint.onpointerdown = () => (shows = 1, dirty = true);
  hint.onpointerup = hint.onpointerleave = () => (shows = 0, dirty = true);

  const draw = now => {
    requestAnimationFrame(draw);
    if (!dirty) return;
    dirty = false;
    const { x, y, width, height, sharp } = board;
    pen.setTransform(sharp, 0, 0, sharp, 0, 0);
    pen.clearRect(0, 0, innerWidth, innerHeight);
    pen.fillStyle = color('subtle');
    pen.beginPath();
    pen.roundRect(x - 8, y - 8, width + 16, height + 16, 12);
    pen.fill();
    pen.globalAlpha = shows ? 1 : 0.16;
    pen.drawImage(photo, x, y, width, height);
    pen.globalAlpha = 1;
    if (shows) return;
    for (const piece of pieces) {
      let [left, top] = [piece.x, piece.y];
      if (piece.from) {
        const part = Math.min(1, (now - piece.from[2]) / 140), rest = (1 - part) ** 3;
        [left, top] = [left + (piece.from[0] - left) * rest, top + (piece.from[1] - top) * rest];
        if (part === 1) piece.from = null;
        dirty = true;
      }
      const is_held = held?.piece === piece, lift = is_held ? 1.05 : 1;
      pen.save();
      pen.translate(x + (left + 0.5 / COLUMNS) * width, y + (top + 0.5 / ROWS) * height);
      pen.scale(lift, lift);
      if (!piece.done) {
        pen.shadowColor = is_held ? '#0006' : '#0004';
        pen.shadowBlur = (is_held ? 16 : 5) * sharp;
        pen.shadowOffsetY = (is_held ? 9 : 2) * sharp;
      }
      const { width: w, height: h } = piece.picture;
      pen.drawImage(piece.picture, -w / sharp / 2, -h / sharp / 2, w / sharp, h / sharp);
      pen.restore();
    }
  };

  shuffle();
  if (Array.isArray(hub.kept) && hub.kept.length === pieces.length) {
    pieces = hub.kept.map(([column, row, x, y, done]) => ({ column, row, x, y, done: !!done, from: null }));
  }
  new ResizeObserver(layout).observe(hub.box);
  layout();
  hub.on_theme(() => (dirty = true));
  count();
  requestAnimationFrame(draw);
}, { files: [photo.id], ratio: 1.55, about: 'A puzzle of a photo from the Alps, with 24 pieces' }) : empty('No photos yet', { icon: 'photos' })
