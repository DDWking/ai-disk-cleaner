// 启动小窗(380×420) → 完整主页(960×600) 展开丝滑度量化测量与录屏脚本（零 npm 依赖，Node 24 + Headless Chrome CDP + ffmpeg）
// 用法：node verify/measure-expand-smoothness.mjs before|after
//
// 设计原则：
// 1. Pass 1（纯遥测，零截屏开销）：真实 requestAnimationFrame 自由运行，完整记录展开 morph + 首页落稳期的
//    rAF 时间戳与帧间隔分布（avg/p50/p95/max/>34ms 个数）、单帧 JS 耗时、PerformanceObserver longtask、
//    canvas 尺寸重建次数、ResizeObserver/window.resize 触发次数、所有 Tauri 窗口 IPC 调用时刻与目标/瞬态中心漂移、
//    以及尺寸步进单调性。
// 2. Pass 2（视频录制 + Contact Strip）：使用 CDP Page.startScreencast（非阻塞 compositor 推帧，带单调时间戳）
//    捕获透明小窗 → 居中展开 → 960×600 首页全过程，按真实单调时间戳与窗口位置/尺寸合成为 1080×700 桌面视口
//    实时节奏 MP4（卡顿帧按真实停顿时长保留），并抽帧生成带中心十字准星与指标标注的 Contact Strip。

import http from 'node:http';
import { spawn, spawnSync } from 'node:child_process';
import {
  createReadStream,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const tag = (process.argv[2] || 'before').trim().toLowerCase();
if (!['before', 'after'].includes(tag)) {
  console.error('Usage: node verify/measure-expand-smoothness.mjs <before|after>');
  process.exit(2);
}

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const FIXTURE = {
  scanId: 1,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 15,
  unreadable: 0,
  incomplete: false,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 142,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 6,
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

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
};

const WORK_AREA = { x: 0, y: 0, width: 1920, height: 1040, centerX: 960, centerY: 520 };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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
  if (pathname === '/__compositor.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><html><body style="margin:0;background:#111"></body></html>');
    return;
  }
  if (pathname.endsWith('/')) pathname += 'index.html';
  const full = normalize(join(distRoot, pathname));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), `tauri-smooth-${tag}-`));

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
  { stdio: ['ignore', 'ignore', 'pipe'] },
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
  await sleep(100);
}

const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = rej;
});

let seq = 0;
const pending = new Map();
const eventListeners = new Map();
const exceptions = [];
const consoleErrors = [];

function onCdpEvent(method, fn) {
  if (!eventListeners.has(method)) eventListeners.set(method, new Set());
  eventListeners.get(method).add(fn);
  return () => eventListeners.get(method)?.delete(fn);
}

