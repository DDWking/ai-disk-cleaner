// Run with: node tauri-ui/verify/measure-ai-blade-cruise.mjs
// Post-edit real-frontend measurement & replay verification (keeps baseline ai-blade-render.json intact).
// Direct local Chrome pipe; real app canvas, mocked IPC, software 2D. No network or external API.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = fileURLToPath(new URL('./', import.meta.url));
const baselineReplay = JSON.parse(readFileSync(join(out, 'ai-blade-replay.json'), 'utf8'));
const baselineRender = JSON.parse(readFileSync(join(out, 'ai-blade-render.json'), 'utf8'));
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
const settle = () => run('new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))))');
async function viewport(width, height, deviceScaleFactor = 1) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
  await settle();
}

function install() {
  const handlers = new Map();
  const emit = (name, payload) => handlers.get(name)?.forEach(fn => fn({ payload }));
  const drives = ['C', 'D'].map(key => ({ key, letter: key + ':', root: key + ':\\', label: '固定盘',
    totalBytes: 200 * 2 ** 30, freeBytes: 100 * 2 ** 30 }));
  const byBucket = { cache: 40, app: 50, sys: 45, data: 55, other: 40 };
  const categories = Object.keys(byBucket).map((id, i) => ({ id, bytes: [6, 13, 14, 52, 15][i] * 2 ** 30 }));
  const config = { provider: 'deepseek', model: 'offline-model', saved: true, hasApiKey: true, apiKeyLen: 14, configured: true };
  let scanId = 7, generation = 0, seq = 0, jobId = 'job-0', total = 230, event = null;
  function job(type, checked, failed = 0, checking = 0, more = {}) {
    const payload = { total, checked, cached: Math.min(checked, 96), failed, checking,
      notStarted: Math.max(0, total - checked - failed - checking), saved: checked,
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
      if (cmd === 'start_scan') return { scanId: ++scanId, root: drives[0].root };
      if (cmd === 'ai_prepare') return { configured: true, provider: '离线服务', model: config.model, ticket: 'offline-' + scanId,
        scope: { scanId, generation: scanId, total, byBucket }, evidenceReady: true, scanGaps: {}, publications: [] };
      if (cmd === 'ai_start') {
        generation++; seq = 0; jobId = 'job-' + generation;
        if (window.__instantSnapshotPublish) {
          window.__instantSnapshotPublish = false;
          job('published', total, 0, 0, { percent: 100, publicationId: 'version-snap-' + generation,
            publishedAt: 1798340390, scopeTotal: total, summary: { suggested: 90, review: 60, protected: 70, insufficient: 10, selected: 0 } });
        } else {
          job('running', 0, 0, 12, { requests: 1, reportedRequests: 0, totalTokens: 0 });
        }
        return jobId;
      }
      if (cmd === 'ai_snapshot') return event;
      if (cmd === 'ai_pause') { job('pausing', event.payload.checked, event.payload.failed, event.payload.checking); job('paused', event.payload.checked, event.payload.failed, 0); }
      if (cmd === 'ai_resume') job('running', event.payload.checked, event.payload.failed, Math.min(12, event.payload.notStarted));
      if (cmd === 'ai_retry_failed') job('running', event.payload.checked, 0, 12);
      if (cmd === 'ai_cancel') job('cancelled', event.payload.checked);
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
  window.publish = (idSuffix = '1') => job('published', total, 0, 0, { percent: 100, publicationId: 'version-' + idSuffix,
    publishedAt: 1798340390, scopeTotal: total, summary: { suggested: 90, review: 60, protected: 70, insufficient: 10, selected: 0 } });
  window.state = () => __dashao.getState();
  window.clickBubble = key => {
    const btn = state().bubble?.buttons.find(b => b.key === key);
    if (!btn) throw Error(`missing ${key}: ${JSON.stringify(state().bubble)}`);
    const { x, y, w, h } = btn.r;
    __dashao.clickLogical(x + w / 2, y + h / 2);
  };
}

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
    const sorted = [...v].sort((a, b) => a - b);
    return { n: v.length, median: sorted[Math.floor(v.length / 2)], p95: sorted[Math.ceil(.95 * v.length) - 1], ms: v };
  };
  function timed(fn, key) {
    const start = performance.now();
    fn();
    times[key].push(performance.now() - start);
  }
  const tick = () => __dashao.tickManual(1 / 60);
  const repeat = () => job('running', 216, 0, 12);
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

async function sample(repeats) {
  const frames = [];
  const ctx = document.getElementById('stage').getContext('2d');
  const clear = ctx.clearRect;
  let paints = 0;
  ctx.clearRect = function (...args) { paints++; return clear.apply(this, args); };
  try {
    await new Promise(resolve => {
      let last, start, prevAngle, seq = 0;
      function next(t) {
        const s = state();
        if (last !== undefined) frames.push([t - start, t - last, s.blade.ang - prevAngle, paints]);
        else start = t;
        prevAngle = s.blade.ang;
        last = t;
        paints = 0;
        if (seq < 6 && t - start >= seq * 325) {
          const checked = 96 + 24 * seq++;
          for (let i = 0; i < repeats; i++) job('running', checked, 0, Math.min(230 - checked, 24));
        }
        if (t - start >= 2000) resolve(); else requestAnimationFrame(next);
      }
      requestAnimationFrame(next);
    });
  } finally { ctx.clearRect = clear; }
  const dt = frames.map(f => f[1]).sort((a, b) => a - b);
  const q = p => dt[Math.ceil(dt.length * p) - 1];
  return { repeats, width: ctx.canvas.width, height: ctx.canvas.height, n: dt.length, p50: q(.5), p95: q(.95), p99: q(.99), max: q(1),
    gt25: dt.filter(x => x > 25).length, gt50: dt.filter(x => x > 50).length, maxStep: Math.max(...frames.map(f => f[2])),
    maxPaints: Math.max(...frames.map(f => f[3])), columns: ['elapsedMs', 'dtMs', 'deltaDeg', 'clears'], frames };
}

function replayInPage(events, clockMs, pauseWindow = null) {
  const round = x => +x.toFixed(5);
  let i = 0, t = 0, receipt = null, start = null, frozen = false, peakLag = 0;
  let eventStepViolations = 0, backwardViolations = 0, overshootViolations = 0, speedViolations = 0, renderAngMismatch = 0;
  let prematureFlashFrames = 0, first100Ms = null, flashEndMs = null, flash100Frames = 0;
  let peakLagBeforeReceipt = 0, preReceiptDisplay = null, maxStep = 0, maxSpeed = 0;
  let pauseHoldX = null, resumeFirstStep = null, frozenFrames = 0;
  const frames = [];
  let prevAng = state().bladeAng;

  const admit = (e) => {
    const angBefore = state().bladeAng;
    if (e.phase === 'published') {
      receipt = t;
      preReceiptDisplay = state().analysis.displayPercent;
      publish('replay-' + Math.round(t));
    } else {
      job(e.phase, e.n, 0, e.phase === 'running' ? Math.min(230 - e.n, 24) : 0);
    }
    const angAfter = state().bladeAng;
    if (Math.abs(angAfter - angBefore) > 1e-6) eventStepViolations++;
  };

  for (let stepIdx = 0; stepIdx < 2500; stepIdx++) {
    const sNow = state();
    if (sNow.analysis.displayPhase === 'done') break;
    const inPause = Boolean(pauseWindow && t >= pauseWindow[0] - 1e-6 && t < pauseWindow[1] - 1e-6);
    if (inPause !== frozen) {
      frozen = inPause;
      if (frozen) {
        pauseHoldX = sNow.analysis.displayPercent;
        job('paused', Math.round(sNow.analysis.displayTarget * 230 / 100), 0, 0);
      } else {
        // Resume with latest checked accumulated before/during pause
        const lastEv = events[Math.max(0, i - 1)];
        job('running', lastEv ? lastEv.n : 96, 0, 12);
      }
    }
    while (i < events.length && events[i].ms <= t + 1e-6) {
      const e = events[i++];
      if (e.p > 0 && start === null) start = t;
      if (frozen && e.phase === 'running') {
        // Real backend keeps paused phase while in-flight checked finishes
        job('paused', e.n, 0, 0);
      } else {
        admit(e);
      }
    }

    const ms = clockMs[stepIdx % clockMs.length];
    const dtSec = ms / 1000;
    const h = Math.min(dtSec, 1 / 30);
    const s = __dashao.tickManual(dtSec);
    t += ms;

    const phase = s.analysis.displayPhase;
    const ang = s.bladeAng;
    const renderedAng = s.blade.ang;
    const target = s.analysis.displayTarget ?? 0;
    const x = s.analysis.displayPercent ?? 0;
    const vDeg = (s.analysis.displayVel ?? 0) * 3.6;
    const center = s.center[0];
    const isFlash = Boolean(s.analysis.flashActive);
    const isFinishing = Boolean(s.analysis.finishing);

    if (phase === 'done') {
      if (flashEndMs === null) flashEndMs = t;
      break;
    }

    const step = ang - prevAng;
    const speed = 1000 * step / ms;
    const maxAllowedStep = 180 * h + 1e-4;
    if (step < -1e-6) backwardViolations++;
    if (step > maxAllowedStep) speedViolations++;
    if (x > target + 1e-6) overshootViolations++;
    if (Math.abs(renderedAng - Number(ang.toFixed(2))) > 0.015) renderAngMismatch++;

    if (!isFlash) {
      if (center.A === '已发布' || (center.B === '100' && center.U === '%')) prematureFlashFrames++;
    } else {
      if (first100Ms === null) first100Ms = t;
      if (center.B === '100' && center.U === '%' && center.A === '已发布') flash100Frames++;
    }

    if (frozen) {
      frozenFrames++;
      if (Math.abs(step) > 1e-6) backwardViolations++;
    } else if (pauseWindow && t > pauseWindow[1] + 1e-6 && resumeFirstStep === null) {
      resumeFirstStep = step;
    }

    if (receipt === null) {
      peakLagBeforeReceipt = Math.max(peakLagBeforeReceipt, target - (x - step / 3.6));
    }
    peakLag = Math.max(peakLag, target - x);
    if (!isFlash) {
      maxStep = Math.max(maxStep, step);
      maxSpeed = Math.max(maxSpeed, speed);
    }

    frames.push([
      round(t), round(ms), s.analysis.seq ?? 0, s.analysis.phase,
      target, round(x), round(ang), round(renderedAng), round(step), round(speed), round(vDeg),
      center.B, center.U, isFinishing ? 1 : 0, isFlash ? 1 : 0, frozen ? 1 : 0,
    ]);
    prevAng = ang;
  }

  function episode(rows, limit) {
    let len = 0; const all = [];
    function stop() { if (len >= 100 - 1e-6) all.push(round(len)); len = 0; }
    for (const f of rows) { if (f[9] <= limit) len += f[1]; else stop(); }
    stop();
    return { count: all.length, totalMs: round(all.reduce((a, b) => a + b, 0)), longestMs: Math.max(0, ...all), ms: all };
  }

  const moving = frames.filter(f => f[0] > (start ?? 0) + 1e-6 && f[0] <= (first100Ms ?? t) + 1e-6 && !f[15]);
  const activeMs = moving.reduce((a, f) => a + f[1], 0);
  const totalDeg = moving.reduce((a, f) => a + f[8], 0);
  const mean = activeMs > 0 ? totalDeg * 1000 / activeMs : 0;
  const variance = activeMs > 0 ? moving.reduce((a, f) => a + f[1] * (f[9] - mean) ** 2, 0) / activeMs : 0;
  const stops = episode(moving, 1);
  const slow = episode(moving, 5);
  return {
    stats: {
      lapMs: round(first100Ms ?? t),
      activeMs: round(activeMs),
      totalDeg: round(totalDeg),
      postReceiptMs: receipt != null && first100Ms != null ? round(first100Ms - receipt) : null,
      flashVisibleMs: first100Ms != null && flashEndMs != null ? round(flashEndMs - first100Ms) : 0,
      flash100Frames,
      peakStep: round(maxStep),
      peakSpeed: round(maxSpeed),
      mean: round(mean),
      variance: round(variance),
      sd: round(Math.sqrt(variance)),
      stops: stops.count,
      stopMs: stops.totalMs,
      stopLongestMs: stops.longestMs,
      slowCount: slow.count,
      slowMs: slow.totalMs,
      slowLongestMs: slow.longestMs,
      peakLag: round(peakLag),
      peakLagBeforeReceipt: round(peakLagBeforeReceipt),
      preReceiptDisplay: preReceiptDisplay != null ? round(preReceiptDisplay) : null,
      pauseHoldX: pauseHoldX != null ? round(pauseHoldX) : null,
      resumeFirstStep: resumeFirstStep != null ? round(resumeFirstStep) : null,
      frozenFrames,
      violations: { eventStepViolations, backwardViolations, overshootViolations, speedViolations, renderAngMismatch, prematureFlashFrames },
    },
    stops,
    slow,
    frameCount: frames.length,
    sampleTail: frames.slice(Math.max(0, frames.findIndex(f => f[14] === 1) - 4), Math.max(0, frames.findIndex(f => f[14] === 1) + 4)),
  };
}

const result = { browser: null, runs: [], replays: {}, clocks: {}, snapshotPublish: null, network, errors };
const timer = setTimeout(() => { console.error('cruise measurement timeout', errors); chrome.kill(); process.exitCode = 1; }, 90000);

async function freshTrackingSession(tag, dpr = 1) {
  await viewport(1280, 800, dpr);
  const load = new Promise(resolve => { loaded = resolve; });
  await send('Page.navigate', { url: new URL(`../dist/index.html?noscan=1&probe=${tag}`, import.meta.url).href });
  await load;
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;await __dashao.startScan();finish()})()');
  await settle();
  await run("clickBubble('start')");
  await settle();
  await run('for(let i=0;i<36;i++)__dashao.tickManual(1/60)');
  await run("clickBubble('confirmOk')");
  await settle();
  await run('for(let i=0;i<18;i++)__dashao.tickManual(1/60)');
  assert.equal(await run('state().analysis.displayPhase'), 'tracking');
}

