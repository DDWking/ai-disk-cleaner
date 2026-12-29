// 离线棒2 专项验收脚本：证据等待期进度尾段映射（0–90–99–100%）+ 证据失败终态处置（自动补扫一次 + 只读容量终态）
// 覆盖全部 7 个必测场景 + 快照秒回预算校验 + 禁词「补建索引」校验：
// ① MFT 三档（25% / 63% / 100% 记录）弧 = % 偏差恒 0，且容量满（100% 记录）时总进度精确 = 90%；
// ② pending 期间从 90% 限速爬向 99%、永不提前 100%，同轮 ready 后短补满 100% 同帧进 morph（含快照秒回 0.05s 预算验证）；
// ③ indeterminate（无分母）扫描期与整理期全程零假 %，弧线同受 0–90–99–100 约束；
// ④ failed(missing_index) 自动补扫恰好一次，补扫 ready → 正常落定首页；
// ⑤ failed(truncated) 零自动补扫、直达只读容量终态（完整五类彩环+总量保留、incomplete 附行与 warn 行一致、锁死 AI 点击零 prepare/零模型请求）；
// ⑥ 自动补扫再 failed → 只读容量终态（不循环重试），手动「重新扫描」开启全新一轮（且再获一次自动补扫机会）；
// ⑦ 停止自动补扫走既有 stopped 出口（底部停止活人话无「补建索引」，点击停靠 rescanStopped）。
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const FIXTURE = {
  scanId: 1,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 158420,
  skipped: 0,
  unreadable: 0,
  incomplete: false,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 142,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 640,
  fallback: null,
  categories: [
    { id: 'cache', label: '缓存与残留', bytes: 120000000 },
    { id: 'app', label: '应用与游戏', bytes: 240684032 },
    { id: 'sys', label: '系统', bytes: 80000000 },
    { id: 'data', label: '个人数据', bytes: 150000000 },
    { id: 'other', label: '其他', bytes: 50000000 },
  ],
  children: [],
};

const FIXTURE_TRUNCATED = {
  ...FIXTURE,
  visited: 750000,
  skipped: 12,
  unreadable: 12,
  incomplete: true,
  truncated: true,
};

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
};

function serveFile(res, full) {
  const st = statSync(full, { throwIfNoEntry: false });
  if (!st || !st.isFile()) return res.writeHead(404).end('Not Found');
  res.writeHead(200, {
    'Content-Type': MIME[extname(full).toLowerCase()] || 'application/octet-stream',
    'Cache-Control': 'no-store',
  });
  createReadStream(full).pipe(res);
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url || '/', 'http://127.0.0.1');
  let pathname = decodeURIComponent(url.pathname);
  if (pathname.endsWith('/')) pathname += 'index.html';
  const full = normalize(join(distRoot, pathname));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-evidence-tail-'));

const chrome = spawn(
  chromeExe,
  [
    '--headless=new',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-networking',
    '--no-sandbox',
    '--disable-accelerated-2d-canvas',
    '--force-device-scale-factor=1',
    '--remote-debugging-port=0',
    '--window-size=960,600',
    `--user-data-dir=${profileDir}`,
    'about:blank',
  ],
  { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true },
);

const wsUrl = await new Promise((resolveWs, rejectWs) => {
  let buf = '';
  const timer = setTimeout(() => rejectWs(new Error('chrome DevTools ws timeout')), 20000);
  chrome.stderr.on('data', (chunk) => {
    buf += chunk.toString('utf8');
    const m = buf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
    if (m) {
      clearTimeout(timer);
      resolveWs(m[1]);
    }
  });
});
const devtoolsPort = new URL(wsUrl).port;

let pageTarget = null;
for (let i = 0; i < 50; i++) {
  const list = await fetch(`http://127.0.0.1:${devtoolsPort}/json/list`).then((r) => r.json());
  pageTarget = list.find((t) => t.type === 'page');
  if (pageTarget) break;
  await new Promise((r) => setTimeout(r, 100));
}

const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = rej;
});

let seq = 0;
const pending = new Map();
const exceptions = [];
const consoleErrors = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
  if (msg.id && pending.has(msg.id)) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
    else p.resolve(msg.result);
  } else if (msg.method === 'Runtime.exceptionThrown') {
    exceptions.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 600));
  } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description).join(' '));
  }
};

function send(method, params = {}) {
  const id = ++seq;
  return new Promise((resolveMsg, rejectMsg) => {
    pending.set(id, { resolve: resolveMsg, reject: rejectMsg });
    ws.send(JSON.stringify({ id, method, params }));
  });
}

async function evaluate(expression, awaitPromise = true) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
  if (r.exceptionDetails) {
    throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 800));
  }
  return r.result.value;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}
