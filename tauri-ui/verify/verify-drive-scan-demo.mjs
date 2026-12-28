// 「切盘扫描新盘符 + 同轮证据就绪落定」Demo 动画原型离线验收脚本（headless Chrome CDP，零外部依赖）：
// - 挂载 tauri-ui/js/demo/，打开 Demo 原型模式（mode='driveScan'），按剧本驱动所有关键状态并断言；
// - 产出关键帧 PNG 证据 + 8 格全流程联系表（contact strip）+ JSON 验收报告到 tauri-ui/verify/。

import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const chromeExe = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';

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
  const p = decodeURIComponent(url.pathname);
  if (p === '/__drive-scan-demo.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end(
      '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>Drive Scan Demo</title></head><body style="margin:0;overflow:hidden;background:#f3f0e8"><div id="root"></div></body></html>',
    );
    return;
  }
  const full = normalize(join(uiRoot, p));
  if (!full.startsWith(uiRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'demo-drivescan-verify-'));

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
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description ?? '').join(' '));
  }
};

const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = ++seq;
    pending.set(id, { resolve: res, reject: rej });
    ws.send(JSON.stringify({ id, method, params }));
  });

async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) {
    throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 1000));
  }
  return r.result.value;
}

function assert(cond, msg) {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
}

const report = {
  generatedAt: new Date().toISOString(),
  ok: false,
  assertions: [],
  screenshots: [],
  scenarios: {},
  exceptions: [],
  consoleErrors: [],
};

function pass(name, detail = '') {
  report.assertions.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
}

async function mountFresh(opts = {}) {
  return evaluate(`(async () => {
    if (window.__demoHandle) {
      window.__demoHandle.dispose();
      window.__demoHandle = null;
    }
    const root = document.getElementById('root');
    root.replaceChildren();
    const mod = await import('/js/demo/scene.js');
    if (document.fonts) await document.fonts.ready;
    window.__demoHandle = mod.default({
      root,
      width: 1280,
      height: 800,
      pixelRatio: 1,
      mode: 'driveScan',
      autoplay: false,
      ...${JSON.stringify(opts)},
    });
    return window.__demoHandle.getState();
  })()`);
}

async function saveFullPng(filename) {
  const b64 = await evaluate(`(() => {
    const c = window.__demoHandle.canvas;
    return c.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '');
  })()`);
  const out = join(verifyDir, filename);
  writeFileSync(out, Buffer.from(b64, 'base64'));
  report.screenshots.push(`verify/${filename}`);
  return out;
}

async function captureThumb(label) {
  const b64 = await evaluate(`(() => {
    const src = window.__demoHandle.canvas;
    const c = document.createElement('canvas');
    c.width = 440;
    c.height = 275;
    c.getContext('2d').drawImage(src, 0, 0, 440, 275);
    return c.toDataURL('image/png').replace(/^data:image\\/png;base64,/, '');
  })()`);
  return { label, b64 };
}

async function renderContactStrip(title, frames, cols, outPath) {
  const dataUrl = await evaluate(`(async () => {
    const frames = ${JSON.stringify(frames.map((f) => ({ label: f.label, src: 'data:image/png;base64,' + f.b64 })))};
    const imgs = await Promise.all(frames.map((f) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res({ label: f.label, im });
      im.onerror = rej;
      im.src = f.src;
    })));
    const tw = 440, th = 275, pad = 14, capH = 26, headH = 38;
    const cols = ${cols};
    const rows = Math.ceil(imgs.length / cols);
    const c = document.createElement('canvas');
    c.width = pad + cols * (tw + pad);
    c.height = headH + pad + rows * (th + capH + pad);
    const ctx = c.getContext('2d');
    ctx.fillStyle = '#ede8dc';
    ctx.fillRect(0, 0, c.width, c.height);
    ctx.fillStyle = '#181817';
    ctx.font = '700 15px "Segoe UI", "Microsoft YaHei UI", sans-serif';
    ctx.fillText(${JSON.stringify(title)}, pad, 25);
    imgs.forEach((item, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      const x = pad + col * (tw + pad);
      const y = headH + pad + row * (th + capH + pad);
      ctx.drawImage(item.im, x, y, tw, th);
      ctx.strokeStyle = 'rgba(24,24,23,0.22)';
      ctx.strokeRect(x + 0.5, y + 0.5, tw - 1, th - 1);
      ctx.fillStyle = '#181817';
      ctx.font = '600 12px "Segoe UI", "Microsoft YaHei UI", sans-serif';
      ctx.fillText(item.label, x + 2, y + th + 17);
    });
    return c.toDataURL('image/png');
  })()`);
  writeFileSync(outPath, Buffer.from(dataUrl.replace(/^data:image\/png;base64,/, ''), 'base64'));
  report.screenshots.push('verify/demo-drivescan-contact-strip.png');
}

