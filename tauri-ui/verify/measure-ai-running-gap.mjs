// node verify/measure-ai-running-gap.mjs <read-only minimax-astra-fusion root>
// Like verify-ai-real: local Chrome pipe, mocked IPC, no HTTP, no build or dist dependency.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const gold = resolve(process.argv[2] || process.env.AI_RUNNING_GOLD || '.');
const values = JSON.parse(readFileSync(join(gold, 'document.json'), 'utf8')).values;
const out = fileURLToPath(new URL('./ai-running-gap', import.meta.url));
mkdirSync(out, { recursive: true });
const profile = mkdtempSync(join(out, '.chrome-'));
const chrome = spawn(process.env.CHROME_PATH || join(process.env.ProgramFiles, 'Google/Chrome/Application/chrome.exe'), [
  '--headless=new', '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
  '--disable-accelerated-2d-canvas', '--allow-file-access-from-files', '--remote-debugging-pipe',
  `--user-data-dir=${profile}`, 'about:blank',
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'], windowsHide: true });
const pending = new Map(), errors = [], network = [];
let id = 0, sessionId, buffer = '', loaded;
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const frames = (buffer + chunk).split('\0');
  buffer = frames.pop();
  for (const frame of frames) {
    const msg = JSON.parse(frame);
    if (msg.method === 'Network.requestWillBeSent' && /^(https?|wss?):/.test(msg.params.request.url)) network.push(msg.params.request.url);
    if (msg.method === 'Runtime.exceptionThrown') errors.push(msg.params.exceptionDetails.exception?.description);
    if (msg.method === 'Page.loadEventFired') loaded?.();
    const p = pending.get(msg.id);
    if (!p) continue;
    pending.delete(msg.id);
    if (msg.error) p.reject(Error(msg.error.message)); else p.resolve(msg.result);
  }
});
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    pending.set(++id, { resolve, reject });
    chrome.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
  });
}
async function run(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result.value;
}
function save(name, data) {
  writeFileSync(join(out, name + '.png'), Buffer.from(data, 'base64'));
}
async function shot(name) {
  save(name, (await send('Page.captureScreenshot', { format: 'png' })).data);
}
const settle = () => run('new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))))');
async function viewport(width, height, deviceScaleFactor = 1) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
  await settle();
}

// Use one fixture for all desktop states. The bucket mix is synthetic, chosen to put
// 系统's midpoint at 26% of the ring; counts are independent of the byte distribution.
function install() {
  const handlers = new Map();
  const emit = (name, payload) => handlers.get(name)?.forEach(fn => fn({ payload }));
  const drives = ['C', 'D'].map(key => ({ key, letter: key + ':', root: key + ':\\', label: '固定盘',
    totalBytes: 200 * 2 ** 30, freeBytes: 100 * 2 ** 30 }));
  const byBucket = { cache: 40, app: 50, sys: 45, data: 55, other: 40 };
  const categories = Object.keys(byBucket).map((id, i) => ({ id, bytes: [6, 13, 14, 52, 15][i] * 2 ** 30 }));
  const config = { provider: 'deepseek', model: 'offline-model', saved: true, hasApiKey: true, apiKeyLen: 14, configured: true };
  const scanId = 7, jobId = 'job-1', generation = 1, total = 230;
  let event, seq = 0;
  function job(type, checked, failed = 0, checking = 0, more = {}) {
    const payload = { total, checked, cached: Math.min(checked, 12), failed, checking,
      notStarted: total - checked - failed - checking, saved: checked,
      percent: Math.min(95, Math.floor(100 * checked / total)), requests: 10, reportedRequests: 10, totalTokens: 11450,
      gaps: Array.from({ length: failed }, (_, i) => ({ objectId: `g${i}`, displayName: `样例 ${i}`, reason: '未响应' })), ...more };
    event = { scanId, jobId, generation, seq: ++seq, type, payload };
    emit('ai-analysis-event', event);
  }
  window.__TAURI__ = {
    event: { listen: async (name, fn) => { handlers.set(name, [...handlers.get(name) || [], fn]); return () => {}; } },
    core: { invoke: async cmd => {
      if (cmd === 'list_drives') return drives;
      if (cmd === 'get_ai_config') return config;
      if (cmd === 'start_scan') return { scanId, root: drives[0].root };
      if (cmd === 'ai_prepare') return { configured: true, provider: '离线服务', model: config.model, ticket: 'offline',
        scope: { scanId, generation: scanId, total, byBucket }, evidenceReady: true, scanGaps: {}, publications: [] };
      if (cmd === 'ai_start') { job('running', 0, 0, 12, { requests: 1, reportedRequests: 0, totalTokens: 0 }); return jobId; }
      if (cmd === 'ai_snapshot') return event;
      if (cmd === 'ai_pause') { job('pausing', 61, 59, 12); job('paused', 73, 59); }
      if (cmd === 'ai_resume') job('running', event.payload.checked, event.payload.failed, Math.min(12, event.payload.notStarted));
      if (cmd === 'ai_retry_failed') job('running', event.payload.checked, 0, 12);
      return null;
    } },
  };
  window.job = job;
  window.finish = () => {
    emit('scan-complete', { scanId, root: drives[0].root, totalBytes: 100 * 2 ** 30, categories,
      visited: 500, skipped: 0, elapsedMs: 531, source: '目录扫描', sourceKind: 'Directory', children: [] });
    emit('scan-enhanced', { scanId, generation: scanId, evidenceReady: true });
    emit('ai-config-changed', config);
  };
  window.publish = () => job('published', total, 0, 0, { percent: 100, publicationId: 'version-1',
    publishedAt: 1798340390, scopeTotal: total, summary: { suggested: 90, review: 60, protected: 70, insufficient: 10, selected: 0 } });
  window.state = () => __dashao.getState();
  window.clickBubble = key => {
    const btn = state().bubble?.buttons.find(b => b.key === key);
    if (!btn) throw Error(`missing ${key}: ${JSON.stringify(state().bubble)}`);
    const { x, y, w, h } = btn.r;
    __dashao.clickLogical(x + w / 2, y + h / 2);
  };
  window.press = key => document.querySelector(`[data-action="${key}"]`).click();
}

