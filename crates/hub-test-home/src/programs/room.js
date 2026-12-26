on_device(async hub => {
  const THREE = await import('three');
  const { OrbitControls } = await import('three/addons/controls/OrbitControls.js');
  const { RoundedBoxGeometry } = await import('three/addons/geometries/RoundedBoxGeometry.js');
  const { room, things } = hub.data;
  const box = hub.box;
  box.innerHTML = `<style>
    #bar { position: absolute; inset: auto 14px 14px 14px; display: flex; gap: 10px; align-items: center; pointer-events: none }
    #bar > * { pointer-events: auto }
    #said { padding: 8px 14px; border-radius: 99px; background: color-mix(in srgb, var(--card) 86%, transparent);
      backdrop-filter: blur(14px); font-weight: 500; box-shadow: 0 1px 8px #0002 }
    #sun { margin-left: auto; display: flex; gap: 10px; align-items: center; padding: 6px 14px; border-radius: 99px;
      background: color-mix(in srgb, var(--card) 86%, transparent); backdrop-filter: blur(14px); box-shadow: 0 1px 8px #0002 }
    #said, #sun { white-space: nowrap }
    canvas { position: absolute; inset: 0; cursor: grab }
    @media (max-width: 480px) {
      #bar { inset: auto 8px 8px 8px; gap: 6px; font-size: 12px }
      #said, #sun { padding: 4px 10px }
      #sun span { display: none }
      #sun input { width: 90px }
    }
  </style><div id="bar"><div id="said"></div>
    <label id="sun"><span>Time of day</span> <input type="range" aria-label="Time of day" min="6" max="22" step="0.1" value="${hub.kept?.hour ?? 15}"></label></div>`;
  const said = box.querySelector('#said'), clock = box.querySelector('#sun input');

  const renderer = new THREE.WebGLRenderer({ antialias: true });
  renderer.shadowMap.enabled = true;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  box.prepend(renderer.domElement);
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(34, 1, 0.1, 60);
  camera.position.set(room.width * 0.98, 5.4, room.depth * 1.8);
  const orbit = new OrbitControls(camera, renderer.domElement);
  Object.assign(orbit, { enableDamping: true, enablePan: false, minDistance: 4, maxDistance: 14, maxPolarAngle: 1.4 });
  orbit.target.set(0, 0.25, 0);

  const paint = (color, roughness = 0.85) => new THREE.MeshStandardMaterial({ color, roughness });
  const block = (w, h, d, material, x = 0, y = 0, z = 0, round = 0.03) => {
    const mesh = new THREE.Mesh(new RoundedBoxGeometry(w, h, d, 3, Math.min(round, w / 2, h / 2, d / 2)), material);
    mesh.position.set(x, y + h / 2, z);
    mesh.castShadow = mesh.receiveShadow = true;
    return mesh;
  };

  // Straight, because walls meet without a gap.
  const slab = (w, h, d, material, x = 0, y = 0, z = 0) => {
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(w, h, d), material);
    mesh.position.set(x, y + h / 2, z);
    mesh.castShadow = mesh.receiveShadow = true;
    return mesh;
  };

  // Planks, each in a slightly different brown.
  const wood = document.createElement('canvas');
  wood.width = wood.height = 1024;
  const pen = wood.getContext('2d');
  for (let row = 0; row < 16; row++) for (let at = -(row * 337 % 400); at < 1024; at += 400) {
    pen.fillStyle = `hsl(${28 + (row * 7 + at) % 6} 38% ${58 + (row * 31 + at) % 9}%)`;
    pen.fillRect(at, row * 64, 398, 62);
    pen.fillStyle = '#0000000a';
    for (let line = 0; line < 5; line++) pen.fillRect(at, row * 64 + (line * 23 + row * 5) % 60, 398, 1);
  }
  const planks = new THREE.CanvasTexture(wood);
  planks.colorSpace = THREE.SRGBColorSpace;
  planks.anisotropy = 8;
  const floor = slab(room.width, 0.1, room.depth, new THREE.MeshStandardMaterial({ map: planks, roughness: 0.6 }), 0, -0.1);
  const wall = paint('#e9e4dc');
  const [w, d, high] = [room.width, room.depth, 2.4];
  scene.add(floor, slab(0.1, high + 0.1, d + 0.1, wall, -w / 2 - 0.05, -0.1, -0.05));
  // The wall in the back has a window for the sun.
  scene.add(slab(1.3, high + 0.1, 0.1, wall, -w / 2 + 0.65, -0.1, -d / 2 - 0.05), slab(w - 3.1, high + 0.1, 0.1, wall, 1.55, -0.1, -d / 2 - 0.05));
  scene.add(slab(1.8, 0.9, 0.1, wall, -w / 2 + 2.2, -0.1, -d / 2 - 0.05), slab(1.8, 0.3, 0.1, wall, -w / 2 + 2.2, 2.1, -d / 2 - 0.05));
  const frame = paint('#fbfaf7', 0.5);
  for (const x of [1.33, 2.2, 3.07]) scene.add(slab(0.05, 1.3, 0.06, frame, -w / 2 + x, 0.8, -d / 2 - 0.04));
  for (const y of [0.8, 2.05]) scene.add(slab(1.8, 0.05, 0.08, frame, -w / 2 + 2.2, y, -d / 2 - 0.03));

  const make = {
    sofa({ width, depth, color }) {
      const cloth = paint(color), all = new THREE.Group();
      all.add(block(width, 0.36, depth, cloth, 0, 0.08, 0, 0.08), block(width, 0.42, 0.24, cloth, 0, 0.36, -depth / 2 + 0.12, 0.1));
      for (const side of [-1, 1]) all.add(block(0.2, 0.52, depth, cloth, side * (width / 2 - 0.1), 0.08, 0, 0.09));
      const seats = Math.round((width - 0.4) / 0.75), wide = (width - 0.42) / seats;
      for (let at = 0; at < seats; at++) {
        all.add(block(wide - 0.02, 0.16, depth - 0.3, cloth, -width / 2 + 0.21 + wide * (at + 0.5), 0.42, 0.1, 0.07));
      }
      return all;
    },
    table({ width, depth, color }) {
      const all = new THREE.Group(), top = paint(color, 0.5);
      all.add(block(width, 0.05, depth, top, 0, 0.38));
      for (const x of [-1, 1]) for (const z of [-1, 1]) all.add(block(0.05, 0.38, 0.05, top, x * (width / 2 - 0.08), 0, z * (depth / 2 - 0.08), 0.01));
      return all;
    },
    shelf({ width, depth, color }) {
      const all = new THREE.Group(), side = paint(color);
      for (let at = 0; at < 5; at++) all.add(block(width, 0.03, depth, side, 0, at * 0.44, 0, 0.005));
      for (const x of [-1, 0, 1]) all.add(block(0.03, 1.79, depth, side, x * (width / 2 - 0.015), 0, 0, 0.005));
      const covers = ['#c8553d', '#2d6a80', '#e0a526', '#5b7f52', '#7b5ea7', '#dcd6c8'];
      for (let row = 0; row < 4; row++) for (let at = 0; at < 20; at++) {
        if ((row * 5 + at * 3) % 7 === 0 || (at > 11) === (row % 2 === 0) && at > 5) continue;
        const tall = 0.24 + ((row * 3 + at * 5) % 5) * 0.025;
        all.add(block(0.05, tall, depth * 0.7, paint(covers[(row * 2 + at) % 6]), (at < 10 ? -width / 2 + 0.07 : 0.07) + (at % 10) * (width / 2 - 0.13) / 10, 0.03 + row * 0.44, 0, 0.005));
      }
      return all;
    },
    plant({ width, color }) {
      const all = new THREE.Group(), leaf = paint(color);
      const pot = new THREE.Mesh(new THREE.CylinderGeometry(width * 0.32, width * 0.24, 0.32, 32), paint('#d9cbb8'));
      pot.position.y = 0.16;
      pot.castShadow = true;
      all.add(pot);
      for (let at = 0; at < 14; at++) {
        const blade = new THREE.Mesh(new THREE.SphereGeometry(0.16, 16, 8), leaf);
        blade.scale.set(0.34, 1.9, 0.08);
        blade.position.y = 0.3;
        blade.geometry = blade.geometry.clone().translate(0, 0.16, 0);
        blade.rotation.set(0.35 + (at % 3) * 0.22, at * 2.4, 0, 'YXZ');
        blade.castShadow = true;
        all.add(blade);
      }
      return all;
    },
    rug({ width, depth, color }) {
      const rug = block(width, 0.015, depth, paint(color, 1), 0, 0, 0, 0.005);
      rug.castShadow = false;
      return new THREE.Group().add(rug);
    },
  };
  const all = things.map((thing, at) => {
    const it = make[thing.kind](thing), [x, z] = hub.kept?.places?.[at] ?? thing.at;
    it.position.set(x, 0, z);
    it.rotation.y = (thing.turned ?? 0) * Math.PI / 180;
    Object.assign(it.userData, { thing, wide: thing.turned % 180 ? thing.depth : thing.width, deep: thing.turned % 180 ? thing.width : thing.depth });
    scene.add(it);
    return it;
  });

  const sun = new THREE.DirectionalLight('#fff', 3), sky = new THREE.HemisphereLight('#cfe2ff', '#b08d63', 1);
  sun.castShadow = true;
  sun.shadow.mapSize.set(2048, 2048);
  Object.assign(sun.shadow.camera, { left: -5, right: 5, top: 5, bottom: -5, near: 1, far: 30 });
  sun.shadow.bias = -0.0004;
  sun.shadow.normalBias = 0.03;
  const lamp = new THREE.PointLight('#ffc37a', 0, 9, 1.6);
  lamp.position.set(w / 2 - 0.9, 1.9, -d / 2 + 0.9);
  scene.add(sun, sky, lamp);
  const light = () => {
    const hour = +clock.value, way = (hour - 6) / 14 * Math.PI, height = Math.sin(way), day = Math.max(0, height);
    sun.position.set(-Math.cos(way) * 8, 1.2 + day * 6.5, -5.5 + day * 2);
    sun.intensity = Math.min(1, day * 3) * 3.2;
    sun.color.set('#ff9a55').lerp(new THREE.Color('#fff4e2'), Math.min(1, day * 1.6));
    sky.intensity = 0.25 + day * 1.5;
    lamp.intensity = 14 * Math.max(0, 1 - day * 3);
    scene.background = new THREE.Color('#1b2233').lerp(new THREE.Color(hub.theme.dark ? '#4a5a70' : '#dfe9f2'), Math.min(1, day * 2));
  };
  clock.oninput = () => (light(), keep());

  // Things are dragged on the floor and stay in the room.
  const ray = new THREE.Raycaster(), ground = new THREE.Plane(new THREE.Vector3(0, 1, 0)), spot = new THREE.Vector3();
  const aim = event => {
    const { left, top, width, height } = renderer.domElement.getBoundingClientRect();
    ray.setFromCamera(new THREE.Vector2((event.clientX - left) / width * 2 - 1, 1 - (event.clientY - top) / height * 2), camera);
  };
  const under = event => {
    aim(event);
    let hit = ray.intersectObjects(all)[0]?.object;
    while (hit && !all.includes(hit)) hit = hit.parent;
    return hit;
  };
  let held, from = new THREE.Vector3();
  const canvas = renderer.domElement;
  canvas.addEventListener('pointerdown', event => {
    held = under(event);
    if (!held) return;
    orbit.enabled = false;
    canvas.setPointerCapture(event.pointerId);
    ray.ray.intersectPlane(ground, spot);
    from.copy(held.position).sub(spot);
  }, true);
  canvas.addEventListener('pointermove', event => {
    if (!held) return void (canvas.style.cursor = under(event) ? 'move' : 'grab');
    aim(event);
    if (!ray.ray.intersectPlane(ground, spot)) return;
    const { wide, deep } = held.userData, side = (at, room, size) => Math.max(-(room - size) / 2, Math.min((room - size) / 2, at));
    held.position.x = side(spot.x + from.x, w, wide);
    held.position.z = side(spot.z + from.z, d, deep);
    check();
  });
  canvas.addEventListener('pointerup', () => {
    if (held) keep();
    held = null;
    orbit.enabled = true;
  });
  const keep = () => hub.keep({ hour: +clock.value, places: all.map(it => [it.position.x, it.position.z]) });

  const check = () => {
    const stand = all.filter(it => it.userData.thing.kind !== 'rug'), hits = new Set();
    for (const a of stand) for (const b of stand) {
      const gap = (axis, size) => Math.abs(a.position[axis] - b.position[axis]) - (a.userData[size] + b.userData[size]) / 2;
      if (a !== b && Math.max(gap('x', 'wide'), gap('z', 'deep')) < -0.005) hits.add(a);
    }
    for (const it of stand) it.traverse(part => part.material?.emissive?.set(hits.has(it) ? '#7a1500' : '#000'));
    const sofa = all.find(it => it.userData.thing.kind === 'sofa');
    const free = d / 2 - Math.abs(sofa.position.z) - sofa.userData.deep / 2;
    said.textContent = hits.size ? 'Something is in the way' : `The sofa fits, with ${Math.round(free * 100)} cm beside it`;
  };

  new ResizeObserver(() => {
    renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    renderer.setSize(box.clientWidth, box.clientHeight);
    camera.aspect = box.clientWidth / box.clientHeight;
    camera.updateProjectionMatrix();
  }).observe(box);
  hub.on_theme(light);
  check();
  renderer.setAnimationLoop(() => {
    orbit.update();
    renderer.render(scene, camera);
  });
}, {
  ratio: 1.5,
  about: 'The living room in 3D: the new sofa is 2.4 m wide and fits. Drag the furniture to move it, and the room to turn it.',
  data: {
    room: { width: 5.2, depth: 4.1 },
    things: [
      { kind: 'rug', width: 2.3, depth: 2.7, at: [-0.35, 0.4], color: '#c9b7a0' },
      { kind: 'sofa', width: 2.4, depth: 0.95, at: [-2.07, 0.45], turned: 90, color: '#4f7d8c' },
      { kind: 'table', width: 1.1, depth: 0.6, at: [-0.5, 0.45], turned: 90, color: '#7a5233' },
      { kind: 'shelf', width: 1.6, depth: 0.3, at: [1.5, -1.87], color: '#f3efe8' },
      { kind: 'plant', width: 0.6, depth: 0.6, at: [-2.2, -1.6], color: '#4c8a4a' },
    ],
  },
})
