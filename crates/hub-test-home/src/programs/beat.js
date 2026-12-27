on_device(hub => {
  const ROWS = [
    ['Hi-hat', '#f2a600', out => noise(out, 0.05, 8000, 0.25)],
    ['Clap', '#ee7fac', out => noise(out, 0.16, 1600, 0.5)],
    ['Snare', '#6a4ce2', out => (noise(out, 0.18, 2400, 0.4), tone(out, 190, 120, 0.12, 0.3))],
    ['Kick', '#257de0', out => tone(out, 150, 42, 0.34, 0.95)],
    ['Bass', '#00b894', (out, step) => tone(out, [55, 55, 65.4, 49][step >> 2], null, 0.22, 0.35, 'sawtooth')],
  ];
  const STEPS = 16;
  const usual = ['x.x.x.x.x.x.x.xx', '....x.......x...', '............x..x', 'x...x...x...x...', 'x..x..x.x..x..x.'];
  const beat = hub.kept?.beat ?? usual.map(row => [...row].map(mark => mark === 'x'));
  let tempo = hub.kept?.tempo ?? 112;
  let sound, plays = false, step = 0, due = 0, marks = [];

  const env = (out, length, loud, at) => {
    const gain = new GainNode(sound, { gain: loud });
    gain.gain.setValueAtTime(loud, at);
    gain.gain.exponentialRampToValueAtTime(0.001, at + length);
    gain.connect(out);
    return gain;
  };
  let when = 0;
  function tone(out, from, to, length, loud, type = 'sine') {
    const osc = new OscillatorNode(sound, { type, frequency: from });
    if (to) osc.frequency.setValueAtTime(from, when), osc.frequency.exponentialRampToValueAtTime(to, when + length * 0.6);
    const filter = new BiquadFilterNode(sound, { type: 'lowpass', frequency: type === 'sine' ? 8000 : 620, Q: 5 });
    osc.connect(filter).connect(env(out, length, loud, when));
    osc.start(when);
    osc.stop(when + length);
  }
  let hiss;
  function noise(out, length, above, loud) {
    hiss ??= (() => {
      const buffer = sound.createBuffer(1, sound.sampleRate, sound.sampleRate);
      buffer.getChannelData(0).forEach((_, at, all) => (all[at] = Math.random() * 2 - 1));
      return buffer;
    })();
    const source = new AudioBufferSourceNode(sound, { buffer: hiss });
    source.connect(new BiquadFilterNode(sound, { type: 'highpass', frequency: above })).connect(env(out, length, loud, when));
    source.start(when, Math.random() * 0.5, length);
  }

  hub.box.innerHTML = `
    <header><button id="play" aria-label="Play"><svg viewBox="0 0 24 24" width="20" height="20"><path fill="currentColor"/></svg></button>
      <label><span id="tempo"></span><input type="range" min="70" max="160" id="speed"></label>
      <button id="clear">Clear</button></header>
    <main>${ROWS.map(([name, color], row) => `<b>${name}</b><div style="--c:${color}">${Array.from({ length: STEPS }, (_, at) =>
      `<i data-row="${row}" data-at="${at}"></i>`).join('')}</div>`).join('')}</main>`;
  const $ = id => document.getElementById(id);
  const cells = [...document.querySelectorAll('i')];
  const show = () => {
    cells.forEach(cell => cell.classList.toggle('on', beat[cell.dataset.row][cell.dataset.at]));
    $('tempo').textContent = `${tempo} bpm`;
    $('play').querySelector('path').setAttribute('d', plays ? 'M6 5h4v14H6zM14 5h4v14h-4z' : 'M7 4.5v15l12.5-7.5z');
  };
  const keep = () => hub.keep({ beat, tempo });
  let paints;
  addEventListener('pointerdown', event => {
    const cell = event.target.closest('i');
    if (!cell) return;
    paints = !beat[cell.dataset.row][cell.dataset.at];
    set(cell);
  });
  const set = cell => ((beat[cell.dataset.row][cell.dataset.at] = paints), show(), keep());
  addEventListener('pointermove', event => {
    const cell = paints !== undefined && document.elementFromPoint(event.clientX, event.clientY)?.closest('i');
    if (cell) set(cell);
  });
  addEventListener('pointerup', () => (paints = undefined));
  $('speed').value = tempo;
  $('speed').oninput = event => ((tempo = +event.target.value), show(), keep());
  $('clear').onclick = () => (beat.forEach(row => row.fill(false)), show(), keep());
  $('play').onclick = async () => {
    sound ??= new AudioContext();
    await sound.resume();
    plays = !plays;
    [step, due] = [0, sound.currentTime + 0.06];
    marks = [];
    show();
  };
  setInterval(() => {
    while (plays && due < sound.currentTime + 0.12) {
      when = due;
      ROWS.forEach(([, , play], row) => beat[row][step] && play(sound.destination, step));
      marks.push([due, step]);
      due += 60 / tempo / 4;
      step = (step + 1) % STEPS;
    }
  }, 25);
  let lit = -1;
  const frame = () => {
    requestAnimationFrame(frame);
    while (marks.length && sound.currentTime >= marks[0][0]) lit = marks.shift()[1];
    if (!plays) lit = -1;
    cells.forEach(cell => cell.classList.toggle('now', +cell.dataset.at === lit));
  };
  show();
  frame();
}, {
  about: 'Beat maker: tap the squares to make a drum beat',
  height: 'auto',
  key: 'beat',
  css: `
    #box { padding: 18px 20px 20px }
    header { display: flex; align-items: center; gap: 14px; margin-bottom: 16px }
    header label { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; font-size: 13px; color: var(--quiet); font-variant-numeric: tabular-nums }
    header span { width: 62px; flex: none }
    #speed { width: 160px; min-width: 40px }
    button { border: 0; cursor: pointer; font-weight: 500 }
    #play { flex: none; width: 42px; height: 42px; border-radius: 50%; display: grid; place-items: center; background: var(--accent); color: var(--on-accent); transition: transform .12s }
    #play:active { transform: scale(.92) }
    #clear { background: var(--subtle); color: var(--text); padding: 7px 14px; border-radius: 9px; font-size: 13px }
    main { display: grid; grid-template-columns: auto 1fr; gap: 8px 14px; align-items: center }
    b { font-weight: 500; font-size: 13px; color: var(--quiet) }
    main div { display: grid; grid-template-columns: repeat(16, 1fr); gap: 5px }
    i { height: 34px; border-radius: 8px; background: var(--track); cursor: pointer; transition: background .12s, transform .12s, box-shadow .12s }
    i:nth-child(8n+1), i:nth-child(8n+2), i:nth-child(8n+3), i:nth-child(8n+4) { background: color-mix(in srgb, var(--track), var(--text) 7%) }
    i:hover { filter: brightness(1.08) }
    i.on { background: var(--c) }
    i.now { box-shadow: 0 0 0 1.5px color-mix(in srgb, var(--text), transparent 70%) }
    @media (max-width: 480px) { main div { grid-template-columns: repeat(8, 1fr) } i { height: 28px } }
    i.on.now { transform: scale(1.1, 1.14); box-shadow: 0 0 16px var(--c) }`,
})