ws.onmessage = (ev) => {
  const msg = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
  if (msg.id && pending.has(msg.id)) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
    else p.resolve(msg.result);
    return;
  }
  if (msg.method === 'Runtime.exceptionThrown') {
    exceptions.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 600));
  } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description).join(' '));
  }
  const set = eventListeners.get(msg.method);
  if (set) {
    for (const fn of set) fn(msg.params);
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

async function setViewport(width, height, dpr = 1) {
  await send('Emulation.setDeviceMetricsOverride', {
    width: Math.max(1, Math.round(width)),
    height: Math.max(1, Math.round(height)),
    deviceScaleFactor: dpr,
    mobile: false,
  });
}

// 序列化且带真实浏览器视口变更的 CDP 窗口桥接：
// 当页面调用 Tauri 窗口 IPC（setPosition / setSize / set_window_bounds_centered / finalize_home_window）时，
// 通过 Runtime.addBinding 立即进入 Node 主控端，真实调用 Emulation.setDeviceMetricsOverride 调整 Chrome 视口
// 并记录每一条 OS 级窗口状态跃迁（含非原子 setPosition 与 setSize 拆步期间的瞬态中心偏移）。
let liveWinState = { x: 770, y: 310, w: 380, h: 420 };
let cdpResizeHistory = [];
let cdpResizeQueue = Promise.resolve();
let activeDpr = 1;

function resetLiveWinState(dpr = 1) {
  activeDpr = dpr;
  const cx = Math.round(WORK_AREA.width / dpr / 2);
  const cy = Math.round(WORK_AREA.height / dpr / 2);
  const x = Math.round(cx - 380 / 2);
  const y = Math.round(cy - 420 / 2);
  liveWinState = { x, y, w: 380, h: 420 };
  cdpResizeHistory = [
    {
      wallSec: Date.now() / 1000,
      monoMs: performance.now(),
      op: 'init',
      x,
      y,
      w: 380,
      h: 420,
      centerDriftX: 0,
      centerDriftY: 0,
    },
  ];
}

function recordWinTransition(op, x, y, w, h, extra = {}) {
  liveWinState = { x, y, w, h };
  const cx = x + w / 2;
  const cy = y + h / 2;
  const targetCx = WORK_AREA.width / activeDpr / 2;
  const targetCy = WORK_AREA.height / activeDpr / 2;
  cdpResizeHistory.push({
    wallSec: Date.now() / 1000,
    monoMs: performance.now(),
    op,
    x,
    y,
    w,
    h,
    centerDriftX: Number((cx - targetCx).toFixed(2)),
    centerDriftY: Number((cy - targetCy).toFixed(2)),
    ...extra,
  });
}

function computeCenteredRect(logicalW, logicalH) {
  const w = Math.max(1, Math.round(logicalW));
  const h = Math.max(1, Math.round(logicalH));
  const logicalWorkW = WORK_AREA.width / activeDpr;
  const logicalWorkH = WORK_AREA.height / activeDpr;
  const x = Math.round((logicalWorkW - w) / 2);
  const y = Math.round((logicalWorkH - h) / 2);
  return { x, y, w, h };
}

await send('Page.enable');
await send('Runtime.enable');
await send('Runtime.addBinding', { name: '__cdpWinRpc' });

onCdpEvent('Runtime.bindingCalled', (params) => {
  if (params.name !== '__cdpWinRpc') return;
  let req;
  try {
    req = JSON.parse(params.payload);
  } catch {
    return;
  }
  const { id, op, args } = req;
  const run = async () => {
    const t0 = performance.now();
    if (op === 'setPosition') {
      const x = Math.round(args.x);
      const y = Math.round(args.y);
      recordWinTransition('setPosition', x, y, liveWinState.w, liveWinState.h, {
        nonAtomicSplit: true,
      });
    } else if (op === 'setSize') {
      const w = Math.max(1, Math.round(args.width));
      const h = Math.max(1, Math.round(args.height));
      await setViewport(w, h, activeDpr);
      recordWinTransition('setSize', liveWinState.x, liveWinState.y, w, h, {
        cdpResizeMs: Number((performance.now() - t0).toFixed(2)),
      });
    } else if (op === 'setWindowBoundsCentered') {
      const rect = computeCenteredRect(args.width, args.height);
      if (rect.w !== liveWinState.w || rect.h !== liveWinState.h) {
        await setViewport(rect.w, rect.h, activeDpr);
      }
      recordWinTransition('set_window_bounds_centered', rect.x, rect.y, rect.w, rect.h, {
        atomic: true,
        cdpResizeMs: Number((performance.now() - t0).toFixed(2)),
      });
    } else if (op === 'finalizeHomeWindow') {
      const rect = computeCenteredRect(args.width, args.height);
      if (rect.w !== liveWinState.w || rect.h !== liveWinState.h) {
        await setViewport(rect.w, rect.h, activeDpr);
      }
      recordWinTransition('finalize_home_window', rect.x, rect.y, rect.w, rect.h, {
        atomic: true,
        cdpResizeMs: Number((performance.now() - t0).toFixed(2)),
      });
    }
    const costMs = Number((performance.now() - t0).toFixed(2));
    await send('Runtime.evaluate', {
      expression: `window.__cdpWinRpcResolve && window.__cdpWinRpcResolve(${id}, ${JSON.stringify({ ok: true, costMs, rect: liveWinState })})`,
    }).catch(() => {});
  };
  // 按真实 OS UI 线程消息泵语义顺序执行窗口变更
  cdpResizeQueue = cdpResizeQueue.then(run, run);
});

let preloadId = null;
async function installInstrumentedTauriPreload() {
  if (preloadId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: preloadId }).catch(() => {});
    preloadId = null;
  }
  const src = `(() => {
    const rpcCallbacks = new Map();
    let rpcSeq = 0;
    window.__cdpWinRpcResolve = (id, res) => {
      const fn = rpcCallbacks.get(id);
      if (fn) {
        rpcCallbacks.delete(id);
        fn(res);
      }
    };
    function callCdpWin(op, args) {
      const id = ++rpcSeq;
      return new Promise((resolve) => {
        rpcCallbacks.set(id, resolve);
        window.__cdpWinRpc(JSON.stringify({ id, op, args }));
      });
    }

    const telemetry = {
      rafFrames: [],
      canvasResizes: [],
      resizeObserverCalls: [],
      windowResizeEvents: [],
      longTasks: [],
      ipcCalls: [],
      stageTransitions: [],
    };
    window.__smoothTelemetry = telemetry;

    // 1. LongTask PerformanceObserver
    try {
      const po = new PerformanceObserver((list) => {
        for (const e of list.getEntries()) {
          telemetry.longTasks.push({
            startTime: Number(e.startTime.toFixed(2)),
            duration: Number(e.duration.toFixed(2)),
            name: e.name,
          });
        }
      });
      po.observe({ entryTypes: ['longtask'] });
    } catch {}

    // 2. Spy HTMLCanvasElement.prototype width / height setters
    for (const prop of ['width', 'height']) {
      const desc = Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, prop);
      if (desc && desc.set && desc.get) {
        Object.defineProperty(HTMLCanvasElement.prototype, prop, {
          configurable: true,
          enumerable: desc.enumerable,
          get() {
            return desc.get.call(this);
          },
          set(v) {
            const oldVal = desc.get.call(this);
            desc.set.call(this, v);
            const newVal = desc.get.call(this);
            if (oldVal !== newVal) {
              const st = window.__dashao ? window.__dashao.getState() : null;
              telemetry.canvasResizes.push({
                t: Number(performance.now().toFixed(2)),
                id: this.id || 'offscreen',
                prop,
                oldVal,
                newVal,
                stage: st ? st.stage : 'init',
                open: st?.startup?.open != null ? Number(st.startup.open.toFixed(4)) : null,
              });
            }
          },
        });
      }
    }

    // 3. Spy ResizeObserver callbacks
    if (typeof window.ResizeObserver === 'function') {
      const OrigRO = window.ResizeObserver;
      window.ResizeObserver = class InstrumentedResizeObserver extends OrigRO {
        constructor(cb) {
          super((entries, observer) => {
            const t0 = performance.now();
            const res = cb(entries, observer);
            const dur = performance.now() - t0;
            const st = window.__dashao ? window.__dashao.getState() : null;
            telemetry.resizeObserverCalls.push({
              t: Number(t0.toFixed(2)),
              durMs: Number(dur.toFixed(2)),
              stage: st ? st.stage : 'init',
              vpW: window.innerWidth,
              vpH: window.innerHeight,
            });
            return res;
          });
        }
      };
    }

    // 4. Spy window resize events
    window.addEventListener('resize', () => {
      const st = window.__dashao ? window.__dashao.getState() : null;
      telemetry.windowResizeEvents.push({
        t: Number(performance.now().toFixed(2)),
        stage: st ? st.stage : 'init',
        vpW: window.innerWidth,
        vpH: window.innerHeight,
      });
    }, true);

    // 5. Instrument requestAnimationFrame (measures exact vsync timestamps + JS frame work cost)
    const origRaf = window.requestAnimationFrame.bind(window);
    let lastRafTs = null;
    let lastStage = null;
    window.requestAnimationFrame = (cb) => {
      return origRaf((ts) => {
        const jsStart = performance.now();
        const prev = lastRafTs;
        const dtMs = prev == null ? 0 : ts - prev;
        lastRafTs = ts;
        try {
          cb(ts);
        } finally {
          const jsEnd = performance.now();
          const st = window.__dashao ? window.__dashao.getState() : null;
          const stageName = st ? st.stage : 'init';
          if (stageName !== lastStage) {
            telemetry.stageTransitions.push({
              t: Number(ts.toFixed(2)),
              wallSec: Date.now() / 1000,
              from: lastStage,
              to: stageName,
              open: st?.startup?.open ?? null,
            });
            lastStage = stageName;
          }
          const m = st?.stageMetrics || null;
          let logoCenterOffsetX = null;
          let logoCenterOffsetY = null;
          if (st?.startup && m) {
            const lsx = m.stageX + st.startup.cx * m.viewScale;
            const lsy = m.stageY + st.startup.cy * m.viewScale;
            logoCenterOffsetX = Number((lsx - m.vpW / 2).toFixed(2));
            logoCenterOffsetY = Number((lsy - m.vpH / 2).toFixed(2));
          }
          telemetry.rafFrames.push({
            ts: Number(ts.toFixed(2)),
            wallSec: Date.now() / 1000,
            dtMs: Number(dtMs.toFixed(2)),
            jsMs: Number((jsEnd - jsStart).toFixed(2)),
            stage: stageName,
            open: st?.startup?.open != null ? Number(st.startup.open.toFixed(4)) : null,
            backdropAlpha: st ? Number((st.backdropAlpha ?? 0).toFixed(3)) : null,
            vpW: window.innerWidth,
            vpH: window.innerHeight,
            canvasW: document.getElementById('stage')?.width || 0,
            canvasH: document.getElementById('stage')?.height || 0,
            logoCenterOffsetX,
            logoCenterOffsetY,
            rOut: st?.startup?.radius != null ? Number(st.startup.radius.toFixed(2)) : null,
          });
        }
      });
    };

    // 6. Mock window.__TAURI__ wired to real CDP viewport resize
    const listeners = new Map();
    let scanSeq = 0;
    const state = {
      drives: ${JSON.stringify(realDrives)},
      lastScanPath: null,
      stopCalls: 0,
      size: { width: 380, height: 420 },
      pos: { x: 770, y: 310 },
      minSize: null,
      resizable: false,
      shadow: false,
      backgroundColor: [0, 0, 0, 0],
      visible: false,
    };
    const recordIpc = (fn, args, startMs, endMs) => {
      const st = window.__dashao ? window.__dashao.getState() : null;
      telemetry.ipcCalls.push({
        fn,
        args,
        startMs: Number(startMs.toFixed(2)),
        endMs: Number(endMs.toFixed(2)),
        rttMs: Number((endMs - startMs).toFixed(2)),
        stage: st ? st.stage : 'init',
        open: st?.startup?.open != null ? Number(st.startup.open.toFixed(4)) : null,
      });
    };

    class LogicalSize { constructor(w, h) { this.type = 'Logical'; this.width = w; this.height = h; } }
    class PhysicalSize { constructor(w, h) { this.type = 'Physical'; this.width = w; this.height = h; } }
    class LogicalPosition { constructor(x, y) { this.type = 'Logical'; this.x = x; this.y = y; } }
    class PhysicalPosition { constructor(x, y) { this.type = 'Physical'; this.x = x; this.y = y; } }

    const winObj = {
      label: 'main',
      minimize: async () => {},
      toggleMaximize: async () => {},
      isMaximized: async () => {
        const t0 = performance.now();
        await Promise.resolve();
        recordIpc('isMaximized', {}, t0, performance.now());
        return false;
      },
      close: async () => {},
      startDragging: async () => {},
      show: async () => {
        const t0 = performance.now();
        state.visible = true;
        recordIpc('show', {}, t0, performance.now());
      },
      center: async () => {},
      scaleFactor: async () => window.devicePixelRatio || 1,
      setSize: async (sz) => {
        const t0 = performance.now();
        const isPhys = sz.type === 'Physical' || Boolean(sz.Physical);
        const sf = isPhys ? (window.devicePixelRatio || 1) : 1;
        const rawW = sz.width ?? sz.Physical?.width ?? sz.Logical?.width;
        const rawH = sz.height ?? sz.Physical?.height ?? sz.Logical?.height;
        const w = Math.round(rawW / sf);
        const h = Math.round(rawH / sf);
        state.size = { width: w, height: h };
        await callCdpWin('setSize', { width: w, height: h });
        recordIpc('setSize', { width: w, height: h, rawW, rawH, isPhys }, t0, performance.now());
      },
      setPosition: async (p) => {
        const t0 = performance.now();
        const isPhys = p.type === 'Physical' || Boolean(p.Physical);
        const sf = isPhys ? (window.devicePixelRatio || 1) : 1;
        const rawX = p.x ?? p.Physical?.x ?? p.Logical?.x;
        const rawY = p.y ?? p.Physical?.y ?? p.Logical?.y;
        const x = Math.round(rawX / sf);
        const y = Math.round(rawY / sf);
        state.pos = { x, y };
        await callCdpWin('setPosition', { x, y });
        recordIpc('setPosition', { x, y, rawX, rawY, isPhys }, t0, performance.now());
      },
      setMinSize: async (sz) => {
        const t0 = performance.now();
        state.minSize = sz ? { width: sz.width ?? sz.Logical?.width, height: sz.height ?? sz.Logical?.height } : null;
        recordIpc('setMinSize', state.minSize, t0, performance.now());
      },
      setResizable: async (v) => {
        const t0 = performance.now();
        state.resizable = Boolean(v);
        recordIpc('setResizable', Boolean(v), t0, performance.now());
      },
      setShadow: async (v) => {
        const t0 = performance.now();
        state.shadow = Boolean(v);
        recordIpc('setShadow', Boolean(v), t0, performance.now());
      },
      setBackgroundColor: async (c) => {
        const t0 = performance.now();
        state.backgroundColor = c;
        recordIpc('setBackgroundColor', c, t0, performance.now());
      },
    };

    window.__mockTauri = {
      state,
      emit: (name, payload) => {
        const arr = listeners.get(name) || [];
        for (const fn of arr) fn({ event: name, payload });
      },
    };
    window.__TAURI__ = {
      dpi: { LogicalSize, PhysicalSize, LogicalPosition, PhysicalPosition },
      core: {
        invoke: async (cmd, args = {}) => {
          const t0 = performance.now();
          if (cmd === 'list_drives') return state.drives;
          if (cmd === 'start_scan') {
            scanSeq += 1;
            state.lastScanPath = args.path || 'C:\\\\';
            return { scanId: scanSeq, root: state.lastScanPath };
          }
          if (cmd === 'stop_scan') {
            state.stopCalls += 1;
            return true;
          }
          if (cmd === 'set_window_bounds_centered') {
            const sf = window.devicePixelRatio || 1;
            const w = Number(args.width ?? args.logicalWidth ?? 960);
            const h = Number(args.height ?? args.logicalHeight ?? 600);
            const x = Math.round((1920 / sf - w) / 2);
            const y = Math.round((1040 / sf - h) / 2);
            state.pos = { x, y };
            state.size = { width: w, height: h };
            await callCdpWin('setWindowBoundsCentered', { width: w, height: h });
            recordIpc('set_window_bounds_centered', { width: w, height: h, x, y }, t0, performance.now());
            return { ok: true, x, y, width: w, height: h };
          }
          if (cmd === 'finalize_home_window') {
            const sf = window.devicePixelRatio || 1;
            const w = Number(args.width ?? 960);
            const h = Number(args.height ?? 600);
            const minW = Number(args.minWidth ?? args.min_width ?? 720);
            const minH = Number(args.minHeight ?? args.min_height ?? 450);
            const x = Math.round((1920 / sf - w) / 2);
            const y = Math.round((1040 / sf - h) / 2);
            state.pos = { x, y };
            state.size = { width: w, height: h };
            state.minSize = { width: minW, height: minH };
            state.resizable = true;
            state.shadow = true;
            state.backgroundColor = args.backgroundColor ?? args.background_color ?? '#f3f0e8';
            await callCdpWin('finalizeHomeWindow', { width: w, height: h });
            recordIpc('finalize_home_window', { width: w, height: h, minW, minH }, t0, performance.now());
            return { ok: true, x, y, width: w, height: h };
          }
          if (cmd === 'plugin:webview|set_webview_background_color') {
            recordIpc('webviewSetBackgroundColor', args.value, t0, performance.now());
            return null;
          }
          return null;
        },
      },
      event: {
        listen: async (name, cb) => {
          if (!listeners.has(name)) listeners.set(name, []);
          listeners.get(name).push(cb);
          return () => {
            const arr = listeners.get(name) || [];
            const i = arr.indexOf(cb);
            if (i >= 0) arr.splice(i, 1);
          };
        },
      },
      window: {
        getCurrentWindow: () => winObj,
        currentMonitor: async () => ({
          name: 'MockMonitor1',
          scaleFactor: window.devicePixelRatio || 1,
          position: new PhysicalPosition(0, 0),
          size: new PhysicalSize(1920, 1080),
          workArea: {
            position: new PhysicalPosition(0, 0),
            size: new PhysicalSize(1920, 1040),
          },
        }),
        primaryMonitor: async () => null,
      },
      webviewWindow: {
        getCurrentWebviewWindow: () => ({
          label: 'main',
          setBackgroundColor: async (c) => {
            const t0 = performance.now();
            state.backgroundColor = c;
            recordIpc('webviewWindow.setBackgroundColor', c, t0, performance.now());
          },
        }),
      },
    };
  })();`;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: src });
  preloadId = r.identifier;
}

