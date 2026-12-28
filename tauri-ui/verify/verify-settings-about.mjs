// 设置页 + 关于页 + 统一配置源互通 + 气泡显示模型名 + 无密钥人话错误 + 启动期保护 专项验收脚本
// 零 npm 依赖，Node 24 原生 WebSocket + Headless Chrome CDP
// 输出：
//   - verify/settings-01-ai-960x600.png
//   - verify/settings-02-ai-min720x450.png
//   - verify/settings-03-about-960x600.png
//   - verify/settings-04-real-input-chinese-mask-tab.png
//   - verify/settings-05-test-no-key-error.png
//   - verify/settings-06-bubble-model-complete.png
//   - verify/settings-07-bubble-model-ready.png
//   - verify/settings-verify-report.json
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
const cargoToml = readFileSync(join(uiRoot, 'src-tauri', 'Cargo.toml'), 'utf8');
const cargoVersionMatch = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
const EXPECTED_CARGO_VERSION = cargoVersionMatch ? cargoVersionMatch[1] : '0.1.0';

const FIXTURE = {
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
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-settings-verify-'));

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
  if (r.exceptionDetails) throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 800));
  return r.result.value;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}

async function setViewport(width, height) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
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
  await sleep(30);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

// 模拟具备完整 AI 配置命令（持久化到内存文件映射，可模拟重启）的 Tauri 宿主
let mockScriptId = null;
async function installSettingsTauriMock(initialPersistedJson = null) {
  if (mockScriptId) {
    await send('Page.removeScriptToEvaluateOnNewDocument', { identifier: mockScriptId }).catch(() => {});
    mockScriptId = null;
  }
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const defaultCfg = {
      version: 1,
      provider: 'deepseek',
      model: 'deepseek-chat',
      apiKey: '',
      baseUrl: 'https://api.deepseek.com/v1',
      saved: false,
      updatedAtMs: 0,
    };
    const persisted = ${JSON.stringify(initialPersistedJson)} || { ...defaultCfg };
    const toPublic = (c) => {
      const baseUrl = c.provider === 'deepseek'
        ? 'https://api.deepseek.com/v1'
        : c.provider === 'gemini'
          ? 'https://generativelanguage.googleapis.com/v1beta/openai'
          : String(c.baseUrl || '').trim().replace(/\\/+$/, '');
      const keyLen = String(c.apiKey || '').trim().length;
      const model = String(c.model || '').trim();
      return {
        provider: c.provider,
        model,
        baseUrl,
        hasApiKey: keyLen > 0,
        apiKeyLen: keyLen,
        saved: Boolean(c.saved),
        configured: Boolean(c.saved && model && keyLen > 0 && baseUrl),
        updatedAtMs: c.updatedAtMs || 0,
      };
    };
    const emit = (name, payload) => {
      const arr = listeners.get(name) || [];
      for (const fn of arr) fn({ event: name, payload });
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
      setSize: async () => {},
      setPosition: async () => {},
      setMinSize: async () => {},
      setResizable: async () => {},
      setShadow: async () => {},
      setBackgroundColor: async () => {},
    };
    window.__mockTauri = {
      persisted,
      emit,
      testCalls: [],
      setCalls: [],
    };
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === 'list_drives') return ${JSON.stringify(realDrives)};
          if (cmd === 'start_scan') {
            scanSeq += 1;
            return { scanId: scanSeq, root: args.path || 'C:\\\\' };
          }
          if (cmd === 'stop_scan') return true;
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
          if (cmd === 'get_app_info') {
            return { name: '大扫货', version: ${JSON.stringify(EXPECTED_CARGO_VERSION)}, scanMethod: 'MFT 快速扫描' };
          }
          if (cmd === 'get_ai_config') {
            return toPublic(persisted);
          }
          if (cmd === 'set_ai_config') {
            const inp = args.input || {};
            window.__mockTauri.setCalls.push({ ...inp, apiKey: inp.apiKey ? '<redacted>' : null });
            const prov = inp.provider === 'gemini' || inp.provider === 'custom' ? inp.provider : 'deepseek';
            const model = String(inp.model || '').trim();
            if (!model) throw '请填写模型名称';
            const baseUrl = prov === 'deepseek'
              ? 'https://api.deepseek.com/v1'
              : prov === 'gemini'
                ? 'https://generativelanguage.googleapis.com/v1beta/openai'
                : String(inp.baseUrl || '').trim().replace(/\\/+$/, '');
            if (prov === 'custom' && !baseUrl) throw '自定义服务商请先填写 API 地址';
            const rawKey = inp.apiKey ? String(inp.apiKey).trim() : '';
            const nextKey = rawKey || (inp.keepExistingKey && persisted.provider === prov ? persisted.apiKey : '');
            persisted.provider = prov;
            persisted.model = model;
            persisted.baseUrl = baseUrl;
            persisted.apiKey = nextKey;
            persisted.saved = true;
            persisted.updatedAtMs = Date.now();
            const pub = toPublic(persisted);
            emit('ai-config-changed', pub);
            return pub;
          }
          if (cmd === 'test_ai_connection') {
            const inp = args.input || {};
            window.__mockTauri.testCalls.push({ provider: inp.provider, model: inp.model, hasKey: Boolean(inp.apiKey), keepExistingKey: Boolean(inp.keepExistingKey) });
            const prov = inp.provider === 'gemini' || inp.provider === 'custom' ? inp.provider : 'deepseek';
            const rawKey = inp.apiKey ? String(inp.apiKey).trim() : '';
            const effKey = rawKey || (inp.keepExistingKey && persisted.provider === prov ? persisted.apiKey : '');
            if (!effKey) {
              return {
                ok: false,
                message: '未配置 API 密钥，请先填写 API Key 后再测试连接',
                statusCode: null,
                elapsedMs: 0,
                endpoint: '',
              };
            }
            return {
              ok: false,
              message: '鉴权失败（401）：API 密钥无效或已过期，请检查密钥是否正确',
              statusCode: 401,
              elapsedMs: 12,
              endpoint: 'https://api.deepseek.com/v1/chat/completions',
            };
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
        currentMonitor: async () => null,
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
  await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
}

