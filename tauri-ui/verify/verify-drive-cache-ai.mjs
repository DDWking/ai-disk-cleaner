// 真实端棒 3b 专项离线验收脚本：
// 覆盖「切 C→D 扫完→缓存切回 C（零 start_scan）→点开始 AI→ai_prepare 收到 C 的旧 scanId 并拿到票据进入 confirm」
// 以及「再缓存切回 D 同样可进 confirm」「后端换卷 stamp 不符拒券并淘汰单槽」两条接线场景。
// mock 后端严格按 ScanManager 多槽契约（按 root+volumeSerial 建槽、上限 4 槽 LRU、前台单票据/单任务、stop 仅作废命中槽）实现。

import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const rawDrivesFixture = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const GIB = 1073741824;

const BASE_DRIVES = rawDrivesFixture.map((d, idx) => ({
  ...d,
  volumeSerial: idx === 0 ? '1111AAAA' : '2222BBBB',
}));

const FIXTURE_C = {
  root: 'C:\\',
  totalBytes: Math.round(284.5 * GIB),
  visited: 184260,
  incomplete: false,
  unreadable: 0,
  skipped: 0,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 140,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 1420,
  fallback: null,
  categories: [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(48.2 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(102.4 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(42.6 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(68.9 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(22.4 * GIB) },
  ],
  children: [],
};

const FIXTURE_D = {
  root: 'D:\\',
  totalBytes: Math.round(412.6 * GIB),
  visited: 384200,
  incomplete: false,
  unreadable: 0,
  skipped: 0,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 210,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 3200,
  fallback: null,
  categories: [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(32.4 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(168.2 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(18.0 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(142.8 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(51.2 * GIB) },
  ],
  children: [],
};

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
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
  let p = decodeURIComponent(url.pathname);
  if (p.endsWith('/')) p += 'index.html';
  const full = normalize(join(distRoot, p));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'drive-cache-ai-verify-'));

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
    '--window-size=1280,800',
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
ws.onclose = (ev) => {
  for (const [, p] of pending) p.reject(new Error(`CDP ws closed (code=${ev.code} reason=${ev.reason || ''})`));
  pending.clear();
};
ws.onerror = (err) => {
  for (const [, p] of pending) p.reject(new Error(`CDP ws error: ${err?.message || err}`));
  pending.clear();
};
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
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description ?? '').join(' '));
  }
};

const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = ++seq;
    pending.set(id, { resolve: res, reject: rej });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 1000));
  return r.result.value;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}