// Measure the actual projected round-stroked sectors, plus the ink of each label
// over the already rendered orange blade at fillText time. No post-hoc PNG color guess.
function probes() {
  window.measure = (canvas, pose, draw) => {
    const ctx = canvas.getContext('2d');
    const labels = [], radii = [];
    const originals = new Map();
    function wrap(key, fn) {
      const old = ctx[key];
      originals.set(key, old);
      ctx[key] = function (...args) { fn(...args); return old.apply(this, args); };
    }
    let point;
    wrap('moveTo', (x, y) => { point = [x, y]; });
    wrap('stroke', () => {
      if (point && ctx.lineJoin === 'round' && ctx.shadowBlur > 20 && ctx.lineWidth > 4) {
        const r = Math.hypot(point[0] - pose.cx, point[1] - pose.cy) + ctx.lineWidth / 2;
        if (r > 190 && r < 225) radii.push(r);
      }
    });
    wrap('fillText', (name, x, y) => {
      if (!['系统', '其他', '缓存与残留', '应用与游戏', '个人数据'].includes(name)) return;
      const m = ctx.measureText(name);
      const x0 = Math.floor(x - m.actualBoundingBoxLeft) - 1, y0 = Math.floor(y - m.actualBoundingBoxAscent) - 1;
      const mask = document.createElement('canvas');
      const w = mask.width = Math.ceil(x + m.actualBoundingBoxRight) - x0 + 1;
      const h = mask.height = Math.ceil(y + m.actualBoundingBoxDescent) - y0 + 1;
      const pen = mask.getContext('2d');
      for (const k of ['font', 'textAlign', 'textBaseline', 'letterSpacing']) pen[k] = ctx[k];
      pen.fillText(name, x - x0, y - y0);
      const pixels = ctx.getImageData(x0, y0, w, h).data, glyph = pen.getImageData(0, 0, w, h).data;
      let ink = 0, orange = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        if (glyph[i + 3] < 128) continue;
        ink++;
        if (pixels[i] > 205 && pixels[i + 1] < 125 && pixels[i + 2] < 65) orange++;
      }
      labels.push({ name, x, y, alpha: ctx.globalAlpha, bounds: [x0, y0, w, h], ink, orange });
    });
    try { draw(); } finally { for (const [k, v] of originals) ctx[k] = v; }
    return { radii, labels };
  };
  window.screenPose = () => {
    const { stageMetrics: m, ringPose: r } = state();
    return {
      viewport: [m.vpW, m.vpH, devicePixelRatio], scale: m.viewScale, stageXY: [m.stageX, m.stageY],
      logical: [r.cx, r.cy, r.s], cx: m.stageX + r.cx * m.viewScale, cy: m.stageY + r.cy * m.viewScale,
      radius: 208 * m.viewScale * r.s,
    };
  };
  window.desktop = () => {
    const s = state();
    function rect(id) {
      const el = document.getElementById(id);
      if (el.hidden) return null;
      const { x, y, width, height } = el.getBoundingClientRect();
      return { x, y, width, height, text: el.innerText };
    }
    return {
      ...screenPose(), phase: s.analysis.phase, view: document.getElementById('ai-result').dataset.view,
      blade: s.blade, center: s.center, arcs: s.arcs, ai: s.ai.progress, bubble: s.bubble,
      panel: rect('ai-result'), bar: rect('ai-control'),
      ...measure(document.getElementById('stage'), s.ringPose, () => __dashao.tickManual(0)),
    };
  };
  window.motion = frames => {
    let maxStep = 0;
    for (let i = 1; i < frames.length; i++) {
      const delta = frames[i].angle - frames[i - 1].angle;
      frames[i].delta = delta;
      maxStep = Math.max(maxStep, Math.abs(delta));
    }
    return { maxStep, frames };
  };
}