function summarizeIntervals(values) {
  if (!values.length) {
    return { count: 0, avg: 0, p50: 0, p95: 0, p99: 0, max: 0, min: 0, gt20ms: 0, gt34ms: 0, gt50ms: 0 };
  }
  const sorted = values.slice().sort((a, b) => a - b);
  const pick = (p) => sorted[Math.min(sorted.length - 1, Math.floor(p * (sorted.length - 1)))];
  const sum = values.reduce((a, b) => a + b, 0);
  return {
    count: values.length,
    avg: Number((sum / values.length).toFixed(2)),
    min: Number(sorted[0].toFixed(2)),
    p50: Number(pick(0.5).toFixed(2)),
    p95: Number(pick(0.95).toFixed(2)),
    p99: Number(pick(0.99).toFixed(2)),
    max: Number(sorted[sorted.length - 1].toFixed(2)),
    gt20ms: values.filter((v) => v > 20).length,
    gt34ms: values.filter((v) => v > 34).length,
    gt50ms: values.filter((v) => v > 50).length,
  };
}

async function runStartupFlow({ recordScreencast = false, dpr = 1 }) {
  resetLiveWinState(dpr);
  await setViewport(380, 420, dpr);
  await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });

  const screencastFrames = [];
  let unsubScreencast = null;
  if (recordScreencast) {
    unsubScreencast = onCdpEvent('Page.screencastFrame', (params) => {
      screencastFrames.push({
        wallSec: Date.now() / 1000,
        monoMs: performance.now(),
        cdpTimestamp: params.metadata?.timestamp ?? null,
        width: params.metadata?.deviceWidth ?? liveWinState.w,
        height: params.metadata?.deviceHeight ?? liveWinState.h,
        winRect: { ...liveWinState },
        data: params.data,
      });
      send('Page.screencastFrameAck', { sessionId: params.sessionId }).catch(() => {});
    });
  }

  await send('Page.navigate', { url: `${baseUrl}/` });
  for (let i = 0; i < 120; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(25);
  }
  await evaluate('window.__dashao.ready.then(() => true)');

  // 真实时间流逝下模拟快速 MFT 扫描（25% → 65% → complete），触发补完后进入 1.1s 展开 morph
  await sleep(160);
  await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 30000, mftTotal: 100000, visited: 6 })`);
  await sleep(180);

  if (recordScreencast) {
    await send('Page.startScreencast', {
      format: 'png',
      everyNthFrame: 1,
    });
  }

  await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 72000, mftTotal: 100000, visited: 11 })`);
  await sleep(140);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);

  // 等待进入 home 后再多录 450ms（覆盖 finalizeHomeWindowMode 尾部收尾）
  let homeAt = null;
  const deadline = performance.now() + 9000;
  while (performance.now() < deadline) {
    const st = await evaluate('window.__dashao.getState().stage');
    if (st === 'home') {
      if (homeAt == null) homeAt = performance.now();
      if (performance.now() - homeAt >= 450) break;
    }
    await sleep(40);
  }

  if (recordScreencast) {
    await send('Page.stopScreencast').catch(() => {});
    if (unsubScreencast) unsubScreencast();
  }
  await cdpResizeQueue;

  const telemetry = await evaluate('window.__smoothTelemetry');
  const finalState = await evaluate('window.__dashao.getState()');
  const resizeHistory = cdpResizeHistory.slice();
  return { telemetry, finalState, resizeHistory, screencastFrames };
}