async function installSlotAwareMockTauri({ drives = BASE_DRIVES, autoCompleteRoots = {} }) {
  const script = `(() => {
    const MAX_SLOTS = 4;
    const listeners = new Map();
    const drives = ${JSON.stringify(drives)};
    const autoMap = ${JSON.stringify(autoCompleteRoots)};
    const stampByRoot = {};
    for (const d of drives) {
      stampByRoot[String(d.root).toUpperCase()] = d.volumeSerial || 'DEFAULT';
    }

    const norm = (r) => String(r || '').trim().replace(/\\//g, '\\\\').toUpperCase();
    let scanSeq = 0;
    let generation = 0;
    let useClock = 0;
    let activeScan = null;
    let foregroundScanId = 0;
    let prepared = null; // { ticket, scanId }
    let ticketSeq = 0;
    let jobGen = 0;
    let jobEventSeq = 0;
    let activeJob = null; // { jobId, scanId, generation, lastEvent }
    const slots = []; // [{ scanId, rootKey, rootDisplay, stamp, generation, stopped, ready, lastUsed }]

    const startCalls = [];
    const prepareCalls = [];
    const startJobCalls = [];
    const evidenceCalls = [];

    const emit = (name, payload) => {
      const list = listeners.get(name) || [];
      for (const fn of list) fn({ event: name, payload });
    };

    const evictSlotIndex = (idx) => {
      const [s] = slots.splice(idx, 1);
      if (!s) return;
      s.stopped = true;
      if (foregroundScanId === s.scanId) {
        prepared = null;
        activeJob = null;
        foregroundScanId = 0;
        generation += 1;
      }
    };

    const evictForRoot = (rootKey) => {
      for (let i = slots.length - 1; i >= 0; i--) {
        if (slots[i].rootKey === rootKey) evictSlotIndex(i);
      }
    };

    const registerSlot = (scanId, rootDisplay, ready = true) => {
      const rootKey = norm(rootDisplay);
      evictForRoot(rootKey);
      const slot = {
        scanId,
        rootKey,
        rootDisplay,
        stamp: stampByRoot[rootKey] || 'DEFAULT',
        generation,
        stopped: false,
        ready,
        lastUsed: ++useClock,
      };
      slots.push(slot);
      foregroundScanId = scanId;
      while (slots.length > MAX_SLOTS) {
        let victimIdx = -1;
        for (let i = 0; i < slots.length; i++) {
          if (slots[i].scanId === foregroundScanId) continue;
          if (victimIdx < 0 || slots[i].lastUsed < slots[victimIdx].lastUsed) victimIdx = i;
        }
        if (victimIdx < 0) victimIdx = 0;
        evictSlotIndex(victimIdx);
      }
      return slot;
    };

    const emitAiJob = (type, checked = 30) => {
      if (!activeJob) return null;
      jobEventSeq += 1;
      const ev = {
        scanId: activeJob.scanId,
        jobId: activeJob.jobId,
        generation: activeJob.generation,
        seq: jobEventSeq,
        type,
        payload: {
          total: 60,
          checked,
          cached: 0,
          failed: 0,
          checking: type === 'running' ? 2 : 0,
          notStarted: Math.max(0, 60 - checked),
          saved: checked,
          percent: Math.min(95, Math.round((checked / 60) * 100)),
          requests: 1,
          reportedRequests: 1,
          totalTokens: 420,
          promptTokens: 260,
          completionTokens: 160,
          gaps: [],
        },
      };
      activeJob.lastEvent = ev;
      emit('ai-analysis-event', ev);
      return ev;
    };

    window.__SLOT_MOCK__ = {
      startCalls,
      prepareCalls,
      startJobCalls,
      evidenceCalls,
      getScanSeq: () => scanSeq,
      getState: () => ({
        foregroundScanId,
        generation,
        prepared,
        slotScanIds: slots.map((s) => ({ scanId: s.scanId, rootKey: s.rootKey, ready: s.ready })),
      }),
      clearAutoMap: () => { for (const k of Object.keys(autoMap)) delete autoMap[k]; },
      setBackendStamp: (root, nextStamp) => { stampByRoot[norm(root)] = nextStamp; },
      completeScan: (scanId, rec, ready = true) => {
        if (!activeScan || activeScan.scanId !== scanId) return;
        activeScan.running = false;
        const slot = registerSlot(scanId, rec.root, ready);
        emit('scan-complete', { ...rec, scanId });
        emit('scan-enhanced', { scanId, generation: slot.generation, root: rec.root, evidenceReady: ready });
      },
    };

    const origRaf = window.requestAnimationFrame.bind(window);
    let queued = [];
    window.__rafPaused = false;
    window.__setRafPaused = (v) => {
      window.__rafPaused = Boolean(v);
      if (!window.__rafPaused && queued.length) {
        const list = queued.splice(0, queued.length);
        for (const cb of list) origRaf(cb);
      }
    };
    window.requestAnimationFrame = (cb) => {
      if (window.__rafPaused) {
        queued.push(cb);
        return queued.length;
      }
      return origRaf(cb);
    };

    const winState = { maximized: false };
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === 'list_drives') return drives.map((d) => ({ ...d }));
          if (cmd === 'get_ai_config') {
            return {
              provider: 'deepseek',
              model: 'deepseek-chat',
              baseUrl: 'https://example.invalid/v1',
              hasApiKey: true,
              apiKeyLen: 16,
              saved: true,
              configured: true,
            };
          }
          if (cmd === 'start_scan') {
            const root = args.path || drives[0].root;
            const rootKey = norm(root);
            scanSeq += 1;
            const id = scanSeq;
            generation += 1;
            prepared = null;
            activeJob = null;
            evictForRoot(rootKey);
            activeScan = { scanId: id, root, rootKey, running: true, generation };
            foregroundScanId = id;
            startCalls.push({ scanId: id, root });
            if (autoMap[rootKey]) {
              const rec = autoMap[rootKey];
              queueMicrotask(() => {
                if (activeScan && activeScan.scanId === id && activeScan.running) {
                  window.__SLOT_MOCK__.completeScan(id, { ...rec, root }, true);
                }
              });
            }
            return { scanId: id, root };
          }
          if (cmd === 'stop_scan') {
            const targetId = activeScan && activeScan.running ? activeScan.scanId : foregroundScanId;
            const idx = slots.findIndex((s) => s.scanId === targetId);
            if (idx >= 0) evictSlotIndex(idx);
            if (activeScan && activeScan.scanId === targetId && activeScan.running) {
              activeScan.running = false;
              const prev = activeScan;
              queueMicrotask(() => {
                emit('scan-cancelled', {
                  scanId: prev.scanId, root: prev.root,
                  doneChildren: 0, totalChildren: 0, visited: 0, bytesSoFar: 0, unreadable: 0, categories: [], children: [],
                });
              });
              return true;
            }
            return false;
          }
          if (cmd === 'get_scan_evidence_status') {
            evidenceCalls.push({ scanId: args.scanId });
            const idx = slots.findIndex((s) => s.scanId === args.scanId);
            if (idx >= 0) {
              const s = slots[idx];
              if (s.stopped || stampByRoot[s.rootKey] !== s.stamp) {
                evictSlotIndex(idx);
                return { scanId: args.scanId, generation: s.generation, root: s.rootDisplay, status: 'failed', evidenceReady: false, reason: 'cancelled_or_invalidated' };
              }
              return { scanId: args.scanId, generation: s.generation, root: s.rootDisplay, status: s.ready ? 'ready' : 'failed', evidenceReady: s.ready, reason: s.ready ? null : 'missing_index' };
            }
            if (activeScan && activeScan.scanId === args.scanId && activeScan.running) {
              return { scanId: args.scanId, generation: activeScan.generation, root: activeScan.root, status: 'pending', evidenceReady: false, reason: null };
            }
            return { scanId: args.scanId, generation: 0, root: '', status: 'failed', evidenceReady: false, reason: 'cancelled_or_invalidated' };
          }
          if (cmd === 'ai_prepare') {
            const reqId = Number(args.scanId);
            const idx = slots.findIndex((s) => s.scanId === reqId);
            if (idx < 0) {
              prepareCalls.push({ scanId: reqId, ok: false, error: '本次扫描已失效' });
              throw '本次扫描已失效';
            }
            const slot = slots[idx];
            if (slot.stopped || stampByRoot[slot.rootKey] !== slot.stamp) {
              evictSlotIndex(idx);
              prepareCalls.push({ scanId: reqId, ok: false, error: '扫描根或保护范围已变化，请重新扫描' });
              throw '扫描根或保护范围已变化，请重新扫描';
            }
            slot.lastUsed = ++useClock;
            if (foregroundScanId !== reqId) {
              activeJob = null;
              prepared = null;
              generation += 1;
              foregroundScanId = reqId;
            }
            const ticket = 'slot-ticket-' + (++ticketSeq) + '-scan-' + reqId;
            prepared = { ticket, scanId: reqId };
            prepareCalls.push({ scanId: reqId, ok: true, ticket, foregroundScanId, generation });
            return {
              configured: true,
              provider: '离线服务',
              model: 'deepseek-chat',
              scope: {
                scanId: slot.scanId,
                generation: slot.generation,
                total: 60,
                byBucket: { cache: 12, app: 18, sys: 6, data: 16, other: 8 },
              },
              evidenceReady: true,
              ticket,
              evidenceTypes: ['请求内编号', '过滤后目录名'],
              scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
              exclusions: { missingOrLink: 0 },
              recovery: null,
              publications: [],
            };
          }
          if (cmd === 'ai_start') {
            if (!prepared || prepared.ticket !== args.ticket || foregroundScanId !== prepared.scanId) {
              startJobCalls.push({ ticket: args.ticket, ok: false });
              throw '确认票据不匹配或已失效';
            }
            const consumed = prepared;
            prepared = null;
            jobGen += 1;
            jobEventSeq = 0;
            activeJob = { jobId: 'job-' + jobGen + '-scan-' + consumed.scanId, scanId: consumed.scanId, generation: jobGen, lastEvent: null };
            startJobCalls.push({ ticket: args.ticket, scanId: consumed.scanId, jobId: activeJob.jobId, ok: true });
            emitAiJob('running', 24);
            return activeJob.jobId;
          }
          if (cmd === 'ai_snapshot') {
            if (!activeJob || activeJob.jobId !== args.jobId) throw '任务不存在或已切换';
            return activeJob.lastEvent;
          }
          if (cmd === 'ai_cancel') {
            if (!activeJob || activeJob.jobId !== args.jobId) throw '任务不存在或已切换';
            emitAiJob('cancelled', 24);
            activeJob = null;
            return null;
          }
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
          if (cmd === 'plugin:window|is_maximized') return winState.maximized;
          if (cmd === 'plugin:window|toggle_maximize') { winState.maximized = !winState.maximized; return null; }
          if (cmd === 'plugin:window|scale_factor') return 1;
          if (cmd === 'plugin:window|current_monitor' || cmd === 'plugin:window|primary_monitor') {
            return { name: 'Mock', position: { x: 0, y: 0 }, size: { width: 1920, height: 1080 }, scaleFactor: 1 };
          }
          return null;
        },
      },
      event: {
        listen: async (name, cb) => {
          if (!listeners.has(name)) listeners.set(name, []);
          listeners.get(name).push(cb);
          return () => {
            const arr = listeners.get(name);
            if (!arr) return;
            const idx = arr.indexOf(cb);
            if (idx >= 0) arr.splice(idx, 1);
          };
        },
      },
      window: {
        getCurrentWindow: () => ({
          label: 'main',
          show: async () => {},
          minimize: async () => {},
          toggleMaximize: async () => { winState.maximized = !winState.maximized; },
          isMaximized: async () => winState.maximized,
          close: async () => {},
          startDragging: async () => {},
          center: async () => {},
          scaleFactor: async () => 1,
          setSize: async () => {},
          setPosition: async () => {},
          setMinSize: async () => {},
          setResizable: async () => {},
          setShadow: async () => {},
          setBackgroundColor: async () => {},
        }),
        currentMonitor: async () => ({ name: 'Mock', position: { x: 0, y: 0 }, size: { width: 1920, height: 1080 }, scaleFactor: 1 }),
        primaryMonitor: async () => ({ name: 'Mock', position: { x: 0, y: 0 }, size: { width: 1920, height: 1080 }, scaleFactor: 1 }),
      },
    };
  })();`;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: script });
  return r.identifier;
}

