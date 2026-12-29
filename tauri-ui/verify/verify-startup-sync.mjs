// 启动扫圈单一数据源（弧线比例 === 百分比）与扫圈期无停止按钮专项验收/复现脚本
// 用法：
//   node verify/verify-startup-sync.mjs --phase=before   （修复前：复现并量化三速率偏差 + 扫圈停止按钮现状）
//   node verify/verify-startup-sync.mjs --phase=after    （修复后：严格断言偏差恒为 0、无总量不显假%、splash/morph 无停止按钮、首页 running 停止/暂停条正常）
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const phaseArg = process.argv.find((a) => a.startsWith('--phase='));
const phase = phaseArg ? phaseArg.slice('--phase='.length) : 'after';
const isBefore = phase === 'before';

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
const profileDir = mkdtempSync(join(tmpdir(), `tauri-startup3-${phase}-`));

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

async function setViewport(width, height) {
  await send('Emulation.setDeviceMetricsOverride', {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await sleep(40);
}

async function shotPngBase64(omitBg = false) {
  if (omitBg) {
    await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
  } else {
    await send('Emulation.setDefaultBackgroundColorOverride', {});
  }
  const r = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  if (omitBg) {
    await send('Emulation.setDefaultBackgroundColorOverride', {});
  }
  return r.data;
}

async function saveShot(filename, omitBg = false) {
  const b64 = await shotPngBase64(omitBg);
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(b64, 'base64'));
  return { file: full, b64 };
}

async function makeCheckerComposite(b64, filename) {
  const dataUrl = await evaluate(`(async () => {
    const im = await new Promise((res, rej) => {
      const i = new Image(); i.onload = () => res(i); i.onerror = rej;
      i.src = 'data:image/png;base64,${b64}';
    });
    const c = document.createElement('canvas');
    c.width = im.width; c.height = im.height;
    const ctx = c.getContext('2d');
    const cell = 16;
    for (let y = 0; y < c.height; y += cell) {
      for (let x = 0; x < c.width; x += cell) {
        ctx.fillStyle = ((x / cell + y / cell) % 2 === 0) ? '#cfd6df' : '#edf1f6';
        ctx.fillRect(x, y, cell, cell);
      }
    }
    ctx.drawImage(im, 0, 0);
    return c.toDataURL('image/png');
  })()`);
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  return full;
}

async function makeContactSheet(frames, filename, { cols = 3, tileW = 360, tileH = 340, crop = null, checker = true } = {}) {
  const dataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify(frames.map((f) => ({ label: f.label, sub: f.sub || '', src: 'data:image/png;base64,' + f.b64 })))};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image(); im.onload = () => res({ label: f.label, sub: f.sub, im }); im.onerror = rej; im.src = f.src;
    })));
    const tw = ${tileW}, th = ${tileH}, pad = 14, capH = 42, cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const crop = ${JSON.stringify(crop)};
    const checker = ${checker ? 'true' : 'false'};
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#e5e0d4';
    ctx.fillRect(0, 0, c.width, c.height);
    imgs.forEach((item, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad);
      const y = pad + row * (th + capH + pad);
      ctx.fillStyle = '#fffdf9';
      ctx.fillRect(x - 1, y - 1, tw + 2, th + capH + 2);
      if (checker) {
        ctx.save();
        ctx.beginPath(); ctx.rect(x, y, tw, th); ctx.clip();
        const cell = 14;
        for (let cy = y; cy < y + th; cy += cell) {
          for (let cx = x; cx < x + tw; cx += cell) {
            ctx.fillStyle = ((((cx - x) / cell) + ((cy - y) / cell)) % 2 === 0) ? '#dce1e8' : '#f2f4f8';
            ctx.fillRect(cx, cy, cell, cell);
          }
        }
        ctx.restore();
      }
      if (crop) {
        ctx.drawImage(item.im, crop.x, crop.y, crop.w, crop.h, x, y, tw, th);
      } else {
        ctx.drawImage(item.im, x, y, tw, th);
      }
      ctx.strokeStyle = 'rgba(24,24,23,0.14)';
      ctx.lineWidth = 1;
      ctx.strokeRect(x - 0.5, y - 0.5, tw + 1, th + capH + 1);
      ctx.fillStyle = '#181817';
      ctx.font = '700 12px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(item.label, x + 8, y + th + 16);
      if (item.sub) {
        ctx.fillStyle = '#5b574f';
        ctx.font = '500 11px "Segoe UI", "Microsoft YaHei UI", sans-serif';
        ctx.fillText(item.sub, x + 8, y + th + 33);
      }
    });
    return c.toDataURL('image/png');
  })()`);
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  return full;
}

// 从当前 #stage 画布像素中实测黑环弧线已绘制终点角度（沿黑环中径 rMid = 57.8 * 1.25 * viewScale 逐 0.5° 扫描）
async function measureCanvasBlackArcRatio() {
  return await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const c = document.getElementById('stage');
    const ctx = c.getContext('2d', { willReadFrequently: true });
    const sc = m.viewScale * m.dpr;
    const cx = (m.stageX + 640 * m.viewScale) * m.dpr;
    const cy = (m.stageY + 400 * m.viewScale) * m.dpr;
    const rMid = ((31.6 + 84.0) * 0.5) * 1.25 * sc;
    const startOut = 334.5 + Math.asin(7.4 / 84.0) * 180 / Math.PI;
    const endOut = (303.5 + 360) - Math.asin(7.4 / 84.0) * 180 / Math.PI;
    const span = endOut - startOut;
    const slitDeg = 135 + 360; // 495° 对角细缝（rMid=57.8 处半角 asin(4.05/57.8)≈4.02°），仅跳过缝内 ±4.4°
    let maxBlackDeg = null;
    for (let d = startOut + 1.0; d <= endOut - 1.0; d += 0.5) {
      if (Math.abs(d - slitDeg) < 4.4) continue;
      const rad = d * Math.PI / 180;
      const px = Math.round(cx + rMid * Math.cos(rad));
      const py = Math.round(cy + rMid * Math.sin(rad));
      const p = ctx.getImageData(px, py, 1, 1).data;
      // 黑环颜色 #181817 (24,24,23,255)
      if (p[3] > 200 && p[0] < 55 && p[1] < 55 && p[2] < 55) {
        maxBlackDeg = d;
      }
    }
    const pixelRatio = maxBlackDeg === null ? 0 : Math.max(0, Math.min(1, (maxBlackDeg - startOut) / span));
    // 同时检查圆心白色百分比徽章是否存在（中心点 ±8px 采样是否含浅色高不透明圆盘 #fffdf9）
    let pillWhitePx = 0;
    const r0 = Math.round(cx - 12), r1 = Math.round(cy - 12);
    const patch = ctx.getImageData(r0, r1, 25, 25).data;
    for (let i = 0; i < patch.length; i += 4) {
      if (patch[i + 3] > 180 && patch[i] > 235 && patch[i + 1] > 235 && patch[i + 2] > 230) pillWhitePx++;
    }
    return {
      maxBlackDeg: maxBlackDeg === null ? null : Number(maxBlackDeg.toFixed(2)),
      pixelArcRatio: Number(pixelRatio.toFixed(4)),
      pixelArcPct: Number((pixelRatio * 100).toFixed(1)),
      pillWhitePx,
    };
  })()`);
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