async function loadDemo(base, values) {
  const [scene, layout, stateModule, mirrorLayout, mirrorState] = await Promise.all([
    import(base + 'scene.js'), import(base + 'layout.js'), import(base + 'state.js'),
    import('./js/demo/layout.js'), import('./js/demo/state.js'),
  ]);
  const root = document.createElement('div');
  const handle = scene.default({ root, width: 1280, height: 800, pixelRatio: 1 });
  const canvas = root.querySelector('canvas'), ctx = canvas.getContext('2d');
  const t0 = values.initialHold + values.sweepDuration;
  const L = layout.buildLayout(ctx, 1280, 800, values.brandName);
  const M = mirrorLayout.buildLayout(ctx, 1280, 800, values.brandName);
  const at = t => stateModule.computeState(t0 + t, t0, L, values);
  const timeAt = pct => {
    let a = 15.5, b = 22.7;
    for (let k = 0; k < 30; k++) {
      const t = (a + b) / 2;
      if (at(t).ai.progress * 100 < pct) a = t; else b = t;
    }
    return b;
  };
  const start = timeAt(21), end = timeAt(26);
  const app = stateModule.OV_C.arcs.find(a => a.id === 'app');
  const cross = timeAt(((app.a0 + app.a1) / 2 - stateModule.BLADE_REST) / 3.6);
  window.demo = t => {
    const S = at(t), D = mirrorState.computeState(t0 + t, t0, M, values), b = S.aiBubble;
    const compare = s => [s.poseC.cx, s.poseC.cy, s.rOut * s.poseC.s, s.bladeAng, s.ai.progress,
      s.aiBubble?.kind, s.aiBubble?.x, s.aiBubble?.y, s.aiBubble?.w, s.aiBubble?.h, s.fixedAction?.x, s.fixedAction?.y];
    return {
      t, cx: S.poseC.cx, cy: S.poseC.cy, radius: S.rOut * S.poseC.s, pose: S.poseC,
      phase: S.ai.state, center: S.center, progress: S.ai.progress * 100, blade: S.specC.blade,
      sectors: S.specC.arcs.map(a => ({ id: a.cat, radius: a.r1 * S.poseC.s, hover: a.hover || 0 })),
      bubble: { kind: b.kind, x: b.x, y: b.y, w: b.w, h: b.h, lines: b.lines.map(l => l.s), buttons: b.buttons.map(q => q.key) },
      bar: S.fixedAction, mirrorMatches: JSON.stringify(compare(S)) === JSON.stringify(compare(D)),
      ...measure(canvas, S.poseC, () => handle.prepareFrame(t0 + t, values)),
      png: canvas.toDataURL().split(',')[1],
    };
  };
  const frames = [];
  for (let i = 0; i <= Math.ceil((end - start) * 60); i++) {
    const t = Math.min(end, start + i / 60), S = at(t);
    frames.push({ ms: (t - start) * 1000, t, pct: S.ai.progress * 100, angle: S.specC.blade.ang,
      center: S.center[0].B, arcSpans: S.specC.arcs.map(a => a.a1 - a.a0), tint: S.ai.sectorP });
  }
  const nextMs = Math.ceil((end - start) * 60) * 1000 / 60;
  const next = at(start + nextMs / 1000);
  const nextFrame = { ms: nextMs, pct: next.ai.progress * 100, angle: next.specC.blade.ang,
    delta: next.specC.blade.ang - frames.at(-2).angle };
  const crossingFrames = [];
  for (let i = -8; i <= 8; i++) {
    const t = cross + i / 60, S = at(t);
    const label = measure(canvas, S.poseC, () => handle.prepareFrame(t0 + t, values)).labels.find(l => l.name === '应用与游戏');
    crossingFrames.push({ t, angle: S.bladeAng, ink: label.ink, orange: label.orange, alpha: label.alpha });
  }
  return { start, end, cross, crossingFrames, nextFrame, ...motion(frames) };
}