function expectedPercentFromArc(arc) {
  const u = Math.max(0, Math.min(1, Number(arc) || 0));
  return u >= 1 - 1e-9 ? 100 : Math.min(99, Math.floor(u * 100 + 1e-9));
}

let mockScriptId = null;
let rafGateScriptId = null;

async function installRafGate() {
  if (rafGateScriptId) return;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `(() => {
      const origRaf = window.requestAnimationFrame.bind(window);
      const origCancelRaf = window.cancelAnimationFrame.bind(window);
      const liveIds = new Set();
      let queued = [];
      window.__rafPaused = false;
      window.__setRafPaused = (v) => {
        window.__rafPaused = Boolean(v);
        if (window.__rafPaused) {
          for (const id of liveIds) origCancelRaf(id);
          liveIds.clear();
        } else if (queued.length) {
          const list = queued.splice(0, queued.length);
          for (const cb of list) window.requestAnimationFrame(cb);
        }
      };
      window.requestAnimationFrame = (cb) => {
        if (window.__rafPaused) {
          queued.push(cb);
          return queued.length;
        }
        const id = origRaf((ts) => {
          liveIds.delete(id);
          if (window.__rafPaused) {
            queued.push(cb);
            return;
          }
          cb(ts);
        });
        liveIds.add(id);
        return id;
      };
    })();`,
  });
  rafGateScriptId = r.identifier;
}

