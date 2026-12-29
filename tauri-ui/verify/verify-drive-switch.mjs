// 真实端切盘扫描接线专项验收脚本（棒 3：覆盖全部 8 组必测场景 + 报错恢复 + 宽屏拉伸 + 金标对照图/30fps MP4）：
// ① 冷切未扫盘：飞行（未提前发 start_scan）→落位发扫进入 scanning（芯片淡态锁定、点芯片零反应）→容量完先进 preparing（90→99% 爬升、芯片仍锁）→同轮 ready 才走 0.38s settling 扇区变形+数字滚动落定；
// ② 扫描中点停止（及 preparing 中点停止）→解锁切回系统盘（缓存命中零 start_scan）且旧盘迟到事件零污染；
// ③ 切回已扫盘：零 start_scan、携带缓存扇区飞行落定、恢复对应证据态（ready 与只读 failed 均覆盖）；
// ④ 换卷后切回：list_drives 卷序列号 volumeSerial 变化触发缓存失效并重扫；
// ⑤ settling 中切盘保留已完成缓存（再切回零 start_scan）；
// ⑥ 飞行中反点与三次快速连点（2 盘 C→D→C→D + 3 盘 C→D→E→C）：零瞬移（maxJumpPx < 1.5）、旧事件屏蔽、最终状态确定收敛；
// ⑦ AI 会话运行中 / 暂停未取消前锁切盘（点芯片零变化）、取消后解锁可切（仅测门禁，不改 AI 会话语义）；
// ⑧ 切盘新盘证据 failed(truncated)：零自动补扫、直达只读容量终态（完整 5 类环+总量、AI 锁死零请求）；failed(missing_index)：自动补扫恰好一次、补扫期间锁切盘、补扫 ready 后 0.38s 落定；
// 附：Scenario E 切盘扫盘出错确定出口与切回恢复、Scenario F 宽屏拉伸 1360×620 贴边轨迹、金标对照 strip 与 30fps MP4。

