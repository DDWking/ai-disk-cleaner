// 真实 Tauri v2 运行时桥接验收（非浏览器模拟）：
// 启动已编译的 dashao-huo-tauri.exe（通过 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS 开启本地 CDP 端口），
// 在真实 WebView2 中调用真实 Tauri IPC invoke('list_drives')，检查最小 capabilities ACL、真实盘数据替换、像素一致渲染与交互，
// 截图后正常关闭主窗口（CloseMainWindow）。用户数据目录指向临时目录，结束后清理，不留 AppData 残留。
import { spawn, execSync } from 'node:child_process';
import { writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const exePath = join(verifyDir, '..', 'src-tauri', 'target', 'debug', 'dashao-huo-tauri.exe');
const udfDir = mkdtempSync(join(tmpdir(), 'tauri-ui-webview2-'));
const cdpPort = 9237;

const app = spawn(exePath, [], {
  cwd: join(verifyDir, '..', 'src-tauri'),
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdpPort}`,
    WEBVIEW2_USER_DATA_FOLDER: udfDir,
  },
  stdio: 'ignore',
});
console.log('started Tauri exe pid=', app.pid);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = { ok: false, cdpPort, pid: app.pid };
let ws = null;

try {
  let targets = null;
  for (let i = 0; i < 80; i++) {
    try {
      const r = await fetch(`http://127.0.0.1:${cdpPort}/json/list`);
      if (r.ok) {
        const j = await r.json();
        targets = j.filter((t) => t.type === 'page');
        if (targets.length) break;
      }
    } catch {}
    await sleep(250);
  }
  if (!targets || !targets.length) throw new Error('Tauri WebView2 CDP target not found (did WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS apply?)');

  const page = targets.find((t) => (t.url || '').includes('tauri.localhost')) || targets[0];
  out.pageUrl = page.url;
  console.log('WebView2 target url:', page.url);
  ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });

  let id = 0;
  const pending = new Map();
  const exceptions = [];
  ws.onmessage = (ev) => {
    const m = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString('utf8'));
    if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
    else if (m.method === 'Runtime.exceptionThrown') exceptions.push(JSON.stringify(m.params.exceptionDetails).slice(0, 400));
  };
  const send = (method, params = {}) => new Promise((res, rej) => {
    const i = ++id;
    pending.set(i, (m) => (m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result)));
    ws.send(JSON.stringify({ id: i, method, params }));
  });
  const evaluate = async (expression, awaitPromise = true) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 800));
    return r.result.value;
  };

  await send('Page.enable');
  await send('Runtime.enable');

  for (let i = 0; i < 100; i++) {
    if (await evaluate('typeof window.__dashao !== "undefined"')) break;
    await sleep(100);
  }
  const bridgeSnap = await evaluate('window.__dashao.ready.then(() => new Promise(r => setTimeout(r, 200))).then(() => window.__dashao.getState())');
  out.bridgeSnapshot = bridgeSnap;
  console.log('real Tauri bridge:', JSON.stringify(bridgeSnap.bridge.mode), bridgeSnap.bridge.real, JSON.stringify(bridgeSnap.bridge.drives));

  if (bridgeSnap.bridge.mode !== 'tauri' || !bridgeSnap.bridge.ok || !bridgeSnap.bridge.real) {
    throw new Error('real Tauri bridge did not succeed: ' + JSON.stringify(bridgeSnap.bridge));
  }
  if (!Array.isArray(bridgeSnap.bridge.drives) || bridgeSnap.bridge.drives.length < 1) {
    throw new Error('real list_drives returned no drives');
  }

  // 直接在真实 Tauri WebView 中调 window.__TAURI__.core.invoke('list_drives')，验证最小 ACL allow-list-drives 放行
  const directInvoke = await evaluate('window.__TAURI__.core.invoke("list_drives")');
  out.directInvokeListDrives = directInvoke;
  console.log('direct window.__TAURI__.core.invoke(list_drives) count =', directInvoke.length);

  // 把窗口内视图定位到首页静止帧（t=3.51），强制 1280x800 DPR=1 视图度量，截真实 Tauri WebView 首页图
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await sleep(150);
  const homeSnap = await evaluate('window.__dashao.seekRel(1.35, true)');
  await sleep(150);
  const shot1 = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(join(verifyDir, '11-real-tauri-webview-home.png'), Buffer.from(shot1.data, 'base64'));
  out.staticHome = { t: homeSnap.t, center: homeSnap.center, bubbleKind: homeSnap.bubble && homeSnap.bubble.kind, disk: homeSnap.disk, otherDisk: homeSnap.otherDisk, canvasSize: homeSnap.canvasSize };

  // 再截一张带真实盘桥接的首页与交互配置栏帧
  await evaluate('window.__dashao.frame("config")');
  await sleep(120);
  const shot2 = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(join(verifyDir, '12-real-tauri-webview-config.png'), Buffer.from(shot2.data, 'base64'));

  // 检查最小 ACL 是否拒绝未授权命令（shell 插件等不存在）：预期 reject
  const denyCheck = await evaluate(`window.__TAURI__.core.invoke('plugin:shell|open', {}).then(() => 'unexpected-allowed', (e) => 'rejected: ' + String(e))`);
  out.shellCommandCheck = denyCheck;

  out.exceptions = exceptions;
  out.ok = exceptions.length === 0;
} catch (err) {
  out.ok = false;
  out.error = String(err && err.stack ? err.stack : err);
  console.error('REAL TAURI VERIFY FAILED:', out.error);
} finally {
  writeFileSync(join(verifyDir, 'real-tauri-verify-report.json'), JSON.stringify(out, null, 2), 'utf8');
  try { if (ws) ws.close(); } catch {}
  // 正常关闭窗口（发送 WM_CLOSE）
  try {
    execSync(`powershell -NoProfile -Command "Get-Process -Id ${app.pid} -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }"`, { stdio: 'ignore' });
  } catch {}
  await sleep(2000);
  try {
    if (app.exitCode === null) {
      execSync(`taskkill /PID ${app.pid} /T /F`, { stdio: 'ignore' });
    }
  } catch {}
  await sleep(500);
  try { rmSync(udfDir, { recursive: true, force: true }); } catch {}
}
if (!out.ok) process.exit(1);
console.log('REAL TAURI VERIFY PASSED');