async function clearPreloadScript() {
  if (mockScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: mockScriptId }).catch(() => {});
    mockScriptId = null;
  }
}

async function installTauriMockScript() {
  await clearPreloadScript();
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const state = {
      drives: ${JSON.stringify(realDrives)},
      lastScanPath: null,
      stopCalls: 0,
      startCalls: 0,
      winCalls: [],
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
          if (cmd === 'start_scan') {
            scanSeq += 1;
            state.startCalls += 1;
            state.lastScanPath = args.path || 'C:\\\\';
            return { scanId: scanSeq, root: state.lastScanPath };
          }
          if (cmd === 'stop_scan') {
            state.stopCalls += 1;
            return true;
          }
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') {
            state.winCalls.push({ cmd, stage: document.body.dataset.startupStage });
            return null;
          }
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

async function bootSplash() {
  await installTauriMockScript();
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate('window.__setRafPaused(true)');
  // 确保首帧稳定
  return await evaluate('window.__dashao.getState()');
}

const SPLASH_CROP = { x: 290, y: 90, w: 380, h: 420 }; // 960x600 中央 380x420 透明启动区

const report = {
  phase,
  source: 'Headless Chrome CDP against dist/ frontend with mock window.__TAURI__',
  rates: {},
  splashStopButton: {},
  errorRetry: {},
  homeRunningBars: {},
  assertions: [],
  screenshots: [],
};

function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log(`[${phase}] PASS:`, name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await installRafGate();

  const beforeSummaryShots = [];

  // =========================================================================
  // 速率 1：快（0.05s 快照秒回）
  // =========================================================================
  await bootSplash();
  const fastFrames = [];
  const fastTrace = [];
  const fastTargets = [0.27, 0.56, 0.92, 1.15, 1.40];
  let fastNextIdx = 0;
  let fastMorphSnap = null;
  let fastCompleteEmitted = false;
  let fastMaxAbsDelta = 0;
  let fastHead = 0;
  let fastPeakOmega = 0;
  let fastStallFrames = 0;
  let fastAnyStopBar = false;

  for (let i = 0; i < 240; i++) {
    const st = await evaluate('window.__dashao.tickManual(1 / 60)');
    if (!fastCompleteEmitted && st.startup && st.startup.age >= 0.05 - 1e-6) {
      fastCompleteEmitted = true;
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, source: '快照复用', sourceKind: 'Snapshot', elapsedMs: 8 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    }
    const cur = await evaluate('window.__dashao.getState()');
    if (cur.stopBarVisible) fastAnyStopBar = true;
    if (cur.startup) {
      const omega = (cur.startup.headDeg - fastHead) * 60;
      fastHead = cur.startup.headDeg;
      fastPeakOmega = Math.max(fastPeakOmega, omega);
      if (cur.stage === 'splash' && cur.startup.arc >= 0.996 && omega < 5) fastStallFrames++;
    }
    if (cur.stage === 'morph') {
      fastMorphSnap = cur;
      const px = await measureCanvasBlackArcRatio();
      const b64 = await shotPngBase64(true);
      fastFrames.push({
        label: `快(0.05s) morph起点 t=${cur.startup.age.toFixed(2)}s`,
        sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% px=${px.pixelArcPct}% txt=${cur.startup.percent}% Δ=${cur.startup.percent - expectedPercentFromArc(cur.startup.arc)}`,
        b64,
        ...px,
        arc: cur.startup.arc,
        percent: cur.startup.percent,
        expectedPercent: expectedPercentFromArc(cur.startup.arc),
        delta: cur.startup.percent - expectedPercentFromArc(cur.startup.arc),
        age: Number(cur.startup.age.toFixed(3)),
      });
      break;
    }
    if (cur.startup) {
      const exp = expectedPercentFromArc(cur.startup.arc);
      const shown = cur.startup.badgeAlpha > 0.005;
      const delta = cur.startup.percent - exp;
      if (Math.abs(delta) > fastMaxAbsDelta) fastMaxAbsDelta = Math.abs(delta);
      fastTrace.push({
        age: Number(cur.startup.age.toFixed(3)),
        arc: Number(cur.startup.arc.toFixed(4)),
        expectedPercent: exp,
        textPercent: cur.startup.percent,
        badgeAlpha: Number(cur.startup.badgeAlpha.toFixed(3)),
        shown,
        delta,
        stopBarVisible: cur.stopBarVisible,
      });
      if (fastNextIdx < fastTargets.length && cur.startup.age >= fastTargets[fastNextIdx]) {
        const px = await measureCanvasBlackArcRatio();
        const b64 = await shotPngBase64(true);
        fastFrames.push({
          label: `快(0.05s) t=${cur.startup.age.toFixed(2)}s`,
          sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% px=${px.pixelArcPct}% txt=${shown ? cur.startup.percent + '%' : '隐藏'} Δ=${delta}`,
          b64,
          ...px,
          age: Number(cur.startup.age.toFixed(3)),
          arc: Number(cur.startup.arc.toFixed(4)),
          expectedPercent: exp,
          textPercent: shown ? cur.startup.percent : null,
          delta,
        });
        fastNextIdx += 1;
      }
    }
  }

  const fastTable = fastFrames.map(({ b64, ...rest }) => rest);
  report.rates.fast005s = {
    completeAtSec: 0.05,
    morphAtSec: fastMorphSnap ? Number(fastMorphSnap.startup.age.toFixed(3)) : null,
    morphArc: fastMorphSnap ? fastMorphSnap.startup.arc : null,
    morphPercent: fastMorphSnap ? fastMorphSnap.startup.percent : null,
    maxAbsDelta: fastMaxAbsDelta,
    peakOmega: fastPeakOmega,
    stallFrames: fastStallFrames,
    anyStopBarVisible: fastAnyStopBar,
    sampleCount: fastTrace.length,
    samples: fastTable,
  };
  if (isBefore) {
    if (fastFrames[2]) beforeSummaryShots.push(fastFrames[2]);
    if (fastFrames[3]) beforeSummaryShots.push(fastFrames[3]);
  } else {
    const pFast = await makeContactSheet(fastFrames, 'startup3-fast-sweep.png', { cols: 3, tileW: 340, tileH: 376, crop: SPLASH_CROP });
    report.screenshots.push(pFast);
    // 用户拍板预算 B：峰值 ≤360°/s，快照目标 1.45s；保留独立 1.0s 下限，只容许一个采样帧误差。
    assert(fastMorphSnap && fastMorphSnap.startup.age >= 1.0 - 1e-9 && Math.abs(fastMorphSnap.startup.age - 1.45) <= 1 / 60 + 1e-9,
      `fast snapshot must morph at ~1.45s: ${JSON.stringify(report.rates.fast005s)}`);
    assert(fastMorphSnap.startup.arc === 1 && fastMorphSnap.startup.percent === 100,
      `fast snapshot must reach 100% arc & 100% text together: ${JSON.stringify(report.rates.fast005s)}`);
    assert(fastTrace.every(f => f.badgeAlpha === 0) && fastMorphSnap.startup.badgeAlpha === 0, 'snapshot without denominator must keep the badge hidden');
    assert(fastPeakOmega <= 360 + 1e-6 && fastStallFrames === 0, `fast snapshot peak=${fastPeakOmega}, stalls=${fastStallFrames}`);
    assert(fastMaxAbsDelta === 0, `fast snapshot arc vs percent delta must be 0, got ${fastMaxAbsDelta}`);
    assert(!fastAnyStopBar, 'stop bar must never appear in fast splash/morph');
    pass('速率1-快(0.05s 快照秒回)：≥1s 完整播完、全程弧=% 偏差恒为 0、100% 同帧进 morph、无停止按钮', {
      morphAtSec: report.rates.fast005s.morphAtSec,
      maxAbsDelta: fastMaxAbsDelta,
      samples: fastTable.map((x) => ({ age: x.age, arcPct: Number((x.arc * 100).toFixed(1)), pxPct: x.pixelArcPct, txt: x.textPercent, delta: x.delta })),
    });
  }

  // =========================================================================
  // 速率 2：中（4s 真实 MFT 进度扫描）
  // =========================================================================
  await bootSplash();
  const medFrames = [];
  const medTrace = [];
  const medCaptureAges = [0.45, 1.05, 2.05, 2.65, 3.35, 4.02];
  let medNextIdx = 0;
  let medMorphSnap = null;
  let medMaxAbsDelta = 0;
  let medMaxMftFollowDiff = 0;
  let medAnyStopBar = false;
  const medOmega = [];
  let medHead = 0;
  let medFirstStep = null;
  let lastMftEmitStep = -1;
  let medCompleteEmitted = false;
  let curMftRatio = 0;

  for (let i = 0; i < 420; i++) {
    const st0 = await evaluate('window.__dashao.getState()');
    const ageNow = st0.startup ? st0.startup.age : 0;
    const step = Math.floor(ageNow / 0.1);
    if (step > lastMftEmitStep && step <= 40) {
      lastMftEmitStep = step;
      const done = Math.min(100000, Math.round((step / 40) * 100000));
      curMftRatio = done / 100000;
      if (done > 0) {
        await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`);
      }
    }
    if (!medCompleteEmitted && ageNow >= 4.10) {
      medCompleteEmitted = true;
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, elapsedMs: 4100 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    }
    const cur = await evaluate('window.__dashao.tickManual(1 / 60)');
    if (cur.stopBarVisible) medAnyStopBar = true;
    if (cur.startup && !medCompleteEmitted) {
      const stepDeg = cur.startup.headDeg - medHead;
      if (!cur.startup.indeterminate && medFirstStep == null) medFirstStep = stepDeg;
      medHead = cur.startup.headDeg;
      medOmega.push(stepDeg * 60);
    }
    if (cur.stage === 'morph') {
      medMorphSnap = cur;
      const px = await measureCanvasBlackArcRatio();
      const b64 = await shotPngBase64(true);
      medFrames.push({
        label: `中(4s MFT) morph起点 t=${cur.startup.age.toFixed(2)}s`,
        sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% px=${px.pixelArcPct}% txt=${cur.startup.percent}% Δ=${cur.startup.percent - expectedPercentFromArc(cur.startup.arc)}`,
        b64,
        ...px,
        age: Number(cur.startup.age.toFixed(3)),
        mftRatio: 1,
        arc: cur.startup.arc,
        expectedPercent: expectedPercentFromArc(cur.startup.arc),
        textPercent: cur.startup.percent,
        delta: cur.startup.percent - expectedPercentFromArc(cur.startup.arc),
      });
      break;
    }
    if (cur.startup) {
      const exp = expectedPercentFromArc(cur.startup.arc);
      const shown = cur.startup.badgeAlpha > 0.005;
      const delta = shown ? cur.startup.percent - exp : 0;
      if (Math.abs(delta) > medMaxAbsDelta) medMaxAbsDelta = Math.abs(delta);
      if (curMftRatio >= 0.15 && curMftRatio <= 0.95) {
        // 棒2 决策6：确定性 MFT 容量进度 0..100% 线性映射到总进度 0..90%（capacityProgressCap = 0.90）
        const followDiff = Math.abs(cur.startup.arc - curMftRatio * 0.90);
        if (followDiff > medMaxMftFollowDiff) medMaxMftFollowDiff = followDiff;
      }
      medTrace.push({
        age: Number(cur.startup.age.toFixed(3)),
        mftRatio: Number(curMftRatio.toFixed(3)),
        arc: Number(cur.startup.arc.toFixed(4)),
        expectedPercent: exp,
        textPercent: cur.startup.percent,
        badgeAlpha: Number(cur.startup.badgeAlpha.toFixed(3)),
        shown,
        delta,
        stopBarVisible: cur.stopBarVisible,
      });
      if (medNextIdx < medCaptureAges.length && cur.startup.age >= medCaptureAges[medNextIdx]) {
        const px = await measureCanvasBlackArcRatio();
        const b64 = await shotPngBase64(true);
        medFrames.push({
          label: `中(4s) t=${cur.startup.age.toFixed(2)}s MFT=${Math.round(curMftRatio * 100)}%`,
          sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% px=${px.pixelArcPct}% txt=${shown ? cur.startup.percent + '%' : '隐藏'} Δ=${delta}`,
          b64,
          ...px,
          age: Number(cur.startup.age.toFixed(3)),
          mftRatio: Number(curMftRatio.toFixed(3)),
          arc: Number(cur.startup.arc.toFixed(4)),
          expectedPercent: exp,
          textPercent: shown ? cur.startup.percent : null,
          delta,
        });
        medNextIdx += 1;
      }
    }
  }

  // 额外检查：MFT 停在 25% / 50% / 65% / 75% / 100% 时弧线与文本稳定收敛到容量段映射比例 mftPct * 0.90（非 smoothstep(r^0.74)，100%记录=90%总进度）
  const steadyMftChecks = [];
  await bootSplash();
  for (const pct of [25, 50, 65, 75, 100]) {
    await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${pct * 1000}, mftTotal: 100000, visited: ${pct * 1000} })`);
    for (let k = 0; k < 45; k++) await evaluate('window.__dashao.tickManual(1 / 60)');
    const s = await evaluate('window.__dashao.getState()');
    const px = await measureCanvasBlackArcRatio();
    const exp = expectedPercentFromArc(s.startup.arc);
    const mappedTargetPct = Number((pct * 0.90).toFixed(2));
    steadyMftChecks.push({
      mftPct: pct,
      mappedTargetPct,
      arcPct: Number((s.startup.arc * 100).toFixed(2)),
      pixelArcPct: px.pixelArcPct,
      textPercent: s.startup.percent,
      expectedPercent: exp,
      deltaArcVsText: s.startup.percent - exp,
      deltaArcVsMft: Number((s.startup.arc * 100 - mappedTargetPct).toFixed(2)),
    });
  }

  const medTable = medFrames.map(({ b64, ...rest }) => rest);
  report.rates.medium4s = {
    completeAtSec: 4.1,
    morphAtSec: medMorphSnap ? Number(medMorphSnap.startup.age.toFixed(3)) : null,
    morphArc: medMorphSnap ? medMorphSnap.startup.arc : null,
    morphPercent: medMorphSnap ? medMorphSnap.startup.percent : null,
    maxAbsDelta: medMaxAbsDelta,
    maxMftFollowDiffPct: Number((medMaxMftFollowDiff * 100).toFixed(2)),
    anyStopBarVisible: medAnyStopBar,
    sampleCount: medTrace.length,
    samples: medTable,
    steadyMftChecks,
  };
  if (isBefore) {
    if (medFrames[2]) beforeSummaryShots.push(medFrames[2]);
    if (medFrames[3]) beforeSummaryShots.push(medFrames[3]);
  } else {
    const pMed = await makeContactSheet(medFrames, 'startup3-medium-4s.png', { cols: 4, tileW: 300, tileH: 332, crop: SPLASH_CROP });
    report.screenshots.push(pMed);
    assert(medFirstStep != null && medFirstStep < 1, `MFT first frame moved ${medFirstStep}°`);
    assert(Math.max(...medOmega) <= 360 + 1e-6, `MFT sweep peak ${Math.max(...medOmega)}°/s`);
    assert(medMorphSnap?.startup.badgeAlpha === 1, 'determinate MFT badge must be visible at handoff');
    assert(medMaxAbsDelta === 0, `4s MFT arc vs text delta must be 0, got ${medMaxAbsDelta}`);
    assert(medMaxMftFollowDiff < 0.06, `4s MFT arc must linearly follow real MFT ratio (lag < 6%), got ${(medMaxMftFollowDiff * 100).toFixed(2)}%`);
    for (const c of steadyMftChecks) {
      assert(c.deltaArcVsText === 0, `steady MFT ${c.mftPct}% arc vs text mismatch: ${JSON.stringify(c)}`);
      assert(Math.abs(c.deltaArcVsMft) <= 0.5, `steady MFT ${c.mftPct}% arc did not converge to real MFT ratio: ${JSON.stringify(c)}`);
    }
    assert(medMorphSnap && medMorphSnap.startup.arc === 1 && medMorphSnap.startup.percent === 100,
      `4s MFT must hit 100% arc & 100% text together before morph`);
    assert(!medAnyStopBar, 'stop bar must never appear in 4s MFT splash/morph');
    pass('速率2-中(4s 真实 MFT)：弧线线性跟随真实 MFT 比例、全程弧=% 偏差恒为 0、100% 同帧进 morph、无停止按钮', {
      morphAtSec: report.rates.medium4s.morphAtSec,
      maxAbsDelta: medMaxAbsDelta,
      maxMftFollowDiffPct: report.rates.medium4s.maxMftFollowDiffPct,
      steadyMftChecks,
    });
  }

  // =========================================================================
  // 速率 3：无总量（目录扫描回退，无 mftTotal）
  // =========================================================================
  await bootSplash();
  const indetFrames = [];
  const indetTrace = [];
  const indetCaptureAges = [0.65, 1.25, 2.50, 3.22];
  let indetNextIdx = 0;
  let indetMorphSnap = null;
  let indetCompleteEmitted = false;
  let indetFakePercentFrames = 0;
  let indetCaptionHasPercent = false;
  let indetPostCompleteMaxDelta = 0;
  let indetAnyStopBar = false;
  let indetVisited = 0;

  for (let i = 0; i < 420; i++) {
    const st0 = await evaluate('window.__dashao.getState()');
    const ageNow = st0.startup ? st0.startup.age : 0;
    if (!indetCompleteEmitted && i % 12 === 0 && ageNow < 3.2) {
      indetVisited += 480;
      await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'measuring', source: '目录扫描', visited: ${indetVisited}, mftDone: 0, mftTotal: 0 })`);
    }
    if (!indetCompleteEmitted && ageNow >= 3.20) {
      indetCompleteEmitted = true;
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, source: '目录扫描', sourceKind: 'Directory', elapsedMs: 3200 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    }
    const cur = await evaluate('window.__dashao.tickManual(1 / 60)');
    if (cur.stopBarVisible) indetAnyStopBar = true;
    if (cur.stage === 'morph') {
      indetMorphSnap = cur;
      const px = await measureCanvasBlackArcRatio();
      const b64 = await shotPngBase64(true);
      indetFrames.push({
        label: `无总量 morph起点 t=${cur.startup.age.toFixed(2)}s`,
        sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% px=${px.pixelArcPct}% txt=${cur.startup.percent}% badge=${cur.startup.badgeAlpha.toFixed(2)}`,
        b64,
        ...px,
        age: Number(cur.startup.age.toFixed(3)),
        arc: cur.startup.arc,
        textPercent: cur.startup.percent,
        badgeAlpha: Number(cur.startup.badgeAlpha.toFixed(3)),
        delta: cur.startup.percent - expectedPercentFromArc(cur.startup.arc),
      });
      break;
    }
    if (cur.startup) {
      const cap = cur.startup.caption || {};
      const capStr = `${cap.line1 || ''} ${cap.line2 || ''}`;
      if (capStr.includes('%')) indetCaptionHasPercent = true;
      const shown = cur.startup.badgeAlpha > 0.005;
      if (cur.startup.badgeAlpha !== 0) indetFakePercentFrames += 1;
      const exp = expectedPercentFromArc(cur.startup.arc);
      const delta = cur.startup.percent - exp;
      if (indetCompleteEmitted && Math.abs(delta) > indetPostCompleteMaxDelta) {
        indetPostCompleteMaxDelta = Math.abs(delta);
      }
      indetTrace.push({
        age: Number(cur.startup.age.toFixed(3)),
        completed: indetCompleteEmitted,
        arc: Number(cur.startup.arc.toFixed(4)),
        badgeAlpha: Number(cur.startup.badgeAlpha.toFixed(3)),
        shown,
        textPercent: cur.startup.percent,
        delta,
        captionLine2: cap.line2 || '',
      });
      if (indetNextIdx < indetCaptureAges.length && cur.startup.age >= indetCaptureAges[indetNextIdx]) {
        const px = await measureCanvasBlackArcRatio();
        const b64 = await shotPngBase64(true);
        indetFrames.push({
          label: `无总量 t=${cur.startup.age.toFixed(2)}s${indetCompleteEmitted ? '(收尾)' : ''}`,
          sub: `arc=${(cur.startup.arc * 100).toFixed(1)}% badge=${cur.startup.badgeAlpha.toFixed(2)} ${shown ? '显' + cur.startup.percent + '%' : '无假%'} | ${cap.line2 || ''}`,
          b64,
          ...px,
          age: Number(cur.startup.age.toFixed(3)),
          completed: indetCompleteEmitted,
          arc: Number(cur.startup.arc.toFixed(4)),
          badgeAlpha: Number(cur.startup.badgeAlpha.toFixed(3)),
          pillWhitePx: px.pillWhitePx,
          shown,
          textPercent: shown ? cur.startup.percent : null,
          captionLine2: cap.line2 || '',
        });
        indetNextIdx += 1;
      }
    }
  }

  const indetTable = indetFrames.map(({ b64, ...rest }) => rest);
  report.rates.indeterminate = {
    completeAtSec: 3.2,
    morphAtSec: indetMorphSnap ? Number(indetMorphSnap.startup.age.toFixed(3)) : null,
    fakePercentFrames: indetFakePercentFrames,
    captionHasPercent: indetCaptionHasPercent,
    postCompleteMaxAbsDelta: indetPostCompleteMaxDelta,
    anyStopBarVisible: indetAnyStopBar,
    samples: indetTable,
  };
  if (isBefore) {
    if (indetFrames[0]) beforeSummaryShots.push(indetFrames[0]);
    if (indetFrames[1]) beforeSummaryShots.push(indetFrames[1]);
    const pBefore = await makeContactSheet(beforeSummaryShots, 'startup3-before-compare.png', { cols: 3, tileW: 340, tileH: 376, crop: SPLASH_CROP });
    report.screenshots.push(pBefore);
  } else {
    const pIndet = await makeContactSheet(indetFrames, 'startup3-indeterminate.png', { cols: 3, tileW: 340, tileH: 376, crop: SPLASH_CROP });
    report.screenshots.push(pIndet);
    assert(indetFakePercentFrames === 0, `indeterminate mode showed fake % badge for ${indetFakePercentFrames} frames through ready`);
    assert(!indetCaptionHasPercent, 'indeterminate caption must not show % through ready');
    assert(indetPostCompleteMaxDelta === 0, `indeterminate catchup delta must be 0, got ${indetPostCompleteMaxDelta}`);
    assert(indetMorphSnap && indetMorphSnap.startup.arc === 1 && indetMorphSnap.startup.percent === 100 && indetMorphSnap.startup.badgeAlpha === 0,
      'indeterminate must reach 100% arc with the badge hidden at morph');
    assert(!indetAnyStopBar, 'stop bar must never appear in indeterminate splash/morph');
    pass('速率3-无总量扫描：扫描至 ready 全程零假%、完成后 100% 满圈进 morph、无停止按钮', {
      morphAtSec: report.rates.indeterminate.morphAtSec,
      fakePercentFrames: indetFakePercentFrames,
      postCompleteMaxAbsDelta: indetPostCompleteMaxDelta,
    });
  }

  // =========================================================================
  // 问题 2：splash / morph 阶段无停止按钮 + 错误重试保留 + 首页 running 停止/暂停条保留
  // =========================================================================
  await bootSplash();
  await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 35000, mftTotal: 100000, visited: 35000 })`);
  for (let i = 0; i < 30; i++) await evaluate('window.__dashao.tickManual(1 / 60)');
  const splashStopCheck = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const bar = document.getElementById('scan-stop-bar');
    const btn = document.getElementById('btn-scan-stop');
    const style = getComputedStyle(bar);
    const rect = bar.getBoundingClientRect();
    return {
      stage: s.stage,
      startupStage: s.startupStage,
      stopBarVisible: s.stopBarVisible,
      hiddenAttr: bar.hidden,
      display: style.display,
      rect: { w: rect.width, h: rect.height },
      hasSplashClass: bar.classList.contains('splash-stop'),
      arc: s.startup.arc,
      percent: s.startup.percent,
      btnDisabled: btn.disabled,
    };
  })()`);
  const splashNoStopRaw = await shotPngBase64(true);
  if (!isBefore) {
    const checkerPath = await makeCheckerComposite(splashNoStopRaw, 'startup3-splash-no-stop.png');
    report.screenshots.push(checkerPath);
    assert(
      splashStopCheck.stage === 'splash' &&
        !splashStopCheck.stopBarVisible &&
        splashStopCheck.hiddenAttr === true &&
        splashStopCheck.display === 'none' &&
        splashStopCheck.rect.w === 0 &&
        splashStopCheck.rect.h === 0,
      `stop bar must not appear in splash: ${JSON.stringify(splashStopCheck)}`,
    );
    // 程序化 click 也不得触发 stop_scan
    await evaluate(`document.getElementById('btn-scan-stop').click()`);
    const splashClickStops = await evaluate('window.__mockTauri.state.stopCalls');
    assert(splashClickStops === 0, `stop_scan must not fire during splash, got ${splashClickStops}`);
    pass('问题2a-splash 阶段无停止按钮（DOM hidden + display:none + 宽高为 0 + 点击无效）', splashStopCheck);
  }
  report.splashStopButton = splashStopCheck;

  // splash 阶段出错 → 自动进入首页错误重试气泡并可点重扫
  await evaluate(`window.__mockTauri.emit('scan-error', { scanId: 1, root: 'C:\\\\', message: '访问被拒绝' })`);
  let errHome = null;
  for (let i = 0; i < 120; i++) {
    const s = await evaluate('window.__dashao.tickManual(1 / 60)');
    if (s.stage === 'home') { errHome = s; break; }
  }
  const errCheck = {
    stage: errHome?.stage || null,
    scanStatus: errHome?.scan?.status || null,
    bubbleKind: errHome?.bubble?.kind || null,
    hasRescanBtn: Boolean(errHome?.bubble?.buttons?.some((b) => b.key === 'rescan')),
  };
  report.errorRetry = errCheck;
  if (!isBefore) {
    assert(errCheck.stage === 'home' && errCheck.scanStatus === 'error' && errCheck.bubbleKind === 'scanError' && errCheck.hasRescanBtn,
      `splash error retry exit broken: ${JSON.stringify(errCheck)}`);
    pass('问题2b-splash 出错重试出口完整保留（scanError 气泡 + 重新扫描按钮）', errCheck);
  }

  // 首页 running：1) Tauri 首页重扫（#scan-stop-bar 显示且可停）；2) AI 分析运行态（canvas fixedAction 暂停条仍在）
  await installTauriMockScript();
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?noscan=1`);
  await evaluate(`(async () => {
    await window.__dashao.startScan('C:\\\\');
    window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)});
    window.__dashao.tickManual(0.05);
    await window.__dashao.startScan('C:\\\\');
    window.__mockTauri.emit('scan-progress', { scanId: 2, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 42000, mftTotal: 100000, visited: 42000 });
    window.__dashao.tickManual(0.1);
  })()`);
  const homeRealScanBar = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const bar = document.getElementById('scan-stop-bar');
    const btn = document.getElementById('btn-scan-stop');
    const st = document.getElementById('scan-stop-status');
    const rect = bar.getBoundingClientRect();
    return {
      stage: s.stage,
      startupStage: s.startupStage,
      scanStatus: s.scan.status,
      stopBarVisible: s.stopBarVisible,
      hidden: bar.hidden,
      statusText: st.textContent,
      btnText: btn.textContent.trim(),
      rect: { x: Math.round(rect.x), y: Math.round(rect.y), w: Math.round(rect.width), h: Math.round(rect.height) },
    };
  })()`);
  const homeScanB64 = await shotPngBase64(false);
  // 点击首页停止按钮验证真实触发 stop_scan
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  await sleep(30);
  const homeStopCalls = await evaluate('window.__mockTauri.state.stopCalls');

  // AI 运行态（?frame=running）验证 canvas 底部固定暂停条
  await clearPreloadScript();
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?frame=running`);
  const aiRunningBar = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return {
      stage: s.stage,
      fixedAction: s.fixedAction,
      bubbleKind: s.bubble?.kind || null,
    };
  })()`);
  const aiRunningB64 = await shotPngBase64(false);

  report.homeRunningBars = {
    tauriHomeRescanStopBar: { ...homeRealScanBar, stopCallsAfterClick: homeStopCalls },
    aiRunningFixedPauseBar: aiRunningBar,
  };
  if (!isBefore) {
    const pBars = await makeContactSheet(
      [
        {
          label: '首页真实重扫中：底部 HTML 停止胶囊保留且可点击',
          sub: `status="${homeRealScanBar.statusText}" btn="${homeRealScanBar.btnText}" stop_scan调用=${homeStopCalls}`,
          b64: homeScanB64,
        },
        {
          label: '首页 AI 分析运行中（running）：底部固定暂停条保留',
          sub: `fixedAction.label="${aiRunningBar.fixedAction?.label || 'none'}" bubble="${aiRunningBar.bubbleKind}"`,
          b64: aiRunningB64,
        },
      ],
      'startup3-home-running-bars.png',
      { cols: 2, tileW: 480, tileH: 300, crop: null, checker: false },
    );
    report.screenshots.push(pBars);
    assert(
      homeRealScanBar.stopBarVisible &&
        !homeRealScanBar.hidden &&
        homeRealScanBar.rect.w > 100 &&
        homeRealScanBar.rect.h > 25 &&
        homeStopCalls >= 1,
      `home real scan stop bar regression: ${JSON.stringify(report.homeRunningBars.tauriHomeRescanStopBar)}`,
    );
    assert(
      aiRunningBar.fixedAction && aiRunningBar.fixedAction.label === '暂停' && aiRunningBar.bubbleKind === 'running',
      `home AI running pause bar regression: ${JSON.stringify(aiRunningBar)}`,
    );
    pass('问题2c-首页扫描中停止胶囊与 AI running 固定暂停条全部保留正常', report.homeRunningBars);
  }

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error(`[${phase}] VERIFY FAILED:`, report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  const outName = isBefore ? 'startup3-before-report.json' : 'startup3-report.json';
  writeFileSync(join(verifyDir, outName), JSON.stringify(report, null, 2), 'utf8');
  console.log(`[${phase}] Report saved: verify/${outName}`);
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