function analyzeTelemetry(telemetry, resizeHistory) {
  const frames = telemetry.rafFrames;
  const morphStartIdx = frames.findIndex((f) => f.stage === 'morph');
  let homeStartIdx = frames.findIndex((f, i) => i > morphStartIdx && f.stage === 'home');
  if (homeStartIdx < 0) homeStartIdx = frames.length;

  // 展开窗口：从 morph 首帧 到 home 首帧后 250ms（覆盖尾部收尾）
  const morphStartTs = morphStartIdx >= 0 ? frames[morphStartIdx].ts : 0;
  const homeStartTs = homeStartIdx < frames.length ? frames[homeStartIdx].ts : (frames[frames.length - 1]?.ts || 0);
  const tailEndTs = homeStartTs + 250;

  const morphOnlyFrames = morphStartIdx >= 0
    ? frames.slice(morphStartIdx, homeStartIdx)
    : [];
  const morphAndTailFrames = morphStartIdx >= 0
    ? frames.filter((f, i) => i >= morphStartIdx && f.ts <= tailEndTs)
    : [];

  // 跳过首帧跨阶段前的 dt？不跳过，morph 首帧的 dt 就是从最后一帧 splash 到首帧 morph 的间隔，必须算在内！
  const morphDts = morphOnlyFrames.map((f) => f.dtMs).filter((d) => d > 0);
  const morphAndTailDts = morphAndTailFrames.map((f) => f.dtMs).filter((d) => d > 0);
  const morphJs = morphOnlyFrames.map((f) => f.jsMs);
  const morphAndTailJs = morphAndTailFrames.map((f) => f.jsMs);

  // 找出所有 >24ms 的帧（详细定位卡在哪几帧、当时在干嘛）
  const jankFrames = morphAndTailFrames
    .map((f, idx) => ({ idx, ...f }))
    .filter((f) => f.dtMs > 24)
    .sort((a, b) => b.dtMs - a.dtMs);

  const morphCanvasResizes = telemetry.canvasResizes.filter(
    (r) => r.t >= morphStartTs - 5 && r.t <= tailEndTs,
  );
  const stageCanvasResizes = morphCanvasResizes.filter((r) => r.id === 'stage');
  const morphROCalls = telemetry.resizeObserverCalls.filter(
    (r) => r.t >= morphStartTs - 5 && r.t <= tailEndTs,
  );
  const morphWinResizes = telemetry.windowResizeEvents.filter(
    (r) => r.t >= morphStartTs - 5 && r.t <= tailEndTs,
  );
  const morphIpcs = telemetry.ipcCalls.filter(
    (c) => c.startMs >= morphStartTs - 5 && c.startMs <= tailEndTs,
  );
  const morphLongTasks = telemetry.longTasks.filter(
    (lt) => lt.startTime >= morphStartTs - 5 && lt.startTime <= tailEndTs,
  );

  // 统计 IPC 拆分与瞬态中心偏移 & 尺寸单调性
  const ipcByFn = {};
  for (const c of morphIpcs) ipcByFn[c.fn] = (ipcByFn[c.fn] || 0) + 1;

  const morphTransitions = resizeHistory.filter((h) => h.op !== 'init');
  const nonAtomicSplits = morphTransitions.filter((h) => h.nonAtomicSplit).length;
  let maxTransientCenterDriftX = 0;
  let maxTransientCenterDriftY = 0;
  let maxAtomicCenterDriftX = 0;
  let maxAtomicCenterDriftY = 0;
  let sizeRegressions = 0;
  let prevW = 0;
  let prevH = 0;
  for (const h of morphTransitions) {
    maxTransientCenterDriftX = Math.max(maxTransientCenterDriftX, Math.abs(h.centerDriftX));
    maxTransientCenterDriftY = Math.max(maxTransientCenterDriftY, Math.abs(h.centerDriftY));
    if (!h.nonAtomicSplit) {
      maxAtomicCenterDriftX = Math.max(maxAtomicCenterDriftX, Math.abs(h.centerDriftX));
      maxAtomicCenterDriftY = Math.max(maxAtomicCenterDriftY, Math.abs(h.centerDriftY));
    }
    if (h.w < prevW || h.h < prevH) sizeRegressions += 1;
    prevW = h.w;
    prevH = h.h;
  }

  let maxLogoOffsetX = 0;
  let maxLogoOffsetY = 0;
  for (const f of morphOnlyFrames) {
    if (f.logoCenterOffsetX != null) maxLogoOffsetX = Math.max(maxLogoOffsetX, Math.abs(f.logoCenterOffsetX));
    if (f.logoCenterOffsetY != null) maxLogoOffsetY = Math.max(maxLogoOffsetY, Math.abs(f.logoCenterOffsetY));
  }

  const morphDurationMs = Number((homeStartTs - morphStartTs).toFixed(1));

  return {
    morphStartTs,
    homeStartTs,
    morphDurationMs,
    morphFrameCount: morphOnlyFrames.length,
    morphAndTailFrameCount: morphAndTailFrames.length,
    morphIntervalsMs: summarizeIntervals(morphDts),
    morphAndTailIntervalsMs: summarizeIntervals(morphAndTailDts),
    morphJsMs: summarizeIntervals(morphJs),
    morphAndTailJsMs: summarizeIntervals(morphAndTailJs),
    longTaskCount: morphLongTasks.length,
    longTasks: morphLongTasks,
    canvasResizeTotalOps: morphCanvasResizes.length,
    stageCanvasResizeOps: stageCanvasResizes.length,
    resizeObserverCount: morphROCalls.length,
    resizeObserverTotalMs: Number(morphROCalls.reduce((s, r) => s + r.durMs, 0).toFixed(2)),
    windowResizeEventCount: morphWinResizes.length,
    ipcTotalCount: morphIpcs.length,
    ipcByFn,
    nonAtomicPositionSizeSplits: nonAtomicSplits,
    maxTransientCenterDriftPx: { x: maxTransientCenterDriftX, y: maxTransientCenterDriftY },
    maxSettledCenterDriftPx: { x: maxAtomicCenterDriftX, y: maxAtomicCenterDriftY },
    maxLogoViewportOffsetPx: { x: maxLogoOffsetX, y: maxLogoOffsetY },
    sizeRegressions,
    worstJankFrames: jankFrames.slice(0, 15),
    stageTransitions: telemetry.stageTransitions,
    morphFramesSample: morphAndTailFrames.map((f, i) => ({
      i,
      tRelMs: Number((f.ts - morphStartTs).toFixed(1)),
      dtMs: f.dtMs,
      jsMs: f.jsMs,
      stage: f.stage,
      open: f.open,
      vp: `${f.vpW}x${f.vpH}`,
      canvas: `${f.canvasW}x${f.canvasH}`,
      logoOffX: f.logoCenterOffsetX,
      logoOffY: f.logoCenterOffsetY,
    })),
  };
}

