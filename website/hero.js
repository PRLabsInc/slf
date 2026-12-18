const fits = document.getElementById('fits');
if (fits && !/Mac/.test(navigator.platform || navigator.userAgent) || (fits && navigator.maxTouchPoints > 1)) {
  fits.textContent = 'slf is a Mac app. Open this page on a Mac with Apple silicon to download it.';
}

const canvas = document.querySelector('.scene');
const still = matchMedia('(prefers-reduced-motion: reduce)');

async function start() {
  if (!canvas || still.matches) return;
  const probe = document.createElement('canvas');
  if (!probe.getContext('webgl2') && !probe.getContext('webgl')) return;
  const T = await import('/three.module.min.js');
  let renderer;
  try {
    renderer = new T.WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'low-power' });
  } catch (error) {
    return;
  }
  const scene = new T.Scene();
  const camera = new T.PerspectiveCamera(34, 1, 0.1, 100);
  const world = new T.Group();
  const rig = new T.Group();
  rig.rotation.x = Math.PI / 4;
  rig.add(world);
  scene.add(rig);
  const tint = new T.Color('#e619bd');
  const random = (seed => () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646)(97);
  const ease = v => v * v * (3 - 2 * v);
  const clamp = v => Math.max(0, Math.min(1, v));
  const uniforms = { tint: { value: tint }, ratio: { value: 1 }, size: { value: 130 } };
  const dotMaterial = new T.ShaderMaterial({
    uniforms, transparent: true, depthWrite: false,
    vertexShader: `attribute float glow; uniform float ratio; uniform float size; varying float lit;
      void main() { lit = glow; vec4 view = modelViewMatrix * vec4(position, 1.0); gl_PointSize = ratio * size * (0.55 + glow * 0.6) / -view.z; gl_Position = projectionMatrix * view; }`,
    fragmentShader: `uniform vec3 tint; varying float lit;
      void main() { float d = length(gl_PointCoord - 0.5); float core = smoothstep(0.5, 0.0, d); if (core <= 0.0) discard;
        gl_FragColor = vec4(tint, core * min(lit * 1.3, 1.0)); }`
  });
  const dots = (count, into = world) => {
    const at = new Float32Array(count * 3), glow = new Float32Array(count);
    const g = new T.BufferGeometry();
    const a = new T.BufferAttribute(at, 3), b = new T.BufferAttribute(glow, 1);
    g.setAttribute('position', a);
    g.setAttribute('glow', b);
    const mesh = new T.Points(g, dotMaterial);
    mesh.frustumCulled = false;
    into.add(mesh);
    return { at, glow, flush() { a.needsUpdate = true; b.needsUpdate = true; } };
  };
  const wire = (coords, opacity, into = world) => {
    const g = new T.BufferGeometry();
    g.setAttribute('position', new T.BufferAttribute(new Float32Array(coords), 3));
    const material = new T.LineBasicMaterial({ color: tint, transparent: true, opacity });
    const mesh = new T.LineSegments(g, material);
    mesh.frustumCulled = false;
    into.add(mesh);
    return { mesh, material };
  };
  const page = (w, h, lines = true) => {
    const out = [-w, -h, 0, w, -h, 0, w, -h, 0, w, h * 0.6, 0, w, h * 0.6, 0, w * 0.5, h, 0, w * 0.5, h, 0, -w, h, 0, -w, h, 0, -w, -h, 0,
      w * 0.5, h, 0, w * 0.5, h * 0.6, 0, w * 0.5, h * 0.6, 0, w, h * 0.6, 0];
    if (lines) out.push(-w * 0.6, h * 0.3, 0, w * 0.6, h * 0.3, 0, -w * 0.6, 0, 0, w * 0.6, 0, 0, -w * 0.6, -h * 0.3, 0, w * 0.15, -h * 0.3, 0);
    return out;
  };
  const cage = radius => {
    const G = (1 + Math.sqrt(5)) / 2, unit = Math.hypot(1, G);
    const corners = [];
    for (const u of [-1, 1]) for (const v of [-G, G]) corners.push([0, u, v], [u, v, 0], [v, 0, u]);
    const out = [];
    corners.forEach((m, i) => corners.forEach((n, j) => {
      if (j > i && Math.abs(Math.hypot(m[0] - n[0], m[1] - n[1], m[2] - n[2]) - 2) < 0.01) out.push(...m, ...n);
    }));
    return out.map(v => v / unit * radius);
  };

  const N = 14, R = 3.3, CORE = 1.05;
  const heart = new T.Group();
  world.add(heart);
  heart.add(new T.Mesh(new T.BoxGeometry(CORE * 0.9, CORE * 0.9, CORE * 0.9), new T.MeshBasicMaterial({ color: 0xffffff })));
  wire(cage(CORE), 0.95, heart);
  const paths = [], sheets = [], lines = [];
  for (let i = 0; i < N; i++) {
    const turn = i / N * Math.PI * 2;
    const end = [Math.cos(turn) * R, Math.sin(i * 2.4) * 0.5, Math.sin(turn) * R];
    const mid = [end[0] * 0.5 - Math.sin(turn) * 0.7, end[1] * 0.5, end[2] * 0.5 + Math.cos(turn) * 0.7];
    const size = Math.hypot(...end);
    const from = end.map(v => v / size * CORE);
    const at = u => [0, 1, 2].map(k => (1 - u) * (1 - u) * end[k] + 2 * (1 - u) * u * mid[k] + u * u * from[k]);
    paths.push(at);
    for (let s = 0; s < 32; s++) lines.push(...at(s / 32), ...at((s + 1) / 32));
    const sheet = wire(page(0.34, 0.45), 0.8);
    sheet.mesh.position.set(...end);
    sheet.mesh.rotation.y = -turn + Math.PI / 2;
    sheets.push(sheet);
  }
  wire(lines, 0.38);
  const moving = dots(N * 2);
  const amps = new Float32Array(N);
  let next = 0;
  const step = (t, dt) => {
    if (t > next) { next = t + 0.9 + Math.random() * 1.1; amps[Math.floor(Math.random() * N)] = 1; }
    for (let i = 0; i < N; i++) {
      amps[i] *= Math.exp(-dt * 1.1);
      sheets[i].material.opacity = 0.7 + amps[i] * 0.3;
      for (let k = 0; k < 2; k++) {
        const u = (t * 0.16 + i * 0.37 + k * 0.5) % 1;
        moving.at.set(paths[i](u), (i * 2 + k) * 3);
        moving.glow[i * 2 + k] = Math.sin(u * Math.PI) * (0.6 + amps[i] * 0.6);
      }
    }
    moving.flush();
    heart.rotation.set(t * 0.13, -t * 0.22, 0);
    return t * 0.05;
  };
  const aim = { x: 0, y: 0 };
  addEventListener('pointermove', e => { aim.x = e.clientX / innerWidth - 0.5; aim.y = e.clientY / innerHeight - 0.5; }, { passive: true });
    const fit = () => {
    const wide = canvas.clientWidth, tall = canvas.clientHeight;
    const ratio = Math.min(devicePixelRatio, 2);
    renderer.setPixelRatio(ratio);
    renderer.setSize(wide, tall, false);
    uniforms.ratio.value = ratio * tall / 720;
    camera.aspect = wide / tall;
    const d = Math.max(10.4, 3.95 / (Math.tan(17 * Math.PI / 180) * camera.aspect));
    camera.position.set(0, 0, d);
    camera.lookAt(0, 0, 0);
    camera.updateProjectionMatrix();
  };
  new ResizeObserver(fit).observe(canvas);
  addEventListener('resize', fit);
  fit();
  let seen = true, frame = 0, last = 0, clock = 0;
  const tick = now => {
    const dt = Math.min((now - last) / 1000, 0.05);
    last = now;
    clock += dt;
    const turn = step(clock, dt);
    world.rotation.y += (turn + aim.x * 0.25 - world.rotation.y) * 0.06;
    world.rotation.x += (aim.y * 0.1 - world.rotation.x) * 0.06;
    renderer.render(scene, camera);
    frame = requestAnimationFrame(tick);
  };
  const wake = () => {
    cancelAnimationFrame(frame);
    frame = 0;
    if (seen && !document.hidden && !still.matches) {
      last = performance.now();
      frame = requestAnimationFrame(tick);
    }
  };
  new IntersectionObserver(entries => { seen = entries[0].isIntersecting; wake(); }).observe(canvas);
  document.addEventListener('visibilitychange', wake);
  still.addEventListener('change', () => { document.documentElement.classList.toggle('alive', !still.matches); wake(); });
  canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); cancelAnimationFrame(frame); document.documentElement.classList.remove('alive'); });
  document.documentElement.classList.add('alive');
  wake();
}

start().catch(() => {});
