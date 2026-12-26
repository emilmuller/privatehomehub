on_device(hub => {
  const canvas = hub.box.appendChild(document.createElement('canvas'));
  const pen = canvas.getContext('2d');
  const stars = Array.from({ length: 260 }, () => [Math.random(), Math.random(), Math.random()]);
  let bodies, trail = [], drags = null, sharp;
  const restart = () => {
    bodies = [{ x: 0, y: 0, dx: 0, dy: 0, mass: 9000, size: 22, color: '#ffc94d' }];
    for (const [far, size, color] of [[90, 4, '#c9b8a8'], [140, 7, '#e8a35c'], [200, 8, '#5aa9ff'], [275, 6, '#e2603f']]) {
      const angle = Math.random() * 7, speed = Math.sqrt(9000 / far);
      bodies.push({ x: Math.cos(angle) * far, y: Math.sin(angle) * far, dx: -Math.sin(angle) * speed, dy: Math.cos(angle) * speed, mass: size, size, color });
    }
    trail = [];
  };
  const place = event => ({ x: event.clientX - innerWidth / 2, y: event.clientY - innerHeight / 2 });
  addEventListener('pointerdown', event => (drags = { from: place(event), to: place(event) }));
  addEventListener('pointermove', event => drags && (drags.to = place(event)));
  addEventListener('pointerup', () => {
    if (!drags) return;
    const { from, to } = drags;
    const size = 4 + Math.random() * 6;
    bodies.push({ ...from, dx: (from.x - to.x) * 0.9, dy: (from.y - to.y) * 0.9, mass: size * 3, size, color: `hsl(${Math.random() * 360} 80% 66%)` });
    drags = null;
  });
  addEventListener('dblclick', restart);
  const step = time => {
    for (const body of bodies) {
      for (const other of bodies) {
        if (other === body) continue;
        const [x, y] = [other.x - body.x, other.y - body.y];
        const far = Math.hypot(x, y) + 3;
        body.dx += (x / far ** 3) * other.mass * time;
        body.dy += (y / far ** 3) * other.mass * time;
      }
    }
    for (const body of bodies) {
      body.x += body.dx * time;
      body.y += body.dy * time;
    }
    const sun = bodies[0];
    sun.x = sun.y = 0;
    bodies = bodies.filter(body => body === sun || (Math.hypot(body.x, body.y) > sun.size && Math.hypot(body.x, body.y) < 3000));
  };
  const ball = (x, y, size, color, glow) => {
    pen.shadowColor = color;
    pen.shadowBlur = glow * sharp;
    const light = pen.createRadialGradient(x - size * 0.35, y - size * 0.35, 0, x, y, size);
    light.addColorStop(0, '#fff');
    light.addColorStop(0.35, color);
    light.addColorStop(1, color);
    pen.fillStyle = light;
    pen.beginPath();
    pen.arc(x, y, size, 0, 7);
    pen.fill();
    pen.shadowBlur = 0;
  };
  const draw = now => {
    sharp = devicePixelRatio;
    const [width, height] = [innerWidth, innerHeight];
    if (canvas.width !== width * sharp || canvas.height !== height * sharp) {
      [canvas.width, canvas.height] = [width * sharp, height * sharp];
      [canvas.style.width, canvas.style.height] = [`${width}px`, `${height}px`];
    }
    for (let i = 0; i < 8; i++) step(1 / 480);
    pen.setTransform(sharp, 0, 0, sharp, 0, 0);
    const sky = pen.createRadialGradient(width / 2, height / 2, 0, width / 2, height / 2, width * 0.7);
    sky.addColorStop(0, '#1b2140');
    sky.addColorStop(1, '#070912');
    pen.fillStyle = sky;
    pen.fillRect(0, 0, width, height);
    for (const [x, y, bright] of stars) {
      pen.fillStyle = `rgb(255 255 255 / ${0.25 + bright * 0.5 + Math.sin(now / 700 + bright * 90) * 0.15})`;
      pen.fillRect(x * width, y * height, 1 + bright, 1 + bright);
    }
    pen.translate(width / 2, height / 2);
    for (const body of bodies.slice(1)) trail.push([body.x, body.y, body.color, 1]);
    trail = trail.filter(dot => (dot[3] -= 0.006) > 0);
    for (const [x, y, color, left] of trail) {
      pen.globalAlpha = left * 0.45;
      pen.fillStyle = color;
      pen.fillRect(x - 1, y - 1, 2, 2);
    }
    pen.globalAlpha = 1;
    bodies.forEach((body, at) => ball(body.x, body.y, body.size, body.color, at ? 10 : 44));
    if (drags) {
      pen.strokeStyle = '#ffffff99';
      pen.setLineDash([4, 5]);
      pen.beginPath();
      pen.moveTo(drags.from.x, drags.from.y);
      pen.lineTo(drags.to.x, drags.to.y);
      pen.stroke();
      pen.setLineDash([]);
      ball(drags.from.x, drags.from.y, 6, '#ffffff', 10);
    }
    pen.setTransform(sharp, 0, 0, sharp, 0, 0);
    pen.fillStyle = '#ffffffa0';
    pen.font = '400 13px Inter';
    const words = ['Drag and let go to launch a planet.', 'Double-click to start over.'];
    if (width > 480) pen.fillText(words.join(' '), 18, height - 18);
    else words.forEach((line, at) => pen.fillText(line, 14, height - 32 + at * 18));
    requestAnimationFrame(draw);
  };
  restart();
  requestAnimationFrame(draw);
}, { about: 'Planets: a simulation of gravity', ratio: 16 / 10, key: 'planets' })