let navSeq = 0;
async function bootToHome({ drives = BASE_DRIVES, autoCompleteRoots = { 'C:\\': FIXTURE_C } } = {}) {
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  const scriptId = await installSlotAwareMockTauri({ drives, autoCompleteRoots });
  const targetUrl = `${baseUrl}/index.html?cacheAiCase=${++navSeq}`;
  await send('Page.navigate', { url: targetUrl });
  for (let i = 0; i < 80; i++) {
    const ok = await evaluate(`location.href === ${JSON.stringify(targetUrl)} && typeof window.__dashao !== 'undefined' && typeof window.__setRafPaused === 'function'`);
    if (ok) break;
    await sleep(40);
  }
  await evaluate(`window.__dashao.ready.then(() => true)`);
  await evaluate(`document.fonts ? document.fonts.ready : true`);
  await evaluate(`(() => {
    window.__setRafPaused(true);
    for (let i = 0; i < 180; i++) {
      window.__dashao.tickManual(0.02);
      const st = window.__dashao.getState();
      if (st.startupStage === 'home' && !st.startup && st.scan.status === 'complete' && st.scan.evidenceReady) break;
    }
    window.__dashao.tickManual(0.02);
    return window.__dashao.getState().startupStage;
  })()`);
  await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: scriptId });
  const st = await evaluate(`window.__dashao.getState()`);
  assert(st.startupStage === 'home' && !st.startup, `expected home stage, got ${st.startupStage}`);
  assert(st.scan.status === 'complete' && st.scan.evidenceReady && st.disk.key === 'C', `expected C: complete+ready`);
  return st;
}