try {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  ({ sessionId } = await send('Target.attachToTarget', { targetId, flatten: true }));
  result.browser = (await send('Browser.getVersion')).product;
  for (const name of ['Page', 'Runtime', 'Network']) await send(name + '.enable');
  await send('Network.setBlockedURLs', { urls: ['http://*', 'https://*', 'ws://*', 'wss://*'] });
  await send('Page.addScriptToEvaluateOnNewDocument', { source: '(' + install + ')();' });

  // 1) Render / paint coalescing probe (compare with baseline ai-blade-render.json)
  for (const [dpr, repeats] of [[1, 1], [1, 3], [1.5, 3]]) {
    await freshTrackingSession(`render-${dpr}-${repeats}`, dpr);
    const measured = await run('(' + sample + ')(' + repeats + ')');
    result.runs.push({ dpr, ...measured });
    const { frames, ...summary } = measured;
    console.log('render', dpr, summary);
    assert.equal(measured.maxPaints, 1, `expected maxPaints=1 after coalescing for dpr=${dpr} repeats=${repeats}, got ${measured.maxPaints}`);
    assert.ok(measured.maxStep <= 6.02, `expected maxStep<=6° with 1/30s clamp, got ${measured.maxStep}`);
    if (repeats === 1) {
      result.cost = await run('(' + cost + ')()');
      console.log('cost', result.browser, Object.fromEntries(Object.entries(result.cost).map(([k, { ms, ...s }]) => [k, s])));
      assert.equal(result.cost.eventCounts.paints, 0, 'steady-state repeated progress event must coalesce to 0 synchronous paints');
    }
  }

  // 2) Instant 0% -> publish across 30Hz, 60Hz, 120Hz, jank loop, and Chrome-measured dt
  const instantEvents = baselineReplay.cases.instant.events;
  for (const [name, clockMs, expectLapMin, expectLapMax, expectPeakMax, expectFlashFrames] of [
    ['hz30', [1000 / 30], 2099, 2101, 6.0001, 45],
    ['hz60', [1000 / 60], 2082, 2085, 3.0001, 90],
    ['hz120', [1000 / 120], 2082, 2085, 1.5001, 180],
    ['jank', [16.67, 16.67, 33.33, 50, 100, 16.67, 16.67], 3100, 3140, 6.0001, 30],
    ['chromeDt', baselineRender.runs.at(-1).frames.map(f => f[1]), 2000, 2600, 6.0001, 30],
  ]) {
    await freshTrackingSession(`clock-${name}`, 1);
    const r = await run(`(${replayInPage})(${JSON.stringify(instantEvents)}, ${JSON.stringify(clockMs)})`);
    result.clocks[name] = r;
    console.log('clock', name, r.stats);
    for (const [k, v] of Object.entries(r.stats.violations)) assert.equal(v, 0, `${name} violation ${k}=${v}`);
    assert.ok(r.stats.lapMs >= expectLapMin && r.stats.lapMs <= expectLapMax, `${name} lapMs=${r.stats.lapMs} outside [${expectLapMin},${expectLapMax}]`);
    assert.ok(r.stats.activeMs >= 2000 - 1e-4, `${name} activeMs=${r.stats.activeMs} < 2000`);
    assert.ok(Math.abs(r.stats.totalDeg - 360) < 0.01, `${name} totalDeg=${r.stats.totalDeg} != 360`);
    assert.ok(r.stats.peakStep <= expectPeakMax, `${name} peakStep=${r.stats.peakStep} > ${expectPeakMax}`);
    assert.ok(r.stats.flashVisibleMs >= 1500 - 1e-3, `${name} flashVisibleMs=${r.stats.flashVisibleMs} < 1500`);
    assert.ok(r.stats.flash100Frames >= expectFlashFrames, `${name} flash100Frames=${r.stats.flash100Frames} < ${expectFlashFrames}`);
  }

  // 3) Three main replays (mixed, network, uniform) + stall + pause at 60Hz on REAL frontend
  for (const key of ['mixed', 'network', 'uniform', 'stall']) {
    await freshTrackingSession(`replay-${key}`, 1);
    const events = baselineReplay.cases[key].events;
    const r = await run(`(${replayInPage})(${JSON.stringify(events)}, [1000/60])`);
    result.replays[key] = r;
    console.log('replay', key, r.stats);
    for (const [k, v] of Object.entries(r.stats.violations)) assert.equal(v, 0, `${key} violation ${k}=${v}`);
    assert.ok(r.stats.activeMs >= 2000 - 1e-4, `${key} activeMs=${r.stats.activeMs}`);
    assert.ok(Math.abs(r.stats.totalDeg - 360) < 0.01, `${key} totalDeg=${r.stats.totalDeg}`);
    assert.ok(r.stats.peakStep <= 3.0001, `${key} peakStep=${r.stats.peakStep}`);
    assert.ok(r.stats.flashVisibleMs >= 1500 - 1e-3 && r.stats.flash100Frames >= 90, `${key} flash ${r.stats.flashVisibleMs}ms / ${r.stats.flash100Frames}f`);
    if (key === 'mixed' || key === 'network' || key === 'uniform') {
      assert.equal(r.stats.stops, 0, `${key} expected 0 stops, got ${r.stats.stops}`);
    }
    if (key === 'mixed' || key === 'network') {
      const baseVar = baselineReplay.cases[key].runs.B.stats.variance;
      assert.ok(r.stats.variance <= 0.30 * baseVar, `${key} variance ${r.stats.variance} > 30% of B ${baseVar}`);
    }
  }

  // 4) Pause stress case on mixed [500, 1500]
  await freshTrackingSession('replay-mixed-pause', 1);
  const pauseRes = await run(`(${replayInPage})(${JSON.stringify(baselineReplay.cases.mixed.events)}, [1000/60], [500, 1500])`);
  result.replays.mixedPause = pauseRes;
  console.log('replay mixedPause', pauseRes.stats);
  for (const [k, v] of Object.entries(pauseRes.stats.violations)) assert.equal(v, 0, `mixedPause violation ${k}=${v}`);
  assert.equal(pauseRes.stats.frozenFrames, 60);
  assert.ok(Math.abs(pauseRes.stats.pauseHoldX - 19.73279) < 0.01, `expected hold ~19.73279, got ${pauseRes.stats.pauseHoldX}`);
  assert.ok(Math.abs(pauseRes.stats.resumeFirstStep - 0.4218) < 0.01, `expected resumeFirstStep ~0.422, got ${pauseRes.stats.resumeFirstStep}`);

  // 5) First snapshot directly returns published (while still in entry!)
  await viewport(1280, 800, 1);
  const loadSnap = new Promise(resolve => { loaded = resolve; });
  await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1&probe=snap-publish', import.meta.url).href });
  await loadSnap;
  await run('(async()=>{await __dashao.ready;await document.fonts.ready;await __dashao.startScan();finish()})()');
  await settle();
  await run("clickBubble('start')");
  await settle();
  await run('for(let i=0;i<36;i++)__dashao.tickManual(1/60)');
  const snapPub = await run(`(async()=>{
    window.__instantSnapshotPublish = true;
    clickBubble('confirmOk');
    for (let k=0; k<20 && state().analysis.phase !== 'summary'; k++) await Promise.resolve();
    const immediate = { phase: state().analysis.phase, displayPhase: state().analysis.displayPhase, finishing: state().analysis.finishing, flashActive: state().analysis.flashActive, bladeAng: state().bladeAng, center: state().center[0] };
    let entryFrames=0, finishingFrames=0, flashFrames=0, maxStep=0, prev=state().bladeAng, doneAt=null;
    for (let i=1; i<=300; i++) {
      const s = __dashao.tickManual(1/60);
      if (s.analysis.displayPhase === 'done') { doneAt = i; break; }
      const step = s.bladeAng - prev;
      maxStep = Math.max(maxStep, step);
      prev = s.bladeAng;
      if (s.analysis.displayPhase === 'entering') entryFrames++;
      else if (s.analysis.finishing) finishingFrames++;
      else if (s.analysis.flashActive && s.center[0].B==='100' && s.center[0].U==='%') flashFrames++;
    }
    return { immediate, entryFrames, finishingFrames, flashFrames, maxStep: +maxStep.toFixed(5), doneAt, finalAng: +prev.toFixed(4) };
  })()`);
  result.snapshotPublish = snapPub;
  console.log('snapshotPublish', snapPub);
  assert.equal(snapPub.immediate.phase, 'summary');
  assert.equal(snapPub.immediate.displayPhase, 'entering');
  assert.equal(snapPub.immediate.finishing, true);
  assert.equal(snapPub.immediate.flashActive, false);
  assert.ok(snapPub.entryFrames >= 10 && snapPub.finishingFrames >= 120 && snapPub.flashFrames >= 90);
  assert.ok(snapPub.maxStep <= 3.0001);

  assert.deepEqual(network, []);
  assert.deepEqual(errors, []);
  writeFileSync(join(out, 'ai-blade-cruise.json'), JSON.stringify(result, (_, v) => typeof v === 'number' ? +v.toFixed(5) : v) + '\n');
  console.log('ALL CRUISE PROBES PASSED -> tauri-ui/verify/ai-blade-cruise.json');
} finally {
  clearTimeout(timer);
  if (chrome.exitCode === null) { const exit = once(chrome, 'exit'); chrome.kill(); await exit; }
  const target = realpathSync(profile);
  assert.ok(dirname(target) === realpathSync(out) && /^\.chrome-\w+$/.test(basename(target)));
  rmSync(target, { force: true, recursive: true, maxRetries: 3 });
}
