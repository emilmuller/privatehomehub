const readings = sql`select day::text, bar::float8 from boiler_pressure order by day desc limit 1`;
[on_device(hub => {
  const MOST = 4, FROM = -120, TO = 120;
  const zones = [
    [1, '#3d8bea', 'Too little water', 'The display shows E04. Open the blue tap under the boiler slowly until the needle shows 1.5, then close it again.'],
    [1.2, '#25a9b8', 'A little low', 'Fill it up to 1.5 bar soon, before the boiler turns itself off.'],
    [1.8, '#2fb573', 'Just right', 'This is what it should show while the heating is cold.'],
    [2.5, '#f2a600', 'Fine while the heating is on', 'Warm water needs more room. If it shows this while the heating is cold, let a little water out at a radiator.'],
    [MOST, '#e5484d', 'Too much', 'At 3 bar the safety valve opens and lets water out. Turn the boiler off and let some out at a radiator.'],
  ];
  const [cx, cy, far] = [130, 128, 96];
  const angle = bar => FROM + (TO - FROM) * bar / MOST;
  const at = (bar, r) => {
    const turn = (angle(bar) - 90) * Math.PI / 180;
    return [cx + Math.cos(turn) * r, cy + Math.sin(turn) * r].map(number => number.toFixed(2));
  };
  const arc = (from, to, r) => `M${at(from, r)} A${r} ${r} 0 ${angle(to) - angle(from) > 180 ? 1 : 0} 1 ${at(to, r)}`;
  const marks = Array.from({ length: MOST * 10 + 1 }, (_, number) => number / 10);
  hub.box.innerHTML = `<main>
    <svg viewBox="0 0 260 212" tabindex="0" role="slider" aria-label="Pressure in bar" aria-valuemin="0" aria-valuemax="${MOST}">
      <path d="${arc(0, MOST, far)}" stroke="var(--track)" stroke-width="12" fill="none" stroke-linecap="round"/>
      ${zones.map(([to, color], number) => `<path class="zone" d="${arc((number ? zones[number - 1][0] : 0) + 0.025, to - 0.025, far)}" stroke="${color}" stroke-width="12" fill="none"/>`).join('')}
      ${marks.map(bar => `<path d="M${at(bar, 84)} L${at(bar, bar % 1 ? (bar * 2 % 1 ? 80 : 77) : 74)}" stroke="var(--${bar % 1 ? 'faint' : 'text'})" stroke-width="${bar % 1 ? 1 : 1.8}" stroke-linecap="round"/>`).join('')}
      ${[0, 1, 2, 3, 4].map(bar => `<text x="${at(bar, 62)[0]}" y="${at(bar, 62)[1]}" dy="4" class="number">${bar}</text>`).join('')}
      <g id="needle"><path d="M${cx - 3.2} ${cy + 14} L${cx - 0.8} ${cy - 80} h1.6 L${cx + 3.2} ${cy + 14} Z" fill="var(--text)"/></g>
      <circle cx="${cx}" cy="${cy}" r="9" fill="var(--text)"/><circle cx="${cx}" cy="${cy}" r="3.5" fill="var(--card)"/>
      <text x="${cx}" y="${cy + 52}" id="value"></text>
    </svg>
    <section><h2><i></i><span></span></h2><p></p><button type="button"></button></section></main>`;
  const find = words => hub.box.querySelector(words);
  const [svg, needle] = [find('svg'), find('#needle')];
  let newest, wanted = 0, shown = 0, speed = 0, before = performance.now(), moves = false;

  const move = bar => {
    wanted = Math.min(MOST, Math.max(0, bar));
    const zone = zones.find(([to]) => wanted <= to);
    find('h2 span').textContent = zone[2];
    find('i').style.background = zone[1];
    find('p').textContent = zone[3];
    find('#value').textContent = `${wanted.toFixed(1)} bar`;
    svg.setAttribute('aria-valuenow', wanted.toFixed(1));
    svg.querySelectorAll('.zone').forEach((path, number) => path.classList.toggle('here', zones[number] === zone));
    find('button').disabled = !newest || Math.abs(wanted - newest.bar) < 0.01;
    if (!moves) (moves = true), (before = performance.now()), requestAnimationFrame(swing);
  };
  // The needle of a gauge has a weight, so it swings a little past the place where it stops.
  const swing = now => {
    let past = Math.min(now - before, 50) / 1000;
    before = now;
    for (; past > 0; past -= 0.004) {
      speed += ((wanted - shown) * 170 - speed * 15) * Math.min(past, 0.004);
      shown += speed * Math.min(past, 0.004);
    }
    moves = !hub.still && (Math.abs(wanted - shown) > 0.001 || Math.abs(speed) > 0.01);
    if (!moves) (shown = wanted), (speed = 0);
    needle.setAttribute('transform', `rotate(${angle(shown)} ${cx} ${cy})`);
    if (moves) requestAnimationFrame(swing);
  };
  const point = event => {
    const box = svg.getBoundingClientRect(), size = box.width / 260;
    const turn = Math.atan2(event.clientX - box.left - cx * size, box.top + cy * size - event.clientY) * 180 / Math.PI;
    move((turn - FROM) / (TO - FROM) * MOST);
  };
  svg.addEventListener('pointerdown', event => (svg.setPointerCapture(event.pointerId), point(event)));
  svg.addEventListener('pointermove', event => svg.hasPointerCapture(event.pointerId) && point(event));
  svg.addEventListener('keydown', event => {
    const by = { ArrowRight: 0.1, ArrowUp: 0.1, ArrowLeft: -0.1, ArrowDown: -0.1 }[event.key];
    if (by) event.preventDefault(), move(wanted + by);
  });
  find('button').addEventListener('click', () => move(newest.bar));
  hub.on_data(([reading]) => {
    newest = reading;
    const day = reading && new Date(reading.day).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', timeZone: 'UTC' });
    find('button').textContent = reading ? `Show the reading of ${day}` : 'No readings yet';
    move(reading?.bar ?? 1.5);
  });
}, {
  data: readings, height: 'auto', about: 'The pressure gauge of the boiler. Drag the needle to see what a reading means.',
  css: `main { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 28px; padding: 18px 24px }
    svg { flex: 1 1 210px; max-width: 320px; margin: 0 auto; touch-action: none; cursor: grab; outline: none; user-select: none }
    svg:active { cursor: grabbing } svg:focus-visible { filter: drop-shadow(0 0 3px var(--accent)) }
    .zone { opacity: .32; transition: opacity .25s, stroke-width .25s } .zone.here { opacity: 1; stroke-width: 15 }
    .number { font-size: 12px; font-weight: 500; text-anchor: middle; fill: var(--quiet) }
    #value { font-size: 19px; font-weight: 600; text-anchor: middle; fill: var(--text); font-variant-numeric: tabular-nums }
    section { flex: 1 1 215px; min-height: 148px; display: flex; flex-direction: column; justify-content: center }
    h2 { margin: 0; font-size: 17px; font-weight: 600; display: flex; align-items: center; gap: 9px }
    i { width: 11px; height: 11px; border-radius: 50%; flex: none; transition: background .25s }
    p { margin: 6px 0 14px; color: var(--quiet); line-height: 1.5; min-height: 4.5em } button { align-self: start }`,
})]
