// 主界面悬浮动效全项验收与视觉取证脚本（零 npm 依赖，Node 24 原生 WebSocket + Headless Chrome CDP）
// 输出：
//   - verify/hover-01-nav-tabs.png              顶部导航页签（悬停前后 + 跨页签滑移）
//   - verify/hover-02-pip-drive-chip.png        右上盘芯片（D: 新加卷 上浮+投影+柔光）
//   - verify/hover-03-bubble-buttons.png        完成气泡按钮（重新扫描/去配置 AI）
//   - verify/hover-04-config-controls.png       配置栏按钮/服务商胶囊/关闭 X
//   - verify/hover-05-ring-sector-real.png      真实/fixture 扇区与标签联动（含标签双向触发）
//   - verify/hover-06-ring-sector-snapshot.png  快照假数据（762 GB）扇区与标签联动
//   - verify/hover-07-brand-and-warn.png        左上 Logo/品牌字 + 统计不完整警告行
//   - verify/hover-08-stretched-hover.png       拉伸窗口（1360x620 / 820x760）悬停对齐实证
//   - verify/hover-sweep-strip.png              鼠标依次扫过各元素的连续帧 contact strip
//   - verify/hover-verify-report.json           全量断言、cursor 表、回稳检测、rAF 帧间隔抽样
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

const FIXTURE = {
  scanId: 1,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 15,
  unreadable: 12,
  incomplete: true,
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
  let p = decodeURIComponent(url.pathname);
  if (p.endsWith('/')) p += 'index.html';
  const full = normalize(join(distRoot, p));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-hover-verify-'));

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

async function shotB64() {
  const r = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  return r.data;
}

async function moveMouse(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
}

async function clickMouse(x, y) {
  await moveMouse(x, y);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

async function leaveWindow() {
  await evaluate(`(() => {
    const c = document.getElementById('stage');
    c.dispatchEvent(new PointerEvent('pointerleave', { bubbles: false }));
    window.dispatchEvent(new Event('blur'));
  })()`);
}

async function makeCompareSheet(items, filename, { cols = 2, tileW = 480, tileH = 300, crop = null } = {}) {
  const dataUrl = await evaluate(`(async () => {
    const items = ${JSON.stringify(items.map((f) => ({ label: f.label, src: 'data:image/png;base64,' + f.b64, crop: f.crop || crop })))};
    const imgs = await Promise.all(items.map((f) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res({ label: f.label, im, crop: f.crop });
      im.onerror = rej;
      im.src = f.src;
    })));
    const tw = ${tileW}, th = ${tileH}, pad = 14, capH = 26, cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#e6e1d5';
    ctx.fillRect(0, 0, c.width, c.height);
    imgs.forEach((item, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad);
      const y = pad + row * (th + capH + pad);
      ctx.fillStyle = '#fffef9';
      ctx.fillRect(x - 1, y - 1, tw + 2, th + capH + 2);
      if (item.crop) {
        const r = item.crop;
        ctx.drawImage(item.im, r.x, r.y, r.w, r.h, x, y, tw, th);
      } else {
        ctx.drawImage(item.im, x, y, tw, th);
      }
      ctx.strokeStyle = 'rgba(24,24,23,0.12)';
      ctx.lineWidth = 1;
      ctx.strokeRect(x - 0.5, y - 0.5, tw + 1, th + capH + 1);
      ctx.fillStyle = '#181817';
      ctx.font = '600 12px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(item.label, x + 8, y + th + 17);
    });
    return c.toDataURL('image/png');
  })()`);
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  return full;
}

async function computePixelDiff(b64A, b64B, region = null) {
  return await evaluate(`(async () => {
    const load = (b64) => new Promise((res, rej) => {
      const i = new Image();
      i.onload = () => res(i);
      i.onerror = rej;
      i.src = 'data:image/png;base64,' + b64;
    });
    const [a, b] = await Promise.all([load(${JSON.stringify(b64A)}), load(${JSON.stringify(b64B)})]);
    const c = document.createElement('canvas');
    c.width = a.width; c.height = a.height;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(a, 0, 0);
    const r = ${JSON.stringify(region)} || { x: 0, y: 0, w: a.width, h: a.height };
    const da = ctx.getImageData(r.x, r.y, r.w, r.h).data;
    ctx.clearRect(0, 0, c.width, c.height);
    ctx.drawImage(b, 0, 0);
    const db = ctx.getImageData(r.x, r.y, r.w, r.h).data;
    let diff = 0, maxD = 0;
    for (let i = 0; i < da.length; i += 4) {
      const d = Math.max(Math.abs(da[i]-db[i]), Math.abs(da[i+1]-db[i+1]), Math.abs(da[i+2]-db[i+2]));
      if (d > 4) { diff++; if (d > maxD) maxD = d; }
    }
    return { diffPixels: diff, maxDelta: maxD };
  })()`);
}

let mockScriptId = null;
async function clearMock() {
  if (mockScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: mockScriptId }).catch(() => {});
    mockScriptId = null;
  }
}