import http from 'node:http';
import { spawn, spawnSync } from 'node:child_process';
import { createReadStream, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const goldRoot = 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion';
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const rawDrivesFixture = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const GIB = 1073741824;

const BASE_DRIVES = rawDrivesFixture.map((d, idx) => ({
  ...d,
  volumeSerial: idx === 0 ? '1111AAAA' : '2222BBBB',
}));

const THREE_DRIVES = [
  ...BASE_DRIVES,
  {
    key: 'E',
    letter: 'E:',
    root: 'E:\\',
    label: '素材盘',
    kind: '固定盘',
    totalBytes: 512 * GIB,
    freeBytes: 240 * GIB,
    availableBytes: 240 * GIB,
    volumeSerial: '3333CCCC',
  },
];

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

const FIXTURE_D_SWAPPED = {
  ...FIXTURE_D,
  totalBytes: Math.round(528.4 * GIB),
  visited: 412000,
  categories: [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(40.0 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(220.4 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(20.0 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(198.0 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(50.0 * GIB) },
  ],
};

const FIXTURE_D_TRUNCATED = {
  ...FIXTURE_D,
  visited: 750000,
  skipped: 14,
  unreadable: 14,
  incomplete: true,
  truncated: true,
};

const FIXTURE_E = {
  root: 'E:\\',
  totalBytes: Math.round(186.4 * GIB),
  visited: 92400,
  incomplete: false,
  unreadable: 0,
  skipped: 0,
  source: '目录扫描',
  sourceKind: 'Directory',
  elapsedMs: 320,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 810,
  fallback: null,
  categories: [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(14.2 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(62.0 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(6.2 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(84.0 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(20.0 * GIB) },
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
  if (p === '/__demo.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><html><body style="margin:0;overflow:hidden;background:#f5f1e8"><div id="root"></div></body></html>');
    return;
  }
  if (p.startsWith('/gold/')) {
    const full = normalize(join(goldRoot, p.slice('/gold/'.length)));
    if (!full.startsWith(goldRoot)) return res.writeHead(403).end();
    return serveFile(res, full);
  }
  if (p.endsWith('/')) p += 'index.html';
  const full = normalize(join(distRoot, p));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'driveanim-verify-'));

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

async function shotThumbBase64(tw = 440, th = 275) {
  return evaluate(`(() => {
    const src = document.getElementById('stage') || document.querySelector('canvas');
    if (!src) return '';
    const c = document.createElement('canvas');
    c.width = ${tw};
    c.height = ${th};
    const ctx = c.getContext('2d');
    ctx.drawImage(src, 0, 0, ${tw}, ${th});
    return c.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '');
  })()`);
}

async function shotFullCanvasBuffer() {
  const b64 = await evaluate(`(() => {
    const src = document.getElementById('stage') || document.querySelector('canvas');
    return src ? src.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '') : '';
  })()`);
  return Buffer.from(b64, 'base64');
}

async function installMockTauri({ drives = BASE_DRIVES, manualClock = true, autoCompleteRoots = {}, configuredAi = false }) {
  const script = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    let activeScan = null;
    const startCalls = [];
    const stopCalls = [];
    const evidenceCalls = [];
    const aiCalls = [];
    const drives = ${JSON.stringify(drives)};
    const autoMap = ${JSON.stringify(autoCompleteRoots)};
    const evidenceByScanId = {};
    const aiState = {
      configured: ${configuredAi ? 'true' : 'false'},
      ticketSeq: 0,
      gen: 0,
      eventSeq: 0,
      lastEvent: null,
    };

    const emit = (name, payload) => {
      const list = listeners.get(name) || [];
      for (const fn of list) fn({ event: name, payload });
    };

    const emitAiJob = (type, checked = 45, extra = {}) => {
      aiState.eventSeq += 1;
      aiState.lastEvent = {
        scanId: activeScan ? activeScan.scanId : scanSeq,
        jobId: 'job-' + aiState.gen,
        generation: aiState.gen,
        seq: aiState.eventSeq,
        type,
        payload: {
          total: 100,
          checked,
          cached: 0,
          failed: 0,
          checking: type === 'running' ? 2 : 0,
          notStarted: Math.max(0, 100 - checked),
          saved: checked,
          percent: Math.min(95, checked),
          requests: 2,
          reportedRequests: 2,
          totalTokens: 800,
          promptTokens: 500,
          completionTokens: 300,
          gaps: [],
          ...extra,
        },
      };
      emit('ai-analysis-event', aiState.lastEvent);
      return aiState.lastEvent;
    };

    window.__MOCK_DRIVE_CTRL__ = {
      startCalls,
      stopCalls,
      evidenceCalls,
      aiCalls,
      getScanSeq: () => scanSeq,
      setAutoMap: (m) => Object.assign(autoMap, m),
      clearAutoMap: () => { for (const k of Object.keys(autoMap)) delete autoMap[k]; },
      setDriveVolumeSerial: (key, serial) => {
        const d = drives.find((item) => item.key === key);
        if (d) d.volumeSerial = serial;
      },
      setEvidenceForScan: (id, payload) => {
        evidenceByScanId[id] = payload;
      },
      emit,
      emitAiJob,
      rejectNextStart: null,
    };

    ${
      manualClock
        ? `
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
    `
        : ''
    }

    const winState = { maximized: false };
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === 'list_drives') return drives.map((d) => ({ ...d }));
          if (cmd === 'get_ai_config') {
            return aiState.configured
              ? { provider: 'deepseek', model: 'deepseek-chat', baseUrl: 'https://example.invalid/v1', hasApiKey: true, apiKeyLen: 16, saved: true, configured: true }
              : { provider: 'deepseek', model: 'deepseek-chat', baseUrl: 'https://example.invalid/v1', hasApiKey: false, apiKeyLen: 0, saved: false, configured: false };
          }
          if (cmd === 'start_scan') {
            const root = args.path || drives[0].root;
            const call = { root, atSeq: scanSeq + 1 };
            startCalls.push(call);
            if (window.__MOCK_DRIVE_CTRL__.rejectNextStart) {
              const msg = window.__MOCK_DRIVE_CTRL__.rejectNextStart;
              window.__MOCK_DRIVE_CTRL__.rejectNextStart = null;
              throw new Error(msg);
            }
            const prev = activeScan;
            scanSeq += 1;
            const id = scanSeq;
            activeScan = { scanId: id, root, running: true };
            if (prev && prev.running) {
              prev.running = false;
              queueMicrotask(() => {
                emit('scan-cancelled', {
                  scanId: prev.scanId,
                  root: prev.root,
                  doneChildren: 1,
                  totalChildren: 5,
                  visited: 120,
                  bytesSoFar: 1048576,
                  unreadable: 0,
                  categories: [],
                  children: [],
                });
              });
            }
            const key = String(root).toUpperCase();
            if (autoMap[key]) {
              const rec = autoMap[key];
              queueMicrotask(() => {
                if (activeScan && activeScan.scanId === id && activeScan.running) {
                  activeScan.running = false;
                  emit('scan-complete', { ...rec, scanId: id, root });
                  emit('scan-enhanced', { scanId: id, generation: id, root, evidenceReady: true });
                }
              });
            }
            return { scanId: id, root };
          }
          if (cmd === 'stop_scan') {
            stopCalls.push({ at: scanSeq });
            if (activeScan && activeScan.running) {
              const prev = activeScan;
              prev.running = false;
              queueMicrotask(() => {
                emit('scan-cancelled', {
                  scanId: prev.scanId,
                  root: prev.root,
                  doneChildren: 1,
                  totalChildren: 5,
                  visited: 240,
                  bytesSoFar: 4194304,
                  unreadable: 0,
                  categories: [],
                  children: [],
                });
              });
              return true;
            }
            return false;
          }
          if (cmd === 'get_scan_evidence_status') {
            evidenceCalls.push({ scanId: args.scanId });
            if (evidenceByScanId[args.scanId]) return evidenceByScanId[args.scanId];
            return {
              scanId: args.scanId,
              generation: 0,
              root: activeScan && activeScan.scanId === args.scanId ? activeScan.root : '',
              status: 'pending',
              evidenceReady: false,
              reason: null,
            };
          }
          if (cmd === 'ai_prepare') {
            aiCalls.push({ cmd, args });
            return {
              configured: aiState.configured,
              provider: '离线服务',
              model: 'deepseek-chat',
              scope: { scanId: args.scanId, generation: args.scanId, total: 100, byBucket: { cache: 20, app: 20, sys: 20, data: 20, other: 20 } },
              evidenceReady: true,
              ticket: 'ticket-' + (++aiState.ticketSeq),
              evidenceTypes: ['请求内编号', '过滤后目录名'],
              scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
              exclusions: { missingOrLink: 0 },
              recovery: null,
              publications: [],
            };
          }
          if (cmd === 'ai_start') {
            aiCalls.push({ cmd, args });
            aiState.gen += 1;
            aiState.eventSeq = 0;
            const ev = emitAiJob('running', 45);
            return ev.jobId;
          }
          if (cmd === 'ai_snapshot') {
            aiCalls.push({ cmd, args });
            return aiState.lastEvent;
          }
          if (cmd === 'ai_pause') {
            aiCalls.push({ cmd, args });
            emitAiJob('pausing', 45);
            emitAiJob('paused', 48);
            return null;
          }
          if (cmd === 'ai_cancel') {
            aiCalls.push({ cmd, args });
            emitAiJob('cancelled', 48);
            return null;
          }
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
          if (cmd === 'plugin:window|is_maximized') return winState.maximized;
          if (cmd === 'plugin:window|toggle_maximize') {
            winState.maximized = !winState.maximized;
            return null;
          }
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
async function bootToHome({
  width = 1280,
  height = 800,
  drives = BASE_DRIVES,
  autoCompleteRoots = { 'C:\\': FIXTURE_C },
  configuredAi = false,
}) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  const scriptId = await installMockTauri({ drives, manualClock: true, autoCompleteRoots, configuredAi });
  const targetUrl = `${baseUrl}/index.html?case=${++navSeq}`;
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
  assert(st.startupStage === 'home' && !st.startup, `expected home stage after boot, got ${st.startupStage}`);
  assert(st.scan.status === 'complete' && st.scan.evidenceReady && st.disk.key === 'C', `expected C: complete+ready, got ${st.scan.status}/${st.scan.evidenceReady}/${st.disk.key}`);
  const startCount = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCount === 1, `startup must only scan system drive C:, got startCalls=${startCount}`);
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

async function renderContactStrip(title, frames, cols, outPath) {
  const dataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify(frames.map((f) => ({ label: f.label, src: 'data:image/png;base64,' + f.b64 })))};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res({ label: f.label, im });
      im.onerror = rej;
      im.src = f.src;
    })));
    const tw = 440, th = 275, pad = 14, capH = 26, headH = 38;
    const cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = headH + pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#ede8dc';
    ctx.fillRect(0, 0, c.width, c.height);
    ctx.fillStyle = '#181817';
    ctx.font = '700 15px "Segoe UI", "Microsoft YaHei UI", sans-serif';
    ctx.fillText(${JSON.stringify(title)}, pad, 25);
    imgs.forEach((item, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad);
      const y = headH + pad + row * (th + capH + pad);
      ctx.drawImage(item.im, x, y, tw, th);
      ctx.strokeStyle = 'rgba(24,24,23,0.22)';
      ctx.strokeRect(x + 0.5, y + 0.5, tw - 1, th - 1);
      ctx.fillStyle = '#181817';
      ctx.font = '600 12px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(item.label, x + 2, y + th + 17);
    });
    return c.toDataURL('image/png');
  })()`);
  writeFileSync(outPath, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
}

const report = {
  generatedAt: new Date().toISOString(),
  demoBaseline: {},
  s1_coldSwitchAndDualGate: {},
  s2_stopUnlocksAndStaleDropped: {},
  s3_cacheHitReturnZeroStartScan: {},
  s4_volumeSwapTriggersRescan: {},
  s5_switchDuringSettlingPreservesCache: {},
  s6_midFlightReverseAndTripleClick: {},
  s7_aiSessionLocksSwitchUntilCancel: {},
  s8_evidenceFailedTruncatedAndMissingIndex: {},
  sE_scanErrorRecovery: {},
  sF_stretchedWide: {},
  video: {},
  exceptions: [],
  consoleErrors: [],
};

try {
  await send('Page.enable');
  await send('Runtime.enable');

  // =========================================================================
  // 0) 生成金标 demo 切盘基线 contact strip
  // =========================================================================
  console.log('[Step 0] Rendering gold demo baseline...');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await send('Page.navigate', { url: `${baseUrl}/__demo.html` });
  await sleep(250);

  const demoShots = [
    { tRel: 4.50, tag: '01 Demo pre C: (tRel=4.50s, t=6.66s)' },
    { tRel: 4.78, tag: '02 Demo C->D 18% (tRel=4.78s, t=6.94s)' },
    { tRel: 4.92, tag: '03 Demo C->D 38% (tRel=4.92s, t=7.08s)' },
    { tRel: 5.01, tag: '04 Demo C->D 50% peak (tRel=5.01s, t=7.17s)' },
    { tRel: 5.13, tag: '05 Demo C->D 67% (tRel=5.13s, t=7.29s)' },
    { tRel: 5.37, tag: '06 Demo C->D land 100% (tRel=5.37s, t=7.53s)' },
    { tRel: 5.65, tag: '07 Demo C->D settled (tRel=5.65s, t=7.81s)' },
    { tRel: 6.08, tag: '08 Demo D->C 25% (tRel=6.08s, t=8.24s)' },
    { tRel: 6.26, tag: '09 Demo D->C 50% peak (tRel=6.26s, t=8.42s)' },
    { tRel: 6.42, tag: '10 Demo D->C 72% (tRel=6.42s, t=8.58s)' },
    { tRel: 6.62, tag: '11 Demo D->C land 100% (tRel=6.62s, t=8.78s)' },
    { tRel: 6.85, tag: '12 Demo D->C settled (tRel=6.85s, t=9.01s)' },
  ];

  const demoRendered = await evaluate(`(async () => {
    if (document.fonts) await document.fonts.ready;
    const mod = await import('/gold/src/scene.js');
    const root = document.getElementById('root');
    const scene = mod.default({ root, width: 1280, height: 800, pixelRatio: 1 });
    const canvas = root.querySelector('canvas');
    const t0 = 2.16;
    const shots = ${JSON.stringify(demoShots)};
    const tc = document.createElement('canvas');
    tc.width = 440;
    tc.height = 275;
    const tctx = tc.getContext('2d');
    const out = [];
    for (const s of shots) {
      scene.prepareFrame(t0 + s.tRel, { showCursor: false, showVoice: false });
      tctx.clearRect(0, 0, 440, 275);
      tctx.drawImage(canvas, 0, 0, 440, 275);
      out.push({ label: s.tag, b64: tc.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '') });
    }
    return out;
  })()`);

  await renderContactStrip(
    'Gold Demo Drive-Switch Baseline | source: minimax-astra-fusion/src/scene.js (t0=2.16s, clickD=4.65s, swap=0.72s, clickC=5.90s)',
    demoRendered,
    4,
    join(verifyDir, 'driveanim-demo-strip.png'),
  );
  report.demoBaseline = {
    source: 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion\\src\\scene.js',
    strip: 'verify/driveanim-demo-strip.png',
    frameCount: demoRendered.length,
  };

  // =========================================================================
  // ① 冷切未扫盘 + ③ 缓存切回（同时产出真实应用 contact strip 与并排对照图）
  // =========================================================================
  console.log('[Scenario 1 & 3] Cold switch C->D (flight->scanning[locked]->preparing[90..99,locked]->ready->0.38s settle) + cache return D->C...');
  let st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);

  // 校验启动后左上芯片文案口径与环心口径
  assert(
    st.topbar.pip.labels?.slot0?.title === '切换到 D: 新加卷' &&
      st.topbar.pip.labels?.slot0?.sub === '未扫描 · 点击扫描',
    `unexpected initial pip chip copy: ${JSON.stringify(st.topbar.pip.labels)}`,
  );
  assert(
    st.center[0].A === '当前磁盘' && st.center[0].B === '284.5' && st.center[0].C.includes('当前 C: OS'),
    `unexpected initial C center: ${JSON.stringify(st.center[0])}`,
  );
  assert(st.driveSwitch.canSwitchDrive === true && st.topbar.pip.locked === false && st.topbar.pip.alpha === 1, 'initial pip must be unlocked');

  const appFrames = [];
  const compareAppFrames = [];
  appFrames.push({ label: '01 App pre C: (284.5 GB, D unscanned)', b64: await shotThumbBase64() });
  compareAppFrames.push(appFrames[0]);

  const pipC = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pipC.x}, ${pipC.y})`);
  await sleep(20);

  // 飞行期间尚未发 start_scan，且旧主环保留 284.5 GB 飞向泊位（零中途硬切）
  st = await stepMs(130, 20);
  const startCallsDuringFlight = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(st.driveSwitch.phase === 'flying', `expected flying at 130ms, got ${st.driveSwitch.phase}`);
  assert(startCallsDuringFlight === 1, `must NOT invoke start_scan before flight lands, got ${startCallsDuringFlight}`);
  assert(st.center[0].B === '284.5', `outgoing hero must stay 284.5 during flight, got ${st.center[0].B}`);
  const f18 = { label: `02 App C->D 18% (t=0.13s, yaw=${st.driveSwitch.poseC.yaw}deg)`, b64: await shotThumbBase64() };
  appFrames.push(f18);
  compareAppFrames.push(f18);

  st = await stepMs(140, 20); // 270ms
  appFrames.push({ label: `03 App C->D 38% (t=0.27s, s=${st.driveSwitch.poseD.s})`, b64: await shotThumbBase64() });

  st = await stepMs(90, 15); // 360ms 50% peak
  const peak50 = st.driveSwitch;
  assert(peak50.phase === 'flying', 'still flying at 360ms');
  assert(Math.abs(Math.abs(peak50.poseC.yaw) - 34) < 2.5, `expected peak |yaw| ~34deg, got ${peak50.poseC.yaw}`);
  assert(Math.abs(peak50.poseD.s - Math.sqrt(0.065)) < 0.04, `expected peak s ~0.255, got ${peak50.poseD.s}`);
  assert(Math.abs(peak50.poseC.yaw + peak50.poseD.yaw) < 0.2, 'outgoing and incoming yaw must be opposite signs');
  const f50 = { label: `04 App C->D 50% peak (t=0.36s, yaw=${peak50.poseD.yaw}deg)`, b64: await shotThumbBase64() };
  appFrames.push(f50);
  compareAppFrames.push(f50);

  st = await stepMs(120, 20); // 480ms
  appFrames.push({ label: `05 App C->D 67% (t=0.48s, detD=${st.driveSwitch.detD})`, b64: await shotThumbBase64() });

  // 落地（720ms）：无缓存 → 立刻发 start_scan('D:\\') 进入 scanning，芯片呈 0.58 淡态锁定
  st = await stepMs(260, 20); // 740ms
  await sleep(25);
  st = await evaluate(`window.__dashao.getState()`);
  const startCallsOnLand = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCallsOnLand === 2, `expected start_scan on land (count=2), got ${startCallsOnLand}`);
  assert(st.disk.key === 'D' && st.scan.status === 'scanning', `expected D: scanning, got ${st.disk.key}/${st.scan.status}`);
  assert(st.driveSwitch.canSwitchDrive === false && st.driveSwitch.lockReason === 'scanning', `expected scanning lock, got ${JSON.stringify(st.driveSwitch)}`);
  assert(st.topbar.pip.locked === true && Math.abs(st.topbar.pip.alpha - 0.58) < 0.01, `expected pip dim 0.58, got ${JSON.stringify(st.topbar.pip)}`);
  assert(st.stopBarVisible === true, 'bottom stop bar must be visible while scanning D:');
  assert(
    st.topbar.pip.labels?.slot0?.title === '切换到 C: OS' && st.topbar.pip.labels?.slot0?.sub === '已扫完 · 284.5 GB',
    `chip must show cached C: while on D:, got ${JSON.stringify(st.topbar.pip.labels)}`,
  );

  // 规则 C 硬断言：扫描中点芯片零反应（无飞行、无新 scanId、无状态变化）
  const scanIdBeforeLockedClick = st.scan.scanId;
  const flightCountBeforeLockedClick = st.driveSwitch.flightCount;
  await evaluate(`window.__dashao.clickLogical(${pipC.x}, ${pipC.y})`);
  await evaluate(`window.__dashao.switchDrive()`);
  await sleep(20);
  st = await evaluate(`window.__dashao.getState()`);
  assert(
    st.driveSwitch.phase !== 'flying' &&
      st.driveSwitch.flightCount === flightCountBeforeLockedClick &&
      st.scan.scanId === scanIdBeforeLockedClick &&
      st.disk.key === 'D' &&
      st.scan.status === 'scanning' &&
      (await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`)) === 2,
    'clicking pip chip while scanning must be 100% zero-effect',
  );

  // 注入 MFT 50% 进度：映射到 45%（0–90% 容量段）
  const sidD = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-progress', {
    scanId: ${sidD}, root: 'D:\\\\', phase: 'mft', source: 'NTFS 快速扫描',
    mftDone: 192100, mftTotal: 384200, visited: 192100, bytesSoFar: 0,
  })`);
  st = await stepMs(200, 20);
  assert(st.center[0].B === '45%' && st.center[0].C.includes('当前 D: 新加卷'), `MFT 50% must map to 45%, got ${JSON.stringify(st.center[0])}`);
  const fLand = { label: `06 App D: scanning locked (45%, pipA=0.58)`, b64: await shotThumbBase64() };
  appFrames.push(fLand);
  compareAppFrames.push(fLand);

  // 发出 scan-complete（暂不发 scan-enhanced）：必须先进 preparing（90→99% 爬升，芯片仍锁，绝不提前落定）
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sidD}, root: 'D:\\\\' }))`);
  st = await stepMs(120, 20);
  assert(st.scan.preparing === true && st.scan.evidenceReady === false, `expected preparing wait before enhanced, got ${JSON.stringify(st.scan)}`);
  assert(st.driveSwitch.phase === 'idle', `must not settle before evidence ready, got ${st.driveSwitch.phase}`);
  assert(st.bubble && st.bubble.kind === 'preparingEvidence', `expected preparingEvidence bubble, got ${st.bubble && st.bubble.kind}`);
  assert(st.driveSwitch.canSwitchDrive === false && st.driveSwitch.lockReason === 'preparing', `expected preparing lock, got ${st.driveSwitch.lockReason}`);
  assert(st.topbar.pip.locked === true && Math.abs(st.topbar.pip.alpha - 0.58) < 0.01, 'pip must stay dimmed 0.58 during preparing');
  assert(st.stopBarVisible === true, 'bottom stop bar must stay available during preparing');

  // 步进 2.0s 观察 90→99% 爬升（永不到 100%）+ 点芯片零变化
  const p0 = st.scan.tailProgress;
  st = await stepMs(2000, 50);
  const p1 = st.scan.tailProgress;
  assert(p1 > p0 && p1 >= 0.92 && p1 < 1.0, `preparing tailProgress must creep within [0.90, 0.99], got ${p0} -> ${p1}`);
  assert(st.center[0].B !== '100%' && st.center[0].B.endsWith('%'), `preparing MFT center must stay <100%, got ${st.center[0].B}`);
  await evaluate(`window.__dashao.clickLogical(${pipC.x}, ${pipC.y})`);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.driveSwitch.flightCount === flightCountBeforeLockedClick && st.disk.key === 'D' && st.scan.preparing === true, 'clicking pip during preparing must be zero-effect');

  // 注入错轮/错盘 scan-enhanced 必须被丢弃、不能解锁
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD + 99}, generation: 1, root: 'D:\\\\', evidenceReady: true })`);
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD}, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
  st = await stepMs(60, 20);
  assert(st.scan.preparing === true && st.scan.evidenceReady === false, 'stale/wrong-root enhanced must be dropped');

  // 同轮 evidence ready → 触发 0.38s settling（扇区变形 + 数字滚动 + 允许切盘）
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD}, generation: 1, root: 'D:\\\\', evidenceReady: true })`);
  st = await stepMs(180, 20);
  assert(st.driveSwitch.phase === 'settling' && st.driveSwitch.settleKind === 'complete', `expected 0.38s settling:complete, got ${st.driveSwitch.phase}:${st.driveSwitch.settleKind}`);
  assert(st.driveSwitch.canSwitchDrive === true && st.topbar.pip.locked === false, 'settling must unlock pip');
  const midRollVal = parseFloat(st.center[0].B);
  assert(midRollVal > 200 && midRollVal < 412, `expected rolling center value during settle, got ${st.center[0].B}`);
  appFrames.push({ label: `07 App ready->settle 50% (B=${st.center[0].B} GB)`, b64: await shotThumbBase64() });

  // 落定完成
  st = await stepMs(260, 20);
  assert(st.driveSwitch.phase === 'idle' && st.scan.status === 'complete' && st.scan.evidenceReady === true, 'D: settled complete+ready');
  assert(st.center[0].B === '412.6' && st.center[0].U === 'GB' && st.center[0].C.includes('当前 D: 新加卷'), `expected D: 412.6 GB, got ${JSON.stringify(st.center[0])}`);
  assert(st.bubble && st.bubble.kind === 'scanComplete', `expected scanComplete bubble, got ${st.bubble && st.bubble.kind}`);
  assert(st.stopBarVisible === false && st.topbar.pip.alpha === 1, 'stop bar hidden and pip bright after settle');
  const fSettledD = { label: `08 App D: settled (412.6 GB, ready)`, b64: await shotThumbBase64() };
  appFrames.push(fSettledD);
  compareAppFrames.push(fSettledD);

  report.s1_coldSwitchAndDualGate = {
    pass: true,
    peakYawC: peak50.poseC.yaw,
    peakYawD: peak50.poseD.yaw,
    peakScaleD: peak50.poseD.s,
    preparingCreep: { from: p0, to: p1 },
    midRollValueGb: midRollVal,
    finalD: '412.6 GB',
  };

  // ③ 切回已扫盘 C:（零 start_scan、携带缓存扇区飞行落定、恢复 evidenceReady=true）→ 再切回已扫盘 D:（同样零 start_scan）
  const startCallsBeforeCacheReturn = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pipC.x}, ${pipC.y})`);
  await sleep(20);
  st = await stepMs(180, 20);
  appFrames.push({ label: `09 App D->C 25% (cached C:, 0 start_scan)`, b64: await shotThumbBase64() });
  st = await stepMs(180, 20);
  appFrames.push({ label: `10 App D->C 50% peak (yaw=${st.driveSwitch.poseD.yaw}deg)`, b64: await shotThumbBase64() });
  st = await stepMs(380, 20); // 740ms landed directly from cache
  assert(st.driveSwitch.phase === 'idle' && st.driveSwitch.landedWithCache === true && st.driveSwitch.cacheHitCount === 1, `expected cache hit on C:, got ${JSON.stringify(st.driveSwitch)}`);
  assert(st.disk.key === 'C' && st.scan.status === 'complete' && st.scan.evidenceReady === true && st.center[0].B === '284.5', `expected restored C: 284.5 GB ready, got ${st.disk.key}/${st.scan.evidenceReady}/${st.center[0].B}`);
  assert(
    st.topbar.pip.labels?.slot0?.title === '切换到 D: 新加卷' && st.topbar.pip.labels?.slot0?.sub === '已扫完 · 412.6 GB',
    `pip chip should now show cached D:, got ${JSON.stringify(st.topbar.pip.labels)}`,
  );
  appFrames.push({ label: `11 App C: cache land (284.5 GB, ready)`, b64: await shotThumbBase64() });

  // 再切回已扫盘 D: 也必须零 start_scan
  await evaluate(`window.__dashao.clickLogical(${pipC.x}, ${pipC.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  const startCallsAfterCacheRoundtrip = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCallsAfterCacheRoundtrip === startCallsBeforeCacheReturn, `cache hits must trigger ZERO start_scan (${startCallsBeforeCacheReturn} -> ${startCallsAfterCacheRoundtrip})`);
  assert(st.disk.key === 'D' && st.driveSwitch.cacheHitCount === 2 && st.scan.evidenceReady === true && st.center[0].B === '412.6', 'second cache hit D: restored cleanly');
  appFrames.push({ label: `12 App D: cache return (412.6 GB, 0 start_scan)`, b64: await shotThumbBase64() });

  await renderContactStrip(
    'Real App Drive-Switch Wiring (dist/ | swap=0.72s, lock=0.58, preparing=90-99%, ready->0.38s settle, cache-hit=0 start_scan)',
    appFrames,
    4,
    join(verifyDir, 'driveanim-app-strip.png'),
  );
  await renderContactStrip(
    'Side-by-Side Comparison: Top Row = Gold Demo | Bottom Row = Real App (tauri-ui)',
    [demoRendered[0], demoRendered[1], demoRendered[3], demoRendered[5], demoRendered[6], ...compareAppFrames],
    5,
    join(verifyDir, 'driveanim-compare-strip.png'),
  );

  report.s3_cacheHitReturnZeroStartScan = {
    pass: true,
    startCallsBefore: startCallsBeforeCacheReturn,
    startCallsAfter: startCallsAfterCacheRoundtrip,
    cacheHitCount: st.driveSwitch.cacheHitCount,
    restoredEvidenceReady: true,
  };

  // =========================================================================
  // ② 扫描中点停止（及 preparing 中点停止）→ 解锁切回系统盘且旧事件零污染
  // =========================================================================
  console.log('[Scenario 2] Stop while scanning & stop while preparing -> unlock switch back to C: with zero stale pollution...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip2 = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(25);
  st = await evaluate(`window.__dashao.getState()`);
  const stoppedScanId = st.scan.scanId;
  assert(st.disk.key === 'D' && st.scan.status === 'scanning' && st.driveSwitch.canSwitchDrive === false, 'D: scanning and locked');

  // 点击底部停止按钮 → 进入 stopped 并解锁切盘
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  await sleep(30);
  st = await stepMs(80, 20);
  assert(st.scan.status === 'stopped' && st.bubble?.kind === 'rescanStopped', `expected stopped bubble, got ${st.scan.status}/${st.bubble?.kind}`);
  assert(st.driveSwitch.canSwitchDrive === true && st.topbar.pip.locked === false && st.stopBarVisible === false, 'stop must unlock drive switch');

  // 切回系统盘 C:（缓存命中，零 start_scan）
  const callsBeforeReturn = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  assert(st.disk.key === 'C' && st.scan.status === 'complete' && st.center[0].B === '284.5', 'returned to cached C:');
  assert((await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`)) === callsBeforeReturn, 'returning to C: after stop must not rescan C:');

  // 注入旧 D: 迟到事件（progress / complete / enhanced / cancelled / error）全部必须丢弃
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-progress', { scanId: ${stoppedScanId}, root: 'D:\\\\', visited: 99999, bytesSoFar: 999999 });
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${stoppedScanId}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${stoppedScanId}, generation: 1, root: 'D:\\\\', evidenceReady: true });
    window.__MOCK_DRIVE_CTRL__.emit('scan-cancelled', { scanId: ${stoppedScanId}, root: 'D:\\\\' });
    window.__MOCK_DRIVE_CTRL__.emit('scan-error', { scanId: ${stoppedScanId}, root: 'D:\\\\', message: 'stale err' });
  })()`);
  st = await stepMs(60, 20);
  assert(st.disk.key === 'C' && st.scan.status === 'complete' && st.center[0].B === '284.5' && st.scan.evidenceReady === true, 'stale D: events must not pollute C:');
  assert(st.topbar.pip.labels?.slot0?.sub === '未扫描 · 点击扫描', 'stopped D: must remain uncached');
  assert(st.scan.staleEventsDropped >= 4, `expected staleEventsDropped >= 4, got ${st.scan.staleEventsDropped}`);

  // 附加验证：preparing 阶段点底部停止同样解锁，且迟到 scan-enhanced 被丢弃
  await evaluate(`window.__dashao.clickLogical(${pip2.x}, ${pip2.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(25);
  const prepScanId = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${prepScanId}, root: 'D:\\\\' }))`);
  st = await stepMs(100, 20);
  assert(st.scan.preparing === true && st.driveSwitch.canSwitchDrive === false && st.stopBarVisible === true, 'entered preparing with stop bar');
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  await sleep(20);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.scan.status === 'stopped' && st.driveSwitch.canSwitchDrive === true && st.stopBarVisible === false, 'stop during preparing must unlock');
  await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${prepScanId}, generation: 1, root: 'D:\\\\', evidenceReady: true })`);
  st = await stepMs(60, 20);
  assert(st.scan.status === 'stopped' && st.scan.evidenceReady === false, 'late enhanced after preparing-stop must be dropped');

  report.s2_stopUnlocksAndStaleDropped = {
    pass: true,
    staleEventsDropped: st.scan.staleEventsDropped,
    stopDuringPreparingVerified: true,
  };

  // =========================================================================
  // ④ 换卷后切回：volumeSerial 变化触发缓存失效与重扫
  // =========================================================================
  console.log('[Scenario 4] Volume identity change invalidates cache and triggers rescan...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip4 = st.topbar.pip.centerLogical;
  // 先扫完 D: (volumeSerial=2222BBBB) 并落定缓存
  await evaluate(`window.__dashao.clickLogical(${pip4.x}, ${pip4.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  const sidD4a = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sidD4a}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD4a}, generation: 1, root: 'D:\\\\', evidenceReady: true });
  })()`);
  st = await stepMs(440, 20);
  assert(st.disk.key === 'D' && st.center[0].B === '412.6', 'D: cached under 2222BBBB');

  // 切回 C:（缓存命中）
  await evaluate(`window.__dashao.clickLogical(${pip4.x}, ${pip4.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  assert(st.disk.key === 'C' && st.driveSwitch.cacheHitCount === 1, 'C: cache hit');

  // 模拟 D: 换卷（volumeSerial: 2222BBBB -> 9999ZZZZ）
  const callsBeforeSwap = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`window.__MOCK_DRIVE_CTRL__.setDriveVolumeSerial('D', '9999ZZZZ')`);
  await evaluate(`window.__dashao.clickLogical(${pip4.x}, ${pip4.y})`);
  await sleep(30); // 让飞行中并发 fetchRealDrives() 拿到新 volumeSerial
  st = await stepMs(760, 20);
  await sleep(25);
  st = await evaluate(`window.__dashao.getState()`);
  const callsAfterSwap = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(callsAfterSwap === callsBeforeSwap + 1, `volume swap MUST trigger start_scan (${callsBeforeSwap} -> ${callsAfterSwap})`);
  assert(st.disk.key === 'D' && st.scan.status === 'scanning' && st.scan.volumeIdentity === 'serial:9999ZZZZ', `expected rescan under new volume serial, got ${st.scan.status}/${st.scan.volumeIdentity}`);
  const sidD4b = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D_SWAPPED)}, { scanId: ${sidD4b}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD4b}, generation: 1, root: 'D:\\\\', evidenceReady: true });
  })()`);
  st = await stepMs(440, 20);
  assert(st.disk.key === 'D' && st.center[0].B === '528.4' && st.scan.evidenceReady === true, `expected new volume 528.4 GB, got ${st.center[0].B}`);

  report.s4_volumeSwapTriggersRescan = {
    pass: true,
    oldVolumeSerial: '2222BBBB',
    newVolumeSerial: '9999ZZZZ',
    startCallsBeforeSwap: callsBeforeSwap,
    startCallsAfterSwap: callsAfterSwap,
    newVolumeTotalGb: st.center[0].B,
  };

  // =========================================================================
  // ⑤ settling 中切盘保留已完成缓存
  // =========================================================================
  console.log('[Scenario 5] Switching mid-settling preserves completed+ready cache...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip5 = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip5.x}, ${pip5.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  const sidD5 = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sidD5}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidD5}, generation: 1, root: 'D:\\\\', evidenceReady: true });
  })()`);
  st = await stepMs(140, 20);
  assert(st.driveSwitch.phase === 'settling' && st.driveSwitch.settleKind === 'complete' && st.driveSwitch.canSwitchDrive === true, 'must be in settling:complete with switch unlocked');

  // settling 中途直接切回 C:
  const callsBeforeSettleSwitch = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pip5.x}, ${pip5.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  assert(st.disk.key === 'C' && st.driveSwitch.phase === 'idle' && st.scan.evidenceReady === true, 'switched cleanly to C: from mid-settling');
  assert(st.topbar.pip.labels?.slot0?.sub === '已扫完 · 412.6 GB', `D: cache must be preserved in chip, got ${JSON.stringify(st.topbar.pip.labels)}`);

  // 再切回 D: 必须命中缓存（零 start_scan）
  await evaluate(`window.__dashao.clickLogical(${pip5.x}, ${pip5.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  const callsAfterReturnD5 = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(callsAfterReturnD5 === callsBeforeSettleSwitch, `D: cached from settling must hit with 0 start_scan (${callsBeforeSettleSwitch} -> ${callsAfterReturnD5})`);
  assert(st.disk.key === 'D' && st.center[0].B === '412.6' && st.scan.evidenceReady === true, 'D: restored from preserved settling cache');

  report.s5_switchDuringSettlingPreservesCache = {
    pass: true,
    startCallsUnchanged: callsAfterReturnD5 === callsBeforeSettleSwitch,
    restoredD: '412.6 GB',
  };

  // =========================================================================
  // ⑥ 飞行中反点零跳变 + 2 盘 / 3 盘三次快速连点 + 旧事件屏蔽
  // =========================================================================
  console.log('[Scenario 6] Mid-flight reverse click & 2-drive/3-drive rapid triple click (zero teleportation)...');
  async function runTripleClickTest(drives, expectedFinalKey, expectedFixture, expectedDisplayB, expectCacheHitOnFinal) {
    let s = await bootToHome({ width: 1280, height: 800, drives });
    await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
    const p = s.topbar.pip.centerLogical;
    const jumps = [];

    // Click 1
    await evaluate(`window.__dashao.clickLogical(${p.x}, ${p.y})`);
    await sleep(15);
    s = await stepMs(160, 20);
    const beforeC2 = { poseC: s.driveSwitch.poseC, poseD: s.driveSwitch.poseD };

    // Click 2（飞行中途反点/连点）
    await evaluate(`window.__dashao.clickLogical(${p.x}, ${p.y})`);
    await sleep(15);
    const afterC2 = (await evaluate(`window.__dashao.getState()`)).driveSwitch;
    jumps.push(Math.hypot(afterC2.poseC.cx - beforeC2.poseD.cx, afterC2.poseC.cy - beforeC2.poseD.cy));

    s = await stepMs(160, 20);
    const beforeC3 = { poseC: s.driveSwitch.poseC, poseD: s.driveSwitch.poseD };

    // Click 3（再次飞行中途重定目标）
    await evaluate(`window.__dashao.clickLogical(${p.x}, ${p.y})`);
    await sleep(15);
    const afterC3 = (await evaluate(`window.__dashao.getState()`)).driveSwitch;
    jumps.push(Math.hypot(afterC3.poseC.cx - beforeC3.poseD.cx, afterC3.poseC.cy - beforeC3.poseD.cy));

    // 飞行途中注入旧盘迟到事件（必须被拦截丢弃）
    await evaluate(`(() => {
      window.__MOCK_DRIVE_CTRL__.emit('scan-error', { scanId: 1, root: 'C:\\\\', message: 'stale flight error' });
      window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: 1, root: 'D:\\\\' }));
    })()`);

    // 飞行落位
    s = await stepMs(800, 20);
    await sleep(25);
    if (!expectCacheHitOnFinal) {
      const finalSid = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
      await evaluate(`(() => {
        window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(expectedFixture)}, { scanId: ${finalSid}, root: ${JSON.stringify(expectedFixture.root)} }));
        window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${finalSid}, generation: 1, root: ${JSON.stringify(expectedFixture.root)}, evidenceReady: true });
      })()`);
      s = await stepMs(500, 20);
    } else {
      s = await evaluate(`window.__dashao.getState()`);
    }

    const maxJumpPx = Math.max(...jumps);
    assert(maxJumpPx < 1.5, `expected zero teleportation on rapid retarget, maxJump=${maxJumpPx}`);
    assert(s.driveSwitch.retargetCount >= 2, `expected retargetCount >= 2, got ${s.driveSwitch.retargetCount}`);
    assert(s.driveSwitch.phase === 'idle', `expected idle after settle, got ${s.driveSwitch.phase}`);
    assert(s.disk.key === expectedFinalKey, `expected final key ${expectedFinalKey}, got ${s.disk.key}`);
    assert(s.scan.status === 'complete' && s.scan.evidenceReady === true, `expected complete+ready, got ${s.scan.status}/${s.scan.evidenceReady}`);
    assert(s.center[0].B === expectedDisplayB, `expected final center ${expectedDisplayB}, got ${s.center[0].B}`);
    if (expectCacheHitOnFinal) {
      const totalStarts = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
      assert(totalStarts === 1, `3-drive C->D->E->C landing on cached C: must not start wasted scans, got ${totalStarts}`);
    }
    return {
      pass: true,
      retargetCount: s.driveSwitch.retargetCount,
      maxJumpPx: Number(maxJumpPx.toFixed(3)),
      finalDisk: s.disk.key,
      finalCenter: `${s.center[0].B} ${s.center[0].U}`,
    };
  }

  report.s6_midFlightReverseAndTripleClick = {
    twoDrive_C_D_C_D: await runTripleClickTest(BASE_DRIVES, 'D', FIXTURE_D, '412.6', false),
    threeDrive_C_D_E_C: await runTripleClickTest(THREE_DRIVES, 'C', FIXTURE_C, '284.5', true),
  };

  // =========================================================================
  // ⑦ AI 会话运行中 / 暂停未取消前锁切盘（点芯片零变化），取消后解锁可切
  // =========================================================================
  console.log('[Scenario 7] AI session active (running & paused) locks drive switch; cancel unlocks...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES, configuredAi: true });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip7 = st.topbar.pip.centerLogical;

  // 打开 AI 画布确认冒泡并启动分析（running）
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble.buttons.find((b) => b.key === 'start');
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(40);
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'confirmOk');
    if (!btn) throw new Error('missing confirmOk button on canvas confirming bubble: ' + JSON.stringify(s.bubble));
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(40);
  st = await stepMs(40, 20);
  assert(st.analysis.active === true && st.analysis.phase === 'running', `expected AI running, got ${JSON.stringify(st.analysis)}`);
  assert(st.driveSwitch.canSwitchDrive === false && st.driveSwitch.lockReason === 'ai_active', `expected ai_active lock, got ${JSON.stringify(st.driveSwitch)}`);
  assert(st.topbar.pip.locked === true && Math.abs(st.topbar.pip.alpha - 0.58) < 0.01, 'pip must dim while AI running');

  // 运行中点击芯片 & 直接 switchDrive 均零反应
  await evaluate(`window.__dashao.clickLogical(${pip7.x}, ${pip7.y})`);
  await evaluate(`window.__dashao.switchDrive()`);
  await sleep(20);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.driveSwitch.phase === 'idle' && st.driveSwitch.flightCount === 0 && st.disk.key === 'C' && st.analysis.phase === 'running', 'pip click while AI running must be zero-effect');

  // 暂停 AI（paused，未取消）仍锁切盘
  await evaluate(`document.querySelector('button[data-action="pause"]').click()`);
  await sleep(40);
  st = await stepMs(40, 20);
  assert(st.analysis.active === true && st.analysis.phase === 'paused', `expected AI paused, got ${JSON.stringify(st.analysis)}`);
  assert(st.driveSwitch.canSwitchDrive === false && st.driveSwitch.lockReason === 'ai_active', 'paused AI must still lock drive switch');
  await evaluate(`window.__dashao.clickLogical(${pip7.x}, ${pip7.y})`);
  await sleep(20);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.driveSwitch.phase === 'idle' && st.driveSwitch.flightCount === 0 && st.disk.key === 'C' && st.analysis.phase === 'paused', 'pip click while AI paused must be zero-effect');

  // 取消 AI 会话（通过暂停静态气泡「取消」→ 丢稿确认）→ 立刻解锁切盘并可切到 D:
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble && s.bubble.buttons.find((b) => b.key === 'cancel');
    if (!btn) throw new Error('missing cancel button on paused static bubble');
    window.__dashao.clickLogical(btn.r.x + btn.r.w / 2, btn.r.y + btn.r.h / 2);
  })()`);
  await sleep(20);
  await evaluate(`document.querySelector('button[data-action="cancel"]').click()`);
  await sleep(40);
  st = await stepMs(40, 20);
  assert(st.analysis.active === false, `expected AI inactive after cancel, got ${JSON.stringify(st.analysis)}`);
  assert(st.driveSwitch.canSwitchDrive === true && st.topbar.pip.locked === false && st.topbar.pip.alpha === 1, 'cancel must unlock drive switch');
  await evaluate(`window.__dashao.clickLogical(${pip7.x}, ${pip7.y})`);
  await sleep(20);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.driveSwitch.phase === 'flying' && st.driveSwitch.flightCount === 1 && st.disk.key === 'D', 'switching works immediately after AI cancel');

  report.s7_aiSessionLocksSwitchUntilCancel = {
    pass: true,
    lockedWhileRunning: true,
    lockedWhilePaused: true,
    unlockedAfterCancel: true,
  };

  // =========================================================================
  // ⑧ 切盘新盘证据 failed(truncated) 与 failed(missing_index)
  // =========================================================================
  console.log('[Scenario 8a] Drive switch -> failed(truncated): 0 autoRebuild, read-only terminal, AI locked, cache return preserves read-only...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES, configuredAi: true });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip8a = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip8a.x}, ${pip8a.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  const sid8a = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  const startCallsAfterD8a = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D_TRUNCATED)}, { scanId: ${sid8a}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sid8a}, generation: 1, root: 'D:\\\\', evidenceReady: false, reason: 'truncated' });
  })()`);
  st = await stepMs(200, 20);
  await sleep(25);
  st = await evaluate(`window.__dashao.getState()`);
  const startCallsAfterTrunc = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCallsAfterTrunc === startCallsAfterD8a && st.scan.autoRebuild.count === 0, `truncated must trigger 0 autoRebuild, got calls=${startCallsAfterTrunc}/${startCallsAfterD8a} count=${st.scan.autoRebuild.count}`);
  assert(st.scan.status === 'complete' && st.scan.evidenceFailed === true && st.scan.evidence.reason === 'truncated', 'expected truncated read-only terminal');
  assert(st.arcs.length === 5 && st.center[0].B === '412.6', `read-only terminal must keep 5 arcs and 412.6 GB, got ${st.arcs.length}/${st.center[0].B}`);
  assert(st.bubble && st.bubble.kind === 'evidenceFailed', `expected evidenceFailed bubble, got ${st.bubble && st.bubble.kind}`);
  assert(st.driveSwitch.canSwitchDrive === true && st.topbar.pip.locked === false, 'evidenceFailed terminal must unlock drive switch');

  // 点击锁死 AI 按钮 + action('start') 必须零 ai_prepare / 零 ai_start（对 D: 的 scanId 全程零调用）
  const aiCallsBeforeTruncClick = await evaluate(`window.__MOCK_DRIVE_CTRL__.aiCalls.length`);
  await evaluate(`(() => {
    const s = window.__dashao.getState();
    const lockedBtn = s.bubble.buttons.find((b) => b.key === 'start');
    if (lockedBtn) window.__dashao.clickLogical(lockedBtn.r.x + lockedBtn.r.w / 2, lockedBtn.r.y + lockedBtn.r.h / 2);
    window.__dashao.action('start');
  })()`);
  await sleep(30);
  const aiCallsAfterTruncClick = await evaluate(`window.__MOCK_DRIVE_CTRL__.aiCalls.length`);
  const aiCallsForTruncScan = await evaluate(`window.__MOCK_DRIVE_CTRL__.aiCalls.filter((c) => c.args && c.args.scanId === ${sid8a}).length`);
  assert(
    aiCallsAfterTruncClick === aiCallsBeforeTruncClick && aiCallsForTruncScan === 0,
    `locked AI on truncated drive must make ZERO AI IPC calls (before=${aiCallsBeforeTruncClick}, after=${aiCallsAfterTruncClick}, forTruncScan=${aiCallsForTruncScan})`,
  );

  // 决策 9：切走再切回 truncated 只读容量盘，必须命中缓存（零 start_scan、零自动补扫、仍显示只读终态）
  await evaluate(`window.__dashao.clickLogical(${pip8a.x}, ${pip8a.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  assert(st.disk.key === 'C' && st.scan.evidenceReady === true, 'switched back to ready C:');
  await evaluate(`window.__dashao.clickLogical(${pip8a.x}, ${pip8a.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  const startCallsAfterReadOnlyReturn = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCallsAfterReadOnlyReturn === startCallsAfterTrunc, 'returning to read-only evidenceFailed D: must hit cache with 0 start_scan');
  assert(st.disk.key === 'D' && st.scan.evidenceFailed === true && st.scan.evidence.reason === 'truncated' && st.bubble?.kind === 'evidenceFailed', 'restored truncated read-only terminal from cache');

  console.log('[Scenario 8b] Drive switch -> failed(missing_index): exactly 1 autoRebuild -> locked -> ready -> 0.38s settle...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const pip8b = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pip8b.x}, ${pip8b.y})`);
  await sleep(20);
  await stepMs(760, 20);
  await sleep(25);
  const sid8b1 = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  const startCallsBeforeRebuild = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sid8b1}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sid8b1}, generation: 1, root: 'D:\\\\', evidenceReady: false, reason: 'missing_index' });
  })()`);
  await sleep(30);
  st = await stepMs(80, 20);
  const startCallsAfterRebuild = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  assert(startCallsAfterRebuild === startCallsBeforeRebuild + 1, `missing_index must trigger exactly 1 autoRebuild (${startCallsBeforeRebuild} -> ${startCallsAfterRebuild})`);
  assert(st.scan.status === 'scanning' && st.scan.autoRebuild.active === true && st.scan.autoRebuild.count === 1, 'autoRebuild active');
  assert(st.driveSwitch.canSwitchDrive === false && st.topbar.pip.locked === true, 'pip must stay locked during autoRebuild');

  // 补扫轮点击芯片零反应
  const flightBeforeRbClick = st.driveSwitch.flightCount;
  await evaluate(`window.__dashao.clickLogical(${pip8b.x}, ${pip8b.y})`);
  st = await evaluate(`window.__dashao.getState()`);
  assert(st.driveSwitch.flightCount === flightBeforeRbClick && st.scan.autoRebuild.active === true, 'pip click during autoRebuild must be zero-effect');

  // 补扫完成且 evidence ready → 0.38s settling → 正常落定
  const sid8b2 = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  assert(sid8b2 === sid8b1 + 1, `expected rebuild scanId=${sid8b1 + 1}, got ${sid8b2}`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sid8b2}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sid8b2}, generation: 1, root: 'D:\\\\', evidenceReady: true });
  })()`);
  st = await stepMs(140, 20);
  assert(st.driveSwitch.phase === 'settling' && st.driveSwitch.settleKind === 'complete', `autoRebuild ready must run 0.38s settle, got ${st.driveSwitch.phase}:${st.driveSwitch.settleKind}`);
  st = await stepMs(300, 20);
  assert(st.driveSwitch.phase === 'idle' && st.scan.status === 'complete' && st.scan.evidenceReady === true && st.center[0].B === '412.6', 'autoRebuild settled cleanly');
  assert(st.scan.autoRebuild.count === 1 && st.scan.autoRebuild.active === false, 'autoRebuild count stayed exactly 1');

  report.s8_evidenceFailedTruncatedAndMissingIndex = {
    pass: true,
    truncated: { autoRebuildCount: 0, aiCallsForTruncScan, readOnlyCacheReturnZeroStartScan: true },
    missingIndex: { autoRebuildCount: 1, lockedDuringRebuild: true, settledTo: '412.6 GB' },
  };

  // =========================================================================
  // E) 切盘后扫盘报错 → scanError 确定出口 → 切回 C:（缓存命中）正常恢复
  // =========================================================================
  console.log('[Scenario E] Drive switch scan error recovery...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap(); window.__MOCK_DRIVE_CTRL__.rejectNextStart = '模拟权限拒绝：无法读取 D:\\\\';`);
  const pipE = st.topbar.pip.centerLogical;
  await evaluate(`window.__dashao.clickLogical(${pipE.x}, ${pipE.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  await sleep(30);
  st = await stepMs(300, 20);
  assert(st.driveSwitch.phase === 'idle' && st.disk.key === 'D' && st.scan.status === 'error', `expected D: error, got ${st.disk.key}/${st.scan.status}`);
  assert(st.bubble?.kind === 'scanError' && st.center[0].B === '--', 'error drive must show scanError and --');
  assert(st.driveSwitch.canSwitchDrive === true, 'error terminal must unlock drive switch');

  const callsBeforeRecover = await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`);
  await evaluate(`window.__dashao.clickLogical(${pipE.x}, ${pipE.y})`);
  await sleep(20);
  st = await stepMs(760, 20);
  assert(st.driveSwitch.phase === 'idle' && st.disk.key === 'C' && st.scan.status === 'complete' && st.center[0].B === '284.5', 'recovered cleanly to cached C:');
  assert((await evaluate(`window.__MOCK_DRIVE_CTRL__.startCalls.length`)) === callsBeforeRecover, 'recovery to cached C: must not rescan');
  report.sE_scanErrorRecovery = { pass: true, errorBubble: 'scanError', recoveredTo: 'C: 284.5 GB (cache hit)' };

  // =========================================================================
  // F) 宽屏拉伸（1360×620）贴边切盘轨迹校验
  // =========================================================================
  console.log('[Scenario F] Stretched wide 1360x620 pinned pip flight...');
  st = await bootToHome({ width: 1360, height: 620, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const widePip = st.topbar.pip.centerLogical;
  assert(widePip.x < 0, `expected left-pinned pip x < 0 on 1360x620, got ${widePip.x}`);
  await evaluate(`window.__dashao.clickLogical(${widePip.x}, ${widePip.y})`);
  await sleep(20);
  const stMidWide = await stepMs(360, 20);
  assert(stMidWide.driveSwitch.phase === 'flying' && stMidWide.driveSwitch.poseD.cx < 320, `expected stretched flight curve from pinned pip, cx=${stMidWide.driveSwitch.poseD.cx}`);
  await stepMs(400, 20);
  await sleep(25);
  const sidW = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
  await evaluate(`(() => {
    window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sidW}, root: 'D:\\\\' }));
    window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidW}, generation: 1, root: 'D:\\\\', evidenceReady: true });
  })()`);
  st = await stepMs(460, 20);
  assert(st.driveSwitch.phase === 'idle' && st.disk.key === 'D' && st.center[0].B === '412.6', 'stretched drive switch landed cleanly');
  report.sF_stretchedWide = {
    pass: true,
    pinnedPipLogicalX: widePip.x,
    midFlightPoseDCx: stMidWide.driveSwitch.poseD.cx,
    finalCenter: `${st.center[0].B} ${st.center[0].U}`,
  };

  // =========================================================================
  // G) 录制真实应用 30fps 切盘动画 MP4（verify/driveanim-app.mp4）
  // =========================================================================
  console.log('[Step G] Recording 30fps MP4...');
  st = await bootToHome({ width: 1280, height: 800, drives: BASE_DRIVES });
  await evaluate(`window.__MOCK_DRIVE_CTRL__.clearAutoMap()`);
  const framesDir = mkdtempSync(join(tmpdir(), 'driveanim-mp4-'));
  let frameIdx = 0;
  const captureFrames = async (count, stepMsEach) => {
    for (let i = 0; i < count; i++) {
      const buf = await shotFullCanvasBuffer();
      writeFileSync(join(framesDir, `frame_${String(++frameIdx).padStart(4, '0')}.png`), buf);
      await stepMs(stepMsEach, stepMsEach);
    }
  };
  try {
    const dt = 1000 / 30;
    const pipV = st.topbar.pip.centerLogical;
    await captureFrames(10, dt);
    await evaluate(`window.__dashao.clickLogical(${pipV.x}, ${pipV.y})`);
    await sleep(15);
    await captureFrames(24, dt); // 0.8s flight + land into scanning
    await sleep(20);
    const sidV = await evaluate(`window.__MOCK_DRIVE_CTRL__.getScanSeq()`);
    await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-progress', { scanId: ${sidV}, root: 'D:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 220000, mftTotal: 384200, visited: 220000, bytesSoFar: 0 })`);
    await captureFrames(10, dt); // scanning (locked)
    await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-complete', Object.assign({}, ${JSON.stringify(FIXTURE_D)}, { scanId: ${sidV}, root: 'D:\\\\' }))`);
    await captureFrames(12, dt); // preparing (90..99, locked)
    await evaluate(`window.__MOCK_DRIVE_CTRL__.emit('scan-enhanced', { scanId: ${sidV}, generation: 1, root: 'D:\\\\', evidenceReady: true })`);
    await captureFrames(20, dt); // 0.38s settling + settled D:
    await evaluate(`window.__dashao.clickLogical(${pipV.x}, ${pipV.y})`);
    await sleep(15);
    await captureFrames(32, dt); // 0.72s cached flight back to C: + steady C:

    const mp4Path = join(verifyDir, 'driveanim-app.mp4');
    const ff = spawnSync(
      'ffmpeg',
      [
        '-y',
        '-framerate',
        '30',
        '-i',
        join(framesDir, 'frame_%04d.png'),
        '-c:v',
        'libx264',
        '-pix_fmt',
        'yuv420p',
        '-crf',
        '18',
        '-movflags',
        '+faststart',
        mp4Path,
      ],
      { encoding: 'utf8' },
    );
    assert(ff.status === 0, `ffmpeg failed: ${ff.stderr}`);
    const mp4Stat = statSync(mp4Path);
    assert(mp4Stat.size > 10000, `mp4 unexpectedly small: ${mp4Stat.size}`);
    report.video = { path: 'verify/driveanim-app.mp4', frames: frameIdx, fps: 30, bytes: mp4Stat.size };
  } finally {
    try { rmSync(framesDir, { recursive: true, force: true }); } catch {}
  }

  assert(exceptions.length === 0, `unexpected page exceptions: ${exceptions.join('; ')}`);
  assert(consoleErrors.length === 0, `unexpected console errors: ${consoleErrors.join('; ')}`);
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  report.allPassed = true;

  writeFileSync(join(verifyDir, 'driveanim-verify-report.json'), JSON.stringify(report, null, 2));
  console.log('DRIVE_SWITCH_VERIFY_OK', JSON.stringify(report, null, 2));
} finally {
  try { ws.close(); } catch {}
  try { chrome.kill('SIGKILL'); } catch {}
  try { server.close(); } catch {}
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