function batch() {
  const frames = [];
  const sample = (s, ms) => ({
    ms, pct: s.analysis.percent, angle: s.blade.ang, center: s.center[0].B + s.center[0].U,
    arcSpans: s.arcs.map(a => a.a1 - a.a0), demoProgress: s.ai.progress,
  });
  frames.push(sample(state(), 0));
  job('running', 61, 59, 12);
  const beforeTick = sample(state(), 0);
  for (let i = 1; i <= 18; i++) frames.push(sample(__dashao.tickManual(1 / 60), i * 1000 / 60));
  return { beforeTick, ...motion(frames) };
}

// CPU diagnostic only: synchronous redraw cost in software canvas, not compositor FPS.
// Each pair alternates order; same app snapshot and same shadowColor shim on both sides.
function cost() {
  const canvas = document.getElementById('stage'), ctx = canvas.getContext('2d');
  const shadow = Object.getOwnPropertyDescriptor(CanvasRenderingContext2D.prototype, 'shadowColor');
  let enabled = true, shadowSets = 0, paints = 0;
  const clear = ctx.clearRect;
  ctx.clearRect = function (...a) { paints++; return clear.apply(this, a); };
  Object.defineProperty(ctx, 'shadowColor', {
    configurable: true, get: shadow.get,
    set(color) {
      if (color !== 'rgba(0,0,0,0)' && color !== 'transparent') shadowSets++;
      shadow.set.call(ctx, enabled ? color : 'transparent');
    },
  });
  const times = { normal: [], transparent: [], repeatedEvent: [], normalRead: [], transparentRead: [] };
  const summarize = v => {
    const sorted = [...v].sort((a,b) => a-b);
    return { n: v.length, median: sorted[Math.floor(v.length / 2)], p95: sorted[Math.ceil(.95 * v.length) - 1], ms: v };
  };
  function timed(fn, key) {
    const start = performance.now();
    fn();
    times[key].push(performance.now() - start);
  }
  const tick = () => __dashao.tickManual(1 / 60);
  const repeat = () => job('running', 61, 59, 12);
  try {
    for (let i = 0; i < 6; i++) tick();
    paints = shadowSets = 0;
    tick();
    const tickCounts = { paints, shadowSets };
    paints = shadowSets = 0;
    repeat();
    const eventCounts = { paints, shadowSets };
    for (let i = 0; i < 8; i++) {
      for (const k of (i % 2 ? ['transparent', 'normal', 'repeatedEvent'] : ['repeatedEvent', 'normal', 'transparent'])) {
        enabled = k !== 'transparent';
        for (let n = 0; n < 6; n++) timed(k === 'repeatedEvent' ? repeat : tick, k);
      }
    }
    // Same readback for both conditions: force deferred raster work before taking the end stamp.
    const read = () => { tick(); ctx.getImageData(0, 0, canvas.width, canvas.height); };
    read();
    for (let i = 0; i < 8; i++) {
      for (const k of (i % 2 ? ['transparentRead', 'normalRead'] : ['normalRead', 'transparentRead'])) {
        enabled = k === 'normalRead';
        for (let n = 0; n < 4; n++) timed(read, k);
      }
    }
    return { tickCounts, eventCounts, ...Object.fromEntries(Object.entries(times).map(([k, v]) => [k, summarize(v)])) };
  } finally {
    delete ctx.shadowColor;
    ctx.clearRect = clear;
    tick();
  }
}