async function installTauriMock() {
  await clearMock();
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const state = { drives: ${JSON.stringify(realDrives)}, lastScanPath: null, stopCalls: 0 };
    const winObj = {
      label: 'main', minimize: async () => {}, toggleMaximize: async () => {}, isMaximized: async () => false,
      close: async () => {}, startDragging: async () => {}, show: async () => {}, center: async () => {},
      scaleFactor: async () => 1, setMinSize: async () => {}, setResizable: async () => {},
      setShadow: async () => {}, setBackgroundColor: async () => {},
    };
    window.__mockTauri = {
      state,
      emit: (n, p) => (listeners.get(n) || []).forEach((fn) => fn({ event: n, payload: p })),
    };
    window.__TAURI__ = {
      dpi: { LogicalSize: class {}, PhysicalSize: class {}, LogicalPosition: class {}, PhysicalPosition: class {} },
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === 'list_drives') return state.drives;
          if (cmd === 'start_scan') { scanSeq += 1; state.lastScanPath = args.path || 'C:\\\\'; return { scanId: scanSeq, root: state.lastScanPath }; }
          if (cmd === 'stop_scan') { state.stopCalls += 1; return true; }
          return null;
        },
      },
      event: { listen: async (n, cb) => { if (!listeners.has(n)) listeners.set(n, []); listeners.get(n).push(cb); return () => {}; } },
      window: {
        getCurrentWindow: () => winObj,
        currentMonitor: async () => ({ scaleFactor: 1, workArea: { position: { x: 0, y: 0 }, size: { width: 1920, height: 1040 } } }),
      },
      webviewWindow: { getCurrentWebviewWindow: () => ({ label: 'main', setBackgroundColor: async () => {} }) },
    };
  })();`;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: src });
  mockScriptId = r.identifier;
}

async function openPage(url) {
  await send('Page.navigate', { url });
  for (let i = 0; i < 100; i++) {
    if (await evaluate('typeof window.__dashao !== "undefined"')) break;
    await sleep(40);
  }
  await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
}

async function logicalToScreen(lx, ly, chrome = null) {
  return await evaluate(`(() => {
    const m = window.__dashao.getState().stageMetrics;
    const dx = ${chrome === 'right' ? 'm.headerRightDx' : chrome === 'left' ? 'm.headerLeftDx' : '0'};
    const dy = ${chrome ? 'm.headerTopDy' : '0'};
    return {
      x: m.stageX + (${lx} + dx) * m.viewScale,
      y: m.stageY + (${ly} + dy) * m.viewScale,
    };
  })()`);
}

const report = {
  timestamp: new Date().toISOString(),
  assertions: [],
  cursors: {},
  pixelDiffs: {},
  stretchedChecks: [],
  interruptChecks: {},
  rafAfter: {},
  screenshots: [],
  ok: false,
};
function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');

  // =========================================================================
  // PART 1: Tauri 真实/fixture 完成态首页（含 12 项未读警告行 + 2 块盘）@ 960x600
  // =========================================================================
  await installTauriMock();
  await setViewport(960, 600);
  await openPage(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, evidenceReady: true })`);
  await sleep(320);

  // 确保无悬停基准帧
  await leaveWindow();
  await sleep(360);
  const restState = await evaluate('window.__dashao.getState()');
  assert(restState.hover.activeLabel === null && restState.hover.cursor === 'default', `rest hover not clean: ${JSON.stringify(restState.hover)}`);
  const restB64 = await shotB64();

  // ---- 1) 顶部导航页签（左置新版式：品牌右侧 空间概览 / 文件浏览 / 回收记录）
  const navPts = await evaluate(`(() => {
    const tb = window.__dashao.getState().topbar;
    const c = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
    return {
      overview: c(tb.nav[0].hitScreen),
      files: c(tb.nav[1].hitScreen),
      recycle: c(tb.nav[2].hitScreen),
    };
  })()`);

  await moveMouse(navPts.files.x, navPts.files.y);
  await sleep(280);
  const stNavFiles = await evaluate('window.__dashao.getState()');
  assert(stNavFiles.hover.nav[1] > 0.85 && stNavFiles.hover.navPillA > 0.85 && stNavFiles.hover.cursor === 'pointer',
    `nav files hover failed: ${JSON.stringify(stNavFiles.hover)}`);
  const b64NavFiles = await shotB64();
  report.cursors.navFiles = stNavFiles.hover.cursor;

  await moveMouse(navPts.recycle.x, navPts.recycle.y);
  await sleep(280);
  const stNavRecycle = await evaluate('window.__dashao.getState()');
  assert(stNavRecycle.hover.nav[2] > 0.85 && stNavRecycle.hover.nav[1] < 0.15 && stNavRecycle.hover.cursor === 'pointer',
    `nav recycle hover failed: ${JSON.stringify(stNavRecycle.hover)}`);
  const b64NavRecycle = await shotB64();
  report.cursors.navRecycle = stNavRecycle.hover.cursor;

  await moveMouse(navPts.overview.x, navPts.overview.y);
  await sleep(280);
  const stNavOverview = await evaluate('window.__dashao.getState()');
  assert(stNavOverview.hover.nav[0] > 0.85 && stNavOverview.hover.cursor === 'pointer',
    `nav overview hover failed: ${JSON.stringify(stNavOverview.hover)}`);
  const b64NavOverview = await shotB64();
  report.cursors.navOverview = stNavOverview.hover.cursor;

  const navDiff = await computePixelDiff(restB64, b64NavFiles, { x: 100, y: 18, w: 230, h: 52 });
  assert(navDiff.diffPixels > 120, `nav hover visual diff too small: ${JSON.stringify(navDiff)}`);
  report.pixelDiffs.nav = navDiff;
  const shotNav = await makeCompareSheet(
    [
      { label: '改前/静止态：顶部导航（左置新版式）', b64: restB64 },
      { label: '悬停「文件浏览」：下划线生长 + 底托滑移', b64: b64NavFiles },
      { label: '悬停「回收记录」：底托平滑滑移 + 字色加深', b64: b64NavRecycle },
      { label: '悬停「空间概览」：当前页橙线柔光加宽', b64: b64NavOverview },
    ],
    'hover-01-nav-tabs.png',
    { cols: 2, tileW: 440, tileH: 130, crop: { x: 16, y: 16, w: 300, h: 80 } },
  );
  report.screenshots.push(shotNav);
  pass('元素1-顶部导航页签悬停动效与 cursor=pointer 通过', { navDiff, cursor: stNavFiles.hover.cursor });

  // ---- 2) 左置盘芯片（D: 新加卷 / 容量 / 小圆环）
  const pipPt = await evaluate(`(() => {
    const r = window.__dashao.getState().topbar.pip.cardScreen;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await moveMouse(pipPt.x, pipPt.y);
  await sleep(320);
  const stPip = await evaluate('window.__dashao.getState()');
  assert(stPip.hover.pip > 0.85 && stPip.hover.cursor === 'pointer', `pip hover failed: ${JSON.stringify(stPip.hover)}`);
  const b64Pip = await shotB64();
  report.cursors.pipDriveChip = stPip.hover.cursor;
  const pipDiff = await computePixelDiff(restB64, b64Pip, { x: 14, y: 54, w: 196, h: 68 });
  assert(pipDiff.diffPixels > 300, `pip hover visual diff too small: ${JSON.stringify(pipDiff)}`);
  report.pixelDiffs.pip = pipDiff;
  const shotPip = await makeCompareSheet(
    [
      { label: '静止态：左置盘芯片（无常驻边框）', b64: restB64 },
      { label: '悬停态：整块上浮 + 阴影加深 + 聚光 + 橙环', b64: b64Pip },
    ],
    'hover-02-pip-drive-chip.png',
    { cols: 2, tileW: 440, tileH: 170, crop: { x: 12, y: 50, w: 226, h: 88 } },
  );
  report.screenshots.push(shotPip);
  pass('元素2-右上盘芯片悬停上浮+投影+辉光与 cursor=pointer 通过', { pipDiff, pipP: stPip.hover.pip });

  // ---- 3) 完成气泡按钮（重新扫描 / 去配置 AI）
  const bubBtns = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    return s.bubble.buttons.map((b) => ({
      key: b.key,
      label: b.label,
      x: m.stageX + (b.r.x + b.r.w * 0.32) * m.viewScale,
      y: m.stageY + (b.r.y + b.r.h * 0.5) * m.viewScale,
    }));
  })()`);
  const rescanBtn = bubBtns.find((b) => b.key === 'rescan');
  const goBtn = bubBtns.find((b) => b.key === 'go');

  await moveMouse(rescanBtn.x, rescanBtn.y);
  await sleep(260);
  const stRescan = await evaluate('window.__dashao.getState()');
  assert(stRescan.hover.bubbleBtns.rescan > 0.85 && stRescan.hover.cursor === 'pointer',
    `bubble rescan hover failed: ${JSON.stringify(stRescan.hover)}`);
  const b64BubRescan = await shotB64();
  report.cursors.bubbleRescan = stRescan.hover.cursor;

  await moveMouse(goBtn.x, goBtn.y);
  await sleep(160); // 捕捉光泽扫过中段 + 上浮放大
  const stGo = await evaluate('window.__dashao.getState()');
  assert(stGo.hover.bubbleBtns.go > 0.7 && stGo.hover.cursor === 'pointer',
    `bubble go hover failed: ${JSON.stringify(stGo.hover)}`);
  const b64BubGo = await shotB64();
  report.cursors.bubbleGo = stGo.hover.cursor;

  const bubDiff1 = await computePixelDiff(restB64, b64BubRescan, { x: 630, y: 130, w: 320, h: 110 });
  const bubDiff2 = await computePixelDiff(restB64, b64BubGo, { x: 630, y: 130, w: 320, h: 110 });
  assert(bubDiff1.diffPixels > 180 && bubDiff2.diffPixels > 180, `bubble button visual diffs too small`);
  report.pixelDiffs.bubbleRescan = bubDiff1;
  report.pixelDiffs.bubbleGo = bubDiff2;
  const shotBub = await makeCompareSheet(
    [
      { label: '静止态：完成气泡按钮', b64: restB64 },
      { label: '悬停「重新扫描」：入口径向填充 + 描边提亮', b64: b64BubRescan },
      { label: '悬停「去配置 AI」：斜向光泽扫过 + 弹性微放大', b64: b64BubGo },
    ],
    'hover-03-bubble-buttons.png',
    { cols: 3, tileW: 360, tileH: 150, crop: { x: 626, y: 128, w: 324, h: 118 } },
  );
  report.screenshots.push(shotBub);
  pass('元素3-完成气泡内「重新扫描」「去配置 AI」悬停动效通过', { bubDiff1, bubDiff2 });

  // ---- 4) 圆环扇区与标签联动（真实/fixture 数据：扇区触发 + 外部标签双向触发）
  const sectorPts = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const app = s.arcs.find((a) => a.cat === 'app');
    const cache = s.arcs.find((a) => a.cat === 'cache');
    const midApp = ((app.a0 + app.a1) / 2) * Math.PI / 180;
    const midCache = ((cache.a0 + cache.a1) / 2) * Math.PI / 180;
    return {
      appArc: { x: m.stageX + (640 + 168 * Math.cos(midApp)) * m.viewScale, y: m.stageY + (408 + 168 * Math.sin(midApp)) * m.viewScale },
      cacheLabel: { x: m.stageX + (640 + 252 * Math.cos(midCache)) * m.viewScale, y: m.stageY + (408 + 252 * Math.sin(midCache)) * m.viewScale },
    };
  })()`);

  await moveMouse(sectorPts.appArc.x, sectorPts.appArc.y);
  await sleep(300);
  const stAppSec = await evaluate('window.__dashao.getState()');
  assert(stAppSec.hover.activeSectorId === 'app' && stAppSec.hover.maxSector > 0.85 && stAppSec.hover.cursor === 'default',
    `sector app hover failed: ${JSON.stringify(stAppSec.hover)}`);
  const b64SecApp = await shotB64();
  report.cursors.ringSector = stAppSec.hover.cursor;

  await moveMouse(sectorPts.cacheLabel.x, sectorPts.cacheLabel.y);
  await sleep(300);
  const stCacheLbl = await evaluate('window.__dashao.getState()');
  assert(stCacheLbl.hover.activeSectorId === 'cache' && stCacheLbl.hover.maxSector > 0.85,
    `bidirectional label->sector hover failed: ${JSON.stringify(stCacheLbl.hover)}`);
  const b64SecCache = await shotB64();

  const secDiff = await computePixelDiff(restB64, b64SecApp, { x: 180, y: 90, w: 600, h: 460 });
  assert(secDiff.diffPixels > 1200, `sector+label visual diff too small: ${JSON.stringify(secDiff)}`);
  report.pixelDiffs.sectorReal = secDiff;
  const shotSecReal = await makeCompareSheet(
    [
      { label: '静止态：圆环扇区与外部标签', b64: restB64 },
      { label: '悬停「应用与游戏」：外浮+高光弧+容量占比+邻项柔化', b64: b64SecApp },
      { label: '悬停外部标签「缓存与残留」：反向联动对应扇区外浮', b64: b64SecCache },
    ],
    'hover-05-ring-sector-real.png',
    { cols: 3, tileW: 420, tileH: 310, crop: { x: 180, y: 100, w: 600, h: 440 } },
  );
  report.screenshots.push(shotSecReal);
  pass('元素4-真实/fixture 圆环扇区+标签联动（含双向触发）通过', { secDiff, cacheTriggered: stCacheLbl.hover.activeSectorId });

  // ---- 5) 左上 Logo/品牌字 + 统计不完整警告行
  const brandPt = await logicalToScreen(78, 56, 'left');
  await moveMouse(brandPt.x, brandPt.y);
  await sleep(280);
  const stBrand = await evaluate('window.__dashao.getState()');
  assert(stBrand.hover.brand > 0.85 && stBrand.hover.cursor === 'default', `brand hover failed: ${JSON.stringify(stBrand.hover)}`);
  const b64Brand = await shotB64();
  report.cursors.brand = stBrand.hover.cursor;

  const warnPt = await evaluate(`(() => {
    const r = window.__dashao.getState().topbar.warn.screen;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await moveMouse(warnPt.x, warnPt.y);
  await sleep(220);
  const stWarn = await evaluate('window.__dashao.getState()');
  assert(stWarn.hover.warn > 0.8 && stWarn.hover.cursor === 'pointer', `warn hover failed: ${JSON.stringify(stWarn.hover)}`);
  const b64Warn = await shotB64();
  report.cursors.warnLine = stWarn.hover.cursor;

  const brandDiff = await computePixelDiff(restB64, b64Brand, { x: 16, y: 16, w: 140, h: 55 });
  const warnDiff = await computePixelDiff(restB64, b64Warn, { x: 16, y: 104, w: 280, h: 42 });
  assert(brandDiff.diffPixels > 60 && warnDiff.diffPixels > 250, `brand/warn diff too small: ${JSON.stringify({ brandDiff, warnDiff })}`);
  report.pixelDiffs.brand = brandDiff;
  report.pixelDiffs.warnLine = warnDiff;
  const shotBrandWarn = await makeCompareSheet(
    [
      { label: '静止态：左上品牌区与顺延警告行', b64: restB64 },
      { label: '悬停左上 Logo/品牌字：橙叶微转+品牌底线', b64: b64Brand },
      { label: '悬停统计不完整警告行：琥珀柔底胶囊+光泽扫过', b64: b64Warn },
    ],
    'hover-07-brand-and-warn.png',
    { cols: 3, tileW: 360, tileH: 168, crop: { x: 14, y: 16, w: 310, h: 144 } },
  );
  report.screenshots.push(shotBrandWarn);
  pass('元素5-左上品牌字与统计不完整警告行克制悬浮反馈通过', { brandDiff, warnDiff });

  // ---- 6) 配置栏内按钮（服务商胶囊 / 测试连接 / 保存并启用 / 关闭 X）+ morph 中途打断清理
  await clickMouse(goBtn.x, goBtn.y);
  await sleep(950); // 等待展开动画完整到达 config 稳态
  await leaveWindow();
  await sleep(320);
  const cfgRestState = await evaluate('window.__dashao.getState()');
  assert(cfgRestState.stage === 'config', `expected config stage after clicking go, got ${cfgRestState.stage}`);
  const b64CfgRest = await shotB64();

  const cfgPts = await evaluate(`(() => {
    const m = window.__dashao.getState().stageMetrics;
    const pt = (lx, ly) => ({ x: m.stageX + lx * m.viewScale, y: m.stageY + ly * m.viewScale });
    return {
      deepseek: pt(346, 736),
      gemini: pt(424, 736),
      custom: pt(492, 736),
      test: pt(910, 736),
      save: pt(1022, 736),
      close: pt(1082, 696),
    };
  })()`);
  // 从实际 layout 动态查精确按钮中心，避免字体宽度微差
  const exactCfgPts = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const kr = s.configOverlay.keyRect; // screen px
    const keyRightLog = (kr.x + kr.w) / m.viewScale;
    const pt = (lx, ly) => ({ x: m.stageX + lx * m.viewScale, y: m.stageY + ly * m.viewScale });
    return {
      deepseek: pt(348, 736),
      gemini: pt(428, 736),
      custom: pt(496, 736),
      test: pt(keyRightLog + 18 + 44, 736),
      save: pt(keyRightLog + 18 + 88 + 12 + 49, 736),
      close: pt(Math.min(1106, keyRightLog + 18 + 88 + 12 + 98), 696),
    };
  })()`);
  void cfgPts;

  await moveMouse(exactCfgPts.deepseek.x, exactCfgPts.deepseek.y);
  await sleep(180);
  const stCfgDeep = await evaluate('window.__dashao.getState()');
  assert(stCfgDeep.hover.cfg.provider_deepseek > 0.7 && stCfgDeep.hover.cursor === 'pointer',
    `cfg deepseek hover failed: ${JSON.stringify(stCfgDeep.hover)}`);
  const b64CfgDeep = await shotB64();

  await moveMouse(exactCfgPts.gemini.x, exactCfgPts.gemini.y);
  await sleep(260);
  const stCfgGem = await evaluate('window.__dashao.getState()');
  assert(stCfgGem.hover.cfg.provider_gemini > 0.85 && stCfgGem.hover.cursor === 'pointer',
    `cfg gemini hover failed: ${JSON.stringify(stCfgGem.hover)}`);
  const b64CfgGem = await shotB64();
  report.cursors.cfgProvider = stCfgGem.hover.cursor;

  await moveMouse(exactCfgPts.test.x, exactCfgPts.test.y);
  await sleep(260);
  const stCfgTest = await evaluate('window.__dashao.getState()');
  assert(stCfgTest.hover.cfg.test > 0.85 && stCfgTest.hover.cursor === 'pointer',
    `cfg test hover failed: ${JSON.stringify(stCfgTest.hover)}`);
  const b64CfgTest = await shotB64();
  report.cursors.cfgTest = stCfgTest.hover.cursor;

  await moveMouse(exactCfgPts.save.x, exactCfgPts.save.y);
  await sleep(150);
  const stCfgSave = await evaluate('window.__dashao.getState()');
  assert(stCfgSave.hover.cfg.save > 0.7 && stCfgSave.hover.cursor === 'pointer',
    `cfg save hover failed: ${JSON.stringify(stCfgSave.hover)}`);
  const b64CfgSave = await shotB64();
  report.cursors.cfgSave = stCfgSave.hover.cursor;

  await moveMouse(exactCfgPts.close.x, exactCfgPts.close.y);
  await sleep(280);
  const stCfgClose = await evaluate('window.__dashao.getState()');
  assert(stCfgClose.hover.cfg.close > 0.85 && stCfgClose.hover.cursor === 'pointer',
    `cfg close hover failed: ${JSON.stringify(stCfgClose.hover)}`);
  const b64CfgClose = await shotB64();
  report.cursors.cfgClose = stCfgClose.hover.cursor;

  const cfgDiffSave = await computePixelDiff(b64CfgRest, b64CfgSave, { x: 100, y: 500, w: 760, h: 90 });
  const cfgDiffClose = await computePixelDiff(b64CfgRest, b64CfgClose, { x: 100, y: 500, w: 760, h: 90 });
  assert(cfgDiffSave.diffPixels > 180 && cfgDiffClose.diffPixels > 40, `cfg diffs too small: ${JSON.stringify({ cfgDiffSave, cfgDiffClose })}`);
  report.pixelDiffs.cfgSave = cfgDiffSave;
  report.pixelDiffs.cfgClose = cfgDiffClose;
  const shotCfg = await makeCompareSheet(
    [
      { label: '静止态：配置栏', b64: b64CfgRest },
      { label: '悬停「DeepSeek」已选胶囊：深墨光泽 + 暖橙描边', b64: b64CfgDeep },
      { label: '悬停「Gemini」未选胶囊：聚光柔晕 + 描边提亮', b64: b64CfgGem },
      { label: '悬停「测试连接」：入口径向暖色填充', b64: b64CfgTest },
      { label: '悬停「保存并启用」：磁吸上浮 + 斜向光泽扫过', b64: b64CfgSave },
      { label: '悬停「关闭 X」：圆形底盘弹出 + 90°旋转变色', b64: b64CfgClose },
    ],
    'hover-04-config-controls.png',
    { cols: 2, tileW: 520, tileH: 104, crop: { x: 102, y: 500, w: 756, h: 90 } },
  );
  report.screenshots.push(shotCfg);
  pass('元素6-配置栏服务商胶囊/测试连接/保存并启用/关闭 X 悬停动效通过', { cfgDiffSave, cfgDiffClose });

  // 中途打断测试：悬停关闭 X 直接点击触发反向 morph，验证收回中 cfg 悬停立即归零无残留
  await clickMouse(exactCfgPts.close.x, exactCfgPts.close.y);
  await sleep(160);
  const midMorphSt = await evaluate('window.__dashao.getState()');
  const midCfgMax = Math.max(0, ...Object.values(midMorphSt.hover.cfg || {}));
  assert(midMorphSt.stage === 'advancing' && midCfgMax === 0,
    `hover must clear immediately during morph collapse: ${JSON.stringify({ stage: midMorphSt.stage, hover: midMorphSt.hover })}`);
  await sleep(950);
  const backHomeSt = await evaluate('window.__dashao.getState()');
  assert(backHomeSt.stage === 'home', `expected home after X close, got ${backHomeSt.stage}`);
  report.interruptChecks.morphCollapseCleared = { midStage: midMorphSt.stage, midCfgMax, backStage: backHomeSt.stage };
  pass('边界测试-关闭配置栏 morph 中途悬停零残留且动画正常回稳');

  // ---- 7) 快速扫过 + 移出窗口归零测试 + 连续帧 sweep contact strip
  const sweepFrames = [];
  const captureSweep = async (label) => {
    sweepFrames.push({ label, b64: await shotB64() });
  };
  await leaveWindow();
  await sleep(320);
  await captureSweep('1. 静止基准态');

  const sweepStops = [
    ['2. 扫过「文件浏览」页签', navPts.files, 240],
    ['3. 扫过「回收记录」页签', navPts.recycle, 220],
    ['4. 扫过右上盘芯片 D:', pipPt, 260],
    ['5. 扫过气泡「重新扫描」', rescanBtn, 220],
    ['6. 扫过气泡「去配置 AI」', goBtn, 160],
    ['7. 扫过扇区「应用与游戏」', sectorPts.appArc, 260],
    ['8. 扫过标签「缓存与残留」', sectorPts.cacheLabel, 260],
    ['9. 扫过左上「大扫货」品牌', brandPt, 240],
    ['10. 扫过「统计不完整」警告行', warnPt, 220],
  ];
  for (const [label, pt, waitMs] of sweepStops) {
    await moveMouse(pt.x, pt.y);
    await sleep(waitMs);
    await captureSweep(label);
  }
  // 快速连续乱扫 6 点后立刻移出窗口
  for (const pt of [navPts.files, pipPt, rescanBtn, goBtn, sectorPts.appArc, brandPt]) {
    await moveMouse(pt.x, pt.y);
    await sleep(22);
  }
  await leaveWindow();
  await sleep(460);
  const afterLeaveSt = await evaluate('window.__dashao.getState()');
  const residual = Math.max(
    ...afterLeaveSt.hover.nav,
    afterLeaveSt.hover.navPillA || 0,
    afterLeaveSt.hover.pip,
    afterLeaveSt.hover.brand,
    afterLeaveSt.hover.warn,
    afterLeaveSt.hover.blade || 0,
    afterLeaveSt.hover.warnDetailClose || 0,
    afterLeaveSt.hover.footer,
    afterLeaveSt.hover.maxSector,
    ...Object.values(afterLeaveSt.hover.bubbleBtns || {}),
    ...Object.values(afterLeaveSt.hover.cfg || {}),
  );
  assert(residual === 0 && afterLeaveSt.hover.cursor === 'default' && afterLeaveSt.hover.activeLabel === null,
    `hover state stuck after fast sweep + leave: residual=${residual}, hover=${JSON.stringify(afterLeaveSt.hover)}`);
  await captureSweep('11. 快速扫过后移出窗口：全元素归零回稳');
  report.interruptChecks.fastSweepAndLeaveResidual = residual;
  const shotSweep = await makeCompareSheet(sweepFrames, 'hover-sweep-strip.png', { cols: 3, tileW: 400, tileH: 250 });
  report.screenshots.push(shotSweep);
  pass('边界测试-快速扫过+移出窗口全悬停通道精确归零 (residual=0) 且生成 sweep contact strip');

  // =========================================================================
  // PART 2: 拉伸窗口布局下（1360x620 宽扁 & 820x760 竖长）悬停命中与视觉对齐实证
  // =========================================================================
  const stretchedFrames = [];
  for (const sz of [
    { name: '1360x620', w: 1360, h: 620 },
    { name: '820x760', w: 820, h: 760 },
  ]) {
    await setViewport(sz.w, sz.h);
    await leaveWindow();
    await sleep(260);
    // 测试左置贴边盘芯片 + 左置贴边导航 + 左置贴边品牌
    const sPts = await evaluate(`(() => {
      const tb = window.__dashao.getState().topbar;
      const c = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
      return { pip: c(tb.pip.cardScreen), brand: c(tb.brand.screen), nav1: c(tb.nav[1].hitScreen) };
    })()`);
    await moveMouse(sPts.pip.x, sPts.pip.y);
    await sleep(280);
    const stSPip = await evaluate('window.__dashao.getState()');
    assert(stSPip.hover.pip > 0.85 && stSPip.hover.cursor === 'pointer',
      `stretched ${sz.name} pip hover failed: ${JSON.stringify(stSPip.hover)}`);
    stretchedFrames.push({ label: `${sz.name} 拉伸态悬停左置贴边盘芯片 D:`, b64: await shotB64() });

    await moveMouse(sPts.brand.x, sPts.brand.y);
    await sleep(240);
    const stSBrand = await evaluate('window.__dashao.getState()');
    assert(stSBrand.hover.brand > 0.85, `stretched ${sz.name} brand hover failed: ${JSON.stringify(stSBrand.hover)}`);

    await moveMouse(sPts.nav1.x, sPts.nav1.y);
    await sleep(260);
    const stSNav = await evaluate('window.__dashao.getState()');
    assert(stSNav.hover.nav[1] > 0.85 && stSNav.hover.cursor === 'pointer',
      `stretched ${sz.name} nav hover failed: ${JSON.stringify(stSNav.hover)}`);
    stretchedFrames.push({ label: `${sz.name} 拉伸态悬停左置贴边导航「文件浏览」`, b64: await shotB64() });
    report.stretchedChecks.push({ size: sz.name, pipP: stSPip.hover.pip, brandP: stSBrand.hover.brand, navP: stSNav.hover.nav[1] });
  }
  const shotStretched = await makeCompareSheet(stretchedFrames, 'hover-08-stretched-hover.png', { cols: 2, tileW: 480, tileH: 290 });
  report.screenshots.push(shotStretched);
  pass('拉伸布局验证-1360x620 与 820x760 下顶栏/盘芯片/品牌悬停命中与视觉严格对齐', report.stretchedChecks);

  // =========================================================================
  // PART 3: 快照假数据（普通浏览器降级 ?frame=home, 762 GB）扇区+标签联动实证
  // =========================================================================
  await clearMock();
  await setViewport(960, 600);
  await openPage(`${baseUrl}/?frame=home`);
  await leaveWindow();
  await sleep(300);
  const b64SnapRest = await shotB64();
  const snapPt = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const dataArc = s.arcs.find((a) => a.cat === 'data');
    const mid = ((dataArc.a0 + dataArc.a1) / 2) * Math.PI / 180;
    return { x: m.stageX + (640 + 168 * Math.cos(mid)) * m.viewScale, y: m.stageY + (408 + 168 * Math.sin(mid)) * m.viewScale };
  })()`);
  await moveMouse(snapPt.x, snapPt.y);
  await sleep(300);
  const stSnap = await evaluate('window.__dashao.getState()');
  assert(stSnap.bridge.mode === 'browser-fallback' && stSnap.hover.activeSectorId === 'data' && stSnap.hover.maxSector > 0.85,
    `snapshot mock data sector hover failed: ${JSON.stringify({ mode: stSnap.bridge.mode, hover: stSnap.hover })}`);
  const b64SnapHover = await shotB64();
  const snapDiff = await computePixelDiff(b64SnapRest, b64SnapHover, { x: 180, y: 90, w: 600, h: 460 });
  assert(snapDiff.diffPixels > 1000, `snapshot sector visual diff too small: ${JSON.stringify(snapDiff)}`);
  report.pixelDiffs.sectorSnapshot = snapDiff;
  const shotSnap = await makeCompareSheet(
    [
      { label: '快照假数据 (762 GB) 静止态', b64: b64SnapRest },
      { label: '快照假数据悬停「个人数据」：扇区+标签+容量占比联动', b64: b64SnapHover },
    ],
    'hover-06-ring-sector-snapshot.png',
    { cols: 2, tileW: 480, tileH: 350, crop: { x: 160, y: 60, w: 640, h: 470 } },
  );
  report.screenshots.push(shotSnap);
  pass('快照假数据验证-762 GB 模式下圆环扇区与标签联动完全生效', { snapDiff, active: stSnap.hover.activeSectorId });

  // =========================================================================
  // PART 4: 性能抽样（改后 rAF 帧间隔抽样：idle / sweepHome / sweepConfig）
  // =========================================================================
  await installTauriMock();
  await setViewport(960, 600);
  await openPage(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, evidenceReady: true })`);
  await sleep(250);

  async function sampleRaf(durationMs, pts) {
    const startSample = evaluate(`new Promise(resolve => {
      const dts = []; let prev = null; const t0 = performance.now();
      function loop(ts) {
        if (prev !== null) dts.push(ts - prev);
        prev = ts;
        if (ts - t0 < ${durationMs}) requestAnimationFrame(loop);
        else {
          const sorted = dts.slice().sort((a,b)=>a-b);
          const pick = p => Number(sorted[Math.min(sorted.length-1, Math.floor(p*(sorted.length-1)))].toFixed(2));
          const avg = Number((dts.reduce((a,b)=>a+b,0)/dts.length).toFixed(2));
          resolve({ frames: dts.length, avgMs: avg, p50Ms: pick(0.5), p95Ms: pick(0.95), p99Ms: pick(0.99), maxMs: Number(sorted[sorted.length-1].toFixed(2)), gt25ms: dts.filter(d=>d>25).length, gt34ms: dts.filter(d=>d>34).length });
        }
      }
      requestAnimationFrame(loop);
    })`);
    if (pts && pts.length) {
      const stepMs = Math.floor(durationMs / (pts.length + 1));
      for (const [x, y] of pts) {
        await moveMouse(x, y);
        await sleep(stepMs);
      }
    }
    return await startSample;
  }

  report.rafAfter.idle = await sampleRaf(1500, null);
  report.rafAfter.sweepHome = await sampleRaf(2000, [
    [152, 46], [212, 46], [272, 46],
    [95, 86],
    [720, 192], [820, 192],
    [560, 210], [430, 420], [340, 290], [450, 175],
    [65, 44], [120, 123], [20, 20],
  ]);
  await evaluate(`(() => { window.__dashao.action('go'); let g=0; while(window.__dashao.getState().stage==='advancing' && g++<200) window.__dashao.tickManual(1/60); })()`);
  await sleep(150);
  report.rafAfter.sweepConfig = await sampleRaf(1500, [
    [260, 552], [320, 552], [378, 552], [685, 552], [775, 552], [818, 522], [100, 100],
  ]);

  assert(report.rafAfter.sweepHome.gt34ms === 0 && report.rafAfter.sweepConfig.gt34ms === 0,
    `hover animation caused >34ms frame drops: ${JSON.stringify(report.rafAfter)}`);
  pass('性能抽样-悬停重绘零 >34ms 掉帧', report.rafAfter);

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  pass('全程零未捕获异常、零 console.error');
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('HOVER VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'hover-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