async function stepMs(ms, chunk = 20) {
  const n = Math.max(1, Math.round(ms / chunk));
  const stepSec = ms / 1000 / n;
  return evaluate(`(() => {
    for (let i = 0; i < ${n}; i++) window.__dashao.tickManual(${stepSec});
    return window.__dashao.getState();
  })()`);
}

const report = {
  generatedAt: new Date().toISOString(),
  s1_cacheReturnC_aiPrepareOldScanIdAndConfirm: {},
  s2_stampMismatchOnCachedC_rejectedWithoutConfirm: {},
  exceptions: [],
  consoleErrors: [],
  allPassed: false,
};

try {
  await send('Page.enable');
  await send('Runtime.enable');

  // =========================================================================
  // 场景 ①：C 扫完(scanId=1) → 切 D 扫完(scanId=2) → 缓存切回 C(零 start_scan)
  //         → 点开始 AI → ai_prepare 收到旧 scanId=1 → 拿到票据进入 confirm → 可启动并取消
  //         → 再缓存切回 D → 点开始 AI → ai_prepare 收到 scanId=2 进入 confirm
  // =========================================================================
  console.log('[Scenario 1] C(scanId=1) -> D(scanId=2) -> cache return C (0 start_scan) -> click AI -> confirm...');
  let st = await bootToHome();
  await evaluate(`window.__SLOT_MOCK__.clearAutoMap()`);
  const scanIdC = st.scan.scanId;
  assert(scanIdC === 1, `expected initial C scanId=1, got ${scanIdC}`);

  // 切到 D: 并完成扫描 (scanId=2)
  const pip = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip.x}, ${pip.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  const scanIdD = await evaluate(`window.__SLOT_MOCK__.getScanSeq()`);
  assert(scanIdD === 2, `expected D scanId=2, got ${scanIdD}`);
  await evaluate(`window.__SLOT_MOCK__.completeScan(${scanIdD}, ${JSON.stringify(FIXTURE_D)}, true)`);
  st = await stepMs(460, 20);
  await sleep(30);
  assert(st.disk.key === 'D' && st.scan.scanId === scanIdD && st.scan.evidenceReady === true, `expected D settled ready`);

  const startCountBeforeCacheReturn = await evaluate(`window.__SLOT_MOCK__.startCalls.length`);
  assert(startCountBeforeCacheReturn === 2, `expected 2 start_scan calls (C and D), got ${startCountBeforeCacheReturn}`);

  // 缓存切回 C:（零 start_scan）
  await evaluate(`window.__dashao.clickLogical(${pip.x}, ${pip.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  const startCountAfterCacheReturn = await evaluate(`window.__SLOT_MOCK__.startCalls.length`);
  assert(
    startCountAfterCacheReturn === startCountBeforeCacheReturn,
    `cache return to C must trigger ZERO start_scan (${startCountBeforeCacheReturn} -> ${startCountAfterCacheReturn})`,
  );
  assert(st.disk.key === 'C' && st.scan.scanId === scanIdC && st.scan.evidenceReady === true, `expected cached C scanId=${scanIdC} ready`);
  assert(st.driveSwitch.landedWithCache === true, 'expected landedWithCache=true');

  // 点击「开始 AI 分析」按钮
  const prepareCountBeforeClick = await evaluate(`window.__SLOT_MOCK__.prepareCalls.length`);
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'start');
    if (!btn) throw new Error('missing start AI button on cached C bubble: ' + JSON.stringify(s.bubble));
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(50);
  st = await stepMs(40, 20);

  const prepareCallsAfterClick = await evaluate(`window.__SLOT_MOCK__.prepareCalls.slice(${prepareCountBeforeClick})`);
  assert(prepareCallsAfterClick.length >= 1, `expected ai_prepare call after clicking start AI`);
  const lastPrepareC = prepareCallsAfterClick[prepareCallsAfterClick.length - 1];
  assert(lastPrepareC.scanId === scanIdC && lastPrepareC.ok === true && Boolean(lastPrepareC.ticket), `expected ai_prepare(scanId=${scanIdC}) to issue ticket, got ${JSON.stringify(lastPrepareC)}`);
  assert(
    st.analysis.phase === 'confirming' && st.analysis.confirmBubble === true && st.analysis.visible === false && st.analysis.scanId === scanIdC,
    `expected canvas confirming bubble (DOM panel hidden) for C scanId=${scanIdC}, got ${JSON.stringify(st.analysis)}`,
  );
  assert(st.bubble && st.bubble.kind === 'confirming', `expected canvas bubble kind=confirming, got ${JSON.stringify(st.bubble)}`);
  const cLines = st.bubble.lines.join(' | ');
  assert(
    cLines.includes('C:') && cLines.includes('284.5 GB') && cLines.includes('60 个目录') && cLines.includes('deepseek-chat') && cLines.includes('脱敏') && cLines.includes('计费'),
    `confirming bubble for C missing required fields: ${cLines}`,
  );
  assert(!cLines.includes('重新识别'), `confirming bubble must not contain 重新识别: ${cLines}`);
  const hasConfirmDomPanel = await evaluate(`!document.getElementById('ai-result').hidden`);
  assert(!hasConfirmDomPanel, 'DOM confirm panel must NOT appear for first-time analysis');

  // 点击画布确认气泡「确认分析整个磁盘」启动并验证 ai_start 收到 C 的票据且绑定 scanIdC，随后取消以解锁切盘
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'confirmOk');
    if (!btn) throw new Error('missing confirmOk button on cached C confirming bubble');
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(50);
  st = await stepMs(40, 20);
  assert(st.analysis.phase === 'running' && st.analysis.scanId === scanIdC, `expected running on C scanId=${scanIdC}, got ${JSON.stringify(st.analysis)}`);
  const lastJobStart = await evaluate(`window.__SLOT_MOCK__.startJobCalls.at(-1)`);
  assert(lastJobStart && lastJobStart.ok && lastJobStart.scanId === scanIdC, `expected ai_start on C scanId=${scanIdC}, got ${JSON.stringify(lastJobStart)}`);

  await evaluate(`document.querySelector('button[data-action="details"]').click()`);
  await sleep(20);
  await evaluate(`document.querySelector('button[data-action="ask"][data-value="cancel"]').click()`);
  await sleep(20);
  await evaluate(`document.querySelector('button[data-action="cancel"]').click()`);
  await sleep(40);
  st = await stepMs(40, 20);
  assert(st.analysis.active === false && st.driveSwitch.canSwitchDrive === true, 'AI cancelled and drive switch unlocked');

  // 再缓存切回 D:（零 start_scan）并点开始 AI，验证 D 槽同样进画布 confirming 气泡；且在 confirming 期间切盘自动作废且零 ai_start
  await evaluate(`window.__dashao.clickLogical(${pip.x}, ${pip.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  assert((await evaluate(`window.__SLOT_MOCK__.startCalls.length`)) === 2, 'returning to D must also use cache (0 start_scan)');
  assert(st.disk.key === 'D' && st.scan.scanId === scanIdD && st.scan.evidenceReady === true, 'restored cached D:');
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'start');
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(50);
  st = await stepMs(40, 20);
  const lastPrepareD = await evaluate(`window.__SLOT_MOCK__.prepareCalls.at(-1)`);
  assert(lastPrepareD.scanId === scanIdD && lastPrepareD.ok === true && Boolean(lastPrepareD.ticket), `expected ai_prepare(scanId=${scanIdD}) ticket`);
  assert(
    st.analysis.phase === 'confirming' && st.analysis.confirmBubble === true && st.analysis.visible === false && st.analysis.scanId === scanIdD,
    `expected canvas confirming bubble for D scanId=${scanIdD}, got ${JSON.stringify(st.analysis)}`,
  );
  const dLines = st.bubble.lines.join(' | ');
  assert(
    dLines.includes('D:') && dLines.includes('412.6 GB') && dLines.includes('60 个目录') && dLines.includes('deepseek-chat') && dLines.includes('脱敏') && dLines.includes('计费'),
    `confirming bubble for D missing required fields: ${dLines}`,
  );
  const startJobsBeforeSwitch = await evaluate(`window.__SLOT_MOCK__.startJobCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pip.x}, ${pip.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  assert(
    st.disk.key === 'C' && st.bubble?.kind !== 'confirming' && (await evaluate(`window.__SLOT_MOCK__.startJobCalls.length`)) === startJobsBeforeSwitch,
    'switching drive during confirming must invalidate confirming without auto-sending ai_start',
  );

  report.s1_cacheReturnC_aiPrepareOldScanIdAndConfirm = {
    pass: true,
    scanIdC,
    scanIdD,
    startScanCallsTotal: await evaluate(`window.__SLOT_MOCK__.startCalls.length`),
    prepareC: { scanId: lastPrepareC.scanId, ticket: lastPrepareC.ticket, foregroundScanId: lastPrepareC.foregroundScanId },
    launchCJobId: lastJobStart.jobId,
    prepareD: { scanId: lastPrepareD.scanId, ticket: lastPrepareD.ticket },
  };

  // =========================================================================
  // 场景 ②：后端 C 卷身份变化（stamp 不符）→ 切回 C 点开始 AI 被拒且不进入 confirm，D 槽不受影响
  // =========================================================================
  console.log('[Scenario 2] Backend stamp mismatch on cached C -> ai_prepare(1) rejected & evicted, D unaffected...');
  st = await bootToHome();
  await evaluate(`window.__SLOT_MOCK__.clearAutoMap()`);
  const pip2 = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  await evaluate(`window.__SLOT_MOCK__.completeScan(2, ${JSON.stringify(FIXTURE_D)}, true)`);
  await stepMs(460, 20);
  await sleep(25);

  // 模拟后端卷身份已变化（而前端尚未收到新 volumeSerial），切回 C 后静默 history prepare 联动失效前端缓存并统一短句提示
  await evaluate(`window.__SLOT_MOCK__.setBackendStamp('C:\\\\', 'CHANGED-STAMP')`);
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(60);
  st = await stepMs(40, 20);
  assert(st.disk.key === 'C' && st.scan.scanId === 1, 'on C: after cache return');

  const noticeAfterHistory = await evaluate(`document.getElementById('ai-notice')?.textContent || ''`);
  const prepCountAfterHistory = await evaluate(`window.__SLOT_MOCK__.prepareCalls.filter((c) => c.scanId === 1 && !c.ok).length`);
  assert(prepCountAfterHistory === 1, `expected exactly 1 failed history prepare on C, got ${prepCountAfterHistory}`);
  assert(
    noticeAfterHistory === '这个盘变过了，重新扫描一下',
    `expected unified short notice after history prepare invalidation, got "${noticeAfterHistory}"`,
  );
  assert(
    st.bubble && st.bubble.kind === 'evidenceFailed' && st.bubble.lines[0] === '这个盘变过了，重新扫描一下'
      && st.bubble.buttons.some((b) => b.key === 'rescan' && !b.disabled),
    `expected evidenceFailed bubble with unified short copy and rescan exit, got ${JSON.stringify(st.bubble)}`,
  );

  // 再次点击锁死的「开始 AI 分析」：保持同一短句文案，且不再重复打无意义的 ai_prepare
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'start');
    if (btn) window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(40);
  st = await stepMs(40, 20);
  const failedPreps = await evaluate(`window.__SLOT_MOCK__.prepareCalls.filter((c) => c.scanId === 1 && !c.ok)`);
  const failedPrep = failedPreps[failedPreps.length - 1];
  const noticeText = await evaluate(`document.getElementById('ai-notice')?.textContent || ''`);
  const mockSlotState = await evaluate(`window.__SLOT_MOCK__.getState()`);
  assert(
    failedPreps.length === 1 && String(failedPreps[0].error).includes('变化'),
    `expected single stamp-mismatch rejection without second inconsistent prepare, got ${JSON.stringify(failedPreps)}`,
  );
  assert(noticeText === noticeAfterHistory && noticeText === '这个盘变过了，重新扫描一下', `expected identical unified notice, got "${noticeText}"`);
  assert(st.analysis.phase !== 'confirming' && st.analysis.phase !== 'confirm' && st.analysis.visible === false, `must not enter confirm after stamp mismatch, got ${JSON.stringify(st.analysis)}`);
  assert(
    mockSlotState.slotScanIds.length === 1 && mockSlotState.slotScanIds[0].scanId === 2,
    `C slot must be evicted while D slot remains intact, got ${JSON.stringify(mockSlotState.slotScanIds)}`,
  );

  // 切回 D（D 前端缓存与后端槽均完好，零 start_scan）再切回 C：因 C 前端缓存已联动淘汰，切回 C 会发起新 start_scan
  const startsBeforeD = await evaluate(`window.__SLOT_MOCK__.startCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  assert(st.disk.key === 'D' && (await evaluate(`window.__SLOT_MOCK__.startCalls.length`)) === startsBeforeD, 'D cache must remain intact');
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  assert(
    st.disk.key === 'C' && (await evaluate(`window.__SLOT_MOCK__.startCalls.length`)) === startsBeforeD + 1,
    'evicted C frontend cache must trigger fresh start_scan when returning to C',
  );

  report.s2_stampMismatchOnCachedC_rejectedWithoutConfirm = {
    pass: true,
    rejectedScanId: failedPrep.scanId,
    noticeText,
    remainingSlotScanIds: mockSlotState.slotScanIds.map((s) => s.scanId),
  };

  assert(exceptions.length === 0, `unexpected page exceptions: ${exceptions.join('; ')}`);
  assert(consoleErrors.length === 0, `unexpected console errors: ${consoleErrors.join('; ')}`);
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  report.allPassed = true;

  writeFileSync(join(verifyDir, 'drive-cache-ai-verify-report.json'), JSON.stringify(report, null, 2));
  console.log('DRIVE_CACHE_AI_VERIFY_OK', JSON.stringify(report, null, 2));
} finally {
  try { ws.close(); } catch {}
  try { chrome.kill('SIGKILL'); } catch {}
  try { server.close(); } catch {}
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
