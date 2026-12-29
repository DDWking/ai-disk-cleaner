// Run with node verify/measure-ai-blade-render.mjs. Adapted from measure-ai-running-gap.mjs.
// Direct local Chrome pipe; real app canvas, mocked IPC, software 2D. No dist, web or API.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';


const out = fileURLToPath(new URL('./', import.meta.url));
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


// Reuse just the local IPC fixture and paired-cost probe. Only the checked/cached mix changes.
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
    const payload = { total, checked, cached: Math.min(checked, 96), failed, checking,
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
  const repeat = () => job('running', 96, 0, 24);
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
        if (last !== undefined) frames.push([t-start,t-last,s.blade.ang-prevAngle,paints]);
        else start = t;
        prevAngle = s.blade.ang;
        last = t;
        paints = 0;
        // Same elapsed-time schedule, repeated seq with unchanged percent between growing batches.
        if (seq < 6 && t-start >= seq*325) {
          const checked = 96 + 24*seq++;
          for (let i=0; i<repeats; i++) job('running', checked, 0, Math.min(230-checked,24));
        }
        if (t-start >= 2000) resolve(); else requestAnimationFrame(next);
      }
      requestAnimationFrame(next);
    });
  } finally { ctx.clearRect = clear; }
  const dt = frames.map(f=>f[1]).sort((a,b)=>a-b);
  const q = p => dt[Math.ceil(dt.length*p)-1];
  return { repeats, width: ctx.canvas.width, height: ctx.canvas.height, n: dt.length, p50:q(.5), p95:q(.95), p99:q(.99), max:q(1),
    gt25: dt.filter(x=>x>25).length, gt50:dt.filter(x=>x>50).length, maxStep:Math.max(...frames.map(f=>f[2])),
    maxPaints: Math.max(...frames.map(f=>f[3])), columns:['elapsedMs','dtMs','deltaDeg','clears'], frames };
}
function immediate() {
  const take = () => { const s=state(); return [s.analysis.displayPercent,s.blade.ang,s.center[0].B,s.center[0].U,s.analysis.flashActive,s.analysis.displayPhase]; };
  publish();
  const frames=[take()];
  for(let i=1;i<=150;i++){__dashao.tickManual(1/60);frames.push(take())}
  return { columns:['pct','angle','B','U','flash','phase'], frames,
    first100:frames.findIndex(f=>f[0]===100),count100:frames.filter(f=>f[2]==='100'&&f[3]==='%').length,
    firstDone:frames.findIndex(f=>f[5]==='done') };
}
const result = { runs:[], network, errors };
const timer = setTimeout(() => { console.error('measurement timeout', errors); chrome.kill(); process.exitCode = 1; }, 55000);
try {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  ({ sessionId } = await send('Target.attachToTarget', { targetId, flatten: true }));
  result.browser = (await send('Browser.getVersion')).product;
  for (const name of ['Page', 'Runtime', 'Network']) await send(name + '.enable');
  await send('Network.setBlockedURLs', { urls: ['http://*', 'https://*', 'ws://*', 'wss://*'] });

  await send('Page.addScriptToEvaluateOnNewDocument', { source: '(' + install + ')();' });
  for (const [dpr, repeats] of [[1,1],[1,3],[1.5,3],[1,0]]) {
    await viewport(1280,800,dpr);
    const load = new Promise(resolve => { loaded = resolve; });
    await send('Page.navigate', { url: new URL('../index.html?noscan=1&probe='+result.runs.length+'-'+repeats, import.meta.url).href });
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
    if (!repeats) {
      result.instant = await run('('+immediate+')()');
      const {frames,...info}=result.instant;
      console.log('published at 0%',info,frames.slice(info.first100-2,info.first100+2));
      continue;
    }
    const measured = await run('('+sample+')('+repeats+')');
    result.runs.push({dpr,...measured});
    const {frames,...summary}=measured;
    console.log(dpr,summary);
    if (repeats===1) {
      result.cost = await run('('+cost.toString().replace('96, 0, 24','216, 0, 12')+')()');
      console.log(result.browser, Object.fromEntries(Object.entries(result.cost).map(([k,{ms,...s}])=>[k,s])));
    }
  }
  assert.deepEqual(network, []);
  assert.deepEqual(errors, []);
  writeFileSync(join(out,'ai-blade-render.json'), JSON.stringify(result,(_,v)=>typeof v==='number'?+v.toFixed(5):v)+'\n');
} finally {
  clearTimeout(timer);
  if (chrome.exitCode === null) { const exit = once(chrome, 'exit'); chrome.kill(); await exit; }
  const target = realpathSync(profile);
  assert.ok(dirname(target) === realpathSync(out) && /^\.chrome-\w+$/.test(basename(target)));
  rmSync(target, { force: true, recursive: true, maxRetries: 3 });
}