// 将 screencast 帧合成到统一 1080×700 桌面视口 PNG，并生成 MP4 + Contact Strip
async function renderVideoAndStrip(screencastFrames, telemetry, resizeHistory, labelTag) {
  if (!screencastFrames.length) {
    throw new Error('No screencast frames captured');
  }
  // 把录制帧限定在 morph 前 350ms 到 home 后 420ms
  const morphT = telemetry.stageTransitions.find((x) => x.to === 'morph');
  const homeT = telemetry.stageTransitions.find((x) => x.to === 'home');
  const morphWall = morphT ? morphT.wallSec : screencastFrames[0].wallSec;
  const homeWall = homeT ? homeT.wallSec : screencastFrames[screencastFrames.length - 1].wallSec;
  const startWall = morphWall - 0.35;
  const endWall = homeWall + 0.42;

  let selected = screencastFrames.filter((f) => f.wallSec >= startWall && f.wallSec <= endWall);
  if (selected.length < 4) selected = screencastFrames.slice();

  // 对齐单调时间戳（以第一帧为 0ms）
  const baseTs = selected[0].cdpTimestamp != null ? selected[0].cdpTimestamp : selected[0].wallSec;
  const enriched = selected.map((f, idx) => {
    const tSec = (f.cdpTimestamp != null ? f.cdpTimestamp : f.wallSec) - baseTs;
    const prevSec = idx > 0
      ? ((selected[idx - 1].cdpTimestamp != null ? selected[idx - 1].cdpTimestamp : selected[idx - 1].wallSec) - baseTs)
      : tSec;
    const dtMs = idx > 0 ? Math.max(1, (tSec - prevSec) * 1000) : 16.7;
    // 匹配最近的 rAF 状态（stage / open）
    let nearestRaf = null;
    let bestDiff = Infinity;
    for (const rf of telemetry.rafFrames) {
      const d = Math.abs(rf.wallSec - f.wallSec);
      if (d < bestDiff) {
        bestDiff = d;
        nearestRaf = rf;
      }
    }
    const cx = f.winRect.x + f.winRect.w / 2;
    const cy = f.winRect.y + f.winRect.h / 2;
    return {
      idx,
      tMs: Number((tSec * 1000).toFixed(1)),
      dtMs: Number(dtMs.toFixed(1)),
      winRect: f.winRect,
      imgW: f.width,
      imgH: f.height,
      centerDriftX: Number((cx - WORK_AREA.centerX).toFixed(1)),
      centerDriftY: Number((cy - WORK_AREA.centerY).toFixed(1)),
      stage: nearestRaf?.stage || 'unknown',
      open: nearestRaf?.open ?? null,
      data: f.data,
    };
  });

  // 导航到干净空白页用 Canvas 合成固定 1080×700 桌面视口帧（含细格桌面背景、显示器中心准星、顶部 HUD 时间戳与卡顿标尺）
  await setViewport(1080, 700, 1);
  await send('Emulation.setDefaultBackgroundColorOverride', {});
  await send('Page.navigate', { url: `${baseUrl}/__compositor.html` });
  await sleep(80);

  const frameTmpDir = mkdtempSync(join(tmpdir(), `smooth-frames-${labelTag}-`));
  const compositedFiles = [];
  const compositedB64 = [];

  for (let i = 0; i < enriched.length; i++) {
    const f = enriched[i];
    const b64Out = await evaluate(`(async () => {
      const W = 1080, H = 700, HUD_H = 44;
      const c = document.createElement('canvas');
      c.width = W; c.height = H;
      const ctx = c.getContext('2d');

      // 柔和桌面格子底色，清楚区分透明小窗与暖白实底
      const cell = 20;
      for (let y = HUD_H; y < H; y += cell) {
        for (let x = 0; x < W; x += cell) {
          ctx.fillStyle = (((x / cell) + ((y - HUD_H) / cell)) % 2 === 0) ? '#d9dfe6' : '#e6ebf0';
          ctx.fillRect(x, y, cell, cell);
        }
      }

      // 窗口区域在 1080×700 桌面视口中的位置（中心锚在 (540, HUD_H + (H - HUD_H)/2) = (540, 372)）
      const deskCenterX = W / 2;
      const deskCenterY = HUD_H + (H - HUD_H) / 2;
      const wx = Math.round(deskCenterX + (${f.winRect.x} - ${WORK_AREA.centerX}));
      const wy = Math.round(deskCenterY + (${f.winRect.y} - ${WORK_AREA.centerY}));

      const im = await new Promise((res, rej) => {
        const img = new Image();
        img.onload = () => res(img);
        img.onerror = rej;
        img.src = 'data:image/png;base64,${f.data}';
      });

      // 绘制窗口边框参考线（细虚线标出实际 OS 窗口矩形，方便观察透明窗范围与展开边缘）
      ctx.save();
      ctx.strokeStyle = 'rgba(24, 24, 23, 0.24)';
      ctx.lineWidth = 1;
      ctx.setLineDash([4, 4]);
      ctx.strokeRect(wx - 0.5, wy - 0.5, ${f.winRect.w} + 1, ${f.winRect.h} + 1);
      ctx.restore();

      ctx.drawImage(im, wx, wy, ${f.winRect.w}, ${f.winRect.h});

      // 显示器中心十字准星（短线在外侧，不遮挡 Logo 内部，便于一眼看出是否同心）
      ctx.save();
      ctx.strokeStyle = 'rgba(242, 84, 8, 0.45)';
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(deskCenterX, HUD_H + 4); ctx.lineTo(deskCenterX, HUD_H + 18);
      ctx.moveTo(deskCenterX, H - 18); ctx.lineTo(deskCenterX, H - 4);
      ctx.moveTo(4, deskCenterY); ctx.lineTo(18, deskCenterY);
      ctx.moveTo(W - 18, deskCenterY); ctx.lineTo(W - 4, deskCenterY);
      ctx.stroke();
      ctx.restore();

      // 顶部 HUD 状态条（单调时间戳 + 帧间隔 + 阶段 + 窗口矩形 + 中心漂移）
      ctx.fillStyle = '#181817';
      ctx.fillRect(0, 0, W, HUD_H);
      const isJank = ${f.dtMs} > 34;
      ctx.fillStyle = isJank ? '#ff5f40' : '#f3f0e8';
      ctx.font = '600 13px "Consolas", "Segoe UI", monospace';
      const openTxt = ${f.open == null ? 'null' : f.open} === null ? '-' : Number(${f.open ?? 0}).toFixed(2);
      ctx.fillText(
        '[${labelTag.toUpperCase()}] #' + String(${i}).padStart(3, '0') +
        '  t=' + (${f.tMs}).toFixed(1) + 'ms  dt=' + (${f.dtMs}).toFixed(1) + 'ms' + (isJank ? ' [JANK>34ms]' : '') +
        '  stage=${f.stage}  open=' + openTxt +
        '  win=${f.winRect.w}x${f.winRect.h}@(${f.winRect.x},${f.winRect.y})' +
        '  drift=(${f.centerDriftX},${f.centerDriftY})px',
        14,
        27
      );
      return c.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '');
    })()`);
    const filePath = join(frameTmpDir, `frame_${String(i).padStart(4, '0')}.png`);
    writeFileSync(filePath, Buffer.from(b64Out, 'base64'));
    compositedFiles.push({ path: filePath, tMs: f.tMs, dtMs: f.dtMs, stage: f.stage, open: f.open, winRect: f.winRect });
    compositedB64.push({ ...f, b64: b64Out });
  }

  // 生成 ffmpeg concat 列表（按真实单调时间戳保持每帧停留时长）
  const concatLines = [];
  for (let i = 0; i < compositedFiles.length; i++) {
    const durSec = i < compositedFiles.length - 1
      ? Math.max(0.008, (compositedFiles[i + 1].tMs - compositedFiles[i].tMs) / 1000)
      : 0.25;
    concatLines.push(`file '${compositedFiles[i].path.replace(/\\/g, '/')}'`);
    concatLines.push(`duration ${durSec.toFixed(4)}`);
  }
  concatLines.push(`file '${compositedFiles[compositedFiles.length - 1].path.replace(/\\/g, '/')}'`);
  const concatPath = join(frameTmpDir, 'frames.txt');
  writeFileSync(concatPath, concatLines.join('\n'), 'utf8');

  const mp4Path = join(verifyDir, `smooth-expand-${labelTag}.mp4`);
  const ff = spawnSync(
    'ffmpeg',
    [
      '-y',
      '-f', 'concat',
      '-safe', '0',
      '-i', concatPath,
      '-vf', 'fps=60,format=yuv420p',
      '-c:v', 'libx264',
      '-preset', 'medium',
      '-crf', '18',
      '-movflags', '+faststart',
      mp4Path,
    ],
    { encoding: 'utf8' },
  );
  if (ff.status !== 0) {
    throw new Error(`ffmpeg failed (${ff.status}): ${ff.stderr}`);
  }

  // 挑选 12 帧生成 Contact Strip（覆盖 splash 末帧、morph 均匀进度、以及最卡帧、home 首帧）
  const pickIndices = new Set([0, compositedB64.length - 1]);
  const step = Math.max(1, (compositedB64.length - 1) / 9);
  for (let k = 1; k <= 8; k++) pickIndices.add(Math.min(compositedB64.length - 1, Math.round(k * step)));
  // 加入最卡的两帧
  const sortedByDt = compositedB64.slice(1).sort((a, b) => b.dtMs - a.dtMs);
  for (const jf of sortedByDt.slice(0, 2)) pickIndices.add(jf.idx);
  const stripItems = Array.from(pickIndices).sort((a, b) => a - b).slice(0, 12).map((idx) => compositedB64[idx]);

  const stripDataUrl = await evaluate(`(async () => {
    const items = ${JSON.stringify(stripItems.map((it) => ({
      label: '#' + it.idx + ' t=' + it.tMs + 'ms dt=' + it.dtMs + 'ms ' + it.stage + (it.open != null ? ' o=' + it.open.toFixed(2) : '') + ' ' + it.winRect.w + 'x' + it.winRect.h,
      jank: it.dtMs > 34,
      src: 'data:image/png;base64,' + it.b64,
    })))};
    const imgs = await Promise.all(items.map((it) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res({ ...it, im });
      im.onerror = rej;
      im.src = it.src;
    })));
    const cols = 4;
    const rows = Math.ceil(imgs.length / cols);
    const tw = 360, th = 234, pad = 12, capH = 24;
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#201f1d';
    ctx.fillRect(0, 0, c.width, c.height);
    imgs.forEach((it, i) => {
      const col = i % cols;
      const row = Math.floor(i / cols);
      const x = pad + col * (tw + pad);
      const y = pad + row * (th + capH + pad);
      ctx.drawImage(it.im, x, y, tw, th);
      ctx.fillStyle = it.jank ? '#4a1812' : '#2d2b28';
      ctx.fillRect(x, y + th, tw, capH);
      ctx.fillStyle = it.jank ? '#ff8b73' : '#f3f0e8';
      ctx.font = '600 11px "Consolas", "Segoe UI", monospace';
      ctx.fillText(it.label, x + 6, y + th + 16);
    });
    return c.toDataURL('image/png');
  })()`);
  const stripPath = join(verifyDir, `smooth-expand-${labelTag}-strip.png`);
  writeFileSync(stripPath, Buffer.from(stripDataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));

  try { rmSync(frameTmpDir, { recursive: true, force: true }); } catch {}

  const scDts = enriched.slice(1).map((f) => f.dtMs);
  return {
    mp4Path,
    stripPath,
    capturedFrameCount: enriched.length,
    screencastIntervalsMs: summarizeIntervals(scDts),
  };
}