const result = { demo: {}, desktop: {}, sizes: [], network, errors };
const timer = setTimeout(() => { console.error('measurement timeout', errors); chrome.kill(); process.exitCode = 1; }, 55000);
try {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  ({ sessionId } = await send('Target.attachToTarget', { targetId, flatten: true }));
  result.browser = (await send('Browser.getVersion')).product;
  for (const name of ['Page', 'Runtime', 'Network']) await send(name + '.enable');
  await send('Network.setBlockedURLs', { urls: ['http://*', 'https://*', 'ws://*', 'wss://*'] });
  await viewport(1280, 800);
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${install})();(${probes})();` });
  const load = new Promise(resolve => { loaded = resolve; });
  await send('Page.navigate', { url: new URL('../index.html?noscan=1', import.meta.url).href });
  await load;
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;await __dashao.startScan();finish()})()');
  await settle();
  result.demoMotion = await run(`(${loadDemo})(${JSON.stringify(pathToFileURL(join(gold, 'src')).href + '/')},${JSON.stringify(values)})`);
  for (const [key, t] of Object.entries({ ready: 13.25, confirming: 14.4, running: result.demoMotion.end, paused: 18.35,
    incomplete: 21.6, published: 23.75, crossing: result.demoMotion.cross })) {
    const { png, ...f } = await run(`demo(${t})`);
    save('demo-' + key, png);
    result.demo[key] = f;
    console.log('demo', key, f.phase, f.cx, f.cy, f.radius, f.radii.map(r => +r.toFixed(3)), f.sectors.filter(a => a.hover));
  }
  async function record(key) {
    const f = result.desktop[key] = await run('desktop()');
    console.log('desktop', key, f.phase, f.cx, f.cy, f.radius, f.radii.map(r => +r.toFixed(3)));
    await shot('desktop-' + key);
  }
  await record('ready');
  await run("clickBubble('start')");
  await settle();
  await run('for(let i=0;i<36;i++)__dashao.tickManual(1/60)');
  await record('confirming');
  await run("clickBubble('confirmOk')");
  await settle();
  result.launch = await run('desktop()');
  await run("job('running',49,59,12)");
  await settle();
  await shot('desktop-before-step');
  result.desktopMotion = await run(`(${batch})()`);
  await record('running');
  result.cost = await run(`(${cost})()`);
  for (const v of [[1280,800], [960,600], [720,450], [720,900], [1360,620], [854,533,1.5]]) {
    await viewport(...v);
    result.sizes.push(await run(`({...screenPose(), panelWidth:document.getElementById('ai-result').getBoundingClientRect().width})`));
  }
  await viewport(1280, 800);
  await run("press('pause')");
  await settle();
  await record('paused');
  await run("press('resume')");
  await settle();
  await run("job('incomplete',159,59)");
  await settle();
  await run("job('incomplete',227)");
  await settle();
  await record('incomplete');
  await run("press('resume')");
  await settle();
  await run("job('saving',230)");
  result.saving = await run('desktop()');
  await run('publish()');
  await settle();
  await record('published');
  await run('new Promise(r=>setTimeout(r,1550))');
  await record('summary');
  assert.deepEqual(errors, []);
  assert.deepEqual(network, []);
  for (const [key, f] of Object.entries(result.demo)) {
    assert.ok(f.mirrorMatches, `gold/mirror geometry ${key}`);
    assert.equal(f.phase, key === 'crossing' ? 'running' : key);
    if (key !== 'crossing') assert.equal(result.desktop[key].phase, key === 'ready' ? 'idle' : key === 'published' ? 'summary' : key);
  }
  for (const f of [...Object.values(result.demo), ...Object.values(result.desktop)]) {
    assert.equal(f.radii.length, 5);
    f.radii.forEach((r, i) => {
      const expected = f.sectors?.[i].radius ?? f.radius;
      assert.ok(Math.abs(r - expected) < 0.01, `${f.phase} sector ${i} radius ${r} vs projected ${expected}`);
    });
  }
  assert.equal(result.desktopMotion.frames[0].pct, 21);
  assert.equal(result.desktopMotion.frames.at(-1).pct, 26);
  assert.ok(result.desktop.running.labels.some(l => l.name === '系统' && l.orange > 0));
  const json = JSON.stringify(result, (_, v) => typeof v === 'number' ? +v.toFixed(6) : v, 2);
  writeFileSync(join(out, 'measurements.json'), json + '\n');
  console.log('PASS', result.desktopMotion.maxStep, result.demoMotion.maxStep, result.demoMotion.frames.at(-1).ms);
} finally {
  clearTimeout(timer);
  if (chrome.exitCode === null) { const exit = once(chrome, 'exit'); chrome.kill(); await exit; }
  const target = realpathSync(profile);
  assert.ok(dirname(target) === realpathSync(out) && /^\.chrome-\w+$/.test(basename(target)));
  rmSync(target, { force: true, recursive: true, maxRetries: 3 });
}
