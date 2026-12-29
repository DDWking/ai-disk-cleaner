// 启动 Logo 动画「不协调感」五场景逐帧量测与视觉审计脚本（只读测量，不修改任何产品代码与既有验收脚本）
// 用法：node verify/measure-startup-coordination.mjs
// 产出：
//   verify/startup-coordination/measurements.json      五场景 + 变体 + Demo 金标全量逐帧速度曲线、断点、字幕与 morph 交接数据
//   verify/startup-coordination/01..10-*.png           关键断点帧截图、局部放大对比图与速度曲线总览图
import http from 'node:http';
import { spawn } from 'node:child_process';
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

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const outDir = join(verifyDir, 'startup-coordination');
const goldRoot = process.env.AI_RUNNING_GOLD || 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion';
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

mkdirSync(outDir, { recursive: true });

const DT = 1 / 60;
const SPLASH_CROP_960 = { x: 290, y: 90, w: 380, h: 420 };
const LOGO_ZOOM_960 = { x: 360, y: 180, w: 240, h: 240 };

const FIXTURE_BASE = {
  scanId: 1,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 158420,
  skipped: 0,
  unreadable: 0,
  incomplete: false,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 4100,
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
  if (pathname === '/__gold.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><html><body style="margin:0;overflow:hidden;background:#f3f0e8"></body></html>');
    return;
  }
  if (pathname.startsWith('/gold/')) {
    const full = normalize(join(goldRoot, pathname.slice('/gold/'.length)));
    if (!full.startsWith(goldRoot)) return res.writeHead(403).end();
    return serveFile(res, full);
  }
  if (pathname.endsWith('/')) pathname += 'index.html';
  const full = normalize(join(uiRoot, pathname));
  if (!full.startsWith(uiRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'startup-coord-measure-'));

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
for (let i = 0; i < 60; i++) {
  const list = await fetch(`http://127.0.0.1:${devtoolsPort}/json/list`).then((r) => r.json());
  pageTarget = list.find((t) => t.type === 'page');
  if (pageTarget) break;
  await new Promise((r) => setTimeout(r, 80));
}

const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = rej;
});

let seq = 0;
const pending = new Map();
const runtimeErrors = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
  if (msg.id && pending.has(msg.id)) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
    else p.resolve(msg.result);
  } else if (msg.method === 'Runtime.exceptionThrown') {
    runtimeErrors.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 600));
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
    throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 1000));
  }
  return r.result.value;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const r2 = (v) => (v == null || !Number.isFinite(v) ? v : Number(v.toFixed(2)));
const r3 = (v) => (v == null || !Number.isFinite(v) ? v : Number(v.toFixed(3)));
const r4 = (v) => (v == null || !Number.isFinite(v) ? v : Number(v.toFixed(4)));

let rafGateScriptId = null;
let mockScriptId = null;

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

async function clearMockScript() {
  if (mockScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: mockScriptId }).catch(() => {});
    mockScriptId = null;
  }
}

async function installTauriMockScript({ configuredAi = false } = {}) {
  await clearMockScript();
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const state = {
      drives: ${JSON.stringify(realDrives)},
      startCalls: 0,
      startRoots: [],
      stopCalls: 0,
      evidenceCalls: [],
      winCalls: [],
      defaultEvidence: { scanId: 1, generation: 1, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null },
      evidenceByScanId: {},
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
            state.evidenceCalls.push({ scanId: args.scanId });
            if (state.evidenceByScanId[args.scanId]) return state.evidenceByScanId[args.scanId];
            return { ...state.defaultEvidence, scanId: args.scanId };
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

async function setViewport(width, height, dpr = 1) {
  await send('Emulation.setDeviceMetricsOverride', {
    width,
    height,
    deviceScaleFactor: dpr,
    mobile: false,
  });
  await sleep(30);
}

async function bootRealApp({ width = 960, height = 600, dpr = 1, query = '' } = {}) {
  await installTauriMockScript();
  await setViewport(width, height, dpr);
  await send('Page.navigate', { url: `${baseUrl}/${query}` });
  for (let i = 0; i < 100; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(30);
  }
  await evaluate(
    'window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 30))).then(() => { window.__setRafPaused(true); return true; })',
  );
  // 重置为干净首帧（防止 ready 等待期间 rAF 跑了数帧）
  await evaluate(`(() => {
    // 确认暂停后若已经跑过几帧，重刷页面并在首帧前即暂停 rAF
    return window.__dashao.getState().startup?.age || 0;
  })()`);
  const age0 = await evaluate('window.__dashao.getState().startup?.age || 0');
  if (age0 > 0) {
    // 在新文档加载前即暂停 rAF，确保严格从 age=0 开始
    await send('Page.navigate', { url: `${baseUrl}/${query}` });
    // 不行，addScriptToEvaluateOnNewDocument 里没默认暂停，换用 query? No, 直接在 load 前设
  }
  return await evaluate('window.__dashao.getState()');
}

// 更好的方案：安装默认暂停 rAF 的 gate，仅在 winApi.show 需要那两帧不依赖真实时间，直接通过 tickManual 推进
async function installStrictPausedRafGate() {
  if (rafGateScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: rafGateScriptId }).catch(() => {});
  }
  const r = await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `(() => {
      window.__rafPaused = true;
      window.requestAnimationFrame = () => 1;
      window.cancelAnimationFrame = () => {};
    })();`,
  });
  rafGateScriptId = r.identifier;
}

