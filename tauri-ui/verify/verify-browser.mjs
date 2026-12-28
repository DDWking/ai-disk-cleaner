// 浏览器侧验收脚本（零 npm 依赖，Node 24 原生 fetch/WebSocket + Chrome headless CDP）：
// 1) 通过本地 HTTP 静态服务打开 tauri-ui（原生 ES Modules 在 http://127.0.0.1 下正常加载）；
// 2) 把只读 demo 原目录挂载在 /gold/ 同源路径下，用 demo 原版 scene.js + document.json values 在 4 个时刻做逐像素 diff（1280x800）；
// 3) 验证普通浏览器无 Tauri API 时降级（browser-fallback）无异常、无 console.error；
// 4) 跑通本地交互气泡链：未配置→配置(模拟测试连接/模拟保存)→开始 AI 分析→整盘确认→分析中+底部暂停→暂停继续/取消→失败重试→发布衔接；
// 5) 用真实 Rust list_fixed_drives 输出（drives-real.json）模拟 Tauri invoke('list_drives') 成功路径，验证真实盘数据替换与截图；
// 6) 保存各阶段 PNG 截图到 tauri-ui/verify/。
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const goldRoot = 'D:\\dashaohuo-motion-lab\\minimax-astra-fusion';
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
};

function serveFile(res, full) {
  const st = statSync(full, { throwIfNoEntry: false });
  if (!st || !st.isFile()) {
    res.writeHead(404).end('Not Found');
    return;
  }
  res.writeHead(200, { 'Content-Type': MIME[extname(full).toLowerCase()] || 'application/octet-stream', 'Cache-Control': 'no-store' });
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
  const full = normalize(join(uiRoot, pathname));
  if (!full.startsWith(uiRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((resolveListen) => server.listen(0, '127.0.0.1', resolveListen));
const httpPort = server.address().port;
const baseUrl = `http://127.0.0.1:${httpPort}`;
console.log('static base:', baseUrl);

const profileDir = mkdtempSync(join(tmpdir(), 'tauri-ui-chrome-'));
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
await new Promise((resolveOpen, rejectOpen) => {
  ws.onopen = resolveOpen;
  ws.onerror = rejectOpen;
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
    exceptions.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 500));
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
async function navigateAndReady(url, needsApp = true) {
  await send('Page.navigate', { url });
  if (needsApp) {
    for (let i = 0; i < 100; i++) {
      const ok = await evaluate('typeof window.__dashao !== "undefined"');
      if (ok) break;
      await sleep(50);
    }
    await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
  } else {
    await evaluate('(document.fonts ? document.fonts.ready : Promise.resolve()).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)');
  }
}
async function shot(name) {
  const r = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
  const file = join(verifyDir, name);
  writeFileSync(file, Buffer.from(r.data, 'base64'));
  return file;
}
function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}

const results = { baseUrl, assertions: [], pixelDiff: [], interactiveChain: [], realDriveBridge: null, screenshots: [] };
function pass(name, detail = '') {
  results.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, detail);
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });

  // ---- A. 开场 Logo 扫圈与首页静止帧截图 + 浏览器降级检查
  await navigateAndReady(`${baseUrl}/?frame=splash&scale=1&dpr=1`);
  const sSplash = await evaluate('window.__dashao.seek(1.2, true)');
  assert(sSplash.bubble === null || sSplash.bubble === null, 'splash has no bubble');
  assert(sSplash.bridge.mode === 'browser-fallback' && sSplash.bridge.real === false, 'browser fallback active');
  results.screenshots.push(await shot('01-splash-1.2s.png'));
  pass('开场 Logo 扫圈渲染', `t=${sSplash.t}`);

  await navigateAndReady(`${baseUrl}/?frame=static&scale=1&dpr=1`);
  const sHome = await evaluate('window.__dashao.seekRel(1.35, true)');
  assert(Math.abs(sHome.t - 3.51) < 1e-6, `t=3.51 actual ${sHome.t}`);
  assert(sHome.ovA === 1, `ovA=${sHome.ovA}`);
  assert(sHome.bubble && sHome.bubble.kind === 'unconfigured', `bubble=${JSON.stringify(sHome.bubble)}`);
  assert(sHome.center && sHome.center[0].A === '当前文件夹' && sHome.center[0].B === '762' && sHome.center[0].C.includes('C: 系统盘'), `center=${JSON.stringify(sHome.center)}`);
  assert(sHome.disk.letter === 'C:' && sHome.otherDisk.letter === 'D:', 'demo DISK labels untouched in browser fallback');
  results.screenshots.push(await shot('02-home-static-3.51s.png'));
  pass('首页静止帧渲染 + 普通浏览器静默降级', `center=${JSON.stringify(sHome.center[0])} bubble=${sHome.bubble.kind}`);

  // ---- B. 与 demo 原版 scene.js（只读 /gold/）逐像素 diff
  await navigateAndReady(`${baseUrl}/__goldtest.html`, false);
  const diffs = await evaluate(`(async () => {
    const goldSceneMod = await import('/gold/src/scene.js');
    const doc = await import('/gold/document.json', { with: { type: 'json' } }).catch(() => null);
    const values = doc ? doc.default.values : await fetch('/gold/document.json').then(r => r.json()).then(j => j.values);
    const out = [];
    const times = [1.2, 3.51, 5.6, 8.9, 25.91];
    const host = document.createElement('div');
    document.body.appendChild(host);
    const handle = goldSceneMod.default({ root: host, width: 1280, height: 800, pixelRatio: 1 });
    const goldCanvas = host.querySelector('canvas');
    const gctx = goldCanvas.getContext('2d');
    // 用同源加载我们适配器的 stage 与 flow（不启动 app.js 的 rAF，纯调用 stage.prepareFrame 对比）
    const [{ createStage }, { createFlow }] = await Promise.all([import('/js/stage.js'), import('/js/flow.js')]);
    const c2 = document.createElement('canvas');
    const box2 = document.createElement('div');
    document.body.appendChild(box2);
    box2.appendChild(c2);
    const st = createStage({ canvas: c2, box: box2, values, bridgeState: { real: false } });
    st.resize({ lockScale: true, lockDpr: true });
    const ctx2 = c2.getContext('2d');
    const diffArr = (d1, d2) => {
      let diffPixels = 0, maxDelta = 0;
      for (let i = 0; i < d1.length; i += 4) {
        const dr = Math.abs(d1[i] - d2[i]);
        const dg = Math.abs(d1[i+1] - d2[i+1]);
        const db = Math.abs(d1[i+2] - d2[i+2]);
        const da = Math.abs(d1[i+3] - d2[i+3]);
        const m = Math.max(dr, dg, db, da);
        if (m !== 0) { diffPixels++; if (m > maxDelta) maxDelta = m; }
      }
      return { diffPixels, maxDelta };
    };
    // GPU 加速 Canvas 直接 getImageData 在紧循环里可能读到未刷新的异步表面；先 drawImage 到 CPU willReadFrequently 画布同步再读
    const rc = document.createElement('canvas');
    rc.width = 1280; rc.height = 800;
    const rctx = rc.getContext('2d', { willReadFrequently: true });
    const readSync = (src) => {
      rctx.setTransform(1, 0, 0, 1, 0, 0);
      rctx.globalAlpha = 1;
      rctx.clearRect(0, 0, 1280, 800);
      rctx.drawImage(src, 0, 0, 1280, 800);
      return new Uint8ClampedArray(rctx.getImageData(0, 0, 1280, 800).data);
    };
    void gctx; void ctx2;
    for (const t of times) {
      handle.prepareFrame(t, values);
      const d1 = readSync(goldCanvas);
      handle.prepareFrame(t, values);
      const d1b = readSync(goldCanvas);
      st.prepareFrame(t, values, null);
      const d2 = readSync(c2);
      const ctrl = diffArr(d1, d1b);
      const cross = diffArr(d1, d2);
      out.push({ t, diffPixels: cross.diffPixels, maxDelta: cross.maxDelta, controlDiffPixels: ctrl.diffPixels, controlMaxDelta: ctrl.maxDelta });
    }
    handle.dispose();
    host.remove();
    box2.remove();
    return out;
  })()`);
  results.pixelDiff = diffs;
  for (const d of diffs) {
    console.log(`pixel diff t=${d.t}: cross diffPixels=${d.diffPixels} maxDelta=${d.maxDelta} | same-scene control diffPixels=${d.controlDiffPixels} maxDelta=${d.controlMaxDelta}`);
    assert(d.diffPixels === 0 && d.maxDelta === 0, `pixel diff not 0 at t=${d.t}: ${JSON.stringify(d)}`);
  }
  pass('与 demo 原版 scene.js 五时刻逐像素 diff = 0（CPU 软件栅格）', JSON.stringify(diffs.map(({ t, diffPixels }) => ({ t, diffPixels }))));

  // ---- C. 本地交互气泡链验收
  await navigateAndReady(`${baseUrl}/?frame=home&scale=1&dpr=1`);
  // 模拟点击气泡「去配置」按钮（走真实 handleClick 命中矩形）
  let st1 = await evaluate(`(() => {
    const s = window.__dashao.getState();
    const btn = s.bubble.buttons.find(b => b.key === 'go');
    window.__dashao.clickLogical(btn.r.x + btn.r.w/2, btn.r.y + btn.r.h/2);
    let guard = 0;
    while (window.__dashao.getState().stage === 'advancing' && guard++ < 200) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(st1.stage === 'config', `expected config stage, got ${st1.stage}`);
  results.interactiveChain.push({ step: 'go -> config', stage: st1.stage, ai: st1.ai });

  // 点「测试连接」（本地桩）+ 键盘输入密钥（本地桩）
  st1 = await evaluate(`(async () => {
    window.__dashao.action('keyField');
    for (const ch of ['s', 'k', '-', '1']) window.dispatchEvent(new KeyboardEvent('keydown', { key: ch }));
    window.__dashao.tickManual(0); // 立即同步重绘一帧，避免读上一帧 lastFrame
    const keyLenNow = window.__dashao.getState().ai.keyLen;
    window.__dashao.action('test');
    window.__dashao.tickManual(0);
    const testingNow = window.__dashao.getState().ai.test;
    await new Promise(r => setTimeout(r, 650));
    window.__dashao.tickManual(0);
    const testedNow = window.__dashao.getState().ai.test;
    return { keyLenNow, testingNow, testedNow, state: window.__dashao.getState() };
  })()`);
  assert(st1.testingNow === '测试中…' && st1.testedNow === '连接成功', `local test stub status ${st1.testingNow}/${st1.testedNow}`);
  assert(st1.keyLenNow === 4 && st1.state.ai.keyLen === 4, `keyLen should be 4 got ${st1.keyLenNow}`);
  results.screenshots.push(await shot('03-config-local-stub.png'));
  pass('配置栏本地模拟测试连接与密钥输入（试水桩）', `test=${st1.testedNow}, keyLen=${st1.state.ai.keyLen}`);

  const runUntilIdle = `let guard = 0; while (window.__dashao.getState().stage === 'advancing' && guard++ < 400) window.__dashao.tickManual(0.05);`;
  st1 = await evaluate(`(() => {
    window.__dashao.action('save');
    ${runUntilIdle}
    return window.__dashao.getState();
  })()`);
  assert(st1.stage === 'ready' && st1.bubble && st1.bubble.kind === 'ready', `expected ready bubble got ${JSON.stringify(st1.bubble)}`);
  results.screenshots.push(await shot('04-ready-start-bubble.png'));
  pass('保存并启用（本地桩）→ 拨片收回 → 「开始 AI 分析」气泡');

  st1 = await evaluate(`(() => {
    window.__dashao.action('start');
    ${runUntilIdle}
    return window.__dashao.getState();
  })()`);
  assert(st1.bubble && st1.bubble.kind === 'confirming', `expected confirming got ${st1.bubble && st1.bubble.kind}`);
  assert(st1.bubble.buttons.some((b) => b.key === 'confirmOk') && st1.bubble.buttons.some((b) => b.key === 'cancelConfirm'), 'confirm buttons present');
  results.screenshots.push(await shot('05-confirming-disk-bubble.png'));
  pass('「开始 AI 分析」→ 整盘确认气泡');

  st1 = await evaluate(`(() => {
    window.__dashao.action('confirmOk');
    for (let i = 0; i < 24; i++) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(st1.bubble && st1.bubble.kind === 'running' && st1.fixedAction && st1.fixedAction.label === '暂停', `running state=${st1.bubble && st1.bubble.kind} fixed=${JSON.stringify(st1.fixedAction)}`);
  results.screenshots.push(await shot('06-running-fixed-pause.png'));
  pass('确认整盘 → 拨片绕扇区分析中 + 进度气泡 + 底部固定「暂停」', `progress=${st1.ai.progress.toFixed(3)}`);

  st1 = await evaluate(`(() => {
    const fa = window.__dashao.getState().fixedAction;
    window.__dashao.clickLogical(fa.btn.x + fa.btn.w/2, fa.btn.y + fa.btn.h/2);
    let guard = 0;
    while (window.__dashao.getState().stage === 'advancing' && guard++ < 200) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(st1.bubble && st1.bubble.kind === 'paused', `expected paused got ${st1.bubble && st1.bubble.kind}`);
  assert(st1.bubble.buttons.some((b) => b.key === 'resume') && st1.bubble.buttons.some((b) => b.key === 'cancel'), 'resume/cancel buttons');
  results.screenshots.push(await shot('07-paused-resume-cancel.png'));
  pass('点击底部固定「暂停」→ 暂停气泡（继续/取消）');

  st1 = await evaluate(`(() => {
    window.__dashao.action('resume');
    let guard = 0;
    while (window.__dashao.getState().stage === 'running' && guard++ < 300) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(st1.bubble && st1.bubble.kind === 'incomplete', `expected incomplete got ${st1.bubble && st1.bubble.kind}`);
  assert(st1.bubble.buttons.some((b) => b.key === 'retry' && !b.disabled), 'retry button enabled');
  results.screenshots.push(await shot('08-incomplete-retry.png'));
  pass('暂停「继续」→ 跑到失败 → 失败重试气泡');

  st1 = await evaluate(`(() => {
    window.__dashao.action('retry');
    ${runUntilIdle}
    return window.__dashao.getState();
  })()`);
  assert(st1.bubble && st1.bubble.kind === 'published' && st1.stage === 'published', `expected published got ${st1.bubble && st1.bubble.kind}`);
  results.screenshots.push(await shot('09-published-suggestion.png'));
  pass('「重试失败项」→ 发布衔接建议卡');

  // 暂停「取消」路径回归
  const cancelState = await evaluate(`(() => {
    window.__dashao.frame('paused');
    window.__dashao.action('cancel');
    return window.__dashao.getState();
  })()`);
  assert(cancelState.bubble && cancelState.bubble.kind === 'ready', 'paused cancel -> ready bubble');
  pass('暂停气泡「取消」→ 回到「开始 AI 分析」气泡');

  // ---- D. 模拟 Tauri invoke 返回真实 Rust list_drives 数据，验证前端真实盘数据替换
  await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `window.__TAURI_INTERNALS__ = { invoke: (cmd, args) => cmd === 'list_drives' ? Promise.resolve(${JSON.stringify(realDrives)}) : Promise.reject(new Error('unexpected cmd ' + cmd)) };`,
  });
  await navigateAndReady(`${baseUrl}/?frame=static&scale=1&dpr=1`);
  const sBridge = await evaluate('window.__dashao.getState()');
  assert(sBridge.bridge.mode === 'tauri' && sBridge.bridge.real === true, `bridge mode ${sBridge.bridge.mode}`);
  assert(sBridge.disk.letter === realDrives[0].letter && sBridge.disk.name === realDrives[0].label, `DISK=${JSON.stringify(sBridge.disk)}`);
  assert(sBridge.otherDisk.letter === realDrives[1].letter && sBridge.otherDisk.name === realDrives[1].label, `OTHER_DISK=${JSON.stringify(sBridge.otherDisk)}`);
  assert(sBridge.center[0].C.includes(`${realDrives[0].letter} ${realDrives[0].label}`), `center sub=${sBridge.center[0].C}`);
  results.realDriveBridge = { mockInvokeSource: 'real Rust list_fixed_drives() stdout (verify/drives-real.json)', snapshot: sBridge };
  results.screenshots.push(await shot('10-real-drives-bridge.png'));
  pass('真实 list_drives 数据接入（模拟 invoke 通道喂入真实 Rust 输出）', `centerSub=${sBridge.center[0].C}, other=${sBridge.otherDisk.letter} ${sBridge.otherDisk.name}, primary=${sBridge.disk.letter} ${sBridge.disk.name}`);

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  pass('全程零未捕获异常、零 console.error');

  results.ok = true;
} catch (err) {
  results.ok = false;
  results.error = String(err && err.stack ? err.stack : err);
  console.error('VERIFY FAILED:', results.error);
} finally {
  results.exceptions = exceptions;
  results.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'browser-verify-report.json'), JSON.stringify(results, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(300);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!results.ok) process.exit(1);