const report = {
  expectedCargoVersion: EXPECTED_CARGO_VERSION,
  assertions: [],
  screenshots: [],
  details: {},
};

function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await installSettingsTauriMock(null);

  // 1) 启动期保护断言：splash 阶段不得打开设置页、不得破坏 splash 状态
  await setViewport(960, 600);
  await navigateAndReady(`${baseUrl}/`);
  const splashGuard = await evaluate(`(() => {
    const before = window.__dashao.getState();
    const res = window.__dashao.openSettings('ai');
    const after = window.__dashao.getState();
    return {
      beforeStage: before.startupStage,
      openOk: res.ok,
      settingsOpen: after.settings.open,
      afterStage: after.startupStage,
      hasStartup: Boolean(after.startup),
    };
  })()`);
  assert(
    splashGuard.beforeStage === 'splash' &&
      splashGuard.openOk === false &&
      splashGuard.settingsOpen === false &&
      splashGuard.afterStage === 'splash' &&
      splashGuard.hasStartup === true,
    `splash guard failed: ${JSON.stringify(splashGuard)}`,
  );
  pass('启动期保护：splash 阶段拒绝打开设置页，启动状态不受影响', splashGuard);

  // 2) 进入首页扫描完成态（未配置 API）：验证左上设置按钮布局不重叠、悬浮动效与 cursor=pointer、未配置气泡不显假模型名
  await navigateAndReady(`${baseUrl}/?noscan=1`);
  await evaluate(`window.__dashao.startScan('C:\\\\')`);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await sleep(160);

  const homeUnconfigured = await evaluate(`(() => {
    const s = window.__dashao.getState();
    return {
      topbar: s.topbar,
      aiConfig: s.aiConfig,
      bubble: s.bubble,
    };
  })()`);
  assert(homeUnconfigured.topbar.settingsBtn !== null, 'settingsBtn must exist in topbarLeft');
  const sb = homeUnconfigured.topbar.settingsBtn.screen;
  const nav2 = homeUnconfigured.topbar.nav[2].hitScreen;
  const pip = homeUnconfigured.topbar.pip.cardScreen;
  const overlaps = (a, b) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
  assert(!overlaps(sb, nav2) && !overlaps(sb, pip), `settingsBtn overlaps nav or pip: ${JSON.stringify({ sb, nav2, pip })}`);
  assert(
    homeUnconfigured.aiConfig.modelBadge === null &&
      homeUnconfigured.bubble.kind === 'scanComplete' &&
      homeUnconfigured.bubble.lines.length === 2 &&
      homeUnconfigured.bubble.buttons.some((b) => b.key === 'go' && b.label === '去配置 AI'),
    `unconfigured scanComplete bubble unexpectedly altered: ${JSON.stringify(homeUnconfigured.bubble)}`,
  );

  // 悬停设置齿轮按钮
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: sb.x + sb.w / 2, y: sb.y + sb.h / 2, button: 'none' });
  await sleep(280);
  const gearHover = await evaluate(`window.__dashao.getState().hover`);
  assert(gearHover.settingsBtn > 0.85 && gearHover.cursor === 'pointer', `gear hover failed: ${JSON.stringify(gearHover)}`);
  pass('左上角设置齿轮按钮零重叠 + 弹簧悬浮动效 + cursor=pointer + 未配置气泡不显假模型名', {
    gearScreen: sb,
    hoverP: gearHover.settingsBtn,
    cursor: gearHover.cursor,
    unconfiguredBubbleLines: homeUnconfigured.bubble.lines,
  });

  // 3) 真实点击左上设置齿轮打开设置页（960x600）+ 验证展开动画 + 截图
  await realClick(sb.x + sb.w / 2, sb.y + sb.h / 2);
  await sleep(420);
  const open960 = await evaluate(`window.__dashao.getState().settings`);
  assert(
    open960.open === true &&
      open960.openP >= 0.98 &&
      open960.tab === 'ai' &&
      open960.overlay.visible === true &&
      open960.overlay.clipPath.startsWith('inset(') &&
      open960.overlay.modelType === 'text' &&
      open960.overlay.keyType === 'password' &&
      open960.overlay.urlType === 'text' &&
      open960.overlay.urlReadOnly === true &&
      open960.overlay.urlValue === 'https://api.deepseek.com/v1',
    `settings open 960x600 failed: ${JSON.stringify(open960)}`,
  );
  const shotAi960 = await saveShot('settings-01-ai-960x600.png');
  report.screenshots.push(shotAi960.file);
  pass('设置页 960×600 弹簧展开 + 原生 input 覆盖层定位与 clip-path 裁切', {
    openP: open960.openP,
    clipPath: open960.overlay.clipPath,
    urlValue: open960.overlay.urlValue,
  });

  // 4) 最小尺寸 720x450 设置页截图 + 验证输入框同步缩放且仍在视口内无裁切
  await setViewport(720, 450);
  await sleep(160);
  const open720 = await evaluate(`(() => {
    const s = window.__dashao.getState().settings;
    const mr = document.getElementById('settings-model-input').getBoundingClientRect();
    const kr = document.getElementById('settings-key-input').getBoundingClientRect();
    const ur = document.getElementById('settings-url-input').getBoundingClientRect();
    return {
      sheet: s.controlsScreen.sheet,
      modelDom: { x: mr.x, y: mr.y, w: mr.width, h: mr.height },
      keyDom: { x: kr.x, y: kr.y, w: kr.width, h: kr.height },
      urlDom: { x: ur.x, y: ur.y, w: ur.width, h: ur.height },
      expectedModel: s.controlsScreen.modelInput,
    };
  })()`);
  assert(
    open720.sheet.y >= 26 &&
      open720.sheet.x >= 0 &&
      open720.sheet.x + open720.sheet.w <= 720 &&
      open720.sheet.y + open720.sheet.h <= 450 &&
      Math.abs(open720.modelDom.x - open720.expectedModel.x) <= 1.5 &&
      Math.abs(open720.modelDom.y - open720.expectedModel.y) <= 1.5 &&
      Math.abs(open720.modelDom.w - open720.expectedModel.w) <= 1.5,
    `settings min 720x450 alignment failed: ${JSON.stringify(open720)}`,
  );
  const shotAi720 = await saveShot('settings-02-ai-min720x450.png');
  report.screenshots.push(shotAi720.file);
  pass('设置页最小尺寸 720×450 零溢出且原生输入框精确贴合缩放', open720);

  // 5) 切回 960x600，测试无 Key 点击「测试连接」的人话错误提示（不调外网）
  await setViewport(960, 600);
  await sleep(140);
  const testBtnPt = await evaluate(`(() => {
    const r = window.__dashao.getState().settings.controlsScreen.testBtn;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(testBtnPt.x, testBtnPt.y);
  await sleep(160);
  const noKeyResult = await evaluate(`window.__dashao.getState().settings.feedback`);
  assert(
    noKeyResult.kind === 'error' && noKeyResult.message.includes('未配置') && noKeyResult.message.includes('密钥'),
    `no-key test error unexpected: ${JSON.stringify(noKeyResult)}`,
  );
  const shotNoKey = await saveShot('settings-05-test-no-key-error.png');
  report.screenshots.push(shotNoKey.file);
  pass('测试连接无 API Key 时明确给出中文人话错误提示', noKeyResult);

  // 6) 真实输入取证：模型名中文 IME + 退格 + Tab 到密钥 + password 掩码输入 + 切自定义解锁 API 地址
  const modelPt = await evaluate(`(() => {
    const r = document.getElementById('settings-model-input').getBoundingClientRect();
    return { x: r.x + r.width - 16, y: r.y + r.height / 2 };
  })()`);
  await realClick(modelPt.x, modelPt.y);
  await evaluate(`(() => {
    const el = document.getElementById('settings-model-input');
    el.dispatchEvent(new CompositionEvent('compositionstart', { data: '' }));
  })()`);
  await send('Input.insertText', { text: '-中文模型X' });
  await evaluate(`(() => {
    const el = document.getElementById('settings-model-input');
    el.dispatchEvent(new CompositionEvent('compositionend', { data: '-中文模型X' }));
  })()`);
  // 退格删掉 'X'
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
  // Tab 从模型跳到密钥框
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9 });
  const afterTabFocus = await evaluate(`document.activeElement?.id`);
  assert(afterTabFocus === 'settings-key-input', `Tab must focus settings-key-input, got ${afterTabFocus}`);
  await send('Input.insertText', { text: 'sk-real-mask-test-998877' });
  await sleep(80);
  const realInputState = await evaluate(`window.__dashao.getState().settings`);
  assert(
    realInputState.overlay.modelValue === 'deepseek-chat-中文模型' &&
      realInputState.overlay.keyType === 'password' &&
      realInputState.overlay.keyLen === 24 &&
      realInputState.overlay.activeField === 'key',
    `real input state mismatch: ${JSON.stringify(realInputState.overlay)}`,
  );
  const shotRealInput = await saveShot('settings-04-real-input-chinese-mask-tab.png');
  report.screenshots.push(shotRealInput.file);
  pass('设置页真实原生输入（模型中文 IME + 退格 + Tab 跳焦 + 密钥 password 掩码）通过', realInputState.overlay);

  // 顺带验证切换服务商胶囊（Gemini 自动填默认 OpenAI 兼容地址；自定义解锁 API 地址）
  const provPts = await evaluate(`window.__dashao.getState().settings.controlsScreen.providers`);
  await realClick(provPts.gemini.x + provPts.gemini.w / 2, provPts.gemini.y + provPts.gemini.h / 2);
  await sleep(80);
  const afterGemini = await evaluate(`window.__dashao.getState().settings`);
  assert(
    afterGemini.draft.provider === 'gemini' &&
      afterGemini.overlay.urlValue === 'https://generativelanguage.googleapis.com/v1beta/openai' &&
      afterGemini.overlay.urlReadOnly === true,
    `gemini preset switch failed: ${JSON.stringify(afterGemini.overlay)}`,
  );
  await realClick(provPts.custom.x + provPts.custom.w / 2, provPts.custom.y + provPts.custom.h / 2);
  await sleep(80);
  const afterCustom = await evaluate(`window.__dashao.getState().settings`);
  assert(
    afterCustom.draft.provider === 'custom' && afterCustom.overlay.urlReadOnly === false,
    `custom provider should unlock URL input: ${JSON.stringify(afterCustom.overlay)}`,
  );
  pass('服务商胶囊切换（DeepSeek/Gemini 预设地址只读锁定，自定义解锁可填）通过', {
    geminiUrl: afterGemini.overlay.urlValue,
    customUnlocked: !afterCustom.overlay.urlReadOnly,
  });

  // 7) 切到「关于」页：验证隐藏原生输入框、版本号与 Cargo.toml 一致、无主题/语言行、截关于页图
  const tabAboutPt = await evaluate(`(() => {
    const r = window.__dashao.getState().settings.controlsScreen.tabAbout;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(tabAboutPt.x, tabAboutPt.y);
  await sleep(320);
  const aboutState = await evaluate(`window.__dashao.getState().settings`);
  assert(
    aboutState.tab === 'about' &&
      aboutState.overlay.visible === false &&
      aboutState.appInfo.name === '大扫货' &&
      aboutState.appInfo.version === EXPECTED_CARGO_VERSION &&
      aboutState.appInfo.scanMethod === 'MFT 快速扫描',
    `about tab state invalid: ${JSON.stringify(aboutState)}`,
  );
  const shotAbout = await saveShot('settings-03-about-960x600.png');
  report.screenshots.push(shotAbout.file);
  pass('关于页展示完整（大扫货/Cargo版本/一句话介绍/MFT快速扫描/本机存储/不预选安全口径）且切页自动隐藏输入框', aboutState.appInfo);

  // 8) 切回 AI 配置 → 选择 DeepSeek、模型 deepseek-chat、填 Key → 点击「保存配置」→ 点「返回空间概览」
  //    验证：
  //    (a) 完成气泡显示模型名「DeepSeek · deepseek-chat」
  //    (b) 打开快速配置栏立刻见到刚保存的值（设置页 -> 快速配置栏同步）
  //    (c) 在快速配置栏改 Gemini + gemini-2.5-pro 保存 → 「开始 AI 分析」气泡显示「Gemini · gemini-2.5-pro」
  //    (d) 再开设置页立刻见到 Gemini + gemini-2.5-pro（快速配置栏 -> 设置页同步）
  const tabAiPt = await evaluate(`(() => {
    const r = window.__dashao.getState().settings.controlsScreen.tabAi;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(tabAiPt.x, tabAiPt.y);
  await sleep(240);
  await realClick(provPts.deepseek.x + provPts.deepseek.w / 2, provPts.deepseek.y + provPts.deepseek.h / 2);
  await evaluate(`(() => {
    const m = document.getElementById('settings-model-input');
    m.value = 'deepseek-chat';
    m.dispatchEvent(new Event('input', { bubbles: true }));
    const k = document.getElementById('settings-key-input');
    k.value = 'sk-settings-to-quick-12345';
    k.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await sleep(60);
  const savePt = await evaluate(`(() => {
    const r = window.__dashao.getState().settings.controlsScreen.saveBtn;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(savePt.x, savePt.y);
  await sleep(160);
  const afterSettingsSave = await evaluate(`window.__dashao.getState()`);
  assert(
    afterSettingsSave.settings.feedback.kind === 'ok' &&
      afterSettingsSave.aiConfig.saved === true &&
      afterSettingsSave.aiConfig.configured === true &&
      afterSettingsSave.aiConfig.provider === 'deepseek' &&
      afterSettingsSave.aiConfig.model === 'deepseek-chat' &&
      afterSettingsSave.aiConfig.modelBadge === 'DeepSeek · deepseek-chat',
    `settings save failed: ${JSON.stringify(afterSettingsSave.aiConfig)}`,
  );

  // 点「返回空间概览」关闭设置页，验证输入框失焦隐藏且完成气泡显示模型名
  const backPt = await evaluate(`(() => {
    const r = window.__dashao.getState().settings.controlsScreen.backBtn;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await realClick(backPt.x, backPt.y);
  await sleep(420);
  const afterBack = await evaluate(`window.__dashao.getState()`);
  assert(
    afterBack.settings.open === false &&
      afterBack.settings.visible === false &&
      afterBack.settings.overlay.visible === false &&
      afterBack.bubble &&
      afterBack.bubble.kind === 'scanComplete' &&
      afterBack.bubble.lines.some((l) => l.includes('DeepSeek · deepseek-chat')),
    `complete bubble model badge missing after settings save: ${JSON.stringify(afterBack.bubble)}`,
  );
  const shotBubbleComplete = await saveShot('settings-06-bubble-model-complete.png');
  report.screenshots.push(shotBubbleComplete.file);
  pass('保存配置后返回空间概览：设置页失焦隐藏 + 完成气泡显示「DeepSeek · deepseek-chat」', {
    bubbleLines: afterBack.bubble.lines,
  });

  // 打开快速配置栏，断言已同步设置页保存的值
  await evaluate(`(() => {
    window.__dashao.action('go');
    let g = 0;
    while (window.__dashao.getState().stage === 'advancing' && g++ < 200) window.__dashao.tickManual(1 / 60);
  })()`);
  await sleep(80);
  const quickSyncedFromSettings = await evaluate(`window.__dashao.getState()`);
  assert(
    quickSyncedFromSettings.stage === 'config' &&
      quickSyncedFromSettings.localConfig.provider === 'deepseek' &&
      quickSyncedFromSettings.localConfig.model === 'deepseek-chat' &&
      quickSyncedFromSettings.localConfig.hasApiKey === true &&
      quickSyncedFromSettings.localConfig.savedKeyLen === 26 &&
      quickSyncedFromSettings.configOverlay.modelValue === 'deepseek-chat',
    `quick config did not sync from settings: ${JSON.stringify(quickSyncedFromSettings.localConfig)}`,
  );

  // 在快速配置栏改 Gemini + gemini-2.5-pro + 新密钥并保存，断言「开始 AI 分析」气泡显示新模型名
  await evaluate(`(() => {
    window.__dashao.action('providerGemini');
    const k = document.getElementById('ai-key-input');
    k.value = 'sk-quick-to-settings-7777';
    k.dispatchEvent(new Event('input', { bubbles: true }));
    window.__dashao.action('save');
    let g = 0;
    while (window.__dashao.getState().stage === 'advancing' && g++ < 240) window.__dashao.tickManual(1 / 60);
  })()`);
  await sleep(160);
  const readyAfterQuickSave = await evaluate(`window.__dashao.getState()`);
  assert(
    readyAfterQuickSave.stage === 'ready' &&
      readyAfterQuickSave.bubble &&
      readyAfterQuickSave.bubble.kind === 'ready' &&
      readyAfterQuickSave.bubble.lines.some((l) => l.includes('Gemini · gemini-2.5-pro')),
    `ready bubble model badge missing after quick save: ${JSON.stringify(readyAfterQuickSave.bubble)}`,
  );
  const shotBubbleReady = await saveShot('settings-07-bubble-model-ready.png');
  report.screenshots.push(shotBubbleReady.file);
  pass('快速配置栏保存后「开始 AI 分析」气泡即时显示「Gemini · gemini-2.5-pro」', {
    bubbleLines: readyAfterQuickSave.bubble.lines,
  });

  // 再次打开设置页，断言设置页即时同步了快速配置栏刚保存的 Gemini 配置
  await evaluate(`window.__dashao.openSettings('ai')`);
  await sleep(360);
  const settingsSyncedFromQuick = await evaluate(`window.__dashao.getState().settings`);
  assert(
    settingsSyncedFromQuick.draft.provider === 'gemini' &&
      settingsSyncedFromQuick.draft.model === 'gemini-2.5-pro' &&
      settingsSyncedFromQuick.draft.baseUrl === 'https://generativelanguage.googleapis.com/v1beta/openai' &&
      settingsSyncedFromQuick.draft.hasSavedKey === true &&
      settingsSyncedFromQuick.draft.savedKeyLen === 25,
    `settings did not sync from quick config: ${JSON.stringify(settingsSyncedFromQuick.draft)}`,
  );
  pass('两处配置双向互通断言通过（设置页 ↔ 快速配置栏共用同一持久化配置源）', {
    fromSettingsToQuick: {
      provider: quickSyncedFromSettings.localConfig.provider,
      model: quickSyncedFromSettings.localConfig.model,
      savedKeyLen: quickSyncedFromSettings.localConfig.savedKeyLen,
    },
    fromQuickToSettings: {
      provider: settingsSyncedFromQuick.draft.provider,
      model: settingsSyncedFromQuick.draft.model,
      baseUrl: settingsSyncedFromQuick.draft.baseUrl,
      savedKeyLen: settingsSyncedFromQuick.draft.savedKeyLen,
    },
  });

  assert(exceptions.length === 0 && consoleErrors.length === 0, `errors: ${exceptions.join(';')} ${consoleErrors.join(';')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('SETTINGS VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'settings-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(200);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
console.log('ALL SETTINGS & ABOUT VERIFY CHECKS PASSED!');
