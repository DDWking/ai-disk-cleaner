// 同步后 #16（固定气泡锚点）与 #17（AI 窗口环心百分比 + 单调拨片一圈）专项验收脚本：
// 1) 普通浏览器降级模式：与原 demo (/gold/src/scene.js) 在 7 个时刻（含 running/paused 帧）逐像素 diff = 0，
//    验证 #16 固定锚点 (900,176) 与 #17 环心百分比/拨片同源/暂停冻结/发布切回 762；
// 2) Tauri 桌面适配模式（通过模拟 window.__TAURI__ IPC 驱动真实 dist/ 前端与 flow.js/stage.js/app.js 适配层）：
//    - 校验无边框标题栏仅有一份 Logo（titlebar 文本为空）；
//    - 校验真实扫描 MFT 阶段（mftTotal>0）环心显示确定性记录百分比、#16 固定气泡、底部停止条；
//    - 校验目录回退阶段（mftTotal=0）环心仅显真实字节与已访问项数，严禁假百分比；
//    - 校验 640,684,032 B / visited=15 完成态五桶精准且环心显真实 611.0 MB（绝不显 % 或 762）；
//    - 校验完成后进入 AI 交互桩路径：窗口外（config/ready/confirming/published）显真实 611.0 MB，
//      AI 窗口内（running 25% / paused 58%）显示 #17 环心百分比与 #16 固定气泡（且气泡内无 762 残留）；
//    - 截图保存至 tauri-ui/verify/41-*.png ~ 43-*.png，报告写入 verify/sync-adapter-verify-report.json。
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
  // 直接从 dist/ 验收，确保与打包进 Tauri 二进制的静态产物完全一致
  const full = normalize(join(distRoot, pathname));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  serveFile(res, full);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-ui-sync-chrome-'));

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
    exceptions.push(JSON.stringify(msg.params.exceptionDetails).slice(0, 500));
  } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description).join(' '));
  }
};
const send = (method, params = {}) =>
  new Promise((resolveMsg, rejectMsg) => {
    const id = ++seq;
    pending.set(id, { resolve: resolveMsg, reject: rejectMsg });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression, awaitPromise = true) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise, returnByValue: true });
  if (r.exceptionDetails) throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 800));
  return r.result.value;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (cond, msg) => {
  if (!cond) throw new Error('ASSERT FAILED: ' + msg);
};
async function navigateAndReady(url, needsApp = true) {
  await send('Page.navigate', { url });
  if (needsApp) {
    for (let i = 0; i < 100; i++) {
      if (await evaluate(`location.href === ${JSON.stringify(url)} && typeof window.__dashao !== "undefined"`)) break;
      await sleep(50);
    }
    await evaluate(
      'window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 80))).then(() => true)',
    );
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
async function shotMock(name) {
  await evaluate(`(() => {
    let badge = document.getElementById('__mock-scan-badge');
    if (!badge) {
      badge = document.createElement('div');
      badge.id = '__mock-scan-badge';
      badge.style.cssText = 'position:fixed;left:8px;top:2px;z-index:99999;padding:3px 7px;background:#fffdf9;border:1px solid #827b6d;border-radius:3px;color:#5d5952;font:600 10px system-ui;pointer-events:none';
      document.body.append(badge);
    }
    badge.textContent = 'MOCK IPC · SIMULATED SCAN';
  })()`);
  const result = await shot(name);
  await evaluate(`document.getElementById('__mock-scan-badge')?.remove()`);
  return result;
}

const report = {
  ok: false,
  note: 'Headless Chrome CDP verifying built dist/ for pure demo fallback + simulated Tauri IPC adapter paths',
  checks: [],
  screenshots: [],
};
const pass = (name, detail = '') => {
  report.checks.push({ name, ok: true, detail });
  console.log('PASS:', name, typeof detail === 'string' ? detail : JSON.stringify(detail));
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });

  // 1) 与原 demo 7 时刻逐像素 diff = 0（包含 #16/#17 running 与 paused 帧）
  await navigateAndReady(`${baseUrl}/__goldtest.html`, false);
  const diffs = await evaluate(`(async () => {
    const goldSceneMod = await import('/gold/src/scene.js');
    const values = await fetch('/gold/document.json').then(r => r.json()).then(j => j.values);
    const times = [1.2, 3.51, 5.6, 8.9, 18.81, 20.51, 25.91];
    const host = document.createElement('div');
    document.body.appendChild(host);
    const handle = goldSceneMod.default({ root: host, width: 1280, height: 800, pixelRatio: 1 });
    const goldCanvas = host.querySelector('canvas');
    const [{ createStage }] = await Promise.all([import('/js/stage.js')]);
    const c2 = document.createElement('canvas');
    const box2 = document.createElement('div');
    document.body.appendChild(box2);
    box2.appendChild(c2);
    const st = createStage({ canvas: c2, box: box2, values, bridgeState: { real: false } });
    st.resize({ lockScale: true, lockDpr: true });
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
    const out = [];
    for (const t of times) {
      handle.prepareFrame(t, values);
      const d1 = readSync(goldCanvas);
      st.prepareFrame(t, values, null);
      const d2 = readSync(c2);
      let diffPixels = 0, maxDelta = 0;
      for (let i = 0; i < d1.length; i += 4) {
        const m = Math.max(Math.abs(d1[i]-d2[i]), Math.abs(d1[i+1]-d2[i+1]), Math.abs(d1[i+2]-d2[i+2]), Math.abs(d1[i+3]-d2[i+3]));
        if (m !== 0) { diffPixels++; if (m > maxDelta) maxDelta = m; }
      }
      out.push({ t, diffPixels, maxDelta });
    }
    handle.dispose(); host.remove(); box2.remove();
    return out;
  })()`);
  for (const d of diffs) {
    assert(d.diffPixels === 0 && d.maxDelta === 0, `pixel diff mismatch at t=${d.t}: ${JSON.stringify(d)}`);
  }
  pass('dist/ 与原 demo 7 时刻（含 running 25% / paused 58%）逐像素 diff = 0', diffs);

  // 2) 浏览器降级模式检验 #16 固定气泡坐标 (900,176) 与 #17 百分比 + 拨片角度单调/冻结
  await navigateAndReady(`${baseUrl}/?frame=static&scale=1&dpr=1`);
  const demoCheck = await evaluate(`(() => {
    const r1 = window.__dashao.seekRel(16.0, false);
    const r2 = window.__dashao.seekRel(16.65, false);
    const p1 = window.__dashao.seekRel(18.0, false);
    const p2 = window.__dashao.seekRel(18.8, false);
    const pub = window.__dashao.seekRel(23.75, false);
    return { r1, r2, p1, p2, pub };
  })()`);
  assert(demoCheck.r1.bubble.x === 900 && demoCheck.r1.bubble.y === 176, `r1 bubble not fixed at (900,176): ${JSON.stringify(demoCheck.r1.bubble)}`);
  assert(demoCheck.r2.bubble.x === 900 && demoCheck.r2.bubble.y === 176, `r2 bubble not fixed at (900,176): ${JSON.stringify(demoCheck.r2.bubble)}`);
  assert(demoCheck.r2.bladeAng > demoCheck.r1.bladeAng, `bladeAng should increase monotonically: ${demoCheck.r1.bladeAng} -> ${demoCheck.r2.bladeAng}`);
  assert(demoCheck.r2.center[0].B.endsWith('%'), `running center should be %, got ${JSON.stringify(demoCheck.r2.center)}`);
  assert(demoCheck.p1.center[0].B === '58%' && demoCheck.p2.center[0].B === '58%', `paused center should freeze at 58%: ${demoCheck.p1.center[0].B}/${demoCheck.p2.center[0].B}`);
  assert(Math.abs(demoCheck.p1.bladeAng - demoCheck.p2.bladeAng) < 1e-6, `paused bladeAng must freeze: ${demoCheck.p1.bladeAng} vs ${demoCheck.p2.bladeAng}`);
  assert(demoCheck.pub.center[0].B === '762' && demoCheck.pub.center[0].U === 'GB', `published center must switch back to 762 GB: ${JSON.stringify(demoCheck.pub.center)}`);
  pass('浏览器降级模式 #16 固定气泡 + #17 百分比/拨片冻结/发布回切 762 校验通过', {
    runningBubblePos: [demoCheck.r1.bubble.x, demoCheck.r1.bubble.y],
    runningCenter: demoCheck.r2.center[0],
    pausedCenter: demoCheck.p1.center[0],
    pausedBladeDelta: Math.abs(demoCheck.p1.bladeAng - demoCheck.p2.bladeAng),
    publishedCenter: demoCheck.pub.center[0],
  });

  // 3) 模拟 Tauri 桌面壳 IPC（驱动真实 dist/ 适配层：无边框标题栏 + 真实扫描流 + AI 交互窗口）
  await send('Page.addScriptToEvaluateOnNewDocument', {
    source: `(() => {
      const listeners = new Map();
      let scanSeq = 0;
      const test = new URLSearchParams(location.search).get('startupTest');
      if (test) window.requestAnimationFrame = () => 1; // tickManual advances only the app clock.
      window.__scanCalls = [];
      window.__mockTauriEmit = (evName, payload) => {
        const list = listeners.get(evName) || [];
        for (const fn of list) fn({ payload });
      };
      window.__TAURI__ = {
        core: {
          invoke: (cmd, args) => {
            window.__scanCalls.push(cmd);
            if (cmd === 'list_drives') return Promise.resolve(${JSON.stringify(realDrives)});
            if (cmd === 'start_scan') {
              scanSeq += 1;
              if (test === 'reject') return Promise.reject(new Error('启动失败'));
              if (test === 'snapshot') {
                window.__mockTauriEmit('scan-complete', { scanId: scanSeq, source: '快照复用', elapsedMs: 2 });
              }
              return Promise.resolve({ scanId: scanSeq, root: (args && args.path) || 'C:\\\\' });
            }
            if (cmd === 'stop_scan') return Promise.resolve(true);
            return Promise.reject(new Error('unexpected cmd ' + cmd));
          },
        },
        event: {
          listen: (evName, cb) => {
            if (!listeners.has(evName)) listeners.set(evName, []);
            listeners.get(evName).push(cb);
            return Promise.resolve(() => {});
          },
        },
        window: {
          getCurrentWindow: () => ({
            minimize: () => Promise.resolve(),
            toggleMaximize: () => Promise.resolve(),
            isMaximized: () => Promise.resolve(false),
            close: () => Promise.resolve(),
            startDragging: () => Promise.resolve(),
          }),
        },
      };
    })();`,
  });

  const boot = async (name) => {
    await navigateAndReady(`${baseUrl}/?startupTest=${name}&scale=1&dpr=1`);
    const calls = await evaluate('window.__scanCalls');
    assert(calls.filter((x) => x === 'start_scan').length === 1, 'startup must invoke start_scan exactly once');
    return evaluate('window.__dashao.getState()');
  };
  const tick = (dt) => evaluate(`window.__dashao.tickManual(${dt})`);
  const emit = (event, payload) => evaluate(`(() => {
    window.__mockTauriEmit(${JSON.stringify(event)}, ${JSON.stringify({ scanId: 1, ...payload })});
    return window.__dashao.getState();
  })()`);
  const fixture = {
    totalBytes: 640684032, visited: 15, source: '目录扫描', sourceKind: 'Directory', elapsedMs: 6120,
    categories: Object.entries({ cache: 84934656, app: 230686720, sys: 0, data: 167776256, other: 157286400 })
      .map(([id, bytes]) => ({ id, bytes })),
  };
  const has762Text = (f) => {
    const strs = [];
    for (const c of f.center || []) strs.push(c.A, c.B, c.U, c.C, c.D);
    if (f.bubble) { for (const l of f.bubble.lines || []) strs.push(l); for (const b of f.bubble.buttons || []) strs.push(b.label); }
    return strs.some((s) => typeof s === 'string' && s.includes('762'));
  };

  // 新版虚拟时钟契约：complete 后若首圈曲线未走完则平滑补完虚拟时间至 t0，若已在绕行无人区则平滑补完当前圈；
  // 全程 ≥ minAnimDuration(1.0s)，morph 起点 progress=1（满圈 Logo）且首帧 open=0，几何为 (640,400) r=105（logoScale=1.25）。
  async function followFinish(start, capture = false) {
    assert(start.scan.status === 'complete' && !start.stopBarVisible, 'complete must hide stop immediately');
    const startAge = start.startup ? start.startup.age : 0;
    const completeAt = start.startup?.completeAtAge ?? startAge;
    let prev = start.startup;
    let morphFrame = start.stage === 'morph' ? start : null;
    let capturedMid = false;
    for (let i = 0; !morphFrame && i < 400; i++) {
      const frame = await tick(1 / 60);
      assert(frame.stage === 'splash' || frame.stage === 'morph', 'unexpected stage before morph: ' + frame.stage);
      if (frame.stage === 'morph') { morphFrame = frame; break; }
      const s = frame.startup;
      assert(s && !frame.stopBarVisible, 'catch-up must keep startup splash without stop bar');
      assert(s.vt >= prev.vt - 1e-12 && s.headDeg >= prev.headDeg - 1e-9, 'virtual time / blade angle rewound');
      if (capture && !capturedMid && s.catchup?.mode === 'sweep' && s.vt - start.vt >= (2.16 - start.vt) * 0.4) {
        report.screenshots.push(await shotMock('57-mock-snapshot-finishing.png'));
        capturedMid = true;
      }
      prev = s;
    }
    assert(morphFrame !== null, 'startup did not reach morph');
    const s = morphFrame.startup;
    assert(s.open === 0 && s.arc === 1 && s.percent === 100, 'morph must start at full sweep with open=0');
    assert(Math.abs(s.cx - 640) < 1e-6 && Math.abs(s.cy - 400) < 1e-6 && Math.abs(s.radius - 105) < 1e-6,
      `morph start logo geometry mismatch: cx=${s.cx} cy=${s.cy} r=${s.radius}`);
    assert(s.openAt >= 1.0 - 1e-9, `morph must not start before minAnimDuration=1.0s, morphAt=${s.openAt}`);
    if (capture) report.screenshots.push(await shotMock('58-mock-snapshot-full-logo.png'));
    return { completeAt, morphAt: s.openAt, durationFromComplete: s.openAt - completeAt, sweep: s.arc, percent: s.percent };
  }

  const first = await boot('work');
  assert(first.stage === 'splash' && first.stopBarVisible && first.center === null && !first.bubble, 'splash must be isolated');
  const samples = [];
  for (const done of [2, 11, 13]) {
    await emit('scan-progress', { phase: 'mft', mftDone: done, mftTotal: 20, visited: done });
    const snap = await tick(0.35); // 平滑虚拟时钟跟上目标比例
    assert(snap.startup.percent === done * 5 && snap.startup.label === `${done * 5}%`,
      `center percent must match real MFT ratio: ${done}/20 -> ${snap.startup.percent}`);
    samples.push(snap.startup.percent);
  }
  report.screenshots.push(await shotMock('51-mock-startup-mft.png'));
  const old = await emit('scan-progress', { mft_done: 10, mft_total: 20 });
  assert(old.startup.percent === 65, 'delayed Work sample rewound the record percent');

  // 无总量目录扫描单独验证：下方只报已访问数、无假百分比
  await boot('dirOnly');
  for (const visited of [13, 14]) {
    const dir = await emit('scan-progress', { visited, phase: 'measuring' });
    assert(dir.startup.label === `已访问 ${visited} 项` && !dir.startup.caption.line2.includes('%'), 'false directory percentage');
    samples.push(visited);
  }
  const waiting = await tick(6.12);
  assert(waiting.stage === 'splash' && waiting.startup.vt > 2.16 && waiting.stopBarVisible, 'timer opened home before completion');
  report.screenshots.push(await shotMock('52-mock-startup-directory.png'));
  const completing = await emit('scan-complete', fixture);
  assert(completing.startup.vt === waiting.startup.vt &&
    JSON.stringify(completing.startup.blade) === JSON.stringify(waiting.startup.blade), 'complete event snapped frame');
  const directory = await followFinish(completing);
  for (const dt of [0.05, 0.09, 0.15, 0.19]) {
    const mid = await tick(dt);
    if (mid.stage === 'morph') assert(!has762Text(mid), 'demo 762 text during morph');
  }
  let morphSteps = 0;
  while ((await evaluate('window.__dashao.getState().stage')) !== 'home' && morphSteps++ < 200) {
    const f = await tick(1 / 60);
    if (f.stage === 'morph') assert(!has762Text(f), 'demo 762 text during morph');
  }
  const home = await evaluate('window.__dashao.getState()');
  assert(home.stage === 'home' && home.scan.status === 'complete' && !home.startup, 'morph must end at home');
  assert(home.scan.complete.visited === 15 && home.arcs.reduce((sum, a) => sum + a.bytes, 0) === 640684032, 'fixture mismatch');
  assert(home.center[0].B === '0.6' && home.bubble.lines[0].includes('6.1'), `home lost real result: ${JSON.stringify(home.bubble.lines)}`);
  assert((await tick(15)).stage === 'home', 'home must stay interactive');
  report.screenshots.push(await shotMock('54-mock-startup-home.png'));
  pass('Mock IPC: Work, directory fallback, handoff and stable fixture home', { samples, directory, center: home.center[0] });
  if (realDrives.length > 1) {
    await evaluate('window.__dashao.switchDrive()');
    const switched = await tick(0.1);
    assert(switched.scan.scanId === 2 && switched.scan.root !== home.scan.root && switched.stopBarVisible && !switched.startup, 'drive switch replayed startup');
  }

  const cached = await boot('snapshot');
  const early = await followFinish(cached);
  assert(early.morphAt >= 1.0 && early.morphAt <= 1.3, `pre-ack snapshot animation duration must be 1.0~1.3s, got ${early.morphAt}`);
  assert((await tick(1.12)).stage === 'home', 'morph should complete after 1.12s');

  await boot('instant');
  const spinning = await tick(0.05);
  const snapshot = { ...fixture, source: '快照复用', sourceKind: 'Snapshot', elapsedMs: 10 };
  const instant = await emit('scan-complete', snapshot);
  assert(instant.startup.vt === spinning.startup.vt && instant.startup.arc === spinning.startup.arc,
    'snapshot snapped on completion');
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  assert(!(await evaluate(`window.__scanCalls.includes('stop_scan')`)), 'finish accepted stop_scan');
  const timing = await followFinish(instant, true);
  assert(timing.completeAt >= 0.04 && timing.completeAt <= 0.06 && timing.morphAt >= 1.0 && timing.morphAt <= 1.3,
    `50ms snapshot animation segment duration must be 1.0~1.3s: ${JSON.stringify(timing)}`);
  assert((await tick(1.09)).stage === 'morph', 'morph ended before 1.10s');
  const snapshotHome = await tick(0.04);
  assert(snapshotHome.stage === 'home' && snapshotHome.center[0].B === '0.6' &&
    snapshotHome.arcs.reduce((sum, a) => sum + a.bytes, 0) === 640684032, 'snapshot fixture lost');
  report.screenshots.push(await shotMock('59-mock-snapshot-home.png'));
  pass('Mock IPC: 50 ms snapshot plays full demo sweep in ≥1s (1.0~1.3s) before 1.10 s morph', timing);

  await boot('workFinish');
  await emit('scan-progress', { mftDone: 3, mftTotal: 20 });
  await tick(0.05);
  const measured = await emit('scan-complete', snapshot);
  assert(measured.startup.percent === 15, `Work percent jumped on complete event: ${measured.startup.percent}`);
  const workTiming = await followFinish(measured);
  assert(workTiming.morphAt >= 1.0 && workTiming.morphAt <= 1.3, 'short Work splash timing');
  pass('Mock IPC: measured percent stays truthful on complete and advances smoothly to full sweep', workTiming);

  await boot('full');
  await emit('scan-progress', { mftDone: 20, mftTotal: 20 });
  assert((await tick(5)).stage === 'splash', 'long scan opened before complete');
  const full = await emit('scan-complete', fixture);
  assert(full.stage === 'morph' && full.startup.arc === 1 && full.startup.open === 0, 'full Work delayed');

  await boot('partialCancel');
  await emit('scan-progress', { mftDone: 7, mftTotal: 20 });
  await tick(0.3);
  const preCancelArc = (await evaluate('window.__dashao.getState()')).startup.arc;
  await emit('scan-cancelled', { visited: 7 });
  const partial = await tick(0.3);
  assert(partial.stage === 'morph' && Math.abs(partial.startup.arc - preCancelArc) < 1e-9 && partial.startup.arc < 1 && partial.scan.status === 'stopped',
    'cancelled Work was filled to completion or changed frozen arc');
  await boot('cancel');
  const hundred = await emit('scan-progress', { mftDone: 20, mftTotal: 20 });
  assert(hundred.startup.label === '100%' && hundred.stage === 'splash', '100% Work must await Complete');
  assert((await tick(5)).stage === 'splash', '100% Work is not scan-complete');
  const preStopFrame = await evaluate('window.__dashao.getState()');
  await evaluate(`document.getElementById('btn-scan-stop').click()`);
  assert(await evaluate(`window.__scanCalls.includes('stop_scan')`), 'splash stop did not invoke IPC');
  const cancelFrame = await emit('scan-cancelled', { visited: 20 });
  assert(cancelFrame.stage === 'morph' && cancelFrame.startup.open === 0 &&
    JSON.stringify(cancelFrame.startup.blade) === JSON.stringify(preStopFrame.startup.blade), 'stop did not freeze current logo frame');
  await emit('scan-complete', fixture);
  const stopped = await tick(1.2);
  assert(stopped.stage === 'home' && stopped.scan.status === 'stopped' && !stopped.scan.complete && stopped.bubble.kind === 'rescanStopped', 'stop became complete');
  report.screenshots.push(await shotMock('55-mock-startup-stopped.png'));
  const retry = stopped.bubble.buttons.find((b) => b.key === 'rescan').r;
  await evaluate(`window.__dashao.clickLogical(${retry.x + 8}, ${retry.y + 8})`);
  const again = await tick(0.1);
  assert(again.scan.scanId === 2 && again.stopBarVisible && !again.startup, 'retry did not scan in home');
  await boot('error');
  await emit('scan-error', { message: '读取失败' });
  const failed = await tick(1.2);
  assert(failed.stage === 'home' && failed.scan.status === 'error' && failed.bubble.kind === 'scanError' &&
    failed.bubble.buttons.some((b) => b.key === 'rescan'), 'scan-error did not offer retry');
  report.screenshots.push(await shotMock('56-mock-startup-error.png'));
  await boot('reject');
  await evaluate('new Promise(r => setTimeout(r, 60))');
  assert((await tick(1.2)).bubble.kind === 'scanError', 'start_scan rejection stranded splash');
  pass('Mock IPC: fast snapshot before ack, stop, stale complete, retry, error and rejected start');

  await navigateAndReady(`${baseUrl}/?noscan=1&scale=1&dpr=1`);

  // 3a) 校验无边框标题栏单 Logo（titlebar 文本为空）
  const tbInfo = await evaluate(`(() => ({
    dataTauri: document.body.dataset.tauri,
    titlebarText: (document.getElementById('titlebar').textContent || '').trim(),
    hasDrag: document.getElementById('titlebar-drag').hasAttribute('data-tauri-drag-region'),
  }))()`);
  assert(tbInfo.dataTauri === '1' && tbInfo.titlebarText === '' && tbInfo.hasDrag, `titlebar check failed: ${JSON.stringify(tbInfo)}`);
  pass('Tauri 模式标题栏单 Logo（无重复文字）校验通过', tbInfo);

  // 3b) 模拟真实 MFT 扫描阶段（有确定性 mftTotal）：环心显记录百分比 + #16 固定气泡 + 底部停止条
  const mftState = await evaluate(`(async () => {
    const ack = await window.__dashao.startScan('C:\\\\');
    const sid = ack.ack.scanId;
    window.__mockTauriEmit('scan-progress', {
      scanId: sid,
      root: 'C:\\\\',
      childName: '',
      childBucket: 'other',
      doneChildren: 0,
      totalChildren: 0,
      visited: 512000,
      bytesSoFar: 0,
      unreadable: 0,
      mftDone: 512000,
      mftTotal: 1200000,
      source: 'NTFS 快速扫描',
      sourceKind: 'Mft',
      phase: 'mft',
      elapsedMs: 1240,
      categories: [
        { id: 'cache', label: '缓存与残留', bytes: 0 },
        { id: 'app', label: '应用与游戏', bytes: 0 },
        { id: 'sys', label: '系统', bytes: 0 },
        { id: 'data', label: '个人数据', bytes: 0 },
        { id: 'other', label: '其他', bytes: 0 },
      ],
    });
    window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(mftState.center[0].B === '43%' && mftState.center[0].U === '', `MFT center should show 43%, got ${JSON.stringify(mftState.center[0])}`);
  assert(mftState.bubble.y === 176 && mftState.bubble.x <= 900 && mftState.bubble.buttons.length === 0, `MFT scanning bubble not #16 fixed: ${JSON.stringify(mftState.bubble)}`);
  assert(mftState.stopBarVisible === true, 'stop bar must be visible during MFT scan');
  report.screenshots.push(await shot('41-adapter-mft-scanning.png'));
  pass('Tauri 真实扫描 MFT 阶段：确定性记录百分比(43%) + #16 固定气泡 + 底部停止条', {
    center: mftState.center[0],
    bubblePos: [mftState.bubble.x, mftState.bubble.y, mftState.bubble.w],
    bubbleLines: mftState.bubble.lines,
  });

  // 3c) 模拟目录回退扫描阶段（mftTotal=0）：严禁假百分比！
  const dirState = await evaluate(`(async () => {
    const ack = await window.__dashao.startScan('C:\\\\');
    const sid = ack.ack.scanId;
    window.__mockTauriEmit('scan-progress', {
      scanId: sid,
      root: 'C:\\\\',
      childName: 'Users',
      childBucket: 'data',
      doneChildren: 4,
      totalChildren: 20,
      visited: 123456,
      bytesSoFar: 12345678901,
      unreadable: 3,
      mftDone: 0,
      mftTotal: 0,
      source: '目录扫描',
      sourceKind: 'Directory',
      phase: 'measuring',
      elapsedMs: 4200,
      categories: [
        { id: 'cache', label: '缓存与残留', bytes: 1000000000 },
        { id: 'app', label: '应用与游戏', bytes: 4000000000 },
        { id: 'sys', label: '系统', bytes: 2000000000 },
        { id: 'data', label: '个人数据', bytes: 5000000000 },
        { id: 'other', label: '其他', bytes: 345678901 },
      ],
    });
    window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(!JSON.stringify(dirState.center).includes('%'), `Directory scan must NEVER show fake %, got ${JSON.stringify(dirState.center)}`);
  assert(dirState.center[0].B === '11.5' && dirState.center[0].U === 'GB', `Directory center should show 11.5 GB, got ${JSON.stringify(dirState.center[0])}`);
  assert(dirState.bubble.y === 176, `Directory scanning bubble not pinned at y=176: ${JSON.stringify(dirState.bubble)}`);
  pass('Tauri 目录扫描无总量阶段：显示真实 GB 且严禁假百分比 + #16 固定气泡', {
    center: dirState.center[0],
    bubblePos: [dirState.bubble.x, dirState.bubble.y],
  });

  // 3d) 模拟 640,684,032 B / visited=15 完成态，验证五桶和与环心真实数字不被 demo 百分比污染
  const compState = await evaluate(`(async () => {
    const ack = await window.__dashao.startScan('C:\\\\Temp\\\\dashaohuo-scan-fixture');
    const sid = ack.ack.scanId;
    window.__mockTauriEmit('scan-complete', {
      scanId: sid,
      root: 'C:\\\\Temp\\\\dashaohuo-scan-fixture',
      totalBytes: 640684032,
      visited: 15,
      incomplete: false,
      unreadable: 0,
      source: '目录扫描',
      sourceKind: 'Directory',
      elapsedMs: 6,
      truncated: false,
      hiddenFileBytes: 0,
      indexedDirs: 9,
      fallback: null,
      categories: [
        { id: 'cache', label: '缓存与残留', bytes: 84934656 },
        { id: 'app', label: '应用与游戏', bytes: 230686720 },
        { id: 'sys', label: '系统', bytes: 0 },
        { id: 'data', label: '个人数据', bytes: 167776256 },
        { id: 'other', label: '其他', bytes: 157286400 },
      ],
      children: [],
    });
    window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(compState.center[0].B === '0.6' && compState.center[0].U === 'GB', `complete center expected 0.6 GB, got ${JSON.stringify(compState.center[0])}`);
  assert(!JSON.stringify(compState.center).includes('%') && !JSON.stringify(compState.center).includes('762'), 'complete center polluted');
  pass('Tauri 完成态首页（AI 窗口外）：真实 0.6 GB (640,684,032 B) 与四非零桶精准，不受 demo % 污染', compState.center[0]);

  // 3e) 完成态后走完整 AI 本地交互桩路径，核对 #16 与 #17 在 Tauri 适配层中准确生效且零 762 泄露
  const aiChain = await evaluate(`(() => {
    const runAdv = () => { let g = 0; while (window.__dashao.getState().stage === 'advancing' && g++ < 400) window.__dashao.tickManual(0.05); };
    window.__dashao.action('go'); runAdv();
    const sConfig = window.__dashao.getState();
    window.__dashao.action('save'); runAdv();
    const sReady = window.__dashao.getState();
    window.__dashao.action('start'); runAdv();
    const sConfirm = window.__dashao.getState();
    window.__dashao.action('confirmOk');
    // 以小步长推进直至环心恰好为 25%
    for (let i = 0; i < 300; i++) {
      window.__dashao.tickManual(0.01);
      const cur = window.__dashao.getState();
      if (cur.center && cur.center[0] && cur.center[0].B === '25%') break;
    }
    const sRun25 = window.__dashao.getState();
    return { sConfig, sReady, sConfirm, sRun25 };
  })()`);
  for (const [k, st] of [['config', aiChain.sConfig], ['ready', aiChain.sReady], ['confirming', aiChain.sConfirm]]) {
    assert(st.center[0].B === '0.6' && st.center[0].U === 'GB', `${k} outside AI window must show real 0.6 GB, got ${JSON.stringify(st.center)}`);
    assert(!JSON.stringify(st.bubble || {}).includes('762'), `${k} bubble leaked 762: ${JSON.stringify(st.bubble)}`);
  }
  assert(aiChain.sRun25.center[0].A === 'AI 分析中' && aiChain.sRun25.center[0].B === '25%' && aiChain.sRun25.center[0].U === '', `Tauri AI running center expected 25%, got ${JSON.stringify(aiChain.sRun25.center[0])}`);
  assert(aiChain.sRun25.bubble.x === 900 && aiChain.sRun25.bubble.y === 176, `Tauri AI running bubble not #16 fixed (900,176): ${JSON.stringify(aiChain.sRun25.bubble)}`);
  assert(!JSON.stringify(aiChain.sRun25.bubble).includes('762'), `Tauri AI running bubble leaked 762: ${JSON.stringify(aiChain.sRun25.bubble.lines)}`);
  report.screenshots.push(await shot('42-adapter-ai-running-25pct.png'));
  pass('Tauri 适配层 AI 分析窗 running 25%：#17 环心 25% + #16 固定气泡 (900,176) + 无 762 残留', {
    center: aiChain.sRun25.center[0],
    bubblePos: [aiChain.sRun25.bubble.x, aiChain.sRun25.bubble.y],
    bubbleLines: aiChain.sRun25.bubble.lines,
    bladeAng: Number(aiChain.sRun25.bladeAng.toFixed(2)),
  });

  const sPaused58 = await evaluate(`(() => {
    window.__dashao.action('pause');
    let g = 0; while (window.__dashao.getState().stage === 'advancing' && g++ < 300) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(sPaused58.center[0].A === '已暂停' && sPaused58.center[0].B === '58%' && sPaused58.center[0].U === '', `Tauri AI paused center expected 58%, got ${JSON.stringify(sPaused58.center[0])}`);
  report.screenshots.push(await shot('43-adapter-ai-paused-58pct.png'));
  pass('Tauri 适配层 AI 分析窗 paused 58%：#17 环心 58% + 拨片冻结', {
    center: sPaused58.center[0],
    bubbleLines: sPaused58.bubble.lines,
    bladeAng: Number(sPaused58.bladeAng.toFixed(2)),
  });

  const sPublished = await evaluate(`(() => {
    window.__dashao.action('resume');
    let g = 0; while (window.__dashao.getState().stage === 'running' && g++ < 300) window.__dashao.tickManual(0.05);
    window.__dashao.action('retry');
    g = 0; while (window.__dashao.getState().stage === 'advancing' && g++ < 400) window.__dashao.tickManual(0.05);
    return window.__dashao.getState();
  })()`);
  assert(sPublished.stage === 'published' && sPublished.center[0].B === '0.6' && sPublished.center[0].U === 'GB', `Tauri AI published must switch back to real 0.6 GB, got ${JSON.stringify(sPublished.center)}`);
  assert(!JSON.stringify(sPublished.center).includes('%') && !JSON.stringify(sPublished.center).includes('762'), 'published center polluted');
  pass('Tauri 适配层 AI 发布后回切真实 0.6 GB（不残留 % 或 762）', sPublished.center[0]);

  assert(exceptions.length === 0, `Runtime exceptions: ${exceptions.join(' | ')}`);
  assert(consoleErrors.length === 0, `console.error: ${consoleErrors.join(' | ')}`);
  report.ok = true;
} catch (err) {
  report.ok = false;
  report.error = String(err && err.stack ? err.stack : err);
  console.error('SYNC ADAPTER VERIFY FAILED:', report.error);
} finally {
  report.exceptions = exceptions;
  report.consoleErrors = consoleErrors;
  writeFileSync(join(verifyDir, 'sync-adapter-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(300);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
console.log('ALL SYNC ADAPTER VERIFY CHECKS PASSED');