const output = {
  tag,
  timestamp: new Date().toISOString(),
  method: 'Headless Chrome CDP real-time rAF + real Emulation.setDeviceMetricsOverride per window resize IPC + Page.startScreencast monotonic recording',
  pass1Telemetry1x: null,
  pass1Telemetry15x: null,
  pass2Video: null,
  exceptions: [],
  consoleErrors: [],
};

try {
  await installInstrumentedTauriPreload();

  console.log(`[${tag}] Pass 1A: pure telemetry @ DPR=1.0 (zero screenshot overhead)...`);
  const run1x = await runStartupFlow({ recordScreencast: false, dpr: 1 });
  output.pass1Telemetry1x = analyzeTelemetry(run1x.telemetry, run1x.resizeHistory);

  console.log(`[${tag}] Pass 1B: pure telemetry @ DPR=1.5 (Windows 150% DPI scaling)...`);
  const run15x = await runStartupFlow({ recordScreencast: false, dpr: 1.5 });
  output.pass1Telemetry15x = analyzeTelemetry(run15x.telemetry, run15x.resizeHistory);

  console.log(`[${tag}] Pass 2: CDP screencast recording @ DPR=1.0...`);
  const runVid = await runStartupFlow({ recordScreencast: true, dpr: 1 });
  output.pass2Video = await renderVideoAndStrip(
    runVid.screencastFrames,
    runVid.telemetry,
    runVid.resizeHistory,
    tag,
  );
  output.pass2Telemetry = analyzeTelemetry(runVid.telemetry, runVid.resizeHistory);
  output.exceptions = exceptions;
  output.consoleErrors = consoleErrors;

  const metricsPath = join(verifyDir, `smooth-expand-${tag}-metrics.json`);
  writeFileSync(metricsPath, JSON.stringify(output, null, 2), 'utf8');

  const m1 = output.pass1Telemetry1x;
  const m15 = output.pass1Telemetry15x;
  console.log(`\n=== [${tag.toUpperCase()}] EXPAND SMOOTHNESS SUMMARY ===`);
  console.log('DPR=1.0 morph+tail intervals (ms):', JSON.stringify(m1.morphAndTailIntervalsMs));
  console.log('DPR=1.0 morph-only intervals (ms):', JSON.stringify(m1.morphIntervalsMs));
  console.log('DPR=1.0 JS frame cost (ms):       ', JSON.stringify(m1.morphAndTailJsMs));
  console.log('DPR=1.0 canvas resizes (stage):   ', m1.stageCanvasResizeOps, 'total:', m1.canvasResizeTotalOps);
  console.log('DPR=1.0 ResizeObserver calls:     ', m1.resizeObserverCount, 'totalMs:', m1.resizeObserverTotalMs);
  console.log('DPR=1.0 window.resize events:     ', m1.windowResizeEventCount);
  console.log('DPR=1.0 IPC breakdown:            ', JSON.stringify(m1.ipcByFn));
  console.log('DPR=1.0 non-atomic pos/size split:', m1.nonAtomicPositionSizeSplits);
  console.log('DPR=1.0 transient center drift px:', JSON.stringify(m1.maxTransientCenterDriftPx));
  console.log('DPR=1.0 logo viewport offset px:  ', JSON.stringify(m1.maxLogoViewportOffsetPx));
  console.log('DPR=1.0 morph duration (ms):      ', m1.morphDurationMs);
  console.log('DPR=1.0 size regressions:         ', m1.sizeRegressions);
  console.log('DPR=1.0 longTasks (>50ms):        ', m1.longTaskCount);
  console.log('DPR=1.5 morph+tail intervals (ms):', JSON.stringify(m15.morphAndTailIntervalsMs));
  console.log('DPR=1.5 canvas resizes (stage):   ', m15.stageCanvasResizeOps);
  console.log('Video:', output.pass2Video.mp4Path, `(${output.pass2Video.capturedFrameCount} frames)`);
  console.log('Strip:', output.pass2Video.stripPath);
  console.log('Metrics:', metricsPath);
  if (m1.worstJankFrames.length) {
    console.log('Worst jank frames (>24ms):');
    for (const jf of m1.worstJankFrames.slice(0, 8)) {
      console.log(`  frame#${jf.idx} dt=${jf.dtMs}ms js=${jf.jsMs}ms stage=${jf.stage} open=${jf.open} vp=${jf.vpW}x${jf.vpH} canvas=${jf.canvasW}x${jf.canvasH}`);
    }
  }
} catch (err) {
  console.error('MEASURE FAILED:', err && err.stack ? err.stack : err);
  process.exitCode = 1;
} finally {
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
