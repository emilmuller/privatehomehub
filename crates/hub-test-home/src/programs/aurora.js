on_device(hub => {
  const canvas = hub.box.appendChild(document.createElement('canvas'));
  const gl = canvas.getContext('webgl2', { antialias: false });
  canvas.style.cssText = 'width:100%;height:100%;touch-action:pan-y';
  // Everything is worked out for each pixel on the graphics card: the curtains of light, the stars, the mountains, the
  // cabin and the lake that shows all of it once more.
  const code = `#version 300 es
  precision highp float;
  uniform vec2 size, hand;
  uniform float time;
  out vec4 color;

  float dice(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
  float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3. - 2. * f);
    return mix(mix(dice(i), dice(i + vec2(1, 0)), f.x), mix(dice(i + vec2(0, 1)), dice(i + vec2(1, 1)), f.x), f.y);
  }
  float cloud(vec2 p) {
    float sum = 0., part = .5;
    for (int i = 0; i < 4; i++) { sum += part * noise(p); p = p * 2.03 + 17.1; part *= .5; }
    return sum;
  }
  // Sharp ridges, one on top of the other.
  float ridges(vec2 p) {
    float sum = 0., part = .5;
    for (int i = 0; i < 5; i++) { sum += part * (1. - abs(noise(p) * 2. - 1.)); p = p * 2.1 + 9.7; part *= .48; }
    return sum;
  }
  float hills(float x, float seed, float high) { return high * (.12 + ridges(vec2(x * 1.7 + seed, seed)) * .95); }

  // A curtain: a band that waves from side to side, bright at its lower edge and fading upwards in long rays.
  vec3 curtain(vec2 p, float number) {
    float drift = time * (.035 + .012 * number) + number * 7.;
    float bend = cloud(vec2(p.x * 1.1 + drift, number * 3. + time * .03));
    float foot = .27 + number * .10 + (bend - .5) * .62 + (hand.x - .5) * .12 * sin(p.x * 3. + number);
    float above = p.y - foot;
    float rays = .45 + .55 * noise(vec2(p.x * 26. + bend * 22. + drift * 4., time * .35 + number));
    rays *= .6 + .4 * noise(vec2(p.x * 7. - drift * 6., number));
    float light = smoothstep(-.018, .012, above) * exp(-max(above, 0.) * (7.4 - 2.6 * rays)) * rays;
    light *= smoothstep(.05, .6, cloud(vec2(p.x * .9 - drift * 1.6, number * 5.)) * 1.5);
    vec3 low = vec3(.12, 1., .52), high = vec3(.48, .20, .95);
    vec3 tint = mix(low, high, smoothstep(.02, .42, above));
    tint = mix(vec3(1., .32, .62), tint, smoothstep(-.012, .03, above));
    return tint * light * (1.6 - number * .34);
  }

  vec3 sky(vec2 p) {
    vec3 all = mix(vec3(.030, .070, .125), vec3(.006, .012, .040), smoothstep(.0, .95, p.y));
    vec2 grid = p * 90.;
    vec2 cell = floor(grid);
    float star = dice(cell);
    if (star > .93) {
      vec2 at = fract(grid) - .5 - (vec2(dice(cell + 3.), dice(cell + 9.)) - .5) * .6;
      float shine = .55 + .45 * sin(time * (1. + 3. * dice(cell + 5.)) + star * 90.);
      all += vec3(.8, .9, 1.) * smoothstep(.16, .0, length(at)) * shine * (star - .93) * 20.;
    }
    for (int i = 0; i < 3; i++) all += curtain(p, float(i));
    return all;
  }

  float box(vec2 p, vec2 half_size) { vec2 d = abs(p) - half_size; return max(d.x, d.y); }

  vec3 world(vec2 p, out float is_near) {
    is_near = 0.;
    vec3 all = sky(p);
    vec3 glow = curtain(vec2(p.x, .42), 0.) + curtain(vec2(p.x, .5), 1.);
    float far = hills(p.x, 5.3, .235), near = hills(p.x * 1.5, 11.7, .085);
    if (p.y < far) {
      // Snow lies where it is not too steep, and one side of each ridge is lighter than the other.
      float rock = ridges(vec2(p.x * 9. + p.y * 5., p.y * 11.)), lit = rock - ridges(vec2(p.x * 9. + p.y * 5. + .16, p.y * 11. + .1));
      float snow = smoothstep(.42, .66, rock + p.y / far * .38 - .10);
      vec3 white = (vec3(.14, .21, .30) + glow * .20) * (.62 + clamp(lit * 2.2, -.35, .8));
      all = mix(vec3(.020, .034, .058), white, snow) * smoothstep(-.05, .10, p.y) + vec3(.012, .028, .044) * (1. - smoothstep(.0, .12, p.y));
    }
    if (p.y < near) all = vec3(.012, .026, .040) + glow * .025;
    // Firs along the shore.
    for (int i = 0; i < 2; i++) {
      float many = 17. + 9. * float(i), column = floor(p.x * many + float(i) * .37);
      float tall = (.035 + .075 * dice(vec2(column, 7. + float(i)))) * step(.28, dice(vec2(column, 2.)));
      float side = abs(fract(p.x * many + float(i) * .37) - .5) / many;
      float up = p.y / max(tall, .001);
      float wide = tall * .30 * (1. - up) * (.72 + .28 * fract(up * 5.));
      if (up < 1. && side < wide) { all = vec3(.006, .014, .022) + glow * .02; is_near = 1.; }
    }
    // The cabin, its light, and smoke from the chimney.
    vec2 home = p - vec2(size.x / size.y * .70, .0);
    float flicker = .93 + .07 * noise(vec2(time * 5., 1.));
    all += vec3(1., .55, .18) * exp(-length((home - vec2(0., .035)) * vec2(1., 1.5)) * 13.) * .42 * flicker;
    float roof = .108 - abs(home.x) * .72;
    if (abs(home.x) < .098 && home.y < roof && home.y > .052) all = mix(vec3(.62, .72, .82) * .55 + glow * .35, vec3(.03, .02, .02), step(home.y, roof - .017));
    if (box(home - vec2(.045, .10), vec2(.009, .024)) < 0.) all = vec3(.05, .035, .03);
    if (box(home - vec2(.0, .03), vec2(.074, .030)) < 0.) {
      all = vec3(.085, .045, .028) * (.75 + .25 * step(.3, fract(home.y * 95.)));
      vec2 pane = vec2(abs(home.x) - .036, home.y - .033);
      if (box(pane, vec2(.0155, .0145)) < 0.) all = vec3(1., .70, .30) * flicker * (.55 + .45 * step(.0016, min(abs(pane.x), abs(pane.y))));
    }
    vec2 puff = home - vec2(.045, .124);
    if (puff.y > 0.) {
      float drift = puff.x - puff.y * .22 - (noise(vec2(puff.y * 9. - time * .5, 4.)) - .5) * .10 * smoothstep(0., .2, puff.y);
      float thick = .009 + puff.y * .09;
      all += vec3(.30, .34, .40) * .5 * exp(-drift * drift / (thick * thick)) * exp(-puff.y * 6.5);
    }
    return all;
  }

  void main() {
    vec2 p = gl_FragCoord.xy / size.y;
    const float shore = .235;
    float is_near;
    vec3 all;
    if (p.y > shore) {
      all = world(vec2(p.x, p.y - shore), is_near);
    } else {
      // The lake: the same world upside down, broken up by small waves that grow towards us.
      float deep = shore - p.y;
      float wave = (noise(vec2(p.x * 9., p.y * 130. - time * .9)) - .5) * (.006 + deep * .07);
      all = world(vec2(p.x + wave, deep * 1.16 + wave * .6), is_near) * vec3(.60, .70, .78) * (1. - deep * .7);
      all += vec3(.10, .16, .20) * smoothstep(.006, .0, deep) * .8;
    }
    vec2 middle = gl_FragCoord.xy / size - .5;
    all *= 1. - dot(middle, middle) * .75;
    all = all / (1. + all * .55);
    all = pow(all, vec3(.80)) + (dice(gl_FragCoord.xy + fract(time)) - .5) / 160.;
    color = vec4(all, 1);
  }`;
  const part = (kind, text) => {
    const shader = gl.createShader(kind);
    gl.shaderSource(shader, text);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
    return shader;
  };
  const program = gl.createProgram();
  gl.attachShader(program, part(gl.VERTEX_SHADER, `#version 300 es
  void main() { gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4. - 1., 0, 1); }`));
  gl.attachShader(program, part(gl.FRAGMENT_SHADER, code));
  gl.linkProgram(program);
  gl.useProgram(program);
  const [size, hand, time] = ['size', 'hand', 'time'].map(name => gl.getUniformLocation(program, name));

  let to = 0.5, at = 0.5, sharp = Math.min(devicePixelRatio, 1.5), slow = 0, before = 0;
  addEventListener('pointermove', event => (to = event.clientX / innerWidth));
  const draw = now => {
    // Fewer pixels where the graphics card can't keep up, so that it stays smooth.
    slow = slow * 0.95 + (now - before > 24 ? 0.05 : 0);
    if (slow > 0.6 && sharp > 0.5) [sharp, slow] = [sharp * 0.8, 0];
    before = now;
    const [width, height] = [innerWidth, innerHeight].map(side => Math.round(side * sharp));
    if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
    at += (to - at) * 0.03;
    gl.viewport(0, 0, width, height);
    gl.uniform2f(size, width, height);
    gl.uniform2f(hand, at, 0);
    gl.uniform1f(time, 40 + (hub.still ? 0 : now / 1000));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    if (!hub.still) requestAnimationFrame(draw);
  };
  draw(0);
  if (hub.still) new ResizeObserver(() => draw(0)).observe(hub.box);
}, { ratio: 1.6, about: 'Northern lights over a cabin at a lake. They follow the pointer a little.' })