const stripFrames = [];

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await send('Page.navigate', { url: `${baseUrl}/__drive-scan-demo.html` });
  await new Promise((r) => setTimeout(r, 200));

  // =========================================================================
  // 场景 1: 启动仅扫系统盘 C: + 容量 100% 后停在「正在整理扫描证据」+ 同轮 evidenceReady 才 morph 落定
  // =========================================================================
  let st = await mountFresh({ autoEvidenceOutcome: 'manual' });
  assert(st.phase === 'startup_splash' && st.activeDrive === 'C', `expected startup_splash on C, got ${st.phase}/${st.activeDrive}`);
  assert(st.telemetry.scanStartCountByDrive.C === 1 && st.telemetry.scanStartCountByDrive.D === 0, 'startup must only scan system drive C');
  assert(st.slots.D.status === 'unscanned', 'D must stay unscanned at startup');

  // 推进到容量 100%（t = 2.20s > t0=2.16s），此时证据尚未就绪 → 必须停在 startup_preparing_evidence，不得 morph
  st = await evaluate(`(() => { window.__demoHandle.advance(2.20, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'startup_preparing_evidence', `expected startup_preparing_evidence at 100%, got ${st.phase}`);
  assert(st.slots.C.capacityComplete === true && st.slots.C.evidenceReady === false, 'capacity complete but evidence not ready yet');

  // 注入错轮 scanId 的 evidence_ready → 必须被拒且继续停在整理态
  const badStartupEv = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: 999, driveKey: 'C' })`);
  st = await evaluate(`window.__demoHandle.getState()`);
  assert(badStartupEv === false && st.phase === 'startup_preparing_evidence' && st.telemetry.staleEventsDropped === 1, 'mismatched scanId must not unlock startup morph');

  await saveFullPng('demo-drivescan-00-startup-evidence.png');
  stripFrames.push(await captureThumb('01 启动 100% 停在「正在整理扫描证据」'));

  // 注入同轮 evidence_ready → 进入 startup_wake → 落定 C: 首页
  const okStartupEv = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: window.__demoHandle.getState().activeScanId, driveKey: 'C' })`);
  assert(okStartupEv === true, 'same-round evidence_ready should unlock startup wake');
  st = await evaluate(`(() => { window.__demoHandle.advance(1.04, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.activeDrive === 'C' && st.slots.C.status === 'complete' && st.slots.C.evidenceReady === true, `expected C idle complete, got ${st.phase}/${st.slots.C.status}`);
  assert(st.pipLabelVisible.title === '切换到 D: 数据盘' && st.pipLabelVisible.sub === '未扫描 · 点击扫描', `unexpected chip copy: ${JSON.stringify(st.pipLabelVisible)}`);
  assert(st.center[0].B === '762' && st.center[0].C.includes('当前 C: 系统盘'), `unexpected C center: ${JSON.stringify(st.center[0])}`);

  report.scenarios.startup = {
    pass: true,
    cScanCount: st.telemetry.scanStartCountByDrive.C,
    dScanCount: st.telemetry.scanStartCountByDrive.D,
    staleStartupEvidenceDropped: st.telemetry.staleEventsDropped,
    homeChip: st.pipLabelVisible,
    homeCenter: st.center[0],
  };
  pass('场景 1：启动只扫系统盘 C: + 100% 停在整理证据 + 同轮 evidenceReady 解锁 morph', report.scenarios.startup);

  // =========================================================================
  // 场景 2: 点左上芯片切盘 C: → D:（飞行 → 落位扫描中 → 容量 100% 整理证据 → 同轮 evidenceReady → 0.38s 变形落定）
  // =========================================================================
  await evaluate(`window.__demoHandle.setAutoEvidenceOutcome('manual')`);
  const pipRect = st.pipRect;
  const clickRes = await evaluate(`window.__demoHandle.clickLogical(${pipRect.x + pipRect.w / 2}, ${pipRect.y + pipRect.h / 2})`);
  assert(clickRes.handled && clickRes.target === 'pip', `pip click failed: ${JSON.stringify(clickRes)}`);

  // 2a: 飞行中段（0.28s 捕获清晰分离双环 3D 轨道 + 0.36s 校验 50% peak yaw ±34°）
  st = await evaluate(`(() => { window.__demoHandle.advance(0.28, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'switching', `expected switching at 0.28s, got ${st.phase}`);
  assert(st.slots.D.status === 'unscanned', 'D must not pretend complete during flight');
  await saveFullPng('demo-drivescan-01-flight.png');
  stripFrames.push(await captureThumb('02 C→D 双环交换飞行中（3D 轨道 + 反号偏航）'));

  st = await evaluate(`(() => { window.__demoHandle.advance(0.08, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'switching', `expected switching at 0.36s, got ${st.phase}`);
  assert(Math.abs(Math.abs(st.poseC.yaw) - 34) < 2.5 && Math.abs(st.poseC.yaw + st.poseD.yaw) < 0.2, `yaw check failed: C=${st.poseC.yaw}, D=${st.poseD.yaw}`);
  const peakYawC = Number(st.poseC.yaw.toFixed(2));
  const peakYawD = Number(st.poseD.yaw.toFixed(2));

  // 2b: 落位后进入新盘扫描中（0.72s 落地 + 1.05s 推进至中段）
  st = await evaluate(`(() => { window.__demoHandle.controller.setPointer(0, 0, false); window.__demoHandle.advance(0.38, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'scanning' && st.activeDrive === 'D', `expected scanning on D after land, got ${st.phase}/${st.activeDrive}`);
  st = await evaluate(`(() => { window.__demoHandle.advance(1.05, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'scanning' && st.activeDrive === 'D', `expected mid-scan on D, got ${st.phase}`);
  assert(st.center[0].C.includes('当前 D: 数据盘') && st.center[0].D.includes('已访问'), `D scanning center missing current drive/visited: ${JSON.stringify(st.center[0])}`);
  assert(!String(st.center[0].B).includes('%'), `no-denominator scan must not fabricate %: ${JSON.stringify(st.center[0])}`);
  assert(st.pipLabelVisible.title === '切换到 C: 系统盘' && st.pipLabelVisible.sub.includes('762 GB'), `chip must show switch target C: ${JSON.stringify(st.pipLabelVisible)}`);
  assert(st.fixedAction && st.fixedAction.label === '停止', `bottom stop button must be active during scan: ${JSON.stringify(st.fixedAction)}`);
  assert(st.bubble && st.bubble.kind === 'rescanRunning' && st.bubble.buttons.length === 0, `expected top-right fixed progress bubble without buttons`);
  const midVisited = st.slots.D.visited;
  assert(midVisited > 500000 && midVisited < 1964800, `mid-scan visited should be progressing, got ${midVisited}`);
  await saveFullPng('demo-drivescan-02-scanning-mid.png');
  stripFrames.push(await captureThumb(`03 D: 落位扫描中（已访问 ${midVisited.toLocaleString()} 项）`));

  // 2c: 容量扫完 → 弧停 100%，进入 preparing_evidence（证据未就绪前绝不落定！）
  st = await evaluate(`(() => { window.__demoHandle.advance(1.15, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'preparing_evidence' && st.activeDrive === 'D', `expected preparing_evidence after capacity complete, got ${st.phase}`);
  assert(st.slots.D.capacityComplete === true && st.slots.D.evidenceReady === false && st.slots.D.hasCachedComplete === false, 'must gate settling on evidenceReady');
  assert(st.center[0].A === '正在整理扫描证据' && st.center[0].C.includes('当前 D: 数据盘'), `unexpected preparing_evidence center: ${JSON.stringify(st.center[0])}`);
  // 注入错轮 scanId 证据 → 必须被拒，不能误落定
  const badDEv = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: window.__demoHandle.getState().activeScanId - 1, driveKey: 'D' })`);
  st = await evaluate(`window.__demoHandle.getState()`);
  assert(badDEv === false && st.phase === 'preparing_evidence', 'stale scanId evidence must be rejected during D preparing_evidence');
  await saveFullPng('demo-drivescan-03-preparing-evidence.png');
  stripFrames.push(await captureThumb('04 D: 容量 100% 停在「正在整理扫描证据」'));

  // 2d: 同轮 evidence_ready 到达 → 进入 0.38s settling（验证中段数字滚动 + 底部停止条收起）→ 落定完整态
  const okDEv = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: window.__demoHandle.getState().activeScanId, driveKey: 'D' })`);
  assert(okDEv === true, 'same-round D evidence_ready should enter settling');
  st = await evaluate(`(() => { window.__demoHandle.advance(0.18, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'settling' && st.fixedAction === null, `expected settling with stop bar hidden at 0.18s, got ${st.phase}`);
  const midSettleGb = parseFloat(st.center[0].B);
  assert(midSettleGb > 900 && midSettleGb < 1124, `expected rolling GB during 0.38s settle, got ${st.center[0].B}`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.26, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.activeDrive === 'D' && st.slots.D.status === 'complete' && st.slots.D.hasCachedComplete === true, `expected D settled complete, got ${st.phase}/${st.slots.D.status}`);
  assert(st.center[0].B === '1124' && st.center[0].C.includes('当前 D: 数据盘 · 5 类'), `unexpected D settled center: ${JSON.stringify(st.center[0])}`);
  await saveFullPng('demo-drivescan-04-settled-d.png');
  stripFrames.push(await captureThumb('05 D: 0.38s 扇区变形落定完整态（1124 GB）'));

  report.scenarios.switchToNewDrive = {
    pass: true,
    flightPeakYawC: peakYawC,
    flightPeakYawD: peakYawD,
    midVisited,
    midSettleGb,
    finalDCenter: st.center[0],
    finalChip: st.pipLabelVisible,
  };
  pass('场景 2：C→D 飞行 → 扫描中 → 100% 整理证据 → 同轮 evidenceReady → 0.38s 变形落定', report.scenarios.switchToNewDrive);

  // =========================================================================
  // 场景 3: 切回已扫完的系统盘 C:（默认假设：命中缓存，只走 0.72s 飞行 + 落定，不重扫）
  // =========================================================================
  const prevCScanCount = st.telemetry.scanStartCountByDrive.C;
  await evaluate(`window.__demoHandle.clickLogical(${pipRect.x + pipRect.w / 2}, ${pipRect.y + pipRect.h / 2})`);
  st = await evaluate(`(() => { window.__demoHandle.controller.setPointer(0, 0, false); window.__demoHandle.advance(0.36, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'switching', 'D->C should fly');
  st = await evaluate(`(() => { window.__demoHandle.advance(0.68, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.activeDrive === 'C', `expected cached C idle immediately after flight, got ${st.phase}/${st.activeDrive}`);
  assert(st.telemetry.scanStartCountByDrive.C === prevCScanCount, 'returning to cached C must NOT rescan');
  assert(st.telemetry.cacheHitSwitchCount === 1, `expected cacheHitSwitchCount=1, got ${st.telemetry.cacheHitSwitchCount}`);
  assert(st.center[0].B === '762' && st.center[0].C.includes('当前 C: 系统盘 · 5 类'), `unexpected C return center: ${JSON.stringify(st.center[0])}`);
  assert(st.pipLabelVisible.title === '切换到 D: 数据盘' && st.pipLabelVisible.sub.includes('1124 GB'), `chip should show cached D: ${JSON.stringify(st.pipLabelVisible)}`);
  assert(st.fixedAction === null, 'cached return must not show stop bar');
  await saveFullPng('demo-drivescan-05-return-cached-c.png');
  stripFrames.push(await captureThumb('06 D→C 切回已扫系统盘（缓存落定，不重扫）'));

  report.scenarios.returnToCachedC = {
    pass: true,
    cScanCountBefore: prevCScanCount,
    cScanCountAfter: st.telemetry.scanStartCountByDrive.C,
    cacheHitSwitchCount: st.telemetry.cacheHitSwitchCount,
    chipAfterReturn: st.pipLabelVisible,
  };
  pass('场景 3：切回已扫完系统盘 C: 命中缓存，只走飞行 + 落定、不重扫', report.scenarios.returnToCachedC);

  // =========================================================================
  // 场景 4: 新盘扫描中点底部「停止」→ 收起底部条 + 停靠气泡「重新扫描」→ 点「重新扫描」恢复
  // =========================================================================
  st = await mountFresh({ autoEvidenceOutcome: 'ready' });
  st = await evaluate(`(() => { window.__demoHandle.advance(3.8, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.activeDrive === 'C', 'fresh boot reached C idle');
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  st = await evaluate(`(() => { window.__demoHandle.advance(1.5, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'scanning' && st.activeDrive === 'D' && st.fixedAction && st.fixedAction.label === '停止', 'D mid-scan with stop button');

  const stopBtn = st.fixedAction.btn;
  const stopClick = await evaluate(`window.__demoHandle.clickLogical(${stopBtn.x + stopBtn.w / 2}, ${stopBtn.y + stopBtn.h / 2})`);
  assert(stopClick.handled && stopClick.target === 'stop', 'stop click must be handled');
  st = await evaluate(`(() => { window.__demoHandle.advance(0.60, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'stopped' && st.fixedAction === null, `expected stopped with stop bar collapsed, got ${st.phase}`);
  assert(st.slots.D.status === 'stopped' && st.slots.D.hasCachedComplete === false, 'stopped D must not adopt partial scan');
  assert(st.center[0].A === '扫描已停止' && st.center[0].B === '--' && st.center[0].C.includes('当前 D: 数据盘 · 未扫完'), `unexpected stopped center: ${JSON.stringify(st.center[0])}`);
  assert(st.bubble && st.bubble.kind === 'rescanStopped' && st.bubble.buttons.some((b) => b.key === 'rescan' && b.label === '重新扫描'), `expected docked rescan bubble: ${JSON.stringify(st.bubble)}`);
  await saveFullPng('demo-drivescan-06-stopped-d.png');
  stripFrames.push(await captureThumb('07 D: 扫描中点停止（收起底条 + 停靠重扫气泡）'));

  // 点停靠气泡「重新扫描」→ 恢复扫描且底部停止条重新出现
  const rescanBtn = st.bubble.buttons.find((b) => b.key === 'rescan').r;
  const rescanClick = await evaluate(`window.__demoHandle.clickLogical(${rescanBtn.x + rescanBtn.w / 2}, ${rescanBtn.y + rescanBtn.h / 2})`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.40, 0.02); return window.__demoHandle.getState(); })()`);
  assert(rescanClick.handled && st.phase === 'scanning' && st.fixedAction && st.fixedAction.label === '停止', 'clicking docked rescan must resume D scan');

  report.scenarios.stopAndRescan = {
    pass: true,
    stopCount: st.telemetry.stopCount,
    rescanCount: st.telemetry.rescanCount,
    resumedPhase: st.phase,
  };
  pass('场景 4：新盘扫描中点停止 → 收起底条 + 停靠「重新扫描」→ 点击恢复扫描', report.scenarios.stopAndRescan);

  // =========================================================================
  // 场景 5: 同轮 evidenceFailed 终态出口（绝不进完整态、回落「补建索引/重新扫描」气泡，点击可恢复）
  // =========================================================================
  st = await mountFresh({ autoEvidenceOutcome: 'ready' });
  st = await evaluate(`(() => { window.__demoHandle.advance(3.8, 0.02); return window.__demoHandle.getState(); })()`);
  await evaluate(`window.__demoHandle.setAutoEvidenceOutcome('failed')`);
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  // 0.72s 飞行 + 2.10s 扫描 + 0.60s 整理证据 + 0.55s 泊位收尾 → 落入 evidence_failed
  st = await evaluate(`(() => { window.__demoHandle.advance(4.1, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'evidence_failed' && st.activeDrive === 'D', `expected evidence_failed on D, got ${st.phase}`);
  assert(st.slots.D.status === 'evidence_failed' && st.slots.D.hasCachedComplete === false && st.slots.D.evidenceReady === false, 'evidenceFailed must never enter complete');
  assert(st.fixedAction === null, 'evidenceFailed must hide stop bar');
  assert(st.center[0].A === '扫描证据未就绪' && st.center[0].B === '--' && st.center[0].C.includes('当前 D: 数据盘'), `unexpected evidenceFailed center: ${JSON.stringify(st.center[0])}`);
  assert(
    st.bubble &&
      st.bubble.kind === 'evidenceFailed' &&
      st.bubble.buttons.some((b) => b.key === 'rebuildIndex' && b.label === '补建索引') &&
      st.bubble.buttons.some((b) => b.key === 'rescan' && b.label === '重新扫描'),
    `expected rebuildIndex/rescan bubble: ${JSON.stringify(st.bubble)}`,
  );
  await saveFullPng('demo-drivescan-07-evidence-failed.png');
  stripFrames.push(await captureThumb('08 D: evidenceFailed 出口（回落补建索引/重扫）'));

  // 切回自动 ready 并点「补建索引」→ 重扫并成功落定 1124 GB
  await evaluate(`window.__demoHandle.setAutoEvidenceOutcome('ready')`);
  const rebuildBtn = st.bubble.buttons.find((b) => b.key === 'rebuildIndex').r;
  await evaluate(`window.__demoHandle.clickLogical(${rebuildBtn.x + rebuildBtn.w / 2}, ${rebuildBtn.y + rebuildBtn.h / 2})`);
  st = await evaluate(`(() => { window.__demoHandle.advance(3.4, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.slots.D.status === 'complete' && st.slots.D.evidenceReady === true && st.center[0].B === '1124', `rebuildIndex recovery failed: ${st.phase}/${st.slots.D.status}`);

  report.scenarios.evidenceFailed = {
    pass: true,
    evidenceFailedCount: st.telemetry.evidenceFailedCount,
    rebuildIndexCount: st.telemetry.rebuildIndexCount,
    recoveredFinalGb: st.center[0].B,
  };
  pass('场景 5：同轮 evidenceFailed 绝不假装就绪，回落补建索引/重扫气泡并可恢复', report.scenarios.evidenceFailed);

  // =========================================================================
  // 场景 6: 规则 C — 扫描/整理中锁切盘（零状态变化）+ 点停止逃生口后可切回 + 旧事件零污染 + 飞行中反点零跳变 + settling 允许切盘
  // =========================================================================
  st = await mountFresh({ autoEvidenceOutcome: 'manual' });
  await evaluate(`(() => { window.__demoHandle.advance(2.2, 0.02); window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: 1, driveKey: 'C' }); window.__demoHandle.advance(1.1, 0.02); })()`);

  // 6a: 飞行中 0.30s 反点切回 C:（零瞬移 + D 保持 unscanned）
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.30, 0.02); return window.__demoHandle.getState(); })()`);
  const beforeRevC = st.poseC;
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  const rightAfterRev = await evaluate(`window.__demoHandle.getState()`);
  const jumpPx = Math.hypot(rightAfterRev.poseC.cx - beforeRevC.cx, rightAfterRev.poseC.cy - beforeRevC.cy);
  assert(jumpPx < 1.0, `mid-flight reverse must not teleport: jumpPx=${jumpPx}`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.85, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'idle' && st.activeDrive === 'C' && st.slots.D.status === 'unscanned' && st.telemetry.scanStartCountByDrive.D === 0, 'mid-flight reverse must return cleanly to C without scanning D');

  // 6b: D: 扫描中（scanning）点左上芯片 → 必须一律无效（phase、activeScanId、visited、switchCount 零变化）
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  st = await evaluate(`(() => { window.__demoHandle.advance(1.30, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'scanning' && st.activeDrive === 'D' && st.canSwitchDrive === false, 'entered D scanning with switch locked');
  const lockedScanId = st.activeScanId;
  const lockedVisited = st.slots.D.visited;
  const lockedSwitchCount = st.telemetry.switchCount;
  const chipRect6 = st.pipRect;
  const blockedScanClick = await evaluate(`window.__demoHandle.clickLogical(${chipRect6.x + chipRect6.w / 2}, ${chipRect6.y + chipRect6.h / 2})`);
  const afterBlockedScan = await evaluate(`window.__demoHandle.getState()`);
  assert(
    blockedScanClick.handled === false &&
      afterBlockedScan.phase === 'scanning' &&
      afterBlockedScan.activeDrive === 'D' &&
      afterBlockedScan.activeScanId === lockedScanId &&
      afterBlockedScan.slots.D.visited === lockedVisited &&
      afterBlockedScan.telemetry.switchCount === lockedSwitchCount &&
      afterBlockedScan.telemetry.blockedSwitchWhileScanningCount === 1,
    `scanning pip click must be a complete no-op: ${JSON.stringify({ blockedScanClick, afterBlockedScan })}`,
  );

  // 6c: 推进到整理证据（preparing_evidence）点左上芯片 → 同样一律无效（零状态变化）
  st = await evaluate(`(() => { window.__demoHandle.advance(1.60, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'preparing_evidence' && st.activeDrive === 'D' && st.canSwitchDrive === false, 'entered D preparing_evidence with switch locked');
  const prepVisited = st.slots.D.visited;
  const blockedPrepClick = await evaluate(`window.__demoHandle.clickLogical(${chipRect6.x + chipRect6.w / 2}, ${chipRect6.y + chipRect6.h / 2})`);
  const afterBlockedPrep = await evaluate(`window.__demoHandle.getState()`);
  assert(
    blockedPrepClick.handled === false &&
      afterBlockedPrep.phase === 'preparing_evidence' &&
      afterBlockedPrep.activeScanId === lockedScanId &&
      afterBlockedPrep.slots.D.visited === prepVisited &&
      afterBlockedPrep.telemetry.switchCount === lockedSwitchCount &&
      afterBlockedPrep.telemetry.blockedSwitchWhileScanningCount === 2,
    `preparing_evidence pip click must be a complete no-op: ${JSON.stringify({ blockedPrepClick, afterBlockedPrep })}`,
  );

  // 6d: 点底部「停止」（逃生口）→ 停下后同一左上芯片可正常飞回 C:，且旧 scanId 迟到事件仍被丢弃
  const stopBtn6 = afterBlockedPrep.fixedAction.btn;
  const stopRes6 = await evaluate(`window.__demoHandle.clickLogical(${stopBtn6.x + stopBtn6.w / 2}, ${stopBtn6.y + stopBtn6.h / 2})`);
  st = await evaluate(`window.__demoHandle.getState()`);
  assert(stopRes6.handled && st.phase === 'stopped' && st.canSwitchDrive === true && st.activeScanId !== lockedScanId, 'stop button unlocks drive switch and invalidates old scanId');

  const switchAfterStop = await evaluate(`window.__demoHandle.clickLogical(${chipRect6.x + chipRect6.w / 2}, ${chipRect6.y + chipRect6.h / 2})`);
  assert(switchAfterStop.handled && switchAfterStop.target === 'pip', 'same chip must switch back to C after stopping');
  const dropMidFlight = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'progress', scanId: ${lockedScanId}, driveKey: 'D', visited: 999999, discoveredGb: 999 })`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.90, 0.02); return window.__demoHandle.getState(); })()`);
  const dropAfterLand = await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: ${lockedScanId}, driveKey: 'D' })`);
  st = await evaluate(`window.__demoHandle.getState()`);
  assert(dropMidFlight === false && dropAfterLand === false, 'stale D events must return false');
  assert(st.phase === 'idle' && st.activeDrive === 'C' && st.center[0].B === '762' && st.slots.D.status === 'stopped' && st.slots.D.hasCachedComplete === false, `stale D events polluted C/D: ${JSON.stringify({ phase: st.phase, active: st.activeDrive, center: st.center[0], slotD: st.slots.D })}`);
  assert(st.telemetry.staleEventsDropped >= 2, `expected staleEventsDropped >= 2, got ${st.telemetry.staleEventsDropped}`);

  // 6e: settling（扫描已完成、仅 0.38s 变形中）允许中途切盘并保留 D 完整缓存
  await evaluate(`window.__demoHandle.triggerSwitch()`);
  st = await evaluate(`(() => { window.__demoHandle.advance(2.90, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'preparing_evidence' && st.activeDrive === 'D', 'D reached preparing_evidence for settling check');
  await evaluate(`window.__demoHandle.deliverEvent({ kind: 'evidence_ready', scanId: window.__demoHandle.getState().activeScanId, driveKey: 'D' })`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.14, 0.02); return window.__demoHandle.getState(); })()`);
  assert(st.phase === 'settling' && st.canSwitchDrive === true, `settling must allow switching, got ${st.phase}/${st.canSwitchDrive}`);
  const switchDuringSettle = await evaluate(`window.__demoHandle.clickLogical(${chipRect6.x + chipRect6.w / 2}, ${chipRect6.y + chipRect6.h / 2})`);
  st = await evaluate(`(() => { window.__demoHandle.advance(0.90, 0.02); return window.__demoHandle.getState(); })()`);
  assert(switchDuringSettle.handled && st.phase === 'idle' && st.activeDrive === 'C' && st.slots.D.status === 'complete' && st.slots.D.hasCachedComplete === true, 'settling switch must return to C while preserving D complete cache');

  report.scenarios.interruptionAndIsolation = {
    pass: true,
    midFlightReverseJumpPx: Number(jumpPx.toFixed(3)),
    reverseSwitchCount: st.telemetry.reverseSwitchCount,
    blockedSwitchWhileScanningCount: st.telemetry.blockedSwitchWhileScanningCount,
    staleDScanId: lockedScanId,
    staleEventsDropped: st.telemetry.staleEventsDropped,
    settlingSwitchPreservedDCache: st.slots.D.hasCachedComplete,
    finalActiveDrive: st.activeDrive,
    finalSlotDStatus: st.slots.D.status,
  };
  pass('场景 6：规则 C 扫描/整理锁切盘 + 停止逃生口切回零污染 + 飞行反点/settling 切盘通过', report.scenarios.interruptionAndIsolation);

  // 渲染 8 格全流程联系表
  await renderContactStrip(
    'Demo Prototype: Drive-Switch New-Drive Scan + Evidence-Ready Gate (swap=0.72s, scan=2.1s, evidenceHold=0.6s, settle=0.38s)',
    stripFrames,
    4,
    join(verifyDir, 'demo-drivescan-contact-strip.png'),
  );
  pass('已生成 8 格全流程联系表与全部关键帧 PNG', { count: stripFrames.length, strip: 'verify/demo-drivescan-contact-strip.png' });

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `Console errors: ${consoleErrors.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'demo-drivescan-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try {
    ws.close();
  } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await new Promise((r) => setTimeout(r, 200));
  try {
    rmSync(profileDir, { recursive: true, force: true });
  } catch {}
}

if (!report.ok) process.exit(1);
console.log('\nALL DRIVE-SCAN DEMO PROTOTYPE CHECKS PASSED.');