async function installTauriMockScript({ configuredAi = true } = {}) {
  if (mockScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: mockScriptId }).catch(() => {});
    mockScriptId = null;
  }
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const state = {
      drives: ${JSON.stringify(realDrives)},
      startCalls: 0,
      startRoots: [],
      stopCalls: 0,
      evidenceCalls: [],
      aiPrepareCalls: 0,
      aiStartCalls: 0,
      evidenceByScanId: {},
      defaultEvidence: { scanId: 1, generation: 1, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null },
      configuredAi: ${configuredAi ? 'true' : 'false'},
    };
    const winObj = {
      label: 'main',
      minimize: async () => {},
      toggleMaximize: async () => {},
      isMaximized: async () => false,
      close: async () => {},
      startDragging: async () => {},
      show: async () => {},
      center: async () => {},
      scaleFactor: async () => 1,
      setMinSize: async () => {},
      setResizable: async () => {},
      setShadow: async () => {},
      setBackgroundColor: async () => {},
    };
    window.__mockTauri = {
      state,
      setEvidenceDefault: (obj) => { state.defaultEvidence = obj; },
      setEvidenceForScan: (id, obj) => { state.evidenceByScanId[id] = obj; },
      emit: (name, payload) => {
        const arr = listeners.get(name) || [];
        for (const fn of arr) fn({ event: name, payload });
      },
    };
    window.__TAURI__ = {
      dpi: {
        LogicalSize: class { constructor(w, h) { this.width = w; this.height = h; } },
        PhysicalSize: class { constructor(w, h) { this.width = w; this.height = h; } },
        LogicalPosition: class { constructor(x, y) { this.x = x; this.y = y; } },
        PhysicalPosition: class { constructor(x, y) { this.x = x; this.y = y; } },
      },
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === 'list_drives') return state.drives;
          if (cmd === 'get_ai_config') {
            return state.configuredAi
              ? { provider: 'deepseek', model: 'deepseek-chat', baseUrl: 'https://api.deepseek.com/v1', hasApiKey: true, apiKeyLen: 24, saved: true }
              : { provider: 'deepseek', model: 'deepseek-chat', baseUrl: 'https://api.deepseek.com/v1', hasApiKey: false, apiKeyLen: 0, saved: false };
          }
          if (cmd === 'start_scan') {
            scanSeq += 1;
            state.startCalls += 1;
            const root = args.path || 'C:\\\\';
            state.startRoots.push(root);
            return { scanId: scanSeq, root };
          }
          if (cmd === 'stop_scan') {
            state.stopCalls += 1;
            return true;
          }
          if (cmd === 'get_scan_evidence_status') {
            state.evidenceCalls.push({ scanId: args.scanId, t: performance.now() });
            if (state.evidenceByScanId[args.scanId]) return state.evidenceByScanId[args.scanId];
            return { ...state.defaultEvidence, scanId: args.scanId };
          }
          if (cmd === 'ai_prepare') {
            state.aiPrepareCalls += 1;
            return { scope: { scanId: args.scanId }, configured: true, model: 'deepseek-chat', ticket: 't-1', publications: [] };
          }
          if (cmd === 'ai_start') {
            state.aiStartCalls += 1;
            return 'job-1';
          }
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
          return null;
        },
      },
      event: {
        listen: async (name, cb) => {
          if (!listeners.has(name)) listeners.set(name, []);
          listeners.get(name).push(cb);
          return () => {};
        },
      },
      window: {
        getCurrentWindow: () => winObj,
        currentMonitor: async () => ({
          name: 'MockMonitor1',
          scaleFactor: 1,
          position: { x: 0, y: 0 },
          size: { width: 1920, height: 1080 },
          workArea: { position: { x: 0, y: 0 }, size: { width: 1920, height: 1040 } },
        }),
        primaryMonitor: async () => null,
      },
      webviewWindow: {
        getCurrentWebviewWindow: () => ({ label: 'main', setBackgroundColor: async () => {} }),
      },
    };
  })();`;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: src });
  mockScriptId = r.identifier;
}

async function navigateAndReady(url) {
  await send('Page.navigate', { url });
  for (let i = 0; i < 100; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(40);
  }
  await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 40))).then(() => true)');
}

async function bootSplash(opts = {}) {
  await installTauriMockScript(opts);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate('window.__setRafPaused(true)');
  return await evaluate('window.__dashao.getState()');
}

async function tickSteps(steps, dt = 0.05) {
  return await evaluate(`(() => {
    let st = null;
    for (let i = 0; i < ${steps}; i++) st = window.__dashao.tickManual(${dt});
    return st;
  })()`);
}

const report = {
  ok: false,
  source: 'Headless Chrome CDP against dist/ with mock window.__TAURI__',
  checks: [],
};

function pass(name, detail = {}) {
  report.checks.push({ name, ok: true, detail });
  console.log('PASS:', name, JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 960, height: 600, deviceScaleFactor: 1, mobile: false });
  await installRafGate();

  // =========================================================================
  // ① MFT 三档（25% / 63% / 100% 记录）：弧 = % 偏差恒 0，容量满时总进度 = 90%
  // =========================================================================
  await bootSplash();
  const mftResults = [];
  for (const pct of [25, 63, 100]) {
    await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${pct * 1000}, mftTotal: 100000, visited: ${pct * 1000} })`);
    let maxDelta = 0;
    for (let k = 0; k < 50; k++) {
      const s = await tickSteps(1, 1 / 60);
      if (s.startup && s.startup.badgeAlpha > 0.005) {
        const d = Math.abs(s.startup.percent - expectedPercentFromArc(s.startup.arc));
        if (d > maxDelta) maxDelta = d;
      }
    }
    const s = await evaluate('window.__dashao.getState()');
    const expectedArcPct = Number((pct * 0.90).toFixed(2));
    const arcPct = Number((s.startup.arc * 100).toFixed(2));
    assert(maxDelta === 0, `MFT ${pct}% arc vs text delta must be 0, got ${maxDelta}`);
    assert(Math.abs(arcPct - expectedArcPct) <= 0.35, `MFT ${pct}% expected arcPct=${expectedArcPct}, got ${arcPct}`);
    assert(s.startup.percent < 100, `MFT ${pct}% must never reach 100% before ready`);
    mftResults.push({ mftPct: pct, expectedArcPct, arcPct, percent: s.startup.percent, maxDelta });
  }
  const fullRecord = mftResults.find((x) => x.mftPct === 100);
  assert(fullRecord.percent === 90 && Math.abs(fullRecord.arcPct - 90) <= 0.1, `MFT 100% record must map to 90% total: ${JSON.stringify(fullRecord)}`);
  pass('① MFT 三档（25%/63%/100% 记录）弧=% 偏差 0 且容量满时总进度=90%', { mftResults });

  // =========================================================================
  // ② pending 期间从 90% 限速爬向 99% 不到 100，ready 补满 100 同帧进 morph + 快照秒回预算不破
  // =========================================================================
  // 紧接 ① 的 100% MFT 状态发送 scan-complete（证据仍 pending）
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  const s2AtComplete = await tickSteps(1, 1 / 60);
  assert(s2AtComplete.stage === 'splash' && s2AtComplete.startup.phase === 'preparing', `expected preparing phase after 90% MFT complete, got ${JSON.stringify(s2AtComplete.startup)}`);

  const creepSamples = [];
  let creepMaxDelta = 0;
  let creepEver100 = false;
  let prevArc = s2AtComplete.startup.arc;
  for (const waitSteps of [60, 120, 180, 150]) { // +1s, +3s, +6s, +8.5s total
    for (let k = 0; k < waitSteps; k++) {
      const s = await tickSteps(1, 1 / 60);
      assert(s.stage === 'splash' && s.startup.phase === 'preparing', `must stay in preparing while pending`);
      const d = Math.abs(s.startup.percent - expectedPercentFromArc(s.startup.arc));
      if (d > creepMaxDelta) creepMaxDelta = d;
      if (s.startup.percent >= 100 || s.startup.arc >= 1 - 1e-6) creepEver100 = true;
      assert(s.startup.arc >= prevArc - 1e-6, `creep must be monotonic`);
      prevArc = s.startup.arc;
    }
    const cur = await evaluate('window.__dashao.getState()');
    creepSamples.push({
      waitElapsed: Number(cur.startup.evidenceWaitElapsed.toFixed(2)),
      arcPct: Number((cur.startup.arc * 100).toFixed(2)),
      percent: cur.startup.percent,
    });
  }
  assert(creepMaxDelta === 0, `preparing creep arc vs text delta must be 0, got ${creepMaxDelta}`);
  assert(!creepEver100, `preparing creep must NEVER reach 100%`);
  assert(creepSamples[0].arcPct > 90.5 && creepSamples[creepSamples.length - 1].arcPct > creepSamples[0].arcPct && creepSamples[creepSamples.length - 1].arcPct <= 99.0,
    `creep must smoothly climb 90→<99: ${JSON.stringify(creepSamples)}`);

  // 同轮 ready 到达 → 短时间内补满 100% 同帧进 morph
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
  let s2Morph = null;
  let readyCatchupTicks = 0;
  for (let i = 0; i < 60; i++) {
    const s = await tickSteps(1, 1 / 60);
    readyCatchupTicks += 1;
    if (s.stage === 'morph') {
      s2Morph = s;
      break;
    }
    assert(Math.abs(s.startup.percent - expectedPercentFromArc(s.startup.arc)) === 0, `ready catchup delta must be 0`);
  }
  assert(s2Morph && s2Morph.startup.arc === 1 && s2Morph.startup.percent === 100, `ready catchup must hit 100% on exact morph frame: ${JSON.stringify(s2Morph?.startup)}`);

  // 快照秒回（0.05s complete + ready）预算校验（用户拍板预算 B：minAnimDuration=1.0s / fastAnimTarget=1.45s，允许一帧误差）
  await bootSplash();
  await tickSteps(3, 1 / 60); // 0.05s
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, source: '快照复用', sourceKind: 'Snapshot', elapsedMs: 6 })})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
  let snapMorph = null;
  let snapMaxDelta = 0;
  for (let i = 0; i < 120; i++) {
    const s = await tickSteps(1, 1 / 60);
    if (s.stage === 'morph') { snapMorph = s; break; }
    if (s.startup) {
      const d = Math.abs(s.startup.percent - expectedPercentFromArc(s.startup.arc));
      if (d > snapMaxDelta) snapMaxDelta = d;
    }
  }
  assert(snapMorph && snapMorph.startup.age >= 1.0 - 1e-9 && Math.abs(snapMorph.startup.age - 1.45) <= 1 / 60 + 1e-9 && snapMorph.startup.arc === 1 && snapMorph.startup.percent === 100 && snapMaxDelta === 0,
    `snapshot fast return budget broken: ${JSON.stringify({ age: snapMorph?.startup?.age, arc: snapMorph?.startup?.arc, percent: snapMorph?.startup?.percent, snapMaxDelta })}`);
  pass('② pending 限速爬向 99 不到 100、ready 补满 100 同帧进 morph、快照秒回预算不破', {
    creepSamples,
    readyCatchupSec: Number((readyCatchupTicks / 60).toFixed(2)),
    snapshotMorphAge: Number(snapMorph.startup.age.toFixed(3)),
  });

  // =========================================================================
  // ③ indeterminate 全程零假 %（扫描期 + preparing 整理期均零假 %，弧线同受 0–90–99 约束）
  // =========================================================================
  await bootSplash();
  let indetScanFakeFrames = 0;
  let indetScanMaxArc = 0;
  let indetCaptionPct = false;
  for (let i = 0; i < 192; i++) { // 3.2s 无分母目录扫描
    if (i % 12 === 0) {
      await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'measuring', source: '目录扫描', visited: ${(i + 1) * 320}, mftDone: 0, mftTotal: 0 })`);
    }
    const s = await tickSteps(1, 1 / 60);
    if (s.startup.badgeAlpha > 0.005) indetScanFakeFrames += 1;
    if (s.startup.arc > indetScanMaxArc) indetScanMaxArc = s.startup.arc;
    const capText = `${s.startup.caption?.line1 || ''} ${s.startup.caption?.line2 || ''}`;
    if (capText.includes('%')) indetCaptionPct = true;
  }
  assert(indetScanFakeFrames === 0, `indeterminate scanning showed fake % for ${indetScanFakeFrames} frames`);
  assert(indetScanMaxArc <= 0.90 + 1e-4, `indeterminate scanning arc must stay <= 0.90, got ${indetScanMaxArc}`);
  assert(!indetCaptionPct, `indeterminate caption must not contain %`);

  // 容量完成但证据 pending → 补至 90% 后进 preparing 爬向 99%，仍零假 %
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, source: '目录扫描', sourceKind: 'Directory', elapsedMs: 3200 })})`);
  let indetPrepFakeFrames = 0;
  let indetPrepArcs = [];
  for (let i = 0; i < 180; i++) { // +3.0s
    const s = await tickSteps(1, 1 / 60);
    assert(s.stage === 'splash', `indeterminate pending must stay in splash`);
    if (s.startup.badgeAlpha > 0.005) indetPrepFakeFrames += 1;
    if (i === 20 || i === 179) indetPrepArcs.push(Number((s.startup.arc * 100).toFixed(2)));
    assert(s.startup.arc <= 0.99 + 1e-4 && s.startup.arc < 1 - 1e-6, `indeterminate preparing arc must stay <=99%`);
  }
  assert(indetPrepFakeFrames === 0, `indeterminate preparing showed fake % for ${indetPrepFakeFrames} frames`);
  assert(indetPrepArcs[1] > indetPrepArcs[0] && indetPrepArcs[1] <= 99.0, `indeterminate preparing arc must climb 90→<99: ${JSON.stringify(indetPrepArcs)}`);

  // 同轮 ready 到达 → 补满 100% 同帧进 morph
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
  let indetMorph = null;
  for (let i = 0; i < 60; i++) {
    const s = await tickSteps(1, 1 / 60);
    assert(s.startup.badgeAlpha === 0, 'indeterminate ready must keep the badge hidden');
    if (s.stage === 'morph') { indetMorph = s; break; }
  }
  assert(indetMorph && indetMorph.startup.arc === 1 && indetMorph.startup.percent === 100, `indeterminate ready must reach 100% on morph`);
  pass('③ indeterminate 扫描、整理与 ready 期全程零假 %，弧线严格遵守 0–90–99–100', {
    scanMaxArcPct: Number((indetScanMaxArc * 100).toFixed(2)),
    prepArcsPct: indetPrepArcs,
    scanFakeFrames: indetScanFakeFrames,
    prepFakeFrames: indetPrepFakeFrames,
  });

  // =========================================================================
  // ④ failed(missing_index) 自动补扫恰好一次，补扫 ready → 正常落定
  // =========================================================================
  await bootSplash();
  await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 100000, mftTotal: 100000, visited: 100000 })`);
  await tickSteps(30, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await tickSteps(10, 1 / 60);
  // 首轮证据失败（missing_index）→ 自动触发补扫一次（scanId=2）
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
  await sleep(60);
  const s4Rebuild = await evaluate(`({
    state: window.__dashao.getState(),
    mock: { startCalls: window.__mockTauri.state.startCalls, startRoots: window.__mockTauri.state.startRoots },
    stopStatus: document.getElementById('scan-stop-status')?.textContent || '',
    stopHidden: document.getElementById('scan-stop-bar')?.hidden,
  })`);
  assert(s4Rebuild.mock.startCalls === 2, `expected exactly 1 auto-rebuild start_scan (total 2), got ${s4Rebuild.mock.startCalls}`);
  assert(s4Rebuild.state.stage === 'splash' && s4Rebuild.state.startup.isAutoRebuild === true, `expected splash in auto-rebuild mode`);
  assert(s4Rebuild.state.startup.arc < 0.05, `auto-rebuild must reset progress to 0, got ${s4Rebuild.state.startup.arc}`);
  assert(s4Rebuild.state.scan.autoRebuild.attempted === true && s4Rebuild.state.scan.autoRebuild.active === true && s4Rebuild.state.scan.autoRebuild.count === 1,
    `autoRebuild state mismatch: ${JSON.stringify(s4Rebuild.state.scan.autoRebuild)}`);
  assert(s4Rebuild.stopHidden === false && s4Rebuild.stopStatus.length > 0 && !s4Rebuild.stopStatus.includes('补建索引'),
    `auto-rebuild stop bar copy invalid: ${JSON.stringify({ stopHidden: s4Rebuild.stopHidden, stopStatus: s4Rebuild.stopStatus })}`);
  const s4CapText = `${s4Rebuild.state.startup.caption?.line1 || ''} ${s4Rebuild.state.startup.caption?.line2 || ''}`;
  assert(!s4CapText.includes('补建索引') && s4CapText.includes('我再理一遍'), `auto-rebuild caption must use human copy without 补建索引: ${s4CapText}`);

  // 第 2 轮补扫完成 + 同轮 ready → 正常落定首页 scanComplete
  await tickSteps(3, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, scanId: 2 })})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 2, generation: 2, root: 'C:\\\\', evidenceReady: true })`);
  let s4Home = null;
  for (let i = 0; i < 200; i++) {
    const s = await tickSteps(1, 0.05);
    if (s.stage === 'home') { s4Home = s; break; }
  }
  const s4FinalStartCalls = await evaluate('window.__mockTauri.state.startCalls');
  assert(s4Home && s4Home.stage === 'home' && s4Home.scan.evidenceReady === true && s4Home.bubble?.kind === 'scanComplete',
    `auto-rebuild ready must land on normal scanComplete: ${JSON.stringify({ stage: s4Home?.stage, bubble: s4Home?.bubble, ev: s4Home?.scan?.evidence })}`);
  assert(s4FinalStartCalls === 2, `must have called start_scan exactly twice, got ${s4FinalStartCalls}`);
  pass('④ failed(missing_index) 自动补扫恰好一次，补扫 ready → 正常落定', {
    startCalls: s4FinalStartCalls,
    rebuildCaption: s4Rebuild.state.startup.caption?.line1,
    stopStatus: s4Rebuild.stopStatus,
    finalBubble: s4Home.bubble.kind,
  });

  // =========================================================================
  // ⑤ failed(truncated) 零自动补扫、直达只读容量终态且点 AI 零请求
  // =========================================================================
  await bootSplash({ configuredAi: true });
  await tickSteps(3, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE_TRUNCATED)})`);
  await tickSteps(10, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'truncated' })`);
  await sleep(60);
  let s5Home = await evaluate('window.__dashao.getState()');
  assert(s5Home.stage === 'morph', `truncated must immediately exit to morph without auto-rebuild, got ${s5Home.stage}`);
  for (let i = 0; i < 40 && s5Home.stage !== 'home'; i++) {
    s5Home = await tickSteps(1, 0.05);
  }
  const s5BeforeClick = await evaluate('({ startCalls: window.__mockTauri.state.startCalls, aiPrepare: window.__mockTauri.state.aiPrepareCalls, aiStart: window.__mockTauri.state.aiStartCalls })');
  assert(s5BeforeClick.startCalls === 1, `truncated must NOT trigger auto-rebuild, got startCalls=${s5BeforeClick.startCalls}`);
  assert(s5Home.scan.autoRebuild.count === 0 && s5Home.scan.autoRebuild.attempted === false, `truncated must leave autoRebuild untouched: ${JSON.stringify(s5Home.scan.autoRebuild)}`);
  assert(s5Home.arcs.length === 5 && s5Home.arcs.reduce((sum, a) => sum + a.bytes, 0) === FIXTURE_TRUNCATED.totalBytes,
    `read-only terminal must preserve full 5-category ring (not empty track!): ${JSON.stringify(s5Home.arcs)}`);
  assert(s5Home.center && s5Home.center[0]?.B === '0.6' && s5Home.center[0]?.U === 'GB',
    `read-only terminal must preserve total capacity readout: ${JSON.stringify(s5Home.center)}`);
  assert(s5Home.bubble && s5Home.bubble.kind === 'evidenceFailed', `expected evidenceFailed bubble, got ${JSON.stringify(s5Home.bubble)}`);
  const s5AllCopy = `${s5Home.bubble.lines.join(' ')} ${s5Home.topbar?.warn?.text || ''}`;
  assert(!s5AllCopy.includes('补建索引'), `read-only terminal must NEVER contain 补建索引: ${s5AllCopy}`);
  assert(s5Home.bubble.lines.some((l) => l.includes('750,000') && l.includes('数字可能不全')),
    `incomplete/skipped payload must show visited + 数字可能不全 sub-line: ${JSON.stringify(s5Home.bubble.lines)}`);
  assert(s5Home.topbar?.warn?.visible && s5Home.topbar.warn.text.includes('12'),
    `warn row must stay consistent with skipped>0: ${JSON.stringify(s5Home.topbar?.warn)}`);
  const s5RescanBtn = s5Home.bubble.buttons.find((b) => b.key === 'rescan');
  const s5AiBtn = s5Home.bubble.buttons.find((b) => b.key === 'start');
  assert(s5RescanBtn && !s5RescanBtn.disabled && s5RescanBtn.label === '重新扫描', `rescan button missing/disabled: ${JSON.stringify(s5Home.bubble.buttons)}`);
  assert(s5AiBtn && s5AiBtn.disabled === true && s5AiBtn.label === '开始 AI 分析', `AI button must be locked/disabled: ${JSON.stringify(s5Home.bubble.buttons)}`);

  // 点击锁死的「开始 AI 分析」按钮 + 调用 action('start') → 零 ai_prepare / 零 ai_start，且弹出短句人话提示
  const aiCx = s5AiBtn.r.x + s5AiBtn.r.w / 2;
  const aiCy = s5AiBtn.r.y + s5AiBtn.r.h / 2;
  await evaluate(`window.__dashao.clickLogical(${aiCx}, ${aiCy})`);
  await evaluate(`window.__dashao.action('start')`);
  await sleep(60);
  const s5AfterClick = await evaluate(`({
    aiPrepare: window.__mockTauri.state.aiPrepareCalls,
    aiStart: window.__mockTauri.state.aiStartCalls,
    noticeText: document.getElementById('ai-notice')?.textContent || '',
    noticeHidden: document.getElementById('ai-notice')?.hidden,
  })`);
  assert(s5AfterClick.aiPrepare === 0 && s5AfterClick.aiStart === 0, `locked AI click must trigger ZERO prepare/model calls: ${JSON.stringify(s5AfterClick)}`);
  assert(!s5AfterClick.noticeHidden && s5AfterClick.noticeText.includes('AI 分析暂时帮不了你') && !s5AfterClick.noticeText.includes('补建索引'),
    `locked AI click must show short human notice: ${JSON.stringify(s5AfterClick)}`);
  pass('⑤ failed(truncated) 零自动补扫、直达只读容量终态且点 AI 零请求', {
    startCalls: s5BeforeClick.startCalls,
    arcsCount: s5Home.arcs.length,
    center: s5Home.center[0],
    bubbleLines: s5Home.bubble.lines,
    warnText: s5Home.topbar.warn.text,
    noticeText: s5AfterClick.noticeText,
    aiPrepareCalls: s5AfterClick.aiPrepare,
    aiStartCalls: s5AfterClick.aiStart,
  });

  // =========================================================================
  // ⑥ 自动补扫再 failed → 只读终态（不循环），手动「重新扫描」开启新一轮（再获一次自动机会）
  // =========================================================================
  await bootSplash({ configuredAi: true });
  await tickSteps(3, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await tickSteps(5, 1 / 60);
  // 第 1 轮 failed(missing_index) → 自动补扫第 2 轮（scanId=2）
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
  await sleep(60);
  // 第 2 轮补扫完成并再次 failed(missing_index) → 不得循环，直接进首页只读容量终态
  await tickSteps(3, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, scanId: 2 })})`);
  await tickSteps(5, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 2, generation: 2, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
  await sleep(60);
  let s6Home = await evaluate('window.__dashao.getState()');
  assert(s6Home.stage === 'morph', `second failure must exit via morph (no infinite loop), got ${s6Home.stage}`);
  for (let i = 0; i < 40 && s6Home.stage !== 'home'; i++) {
    s6Home = await tickSteps(1, 0.05);
  }
  const s6CallsAfterFail = await evaluate('window.__mockTauri.state.startCalls');
  assert(s6CallsAfterFail === 2, `must NOT loop after auto-rebuild fails: expected startCalls=2, got ${s6CallsAfterFail}`);
  assert(s6Home.bubble?.kind === 'evidenceFailed' && s6Home.arcs.length === 5 && s6Home.scan.autoRebuild.attempted === true && s6Home.scan.autoRebuild.count === 1,
    `must land on read-only terminal with attempted=true: ${JSON.stringify({ bubble: s6Home.bubble, ar: s6Home.scan.autoRebuild })}`);
  const roundBeforeManual = s6Home.scan.autoRebuild.roundSeq;

  // 手动点击气泡里的「重新扫描」→ 开启全新一轮（scanId=3, roundSeq++, attempted=false）
  const s6RescanBtn = s6Home.bubble.buttons.find((b) => b.key === 'rescan');
  await evaluate(`window.__dashao.clickLogical(${s6RescanBtn.r.x + s6RescanBtn.r.w / 2}, ${s6RescanBtn.r.y + s6RescanBtn.r.h / 2})`);
  await sleep(60);
  const s6Manual = await evaluate('window.__dashao.getState()');
  const s6CallsAfterManual = await evaluate('window.__mockTauri.state.startCalls');
  assert(s6CallsAfterManual === 3, `manual rescan must trigger start_scan #3, got ${s6CallsAfterManual}`);
  assert(s6Manual.scan.status === 'scanning' && s6Manual.scan.autoRebuild.roundSeq === roundBeforeManual + 1 && s6Manual.scan.autoRebuild.attempted === false,
    `manual rescan must open fresh round with attempted=false: ${JSON.stringify(s6Manual.scan.autoRebuild)}`);

  // 验证全新一轮确实重新获得一次自动补扫机会：scanId=3 再次 failed(missing_index) → 自动补扫 scanId=4 → scanId=4 ready → scanComplete
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, scanId: 3 })})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 3, generation: 3, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
  await sleep(60);
  const s6SecondAuto = await evaluate('({ state: window.__dashao.getState(), startCalls: window.__mockTauri.state.startCalls })');
  assert(s6SecondAuto.startCalls === 4 && s6SecondAuto.state.scan.autoRebuild.attempted === true && s6SecondAuto.state.scan.autoRebuild.active === true && s6SecondAuto.state.scan.autoRebuild.count === 2,
    `fresh manual round must grant one new auto-rebuild chance: ${JSON.stringify({ startCalls: s6SecondAuto.startCalls, ar: s6SecondAuto.state.scan.autoRebuild })}`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, scanId: 4 })})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 4, generation: 4, root: 'C:\\\\', evidenceReady: true })`);
  const s6Recovered = await tickSteps(2, 0.05);
  assert(s6Recovered.scan.evidenceReady === true && s6Recovered.bubble?.kind === 'scanComplete',
    `second auto-rebuild ready must recover normal scanComplete: ${JSON.stringify(s6Recovered.bubble)}`);
  pass('⑥ 自动补扫再 failed → 只读终态不循环，手动重新扫描开启新一轮且再获一次自动机会', {
    startCallsAfterFail: s6CallsAfterFail,
    startCallsAfterManual: s6CallsAfterManual,
    startCallsAfterFreshAuto: s6SecondAuto.startCalls,
    finalBubble: s6Recovered.bubble.kind,
  });

  // =========================================================================
  // ⑦ 停止自动补扫走既有 stopped 出口
  // =========================================================================
  await bootSplash();
  await tickSteps(3, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await tickSteps(5, 1 / 60);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
  await sleep(60);
  const s7BeforeStop = await evaluate(`({
    state: window.__dashao.getState(),
    stopHidden: document.getElementById('scan-stop-bar')?.hidden,
    stopDisplay: getComputedStyle(document.getElementById('scan-stop-bar')).display,
    stopStatus: document.getElementById('scan-stop-status')?.textContent || '',
  })`);
  assert(!s7BeforeStop.stopHidden && s7BeforeStop.stopDisplay !== 'none' && !s7BeforeStop.stopStatus.includes('补建索引'),
    `auto-rebuild stop bar must be visible with human copy: ${JSON.stringify({ hidden: s7BeforeStop.stopHidden, display: s7BeforeStop.stopDisplay, status: s7BeforeStop.stopStatus })}`);

  // 点击底部停止按钮 → 触发 stop_scan → 收到 scan-cancelled → 立即走既有 stopped 出口
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  await sleep(40);
  const s7StopCalls = await evaluate('window.__mockTauri.state.stopCalls');
  assert(s7StopCalls === 1, `clicking stop during auto-rebuild must call stop_scan, got ${s7StopCalls}`);
  await evaluate(`window.__mockTauri.emit('scan-cancelled', { scanId: 2, root: 'C:\\\\', visited: 1200, bytesSoFar: 0, categories: [], children: [] })`);
  let s7Morph = await evaluate('window.__dashao.getState()');
  assert(s7Morph.stage === 'morph' && s7Morph.startup.terminal === 'stopped', `stopping auto-rebuild must enter morph with terminal=stopped: ${JSON.stringify(s7Morph.startup)}`);
  let s7Home = s7Morph;
  for (let i = 0; i < 40 && s7Home.stage !== 'home'; i++) {
    s7Home = await tickSteps(1, 0.05);
  }
  assert(s7Home.stage === 'home' && s7Home.scan.status === 'stopped' && s7Home.bubble?.kind === 'rescanStopped' && s7Home.scan.autoRebuild.active === false,
    `stopping auto-rebuild must land on rescanStopped: ${JSON.stringify({ stage: s7Home.stage, status: s7Home.scan.status, bubble: s7Home.bubble, ar: s7Home.scan.autoRebuild })}`);
  assert(s7Home.evidencePolling.active === false, `polling must be inactive after stopping auto-rebuild`);
  pass('⑦ 停止自动补扫走既有 stopped 出口（底部活人话停止有效、停靠 rescanStopped）', {
    stopStatus: s7BeforeStop.stopStatus,
    stopCalls: s7StopCalls,
    finalBubble: s7Home.bubble.kind,
  });

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `Console errors: ${consoleErrors.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'evidence-tail-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(300);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