async function bootClean({ width = 960, height = 600, dpr = 1, query = '' } = {}) {
  await installTauriMockScript();
  await setViewport(width, height, dpr);
  await send('Page.navigate', { url: `${baseUrl}/${query}` });
  for (let i = 0; i < 100; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(25);
  }
  await evaluate(
    'window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => true)',
  );
  return await evaluate('window.__dashao.getState()');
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

async function makeContactSheet(frames, filename, { cols = 3, tileW = 320, tileH = 340, crop = null, checker = true } = {}) {
  const dataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify(
      frames.map((f) => ({
        label: f.label,
        sub: f.sub || '',
        sub2: f.sub2 || '',
        src: 'data:image/png;base64,' + f.b64,
        checker: f.checker !== undefined ? f.checker : checker,
      })),
    )};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image(); im.onload = () => res({ ...f, im }); im.onerror = rej; im.src = f.src;
    })));
    const tw = ${tileW}, th = ${tileH}, pad = 12, capH = 54, cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const crop = ${JSON.stringify(crop)};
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
      if (item.checker) {
        ctx.save();
        ctx.beginPath(); ctx.rect(x, y, tw, th); ctx.clip();
        const cell = 12;
        for (let cy = y; cy < y + th; cy += cell) {
          for (let cx = x; cx < x + tw; cx += cell) {
            ctx.fillStyle = ((((cx - x) / cell) + ((cy - y) / cell)) % 2 === 0) ? '#dce1e8' : '#f1f3f7';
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
      ctx.strokeStyle = 'rgba(24,24,23,0.16)';
      ctx.lineWidth = 1;
      ctx.strokeRect(x - 0.5, y - 0.5, tw + 1, th + capH + 1);
      ctx.fillStyle = '#181817';
      ctx.font = '700 11.5px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(item.label, x + 7, y + th + 15);
      if (item.sub) {
        ctx.fillStyle = '#5b574f';
        ctx.font = '500 10.5px "Segoe UI", "Microsoft YaHei UI", sans-serif';
        ctx.fillText(item.sub, x + 7, y + th + 31);
      }
      if (item.sub2) {
        ctx.fillStyle = '#a83210';
        ctx.font = '600 10.5px "Segoe UI", "Microsoft YaHei UI", sans-serif';
        ctx.fillText(item.sub2, x + 7, y + th + 46);
      }
    });
    return c.toDataURL('image/png');
  })()`);
  const full = join(outDir, filename);
  writeFileSync(full, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  return full;
}

// 从状态快照提取精简帧记录
function extractFrame(st, idx, prev, timelineT) {
  const s = st.startup;
  const stage = st.stage;
  const phase = s ? s.phase : stage;
  const headDeg = s ? s.headDeg : 360;
  const vt = s ? s.vt : st.t;
  const age = s ? s.age : timelineT;
  const bladeMidDeg =
    s && s.phase !== 'morph' && Array.isArray(s.blade)
      ? (s.blade[0] + s.blade[1]) * 0.5
      : st.bladeAng != null
        ? st.bladeAng
        : st.blade
          ? st.blade.ang
          : null;

  const prevHead = prev ? prev.headDeg : headDeg;
  const prevVt = prev ? prev.vt : vt;
  const prevBlade = prev ? prev.bladeMidDeg : bladeMidDeg;

  const actualOmega = prev ? (headDeg - prevHead) / DT : 0;
  const dvtPerSec = prev ? (vt - prevVt) / DT : 0;
  // 正常满圈进 morph 时 splash bladeMid=679° 与 morph BLADE_REST=319° 模 360 同位，不误算为 -360° 跳变；
  // 但非 360° 整数倍（如 partial morph 651°->319° 逐帧倒转）严格保留真实差值。
  let rawBladeDelta = prev && bladeMidDeg != null && prevBlade != null ? bladeMidDeg - prevBlade : 0;
  if (prev && prev.phase !== 'morph' && phase === 'morph' && Math.abs(Math.abs(rawBladeDelta) - 360) < 0.5) {
    rawBladeDelta = rawBladeDelta > 0 ? rawBladeDelta - 360 : rawBladeDelta + 360;
  }
  const actualBladeOmega = prev && bladeMidDeg != null && prevBlade != null ? rawBladeDelta / DT : 0;
  const actualAccel = prev ? (actualOmega - prev.actualOmega) / DT : 0;
  const effectiveBadgeAlpha = s ? (s.phase === 'morph' ? (st.logoAlpha ?? 0) * s.badgeAlpha : s.badgeAlpha) : 0;

  // 字幕胶囊宽度估算（复现 stage.js:201-205 逻辑）
  const cap = s && s.caption ? {
    alpha: r3(s.caption.alpha),
    doneMix: r3(s.caption.doneMix),
    line1: s.caption.line1 || '',
    line2: s.caption.line2 || '',
  } : null;

  return {
    idx,
    t: r4(timelineT),
    age: r4(age),
    stage,
    phase,
    catchupMode: s?.catchup?.mode || null,
    catchupReady: s?.catchup?.ready ?? null,
    evidenceGate: s?.evidenceGate || st.scan?.evidence?.status || null,
    indeterminate: s ? Boolean(s.indeterminate) : null,
    isAutoRebuild: s ? Boolean(s.isAutoRebuild) : Boolean(st.scan?.autoRebuild?.active),
    vt: r4(vt),
    clockRate: r3(s ? s.clockRate : 0),
    dvtPerSec: r3(dvtPerSec),
    headDeg: r3(headDeg),
    reportedOmega: r2(s ? s.orbitOmega : 0),
    actualOmega: r2(actualOmega),
    actualAccel: r1(actualAccel),
    bladeMidDeg: r3(bladeMidDeg),
    actualBladeOmega: r2(actualBladeOmega),
    arc: r4(s ? s.arc : 1),
    percent: s ? s.percent : 100,
    badgeAlpha: r3(effectiveBadgeAlpha),
    rawBadgeAlpha: r3(s ? s.badgeAlpha : 0),
    showPercent: effectiveBadgeAlpha > 0.005,
    open: s ? r4(s.open) : 1,
    rOut: r2(s ? s.radius : 208),
    bladeRIn: st.blade ? st.blade.rIn : null,
    bladeROut: st.blade ? st.blade.rOut : null,
    bladeHalf: st.blade ? st.blade.half : null,
    bladeGlow: st.blade ? st.blade.glow : null,
    cx: r2(s ? s.cx : st.ringPose?.cx),
    cy: r2(s ? s.cy : st.ringPose?.cy),
    ringScale: r4(st.ringPose?.s ?? 1),
    logoAlpha: r3(st.logoAlpha),
    backdropAlpha: r3(st.backdropAlpha),
    ovA: r3(st.ovA),
    pipAlpha: st.topbar?.pip?.alpha ?? 0,
    warnVisible: Boolean(st.topbar?.warn?.visible),
    warnText: st.topbar?.warn?.text || null,
    stopBarVisible: Boolean(st.stopBarVisible),
    titlebarVisible: Boolean(st.titlebarVisible),
    visitedStartup: s ? s.visited : null,
    visitedScan: st.scan?.visited ?? null,
    mftDone: s ? s.mftDone : st.scan?.mftDone ?? 0,
    mftTotal: s ? s.mftTotal : st.scan?.mftTotal ?? 0,
    caption: cap,
    center: st.center ? st.center.map((c) => ({ A: c.A, B: c.B, U: c.U, C: c.C, alpha: r3(c.alpha) })) : null,
    bubbleKind: st.bubble ? st.bubble.kind : null,
    bubbleAlpha: st.bubble ? r3(st.bubble.alpha) : 0,
    bubbleLines: st.bubble ? st.bubble.lines : null,
    arcsCount: Array.isArray(st.arcs) ? st.arcs.length : 0,
    arcsAngles: Array.isArray(st.arcs)
      ? st.arcs.map((a) => ({ cat: a.cat, a0: r2(a.a0), a1: r2(a.a1), val: a.val }))
      : [],
  };
}
function r1(v) {
  return v == null || !Number.isFinite(v) ? v : Number(v.toFixed(1));
}

// 自动检测全部速度断点、位姿跳变、文案/读数切换与阶段占比
function analyzeTrace(name, frames) {
  const velocityBreakpoints = [];
  const poseBreakpoints = [];
  const captionEvents = [];
  const phaseSegments = [];

  let curPhaseKey = null;
  let curSegStart = 0;

  for (let i = 0; i < frames.length; i++) {
    const f = frames[i];
    const p = i > 0 ? frames[i - 1] : null;
    const phaseKey =
      f.stage === 'home'
        ? 'home'
        : f.phase === 'morph'
          ? 'morph'
          : f.phase === 'preparing'
            ? 'preparing'
            : f.catchupMode
              ? `catchup:${f.catchupMode}`
              : f.isAutoRebuild
                ? 'rebuild_sweep'
                : 'sweep';

    if (phaseKey !== curPhaseKey) {
      if (curPhaseKey !== null) {
        phaseSegments.push({
          phase: curPhaseKey,
          startT: r3(curSegStart),
          endT: r3(f.t),
          durationSec: r3(f.t - curSegStart),
        });
      }
      curPhaseKey = phaseKey;
      curSegStart = f.t;
    }

    // 字幕切换追踪
    const capSig = f.caption ? `${f.caption.line1} || ${f.caption.line2}` : '(none)';
    const prevCapSig = p ? (p.caption ? `${p.caption.line1} || ${p.caption.line2}` : '(none)') : null;
    if (!p || capSig !== prevCapSig) {
      // 忽略纯计数递增（仅记录模板切换或首次/归零/停滞变化），但额外记录 line1 变化与首次进入每段
      const line1Changed = !p || (f.caption?.line1 || '') !== (p.caption?.line1 || '');
      if (!p || line1Changed) {
        captionEvents.push({
          idx: f.idx,
          t: f.t,
          phase: phaseKey,
          arcPct: r1(f.arc * 100),
          percent: f.percent,
          showPercent: f.showPercent,
          line1: f.caption?.line1 ?? null,
          line2: f.caption?.line2 ?? null,
          captionAlpha: f.caption?.alpha ?? 0,
          prevLine1: p?.caption?.line1 ?? null,
          prevLine2: p?.caption?.line2 ?? null,
        });
      }
    }

    if (!p) continue;

    // 1) 角速度断点检测（headDeg 与实际 bladeMidDeg 均检查）
    const dOmega = f.actualOmega - p.actualOmega;
    const dBladeOmega = f.actualBladeOmega - p.actualBladeOmega;
    const dHead = f.headDeg - p.headDeg;
    const dBlade = f.bladeMidDeg != null && p.bladeMidDeg != null ? f.bladeMidDeg - p.bladeMidDeg : 0;

    // 仅在非 home 稳态期间检测
    if (p.stage !== 'home' || f.stage !== 'home') {
      const reasons = [];
      if (dHead < -1) reasons.push(`headDeg_rewind(${r2(dHead)}deg)`);
      if (Math.abs(dOmega) > 35 && f.phase !== 'morph' && p.phase !== 'morph') {
        reasons.push(`omega_jump(${r1(p.actualOmega)}->${r1(f.actualOmega)} deg/s, d=${r1(dOmega)})`);
      }
      if (p.actualOmega > 25 && Math.abs(f.actualOmega) < 2 && f.phase !== 'morph') {
        reasons.push(`sudden_stall(${r1(p.actualOmega)}->${r1(f.actualOmega)} deg/s)`);
      }
      if (Math.abs(dBladeOmega) > 60 && (f.phase === 'morph' || p.phase === 'morph')) {
        reasons.push(`morph_blade_omega_jump(${r1(p.actualBladeOmega)}->${r1(f.actualBladeOmega)} deg/s)`);
      }
      if (f.actualBladeOmega < -50) {
        reasons.push(`backwards_blade_spin(${r1(f.actualBladeOmega)} deg/s)`);
      }
      if (Math.abs(f.dvtPerSec - p.dvtPerSec) > 0.8 && f.phase !== 'morph' && p.phase !== 'morph') {
        reasons.push(`vt_rate_jump(${r2(p.dvtPerSec)}->${r2(f.dvtPerSec)} vt/s)`);
      }
      if (reasons.length > 0) {
        velocityBreakpoints.push({
          idx: f.idx,
          t: f.t,
          fromPhase: `${p.stage}/${p.phase}${p.catchupMode ? ':' + p.catchupMode : ''}`,
          toPhase: `${f.stage}/${f.phase}${f.catchupMode ? ':' + f.catchupMode : ''}`,
          prevHeadDeg: p.headDeg,
          headDeg: f.headDeg,
          prevOmega: p.actualOmega,
          omega: f.actualOmega,
          dOmega: r2(dOmega),
          prevBladeMid: p.bladeMidDeg,
          bladeMid: f.bladeMidDeg,
          bladeOmega: f.actualBladeOmega,
          dBlade: r2(dBlade),
          arcPct: r1(f.arc * 100),
          percent: f.percent,
          reasons,
        });
      }

      // 2) 位姿/视觉元素突变检测
      const pReasons = [];
      if (Math.abs(f.badgeAlpha - p.badgeAlpha) > 0.35) {
        pReasons.push(`badgeAlpha_jump(${p.badgeAlpha}->${f.badgeAlpha})`);
      }
      if (Math.abs(f.bubbleAlpha - p.bubbleAlpha) > 0.5) {
        pReasons.push(`bubble_pop(${p.bubbleKind || 'none'}:${p.bubbleAlpha}->${f.bubbleKind || 'none'}:${f.bubbleAlpha})`);
      }
      if (f.titlebarVisible !== p.titlebarVisible) {
        pReasons.push(`titlebar_toggle(${p.titlebarVisible}->${f.titlebarVisible})`);
      }
      if (f.stopBarVisible !== p.stopBarVisible) {
        pReasons.push(`stopBar_toggle(${p.stopBarVisible}->${f.stopBarVisible})`);
      }
      if (f.warnVisible !== p.warnVisible) {
        pReasons.push(`warn_toggle(${p.warnVisible}->${f.warnVisible}, backdropA=${f.backdropAlpha})`);
      }
      if (Math.abs(dBlade) > 15 && f.phase === p.phase) {
        pReasons.push(`blade_teleport(${r2(p.bladeMidDeg)}->${r2(f.bladeMidDeg)})`);
      }
      if (pReasons.length > 0) {
        poseBreakpoints.push({
          idx: f.idx,
          t: f.t,
          phase: phaseKey,
          arcPct: r1(f.arc * 100),
          percent: f.percent,
          reasons: pReasons,
        });
      }
    }
  }
  if (curPhaseKey !== null && frames.length > 0) {
    const last = frames[frames.length - 1];
    phaseSegments.push({
      phase: curPhaseKey,
      startT: r3(curSegStart),
      endT: r3(last.t),
      durationSec: r3(last.t - curSegStart),
    });
  }

  // 计算扫圈→进首页总时长与各阶段占比（不含 home 稳态尾帧）
  const homeFrame = frames.find((f) => f.stage === 'home');
  const totalStartupSec = homeFrame ? homeFrame.t : frames[frames.length - 1]?.t || 0;
  const nonHomeSegs = phaseSegments.filter((s) => s.phase !== 'home');
  const stageShares = {};
  for (const seg of nonHomeSegs) {
    stageShares[seg.phase] = r3((stageShares[seg.phase] || 0) + seg.durationSec);
  }
  const stageRatiosPct = {};
  for (const [k, v] of Object.entries(stageShares)) {
    stageRatiosPct[k] = totalStartupSec > 0 ? r1((v / totalStartupSec) * 100) : 0;
  }

  // 峰值角速度统计（仅非 morph 段）
  const splashFrames = frames.filter((f) => f.stage === 'splash');
  const omegas = splashFrames.map((f) => f.actualOmega);
  const peakOmega = omegas.length ? Math.max(...omegas) : 0;
  const minOmega = omegas.length ? Math.min(...omegas) : 0;
  const stallFramesAfterStart = splashFrames.filter((f) => f.t > 0.2 && f.actualOmega < 5 && f.headDeg > 1).length;

  return {
    name,
    totalFrames: frames.length,
    totalStartupSec: r3(totalStartupSec),
    peakSplashOmegaDegPerSec: r2(peakOmega),
    minSplashOmegaDegPerSec: r2(minOmega),
    stallFramesAfterStart,
    phaseSegments: nonHomeSegs,
    stageDurationSec: stageShares,
    stageRatiosPct,
    velocityBreakpointCount: velocityBreakpoints.length,
    velocityBreakpoints,
    poseBreakpoints,
    captionEvents,
  };
}

// 运行一个真实 Tauri 场景（支持自定义事件时间表 + 关键时刻截图）
async function runRealScenario({
  name,
  width = 960,
  height = 600,
  dpr = 1,
  maxTicks = 600,
  events = [], // [{ atT, fn: async (curState, t) => ... }]
  captureRules = [], // [{ key, label, match: (frame, prev) => bool, crop, omitBg }]
}) {
  const st0 = await bootClean({ width, height, dpr });
  const frames = [];
  const shots = [];
  const capturedKeys = new Set();
  const firedEvents = new Set();

  let timelineT = 0;
  let f0 = extractFrame(st0, 0, null, 0);
  frames.push(f0);

  let homeTail = 0;
  for (let i = 1; i <= maxTicks; i++) {
    // 触发当前时刻的模拟 IPC 事件（在 tick 前触发，模拟事件在帧间抵达）
    for (let ei = 0; ei < events.length; ei++) {
      if (firedEvents.has(ei)) continue;
      if (timelineT + 1e-6 >= events[ei].atT) {
        firedEvents.add(ei);
        await events[ei].fn(timelineT);
      }
    }

    const st = await evaluate(`window.__dashao.tickManual(${DT})`);
    timelineT = i * DT;
    const prev = frames[frames.length - 1];
    const cur = extractFrame(st, i, prev, timelineT);
    frames.push(cur);

    for (const rule of captureRules) {
      if (capturedKeys.has(rule.key)) continue;
      if (rule.match(cur, prev)) {
        capturedKeys.add(rule.key);
        const omitBg = rule.omitBg !== undefined ? rule.omitBg : cur.stage !== 'home';
        const b64 = await shotPngBase64(omitBg);
        shots.push({
          key: rule.key,
          label: typeof rule.label === 'function' ? rule.label(cur, prev) : rule.label,
          sub: typeof rule.sub === 'function' ? rule.sub(cur, prev) : `t=${cur.t.toFixed(2)}s ω=${cur.actualOmega}°/s arc=${(cur.arc * 100).toFixed(1)}% txt=${cur.showPercent ? cur.percent + '%' : '隐藏'}`,
          sub2: typeof rule.sub2 === 'function' ? rule.sub2(cur, prev) : (cur.caption ? `${cur.caption.line1} | ${cur.caption.line2}` : `home: ${cur.bubbleKind || '-'}`),
          checker: omitBg,
          frame: cur,
          b64,
        });
      }
    }

    if (cur.stage === 'home') {
      homeTail += 1;
      if (homeTail >= 5) break;
    }
  }

  const summary = analyzeTrace(name, frames);
  return { summary, frames, shots };
}

// =========================================================================
// 主执行流程
// =========================================================================
const results = {
  generatedAt: new Date().toISOString(),
  viewport: { width: 960, height: 600, dpr: 1 },
  goldRoot,
  demoGold: null,
  scenarios: {},
  morphAudit: {},
  screenshots: [],
  runtimeErrors,
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await installStrictPausedRafGate();

  // -----------------------------------------------------------------------
  // 0) Demo 金标基线（直接只读加载外部 goldRoot/src/scene.js + document.json）
  // -----------------------------------------------------------------------
  console.log('[0/7] Sampling Demo Gold baseline...');
  await setViewport(1280, 800, 1);
  await clearMockScript();
  await send('Page.navigate', { url: `${baseUrl}/__gold.html` });
  await sleep(80);
  const demoGold = await evaluate(`(async () => {
    const [{ computeSplashFrame }, { computeState }, { buildLayout }, { default: createScene }, docMod] = await Promise.all([
      import('/gold/src/logoSplash.js'),
      import('/gold/src/state.js'),
      import('/gold/src/layout.js'),
      import('/gold/src/scene.js'),
      import('/gold/document.json', { with: { type: 'json' } }),
    ]);
    const values = docMod.default.values;
    const t0 = values.initialHold + values.sweepDuration; // 2.16
    const host = document.createElement('div');
    document.body.appendChild(host);
    const scene = createScene({ root: host, width: 1280, height: 800, pixelRatio: 1 });
    const canvas = host.querySelector('canvas');
    const ctx = canvas.getContext('2d');
    const L = buildLayout(ctx, 1280, 800, values.brandName);
    const dt = 1 / 60;
    const frames = [];
    let prevDeg = 0;
    let prevBlade = 319;
    let prevOmega = 0;
    for (let i = 0; i <= Math.round(3.5 * 60); i++) {
      const t = i * dt;
      const sp = computeSplashFrame(t, values);
      const S = computeState(t, t0, L, values);
      const headDeg = sp.turnDeg;
      const omega = i > 0 ? (headDeg - prevDeg) / dt : 0;
      const accel = i > 0 ? (omega - prevOmega) / dt : 0;
      const bladeMid = t < t0 ? (sp.bladeAnglesDeg[0] + sp.bladeAnglesDeg[1]) * 0.5 : S.bladeAng;
      const bladeOmega = i > 0 ? (bladeMid - prevBlade) / dt : 0;
      frames.push({
        idx: i,
        t: Number(t.toFixed(4)),
        phase: t < values.initialHold ? 'hold' : t < t0 ? 'sweep' : t < t0 + 1.0 ? 'wake' : 'home',
        headDeg: Number(headDeg.toFixed(3)),
        omega: Number(omega.toFixed(2)),
        accel: Number(accel.toFixed(1)),
        arc: Number(sp.progress.toFixed(4)),
        percent: sp.percent,
        badgeAlpha: Number(sp.badgeAlpha.toFixed(3)),
        bladeMidDeg: Number(bladeMid.toFixed(3)),
        bladeOmega: Number(bladeOmega.toFixed(2)),
        grow: Number(S.grow.toFixed(4)),
        rOut: Number(S.rOut.toFixed(2)),
        rIn: Number(S.rIn.toFixed(2)),
        discR: Number(S.discR.toFixed(2)),
        bladeRIn: Number(S.bladeRIn.toFixed(2)),
        bladeROut: Number(S.bladeROut.toFixed(2)),
        bladeHalf: Number(S.bladeHalf.toFixed(2)),
        holeM: Number(S.holeM.toFixed(4)),
        partM: Number(S.partM.toFixed(4)),
        bladeM: Number(S.bladeM.toFixed(4)),
        shadowM: Number(S.shadowM.toFixed(4)),
        logoAlpha: Number(S.logoAlpha.toFixed(3)),
        ovLabelC: Number(S.ovLabelC.toFixed(3)),
        brandA: Number(S.brandA.toFixed(3)),
        pipA: Number(S.pipA.toFixed(3)),
        cy: Number(S.poseC.cy.toFixed(2)),
        breath: Number(S.breath.toFixed(5)),
        captionAlpha: Number(S.captionAlpha.toFixed(3)),
        captionDone: Number(S.captionDone.toFixed(3)),
        centerAlpha: S.center && S.center[0] ? Number(S.center[0].alpha.toFixed(3)) : 0,
      });
      prevDeg = headDeg;
      prevBlade = bladeMid;
      prevOmega = omega;
    }
    const sweepFrames = frames.filter((f) => f.phase === 'sweep');
    const peakOmega = Math.max(...sweepFrames.map((f) => f.omega));
    const maxAbsAccel = Math.max(...sweepFrames.map((f) => Math.abs(f.accel)));
    const wakeFrames = frames.filter((f) => f.phase === 'wake');
    const maxROut = Math.max(...wakeFrames.map((f) => f.rOut));
    // 抓取金标 t0-1帧、t0、t0+0.15s、t0+0.40s、t0+0.50s 局部截图供对比
    const goldCrops = {};
    for (const [k, tm] of [['preT0', t0 - dt], ['atT0', t0], ['wake015', t0 + 0.15], ['wake040', t0 + 0.40], ['wake050', t0 + 0.50]]) {
      scene.prepareFrame(tm, values);
      const sub = document.createElement('canvas');
      sub.width = 320; sub.height = 320;
      sub.getContext('2d').drawImage(canvas, 640 - 160, 400 - 160, 320, 320, 0, 0, 320, 320);
      goldCrops[k] = sub.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '');
    }
    return {
      values,
      t0,
      summary: {
        initialHoldSec: values.initialHold,
        sweepDurationSec: values.sweepDuration,
        wakeDurationSec: 1.0,
        totalToSettledSec: Number((t0 + 1.0).toFixed(3)),
        stageRatiosPct: {
          hold: Number(((values.initialHold / (t0 + 1.0)) * 100).toFixed(1)),
          sweep: Number(((values.sweepDuration / (t0 + 1.0)) * 100).toFixed(1)),
          wake: Number(((1.0 / (t0 + 1.0)) * 100).toFixed(1)),
        },
        peakSweepOmegaDegPerSec: Number(peakOmega.toFixed(2)),
        maxAbsSweepAccelDegPerSec2: Number(maxAbsAccel.toFixed(1)),
        wakePeakROutPx: Number(maxROut.toFixed(2)),
        wakeOvershootPx: Number((maxROut - 208).toFixed(2)),
        bladeAngleAtT0: frames.find((f) => Math.abs(f.t - t0) < 0.005)?.bladeMidDeg,
      },
      frames,
      goldCrops,
    };
  })()`);
  const goldCrops = demoGold.goldCrops;
  delete demoGold.goldCrops;
  results.demoGold = demoGold;
  console.log('  Demo Gold:', JSON.stringify(demoGold.summary));

  // -----------------------------------------------------------------------
  // 1) 场景1a：快照秒回（0.05s complete + ready 同到）
  // -----------------------------------------------------------------------
  console.log('[1/7] Running Scenario 1a (Snapshot instant ready) & 1b (Snapshot + 2.5s evidence delay) & 1c (Snapshot mid-cap ready)...');
  const s1a = await runRealScenario({
    name: 'S1a_snapshot_instant_ready',
    events: [
      {
        atT: 0.05,
        fn: async () => {
          await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, source: '磁盘快照', sourceKind: 'Snapshot', elapsedMs: 8 })})`);
          await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
        },
      },
    ],
    captureRules: [
      { key: 'hold', label: 'S1a 起步停顿 (vt<0.16)', match: (f) => f.t >= 0.10 },
      { key: 'peak', label: 'S1a 中段超速峰 (~630°/s)', match: (f) => f.actualOmega > 450 && f.t >= 0.40 },
      { key: 'tail', label: 'S1a 尾段双重减速', match: (f) => f.stage === 'splash' && f.arc >= 0.93 },
      { key: 'morph0', label: 'S1a morph open=0', match: (f) => f.stage === 'morph' },
      { key: 'morphEnd', label: 'S1a morph 末帧 (1.08s)', match: (f) => f.stage === 'morph' && f.open >= 0.98 },
      { key: 'home0', label: 'S1a home 首帧 (气泡/标题栏硬弹)', match: (f) => f.stage === 'home', omitBg: false },
    ],
  });
  results.scenarios.S1a_snapshot_instant_ready = s1a;
  results.screenshots.push(
    await makeContactSheet(s1a.shots, '01-snapshot-instant-strip.png', { cols: 3, tileW: 320, tileH: 220, crop: null }),
  );
  console.log('  S1a summary:', JSON.stringify({ ...s1a.summary, velocityBreakpoints: s1a.summary.velocityBreakpoints.length }));

  // 场景1b：快照秒回但证据延迟 2.5s（揭示快照场景等证据的严重失衡）
  const s1b = await runRealScenario({
    name: 'S1b_snapshot_evidence_delay',
    events: [
      {
        atT: 0.05,
        fn: async () => {
          await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, source: '磁盘快照', sourceKind: 'Snapshot', elapsedMs: 8 })})`);
        },
      },
      {
        atT: 2.55,
        fn: async () => {
          await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
        },
      },
    ],
    captureRules: [
      { key: 'capMid', label: 'S1b cap补至90% (无%胶囊)', match: (f) => f.catchupMode === 'cap' && f.arc >= 0.45 },
      { key: 'prep1', label: 'S1b preparing 等待(无%)', match: (f) => f.phase === 'preparing' && f.t >= 1.8 },
      { key: 'readyPop', label: 'S1b ready 8帧闪出% + 文案回退', match: (f) => f.catchupMode === 'angle' && f.catchupReady && f.badgeAlpha > 0.3 },
    ],
  });
  results.scenarios.S1b_snapshot_evidence_delay = s1b;
  results.screenshots.push(
    await makeContactSheet(s1b.shots, '11a-s1b-snapshot-evidence-delay.png', { cols: 3, tileW: 320, tileH: 340, crop: SPLASH_CROP_960 }),
  );

  // 场景1c：快照 0.05s complete，证据 0.45s 在 cap catchup 半途 ready
  const s1c = await runRealScenario({
    name: 'S1c_snapshot_midcap_ready',
    events: [
      {
        atT: 0.05,
        fn: async () => {
          await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, source: '磁盘快照', sourceKind: 'Snapshot', elapsedMs: 8 })})`);
        },
      },
      {
        atT: 0.45,
        fn: async () => {
          await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
        },
      },
    ],
  });
  results.scenarios.S1c_snapshot_midcap_ready = s1c;

  // -----------------------------------------------------------------------
  // 2) 场景2a：MFT 中速（4s 规律 100ms 步进） + 2b（真实起手延迟 + 不均匀抖动 MFT）
  // -----------------------------------------------------------------------
  console.log('[2/7] Running Scenario 2a (MFT 4s) & 2b (MFT delayed first tick + bursty)...');
  const mft2aEvents = [];
  for (let step = 1; step <= 40; step++) {
    const done = Math.round((step / 40) * 100000);
    mft2aEvents.push({
      atT: step * 0.1,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  mft2aEvents.push({
    atT: 4.10,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, elapsedMs: 4100 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    },
  });

  const s2a = await runRealScenario({
    name: 'S2a_mft_medium_4s',
    maxTicks: 500,
    events: mft2aEvents,
    captureRules: [
      { key: 'firstLunge', label: 'S2a 首包36°盲区突冲', match: (f) => f.t >= 0.14 && f.actualOmega > 150 },
      { key: 'firstStall', label: 'S2a 撞上目标急刹停顿', match: (f, p) => f.t >= 0.20 && p.actualOmega > 40 && f.actualOmega < 5 },
      { key: 'mid50', label: 'S2a 中段MFT锯齿追赶', match: (f) => f.t >= 2.05 },
      { key: 'cap90', label: 'S2a 容量满封顶90%', match: (f) => f.t >= 4.02 && f.stage === 'splash' },
      { key: 'readyCatch', label: 'S2a ready 0.14s急拉90→100%', match: (f) => f.catchupMode === 'angle' && f.arc >= 0.94 },
      { key: 'morph0', label: 'S2a morph 起点', match: (f) => f.stage === 'morph' },
    ],
  });
  results.scenarios.S2a_mft_medium_4s = s2a;
  results.screenshots.push(
    await makeContactSheet(s2a.shots, '02-mft-4s-breakpoints-strip.png', { cols: 3, tileW: 320, tileH: 340, crop: SPLASH_CROP_960 }),
  );
  console.log('  S2a summary:', JSON.stringify({ ...s2a.summary, velocityBreakpoints: s2a.summary.velocityBreakpoints.length }));

  // 2b：模拟首包延迟 0.55s（先走无总量列举），再突然切入低比例 MFT (3%) + 250ms 不均匀节拍
  const mft2bEvents = [
    {
      atT: 0.10,
      fn: async () => {
        await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'listing', source: 'NTFS 快速扫描', visited: 120, mftDone: 0, mftTotal: 0 })`);
      },
    },
  ];
  const mft2bTimes = [0.55, 0.80, 1.05, 1.35, 1.70, 2.05, 2.40, 2.75, 3.15, 3.55, 3.95];
  const mft2bRatios = [0.03, 0.08, 0.15, 0.24, 0.34, 0.46, 0.58, 0.70, 0.82, 0.92, 1.0];
  for (let k = 0; k < mft2bTimes.length; k++) {
    const done = Math.round(mft2bRatios[k] * 100000);
    mft2bEvents.push({
      atT: mft2bTimes[k],
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  mft2bEvents.push({
    atT: 4.05,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, elapsedMs: 4050 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    },
  });
  const s2b = await runRealScenario({
    name: 'S2b_mft_delayed_first_tick',
    maxTicks: 500,
    events: mft2bEvents,
    captureRules: [
      { key: 'beforeMft', label: 'S2b 0.53s 无总量弧(无%)', match: (f) => f.t >= 0.53 },
      { key: 'afterMftPop', label: 'S2b 0.57s 首包MFT 1帧弹% + 冻结', match: (f) => !f.indeterminate && f.showPercent },
      { key: 'frozen', label: 'S2b 1.10s 仍冻结等MFT追平', match: (f) => f.t >= 1.10 },
    ],
  });
  results.scenarios.S2b_mft_delayed_first_tick = s2b;
  results.screenshots.push(
    await makeContactSheet(s2b.shots, '11b-s2b-mft-delayed-pop-freeze.png', { cols: 3, tileW: 320, tileH: 340, crop: SPLASH_CROP_960 }),
  );

  // -----------------------------------------------------------------------
  // 3) 场景3：无总量目录扫描（4.0s 目录扫描）
  // -----------------------------------------------------------------------
  console.log('[3/7] Running Scenario 3 (Indeterminate directory scan)...');
  const dirEvents = [];
  for (let k = 1; k <= 20; k++) {
    const v = k * 1450;
    dirEvents.push({
      atT: k * 0.2,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'measuring', source: '目录扫描', visited: ${v}, mftDone: 0, mftTotal: 0 })`,
        );
      },
    });
  }
  dirEvents.push({
    atT: 4.00,
    fn: async () => {
      await evaluate(
        `window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, source: '目录扫描', sourceKind: 'Directory', visited: 29000, elapsedMs: 4000 })})`,
      );
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    },
  });

  const s3 = await runRealScenario({
    name: 'S3_directory_indeterminate',
    maxTicks: 500,
    events: dirEvents,
    captureRules: [
      { key: 'fastEarly', label: 'S3 0.70s 早期高速推进', match: (f) => f.t >= 0.70 },
      { key: 'slowMid', label: 'S3 2.00s 衰减减速', match: (f) => f.t >= 2.00 },
      { key: 'stalled', label: 'S3 3.90s 近乎停死在89%(非绕圈)', match: (f) => f.t >= 3.90 },
      { key: 'badgeFlash', label: 'S3 ready 0.14s突然闪出95%', match: (f) => f.catchupMode === 'angle' && f.badgeAlpha >= 0.6 },
      { key: 'morph0', label: 'S3 morph 起点 (100%即淡出)', match: (f) => f.stage === 'morph' },
      { key: 'morph020', label: 'S3 morph+0.20s (仍显示正在扫描)', match: (f) => f.stage === 'morph' && f.open >= 0.17 },
    ],
  });
  results.scenarios.S3_directory_indeterminate = s3;
  results.screenshots.push(
    await makeContactSheet(s3.shots, '03-indeterminate-stall-and-flash.png', { cols: 3, tileW: 320, tileH: 340, crop: SPLASH_CROP_960 }),
  );
  console.log('  S3 summary:', JSON.stringify({ ...s3.summary, velocityBreakpoints: s3.summary.velocityBreakpoints.length }));

  // -----------------------------------------------------------------------
  // 4) 场景4：证据延迟（容量 2.0s 满后 preparing 停留 3.0s，5.05s 才 ready）
  // -----------------------------------------------------------------------
  console.log('[4/7] Running Scenario 4 (Evidence delay 3s in preparing)...');
  const s4Events = [];
  for (let step = 1; step <= 20; step++) {
    const done = Math.round((step / 20) * 100000);
    s4Events.push({
      atT: step * 0.1,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  s4Events.push({
    atT: 2.05,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, elapsedMs: 2050 })})`);
    },
  });
  s4Events.push({
    atT: 5.05,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
    },
  });

  const s4 = await runRealScenario({
    name: 'S4_evidence_delay_3s',
    maxTicks: 550,
    events: s4Events,
    captureRules: [
      { key: 'capHit', label: 'S4 2.05s 达90%入preparing', match: (f) => f.phase === 'preparing' },
      { key: 'prepMid', label: 'S4 3.55s preparing微爬(~94%)', match: (f) => f.phase === 'preparing' && f.t >= 3.55 },
      { key: 'prepEnd', label: 'S4 5.03s ready前一帧(正在整理)', match: (f) => f.phase === 'preparing' && f.t >= 5.02 },
      { key: 'readyRevert', label: 'S4 5.07s ready后1帧:文案倒退!', match: (f, p) => p.phase === 'preparing' && f.phase === 'sweep' },
      { key: 'readyPeak', label: 'S4 5.12s ready急拉+仍显示正在扫描', match: (f) => f.t >= 5.12 && f.catchupMode === 'angle' },
      { key: 'morphStillScan', label: 'S4 5.25s morph中仍淡出旧扫描文案', match: (f) => f.stage === 'morph' && f.open >= 0.05 },
    ],
  });
  results.scenarios.S4_evidence_delay_3s = s4;
  results.screenshots.push(
    await makeContactSheet(s4.shots, '04-evidence-delay-caption-revert.png', { cols: 3, tileW: 320, tileH: 340, crop: SPLASH_CROP_960 }),
  );
  console.log('  S4 summary:', JSON.stringify({ ...s4.summary, velocityBreakpoints: s4.summary.velocityBreakpoints.length }));

  // -----------------------------------------------------------------------
  // 5a) 场景5a：证据失败自动补扫（Round 1 missing_index → 瞬时归零重扫 → Round 2 ready）
  // 5b) 场景5b：证据失败只读终态（truncated → partial morph 拨片倒转328°+双拨片分裂）
  // -----------------------------------------------------------------------
  console.log('[5/7] Running Scenario 5a (Auto-rebuild) & 5b (Partial morph backwards blade)...');
  const s5aEvents = [];
  for (let step = 1; step <= 15; step++) {
    const done = Math.round((step / 15) * 100000);
    s5aEvents.push({
      atT: step * 0.1,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  s5aEvents.push({
    atT: 1.55,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, elapsedMs: 1550 })})`);
    },
  });
  s5aEvents.push({
    atT: 2.75,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'missing_index' })`);
    },
  });
  for (let step = 1; step <= 15; step++) {
    const done = Math.round((step / 15) * 100000);
    s5aEvents.push({
      atT: 2.85 + step * 0.1,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 2, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  s5aEvents.push({
    atT: 4.40,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, scanId: 2, elapsedMs: 1550 })})`);
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 2, generation: 2, root: 'C:\\\\', evidenceReady: true })`);
    },
  });

  const s5a = await runRealScenario({
    name: 'S5a_evidence_failed_autorebuild',
    maxTicks: 500,
    events: s5aEvents,
    captureRules: [
      { key: 'preFail', label: 'S5a 2.73s 补扫前1帧(92%,无底条)', match: (f) => f.phase === 'preparing' && f.t >= 2.72 },
      { key: 'resetFrame', label: 'S5a 2.77s 失败后1帧:瞬归0%+弹底条!', match: (f) => f.isAutoRebuild && f.headDeg < 5 },
      { key: 'r2Mid', label: 'S5a 3.55s 补扫第2轮中段', match: (f) => f.isAutoRebuild && f.t >= 3.55 },
      { key: 'r2Ready', label: 'S5a 4.42s 第2轮ready补满', match: (f) => f.isAutoRebuild && f.catchupReady },
      { key: 'morph0', label: 'S5a morph 起点', match: (f) => f.stage === 'morph' },
      { key: 'home0', label: 'S5a home 首帧', match: (f) => f.stage === 'home', omitBg: false },
    ],
  });
  results.scenarios.S5a_evidence_failed_autorebuild = s5a;
  results.screenshots.push(
    await makeContactSheet(s5a.shots, '05-autorebuild-hard-reset.png', { cols: 3, tileW: 320, tileH: 220, crop: null }),
  );
  console.log('  S5a summary:', JSON.stringify({ ...s5a.summary, velocityBreakpoints: s5a.summary.velocityBreakpoints.length }));

  // 5b：truncated 触发 partial=true morph（复现拨片倒转 -330°+ 双拨片分裂 + incomplete 警告行在透明 morph 期泄露）
  const s5bEvents = [];
  for (let step = 1; step <= 12; step++) {
    const done = Math.round((step / 12) * 100000);
    s5bEvents.push({
      atT: step * 0.1,
      fn: async () => {
        await evaluate(
          `window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: ${done}, mftTotal: 100000, visited: ${done} })`,
        );
      },
    });
  }
  s5bEvents.push({
    atT: 1.25,
    fn: async () => {
      await evaluate(
        `window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, incomplete: true, skipped: 12, unreadable: 12, truncated: true, elapsedMs: 1250 })})`,
      );
    },
  });
  s5bEvents.push({
    atT: 2.05,
    fn: async () => {
      await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: false, reason: 'truncated' })`);
    },
  });

  const s5b = await runRealScenario({
    name: 'S5b_evidence_failed_partial_morph',
    maxTicks: 400,
    events: s5bEvents,
    captureRules: [
      { key: 'preMorph', label: 'S5b 2.03s preparing (92%, 拨片653°)', match: (f) => f.phase === 'preparing' && f.t >= 2.02 },
      { key: 'morph0', label: 'S5b morph open=0 (缺口瞬填+警告泄露)', match: (f) => f.stage === 'morph' },
      { key: 'morph010', label: 'S5b morph+0.10s (双拨片分裂!)', match: (f) => f.stage === 'morph' && f.open >= 0.085 },
      { key: 'morph020', label: 'S5b morph+0.20s (倒转-1000°/s!)', match: (f) => f.stage === 'morph' && f.open >= 0.18 },
      { key: 'morph035', label: 'S5b morph+0.35s (拨片倒扫下半环)', match: (f) => f.stage === 'morph' && f.open >= 0.32 },
      { key: 'home0', label: 'S5b home只读终态', match: (f) => f.stage === 'home', omitBg: false },
    ],
  });
  results.scenarios.S5b_evidence_failed_partial_morph = s5b;
  results.screenshots.push(
    await makeContactSheet(s5b.shots, '06-partial-morph-backwards-blade.png', { cols: 3, tileW: 320, tileH: 220, crop: null }),
  );
  console.log('  S5b summary:', JSON.stringify({ ...s5b.summary, velocityBreakpoints: s5b.summary.velocityBreakpoints.length }));

  // -----------------------------------------------------------------------
  // 6) Morph 交接像素级审计 + 135°细缝瞬填 + AA 扇区发丝缝 + 视口跳变审计
  // -----------------------------------------------------------------------
  console.log('[6/7] Running Morph pixel & visual detail audit...');
  await bootClean({ width: 1280, height: 800, dpr: 1, query: '?scale=1&dpr=1' });
  // 走到 0.05s 发快照 complete + ready，推进到 splash 末帧（morph 前一帧）
  for (let i = 0; i < 3; i++) await evaluate(`window.__dashao.tickManual(${DT})`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, source: '磁盘快照', sourceKind: 'Snapshot', elapsedMs: 8 })})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);

  // 推进直到即将进入 morph 的最后一帧（记录前1帧、morph open=0、morph+0.05s、morph+0.15s、morph+0.26s、morph+0.50s、morph+0.98s、morph+1.08s、home0）
  const morphPixelAudit = { frames: [], slitTest: null, wedgeGapTest: null, aaSeamTest: null, morphToHomePop: null };
  let lastSplashCanvasUrl = null;
  let lastSplashState = null;

  const inspectRingPixels = async (label) => {
    return await evaluate(`(() => {
      const c = document.getElementById('stage');
      const ctx = c.getContext('2d', { willReadFrequently: true });
      const cx = 640, cy = 400;
      const getPx = (x, y) => Array.from(ctx.getImageData(Math.round(x), Math.round(y), 1, 1).data);
      // 1) 135° 细缝中心线上采样（angle=135°, r=44..100 步长 2px）：统计深色环像素（R<45,G<45,B<45,A>200）
      let slitDarkCount = 0, slitTotal = 0;
      const slitSamples = [];
      for (let r = 44; r <= 100; r += 2) {
        slitTotal++;
        const rad = 135 * Math.PI / 180;
        const p = getPx(cx + r * Math.cos(rad), cy + r * Math.sin(rad));
        if (p[3] > 200 && p[0] < 45 && p[1] < 45 && p[2] < 45) slitDarkCount++;
        if (r === 50 || r === 72 || r === 94) slitSamples.push({ r, rgba: p });
      }
      // 2) 橙色拨片两侧内角平行缝（Logo 在 r=42..55 处为平行边，径向角 342° 和 656° 应为透明/底色，而 sectorPath 径向切割会填黑）
      let wedgeCornerDarkCount = 0, wedgeCornerTotal = 0;
      for (const deg of [341, 342.5, 344, 654, 655.5, 657]) {
        for (let r = 41; r <= 54; r += 2) {
          wedgeCornerTotal++;
          const rad = deg * Math.PI / 180;
          const p = getPx(cx + r * Math.cos(rad), cy + r * Math.sin(rad));
          if (p[3] > 200 && p[0] < 45 && p[1] < 45 && p[2] < 45) wedgeCornerDarkCount++;
        }
      }
      // 3) 扇区边界 AA 发丝缝检测（沿中径 r=72 扫描 355°..645°，除 135° 细缝 ±6° 外寻找 rgb>32 的亮缝）
      let seamAnomalies = [];
      for (let d = 355; d <= 645; d += 0.25) {
        if (Math.abs((d % 360) - 135) < 6.5) continue;
        const rad = d * Math.PI / 180;
        const p = getPx(cx + 72 * Math.cos(rad), cy + 72 * Math.sin(rad));
        if (p[0] > 35 || p[1] > 35 || p[2] > 35 || p[3] < 245) {
          seamAnomalies.push({ deg: Number(d.toFixed(2)), rgba: p });
        }
      }
      // 截取 320x320 Logo 放大区
      const sub = document.createElement('canvas');
      sub.width = 320; sub.height = 320;
      sub.getContext('2d').drawImage(c, cx - 160, cy - 160, 320, 320, 0, 0, 320, 320);
      return {
        label: ${JSON.stringify(label)},
        slitDarkCount,
        slitTotal,
        slitSamples,
        wedgeCornerDarkCount,
        wedgeCornerTotal,
        seamAnomalyCount: seamAnomalies.length,
        seamSamples: seamAnomalies.slice(0, 8),
        cropB64: sub.toDataURL('image/png').replace(/^data:image\\/png;base64,/, ''),
        fullB64: c.toDataURL('image/png').replace(/^data:image\\/png;base64,/, ''),
      };
    })()`);
  };

  let morphCrops = [];
  let prevFullB64 = null;
  let morphEndFullB64 = null;
  let home0FullB64 = null;

  for (let i = 0; i < 200; i++) {
    const stBefore = await evaluate('window.__dashao.getState()');
    if (stBefore.stage === 'splash') {
      lastSplashState = stBefore;
    }
    const st = await evaluate(`window.__dashao.tickManual(${DT})`);
    if (st.stage === 'splash' && st.startup.arc >= 0.985) {
      lastSplashCanvasUrl = await inspectRingPixels(`splash末帧 arc=${(st.startup.arc * 100).toFixed(1)}%`);
    }
    if (st.stage === 'morph') {
      const op = st.startup.open;
      if (op === 0) {
        // 先确保有 splash 末帧（若上面 0.985 没抓到，此时无法回头，故改在下方直接检测）
        const m0 = await inspectRingPixels('Real morph open=0');
        morphPixelAudit.frames.push({ ...m0, cropB64: undefined, fullB64: undefined, state: { open: op, rOut: st.startup.radius, logoAlpha: st.logoAlpha, backdropAlpha: st.backdropAlpha, bladeAng: st.bladeAng } });
        if (lastSplashCanvasUrl) {
          morphCrops.push({
            label: 'Real splash 末帧 (135°缝开)',
            sub: `slitDark=${lastSplashCanvasUrl.slitDarkCount}/${lastSplashCanvasUrl.slitTotal} wedgeDark=${lastSplashCanvasUrl.wedgeCornerDarkCount}/${lastSplashCanvasUrl.wedgeCornerTotal}`,
            sub2: '纯 paintLogoSplash，缝隙完整透明',
            checker: true,
            b64: lastSplashCanvasUrl.cropB64,
          });
        }
        morphCrops.push({
          label: 'Real morph open=0 (1帧瞬填!)',
          sub: `slitDark=${m0.slitDarkCount}/${m0.slitTotal} wedgeDark=${m0.wedgeCornerDarkCount}/${m0.wedgeCornerTotal}`,
          sub2: `AA缝=${m0.seamAnomalyCount} logoA=${st.logoAlpha} bgA=${st.backdropAlpha}`,
          checker: true,
          b64: m0.cropB64,
        });
        morphCrops.push({
          label: 'Demo Gold t=t0 (对照)',
          sub: '金标同刻也叠画底环(底色不透明)',
          sub2: '但无透明窗淡入冲突',
          checker: false,
          b64: goldCrops.atT0,
        });
      }
      if (op >= 0.13 && op < 0.15) {
        const m15 = await inspectRingPixels('Real morph open=0.14 (0.15s)');
        morphPixelAudit.frames.push({ ...m15, cropB64: undefined, fullB64: undefined, state: { open: r3(op), rOut: st.startup.radius, logoAlpha: r3(st.logoAlpha), backdropAlpha: r3(st.backdropAlpha) } });
        morphCrops.push({
          label: 'Real morph+0.15s (logo淡出中)',
          sub: `rOut=${st.startup.radius.toFixed(1)} logoA=${st.logoAlpha.toFixed(2)} bgA=${st.backdropAlpha.toFixed(2)}`,
          sub2: `slitDark=${m15.slitDarkCount}/${m15.slitTotal} (已实黑)`,
          checker: true,
          b64: m15.cropB64,
        });
        morphCrops.push({
          label: 'Demo Gold wake+0.15s (对照)',
          sub: `rOut=${demoGold.frames.find((f) => Math.abs(f.t - 2.31) < 0.01)?.rOut} (outBack已发力)`,
          sub2: '有60ms蓄力+弹性舒展',
          checker: false,
          b64: goldCrops.wake015,
        });
      }
      if (op >= 0.24 && op < 0.26 && !morphCrops.some((x) => x.label.startsWith('Real morph+0.27s'))) {
        const m26 = await inspectRingPixels('Real morph open=0.25 (0.27s)');
        morphPixelAudit.frames.push({ ...m26, cropB64: undefined, fullB64: undefined, state: { open: r3(op), rOut: st.startup.radius, logoAlpha: r3(st.logoAlpha), backdropAlpha: r3(st.backdropAlpha) } });
        morphCrops.push({
          label: 'Real morph+0.27s (logo刚消失)',
          sub: `rOut=${st.startup.radius.toFixed(1)} logoA=${st.logoAlpha.toFixed(2)} bgA=${st.backdropAlpha.toFixed(2)}`,
          sub2: `AA缝=${m26.seamAnomalyCount} 五类扇区刚从实黑分缝`,
          checker: true,
          b64: m26.cropB64,
        });
      }
      if (op >= 0.355 && op < 0.375 && !morphCrops.some((x) => x.label.startsWith('Real morph+0.40s'))) {
        const m40 = await inspectRingPixels('Real morph open=0.364 (0.40s)');
        morphPixelAudit.frames.push({ ...m40, cropB64: undefined, fullB64: undefined, state: { open: r3(op), rOut: st.startup.radius, logoAlpha: r3(st.logoAlpha), backdropAlpha: r3(st.backdropAlpha), centerAlpha: st.center?.[0]?.alpha } });
        morphCrops.push({
          label: 'Real morph+0.40s (环心字压边!)',
          sub: `rOut=${st.startup.radius.toFixed(1)} discR=46.6 centerA=${(st.center?.[0]?.alpha ?? 0).toFixed(2)}`,
          sub2: `比金标rOut小55px，0.6 GB溢出白盘边缘`,
          checker: true,
          b64: m40.cropB64,
        });
        morphCrops.push({
          label: 'Demo Gold wake+0.40s (对照)',
          sub: `rOut=${demoGold.frames.find((f) => Math.abs(f.t - 2.56) < 0.01)?.rOut} discR=${demoGold.frames.find((f) => Math.abs(f.t - 2.56) < 0.01)?.discR}`,
          sub2: 'outBack提前撑开白盘，环心字全在盘内',
          checker: false,
          b64: goldCrops.wake040,
        });
      }
      if (op >= 0.98) {
        morphEndFullB64 = await shotPngBase64(false);
      }
    }
    if (st.stage === 'home') {
      home0FullB64 = await shotPngBase64(false);
      // 计算 morph 末帧 → home 首帧的差异像素数
      if (morphEndFullB64 && home0FullB64) {
        morphPixelAudit.morphToHomePop = await evaluate(`(async () => {
          const load = (b64) => new Promise((res, rej) => { const im = new Image(); im.onload = () => res(im); im.onerror = rej; im.src = 'data:image/png;base64,' + b64; });
          const [imA, imB] = await Promise.all([load(${JSON.stringify(morphEndFullB64)}), load(${JSON.stringify(home0FullB64)})]);
          const c = document.createElement('canvas'); c.width = imA.width; c.height = imA.height;
          const ctx = c.getContext('2d', { willReadFrequently: true });
          ctx.drawImage(imA, 0, 0); const dA = ctx.getImageData(0, 0, c.width, c.height).data;
          ctx.clearRect(0, 0, c.width, c.height);
          ctx.drawImage(imB, 0, 0); const dB = ctx.getImageData(0, 0, c.width, c.height).data;
          let diffPx = 0, minX = 1e9, minY = 1e9, maxX = -1, maxY = -1;
          for (let y = 0; y < c.height; y++) {
            for (let x = 0; x < c.width; x++) {
              const k = (y * c.width + x) * 4;
              const m = Math.max(Math.abs(dA[k]-dB[k]), Math.abs(dA[k+1]-dB[k+1]), Math.abs(dA[k+2]-dB[k+2]));
              if (m > 4) {
                diffPx++;
                if (x < minX) minX = x; if (x > maxX) maxX = x;
                if (y < minY) minY = y; if (y > maxY) maxY = y;
              }
            }
          }
          return { diffPx, totalPx: c.width * c.height, diffPct: Number(((diffPx / (c.width * c.height)) * 100).toFixed(2)), bbox: [minX, minY, maxX, maxY] };
        })()`);
      }
      break;
    }
  }
  morphPixelAudit.slitSplashBefore = lastSplashCanvasUrl
    ? { slitDarkCount: lastSplashCanvasUrl.slitDarkCount, slitTotal: lastSplashCanvasUrl.slitTotal, wedgeCornerDarkCount: lastSplashCanvasUrl.wedgeCornerDarkCount, wedgeCornerTotal: lastSplashCanvasUrl.wedgeCornerTotal }
    : null;
  results.morphAudit.desktop1280 = morphPixelAudit;
  results.screenshots.push(
    await makeContactSheet(morphCrops, '07-morph-handoff-slit-and-compare.png', { cols: 3, tileW: 320, tileH: 320, crop: null }),
  );
  if (morphEndFullB64 && home0FullB64) {
    results.screenshots.push(
      await makeContactSheet(
        [
          { label: 'morph 末帧 (t=1.083s)', sub: '无气泡 / 无标题栏 / 环已冻结83ms', sub2: 'rOut=208, open=0.985', checker: false, b64: morphEndFullB64 },
          {
            label: 'home 首帧 (t=1.100s, +16.7ms)',
            sub: `单帧突变像素=${morphPixelAudit.morphToHomePop?.diffPx} (${morphPixelAudit.morphToHomePop?.diffPct}%)`,
            sub2: 'scanComplete气泡alpha=1 + 标题栏硬弹',
            checker: false,
            b64: home0FullB64,
          },
        ],
        '08-morph-to-home-pop.png',
        { cols: 2, tileW: 600, tileH: 375, crop: null },
      ),
    );
  }

  // 额外检查：720×450 最小窗下 morph → home 的 stageY / headerTopY 垂直跳变 + incomplete warn 在正常 morph 期的泄露
  console.log('  Checking 720x450 small-window morph->home shift & incomplete warn leak...');
  await bootClean({ width: 720, height: 450, dpr: 1 });
  for (let i = 0; i < 3; i++) await evaluate(`window.__dashao.tickManual(${DT})`);
  await evaluate(
    `window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE_BASE, incomplete: true, skipped: 12, unreadable: 12, source: '磁盘快照', sourceKind: 'Snapshot', elapsedMs: 8 })})`,
  );
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'C:\\\\', evidenceReady: true })`);
  let smallMorphStart = null;
  let smallMorphEnd = null;
  let smallHome0 = null;
  let warnLeakShot = null;
  for (let i = 0; i < 200; i++) {
    const st = await evaluate(`window.__dashao.tickManual(${DT})`);
    if (st.stage === 'morph' && !smallMorphStart) {
      smallMorphStart = { stageMetrics: st.stageMetrics, warnVisible: st.topbar?.warn?.visible, warnText: st.topbar?.warn?.text, backdropAlpha: st.backdropAlpha };
      warnLeakShot = await shotPngBase64(true);
    }
    if (st.stage === 'morph' && st.startup.open >= 0.98) {
      smallMorphEnd = { stageMetrics: st.stageMetrics, stage: st.stage };
    }
    if (st.stage === 'home') {
      smallHome0 = { stageMetrics: st.stageMetrics, stage: st.stage };
      break;
    }
  }
  results.morphAudit.smallWindow720x450 = {
    morphStart: smallMorphStart,
    morphEnd: smallMorphEnd,
    home0: smallHome0,
    deltaStageY: smallHome0 && smallMorphEnd ? r2(smallHome0.stageMetrics.stageY - smallMorphEnd.stageMetrics.stageY) : null,
    deltaViewScale: smallHome0 && smallMorphEnd ? r4(smallHome0.stageMetrics.viewScale - smallMorphEnd.stageMetrics.viewScale) : null,
    deltaHeaderTopY: smallHome0 && smallMorphEnd ? r2(smallHome0.stageMetrics.headerTopY - smallMorphEnd.stageMetrics.headerTopY) : null,
  };
  if (warnLeakShot) {
    results.screenshots.push(
      await makeContactSheet(
        [
          {
            label: '720×450 incomplete 正常 morph open=0',
            sub: `warnVisible=${smallMorphStart?.warnVisible} backdropAlpha=${smallMorphStart?.backdropAlpha}`,
            sub2: `morph→home ΔstageY=${results.morphAudit.smallWindow720x450.deltaStageY}px Δscale=${results.morphAudit.smallWindow720x450.deltaViewScale}`,
            checker: true,
            b64: warnLeakShot,
          },
        ],
        '09-smallwin-warn-leak-and-shift.png',
        { cols: 1, tileW: 720, tileH: 450, crop: null },
      ),
    );
  }

  // 检查实时 rOut / rIn / bladeRIn / bladeROut 曲线：Demo Gold wake vs Real App morph（0..1.10s）
  const morphCurveCompare = [];
  const s1aMorphFrames = s1a.frames.filter((f) => f.stage === 'morph');
  const tMorphStart = s1aMorphFrames[0]?.t || 0;
  for (const relMs of [0, 50, 100, 150, 220, 260, 400, 550, 700, 800, 920, 980, 1000, 1050, 1083]) {
    const relS = relMs / 1000;
    const rf = s1aMorphFrames.find((f) => f.t - tMorphStart >= relS - 0.009) || s1aMorphFrames[s1aMorphFrames.length - 1];
    const df = demoGold.frames.find((f) => f.t >= 2.16 + relS - 0.009) || demoGold.frames[demoGold.frames.length - 1];
    morphCurveCompare.push({
      relSec: r3(relS),
      real: rf ? { rOut: rf.rOut, bladeRIn: rf.bladeRIn, bladeROut: rf.bladeROut, bladeHalf: rf.bladeHalf, logoAlpha: rf.logoAlpha, backdropAlpha: rf.backdropAlpha, pipAlpha: rf.pipAlpha, cy: rf.cy, scale: rf.ringScale } : null,
      demo: df ? { rOut: df.rOut, rIn: df.rIn, bladeRIn: df.bladeRIn, bladeROut: df.bladeROut, bladeHalf: df.bladeHalf, logoAlpha: df.logoAlpha, pipA: df.pipA, cy: df.cy, breath: df.breath, grow: df.grow } : null,
      deltaROut: rf && df ? r2(rf.rOut - df.rOut) : null,
    });
  }
  results.morphAudit.wakeVsMorphCurve = morphCurveCompare;

  // -----------------------------------------------------------------------
  // 7) 渲染高分辨率速度曲线 + 阶段占比总览图（Canvas 2D 直接生成 PNG）
  // -----------------------------------------------------------------------
  console.log('[7/7] Rendering velocity curves & phase proportion chart PNG...');
  const chartSeries = [
    {
      title: 'Demo Gold 基线 (hold 0.16s + sweep 2.0s γ=0.74 + wake 1.0s)',
      color: '#2f7d63',
      pts: demoGold.frames.filter((f) => f.t <= 3.25).map((f) => ({ t: f.t, w: f.omega, phase: f.phase })),
      breaks: [],
      segs: [
        { phase: 'hold', d: 0.16 },
        { phase: 'sweep', d: 2.0 },
        { phase: 'morph', d: 1.0 },
      ],
    },
    {
      title: `S1a 快照秒回 (0.05s complete+ready) — 双重曲线叠乘峰 ${s1a.summary.peakSplashOmegaDegPerSec}°/s + 尾段200ms僵直`,
      color: '#d9480f',
      pts: s1a.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s1a.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: b.omega })),
      segs: s1a.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
    {
      title: `S1b 快照秒回 + 证据延迟 2.5s — 0.93s急扫(${s1b.summary.peakSplashOmegaDegPerSec}°/s) + 1.57s(41%)僵爬 + ready急拉`,
      color: '#e8590c',
      pts: s1b.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s1b.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: b.omega })),
      segs: s1b.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
    {
      title: `S2a MFT 中速 (4s, 100ms 步进) — 首包36°突冲(314°/s)→急刹(0°/s) + 锯齿 + ready急拉(${s2a.summary.peakSplashOmegaDegPerSec}°/s)`,
      color: '#1971c2',
      pts: s2a.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s2a.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: b.omega })),
      segs: s2a.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
    {
      title: `S3 无总量目录扫描 (4s) — 渐近停死 near 89%(5.6°/s，已非匀速绕圈) + ready急拉(${s3.summary.peakSplashOmegaDegPerSec}°/s)`,
      color: '#6741d9',
      pts: s3.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s3.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: b.omega })),
      segs: s3.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
    {
      title: `S4 证据延迟 (2s MFT + 3s preparing) — 46.2%耗时停滞微爬 + ready急拉 + 文案倒退`,
      color: '#b45309',
      pts: s4.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s4.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: b.omega })),
      segs: s4.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
    {
      title: `S5a 证据失败自动补扫 — 2.77s 瞬归0°(-336°硬重置) + 第2轮重复首包突冲/锯齿/急拉`,
      color: '#c92a2a',
      pts: s5a.frames.map((f) => ({ t: f.t, w: f.phase === 'morph' ? f.actualBladeOmega : f.actualOmega, phase: f.phase })),
      breaks: s5a.summary.velocityBreakpoints.map((b) => ({ t: b.t, w: Math.max(-100, Math.min(700, b.omega)) })),
      segs: s5a.summary.phaseSegments.map((s) => ({ phase: s.phase, d: s.durationSec })),
    },
  ];

  const chartDataUrl = await evaluate(`(() => {
    const series = ${JSON.stringify(chartSeries)};
    const W = 1360, panelH = 178, padL = 64, padR = 24, padT = 32, padB = 34;
    const H = 56 + series.length * panelH + 20;
    const c = document.createElement('canvas');
    c.width = W; c.height = H;
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#fcfbf8';
    ctx.fillRect(0, 0, W, H);
    ctx.fillStyle = '#181817';
    ctx.font = '700 18px "Segoe UI", "Microsoft YaHei UI", sans-serif';
    ctx.fillText('启动 Logo 动画角速度 ω(t) 曲线与阶段占比对照（60fps 实测，红点 = 速度断点）', 24, 34);

    const maxT = 6.6;
    const minW = -100, maxW = 700;
    const plotW = W - padL - padR;

    const phaseCol = {
      hold: '#d8d3c8',
      sweep: '#495057',
      rebuild_sweep: '#e8590c',
      'catchup:sweep': '#f76707',
      'catchup:cap': '#fd7e14',
      'catchup:angle': '#e03131',
      preparing: '#fab005',
      morph: '#2f7d63',
      wake: '#2f7d63',
    };

    series.forEach((s, idx) => {
      const y0 = 52 + idx * panelH;
      const plotH = panelH - padT - padB;
      ctx.fillStyle = '#fffdf9';
      ctx.fillRect(padL, y0 + padT, plotW, plotH);
      ctx.strokeStyle = 'rgba(24,24,23,0.14)';
      ctx.lineWidth = 1;
      ctx.strokeRect(padL, y0 + padT, plotW, plotH);

      // 网格
      for (const wTick of [0, 200, 400, 600]) {
        const yy = y0 + padT + plotH * (1 - (wTick - minW) / (maxW - minW));
        ctx.beginPath(); ctx.moveTo(padL, yy); ctx.lineTo(padL + plotW, yy);
        ctx.strokeStyle = wTick === 0 ? 'rgba(24,24,23,0.28)' : 'rgba(24,24,23,0.08)';
        ctx.stroke();
        ctx.fillStyle = '#5b574f';
        ctx.font = '500 10.5px "Segoe UI", sans-serif';
        ctx.textAlign = 'right';
        ctx.fillText(wTick + '°/s', padL - 6, yy + 3.5);
      }
      for (let tTick = 0; tTick <= 6; tTick += 1) {
        const xx = padL + (tTick / maxT) * plotW;
        ctx.beginPath(); ctx.moveTo(xx, y0 + padT); ctx.lineTo(xx, y0 + padT + plotH);
        ctx.strokeStyle = 'rgba(24,24,23,0.07)';
        ctx.stroke();
        ctx.fillStyle = '#8d887e';
        ctx.textAlign = 'center';
        ctx.fillText(tTick + 's', xx, y0 + padT + plotH + 13);
      }
      ctx.textAlign = 'left';
      ctx.fillStyle = '#181817';
      ctx.font = '700 12.5px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(s.title, padL, y0 + 20);

      // 阶段色带（底部 8px）
      let accT = 0;
      for (const sg of s.segs) {
        const xA = padL + (accT / maxT) * plotW;
        const xB = padL + (Math.min(maxT, accT + sg.d) / maxT) * plotW;
        ctx.fillStyle = phaseCol[sg.phase] || '#adb5bd';
        ctx.fillRect(xA, y0 + padT + plotH - 7, Math.max(1, xB - xA), 7);
        accT += sg.d;
      }

      // 速度曲线
      ctx.beginPath();
      s.pts.forEach((p, k) => {
        const xx = padL + (Math.min(maxT, p.t) / maxT) * plotW;
        const clampedW = Math.max(minW, Math.min(maxW, p.w));
        const yy = y0 + padT + plotH * (1 - (clampedW - minW) / (maxW - minW));
        if (k === 0) ctx.moveTo(xx, yy);
        else ctx.lineTo(xx, yy);
      });
      ctx.strokeStyle = s.color;
      ctx.lineWidth = 2;
      ctx.stroke();

      // 断点红点
      for (const b of s.breaks) {
        const xx = padL + (Math.min(maxT, b.t) / maxT) * plotW;
        const clampedW = Math.max(minW, Math.min(maxW, b.w));
        const yy = y0 + padT + plotH * (1 - (clampedW - minW) / (maxW - minW));
        ctx.beginPath();
        ctx.arc(xx, yy, 3.2, 0, Math.PI * 2);
        ctx.fillStyle = '#e03131';
        ctx.fill();
      }
    });
    return c.toDataURL('image/png');
  })()`);
  const chartFile = join(outDir, '10-velocity-curves-overview.png');
  writeFileSync(chartFile, Buffer.from(chartDataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  results.screenshots.push(chartFile);

  // 移除 shots 中的 base64，只保留结构化数据入 JSON
  for (const key of Object.keys(results.scenarios)) {
    results.scenarios[key].shots = results.scenarios[key].shots.map(({ b64, ...rest }) => rest);
  }

  const jsonPath = join(outDir, 'measurements.json');
  writeFileSync(jsonPath, JSON.stringify(results, null, 2), 'utf8');
  console.log('\nDONE! Saved measurements to:', jsonPath);
  console.log('Screenshots:', results.screenshots.map((p) => p.replace(uiRoot + '\\', '')).join(', '));
  if (runtimeErrors.length > 0) {
    console.warn('Runtime errors observed:', runtimeErrors);
  }
} finally {
  try {
    ws.close();
  } catch {}
  try {
    chrome.kill();
  } catch {}
  try {
    server.close();
  } catch {}
  try {
    rmSync(profileDir, { recursive: true, force: true });
  } catch {}
}
