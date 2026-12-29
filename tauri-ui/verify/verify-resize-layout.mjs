// 多尺寸拉伸布局量化验收脚本（零 npm 依赖，Node 24 原生 WebSocket + Headless Chrome CDP）
// 用法：node verify/verify-resize-layout.mjs --phase=before   或   node verify/verify-resize-layout.mjs --phase=after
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
const prefix = phase === 'before' ? 'resizefix-before' : 'resizefix';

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

const SIZES = [
  { key: 'default-960x600', label: '960x600 (默认)', w: 960, h: 600 },
  { key: 'tall-960x900', label: '960x900 (竖长)', w: 960, h: 900 },
  { key: 'narrow-tall-720x900', label: '720x900 (极端瘦长)', w: 720, h: 900 },
  { key: 'wide-1360x620', label: '1360x620 (宽扁)', w: 1360, h: 620 },
  { key: 'min-720x450', label: '720x450 (最小)', w: 720, h: 450 },
];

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
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-resize-verify-'));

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

async function setViewport(width, height) {
  await send('Emulation.setDeviceMetricsOverride', {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await sleep(60);
}

async function saveShot(filename) {
  const r = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(r.data, 'base64'));
  return { file: full, b64: r.data };
}

async function realClick(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

async function realHover(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
}

const mockSrc = `(() => {
  const listeners = new Map();
  let scanSeq = 0;
  let aiSeq = 0;
  let aiLastEvent = null;
  const aiConfig = { provider: 'deepseek', model: '', baseUrl: '', saved: false, hasApiKey: false, apiKeyLen: 0, configured: false };
  const state = {
    drives: ${JSON.stringify(realDrives)},
    lastScanPath: null,
    stopCalls: 0,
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
      if (name === 'ai-config-changed' && payload) Object.assign(aiConfig, payload);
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
          state.lastScanPath = args.path || 'C:\\\\';
          return { scanId: scanSeq, root: state.lastScanPath };
        }
        if (cmd === 'stop_scan') {
          state.stopCalls += 1;
          return true;
        }
        if (cmd === 'get_ai_config') return aiConfig;
        if (cmd === 'ai_prepare') {
          return {
            configured: Boolean(aiConfig.configured),
            provider: '离线服务',
            model: aiConfig.model || 'offline-model',
            scope: { scanId: scanSeq, generation: scanSeq, total: 230, byBucket: { cache: 40, app: 50, sys: 40, data: 60, other: 40 } },
            evidenceReady: true,
            ticket: 'resize-ticket-1',
            evidenceTypes: ['目录名'],
            scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
            exclusions: {},
            recovery: null,
            publications: [],
          };
        }
        if (cmd === 'ai_start') {
          aiSeq = 1;
          aiLastEvent = {
            scanId: scanSeq,
            jobId: 'resize-job-1',
            generation: 1,
            seq: aiSeq,
            type: 'running',
            payload: {
              total: 230, checked: 61, cached: 12, failed: 59, checking: 12, notStarted: 98, saved: 61, percent: 26,
              requests: 10, reportedRequests: 7, totalTokens: 11450,
              gaps: Array.from({ length: 12 }, (_, i) => ({ objectId: 'g' + i, displayName: '失败目录 ' + i, reason: '超时' })),
            },
          };
          setTimeout(() => window.__mockTauri.emit('ai-analysis-event', aiLastEvent), 0);
          return 'resize-job-1';
        }
        if (cmd === 'ai_snapshot') return aiLastEvent;
        if (cmd === 'ai_pause') {
          aiLastEvent = { ...aiLastEvent, seq: ++aiSeq, type: 'paused', payload: { ...aiLastEvent.payload, checking: 0 } };
          window.__mockTauri.emit('ai-analysis-event', aiLastEvent);
          return null;
        }
        if (cmd === 'ai_cancel') {
          aiLastEvent = { ...aiLastEvent, seq: ++aiSeq, type: 'cancelled' };
          window.__mockTauri.emit('ai-analysis-event', aiLastEvent);
          return null;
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
        name: 'MockMonitor',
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

const report = {
  phase,
  baseUrl,
  sizes: [],
  dragSequence: [],
  configTallCheck: null,
  interactionHitChecks: [],
  exceptions: [],
  consoleErrors: [],
  ok: false,
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: mockSrc });

  await setViewport(960, 600);
  await send('Page.navigate', { url: `${baseUrl}/?noscan=1` });
  for (let i = 0; i < 100; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(40);
  }
  await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, evidenceReady: true })`);
  await evaluate(`window.__dashao.tickManual(0)`);

  // 1) 测量 5 种目标尺寸
  for (const sz of SIZES) {
    await setViewport(sz.w, sz.h);
    await evaluate(`window.__dashao.tickManual(0)`);
    const filename = `${prefix}-${sz.key}.png`;
    const shot = await saveShot(filename);

    const metrics = await evaluate(`(async () => {
      const s = window.__dashao.getState();
      const m = s.stageMetrics;
      const im = await new Promise((res, rej) => {
        const i = new Image();
        i.onload = () => res(i);
        i.onerror = rej;
        i.src = 'data:image/png;base64,${shot.b64}';
      });
      const c = document.createElement('canvas');
      c.width = im.width; c.height = im.height;
      const ctx = c.getContext('2d', { willReadFrequently: true });
      ctx.drawImage(im, 0, 0);
      const img = ctx.getImageData(0, 0, im.width, im.height).data;
      const W = im.width, H = im.height;
      const px = (x, y) => {
        const idx = (y * W + x) * 4;
        return [img[idx], img[idx + 1], img[idx + 2], img[idx + 3]];
      };
      // 暖白陶瓷渐变全屏范围：#fffefd (255,254,253) ~ #f3f0e8 (243,240,232)，亮度 >= 232 且偏暖低饱和。
      // 像素内容检测：偏离背景色（任一通道 < 228 或 色差 > 20）即视为前景 UI 元素。
      const isForeground = (r, g, b) => {
        const minC = Math.min(r, g, b);
        const spread = Math.max(r, g, b) - minC;
        return minC < 226 || spread > 24;
      };

      // 1) 顶部空白带高度（跳过右上标题栏 3 个按钮 x >= W - 125, y < 26）
      let firstContentY = H;
      let firstBrandY = H;
      let firstBrandX = W;
      let firstNavY = H;
      let lastNavX = 0;
      for (let y = 0; y < H; y++) {
        for (let x = 0; x < W; x++) {
          if (y < 26 && x >= W - 130) continue; // 忽略右上窗口控制按钮
          const [r, g, b] = px(x, y);
          if (isForeground(r, g, b)) {
            if (y < firstContentY) firstContentY = y;
            if (x < W * 0.35 && y < H * 0.45) {
              if (y < firstBrandY) firstBrandY = y;
              if (x < firstBrandX) firstBrandX = x;
            }
            if (x > W * 0.55 && y < H * 0.45) {
              if (y < firstNavY) firstNavY = y;
              if (x > lastNavX) lastNavX = x;
            }
          }
        }
      }

      // 2) 圆环暗色扇区像素包围盒（估算实测圆环几何中心，排除浅色/阴影）
      // 扫描垂直与水平主环区域（从 y >= firstBrandY + 60 到 H）
      let ringMinX = W, ringMaxX = 0, ringMinY = H, ringMaxY = 0;
      const ringSearchTop = Math.min(H - 1, Math.max(85, firstBrandY + 55));
      for (let y = ringSearchTop; y < H; y++) {
        for (let x = 0; x < W; x++) {
          const [r, g, b] = px(x, y);
          // 圆环扇区最暗像素（系统/应用/个人数据/缓存：R/G/B 均 < 120，且排除右侧气泡文字）
          if (r < 110 && g < 110 && b < 110 && Math.abs(r - b) < 20) {
            // 排除最右边气泡及左上/右上小图标（离水平中心过远的窄像素点）
            const approxStageRingCx = m.stageX + 640 * m.viewScale;
            const approxRingR = 208 * m.viewScale + 8;
            if (Math.abs(x - approxStageRingCx) <= approxRingR) {
              if (x < ringMinX) ringMinX = x;
              if (x > ringMaxX) ringMaxX = x;
              if (y < ringMinY) ringMinY = y;
              if (y > ringMaxY) ringMaxY = y;
            }
          }
        }
      }
      const pixelRingCx = (ringMinX + ringMaxX) / 2;
      const pixelRingCy = (ringMinY + ringMaxY) / 2;

      // 3) 理论圆环中心（Tauri 真实扫描态 CY=400）
      const ringLogicalCy = 400;
      const ringScreenCx = m.stageX + 640 * m.viewScale;
      const ringScreenCy = m.stageY + ringLogicalCy * m.viewScale;

      // 4) 四边底色最大偏差
      const target = [243, 240, 232];
      const maxEdgeDelta = (pts) => {
        let md = 0;
        for (const [x, y] of pts) {
          const d = px(x, y);
          const delta = Math.max(Math.abs(d[0] - target[0]), Math.abs(d[1] - target[1]), Math.abs(d[2] - target[2]), Math.abs(d[3] - 255));
          if (delta > md) md = delta;
        }
        return md;
      };
      const xs = Array.from({ length: 16 }, (_, i) => Math.round(((i + 0.5) / 16) * (W - 2)));
      const ys = Array.from({ length: 16 }, (_, i) => Math.round(((i + 0.5) / 16) * (H - 2)));
      const edgeMaxDeltas = {
        top: maxEdgeDelta(xs.filter((x) => x < W - 125).map((x) => [x, 1])),
        bottom: maxEdgeDelta(xs.map((x) => [x, H - 2])),
        left: maxEdgeDelta(ys.map((y) => [1, y])),
        right: maxEdgeDelta(ys.filter((y) => y > 28).map((y) => [W - 2, y])),
      };

      const canvasRect = document.getElementById('stage').getBoundingClientRect();
      return {
        vpW: W,
        vpH: H,
        canvasCss: { w: canvasRect.width, h: canvasRect.height, left: canvasRect.left, top: canvasRect.top },
        canvasBuf: { w: document.getElementById('stage').width, h: document.getElementById('stage').height },
        stageMetrics: {
          viewScale: Number(m.viewScale.toFixed(4)),
          stageX: Number(m.stageX.toFixed(2)),
          stageY: Number(m.stageY.toFixed(2)),
          stageW: Number(m.stageW.toFixed(2)),
          stageH: Number(m.stageH.toFixed(2)),
          headerTopY: m.headerTopY != null ? Number(m.headerTopY.toFixed(2)) : null,
          headerLeftDx: m.headerLeftDx != null ? Number(m.headerLeftDx.toFixed(2)) : null,
          headerRightDx: m.headerRightDx != null ? Number(m.headerRightDx.toFixed(2)) : null,
          headerTopDy: m.headerTopDy != null ? Number(m.headerTopDy.toFixed(2)) : null,
        },
        topBlankPx: firstContentY,
        topBlankPct: Number(((firstContentY / H) * 100).toFixed(2)),
        brandTopPx: firstBrandY,
        brandLeftPx: firstBrandX,
        navTopPx: firstNavY,
        navRightMarginPx: W - 1 - lastNavX,
        ringCenterScreen: { x: Number(ringScreenCx.toFixed(2)), y: Number(ringScreenCy.toFixed(2)) },
        ringCenterOffset: {
          dx: Number((ringScreenCx - W / 2).toFixed(2)),
          dy: Number((ringScreenCy - H / 2).toFixed(2)),
          dyPct: Number((((ringScreenCy - H / 2) / H) * 100).toFixed(2)),
        },
        pixelRingCenter: { x: Number(pixelRingCx.toFixed(1)), y: Number(pixelRingCy.toFixed(1)) },
        pixelRingBBox: { minX: ringMinX, maxX: ringMaxX, minY: ringMinY, maxY: ringMaxY },
        edgeMaxDeltas,
      };
    })()`);

    report.sizes.push({ ...sz, file: shot.file, ...metrics });
    console.log(
      `[${phase}] ${sz.label}: topBlank=${metrics.topBlankPx}px (${metrics.topBlankPct}%), brandTop=${metrics.brandTopPx}px, brandLeft=${metrics.brandLeftPx}px, navTop=${metrics.navTopPx}px, navRightMargin=${metrics.navRightMarginPx}px, ringOffset=(${metrics.ringCenterOffset.dx}, ${metrics.ringCenterOffset.dy})px (${metrics.ringCenterOffset.dyPct}%), edges=${JSON.stringify(metrics.edgeMaxDeltas)}`,
    );
  }

  // 2) 连续拖拽拉伸序列实时同步检查
  const dragSteps = [
    [960, 600], [960, 660], [960, 740], [960, 820], [960, 900],
    [860, 900], [720, 900], [900, 720], [1160, 660], [1360, 620],
    [720, 450], [960, 600],
  ];
  for (const [w, h] of dragSteps) {
    await setViewport(w, h);
    const snap = await evaluate(`(() => {
      const c = document.getElementById('stage');
      const r = c.getBoundingClientRect();
      const s = window.__dashao.getState();
      return {
        targetW: ${w}, targetH: ${h},
        innerW: window.innerWidth, innerH: window.innerHeight,
        canvasW: c.width, canvasH: c.height,
        cssW: r.width, cssH: r.height, cssLeft: r.left, cssTop: r.top,
        transform: getComputedStyle(c).transform,
        vpW: s.stageMetrics.vpW, vpH: s.stageMetrics.vpH,
      };
    })()`);
    report.dragSequence.push(snap);
  }

  // 3) 竖长尺寸 (960x900) 与宽扁尺寸 (1360x620) 交互命中检查（Nav hover + PIP click + Config 展开与输入框对齐）
  // 3a) 在 960x900 与 1360x620 测试顶栏 Nav hover 与 PIP 点击命中
  for (const testSz of [{ w: 960, h: 900 }, { w: 1360, h: 620 }]) {
    await setViewport(testSz.w, testSz.h);
    await evaluate(`window.__dashao.tickManual(0)`);
    const targets = await evaluate(`(() => {
      const tb = window.__dashao.getState().topbar;
      const c = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
      return { pip: c(tb.pip.cardScreen), nav: c(tb.nav[2].hitScreen) };
    })()`);
    await realHover(targets.nav.x, targets.nav.y);
    const navCursor = await evaluate(`document.getElementById('stage').style.cursor`);
    await realHover(targets.pip.x, targets.pip.y);
    const pipCursor = await evaluate(`document.getElementById('stage').style.cursor`);
    let pipClickSwitched = null;
    if (testSz.w === 1360) {
      const beforeDisk = await evaluate(`window.__dashao.getState().disk.letter`);
      await realClick(targets.pip.x, targets.pip.y);
      await sleep(50);
      const afterDisk = await evaluate(`window.__dashao.getState().disk.letter`);
      pipClickSwitched = beforeDisk !== afterDisk;
      // 切回主盘并恢复完成态以便后续配置栏测试（带当前最新 scanId 避免被旧 id 过滤；推进切盘飞行与落定收尾时钟）
      await evaluate(`(async () => {
        await window.__dashao.switchDrive(0);
        const curId = window.__dashao.getState().scan.scanId || 99;
        window.__mockTauri.emit('scan-complete', { ...${JSON.stringify(FIXTURE)}, scanId: curId });
        window.__mockTauri.emit('scan-enhanced', { scanId: curId, generation: curId, evidenceReady: true });
        for (let i = 0; i < 80; i++) window.__dashao.tickManual(1 / 60);
      })()`);
    }
    report.interactionHitChecks.push({
      size: `${testSz.w}x${testSz.h}`,
      navTarget: targets.nav,
      navCursor,
      pipTarget: targets.pip,
      pipCursor,
      pipClickSwitched,
    });
  }

  // 3b) 拉到竖长尺寸 960x900，通过真实点击「去配置 AI」打开配置栏并截屏验证原生 input 对齐
  await setViewport(960, 900);
  await evaluate(`window.__dashao.tickManual(0)`);
  const goBtnPt = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const b = s.bubble?.buttons?.find((x) => x.key === 'go');
    if (!b) return null;
    return {
      x: m.stageX + (b.r.x + b.r.w / 2) * m.viewScale,
      y: m.stageY + (b.r.y + b.r.h / 2) * m.viewScale,
    };
  })()`);
  if (goBtnPt) {
    await realClick(goBtnPt.x, goBtnPt.y);
    await evaluate(`(() => {
      for (let i = 0; i < 160; i++) {
        const s = window.__dashao.tickManual(1 / 60);
        if (s.stage === 'config') break;
      }
    })()`);
  }
  const cfgShot = await saveShot(`${prefix}-tall-960x900-config.png`);
  const cfgInfo = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const modelEl = document.getElementById('ai-model-input');
    const keyEl = document.getElementById('ai-key-input');
    const mr = modelEl.getBoundingClientRect();
    const kr = keyEl.getBoundingClientRect();
    const expectedModel = s.configOverlay.modelRect
      ? {
          x: m.stageX + s.configOverlay.modelRect.x,
          y: m.stageY + s.configOverlay.modelRect.y,
          w: s.configOverlay.modelRect.w,
          h: s.configOverlay.modelRect.h,
        }
      : null;
    const expectedKey = s.configOverlay.keyRect
      ? {
          x: m.stageX + s.configOverlay.keyRect.x,
          y: m.stageY + s.configOverlay.keyRect.y,
          w: s.configOverlay.keyRect.w,
          h: s.configOverlay.keyRect.h,
        }
      : null;
    const diff = (a, b) => a && b ? {
      dx: Number((a.x - b.x).toFixed(2)),
      dy: Number((a.y - b.y).toFixed(2)),
      dw: Number((a.w - b.w).toFixed(2)),
      dh: Number((a.h - b.h).toFixed(2)),
    } : null;
    return {
      stage: s.stage,
      overlayVisible: s.configOverlay.visible,
      modelDom: { x: Number(mr.x.toFixed(2)), y: Number(mr.y.toFixed(2)), w: Number(mr.width.toFixed(2)), h: Number(mr.height.toFixed(2)) },
      keyDom: { x: Number(kr.x.toFixed(2)), y: Number(kr.y.toFixed(2)), w: Number(kr.width.toFixed(2)), h: Number(kr.height.toFixed(2)) },
      expectedModel,
      expectedKey,
      modelDiff: diff({ x: mr.x, y: mr.y, w: mr.width, h: mr.height }, expectedModel),
      keyDiff: diff({ x: kr.x, y: kr.y, w: kr.width, h: kr.height }, expectedKey),
    };
  })()`);
  // 在 960x900 下测试点击密钥框聚焦并输入
  if (cfgInfo.overlayVisible) {
    await realClick(cfgInfo.keyDom.x + cfgInfo.keyDom.w / 2, cfgInfo.keyDom.y + cfgInfo.keyDom.h / 2);
    const activeId = await evaluate(`document.activeElement?.id || null`);
    cfgInfo.clickedKeyFocused = activeId === 'ai-key-input';
    // 同时再拉伸到 720x900 测一次输入框实时跟随
    await setViewport(720, 900);
    await evaluate(`window.__dashao.tickManual(0)`);
    const cfg720Shot = await saveShot(`${prefix}-narrow-tall-720x900-config.png`);
    const cfg720 = await evaluate(`(() => {
      const s = window.__dashao.getState();
      const m = s.stageMetrics;
      const mr = document.getElementById('ai-model-input').getBoundingClientRect();
      const kr = document.getElementById('ai-key-input').getBoundingClientRect();
      const em = s.configOverlay.modelRect;
      const ek = s.configOverlay.keyRect;
      return {
        modelDom: { x: Number(mr.x.toFixed(2)), y: Number(mr.y.toFixed(2)), w: Number(mr.width.toFixed(2)), h: Number(mr.height.toFixed(2)) },
        keyDom: { x: Number(kr.x.toFixed(2)), y: Number(kr.y.toFixed(2)), w: Number(kr.width.toFixed(2)), h: Number(kr.height.toFixed(2)) },
        modelErr: em ? Number(Math.max(Math.abs(mr.x - (m.stageX + em.x)), Math.abs(mr.y - (m.stageY + em.y)), Math.abs(mr.width - em.w), Math.abs(mr.height - em.h)).toFixed(2)) : null,
        keyErr: ek ? Number(Math.max(Math.abs(kr.x - (m.stageX + ek.x)), Math.abs(kr.y - (m.stageY + ek.y)), Math.abs(kr.width - ek.w), Math.abs(kr.height - ek.h)).toFixed(2)) : null,
      };
    })()`);
    cfgInfo.narrow720x900 = { file: cfg720Shot.file, ...cfg720 };
  }
  report.configTallCheck = { file: cfgShot.file, ...cfgInfo };

  // 4) 棒 D：多尺寸下的运行小气泡 + 底部固定条 + 详情覆盖层布局核对（含 1280×800 基准与 720×450 小窗不裁切）
  report.aiRunningLayout = [];
  await setViewport(1280, 800);
  await evaluate(`(async () => {
    window.__dashao.frame('home');
    const curId = window.__dashao.getState().scan.scanId || 1;
    window.__mockTauri.emit('scan-enhanced', { scanId: curId, generation: curId, evidenceReady: true });
    window.__mockTauri.emit('ai-config-changed', { provider: 'deepseek', model: 'offline-model', baseUrl: 'https://example.invalid/v1', saved: true, hasApiKey: true, apiKeyLen: 14, configured: true });
    for (let i = 0; i < 10; i++) window.__dashao.tickManual(1 / 60);
    const bStart = window.__dashao.getState().bubble?.buttons?.find((x) => x.key === 'start');
    if (bStart) window.__dashao.clickLogical(bStart.r.x + bStart.r.w / 2, bStart.r.y + bStart.r.h / 2);
  })()`);
  await sleep(80);
  await evaluate(`(() => {
    const bOk = window.__dashao.getState().bubble?.buttons?.find((x) => x.key === 'confirmOk');
    if (bOk) window.__dashao.clickLogical(bOk.r.x + bOk.r.w / 2, bOk.r.y + bOk.r.h / 2);
  })()`);
  await sleep(100);
  await evaluate(`for (let i = 0; i < 40; i++) window.__dashao.tickManual(1 / 60);`);

  const aiSizes = [
    { key: '1280x800', w: 1280, h: 800 },
    { key: '960x600', w: 960, h: 600 },
    { key: '960x900', w: 960, h: 900 },
    { key: '720x900', w: 720, h: 900 },
    { key: '1360x620', w: 1360, h: 620 },
    { key: '720x450', w: 720, h: 450 },
  ];
  for (const sz of aiSizes) {
    await setViewport(sz.w, sz.h);
    await evaluate(`window.__dashao.tickManual(0)`);
    const snapRun = await evaluate(`(() => {
      const s = window.__dashao.getState();
      const m = s.stageMetrics;
      const b = s.bubble;
      const bar = document.getElementById('ai-control');
      const panel = document.getElementById('ai-result');
      const br = bar.getBoundingClientRect();
      const pb = bar.querySelector('button[data-action="pause"]').getBoundingClientRect();
      const db = bar.querySelector('button[data-action="details"]').getBoundingClientRect();
      const px = pb.left + pb.width / 2, py = pb.top + pb.height / 2;
      const dx = db.left + db.width / 2, dy = db.top + db.height / 2;
      return {
        vpW: window.innerWidth,
        vpH: window.innerHeight,
        ringCx: Number((m.stageX + s.ringPose.cx * m.viewScale).toFixed(2)),
        ringCy: Number((m.stageY + s.ringPose.cy * m.viewScale).toFixed(2)),
        panelHidden: panel.hidden,
        barHidden: bar.hidden,
        bubble: b ? { kind: b.kind, x: b.x, y: b.y, w: b.w, h: b.h, btnCount: b.buttons.length } : null,
        barRect: { left: Number(br.left.toFixed(2)), top: Number(br.top.toFixed(2)), right: Number(br.right.toFixed(2)), bottom: Number(br.bottom.toFixed(2)), width: Number(br.width.toFixed(2)), height: Number(br.height.toFixed(2)), cx: Number((br.left + br.width / 2).toFixed(2)) },
        pauseHit: bar.querySelector('button[data-action="pause"]').contains(document.elementFromPoint(px, py)),
        detailHit: bar.querySelector('button[data-action="details"]').contains(document.elementFromPoint(dx, dy)),
      };
    })()`);
    // 点开详情核对无推环、不挡底条与环心，再收起
    await evaluate(`document.querySelector('#ai-control button[data-action="details"]').click()`);
    await sleep(40);
    const snapDet = await evaluate(`(() => {
      const s = window.__dashao.getState();
      const m = s.stageMetrics;
      const panel = document.getElementById('ai-result');
      const bar = document.getElementById('ai-control');
      const pr = panel.getBoundingClientRect();
      const br = bar.getBoundingClientRect();
      const overlap = pr.left < br.right && pr.right > br.left && pr.top < br.bottom && pr.bottom > br.top;
      return {
        layout: panel.dataset.layout,
        ringCx: Number((m.stageX + s.ringPose.cx * m.viewScale).toFixed(2)),
        ringCy: Number((m.stageY + s.ringPose.cy * m.viewScale).toFixed(2)),
        panelRect: { left: Number(pr.left.toFixed(2)), top: Number(pr.top.toFixed(2)), right: Number(pr.right.toFixed(2)), bottom: Number(pr.bottom.toFixed(2)), width: Number(pr.width.toFixed(2)), height: Number(pr.height.toFixed(2)) },
        barOverlap: overlap,
        discTop: Number((m.stageY + (400 - 116) * m.viewScale).toFixed(2)),
      };
    })()`);
    await evaluate(`document.querySelector('#ai-control button[data-action="details"]').click()`);
    await sleep(30);
    report.aiRunningLayout.push({ size: sz.key, run: snapRun, details: snapDet });
  }
  await setViewport(960, 600);

  if (phase === 'after') {
    // 严格验收断言
    for (const s of report.sizes) {
      assert(s.canvasBuf.w === s.vpW && s.canvasBuf.h === s.vpH, `canvas buf mismatch at ${s.label}`);
      assert(s.canvasCss.w === s.vpW && s.canvasCss.h === s.vpH, `canvas css mismatch at ${s.label}`);
      assert(
        s.edgeMaxDeltas.top <= 2 &&
          s.edgeMaxDeltas.bottom <= 2 &&
          s.edgeMaxDeltas.left <= 2 &&
          s.edgeMaxDeltas.right <= 2,
        `border color mismatch at ${s.label}: ${JSON.stringify(s.edgeMaxDeltas)}`,
      );
      // 顶栏贴顶：顶部空白带应仅在标题栏净空范围内（<= 45px 且 <= 9% 视口高）
      assert(s.topBlankPx <= 45 && s.topBlankPct <= 9.0, `top blank too large at ${s.label}: ${s.topBlankPx}px (${s.topBlankPct}%)`);
      // 顶栏贴左：品牌图标与左置导航/盘芯片组贴近左缘（品牌距左 <= 60px），右上角已清空业务元素
      assert(s.brandLeftPx <= 60, `brand too far from left at ${s.label}: ${s.brandLeftPx}px`);
      // 圆环中心落在视口视觉中心附近（仅避让标题栏的小偏移：|dx| <= 1px, |dy| <= 18px）
      assert(
        Math.abs(s.ringCenterOffset.dx) <= 1.0 && Math.abs(s.ringCenterOffset.dy) <= 18.0,
        `ring center offset too large at ${s.label}: ${JSON.stringify(s.ringCenterOffset)}`,
      );
    }
    for (const d of report.dragSequence) {
      assert(
        d.canvasW === d.targetW && d.canvasH === d.targetH && d.cssW === d.targetW && d.cssH === d.targetH && d.cssLeft === 0 && d.cssTop === 0,
        `drag resize sync failed: ${JSON.stringify(d)}`,
      );
    }
    for (const h of report.interactionHitChecks) {
      assert(h.navCursor === 'pointer' && h.pipCursor === 'pointer', `pinned chrome hover/hit failed: ${JSON.stringify(h)}`);
      if (h.pipClickSwitched !== null) {
        assert(h.pipClickSwitched === true, `pinned PIP real click did not switch drive: ${JSON.stringify(h)}`);
      }
    }
    assert(
      report.configTallCheck.stage === 'config' &&
        report.configTallCheck.overlayVisible &&
        report.configTallCheck.clickedKeyFocused &&
        Math.abs(report.configTallCheck.modelDiff.dx) <= 1 &&
        Math.abs(report.configTallCheck.modelDiff.dy) <= 1 &&
        Math.abs(report.configTallCheck.keyDiff.dx) <= 1 &&
        Math.abs(report.configTallCheck.keyDiff.dy) <= 1 &&
        report.configTallCheck.narrow720x900.modelErr <= 1 &&
        report.configTallCheck.narrow720x900.keyErr <= 1,
      `tall config overlay alignment failed: ${JSON.stringify(report.configTallCheck)}`,
    );
    for (const row of report.aiRunningLayout) {
      const r = row.run;
      const d = row.details;
      assert(r.panelHidden && !r.barHidden, `ai running default state wrong at ${row.size}: ${JSON.stringify(r)}`);
      assert(r.bubble && r.bubble.kind === 'running' && r.bubble.x === 900 && r.bubble.y === 176 && r.bubble.h === 64 && r.bubble.btnCount === 0,
        `ai running bubble wrong at ${row.size}: ${JSON.stringify(r.bubble)}`);
      assert(r.barRect.left >= 0 && r.barRect.right <= r.vpW && r.barRect.top >= 0 && r.barRect.bottom <= r.vpH,
        `ai bottom bar clipped at ${row.size}: ${JSON.stringify(r.barRect)}`);
      assert(r.pauseHit && r.detailHit, `ai bottom bar hit target occluded at ${row.size}: ${JSON.stringify(r)}`);
      if (row.size === '1280x800') {
        assert(Math.abs(r.barRect.cx - 640) <= 0.6 && Math.abs(r.barRect.top - 706) <= 0.6 && Math.abs(r.barRect.height - 46) <= 0.6,
          `1280x800 bottom bar geometry mismatch: ${JSON.stringify(r.barRect)}`);
      }
      assert(Math.abs(d.ringCx - r.ringCx) < 0.01 && Math.abs(d.ringCy - r.ringCy) < 0.01,
        `details open shifted ring at ${row.size}: ${JSON.stringify(d)} vs ${JSON.stringify(r)}`);
      assert(!d.barOverlap && d.panelRect.left >= 0 && d.panelRect.right <= r.vpW && d.panelRect.bottom <= r.vpH,
        `details overlay out of bounds or overlapped bar at ${row.size}: ${JSON.stringify(d)}`);
      if (d.layout === 'overlay-band') {
        assert(d.panelRect.bottom <= d.discTop + 1, `overlay-band overlapped ring disc at ${row.size}: ${JSON.stringify(d)}`);
      }
    }
    assert(exceptions.length === 0 && consoleErrors.length === 0, `errors: ${exceptions.join(';')} ${consoleErrors.join(';')}`);
    console.log('ALL AFTER ASSERTIONS PASSED!');
  }

  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, `${prefix}-report.json`), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
