on_device(hub => {
  const canvas = hub.box.appendChild(document.createElement('canvas'));
  const pen = canvas.getContext('2d');
  const color = name => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
  const WIDE = 24, HIGH = 15;
  let best = hub.kept?.best ?? 0;
  let snake, ways, way, berry, score, over, begun, since, sparks = [];

  const free = () => {
    let place;
    do place = { x: Math.floor(Math.random() * WIDE), y: Math.floor(Math.random() * HIGH) };
    while (snake.some(part => part.x === place.x && part.y === place.y));
    return place;
  };
  const restart = () => {
    snake = [6, 5, 4, 3].map(x => ({ x, y: 7 }));
    [ways, way, score, over, begun, since] = [[], { x: 1, y: 0 }, 0, 0, false, 0];
    berry = free();
  };
  const KEYS = {
    ArrowUp: [0, -1], KeyW: [0, -1], ArrowDown: [0, 1], KeyS: [0, 1],
    ArrowLeft: [-1, 0], KeyA: [-1, 0], ArrowRight: [1, 0], KeyD: [1, 0],
  };
  const turn = (x, y) => {
    const last = ways.at(-1) ?? way;
    if (over) return;
    begun = true;
    if (x !== -last.x || y !== -last.y) ways.push({ x, y });
  };
  addEventListener('keydown', event => {
    if (KEYS[event.code]) turn(...KEYS[event.code]);
    else if (event.code === 'Space' && over) restart();
  });
  let from;
  addEventListener('pointerdown', event => {
    if (over && performance.now() - over > 500) return restart();
    from = event;
    begun = true;
  });
  addEventListener('pointermove', event => {
    if (!from) return;
    const [x, y] = [event.clientX - from.clientX, event.clientY - from.clientY];
    if (Math.hypot(x, y) < 24) return;
    turn(...(Math.abs(x) > Math.abs(y) ? [Math.sign(x), 0] : [0, Math.sign(y)]));
    from = event;
  });
  addEventListener('pointerup', () => (from = null));

  const step = () => {
    way = ways.shift() ?? way;
    const head = { x: snake[0].x + way.x, y: snake[0].y + way.y };
    const hits = head.x < 0 || head.y < 0 || head.x >= WIDE || head.y >= HIGH
      || snake.slice(0, -1).some(part => part.x === head.x && part.y === head.y);
    if (hits) {
      over = performance.now();
      if (score > best) hub.keep({ best: (best = score) });
      return;
    }
    snake.unshift(head);
    if (head.x === berry.x && head.y === berry.y) {
      score += 1;
      for (let i = 0; i < 14; i++) {
        const [angle, speed] = [Math.random() * 7, 1 + Math.random() * 4];
        sparks.push({ x: berry.x + 0.5, y: berry.y + 0.5, dx: Math.cos(angle) * speed, dy: Math.sin(angle) * speed, left: 1 });
      }
      berry = free();
    } else {
      snake.pop();
    }
  };

  let before = performance.now();
  const draw = now => {
    const past = Math.min(now - before, 100) / 1000;
    before = now;
    const [width, height, sharp] = [innerWidth, innerHeight, devicePixelRatio];
    if (canvas.width !== width * sharp || canvas.height !== height * sharp) {
      [canvas.width, canvas.height] = [width * sharp, height * sharp];
      [canvas.style.width, canvas.style.height] = [`${width}px`, `${height}px`];
    }
    const pace = Math.max(0.07, 0.14 - score * 0.002);
    if (begun && !over) since += past;
    while (since >= pace && !over) {
      since -= pace;
      step();
    }
    const cell = Math.min((width - 32) / WIDE, (height - 72) / HIGH);
    const [left, top] = [(width - cell * WIDE) / 2, 56 + (height - 72 - cell * HIGH) / 2];
    pen.setTransform(sharp, 0, 0, sharp, 0, 0);
    pen.clearRect(0, 0, width, height);

    pen.fillStyle = color('text');
    pen.font = '600 20px Inter';
    pen.textAlign = 'left';
    pen.fillText(score, left, 36);
    pen.fillStyle = color('quiet');
    pen.font = '400 13px Inter';
    pen.textAlign = 'right';
    pen.fillText(`Best ${Math.max(best, score)}`, left + cell * WIDE, 35);

    pen.translate(left, top);
    pen.scale(cell, cell);
    pen.fillStyle = color('subtle');
    pen.beginPath();
    pen.roundRect(-0.2, -0.2, WIDE + 0.4, HIGH + 0.4, 0.6);
    pen.fill();
    pen.fillStyle = color('track');
    for (let y = 0; y < HIGH; y++) for (let x = 0; x < WIDE; x++) pen.fillRect(x + 0.47, y + 0.47, 0.06, 0.06);

    const beat = 1 + Math.sin(now / 260) * 0.06;
    pen.fillStyle = '#ec4647';
    pen.shadowColor = '#ec464788';
    pen.shadowBlur = 14;
    pen.beginPath();
    pen.arc(berry.x + 0.5, berry.y + 0.5, 0.34 * beat, 0, 7);
    pen.fill();
    pen.shadowBlur = 0;

    const share = begun && !over ? since / pace : 0;
    const body = snake.map(part => ({ x: part.x + 0.5, y: part.y + 0.5 }));
    const next = ways[0] ?? way;
    const path = [{ x: body[0].x + next.x * share, y: body[0].y + next.y * share }, ...body];
    const end = path.length - 1;
    path[end] = { x: path[end].x + (path[end - 1].x - path[end].x) * share, y: path[end].y + (path[end - 1].y - path[end].y) * share };
    const skin = pen.createLinearGradient(path[0].x, path[0].y, path[end].x, path[end].y || 0.01);
    skin.addColorStop(0, over ? '#7b8195' : '#00b894');
    skin.addColorStop(1, over ? '#9198b0' : '#257de0');
    [pen.strokeStyle, pen.lineWidth, pen.lineCap, pen.lineJoin] = [skin, 0.72, 'round', 'round'];
    pen.beginPath();
    path.forEach((part, at) => (at ? pen.lineTo(part.x, part.y) : pen.moveTo(part.x, part.y)));
    pen.stroke();
    pen.fillStyle = '#fff';
    for (const side of [-1, 1]) {
      pen.beginPath();
      pen.arc(path[0].x + next.x * 0.1 - next.y * side * 0.17, path[0].y + next.y * 0.1 + next.x * side * 0.17, 0.09, 0, 7);
      pen.fill();
    }

    sparks = sparks.filter(spark => (spark.left -= past * 2) > 0);
    for (const spark of sparks) {
      spark.x += spark.dx * past;
      spark.y += spark.dy * past;
      pen.fillStyle = `rgb(236 70 71 / ${spark.left})`;
      pen.fillRect(spark.x - 0.08, spark.y - 0.08, 0.16, 0.16);
    }

    if (!begun || over) {
      pen.setTransform(sharp, 0, 0, sharp, 0, 0);
      const [x, y] = [width / 2, top + (cell * HIGH) / 2];
      const words = over ? `Game over: ${score}` : 'Snake';
      const more = over ? 'Press space or click to play again' : 'Click, then use the arrow keys';
      pen.textAlign = 'center';
      pen.fillStyle = color('text');
      pen.font = '600 28px Inter';
      pen.fillText(words, x, y - 28);
      pen.fillStyle = color('quiet');
      pen.font = '400 14px Inter';
      pen.fillText(more, x, y + 50);
    }
    requestAnimationFrame(draw);
  };
  restart();
  requestAnimationFrame(draw);
}, { about: 'Snake: a game to play with the arrow keys', ratio: 16 / 10, key: 'snake' })
