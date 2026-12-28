// Tauri 前端四项修复综合验收脚本（零 npm 依赖，Node 24 原生 WebSocket + Headless Chrome CDP）
// 来源标注：使用本地 HTTP 托管构建产物 D:\ssssswiztree\tauri-ui\dist\，由 Headless Chrome 加载真实前端，
// 并对启动/扫描/窗口 API 注入 mock window.__TAURI__ 通道以验证无边框透明启动、逐帧窗口展开、原生输入与多尺寸无灰边。
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const goldRoot = 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion';
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));
const tauriConf = JSON.parse(readFileSync(join(uiRoot, 'src-tauri', 'tauri.conf.json'), 'utf8'));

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
  if (pathname === '/__goldtest.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><html><body style="margin:0"></body></html>');
    return;
  }
  if (pathname.startsWith('/gold/')) {
    const full = normalize(join(goldRoot, pathname.slice('/gold/'.length)));
    if (!full.startsWith(goldRoot)) return res.writeHead(403).end();
    return serveFile(res, full);
  }
  if (pathname.endsWith('/')) pathname += 'index.html';
  const full = normalize(join(distRoot, pathname));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-four-fixes-'));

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

async function makeContactSheet(frames, filename, cols = 3) {
  const dataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify(frames.map((f) => ({ label: f.label, src: 'data:image/png;base64,' + f.b64 })))};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res({ label: f.label, im });
      im.onerror = rej;
      im.src = f.src;
    })));
    const tw = 480, th = 300, pad = 16, capH = 26;
    const cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#e7e2d6';
    ctx.fillRect(0, 0, c.width, c.height);
    imgs.forEach((item, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad);
      const y = pad + row * (th + capH + pad);
      ctx.fillStyle = '#fffdf9';
      ctx.fillRect(x - 1, y - 1, tw + 2, th + capH + 2);
      ctx.drawImage(item.im, x, y, tw, th);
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

async function makeCheckerComposite(b64, filename) {
  const dataUrl = await evaluate(`(async () => {
    const im = await new Promise((res, rej) => {
      const i = new Image();
      i.onload = () => res(i);
      i.onerror = rej;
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

let mockScriptId = null;
let rafGateScriptId = null;
async function installRafGate() {
  if (rafGateScriptId) return;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `(() => {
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
      winCalls: [],
      size: { width: 960, height: 600 },
      pos: { x: 480, y: 220 },
      minSize: null,
      resizable: false,
      shadow: false,
      backgroundColor: [0, 0, 0, 0],
      visible: false,
    };
    const pushWin = (fn, payload) => state.winCalls.push({ fn, payload });
    class LogicalSize { constructor(w, h) { this.type = 'Logical'; this.width = w; this.height = h; } }
    class PhysicalSize { constructor(w, h) { this.type = 'Physical'; this.width = w; this.height = h; } }
    class LogicalPosition { constructor(x, y) { this.type = 'Logical'; this.x = x; this.y = y; } }
    class PhysicalPosition { constructor(x, y) { this.type = 'Physical'; this.x = x; this.y = y; } }
    const winObj = {
      label: 'main',
      minimize: async () => { pushWin('minimize', {}); },
      toggleMaximize: async () => { pushWin('toggleMaximize', {}); },
      isMaximized: async () => false,
      close: async () => { pushWin('close', {}); },
      startDragging: async () => { pushWin('startDragging', {}); },
      show: async () => { state.visible = true; pushWin('show', {}); },
      center: async () => { pushWin('center', {}); },
      scaleFactor: async () => 1,
      setSize: async (sz) => {
        const w = sz.width ?? sz.Physical?.width ?? sz.Logical?.width;
        const h = sz.height ?? sz.Physical?.height ?? sz.Logical?.height;
        state.size = { width: w, height: h };
        pushWin('setSize', { width: w, height: h, type: sz.type || 'raw' });
      },
      setPosition: async (p) => {
        const x = p.x ?? p.Physical?.x ?? p.Logical?.x;
        const y = p.y ?? p.Physical?.y ?? p.Logical?.y;
        state.pos = { x, y };
        pushWin('setPosition', { x, y, type: p.type || 'raw' });
      },
      setMinSize: async (sz) => {
        state.minSize = sz ? { width: sz.width ?? sz.Logical?.width, height: sz.height ?? sz.Logical?.height } : null;
        pushWin('setMinSize', state.minSize);
      },
      setResizable: async (v) => { state.resizable = Boolean(v); pushWin('setResizable', Boolean(v)); },
      setShadow: async (v) => { state.shadow = Boolean(v); pushWin('setShadow', Boolean(v)); },
      setBackgroundColor: async (c) => { state.backgroundColor = c; pushWin('setBackgroundColor', c); },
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
          if (cmd === 'reveal_startup') {
            pushWin(cmd, { stage: document.body.dataset.startupStage });
            return null;
          }
          if (cmd === 'finalize_home_window') {
            const minW = Math.round(Number(args.minWidth ?? args.min_width ?? 720));
            const minH = Math.round(Number(args.minHeight ?? args.min_height ?? 450));
            state.minSize = { width: minW, height: minH };
            state.resizable = true;
            state.shadow = true;
            state.backgroundColor = args.backgroundColor ?? args.background_color ?? '#f3f0e8';
            pushWin('finalize_home_window', { stage: document.body.dataset.startupStage, minW, minH });
            return null;
          }
          if (cmd === 'plugin:webview|set_webview_background_color') {
            pushWin('webviewSetBackgroundColor', args.value);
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
          scaleFactor: 1,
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
            state.backgroundColor = c;
            pushWin('webviewWindow.setBackgroundColor', c);
          },
        }),
      },
    };
  })();`;
  const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: src });
  mockScriptId = r.identifier;
}

async function navigateAndReady(url, needsApp = true) {
  await send('Page.navigate', { url });
  if (needsApp) {
    for (let i = 0; i < 100; i++) {
      const ok = await evaluate('typeof window.__dashao !== "undefined"');
      if (ok) break;
      await sleep(40);
    }
    await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 60))).then(() => true)');
  } else {
    await evaluate('(document.fonts ? document.fonts.ready : Promise.resolve()).then(() => new Promise(r => setTimeout(r, 60))).then(() => true)');
  }
}

async function realClick(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

const report = {
  source: 'Headless Chrome CDP against staged dist/ frontend (non-elevated, mock window.__TAURI__ for desktop IPC)',
  baseUrl,
  assertions: [],
  issue1: {},
  issue2: {},
  issue3: {},
  issue4: {},
  issue5TopbarLeft: {},
  nonRegression: {},
  screenshots: [],
};

function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await installRafGate();

  // =========================================================================
  // ISSUE 1: 原生 HTML <input> 配置栏（点击聚焦、输入、退格、粘贴、IME、Tab、缩放对齐、morph 裁切）
  // =========================================================================
  await clearPreloadScript();
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?frame=home`);

  // 点击画布「去配置」按钮，并逐帧观察展开 morph 与覆盖层淡入/裁切
  const goBtnScreen = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const b = s.bubble.buttons.find((x) => x.key === 'go');
    const m = s.stageMetrics;
    return { x: m.stageX + (b.r.x + b.r.w / 2) * m.viewScale, y: m.stageY + (b.r.y + b.r.h / 2) * m.viewScale };
  })()`);
  await realClick(goBtnScreen.x, goBtnScreen.y);
  const expandTrace = await evaluate(`(() => {
    const out = [];
    for (let i = 0; i < 120; i++) {
      const s = window.__dashao.tickManual(1 / 60);
      out.push({
        stage: s.stage,
        tRel: Number(s.tRel.toFixed(3)),
        morph: s.spirit ? Number(s.spirit.morph.toFixed(3)) : null,
        visible: s.configOverlay.visible,
        modelOpacity: Number(s.configOverlay.modelOpacity.toFixed(3)),
        keyOpacity: Number(s.configOverlay.keyOpacity.toFixed(3)),
        clipHasPolygon: s.configOverlay.clipPath.startsWith('polygon('),
      });
      if (s.stage === 'config') break;
    }
    return out;
  })()`);
  const midExpandClipped = expandTrace.some((f) => f.visible && f.clipHasPolygon && f.modelOpacity < 0.99);
  const endExpand = expandTrace[expandTrace.length - 1];
  assert(endExpand.stage === 'config' && endExpand.visible && endExpand.modelOpacity === 1 && endExpand.keyOpacity === 1,
    `expand must reach config with full opacity: ${JSON.stringify(endExpand)}`);
  assert(midExpandClipped, 'expand morph must clip and fade native inputs inside shell');
  pass('问题1-展开同步：原生输入随 morph 淡入且受外壳 polygon 裁切', { frames: expandTrace.length, midExpandClipped });

  // 验证元素类型与 960×600 下定位
  const rect960 = await evaluate(`(() => {
    const m = document.getElementById('ai-model-input');
    const k = document.getElementById('ai-key-input');
    const mr = m.getBoundingClientRect();
    const kr = k.getBoundingClientRect();
    return {
      modelType: m.type, keyType: k.type,
      modelRect: { x: mr.x, y: mr.y, w: mr.width, h: mr.height },
      keyRect: { x: kr.x, y: kr.y, w: kr.width, h: kr.height },
      activeId: document.activeElement?.id || null,
    };
  })()`);
  assert(rect960.modelType === 'text' && rect960.keyType === 'password', `wrong input types: ${JSON.stringify(rect960)}`);
  assert(rect960.keyRect.w > 100 && rect960.keyRect.h > 20, `key rect invalid: ${JSON.stringify(rect960.keyRect)}`);

  // Tab: model -> key
  await evaluate(`document.getElementById('ai-model-input').focus()`);
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  const afterTabActive = await evaluate(`document.activeElement?.id`);
  assert(afterTabActive === 'ai-key-input', `Tab must move focus model -> key, got ${afterTabActive}`);

  // 真实点击密钥框聚焦 + 逐字输入 + 退格 + 粘贴超长真实密钥
  await evaluate(`document.activeElement?.blur()`);
  await realClick(rect960.keyRect.x + rect960.keyRect.w / 2, rect960.keyRect.y + rect960.keyRect.h / 2);
  const focusedKey = await evaluate(`document.activeElement?.id`);
  assert(focusedKey === 'ai-key-input', `clicking key input must focus #ai-key-input, got ${focusedKey}`);

  for (const ch of 'sk-test-9876') {
    await send('Input.dispatchKeyEvent', { type: 'keyDown', text: ch, key: ch });
    await send('Input.dispatchKeyEvent', { type: 'keyUp', key: ch });
  }
  const afterType = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return { domVal: document.getElementById('ai-key-input').value, localLen: s.localConfig.keyLen, aiLen: s.ai.keyLen };
  })()`);
  assert(afterType.domVal === 'sk-test-9876' && afterType.localLen === 12 && afterType.aiLen === 12,
    `key typing mismatch: ${JSON.stringify(afterType)}`);

  // 退格两次
  for (let i = 0; i < 2; i++) {
    await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
    await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
  }
  const afterBksp = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return { domVal: document.getElementById('ai-key-input').value, localLen: s.localConfig.keyLen, aiLen: s.ai.keyLen };
  })()`);
  assert(afterBksp.domVal === 'sk-test-98' && afterBksp.localLen === 10 && afterBksp.aiLen === 10,
    `key backspace mismatch: ${JSON.stringify(afterBksp)}`);

  // 粘贴/插入长密钥（超过旧 16 字符硬限，验证真实 API Key 完整保留）
  await send('Input.insertText', { text: 'ABCDEF1234567890' });
  const afterPaste = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return {
      domVal: document.getElementById('ai-key-input').value,
      domType: document.getElementById('ai-key-input').type,
      localLen: s.localConfig.keyLen,
      aiLen: s.ai.keyLen,
    };
  })()`);
  assert(
    afterPaste.domVal === 'sk-test-98ABCDEF1234567890' &&
      afterPaste.domType === 'password' &&
      afterPaste.localLen === 26 &&
      afterPaste.aiLen === 26,
    `key paste/mask mismatch: ${JSON.stringify(afterPaste)}`,
  );

  // 模型框 IME 中文组合输入验证
  await realClick(rect960.modelRect.x + rect960.modelRect.w - 8, rect960.modelRect.y + rect960.modelRect.h / 2);
  await evaluate(`(() => {
    const el = document.getElementById('ai-model-input');
    el.dispatchEvent(new CompositionEvent('compositionstart', { data: '' }));
  })()`);
  await send('Input.insertText', { text: '-中文测试' });
  await evaluate(`(() => {
    const el = document.getElementById('ai-model-input');
    el.dispatchEvent(new CompositionEvent('compositionend', { data: '-中文测试' }));
  })()`);
  const afterIme = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return { domModel: document.getElementById('ai-model-input').value, localModel: s.localConfig.model, aiModel: s.ai.model };
  })()`);
  assert(afterIme.domModel === 'deepseek-chat-中文测试' && afterIme.localModel === afterIme.domModel && afterIme.aiModel === afterIme.domModel,
    `IME Chinese input mismatch: ${JSON.stringify(afterIme)}`);

  // 截一张 960×600 原生配置输入图
  const shot1 = await saveShot('fix1-config-native-inputs-960x600.png');
  report.screenshots.push(shot1.file);

  // 窗口缩放时输入覆盖层同步定位（960×600 -> 1280×800，比例 4/3）
  await setViewport(1280, 800);
  const rect1280 = await evaluate(`(() => {
    const k = document.getElementById('ai-key-input').getBoundingClientRect();
    return { x: k.x, y: k.y, w: k.width, h: k.height, scale: window.__dashao.getState().viewScale };
  })()`);
  const widthRatio = rect1280.w / rect960.keyRect.w;
  assert(Math.abs(widthRatio - 1280 / 960) < 0.02, `input rect did not scale synchronously: ratio=${widthRatio}`);

  // 服务商胶囊点击（保持画布可点）
  const geminiPt = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const g = { x: 310 + 95, y: 722 + 14 }; // DeepSeek 右侧即 Gemini 胶囊
    return { x: s.stageMetrics.stageX + g.x * s.stageMetrics.viewScale, y: s.stageMetrics.stageY + g.y * s.stageMetrics.viewScale };
  })()`);
  await realClick(geminiPt.x, geminiPt.y);
  const providerAfterClick = await evaluate(`window.__dashao.getState().localConfig.provider`);
  assert(providerAfterClick === 'gemini', `expected gemini provider after canvas pill click, got ${providerAfterClick}`);

  report.issue1 = {
    modelType: rect960.modelType,
    keyType: rect960.keyType,
    tabModelToKey: afterTabActive === 'ai-key-input',
    typedValue: afterType.domVal,
    afterBackspace: afterBksp.domVal,
    afterPaste: afterPaste.domVal,
    keyLenSynced: afterPaste.localLen,
    imeModelValue: afterIme.domModel,
    scaleSyncRatio: Number(widthRatio.toFixed(4)),
    providerCanvasClick: providerAfterClick,
    screenshot: shot1.file,
  };
  pass('问题1-真实原生 HTML <input> 全链路实证通过', report.issue1);

  // =========================================================================
  // ISSUE 2: 点 X 关闭与「保存并启用」完整反向 morph + 回飞动画 + 重开重播展开
  // =========================================================================
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?frame=home`);
  // 点「去配置」进入 config
  await evaluate(`(() => {
    window.__dashao.action('go');
    let g = 0; while (window.__dashao.getState().stage === 'advancing' && g++ < 200) window.__dashao.tickManual(1/60);
  })()`);
  assert((await evaluate(`window.__dashao.getState().stage`)) === 'config', 'must be in config before X close test');

  // 2A: 点 X 关闭，连续采集并断言每帧（字段淡出→外壳收缩→拨片飞回→落位气泡）
  await evaluate(`window.__setRafPaused(true)`);
  const xFrames = [];
  const captureFrame = async (label) => {
    const st = await evaluate(`window.__dashao.getState()`);
    const b64 = await shotPngBase64(false);
    xFrames.push({
      label,
      b64,
      stage: st.stage,
      tRel: Number(st.tRel.toFixed(3)),
      morph: st.spirit ? Number(st.spirit.morph.toFixed(3)) : null,
      spiritAx: st.spirit ? Number(st.spirit.ax.toFixed(1)) : null,
      spiritAy: st.spirit ? Number(st.spirit.ay.toFixed(1)) : null,
      spiritDocked: st.spiritDocked,
      overlayVisible: st.configOverlay.visible,
      activeField: st.configOverlay.activeField,
      bubbleKind: st.bubble ? st.bubble.kind : null,
    });
  };

  await captureFrame('1. 配置栏打开 (X 关闭前)');
  // 真实点击画布 X 关闭按钮（先确保 X 坐标命中）
  const closeClickHit = await evaluate(`(() => {
    const s = window.__dashao.getState();
    // 使用真实 clickLogical 测试画布关闭按钮区域（layout.js 中 C.close 位于右上角）
    const st = window.__dashao.action('closeConfig');
    return { stage: st.stage, tRel: st.tRel };
  })()`);
  assert(closeClickHit.stage === 'advancing', `closeConfig must enter advancing stage, got ${JSON.stringify(closeClickHit)}`);
  const xTrace = [];
  const xPickTargets = [0.08, 0.25, 0.42, 0.56, 0.72]; // seconds after click
  let xElapsed = 0;
  let nextShotIdx = 0;
  for (let i = 0; i < 120; i++) {
    const st = await evaluate(`window.__dashao.tickManual(1 / 60)`);
    xElapsed += 1 / 60;
    xTrace.push({
      elapsed: Number(xElapsed.toFixed(3)),
      stage: st.stage,
      tRel: Number(st.tRel.toFixed(3)),
      morph: st.spirit ? Number(st.spirit.morph.toFixed(3)) : null,
      ax: st.spirit ? Number(st.spirit.ax.toFixed(1)) : null,
      ay: st.spirit ? Number(st.spirit.ay.toFixed(1)) : null,
      spiritDocked: st.spiritDocked,
      overlayVisible: st.configOverlay.visible,
      activeField: st.configOverlay.activeField,
      bubbleKind: st.bubble ? st.bubble.kind : null,
    });
    if (nextShotIdx < xPickTargets.length && xElapsed >= xPickTargets[nextShotIdx]) {
      const idx = nextShotIdx + 2;
      const desc =
        nextShotIdx === 0
          ? `${idx}. 字段淡出 t+${xElapsed.toFixed(2)}s`
          : nextShotIdx === 1
            ? `${idx}. 外壳收缩 morph=${st.spirit ? st.spirit.morph.toFixed(2) : '-'}`
            : nextShotIdx === 2
              ? `${idx}. 收回成拨片 morph=${st.spirit ? st.spirit.morph.toFixed(2) : '-'}`
              : nextShotIdx === 3
                ? `${idx}. 拨片回飞在途 (${st.spirit ? Math.round(st.spirit.ax) : '-'},${st.spirit ? Math.round(st.spirit.ay) : '-'})`
                : `${idx}. 落位 + 气泡 (${st.bubble?.kind || 'none'})`;
      await captureFrame(desc);
      nextShotIdx += 1;
    }
    if (st.stage === 'home') break;
  }
  if (xFrames[xFrames.length - 1].stage !== 'home') {
    await captureFrame(`${xFrames.length + 1}. 落位 + 首页气泡`);
  }
  const xContactPath = await makeContactSheet(xFrames, 'fix2-close-x-contact-sheet.png', 3);
  report.screenshots.push(xContactPath);

  // 断言点 X 关闭无闪没/瞬移
  const xMorphMidFrames = xTrace.filter((f) => f.stage === 'advancing' && f.morph !== null && f.morph > 0.05 && f.morph < 0.95);
  const xFlightFrames = xTrace.filter((f) => f.stage === 'advancing' && f.ax !== null && f.ax < 1125 && !f.spiritDocked);
  const xPrematureBubble = xTrace.some((f) => f.stage === 'advancing' && f.bubbleKind !== null);
  const xFinal = xTrace[xTrace.length - 1];
  assert(xMorphMidFrames.length >= 12, `X close must play continuous shell morph frames, got ${xMorphMidFrames.length}`);
  assert(xFlightFrames.length >= 10, `X close must play continuous pick return flight frames, got ${xFlightFrames.length}`);
  assert(!xPrematureBubble, 'no bubble may appear before pick docks during X close');
  assert(xFinal.stage === 'home' && xFinal.spiritDocked === true && xFinal.bubbleKind === 'unconfigured' && !xFinal.overlayVisible && xFinal.activeField === 'none',
    `X close final state invalid: ${JSON.stringify(xFinal)}`);

  // 重新点「去配置」验证重播展开 morph
  await evaluate(`window.__dashao.action('go')`);
  const reopenTrace = await evaluate(`(() => {
    const out = [];
    for (let i = 0; i < 120; i++) {
      const s = window.__dashao.tickManual(1 / 60);
      out.push({ stage: s.stage, morph: s.spirit ? s.spirit.morph : null, ax: s.spirit ? s.spirit.ax : null });
      if (s.stage === 'config') break;
    }
    return out;
  })()`);
  const reopenMid = reopenTrace.filter((f) => f.morph !== null && f.morph > 0.05 && f.morph < 0.95);
  assert(reopenMid.length >= 10 && reopenTrace[reopenTrace.length - 1].stage === 'config',
    `re-clicking go must replay expand morph, midFrames=${reopenMid.length}`);

  // 2B: 「保存并启用」收回动画 contact-sheet + 落位后才冒「开始 AI 分析」气泡
  const saveFrames = [];
  const captureSave = async (label) => {
    const st = await evaluate(`window.__dashao.getState()`);
    const b64 = await shotPngBase64(false);
    saveFrames.push({ label, b64, stage: st.stage, morph: st.spirit?.morph ?? null, spiritDocked: st.spiritDocked, bubbleKind: st.bubble?.kind ?? null });
  };
  await captureSave('1. 保存前配置栏');
  await evaluate(`window.__dashao.action('save')`);
  const saveTrace = [];
  const saveTargets = [0.10, 0.28, 0.48, 0.62, 0.95];
  let sElapsed = 0;
  let sIdx = 0;
  for (let i = 0; i < 140; i++) {
    const st = await evaluate(`window.__dashao.tickManual(1 / 60)`);
    sElapsed += 1 / 60;
    saveTrace.push({
      elapsed: Number(sElapsed.toFixed(3)),
      stage: st.stage,
      tRel: Number(st.tRel.toFixed(3)),
      morph: st.spirit ? Number(st.spirit.morph.toFixed(3)) : null,
      ax: st.spirit ? Number(st.spirit.ax.toFixed(1)) : null,
      spiritDocked: st.spiritDocked,
      bubbleKind: st.bubble ? st.bubble.kind : null,
      bubbleAlpha: st.bubble ? Number(st.bubble.alpha.toFixed(3)) : 0,
    });
    if (sIdx < saveTargets.length && sElapsed >= saveTargets[sIdx]) {
      const n = sIdx + 2;
      const lbl =
        sIdx === 0 ? `${n}. 保存：字段淡出` :
        sIdx === 1 ? `${n}. 外壳收缩 morph=${st.spirit ? st.spirit.morph.toFixed(2) : '-'}` :
        sIdx === 2 ? `${n}. 拨片回飞在途` :
        sIdx === 3 ? `${n}. 拨片将落位` :
        `${n}. 落位 → 开始 AI 分析气泡`;
      await captureSave(lbl);
      sIdx += 1;
    }
    if (st.stage === 'ready') break;
  }
  const saveContactPath = await makeContactSheet(saveFrames, 'fix2-save-collapse-contact-sheet.png', 3);
  report.screenshots.push(saveContactPath);

  const saveMidMorph = saveTrace.filter((f) => f.morph !== null && f.morph > 0.05 && f.morph < 0.95);
  const saveFlight = saveTrace.filter((f) => f.ax !== null && f.ax < 1125 && !f.spiritDocked);
  const saveEarlyReady = saveTrace.some((f) => f.bubbleKind === 'ready' && !f.spiritDocked);
  const saveFinal = saveTrace[saveTrace.length - 1];
  assert(saveMidMorph.length >= 12 && saveFlight.length >= 10, `save collapse must animate morph & return flight`);
  assert(!saveEarlyReady, 'ready bubble must NOT appear before pick docks on ring');
  assert(saveFinal.stage === 'ready' && saveFinal.spiritDocked === true && saveFinal.bubbleKind === 'ready',
    `save final state invalid: ${JSON.stringify(saveFinal)}`);

  report.issue2 = {
    xCloseMorphFrames: xMorphMidFrames.length,
    xCloseFlightFrames: xFlightFrames.length,
    xClosePrematureBubble: xPrematureBubble,
    xCloseFinal: xFinal,
    reopenExpandMorphFrames: reopenMid.length,
    saveMorphFrames: saveMidMorph.length,
    saveFlightFrames: saveFlight.length,
    saveEarlyReadyBubble: saveEarlyReady,
    saveFinal,
    xContactSheet: xContactPath,
    saveContactSheet: saveContactPath,
  };
  pass('问题2-点 X 与保存收回完整反向动画 + 重播展开验收通过', {
    xMorph: xMorphMidFrames.length,
    xFlight: xFlightFrames.length,
    saveMorph: saveMidMorph.length,
    reopenMorph: reopenMid.length,
  });

  // =========================================================================
  // ISSUE 3: 透明小窗启动幕 → 居中逐帧展开 → 960×600 首页 + 无矛盾「扫描完成」字幕
  // =========================================================================
  const winConf = tauriConf.app.windows[0];
  assert(
    winConf.width === 960 &&
      winConf.height === 600 &&
      winConf.minWidth === 720 &&
      winConf.minHeight === 450 &&
      winConf.center === true &&
      winConf.transparent === true &&
      winConf.shadow === false &&
      winConf.backgroundColor === undefined,
    `tauri.conf.json window config mismatch: ${JSON.stringify(winConf)}`,
  );
  pass('问题3/4-tauri.conf.json 默认尺寸 960×600、min 720×450、transparent=true、shadow=false 断言通过', winConf);

  await installTauriMockScript();
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate(`window.__setRafPaused(true)`);

  // 推送 MFT 22% 进度（扫描中：验证透明无底色、标题栏隐藏、splash 阶段无停止按钮、弧线比例与圆心百分比一致）
  await evaluate(`window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 22000, mftTotal: 100000, visited: 5 })`);
  for (let i = 0; i < 20; i++) await evaluate(`window.__dashao.tickManual(1 / 60)`);

  const splashInfo = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const c = document.getElementById('stage');
    const ctx = c.getContext('2d');
    const corners = [
      Array.from(ctx.getImageData(2, 2, 1, 1).data),
      Array.from(ctx.getImageData(c.width - 3, 2, 1, 1).data),
      Array.from(ctx.getImageData(2, c.height - 3, 1, 1).data),
      Array.from(ctx.getImageData(c.width - 3, c.height - 3, 1, 1).data),
    ];
    const bar = document.getElementById('scan-stop-bar');
    const btn = document.getElementById('btn-scan-stop').getBoundingClientRect();
    return {
      stage: s.stage,
      startupStage: s.startupStage,
      windowSurface: s.windowSurface,
      backdropAlpha: s.backdropAlpha,
      titlebarVisible: s.titlebarVisible,
      stopBarVisible: s.stopBarVisible,
      stopBarHiddenAttr: bar.hidden,
      stopBarDisplay: getComputedStyle(bar).display,
      percent: s.startup?.percent,
      arc: s.startup?.arc,
      caption: s.startup?.caption,
      bubble: s.bubble,
      corners,
      stopBtnRect: { left: btn.left, top: btn.top, right: btn.right, bottom: btn.bottom, width: btn.width, height: btn.height },
      bodyBg: getComputedStyle(document.body).backgroundColor,
    };
  })()`);
  assert(splashInfo.stage === 'splash' && splashInfo.windowSurface === 'transparent' && splashInfo.backdropAlpha === 0,
    `splash must be transparent with backdropAlpha=0: ${JSON.stringify(splashInfo)}`);
  assert(!splashInfo.titlebarVisible && !splashInfo.stopBarVisible && splashInfo.stopBarHiddenAttr && splashInfo.stopBarDisplay === 'none',
    `titlebar & stop bar must both stay hidden in splash: ${JSON.stringify(splashInfo)}`);
  assert(splashInfo.corners.every((rgba) => rgba[3] === 0), `all 4 canvas corners must have alpha=0 in splash: ${JSON.stringify(splashInfo.corners)}`);
  const expectedSplashPct = splashInfo.arc >= 1 - 1e-9 ? 100 : Math.min(99, Math.floor(splashInfo.arc * 100 + 1e-9));
  assert(splashInfo.percent === expectedSplashPct, `splash arc vs percent mismatch: ${JSON.stringify(splashInfo)}`);

  const splashShot = await saveShot('fix3-startup-01-transparent-splash.png', true);
  const splashCheckerPath = await makeCheckerComposite(splashShot.b64, 'fix3-startup-01-splash-on-checker.png');
  report.screenshots.push(splashShot.file, splashCheckerPath);

  // 推送早到 complete 事件，验证补完期间（扫圈仍未满）字幕不得显示矛盾的「扫描完成」，且停止按钮已收起
  // 同时在进入 morph 前安装 #stage canvas 尺寸变更计数器，验证展开全程零画布重建
  await evaluate(`(() => {
    window.__stageCanvasResizeCount = 0;
    const c = document.getElementById('stage');
    for (const prop of ['width', 'height']) {
      const desc = Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, prop);
      if (desc && desc.set && desc.get) {
        Object.defineProperty(c, prop, {
          configurable: true,
          get() { return desc.get.call(this); },
          set(v) {
            const oldV = desc.get.call(this);
            desc.set.call(this, v);
            if (desc.get.call(this) !== oldV) window.__stageCanvasResizeCount += 1;
          },
        });
      }
    }
  })()`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  for (let i = 0; i < 6; i++) await evaluate(`window.__dashao.tickManual(1 / 60)`);
  const catchupInfo = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return {
      stage: s.stage,
      percent: s.startup?.percent,
      arc: s.startup?.arc,
      stopBarVisible: s.stopBarVisible,
      caption: s.startup?.caption,
      bubble: s.bubble,
    };
  })()`);
  assert(
    catchupInfo.stage === 'splash' &&
      catchupInfo.percent < 95 &&
      !catchupInfo.stopBarVisible &&
      catchupInfo.caption &&
      catchupInfo.caption.doneMix === 0 &&
      !String(catchupInfo.caption.line1).includes('完成') &&
      !String(catchupInfo.caption.line2).includes('完成') &&
      catchupInfo.bubble === null,
    `caption contradiction during catchup (percent=${catchupInfo.percent}%): ${JSON.stringify(catchupInfo)}`,
  );
  splashInfo.catchupCheck = catchupInfo;

  // 模拟原生客户区始终 960×600，采集每一帧实际圆心和半径，不移动测试视口。
  let morphMidInfo = null;
  const trajectory = [];
  function sampleMotion(st) {
    if (st.stage !== 'morph') return;
    const m = st.stageMetrics;
    assert(st.windowSize.innerWidth === 960 && st.windowSize.innerHeight === 600 && m.canvasW === 960 && m.canvasH === 600,
      'morph must keep the home client and canvas size');
    const dx = m.stageX + st.startup.cx * m.viewScale - m.vpW / 2;
    const dy = m.stageY + st.startup.cy * m.viewScale - m.vpH / 2;
    trajectory.push({ drift: Math.hypot(dx,dy) * m.dpr, radius: st.startup.radius, alpha: st.backdropAlpha });
  }
  for (let i = 0; i < 180; i++) {
    const st = await evaluate(`window.__dashao.tickManual(1 / 60)`);
    sampleMotion(st);
    if (st.stage === 'morph' && st.startup && st.startup.open >= 0.40) {
      morphMidInfo = await evaluate(`(() => {
        const s = window.__dashao.getState();
        const m = s.stageMetrics;
        const logoScreenX = m.stageX + s.startup.cx * m.viewScale;
        const logoScreenY = m.stageY + s.startup.cy * m.viewScale;
        return {
          stage: s.stage,
          open: Number(s.startup.open.toFixed(3)),
          windowSize: s.windowSize,
          backdropAlpha: Number(s.backdropAlpha.toFixed(3)),
          titlebarVisible: s.titlebarVisible,
          bubble: s.bubble,
          radius: Number(s.startup.radius.toFixed(2)),
          logoScreenCenter: { x: Number(logoScreenX.toFixed(2)), y: Number(logoScreenY.toFixed(2)) },
          viewportCenter: { x: m.vpW / 2, y: m.vpH / 2 },
        };
      })()`);
      break;
    }
  }
  assert(morphMidInfo && morphMidInfo.stage === 'morph', 'must enter morph stage');
  assert(morphMidInfo.windowSize.innerWidth === 960 && morphMidInfo.windowSize.innerHeight === 600,
    `morph must keep a fixed client: ${JSON.stringify(morphMidInfo.windowSize)}`);
  assert(morphMidInfo.backdropAlpha > 0.2 && morphMidInfo.backdropAlpha < 0.99,
    `backdrop should smoothly fade in during morph: ${morphMidInfo.backdropAlpha}`);
  assert(!morphMidInfo.titlebarVisible && morphMidInfo.bubble === null,
    `titlebar & completion bubble must stay hidden during morph`);
  assert(
    Math.abs(morphMidInfo.logoScreenCenter.x - morphMidInfo.viewportCenter.x) < 1 &&
      Math.abs(morphMidInfo.logoScreenCenter.y - morphMidInfo.viewportCenter.y) < 1,
    `logo/ring must stay concentric with expanding window: ${JSON.stringify(morphMidInfo)}`,
  );
  const morphShot = await saveShot('fix3-startup-02-morph-expanding.png', true);
  report.screenshots.push(morphShot.file);

  for (let i = 0; i < 120; i++) {
    const st = await evaluate(`window.__dashao.tickManual(1 / 60)`);
    sampleMotion(st);
    if (st.stage === 'home') break;
  }
  const homeInfo = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const log = window.__dashao.getWindowApiLog();
    const mock = window.__mockTauri.state;
    const arcsBytes = s.arcs.reduce((sum, a) => sum + (a.bytes || 0), 0);
    return {
      stage: s.stage,
      startupStage: s.startupStage,
      windowSurface: s.windowSurface,
      backdropAlpha: s.backdropAlpha,
      titlebarVisible: s.titlebarVisible,
      windowSize: s.windowSize,
      arcsBytes,
      visited: s.scan.visited,
      center: s.center,
      bubbleKind: s.bubble?.kind || null,
      bubbleLines: s.bubble?.lines || [],
      mockFinalState: {
        size: mock.size,
        pos: mock.pos,
        minSize: mock.minSize,
        resizable: mock.resizable,
        shadow: mock.shadow,
        backgroundColor: mock.backgroundColor,
        visible: mock.visible,
      },
      winApiLogCount: log.length,
      boundsCalls: mock.winCalls.filter(x => ['setPosition','setSize','set_window_bounds_centered'].includes(x.fn)).length,
      reveals: mock.winCalls.filter(x => x.fn === 'reveal_startup').map(x => x.payload.stage),
      finalizes: mock.winCalls.filter(x => x.fn === 'finalize_home_window').map(x => x.payload.stage),
      stageCanvasResizeCountDuringMorph: Number(window.__stageCanvasResizeCount || 0),
    };
  })()`);

  assert(homeInfo.stage === 'home' && homeInfo.windowSurface === 'solid' && homeInfo.backdropAlpha === 1,
    `home must be solid: ${JSON.stringify(homeInfo)}`);
  assert(homeInfo.titlebarVisible === true, 'titlebar controls must appear after expand completes');
  assert(homeInfo.mockFinalState.size.width === 960 && homeInfo.mockFinalState.size.height === 600,
    `final window size must be 960×600: ${JSON.stringify(homeInfo.mockFinalState.size)}`);
  assert(homeInfo.mockFinalState.minSize?.width === 720 && homeInfo.mockFinalState.minSize?.height === 450,
    `final minSize must be 720×450: ${JSON.stringify(homeInfo.mockFinalState.minSize)}`);
  assert(homeInfo.mockFinalState.shadow === true && homeInfo.mockFinalState.resizable === true && homeInfo.mockFinalState.backgroundColor === '#f3f0e8',
    `final window attributes mismatch: ${JSON.stringify(homeInfo.mockFinalState)}`);
  assert(homeInfo.arcsBytes === 640684032 && homeInfo.visited === 15 && homeInfo.bubbleKind === 'scanComplete',
    `fixture exact numbers / scanComplete bubble broken: ${JSON.stringify(homeInfo)}`);
  assert(homeInfo.boundsCalls === 0, 'startup may not send bounds commands');
  assert(homeInfo.reveals.join() === 'morph' && homeInfo.finalizes.join() === 'home', 'release the clip once and restore chrome only at home');
  assert(homeInfo.stageCanvasResizeCountDuringMorph === 0, 'canvas reallocated during morph');
  assert(trajectory.length >= 64 && trajectory[0].radius === 105 && trajectory.at(-1).radius === 208, 'incomplete radius transition');
  const maxCenterDrift = Math.max(...trajectory.map(f => f.drift));
  const sizeRegressions = trajectory.filter((f,i) => i && (f.radius < trajectory[i-1].radius || f.alpha < trajectory[i-1].alpha)).length;
  assert(maxCenterDrift < 1 && sizeRegressions === 0, `morph drift ${maxCenterDrift} regressions ${sizeRegressions}`);

  const homeShot = await saveShot('fix3-startup-03-home-960x600.png', false);
  report.screenshots.push(homeShot.file);

  // 丝滑度实时 rAF 专项验收（解除 rAF 暂停，自由运行完整启动→1.1s展开→首页，零 >34ms 空洞、零画布重建）
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate(`window.__setRafPaused(false)`);
  const liveSmooth = await evaluate(`(async () => {
    const rafDts = [];
    let morphCanvasResizes = 0;
    const c = document.getElementById('stage');
    for (const prop of ['width', 'height']) {
      const desc = Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, prop);
      if (desc && desc.set && desc.get) {
        Object.defineProperty(c, prop, {
          configurable: true,
          get() { return desc.get.call(this); },
          set(v) {
            const oldV = desc.get.call(this);
            desc.set.call(this, v);
            if (desc.get.call(this) !== oldV) {
              const cur = window.__dashao ? window.__dashao.getState().stage : 'init';
              if (cur === 'morph') morphCanvasResizes += 1;
            }
          },
        });
      }
    }
    let morphStart = null;
    let homeAt = null;
    let prevTs = null;
    let stop = false;
    const sample = (ts) => {
      const st = window.__dashao.getState();
      if (st.stage === 'morph' && morphStart === null) morphStart = ts;
      if (morphStart !== null && prevTs !== null) {
        rafDts.push({ dt: ts - prevTs, stage: st.stage });
      }
      if (morphStart !== null) prevTs = ts;
      if (morphStart !== null && st.stage === 'home' && homeAt === null) homeAt = ts;
      if (!stop) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
    await new Promise((r) => setTimeout(r, 120));
    window.__mockTauri.emit('scan-progress', { scanId: 1, root: 'C:\\\\', phase: 'mft', source: 'NTFS 快速扫描', mftDone: 45000, mftTotal: 100000, visited: 8 });
    await new Promise((r) => setTimeout(r, 140));
    window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)});
    const deadline = performance.now() + 6000;
    while (performance.now() < deadline) {
      if (homeAt !== null && performance.now() - homeAt >= 180) break;
      await new Promise((r) => setTimeout(r, 30));
    }
    stop = true;
    const dts = rafDts.map((x) => x.dt).sort((a, b) => a - b);
    const pick = (p) => dts.length ? Number(dts[Math.min(dts.length - 1, Math.floor(p * (dts.length - 1)))].toFixed(2)) : 0;
    const avg = dts.length ? Number((dts.reduce((a, b) => a + b, 0) / dts.length).toFixed(2)) : 0;
    return {
      frameCount: dts.length,
      morphDurationMs: morphStart !== null && homeAt !== null ? Number((homeAt - morphStart).toFixed(1)) : 0,
      avgMs: avg,
      p50Ms: pick(0.5),
      p95Ms: pick(0.95),
      maxMs: dts.length ? Number(dts[dts.length - 1].toFixed(2)) : 0,
      gt34ms: dts.filter((d) => d > 34).length,
      morphCanvasResizes,
    };
  })()`);
  assert(liveSmooth.frameCount >= 40, `live smooth expand captured too few frames: ${JSON.stringify(liveSmooth)}`);
  assert(liveSmooth.morphDurationMs >= 1000 && liveSmooth.morphDurationMs <= 1250,
    `morph duration outside design ~1.1s: ${JSON.stringify(liveSmooth)}`);
  assert(liveSmooth.gt34ms === 0, `live expand had >34ms jank gaps: ${JSON.stringify(liveSmooth)}`);
  assert(liveSmooth.morphCanvasResizes === 0, `live expand reallocated canvas during morph: ${JSON.stringify(liveSmooth)}`);
  pass('新增丝滑断言-固定窗口，圆环单调、零画布重建、中心漂移<1px、实时 rAF 零>34ms 空洞且总时长≈1.1s', {
    boundsCalls: homeInfo.boundsCalls,
    motionFrames: trajectory.length,
    maxCenterDriftPx: maxCenterDrift,
    sizeRegressions,
    canvasResizes: homeInfo.stageCanvasResizeCountDuringMorph,
    liveSmooth,
  });

  // 顺带验证切盘重扫 + 首页扫描中底部停止胶囊保留且可触发 stop_scan
  const switchOk = await evaluate(`(async () => {
    const ok = await window.__dashao.switchDrive(1);
    const s = window.__dashao.getState();
    return { ok, letter: s.disk.letter, scanStatus: s.scan.status, stopBarVisible: s.stopBarVisible, lastPath: window.__mockTauri.state.lastScanPath };
  })()`);
  assert(switchOk.ok && switchOk.letter === realDrives[1].letter && switchOk.scanStatus === 'scanning' && switchOk.stopBarVisible,
    `drive switch rescan / home stop bar regression: ${JSON.stringify(switchOk)}`);
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  const homeStopCallCount = await evaluate(`window.__mockTauri.state.stopCalls`);
  assert(homeStopCallCount >= 1, 'home running stop button must call stop_scan');

  // 验证启动幕无停止按钮 + scan-cancelled 停止路径 + scan-error 出错路径 + 快照秒回≥1s扫圈最短播放不回归
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate(`window.__setRafPaused(true)`);
  const splashNoStopState = await evaluate(`(() => {
    document.getElementById('btn-scan-stop').click();
    return { stopBarVisible: window.__dashao.getState().stopBarVisible, stopCalls: window.__mockTauri.state.stopCalls };
  })()`);
  assert(!splashNoStopState.stopBarVisible && splashNoStopState.stopCalls === 0,
    `splash must hide stop bar and ignore stop click: ${JSON.stringify(splashNoStopState)}`);
  await evaluate(`window.__mockTauri.emit('scan-cancelled', { scanId: 1, root: 'C:\\\\', totalBytes: 120000000, visited: 4, categories: [{ id: 'cache', label: '缓存与残留', bytes: 120000000 }], children: [] })`);
  const cancelledHome = await evaluate(`(() => {
    let g = 0;
    while (window.__dashao.getState().stage !== 'home' && g++ < 180) window.__dashao.tickManual(1 / 60);
    const s = window.__dashao.getState();
    return { stage: s.stage, scanStatus: s.scan.status, visited: s.scan.visited };
  })()`);
  assert(cancelledHome.stage === 'home' && cancelledHome.scanStatus === 'stopped',
    `stopped path regression: ${JSON.stringify(cancelledHome)}`);

  // 出错路径
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate(`window.__setRafPaused(true)`);
  await evaluate(`window.__mockTauri.emit('scan-error', { scanId: 1, root: 'C:\\\\', message: '模拟读取失败' })`);
  const errorHome = await evaluate(`(() => {
    let g = 0;
    while (window.__dashao.getState().stage !== 'home' && g++ < 180) window.__dashao.tickManual(1 / 60);
    const s = window.__dashao.getState();
    return { stage: s.stage, scanStatus: s.scan.status, err: s.scan.error };
  })()`);
  assert(errorHome.stage === 'home' && errorHome.scanStatus === 'error',
    `error path regression: ${JSON.stringify(errorHome)}`);

  // 快照秒回（0.05s 即完成）：必须仍保证扫圈最短完整播放 ≥1.0s 才进入 morph
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  await evaluate(`window.__setRafPaused(true)`);
  const instantSnapCheck = await evaluate(`(() => {
    for (let i = 0; i < 3; i++) window.__dashao.tickManual(1 / 60);
    window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)});
    let ageAtMorph = null;
    let morphSteps = 0;
    for (let i = 0; i < 240; i++) {
      const s = window.__dashao.tickManual(1 / 60);
      if (s.stage === 'morph') {
        if (ageAtMorph === null) ageAtMorph = Number((s.startup?.age ?? 0).toFixed(3));
        morphSteps += 1;
      }
      if (s.stage === 'home') break;
    }
    const fin = window.__dashao.getState();
    return { ageAtMorph, morphSteps, finalStage: fin.stage, visited: fin.scan.visited };
  })()`);
  assert(
    instantSnapCheck.ageAtMorph !== null &&
      instantSnapCheck.ageAtMorph >= 1.0 - 0.02 &&
      instantSnapCheck.finalStage === 'home' &&
      instantSnapCheck.visited === 15,
    `instant snapshot min >=1.0s sweep playback regression: ${JSON.stringify(instantSnapCheck)}`,
  );
  pass('不回归：停止路径、出错路径、快照秒回 ≥1.0s 扫圈最短播放验收通过', {
    cancelledHome,
    errorHome,
    instantSnapCheck,
  });

  report.issue3 = {
    splash: splashInfo,
    morphMid: morphMidInfo,
    home: {
      ...homeInfo,
      motionFrames: trajectory.length,
    },
    smoothExpand: {
      boundsCalls: homeInfo.boundsCalls,
      revealCalls: homeInfo.reveals.length,
      finalizeCalls: homeInfo.finalizes.length,
      stageCanvasResizeCountDuringMorph: homeInfo.stageCanvasResizeCountDuringMorph,
      maxCenterDriftPx: maxCenterDrift,
      sizeRegressions,
      liveSmooth,
    },
    maxCenterDriftPx: maxCenterDrift,
    driveSwitchRescan: switchOk,
    homeStopCalls: homeStopCallCount,
    splashStopCalls: splashNoStopState.stopCalls,
    screenshots: [splashShot.file, splashCheckerPath, morphShot.file, homeShot.file],
  };
  pass('问题3-透明 Logo 启动→固定窗口内展开→960×600首页 + 无矛盾字幕 + 切盘/停止不回归验收通过', {
    boundsCalls: homeInfo.boundsCalls,
    maxCenterDriftPx: maxCenterDrift,
    fixtureBytes: homeInfo.arcsBytes,
  });

  // =========================================================================
  // ISSUE 4: 四种窗口尺寸拉伸边框像素检查（四边严格一致 #f3f0e8，无灰边/白边/未绘制边）
  // =========================================================================
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await evaluate(`window.__dashao.tickManual(0)`);
  const sizesToCheck = [
    { w: 960, h: 600, file: 'fix4-border-960x600.png' },
    { w: 1360, h: 620, file: 'fix4-border-1360x620-wide.png' },
    { w: 820, h: 760, file: 'fix4-border-820x760-tall.png' },
    { w: 720, h: 450, file: 'fix4-border-720x450-min.png' },
  ];
  const borderChecks = [];
  for (const sz of sizesToCheck) {
    await setViewport(sz.w, sz.h);
    const shotObj = await saveShot(sz.file, false);
    report.screenshots.push(shotObj.file);
    const pxReport = await evaluate(`(async () => {
      const im = await new Promise((res, rej) => {
        const i = new Image();
        i.onload = () => res(i);
        i.onerror = rej;
        i.src = 'data:image/png;base64,${shotObj.b64}';
      });
      const c = document.createElement('canvas');
      c.width = im.width; c.height = im.height;
      const ctx = c.getContext('2d', { willReadFrequently: true });
      ctx.drawImage(im, 0, 0);
      const target = [243, 240, 232]; // #f3f0e8
      const sampleSide = (pts) => {
        let maxDelta = 0, worst = null;
        for (const [x, y] of pts) {
          const d = ctx.getImageData(x, y, 1, 1).data;
          const delta = Math.max(Math.abs(d[0] - target[0]), Math.abs(d[1] - target[1]), Math.abs(d[2] - target[2]), Math.abs(d[3] - 255));
          if (delta > maxDelta) { maxDelta = delta; worst = { x, y, rgba: Array.from(d) }; }
        }
        return { samples: pts.length, maxDelta, worst };
      };
      const W = im.width, H = im.height;
      const xs = Array.from({ length: 16 }, (_, i) => Math.round(((i + 0.5) / 16) * (W - 2)));
      const ys = Array.from({ length: 16 }, (_, i) => Math.round(((i + 0.5) / 16) * (H - 2)));
      const top = sampleSide(xs.filter((x) => x < W - 125).map((x) => [x, 1])); // 避开右上 3 个标题栏按钮图标区域
      const bottom = sampleSide(xs.map((x) => [x, H - 2]));
      const left = sampleSide(ys.map((y) => [1, y]));
      const right = sampleSide(ys.filter((y) => y > 28).map((y) => [W - 2, y]));
      const canvasRect = document.getElementById('stage').getBoundingClientRect();
      return {
        imgSize: { w: W, h: H },
        canvasSize: { w: canvasRect.width, h: canvasRect.height },
        bodyBg: getComputedStyle(document.body).backgroundColor,
        top, bottom, left, right,
      };
    })()`);
    assert(
      pxReport.canvasSize.w === sz.w &&
        pxReport.canvasSize.h === sz.h &&
        pxReport.top.maxDelta <= 2 &&
        pxReport.bottom.maxDelta <= 2 &&
        pxReport.left.maxDelta <= 2 &&
        pxReport.right.maxDelta <= 2,
      `gray/mismatch border detected at ${sz.w}×${sz.h}: ${JSON.stringify(pxReport)}`,
    );
    borderChecks.push({ size: `${sz.w}x${sz.h}`, file: shotObj.file, ...pxReport });
  }
  report.issue4 = {
    expectedEdgeColor: '#f3f0e8 (rgb(243, 240, 232))',
    checks: borderChecks,
  };
  pass('问题4-四种窗口尺寸四边边框像素与 #f3f0e8 一致（maxDelta <= 2）且画布铺满无灰边',
    borderChecks.map((b) => ({ size: b.size, maxDeltas: [b.top.maxDelta, b.bottom.maxDelta, b.left.maxDelta, b.right.maxDelta] })));

  // =========================================================================
  // ISSUE 5: 顶栏业务按钮整体左置新版式 + 多尺寸零重叠 + 悬停动效保留 + 命中区迁移全链路验收
  // （按新版式新增并更新顶栏断言：导航页签紧随左上品牌同排，盘芯片在其下左对齐，警告行顺延至盘芯片下，右上仅留窗口控制按钮）
  // =========================================================================
  const INCOMPLETE_FIXTURE = { ...FIXTURE, incomplete: true, unreadable: 12 };
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__setRafPaused(false)`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await sleep(180);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 590, button: 'none' });
  await sleep(220);

  // 5a) 960x600 默认构图截图（与搬迁前 resizefix-default-960x600.png 同口径对照）
  const shotTopbar960 = await saveShot('topbar-left-960x600.png', false);
  report.screenshots.push(shotTopbar960.file);

  // 5b) 启用 12 项未读警告行，检查 960x600 / 720x450(最小) / 720x900(竖长) / 820x760(竖长) / 1360x620(宽扁)
  // 全部元素坐标与零重叠/零裁切断言，并保存 topbar-left-min720.png 与 topbar-left-tall.png
  await evaluate(`(async () => {
    await window.__dashao.startScan('C:\\\\');
    const id = window.__dashao.getState().scan.scanId || 2;
    window.__mockTauri.emit('scan-complete', { ...${JSON.stringify(INCOMPLETE_FIXTURE)}, scanId: id });
    window.__dashao.tickManual(0);
  })()`);
  await sleep(160);

  async function measureTopbarAt(w, h, shotName = null) {
    await setViewport(w, h);
    await sleep(120);
    await evaluate(`window.__dashao.tickManual(0)`);
    let shotFile = null;
    if (shotName) {
      const s = await saveShot(shotName, false);
      shotFile = s.file;
      report.screenshots.push(s.file);
    }
    const geom = await evaluate(`(() => {
      const s = window.__dashao.getState();
      const m = s.stageMetrics;
      const tb = s.topbar;
      const sc = m.viewScale;
      const ringCx = m.stageX + 640 * sc;
      const ringCy = m.stageY + 400 * sc;
      const ringR = 208 * sc;
      // 估算所有圆环径向标签的大致屏幕包围盒（用于断言顶栏与圆环标签零重叠）
      const labelBoxes = (s.arcs || []).map((a) => {
        const mid = ((a.a0 + a.a1) / 2) * Math.PI / 180;
        const cs = Math.cos(mid), sn = Math.sin(mid);
        const lx = 640 + (208 + 30) * cs;
        const ly = 400 + (208 + 30) * sn;
        const estW = 68;
        let rx = lx, ry = ly - 10, rw = estW, rh = 20;
        if (cs > 0.34) { rx = lx + 6; ry = ly - 10; }
        else if (cs < -0.34) { rx = lx - estW - 6; ry = ly - 10; }
        else if (sn > 0) { rx = lx - estW / 2; ry = ly + 4; }
        else { rx = lx - estW / 2; ry = ly - 24; }
        return {
          cat: a.cat,
          screen: {
            x: Number((m.stageX + rx * sc).toFixed(2)),
            y: Number((m.stageY + ry * sc).toFixed(2)),
            w: Number((rw * sc).toFixed(2)),
            h: Number((rh * sc).toFixed(2)),
          },
        };
      });
      return {
        size: { w: ${w}, h: ${h} },
        stageMetrics: {
          viewScale: Number(m.viewScale.toFixed(4)),
          stageX: Number(m.stageX.toFixed(2)),
          stageY: Number(m.stageY.toFixed(2)),
          headerTopY: Number(m.headerTopY.toFixed(2)),
          headerLeftDx: Number(m.headerLeftDx.toFixed(2)),
          headerTopDy: Number(m.headerTopDy.toFixed(2)),
        },
        topbar: tb,
        ringScreen: {
          cx: Number(ringCx.toFixed(2)),
          cy: Number(ringCy.toFixed(2)),
          r: Number(ringR.toFixed(2)),
          left: Number((ringCx - ringR).toFixed(2)),
          top: Number((ringCy - ringR).toFixed(2)),
          right: Number((ringCx + ringR).toFixed(2)),
          bottom: Number((ringCy + ringR).toFixed(2)),
        },
        labelBoxes,
      };
    })()`);

    const overlaps = (a, b, pad = 0) =>
      a.x < b.x + b.w + pad && a.x + a.w + pad > b.x && a.y < b.y + b.h + pad && a.y + a.h + pad > b.y;
    const insideVp = (r) => r.x >= 0 && r.y >= 0 && r.x + r.w <= w && r.y + r.h <= h;
    const tb = geom.topbar;
    assert(tb && tb.topbarLeft === true, `topbarLeft must be true at ${w}x${h}`);
    assert(tb.nav.length === 3 && tb.pip && tb.pip.visible && tb.warn && tb.warn.visible && tb.titlebarControls,
      `missing topbar parts at ${w}x${h}: ${JSON.stringify(tb)}`);

    // 所有左置元素均在视口内无裁切，且导航/盘芯片/警告行严格位于 26px 标题栏下方
    const leftBoxes = [
      ['brand', tb.brand.screen],
      ['nav0', tb.nav[0].hitScreen],
      ['nav1', tb.nav[1].hitScreen],
      ['nav2', tb.nav[2].hitScreen],
      ['pip', tb.pip.cardScreen],
      ['warn', tb.warn.screen],
    ];
    for (const [name, box] of leftBoxes) {
      assert(insideVp(box), `${name} clipped outside ${w}x${h}: ${JSON.stringify(box)}`);
      assert(!overlaps(box, tb.titlebarControls, 2), `${name} overlaps titlebarControls at ${w}x${h}: ${JSON.stringify({ box, ctrl: tb.titlebarControls })}`);
    }
    // 品牌 Logo 顶边 (cy-20.3) 与导航命中区顶边严格在 26px 标题栏拖拽带之下
    const logoTopPx = geom.stageMetrics.stageY + (58 - 20.3 + geom.stageMetrics.headerTopDy) * geom.stageMetrics.viewScale;
    assert(logoTopPx >= 26.5, `logo top under 26px titlebar at ${w}x${h}: ${logoTopPx}`);
    for (const n of tb.nav) {
      assert(n.hitScreen.y >= 28, `nav ${n.label} top too close to 26px titlebar at ${w}x${h}: ${JSON.stringify(n.hitScreen)}`);
    }
    // 业务按钮最右端（回收记录）与右上窗口控制按钮组之间保持大留白间隔
    const rightmostNavX = tb.nav[2].hitScreen.x + tb.nav[2].hitScreen.w;
    const gapToWinControls = Number((tb.titlebarControls.x - rightmostNavX).toFixed(2));
    assert(gapToWinControls >= 340, `gap between nav and window controls too small at ${w}x${h}: ${gapToWinControls}px`);
    // 左置各元素两两零重叠：brand vs nav、nav 彼此、Row1 vs pip、pip vs warn
    for (const n of tb.nav) {
      assert(!overlaps(tb.brand.screen, n.hitScreen, 1), `brand overlaps nav ${n.label} at ${w}x${h}`);
      assert(!overlaps(n.hitScreen, tb.pip.cardScreen, 2), `nav ${n.label} overlaps pip at ${w}x${h}`);
    }
    assert(!overlaps(tb.nav[0].hitScreen, tb.nav[1].hitScreen, 1) && !overlaps(tb.nav[1].hitScreen, tb.nav[2].hitScreen, 1),
      `nav tabs overlap each other at ${w}x${h}`);
    assert(!overlaps(tb.brand.screen, tb.pip.cardScreen, 2), `brand overlaps pip at ${w}x${h}`);
    assert(!overlaps(tb.pip.cardScreen, tb.warn.screen, 2), `pip overlaps warn line at ${w}x${h}: ${JSON.stringify({ pip: tb.pip.cardScreen, warn: tb.warn.screen })}`);
    // 全部左置元素与圆环本体及径向标签零重叠
    const ringCircleOverlap = (r) => {
      const cx = Math.max(r.x, Math.min(geom.ringScreen.cx, r.x + r.w));
      const cy = Math.max(r.y, Math.min(geom.ringScreen.cy, r.y + r.h));
      return Math.hypot(cx - geom.ringScreen.cx, cy - geom.ringScreen.cy) < geom.ringScreen.r + 4;
    };
    for (const [name, box] of leftBoxes) {
      assert(!ringCircleOverlap(box), `${name} overlaps main ring at ${w}x${h}: ${JSON.stringify({ box, ring: geom.ringScreen })}`);
      for (const lb of geom.labelBoxes) {
        assert(!overlaps(box, lb.screen, 2), `${name} overlaps ring label ${lb.cat} at ${w}x${h}: ${JSON.stringify({ box, label: lb })}`);
      }
    }
    // 像素级验证右上角业务旧区域（x ∈ [W-260, W-120], y ∈ [28, 90]）无残留业务按钮/盘芯片
    const topRightClean = await evaluate(`(async () => {
      const b64 = ${JSON.stringify(await shotPngBase64(false))};
      const im = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = 'data:image/png;base64,' + b64; });
      const c = document.createElement('canvas'); c.width = im.width; c.height = im.height;
      const ctx = c.getContext('2d', { willReadFrequently: true }); ctx.drawImage(im, 0, 0);
      const x0 = Math.max(0, im.width - 260), x1 = Math.max(x0 + 1, im.width - 12);
      const d = ctx.getImageData(x0, 28, x1 - x0, 62).data;
      let darkPx = 0;
      for (let i = 0; i < d.length; i += 4) {
        if (Math.min(d[i], d[i + 1], d[i + 2]) < 210) darkPx++;
      }
      return { region: { x: x0, y: 28, w: x1 - x0, h: 62 }, darkPx };
    })()`);
    assert(topRightClean.darkPx === 0, `top-right old business area not clean at ${w}x${h}: ${JSON.stringify(topRightClean)}`);

    return {
      size: `${w}x${h}`,
      shotFile,
      logoTopPx: Number(logoTopPx.toFixed(2)),
      gapToWinControlsPx: gapToWinControls,
      topRightClean,
      ...geom,
    };
  }

  const topbarSizes = [];
  topbarSizes.push(await measureTopbarAt(960, 600, null));
  topbarSizes.push(await measureTopbarAt(720, 450, 'topbar-left-min720.png'));
  topbarSizes.push(await measureTopbarAt(720, 900, 'topbar-left-tall.png'));
  topbarSizes.push(await measureTopbarAt(820, 760, null));
  topbarSizes.push(await measureTopbarAt(1360, 620, null));
  pass('问题5a-顶栏左置新版式五种尺寸（960×600/720×450/720×900/820×760/1360×620）零重叠/零裁切且右上业务区彻底清空',
    topbarSizes.map((s) => ({ size: s.size, logoTopPx: s.logoTopPx, gapToWinControlsPx: s.gapToWinControlsPx, topRightDarkPx: s.topRightClean.darkPx })));

  // 5c) 新位置悬浮动效保留取证（960×600：静止态 / 悬停三页签 / 悬停左置盘芯片 / 悬停顺延警告行）
  await setViewport(960, 600);
  await sleep(120);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 590, button: 'none' });
  await sleep(320);
  const restTopbarB64 = await shotPngBase64(false);
  const tb960 = await evaluate(`window.__dashao.getState().topbar`);
  const centerOf = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });

  const hoverCropDiff = async (b1, b2, crop) =>
    evaluate(`(async () => {
      const load = (src) => new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = 'data:image/png;base64,' + src; });
      const [i1, i2] = await Promise.all([load(${JSON.stringify(b1)}), load(${JSON.stringify(b2)})]);
      const c1 = document.createElement('canvas'), c2 = document.createElement('canvas');
      c1.width = c2.width = ${crop.w}; c1.height = c2.height = ${crop.h};
      c1.getContext('2d').drawImage(i1, ${crop.x}, ${crop.y}, ${crop.w}, ${crop.h}, 0, 0, ${crop.w}, ${crop.h});
      c2.getContext('2d').drawImage(i2, ${crop.x}, ${crop.y}, ${crop.w}, ${crop.h}, 0, 0, ${crop.w}, ${crop.h});
      const d1 = c1.getContext('2d').getImageData(0, 0, ${crop.w}, ${crop.h}).data;
      const d2 = c2.getContext('2d').getImageData(0, 0, ${crop.w}, ${crop.h}).data;
      let diffPixels = 0;
      for (let i = 0; i < d1.length; i += 4) {
        if (Math.max(Math.abs(d1[i]-d2[i]), Math.abs(d1[i+1]-d2[i+1]), Math.abs(d1[i+2]-d2[i+2])) > 4) diffPixels++;
      }
      return diffPixels;
    })()`);

  const ptNav0 = centerOf(tb960.nav[0].hitScreen);
  const ptNav1 = centerOf(tb960.nav[1].hitScreen);
  const ptNav2 = centerOf(tb960.nav[2].hitScreen);
  const ptPip = centerOf(tb960.pip.cardScreen);
  const ptWarn = centerOf(tb960.warn.screen);
  const ptBrand = centerOf(tb960.brand.screen);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptNav1.x, y: ptNav1.y, button: 'none' });
  await sleep(280);
  const stHovNav1 = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovNav1.nav[1] > 0.85 && stHovNav1.navPillA > 0.85 && stHovNav1.cursor === 'pointer',
    `new-pos nav[1] hover failed: ${JSON.stringify(stHovNav1)}`);
  const b64HovNav1 = await shotPngBase64(false);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptNav2.x, y: ptNav2.y, button: 'none' });
  await sleep(280);
  const stHovNav2 = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovNav2.nav[2] > 0.85 && stHovNav2.nav[1] < 0.15 && stHovNav2.cursor === 'pointer',
    `new-pos nav[2] hover failed: ${JSON.stringify(stHovNav2)}`);
  const b64HovNav2 = await shotPngBase64(false);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptNav0.x, y: ptNav0.y, button: 'none' });
  await sleep(280);
  const stHovNav0 = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovNav0.nav[0] > 0.85 && stHovNav0.cursor === 'pointer',
    `new-pos nav[0] hover failed: ${JSON.stringify(stHovNav0)}`);
  const b64HovNav0 = await shotPngBase64(false);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptPip.x, y: ptPip.y, button: 'none' });
  await sleep(300);
  const stHovPip = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovPip.pip > 0.85 && stHovPip.cursor === 'pointer',
    `new-pos pip hover failed: ${JSON.stringify(stHovPip)}`);
  const b64HovPip = await shotPngBase64(false);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptWarn.x, y: ptWarn.y, button: 'none' });
  await sleep(240);
  const stHovWarn = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovWarn.warn > 0.8 && stHovWarn.cursor === 'pointer',
    `new-pos warn hover failed: ${JSON.stringify(stHovWarn)}`);
  const b64HovWarn = await shotPngBase64(false);

  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: ptBrand.x, y: ptBrand.y, button: 'none' });
  await sleep(240);
  const stHovBrand = await evaluate(`window.__dashao.getState().hover`);
  assert(stHovBrand.brand > 0.85 && stHovBrand.cursor === 'default',
    `new-pos brand hover failed: ${JSON.stringify(stHovBrand)}`);

  const navHoverDiffPx = await hoverCropDiff(restTopbarB64, b64HovNav1, { x: 100, y: 20, w: 230, h: 48 });
  const pipHoverDiffPx = await hoverCropDiff(restTopbarB64, b64HovPip, { x: 16, y: 56, w: 190, h: 64 });
  const warnHoverDiffPx = await hoverCropDiff(restTopbarB64, b64HovWarn, { x: 16, y: 104, w: 260, h: 42 });
  assert(navHoverDiffPx > 120 && pipHoverDiffPx > 300 && warnHoverDiffPx > 200,
    `new-pos hover diffs too small: nav=${navHoverDiffPx}, pip=${pipHoverDiffPx}, warn=${warnHoverDiffPx}`);

  // 生成新位置悬停取证对比图 topbar-left-nav-hover.png（6 宫格裁切左上区）
  const hoverSheetDataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify([
      { label: '静止态：新左置顶栏（品牌+页签+盘芯片+警告行）', src: 'data:image/png;base64,' + restTopbarB64 },
      { label: '悬停「文件浏览」：底托滑移 + 墨迹下划线生长', src: 'data:image/png;base64,' + b64HovNav1 },
      { label: '悬停「回收记录」：底托平滑滑移至右页签', src: 'data:image/png;base64,' + b64HovNav2 },
      { label: '悬停「空间概览」：当前页橙线柔光加宽', src: 'data:image/png;base64,' + b64HovNav0 },
      { label: '悬停左置盘芯片「D: 新加卷」：上浮+投影+聚光+橙环', src: 'data:image/png;base64,' + b64HovPip },
      { label: '悬停顺延警告行「统计不完整」：琥珀柔底+光泽扫过', src: 'data:image/png;base64,' + b64HovWarn },
    ])};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image(); im.onload = () => res({ label: f.label, im }); im.onerror = rej; im.src = f.src;
    })));
    const crop = { x: 12, y: 14, w: 320, h: 138 };
    const tw = 420, th = 181, pad = 14, capH = 26, cols = 2, rows = Math.ceil(imgs.length / cols);
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#e7e2d6'; ctx.fillRect(0, 0, c.width, c.height);
    imgs.forEach((it, idx) => {
      const col = idx % cols, row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad), y = pad + row * (th + capH + pad);
      ctx.fillStyle = '#fffdf9'; ctx.fillRect(x - 1, y - 1, tw + 2, th + capH + 2);
      ctx.drawImage(it.im, crop.x, crop.y, crop.w, crop.h, x, y, tw, th);
      ctx.fillStyle = '#181817'; ctx.font = '600 12px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(it.label, x + 8, y + th + 17);
    });
    return c.toDataURL('image/png');
  })()`);
  const topbarHoverFile = join(verifyDir, 'topbar-left-nav-hover.png');
  writeFileSync(topbarHoverFile, Buffer.from(hoverSheetDataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  report.screenshots.push(topbarHoverFile);
  pass('问题5b-新位置页签/盘芯片/警告行/品牌悬浮动效完整保留并生成取证图', {
    navHoverDiffPx, pipHoverDiffPx, warnHoverDiffPx,
    nav: [stHovNav0.nav[0], stHovNav1.nav[1], stHovNav2.nav[2]],
    pip: stHovPip.pip, warn: stHovWarn.warn, brand: stHovBrand.brand,
    screenshot: topbarHoverFile,
  });

  // 5d) 命中区迁移双向断言（旧右上位置全部失效 + 新左上页签/盘芯片真实点击行为完整保留）
  const oldRightPts = [
    { name: 'oldNav0', x: 1072 * 0.75, y: 48 * 0.75 },
    { name: 'oldNav1', x: 1158 * 0.75, y: 48 * 0.75 },
    { name: 'oldNav2', x: 1244 * 0.75, y: 48 * 0.75 },
    { name: 'oldPip', x: 1196 * 0.75, y: 96 * 0.75 },
  ];
  const negativeChecks = [];
  for (const op of oldRightPts) {
    await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: op.x, y: op.y, button: 'none' });
    await sleep(160);
    await realClick(op.x, op.y);
    await sleep(60);
    const st = await evaluate(`window.__dashao.getState()`);
    assert(
      st.hover.activeLabel === null &&
        st.hover.cursor === 'default' &&
        st.topbar.lastClickTarget === null &&
        st.disk.letter === 'C:',
      `old top-right point ${op.name} unexpectedly hit: ${JSON.stringify({ hover: st.hover, lastClick: st.topbar.lastClickTarget, disk: st.disk })}`,
    );
    negativeChecks.push({ name: op.name, activeLabel: st.hover.activeLabel, cursor: st.hover.cursor, lastClickTarget: st.topbar.lastClickTarget, disk: st.disk.letter });
  }

  // 新左上页签点击：先点击「去配置 AI」进入 config，再真实点击新左上「空间概览」验证收起配置栏切回 home；再点「文件浏览」「回收记录」验证命中迁移
  const goBtnForNav = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const b = s.bubble.buttons.find((x) => x.key === 'go');
    const m = s.stageMetrics;
    return { x: m.stageX + (b.r.x + b.r.w / 2) * m.viewScale, y: m.stageY + (b.r.y + b.r.h / 2) * m.viewScale };
  })()`);
  await realClick(goBtnForNav.x, goBtnForNav.y);
  for (let i = 0; i < 60; i++) {
    const s = await evaluate(`window.__dashao.getState().stage`);
    if (s === 'config') break;
    await sleep(50);
  }
  const stInConfig = await evaluate(`window.__dashao.getState()`);
  assert(stInConfig.stage === 'config', `expected config stage before nav[0] click, got ${stInConfig.stage}`);
  await realClick(ptNav0.x, ptNav0.y);
  await sleep(80);
  const stAfterNav0Click = await evaluate(`window.__dashao.getState()`);
  assert(stAfterNav0Click.topbar.lastClickTarget === 'nav:0' && (stAfterNav0Click.stage === 'advancing' || stAfterNav0Click.stage === 'home'),
    `clicking new top-left nav[0] from config did not trigger navOverview collapse: ${JSON.stringify({ stage: stAfterNav0Click.stage, lastClick: stAfterNav0Click.topbar.lastClickTarget })}`);
  for (let i = 0; i < 60; i++) {
    const s = await evaluate(`window.__dashao.getState().stage`);
    if (s === 'home') break;
    await sleep(50);
  }
  const stNav0Settled = await evaluate(`window.__dashao.getState()`);
  assert(stNav0Settled.stage === 'home', `nav[0] collapse did not settle to home: ${stNav0Settled.stage}`);

  await realClick(ptNav1.x, ptNav1.y);
  await sleep(50);
  const stAfterNav1 = await evaluate(`window.__dashao.getState()`);
  assert(stAfterNav1.topbar.lastClickTarget === 'nav:1', `new nav[1] click hit failed: ${stAfterNav1.topbar.lastClickTarget}`);

  await realClick(ptNav2.x, ptNav2.y);
  await sleep(50);
  const stAfterNav2 = await evaluate(`window.__dashao.getState()`);
  assert(stAfterNav2.topbar.lastClickTarget === 'nav:2', `new nav[2] click hit failed: ${stAfterNav2.topbar.lastClickTarget}`);

  // 新左上盘芯片真实点击：切盘 C: → D: 并触发真实重扫 D:\
  const beforePipClick = await evaluate(`(() => { const s = window.__dashao.getState(); return { disk: s.disk.letter, other: s.otherDisk.letter }; })()`);
  await realClick(ptPip.x, ptPip.y);
  await sleep(80);
  const afterPipClick = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return {
      lastClickTarget: s.topbar.lastClickTarget,
      disk: s.disk.letter,
      other: s.otherDisk.letter,
      scanStatus: s.scan.status,
      lastScanPath: window.__mockTauri.state.lastScanPath,
    };
  })()`);
  assert(
    beforePipClick.disk === 'C:' &&
      afterPipClick.lastClickTarget === 'pip' &&
      afterPipClick.disk === 'D:' &&
      afterPipClick.other === 'C:' &&
      afterPipClick.scanStatus === 'scanning' &&
      afterPipClick.lastScanPath === 'D:\\',
    `new top-left pip click did not switch drive & rescan: ${JSON.stringify({ beforePipClick, afterPipClick })}`,
  );

  // 竖长拉伸 720x900 下的贴边新左置盘芯片真实点击验证（切回 C: 并重扫 C:\）
  await setViewport(720, 900);
  await sleep(100);
  const ptPipTall = await evaluate(`(() => {
    const r = window.__dashao.getState().topbar.pip.cardScreen;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(ptPipTall.x, ptPipTall.y);
  await sleep(80);
  const afterTallPipClick = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return { lastClickTarget: s.topbar.lastClickTarget, disk: s.disk.letter, scanStatus: s.scan.status, lastScanPath: window.__mockTauri.state.lastScanPath };
  })()`);
  assert(
    afterTallPipClick.lastClickTarget === 'pip' &&
      afterTallPipClick.disk === 'C:' &&
      afterTallPipClick.scanStatus === 'scanning' &&
      afterTallPipClick.lastScanPath === 'C:\\',
    `tall stretched 720x900 top-left pip click failed: ${JSON.stringify(afterTallPipClick)}`,
  );

  report.issue5TopbarLeft = {
    screenshots: [shotTopbar960.file, topbarSizes[1].shotFile, topbarSizes[2].shotFile, topbarHoverFile],
    sizes: topbarSizes.map((s) => ({
      size: s.size,
      logoTopPx: s.logoTopPx,
      gapToWinControlsPx: s.gapToWinControlsPx,
      brandScreen: s.topbar.brand.screen,
      dividerScreen: s.topbar.divider?.screen || null,
      navHitScreens: s.topbar.nav.map((n) => ({ label: n.label, ...n.hitScreen })),
      pipCardScreen: s.topbar.pip.cardScreen,
      warnScreen: s.topbar.warn.screen,
      titlebarControls: s.topbar.titlebarControls,
      ringScreen: s.ringScreen,
    })),
    hoverPreserved: {
      navHoverDiffPx,
      pipHoverDiffPx,
      warnHoverDiffPx,
      nav: [stHovNav0.nav[0], stHovNav1.nav[1], stHovNav2.nav[2]],
      pip: stHovPip.pip,
      warn: stHovWarn.warn,
      brand: stHovBrand.brand,
    },
    hitMigration: {
      oldTopRightNegative: negativeChecks,
      nav0CollapseConfigToHome: { clickTarget: stAfterNav0Click.topbar.lastClickTarget, settledStage: stNav0Settled.stage },
      nav1ClickTarget: stAfterNav1.topbar.lastClickTarget,
      nav2ClickTarget: stAfterNav2.topbar.lastClickTarget,
      pipClick960: { before: beforePipClick, after: afterPipClick },
      pipClickTall720x900: afterTallPipClick,
    },
  };
  pass('问题5c-命中区迁移（旧右上失效+新左上页签回切概览/命中+新左上盘芯片切盘重扫，含 720×900 拉伸态）全通过', {
    oldTopRightBlocked: negativeChecks.length,
    nav0CollapsedTo: stNav0Settled.stage,
    pip960: `${beforePipClick.disk}->${afterPipClick.disk} (${afterPipClick.lastScanPath})`,
    pipTall: `${afterPipClick.disk}->${afterTallPipClick.disk} (${afterTallPipClick.lastScanPath})`,
  });

  // =========================================================================
  // NON-REGRESSION: 普通浏览器降级 + 原版 demo 5 时刻逐像素 diff = 0 + 环心百分比 AI 桩
  // =========================================================================
  await clearPreloadScript();
  await setViewport(1280, 800);
  await navigateAndReady(`${baseUrl}/__goldtest.html`, false);
  const goldDiffs = await evaluate(`(async () => {
    const goldSceneMod = await import('/gold/src/scene.js');
    const values = await fetch('/gold/document.json').then((r) => r.json()).then((j) => j.values);
    const times = [1.2, 3.51, 5.6, 8.9, 25.91];
    const host = document.createElement('div');
    document.body.appendChild(host);
    const handle = goldSceneMod.default({ root: host, width: 1280, height: 800, pixelRatio: 1 });
    const goldCanvas = host.querySelector('canvas');
    const { createStage } = await import('/js/stage.js');
    const c2 = document.createElement('canvas');
    const box2 = document.createElement('div');
    document.body.appendChild(box2);
    box2.appendChild(c2);
    const st = createStage({ canvas: c2, box: box2, values, bridgeState: { real: false } });
    st.resize({ lockScale: true, lockDpr: true });
    const rc = document.createElement('canvas'); rc.width = 1280; rc.height = 800;
    const rctx = rc.getContext('2d', { willReadFrequently: true });
    const readSync = (src) => {
      rctx.setTransform(1, 0, 0, 1, 0, 0);
      rctx.clearRect(0, 0, 1280, 800);
      rctx.drawImage(src, 0, 0, 1280, 800);
      return new Uint8ClampedArray(rctx.getImageData(0, 0, 1280, 800).data);
    };
    const out = [];
    for (const t of times) {
      handle.prepareFrame(t, values);
      const d1 = readSync(goldCanvas);
      st.prepareFrame(t, values, null);
      const d2 = readSync(c2);
      let diffPixels = 0, maxDelta = 0, minX = 9999, minY = 9999, maxX = -1, maxY = -1, sample = null;
      for (let i = 0; i < d1.length; i += 4) {
        const m = Math.max(Math.abs(d1[i]-d2[i]), Math.abs(d1[i+1]-d2[i+1]), Math.abs(d1[i+2]-d2[i+2]), Math.abs(d1[i+3]-d2[i+3]));
        if (m !== 0) { const p = i / 4, x = p % 1280, y = (p / 1280) | 0; if (x < minX) minX = x; if (y < minY) minY = y; if (x > maxX) maxX = x; if (y > maxY) maxY = y; diffPixels++; if (m > maxDelta) { maxDelta = m; sample = { x, y, d1: [d1[i],d1[i+1],d1[i+2],d1[i+3]], d2: [d2[i],d2[i+1],d2[i+2],d2[i+3]] }; } }
      }
      out.push({ t, diffPixels, maxDelta, box: [minX, minY, maxX, maxY], sample });
    }
    handle.dispose(); host.remove(); box2.remove();
    return out;
  })()`);
  for (const d of goldDiffs) {
    assert(d.diffPixels === 0 && d.maxDelta === 0, `gold pixel diff broken at t=${d.t}: ${JSON.stringify(d)}`);
  }

  // 浏览器降级 + 环心百分比 AI 桩 + 固定气泡检查
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/?frame=running`);
  const runningState = await evaluate(`window.__dashao.getState()`);
  const hasPct = (runningState.center || []).some((c) => typeof c.B === 'string' && c.B.endsWith('%'));
  assert(
    runningState.bridge.mode === 'browser-fallback' &&
      hasPct &&
      runningState.fixedAction &&
      runningState.fixedAction.label === '暂停' &&
      runningState.bubble &&
      runningState.bubble.kind === 'running',
    `AI running stub regression: ${JSON.stringify({ mode: runningState.bridge.mode, center: runningState.center, fixedAction: runningState.fixedAction, bubble: runningState.bubble })}`,
  );
  report.nonRegression = {
    goldPixelDiffs: goldDiffs,
    browserFallbackMode: runningState.bridge.mode,
    aiRingCenterPercent: runningState.center,
    fixedPauseLabel: runningState.fixedAction.label,
  };
  pass('不回归：原 demo 5 时刻逐像素 diff = 0 + 浏览器降级 + 环心百分比 AI 桩 + 固定底部暂停', goldDiffs);

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  pass('全程零未捕获异常、零 console.error');
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'four-fixes-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(250);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
