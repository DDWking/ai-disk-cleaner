// 橙色拨片悬浮/点击 + 统计不完整警告行点击详情面板专项验收与取证脚本
// 零 npm 依赖，Node 24 原生 WebSocket + Headless Chrome CDP
// 输出：
//   - verify/tabwarn-01-blade-hover.png          橙色拨片悬停前后对比图（静止/悬停/离场归零）
//   - verify/tabwarn-02-warn-detail-default.png  默认 960x600 警告行展开详情面板截图
//   - verify/tabwarn-03-warn-detail-min720.png   最小 720x450 警告行展开详情面板截图（无遮挡实证）
//   - verify/tabwarn-04-warn-detail-tall.png     竖长 720x900 警告行展开详情面板截图（左上齐平无遮挡）
//   - verify/tabwarn-05-warn-close-states.png    Esc / 再点警告行 / 点关闭钮收起后状态对比图
//   - verify/tabwarn-verify-report.json          全量断言、数字一致性、非重叠几何、rAF 帧间隔抽样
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

const FIXTURE_CLEAN = {
  scanId: 1,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 15,
  skipped: 0,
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

// 故意仅传 skipped/visited（模拟新 Rust scan-complete 事件，验证不依赖旧 unreadable 也能精确还原）
const MOCK_WARN_EVENT = {
  scanId: 2,
  root: 'C:\\',
  totalBytes: 640684032,
  visited: 1532,
  skipped: 19,
  incomplete: true,
  source: 'NTFS 快速扫描',
  sourceKind: 'Mft',
  elapsedMs: 186,
  truncated: false,
  hiddenFileBytes: 0,
  indexedDirs: 6,
  fallback: null,
  categories: FIXTURE_CLEAN.categories,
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
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-tabwarn-verify-'));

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

function saveB64(filename, b64) {
  const full = join(verifyDir, filename);
  writeFileSync(full, Buffer.from(b64, 'base64'));
  return full;
}

async function moveMouse(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
}

async function clickMouse(x, y) {
  await moveMouse(x, y);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

async function pressEscape() {
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
}

async function leaveWindow() {
  await evaluate(`(() => {
    const c = document.getElementById('stage');
    c.dispatchEvent(new PointerEvent('pointerleave', { bubbles: false }));
    window.dispatchEvent(new Event('blur'));
  })()`);
}

async function makeCompareSheet(items, filename, { cols = 2, tileW = 460, tileH = 290, crop = null } = {}) {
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
  return saveB64(filename, dataUrl.replace(/^data:image\/png;base64,/, ''));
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

function rectsOverlap(a, b, margin = 0) {
  return !(
    a.x + a.w + margin <= b.x ||
    b.x + b.w + margin <= a.x ||
    a.y + a.h + margin <= b.y ||
    b.y + b.h + margin <= a.y
  );
}

async function checkWarnDetailGeometry(label) {
  return await evaluate(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const tb = s.topbar;
    const warn = tb.warn;
    const detail = warn.detail;
    const sc = m.viewScale;
    const ringCx = m.stageX + 640 * sc;
    const ringCy = m.stageY + 400 * sc;
    const ringR = 208 * sc;
    const ringBox = { x: ringCx - ringR, y: ringCy - ringR, w: ringR * 2, h: ringR * 2 };
    const names = { cache: '缓存与残留', app: '应用与游戏', sys: '系统', data: '个人数据', other: '其他' };
    const labelBoxes = (s.arcs || []).filter((a) => a.labelVisible).map((a) => {
      const mid = ((a.a0 + a.a1) / 2) * Math.PI / 180;
      const cs = Math.cos(mid);
      const sn = Math.sin(mid);
      const p1x = ringCx + (208 + 30) * sc * cs;
      const p1y = ringCy + (208 + 30) * sc * sn;
      const w = ((names[a.cat] || a.cat).length * 13 + 8) * sc;
      const h = 22 * sc;
      let x = p1x + 8 * sc;
      let y = p1y - h / 2;
      if (cs < -0.34) x = p1x - 8 * sc - w;
      else if (cs <= 0.34) {
        x = p1x - w / 2;
        y = sn > 0 ? p1y + 6 * sc : p1y - 26 * sc;
      }
      return { cat: a.cat, x: Number(x.toFixed(2)), y: Number(y.toFixed(2)), w: Number(w.toFixed(2)), h: Number(h.toFixed(2)) };
    });
    return {
      label: ${JSON.stringify(label)},
      viewport: { w: m.vpW, h: m.vpH },
      warnScreen: warn.screen,
      detailScreen: detail.screen,
      closeScreen: detail.closeScreen,
      ringBox: { x: Number(ringBox.x.toFixed(2)), y: Number(ringBox.y.toFixed(2)), w: Number(ringBox.w.toFixed(2)), h: Number(ringBox.h.toFixed(2)) },
      labelBoxes,
      detail: { open: detail.open, p: detail.p, skipped: detail.skipped, visited: detail.visited, total: detail.total },
    };
  })()`);
}

const report = {
  timestamp: new Date().toISOString(),
  assertions: [],
  blade: {},
  warnDetail: {},
  rafSampling: {},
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
  // 1) 改进1：橙色拨片悬浮弹簧动画 + cursor=pointer + 离开归零 + morph 禁用 + 点击触发气泡
  // =========================================================================
  await installTauriMock();
  await setViewport(960, 600);
  await openPage(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE_CLEAN)})`);
  await sleep(320);

  // 先验证 skipped=0 时警告行不出现且详情不可达
  const cleanSt = await evaluate('window.__dashao.getState()');
  assert(
    cleanSt.topbar.warn.visible === false &&
      cleanSt.topbar.warn.detail.available === false &&
      cleanSt.topbar.warn.detail.open === false &&
      cleanSt.scan.skipped === 0 &&
      cleanSt.scan.visited === 15,
    `clean scan should hide warn row & detail: ${JSON.stringify({ warn: cleanSt.topbar.warn, scan: cleanSt.scan })}`,
  );
  // 尝试点击旧警告行坐标，验证无警告时详情不可达
  const hiddenWarnPt = {
    x: cleanSt.topbar.warn.screen.x + cleanSt.topbar.warn.screen.w * 0.5,
    y: cleanSt.topbar.warn.screen.y + cleanSt.topbar.warn.screen.h * 0.5,
  };
  await clickMouse(hiddenWarnPt.x, hiddenWarnPt.y);
  await sleep(220);
  const afterHiddenClick = await evaluate('window.__dashao.getState()');
  assert(
    afterHiddenClick.topbar.warn.detail.open === false && afterHiddenClick.topbar.warn.detail.p === 0,
    `warn detail must remain unreachable when skipped=0: ${JSON.stringify(afterHiddenClick.topbar.warn.detail)}`,
  );
  pass('改进2-无警告(skipped=0)时警告行不出现且点击不可达', {
    skipped: cleanSt.scan.skipped,
    visited: cleanSt.scan.visited,
    warnVisible: cleanSt.topbar.warn.visible,
    detailAvailable: cleanSt.topbar.warn.detail.available,
  });

  // 基准静止态
  await leaveWindow();
  await sleep(360);
  const bladeRestSt = await evaluate('window.__dashao.getState()');
  assert(
    bladeRestSt.blade &&
      bladeRestSt.blade.docked &&
      bladeRestSt.blade.interactive &&
      bladeRestSt.hover.blade === 0 &&
      bladeRestSt.hover.cursor === 'default',
    `blade rest state invalid: ${JSON.stringify({ blade: bladeRestSt.blade, hover: bladeRestSt.hover })}`,
  );
  const b64BladeRest = await shotB64();

  // 悬停橙色拨片
  const bladePt = bladeRestSt.blade.centerScreen;
  await moveMouse(bladePt.x, bladePt.y);
  await sleep(300);
  const bladeHovSt = await evaluate('window.__dashao.getState()');
  assert(
    bladeHovSt.hover.activeLabel === 'blade' &&
      bladeHovSt.hover.blade > 0.88 &&
      bladeHovSt.hover.cursor === 'pointer' &&
      bladeHovSt.blade.rOut > bladeRestSt.blade.rOut + 4 &&
      Math.abs(bladeHovSt.blade.ang - bladeRestSt.blade.ang) > 1.0 &&
      bladeHovSt.blade.glow > bladeRestSt.blade.glow + 0.4,
    `blade hover motion/cursor failed: ${JSON.stringify({ rest: bladeRestSt.blade, hov: bladeHovSt.blade, hover: bladeHovSt.hover })}`,
  );
  const b64BladeHov = await shotB64();

  // 移开指针验证平滑回稳精确归零
  await leaveWindow();
  await sleep(460);
  const bladeBackSt = await evaluate('window.__dashao.getState()');
  assert(
    bladeBackSt.hover.blade === 0 &&
      bladeBackSt.hover.activeLabel === null &&
      bladeBackSt.hover.cursor === 'default' &&
      bladeBackSt.blade.rOut === bladeRestSt.blade.rOut &&
      bladeBackSt.blade.ang === bladeRestSt.blade.ang,
    `blade did not settle cleanly to exact zero: ${JSON.stringify({ rest: bladeRestSt.blade, back: bladeBackSt.blade, hover: bladeBackSt.hover })}`,
  );
  const b64BladeBack = await shotB64();

  const bladeCrop = {
    x: Math.max(0, Math.round(bladePt.x - 105)),
    y: Math.max(0, Math.round(bladePt.y - 95)),
    w: 220,
    h: 190,
  };
  const bladeDiffHov = await computePixelDiff(b64BladeRest, b64BladeHov, bladeCrop);
  const bladeDiffReturn = await computePixelDiff(b64BladeRest, b64BladeBack, bladeCrop);
  assert(bladeDiffHov.diffPixels > 250, `blade hover visual diff too small: ${JSON.stringify(bladeDiffHov)}`);
  assert(bladeDiffReturn.diffPixels <= 15, `blade return residual diff too large: ${JSON.stringify(bladeDiffReturn)}`);

  const shotBlade = await makeCompareSheet(
    [
      { label: '静止态：圆环停靠橙色拨片', b64: b64BladeRest },
      { label: '悬停态：弹簧外弹+微旋+柔光辉光 (cursor=pointer)', b64: b64BladeHov },
      { label: '离场后：平滑回稳精确归零', b64: b64BladeBack },
    ],
    'tabwarn-01-blade-hover.png',
    { cols: 3, tileW: 360, tileH: 310, crop: bladeCrop },
  );
  report.screenshots.push(shotBlade);
  report.blade.hover = {
    rest: { rIn: bladeRestSt.blade.rIn, rOut: bladeRestSt.blade.rOut, ang: bladeRestSt.blade.ang, glow: bladeRestSt.blade.glow },
    hovered: { rIn: bladeHovSt.blade.rIn, rOut: bladeHovSt.blade.rOut, ang: bladeHovSt.blade.ang, lean: bladeHovSt.blade.lean, glow: bladeHovSt.blade.glow, p: bladeHovSt.hover.blade, cursor: bladeHovSt.hover.cursor },
    returned: { rOut: bladeBackSt.blade.rOut, ang: bladeBackSt.blade.ang, p: bladeBackSt.hover.blade },
    diffHov: bladeDiffHov,
    diffReturn: bladeDiffReturn,
  };
  pass('改进1-橙色拨片悬停外弹/微旋/柔光与离开精确归零通过', report.blade.hover);

  // 点击拨片 -> 触发气泡主按钮（scanComplete -> 「去配置 AI」展开 morph）
  // 并且验证展开 morph 与收回回飞途中即使指针停在拨片位置，悬停判定严格禁用（blade===0）
  await moveMouse(bladePt.x, bladePt.y);
  await sleep(140);
  await clickMouse(bladePt.x, bladePt.y);
  await sleep(160);
  const expandMidSt = await evaluate('window.__dashao.getState()');
  assert(
    expandMidSt.stage === 'advancing' &&
      expandMidSt.hover.blade === 0 &&
      expandMidSt.blade.interactive === false,
    `blade hover must be disabled during expand morph: ${JSON.stringify({ stage: expandMidSt.stage, hover: expandMidSt.hover, blade: expandMidSt.blade })}`,
  );
  // 等待展开落位到 config
  for (let i = 0; i < 60; i++) {
    const st = await evaluate('window.__dashao.getState().stage');
    if (st === 'config') break;
    await sleep(40);
  }
  const atConfigSt = await evaluate('window.__dashao.getState()');
  assert(atConfigSt.stage === 'config', `clicking docked blade should open config via primary button, got ${atConfigSt.stage}`);

  // 触发「保存并启用」进入收回回飞动画，把鼠标停在停靠拨片位置，全程采样确认悬停禁用且回飞后落位到 ready
  await evaluate(`window.__dashao.action('save')`);
  await moveMouse(bladePt.x, bladePt.y);
  let collapseMaxBladeHover = 0;
  let collapseMorphSamples = 0;
  for (let i = 0; i < 50; i++) {
    const st = await evaluate('window.__dashao.getState()');
    if (st.stage === 'advancing') {
      collapseMorphSamples += 1;
      collapseMaxBladeHover = Math.max(collapseMaxBladeHover, st.hover.blade || 0);
      assert(st.blade.interactive === false && (st.hover.blade || 0) === 0,
        `blade hover leaked during collapse/return flight: ${JSON.stringify({ stage: st.stage, hover: st.hover, blade: st.blade })}`);
    } else if (st.stage === 'ready') {
      break;
    }
    await sleep(25);
  }
  const atReadySt = await evaluate('window.__dashao.getState()');
  assert(atReadySt.stage === 'ready' && atReadySt.bubble?.kind === 'ready',
    `expected ready stage after save collapse, got ${JSON.stringify({ stage: atReadySt.stage, bubble: atReadySt.bubble })}`);

  // 桌面端未填密钥即保存时，拨片必须进入配置引导，不能再播放 demo 确认动画。
  await sleep(240);
  const readyBladePt = atReadySt.blade.centerScreen;
  await clickMouse(readyBladePt.x, readyBladePt.y);
  const afterStart = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return { stage: s.stage, phase: s.analysis.phase, guide: document.getElementById('ai-notice').textContent,
      panelHidden: document.getElementById('ai-result').hidden, settings: s.settings.open };
  })()`);
  assert(afterStart.stage !== 'confirming' && afterStart.phase === 'idle' && afterStart.panelHidden &&
    afterStart.settings && afterStart.guide.includes('API'), `missing-key start must open configuration: ${JSON.stringify(afterStart)}`);

  // 在无主按钮气泡态（?frame=published）点击拨片 -> 至少完整重播一次气泡展开/聚焦脉冲
  await clearMock();
  await openPage(`${baseUrl}/?frame=published`);
  await sleep(120);
  const pubBefore = await evaluate('window.__dashao.getState()');
  assert(pubBefore.bubble && pubBefore.bubble.kind === 'published' && pubBefore.bubble.buttons.length === 0,
    `expected buttonless published bubble: ${JSON.stringify(pubBefore.bubble)}`);
  await moveMouse(pubBefore.blade.centerScreen.x, pubBefore.blade.centerScreen.y);
  await sleep(220);
  const pubHov = await evaluate('window.__dashao.getState()');
  assert(pubHov.hover.blade > 0.8 && pubHov.hover.cursor === 'pointer', `published blade hover failed: ${JSON.stringify(pubHov.hover)}`);
  await clickMouse(pubBefore.blade.centerScreen.x, pubBefore.blade.centerScreen.y);
  await sleep(60);
  const pubMid = await evaluate('window.__dashao.getState()');
  await sleep(520);
  const pubAfter = await evaluate('window.__dashao.getState()');
  assert(
    pubMid.topbar.lastClickTarget === 'blade' &&
      pubMid.blade.bubbleFocusSeq === pubBefore.blade.bubbleFocusSeq + 1 &&
      (pubMid.blade.bubblePulse > 0.1 || Math.abs((pubMid.blade.bubblePop ?? 1) - 1) > 0.01) &&
      Math.abs((pubAfter.blade.bubblePop ?? 1) - 1) <= 0.01,
    `buttonless bubble focus pulse failed: ${JSON.stringify({ before: pubBefore.blade, mid: pubMid.blade, after: pubAfter.blade })}`,
  );
  report.blade.clickAndMorph = {
    scanCompleteToConfig: atConfigSt.stage,
    collapseMorphSamples,
    collapseMaxBladeHover,
    readyWithoutKey: afterStart,
    publishedFocusSeqDelta: pubMid.blade.bubbleFocusSeq - pubBefore.blade.bubbleFocusSeq,
    publishedMidPulse: pubMid.blade.bubblePulse,
    publishedSettledPop: pubAfter.blade.bubblePop,
  };
  pass('改进1-点击拨片触发主按钮/无主按钮重播展开 + 收回回飞禁用悬停全通过', report.blade.clickAndMorph);

  // =========================================================================
  // 2) 改进2：统计不完整警告行点击展开详情卡 + 真实事件数字断言 + 多尺寸无遮挡 + 三种关闭方式
  // =========================================================================
  await installTauriMock();
  await setViewport(960, 600);
  await openPage(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(MOCK_WARN_EVENT)})`);
  await sleep(260);
  await leaveWindow();
  await sleep(240);

  const warnInitSt = await evaluate('window.__dashao.getState()');
  assert(
    warnInitSt.scan.visited === MOCK_WARN_EVENT.visited &&
      warnInitSt.scan.skipped === MOCK_WARN_EVENT.skipped &&
      warnInitSt.topbar.warn.visible === true &&
      warnInitSt.topbar.warn.detail.available === true &&
      warnInitSt.topbar.warn.detail.open === false &&
      warnInitSt.topbar.warn.detail.skipped === 19 &&
      warnInitSt.topbar.warn.detail.visited === 1532 &&
      warnInitSt.topbar.warn.detail.total === 1551,
    `warn detail data must exactly match mock scan-complete event: ${JSON.stringify({ scan: warnInitSt.scan, warn: warnInitSt.topbar.warn })}`,
  );
  const b64WarnClosedRest = await shotB64();

  // 悬停警告行验证 cursor=pointer
  const warnBtnPt = {
    x: warnInitSt.topbar.warn.screen.x + warnInitSt.topbar.warn.screen.w * 0.45,
    y: warnInitSt.topbar.warn.screen.y + warnInitSt.topbar.warn.screen.h * 0.5,
  };
  await moveMouse(warnBtnPt.x, warnBtnPt.y);
  await sleep(200);
  const warnHovSt = await evaluate('window.__dashao.getState()');
  assert(warnHovSt.hover.warn > 0.75 && warnHovSt.hover.cursor === 'pointer',
    `clickable warn row must show cursor=pointer: ${JSON.stringify(warnHovSt.hover)}`);

  // 点击警告行展开详情卡，采集弹簧过渡中间帧验证非瞬移
  await clickMouse(warnBtnPt.x, warnBtnPt.y);
  const openTrace = [];
  for (let i = 0; i < 25; i++) {
    const st = await evaluate('window.__dashao.getState()');
    openTrace.push(st.topbar.warn.detail.p);
    await sleep(16);
  }
  await sleep(200);
  const warnOpenSt = await evaluate('window.__dashao.getState()');
  const hadSpringMid = openTrace.some((v) => v > 0.05 && v < 0.96);
  assert(
    hadSpringMid &&
      warnOpenSt.topbar.warn.detail.open === true &&
      warnOpenSt.topbar.warn.detail.p > 0.98 &&
      warnOpenSt.topbar.warn.detail.skipped === 19 &&
      warnOpenSt.topbar.warn.detail.visited === 1532 &&
      warnOpenSt.topbar.warn.detail.total === 1551,
    `warn detail spring open failed: ${JSON.stringify({ openTrace, detail: warnOpenSt.topbar.warn.detail })}`,
  );
  const b64WarnOpenDefault = await shotB64();
  const shotWarnDefault = saveB64('tabwarn-02-warn-detail-default.png', b64WarnOpenDefault);
  report.screenshots.push(shotWarnDefault);

  const defaultGeom = await checkWarnDetailGeometry('default-960x600');
  assert(Math.abs(defaultGeom.detailScreen.x - defaultGeom.warnScreen.x) <= 1.5, `default left-align mismatch: ${JSON.stringify(defaultGeom)}`);
  assert(defaultGeom.detailScreen.y >= defaultGeom.warnScreen.y + defaultGeom.warnScreen.h, `default panel must sit below warn line`);
  assert(!rectsOverlap(defaultGeom.detailScreen, defaultGeom.ringBox, 4), `default detail overlaps ring: ${JSON.stringify(defaultGeom)}`);
  for (const lb of defaultGeom.labelBoxes) {
    assert(!rectsOverlap(defaultGeom.detailScreen, lb, 4), `default detail overlaps ring label ${lb.cat}: ${JSON.stringify({ detail: defaultGeom.detailScreen, lb })}`);
  }
  const openDiff = await computePixelDiff(b64WarnClosedRest, b64WarnOpenDefault, {
    x: Math.floor(defaultGeom.detailScreen.x - 4),
    y: Math.floor(defaultGeom.detailScreen.y - 4),
    w: Math.ceil(defaultGeom.detailScreen.w + 8),
    h: Math.ceil(defaultGeom.detailScreen.h + 8),
  });
  assert(openDiff.diffPixels > 2500, `warn detail visual diff too small: ${JSON.stringify(openDiff)}`);
  pass('改进2-默认 960x600 警告行弹簧展开详情面板且数字与 mock 扫描事件完全一致', {
    hadSpringMid,
    openDiff,
    skipped: warnOpenSt.topbar.warn.detail.skipped,
    visited: warnOpenSt.topbar.warn.detail.visited,
    total: warnOpenSt.topbar.warn.detail.total,
  });

  // 最小尺寸 720x450 无遮挡 + 命中区同步
  await setViewport(720, 450);
  await sleep(120);
  const minGeom = await checkWarnDetailGeometry('min-720x450');
  assert(
    minGeom.detailScreen.x >= 0 &&
      minGeom.detailScreen.y >= 0 &&
      minGeom.detailScreen.x + minGeom.detailScreen.w <= 720 &&
      minGeom.detailScreen.y + minGeom.detailScreen.h <= 450,
    `min-720x450 detail out of bounds: ${JSON.stringify(minGeom.detailScreen)}`,
  );
  assert(Math.abs(minGeom.detailScreen.x - minGeom.warnScreen.x) <= 1.5, `min-720x450 left-align mismatch`);
  assert(!rectsOverlap(minGeom.detailScreen, minGeom.ringBox, 4), `min-720x450 detail overlaps ring: ${JSON.stringify(minGeom)}`);
  for (const lb of minGeom.labelBoxes) {
    assert(!rectsOverlap(minGeom.detailScreen, lb, 4), `min-720x450 detail overlaps ring label ${lb.cat}: ${JSON.stringify({ detail: minGeom.detailScreen, lb })}`);
  }
  await moveMouse(minGeom.closeScreen.x + minGeom.closeScreen.w / 2, minGeom.closeScreen.y + minGeom.closeScreen.h / 2);
  await sleep(220);
  const minCloseHov = await evaluate('window.__dashao.getState().hover');
  assert(minCloseHov.warnDetailClose > 0.8 && minCloseHov.cursor === 'pointer',
    `min-720x450 close button hit sync failed: ${JSON.stringify(minCloseHov)}`);
  const b64WarnMin = await shotB64();
  const shotWarnMin = saveB64('tabwarn-03-warn-detail-min720.png', b64WarnMin);
  report.screenshots.push(shotWarnMin);

  // 竖长拉伸 720x900 无遮挡 + 命中区同步
  await setViewport(720, 900);
  await sleep(120);
  const tallGeom = await checkWarnDetailGeometry('tall-720x900');
  assert(
    tallGeom.detailScreen.x >= 0 &&
      tallGeom.detailScreen.y >= 0 &&
      tallGeom.detailScreen.x + tallGeom.detailScreen.w <= 720 &&
      tallGeom.detailScreen.y + tallGeom.detailScreen.h <= 900,
    `tall-720x900 detail out of bounds: ${JSON.stringify(tallGeom.detailScreen)}`,
  );
  assert(Math.abs(tallGeom.detailScreen.x - tallGeom.warnScreen.x) <= 1.5, `tall-720x900 left-align mismatch`);
  assert(!rectsOverlap(tallGeom.detailScreen, tallGeom.ringBox, 4), `tall-720x900 detail overlaps ring`);
  for (const lb of tallGeom.labelBoxes) {
    assert(!rectsOverlap(tallGeom.detailScreen, lb, 4), `tall-720x900 detail overlaps label ${lb.cat}`);
  }
  await moveMouse(tallGeom.closeScreen.x + tallGeom.closeScreen.w / 2, tallGeom.closeScreen.y + tallGeom.closeScreen.h / 2);
  await sleep(220);
  const tallCloseHov = await evaluate('window.__dashao.getState().hover');
  assert(tallCloseHov.warnDetailClose > 0.8 && tallCloseHov.cursor === 'pointer',
    `tall-720x900 close button hit sync failed: ${JSON.stringify(tallCloseHov)}`);
  const b64WarnTall = await shotB64();
  const shotWarnTall = saveB64('tabwarn-04-warn-detail-tall.png', b64WarnTall);
  report.screenshots.push(shotWarnTall);
  pass('改进2-最小 720x450 与竖长 720x900 下详情面板左齐平无遮挡且命中区同步通过', {
    minDetail: minGeom.detailScreen,
    tallDetail: tallGeom.detailScreen,
  });

  // 切回 960x600 测试三种关闭方式：Esc / 再点警告行 / 点关闭钮
  await setViewport(960, 600);
  await sleep(120);

  // 关闭方式 1：按 Esc 收起
  await pressEscape();
  await sleep(460);
  const afterEscSt = await evaluate('window.__dashao.getState()');
  assert(
    afterEscSt.stage === 'home' &&
      afterEscSt.topbar.lastClickTarget === 'warnDetail:esc' &&
      afterEscSt.topbar.warn.detail.open === false &&
      afterEscSt.topbar.warn.detail.p === 0,
    `Esc failed to collapse warn detail cleanly: ${JSON.stringify({ stage: afterEscSt.stage, last: afterEscSt.topbar.lastClickTarget, detail: afterEscSt.topbar.warn.detail })}`,
  );
  await leaveWindow();
  await sleep(220);
  const b64AfterEsc = await shotB64();

  // 重新点警告行展开 -> 再点警告行收起（关闭方式 2）
  await clickMouse(warnBtnPt.x, warnBtnPt.y);
  await sleep(340);
  const reopenedSt = await evaluate('window.__dashao.getState()');
  assert(reopenedSt.topbar.warn.detail.open === true && reopenedSt.topbar.warn.detail.p > 0.98, 're-open warn detail failed');

  await clickMouse(warnBtnPt.x, warnBtnPt.y);
  await sleep(460);
  const afterReclickSt = await evaluate('window.__dashao.getState()');
  assert(
    afterReclickSt.topbar.lastClickTarget === 'warnLine' &&
      afterReclickSt.topbar.warn.detail.open === false &&
      afterReclickSt.topbar.warn.detail.p === 0,
    `re-clicking warn row failed to collapse detail: ${JSON.stringify(afterReclickSt.topbar.warn.detail)}`,
  );
  await leaveWindow();
  await sleep(220);
  const b64AfterReclick = await shotB64();

  // 重新点警告行展开 -> 点关闭钮 × 收起（关闭方式 3）
  await clickMouse(warnBtnPt.x, warnBtnPt.y);
  await sleep(340);
  const openForX = await evaluate('window.__dashao.getState()');
  const closePt = {
    x: openForX.topbar.warn.detail.closeScreen.x + openForX.topbar.warn.detail.closeScreen.w / 2,
    y: openForX.topbar.warn.detail.closeScreen.y + openForX.topbar.warn.detail.closeScreen.h / 2,
  };
  await clickMouse(closePt.x, closePt.y);
  await sleep(460);
  const afterCloseXSt = await evaluate('window.__dashao.getState()');
  assert(
    afterCloseXSt.topbar.lastClickTarget === 'warnDetail:close' &&
      afterCloseXSt.topbar.warn.detail.open === false &&
      afterCloseXSt.topbar.warn.detail.p === 0,
    `clicking close X failed to collapse detail: ${JSON.stringify(afterCloseXSt.topbar.warn.detail)}`,
  );
  await leaveWindow();
  await sleep(220);
  const b64AfterCloseX = await shotB64();

  const shotCloseStates = await makeCompareSheet(
    [
      { label: '1. 点击警告行展开详情面板', b64: b64WarnOpenDefault },
      { label: '2. 按 Esc 收起后状态', b64: b64AfterEsc },
      { label: '3. 再点警告行收起后状态', b64: b64AfterReclick },
      { label: '4. 点关闭钮 × 收起后状态', b64: b64AfterCloseX },
    ],
    'tabwarn-05-warn-close-states.png',
    { cols: 2, tileW: 460, tileH: 288 },
  );
  report.screenshots.push(shotCloseStates);
  report.warnDetail = {
    mockEvent: { visited: MOCK_WARN_EVENT.visited, skipped: MOCK_WARN_EVENT.skipped },
    displayed: {
      skipped: warnOpenSt.topbar.warn.detail.skipped,
      visited: warnOpenSt.topbar.warn.detail.visited,
      total: warnOpenSt.topbar.warn.detail.total,
    },
    defaultGeom,
    minGeom,
    tallGeom,
    closeChecks: {
      escClosed: afterEscSt.topbar.warn.detail.p === 0,
      reclickClosed: afterReclickSt.topbar.warn.detail.p === 0,
      closeBtnClosed: afterCloseXSt.topbar.warn.detail.p === 0,
    },
  };
  pass('改进2-Esc/再点警告行/点关闭钮三种收起方式全通过', report.warnDetail.closeChecks);

  // =========================================================================
  // 3) 性能抽样：拨片悬停循环 & 警告详情展开/收起循环 rAF 帧间隔抽样（要求零 >25ms 卡顿帧）
  // =========================================================================
  async function sampleRaf(durationMs, driverFn) {
    const p = evaluate(`new Promise(resolve => {
      const dts = []; let prev = null; const t0 = performance.now();
      function loop(ts) {
        if (prev !== null) dts.push(ts - prev);
        prev = ts;
        if (ts - t0 < ${durationMs}) requestAnimationFrame(loop);
        else {
          const sorted = dts.slice().sort((a,b)=>a-b);
          const pick = q => Number(sorted[Math.min(sorted.length-1, Math.floor(q*(sorted.length-1)))].toFixed(2));
          const avg = Number((dts.reduce((a,b)=>a+b,0)/dts.length).toFixed(2));
          resolve({
            frames: dts.length,
            avgMs: avg,
            p50Ms: pick(0.5),
            p95Ms: pick(0.95),
            p99Ms: pick(0.99),
            maxMs: Number(sorted[sorted.length-1].toFixed(2)),
            gt25ms: dts.filter(d=>d>25).length,
            gt34ms: dts.filter(d=>d>34).length,
          });
        }
      }
      requestAnimationFrame(loop);
    })`);
    if (driverFn) await driverFn();
    return await p;
  }

  await moveMouse(20, 20);
  await sleep(450);
  report.rafSampling.idleHome = await sampleRaf(1400);
  writeFileSync(join(verifyDir, process.argv.includes('--p4') ? 'p4-idle.json' : 'p3-idle.json'), JSON.stringify(report.rafSampling.idleHome, null, 2));
  const freshBladePt = (await evaluate('window.__dashao.getState()')).blade.centerScreen;
  report.rafSampling.bladeHoverCycle = await sampleRaf(1400, async () => {
    for (let i = 0; i < 4; i++) {
      await moveMouse(freshBladePt.x, freshBladePt.y);
      await sleep(160);
      await moveMouse(20, 20);
      await sleep(160);
    }
  });
  report.rafSampling.warnDetailCycle = await sampleRaf(1400, async () => {
    for (let i = 0; i < 3; i++) {
      await clickMouse(warnBtnPt.x, warnBtnPt.y);
      await sleep(200);
      await clickMouse(warnBtnPt.x, warnBtnPt.y);
      await sleep(200);
    }
  });
  writeFileSync(join(verifyDir, process.argv.includes('--p4') ? 'p4-frame-times.json' : 'p3-frame-times.json'), JSON.stringify(report.rafSampling, null, 2));
  assert(
    report.rafSampling.bladeHoverCycle.gt25ms === 0 && report.rafSampling.warnDetailCycle.gt25ms === 0,
    `hover/expand introduced >25ms hitch frames: ${JSON.stringify(report.rafSampling)}`,
  );
  pass('性能抽样-拨片悬停与警告详情展开/收起零 >25ms 卡顿帧', report.rafSampling);

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  pass('全程零未捕获异常、零 console.error');
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('TABWARN VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'tabwarn-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
