// 离线证据双门槛落定 + 只读状态回读兜底验收脚本（Headless Chrome CDP against dist/）
// 覆盖全部 6 个必测场景 + 额外轮询边界校验：
// ① 容量完成但无 scan-enhanced → 进入 preparing 等待，绝不落定；
// ② scan-enhanced 丢失但只读回读 get_scan_evidence_status 返回 ready → 自动恢复落定并停止轮询；
// ③ 错轮 scanId / 错 root 的 scan-enhanced 与回读均不解锁，同轮到达才解锁；
// ④ 回读 failed（含 truncated 原因分类）→ 失败态退出动画进首页，不卡死且后续状态可读 failed 标志；
// ⑤ 等待超时（约 9s）→ 失败态退出动画进首页，原因标记 timeout，停止轮询；
// ⑥ stopped / error 出口不受门禁影响，仍立即退出且不触发证据轮询；
// ⑦ 浏览器降级 / 切回 demo 模式后零轮询且轮询绝不触发 start_scan。
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, extname, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const realDrives = JSON.parse(readFileSync(join(verifyDir, 'drives-real.json'), 'utf8'));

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
  elapsedMs: 120,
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
const profileDir = mkdtempSync(join(tmpdir(), 'tauri-evidence-gate-'));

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

let mockScriptId = null;
let rafGateScriptId = null;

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

async function installTauriMockScript() {
  await clearMockScript();
  const src = `(() => {
    const listeners = new Map();
    let scanSeq = 0;
    const state = {
      drives: ${JSON.stringify(realDrives)},
      startCalls: 0,
      stopCalls: 0,
      evidenceCalls: [],
      evidenceQueue: [],
      defaultEvidence: { scanId: 1, generation: 1, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null },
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
      setEvidenceDefault: (obj) => { state.defaultEvidence = obj; },
      enqueueEvidence: (...items) => { state.evidenceQueue.push(...items); },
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
          if (cmd === 'start_scan') {
            scanSeq += 1;
            state.startCalls += 1;
            return { scanId: scanSeq, root: args.path || 'C:\\\\' };
          }
          if (cmd === 'stop_scan') {
            state.stopCalls += 1;
            return true;
          }
          if (cmd === 'get_scan_evidence_status') {
            state.evidenceCalls.push({ scanId: args.scanId, t: performance.now() });
            if (state.evidenceQueue.length > 0) return state.evidenceQueue.shift();
            return state.defaultEvidence;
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

async function navigateAndReady(url) {
  await send('Page.navigate', { url });
  for (let i = 0; i < 100; i++) {
    const ok = await evaluate('typeof window.__dashao !== "undefined"');
    if (ok) break;
    await sleep(40);
  }
  await evaluate('window.__dashao.ready.then(() => document.fonts ? document.fonts.ready : true).then(() => new Promise(r => setTimeout(r, 40))).then(() => true)');
}

async function bootTauriSplash() {
  await installTauriMockScript();
  await navigateAndReady(`${baseUrl}/`);
  await evaluate('window.__setRafPaused(true)');
  return await evaluate('window.__dashao.getState()');
}

async function tickSteps(steps, dt = 0.1) {
  return await evaluate(`(() => {
    let st = null;
    for (let i = 0; i < ${steps}; i++) st = window.__dashao.tickManual(${dt});
    return st;
  })()`);
}

const report = {
  ok: false,
  source: 'Headless Chrome CDP against dist/ with mock window.__TAURI__',
  checks: [],
};

function pass(name, detail = {}) {
  report.checks.push({ name, ok: true, detail });
  console.log('PASS:', name, JSON.stringify(detail));
}

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: 960, height: 600, deviceScaleFactor: 1, mobile: false });
  await installRafGate();

  // =========================================================================
  // ① 容量完成但无 enhanced → 进入 preparing 等待，绝不落定
  // =========================================================================
  await bootTauriSplash();
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  const s1 = await tickSteps(20, 0.1); // age ≈ 2.05s > minAnimDuration & catchup
  const calls1 = await evaluate('({ startCalls: window.__mockTauri.state.startCalls, evidenceCalls: window.__mockTauri.state.evidenceCalls.length })');
  assert(s1.stage === 'splash' && s1.startupStage === 'splash', `expected splash while evidence pending, got ${s1.stage}/${s1.startupStage}`);
  assert(s1.startup && s1.startup.phase === 'preparing', `expected preparing phase, got ${JSON.stringify(s1.startup)}`);
  assert(s1.startup.evidenceGate === 'preparing', `expected evidenceGate=preparing, got ${s1.startup.evidenceGate}`);
  assert(s1.startup.caption && s1.startup.caption.line1 === '正在整理扫描证据', `expected preparing caption, got ${JSON.stringify(s1.startup.caption)}`);
  assert(s1.scan.status === 'complete' && s1.scan.evidence.status === 'pending' && !s1.scan.evidenceReady, `unexpected scan evidence: ${JSON.stringify(s1.scan.evidence)}`);
  assert(s1.evidencePolling.active === true, `polling should be active while waiting: ${JSON.stringify(s1.evidencePolling)}`);
  assert(calls1.startCalls === 1, `polling must never re-trigger start_scan: ${JSON.stringify(calls1)}`);
  pass('① 容量完成但无 scan-enhanced → 进入 preparing 且绝不落定', {
    stage: s1.stage,
    phase: s1.startup.phase,
    caption: s1.startup.caption.line1,
    pollingActive: s1.evidencePolling.active,
  });

  // =========================================================================
  // ② enhanced 丢失但只读回读 ready → 自动恢复落定并停止轮询
  // =========================================================================
  await bootTauriSplash();
  await evaluate(`window.__mockTauri.enqueueEvidence(
    { scanId: 1, generation: 1, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null },
    { scanId: 1, generation: 1, root: 'C:\\\\', status: 'ready', evidenceReady: true, reason: null },
  )`);
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  const s2Wait = await tickSteps(15, 0.1); // age ≈ 1.55s -> preparing
  assert(s2Wait.stage === 'splash' && s2Wait.startup.phase === 'preparing', `should hold in preparing before readback ready`);
  // 等待真实的 600ms 轮询器跑两轮（第 1 轮 pending，第 2 轮 ready）
  let s2Ready = null;
  for (let i = 0; i < 40; i++) {
    await sleep(100);
    s2Ready = await evaluate('window.__dashao.getState()');
    if (s2Ready.scan.evidence.status === 'ready') break;
  }
  assert(s2Ready && s2Ready.scan.evidence.status === 'ready' && s2Ready.scan.evidence.source === 'readback', `expected readback ready: ${JSON.stringify(s2Ready?.scan?.evidence)}`);
  assert(s2Ready.evidencePolling.active === false, `polling must stop immediately after ready`);
  // 棒2：同轮 ready 后经短 catchup 补满 90–99%→100% 再同帧进入 morph
  let s2Recovered = s2Ready;
  for (let i = 0; i < 30 && s2Recovered.stage !== 'morph'; i++) {
    s2Recovered = await tickSteps(1, 0.05);
  }
  assert(s2Recovered && s2Recovered.stage === 'morph', `readback ready must unlock morph after catchup, got ${JSON.stringify(s2Recovered?.stage)} / ${JSON.stringify(s2Recovered?.startup)}`);
  assert(s2Recovered.startup.arc === 1 && s2Recovered.startup.percent === 100, `ready catchup must hit 100% on morph entry: ${JSON.stringify(s2Recovered.startup)}`);
  const s2Home = await tickSteps(15, 0.1); // finish 1.10s morph -> home
  assert(s2Home.stage === 'home' && s2Home.startup === null && s2Home.scan.evidenceReady === true, `must land on home with evidenceReady=true`);
  const pollCountAfterReady = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  await sleep(900);
  const pollCountLater = await evaluate('({ count: window.__mockTauri.state.evidenceCalls.length, startCalls: window.__mockTauri.state.startCalls })');
  assert(pollCountLater.count === pollCountAfterReady, `polling must stay stopped after ready: ${pollCountAfterReady} -> ${pollCountLater.count}`);
  assert(pollCountLater.startCalls === 1, `start_scan must remain 1, got ${pollCountLater.startCalls}`);
  pass('② scan-enhanced 丢失但只读回读 ready → 补满 100% 落定并停止轮询', {
    pollCalls: pollCountLater.count,
    evidence: s2Home.scan.evidence,
  });

  // =========================================================================
  // ③ 错轮 scanId / 错 root 的 enhanced 与回读均不解锁，同轮到达才解锁
  // =========================================================================
  await bootTauriSplash();
  await evaluate(`window.__mockTauri.setEvidenceDefault({ scanId: 99, generation: 9, root: 'C:\\\\', status: 'ready', evidenceReady: true, reason: null })`);
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await tickSteps(15, 0.1);
  // 错 scanId enhanced
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 2, generation: 2, root: 'C:\\\\', evidenceReady: true })`);
  // 错 root enhanced
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 1, root: 'D:\\\\', evidenceReady: true })`);
  // 等至少 1 次错 scanId 回读（返回 scanId: 99 ready）
  await sleep(800);
  const s3StillLocked = await evaluate('window.__dashao.getState()');
  const s3Polls = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s3Polls >= 1, `expected at least 1 readback call, got ${s3Polls}`);
  assert(s3StillLocked.stage === 'splash' && s3StillLocked.startup.phase === 'preparing', `stale scanId/root must NEVER unlock: ${JSON.stringify(s3StillLocked.stage)} / ${JSON.stringify(s3StillLocked.scan.evidence)}`);
  assert(s3StillLocked.scan.evidence.status === 'pending', `evidence must remain pending after stale updates`);
  // 发送同轮匹配 scan-enhanced → 进入短补满 catchup 后解锁进 morph
  await evaluate(`window.__mockTauri.emit('scan-enhanced', { scanId: 1, generation: 2, root: 'C:\\\\', evidenceReady: true })`);
  let s3Unlocked = await evaluate('window.__dashao.getState()');
  for (let i = 0; i < 30 && s3Unlocked.stage !== 'morph'; i++) {
    s3Unlocked = await tickSteps(1, 0.05);
  }
  assert(s3Unlocked.stage === 'morph' && s3Unlocked.scan.evidence.status === 'ready' && s3Unlocked.scan.evidence.generation === 2, `matching round must unlock morph`);
  pass('③ 错轮 scanId/错 root 的 enhanced 与回读不解锁，同轮匹配后补满解锁', {
    stalePollsObserved: s3Polls,
    unlockedStage: s3Unlocked.stage,
    generation: s3Unlocked.scan.evidence.generation,
  });

  // =========================================================================
  // ④ 回读 failed → 失败态退出动画进首页，不卡死且后续状态可读 failed 标志
  // =========================================================================
  await bootTauriSplash();
  await evaluate(`window.__mockTauri.setEvidenceDefault({ scanId: 1, generation: 1, root: 'C:\\\\', status: 'failed', evidenceReady: false, reason: 'truncated' })`);
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  await tickSteps(15, 0.1);
  let s4Morph = null;
  for (let i = 0; i < 30; i++) {
    await sleep(100);
    s4Morph = await evaluate('window.__dashao.getState()');
    if (s4Morph.stage === 'morph') break;
  }
  assert(s4Morph && s4Morph.stage === 'morph', `readback failed must exit preparing via morph`);
  assert(s4Morph.startup.exitIsPartial === true && s4Morph.startup.evidenceGate === 'failed' && s4Morph.startup.evidenceReason === 'truncated', `expected failed partial exit: ${JSON.stringify(s4Morph.startup)}`);
  assert(s4Morph.evidencePolling.active === false, `polling must stop on failed`);
  const s4Home = await tickSteps(15, 0.1);
  assert(s4Home.stage === 'home' && s4Home.startup === null, `must finish morph into home`);
  assert(s4Home.scan.evidence.status === 'failed' && s4Home.scan.evidence.reason === 'truncated' && s4Home.scan.evidenceFailed === true && s4Home.scan.evidenceReady === false, `home must expose failed evidence state: ${JSON.stringify(s4Home.scan.evidence)}`);
  const s4PollBefore = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  await sleep(800);
  const s4PollAfter = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s4PollAfter === s4PollBefore, `polling must not continue after failed: ${s4PollBefore} -> ${s4PollAfter}`);
  pass('④ 回读 failed(truncated) → 失败态退出动画进首页且停止轮询', {
    evidence: s4Home.scan.evidence,
    pollCalls: s4PollAfter,
  });

  // =========================================================================
  // ⑤ 等待超时（约 9 秒）→ 首轮自动补扫一次，补扫再超时则失败态退出动画进首页并停止轮询
  // =========================================================================
  await bootTauriSplash();
  await evaluate(`window.__mockTauri.setEvidenceDefault({ scanId: 1, generation: 1, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null })`);
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  // 推到等待 8.5s（< 9.0s）：仍应处于 preparing，不得提前退出
  const s5BeforeTimeout = await tickSteps(17, 0.5); // +8.5s
  assert(s5BeforeTimeout.stage === 'splash' && s5BeforeTimeout.startup.phase === 'preparing', `must still wait at 8.5s: ${JSON.stringify(s5BeforeTimeout.startup)}`);
  // 再推 1.0s（总等待 9.5s >= 9.0s）：棒2 决策5 修订版——首轮超时触发自动补扫一次（scanId=2）
  const s5AutoRebuild = await tickSteps(2, 0.5);
  await sleep(60);
  const s5RebuildState = await evaluate('window.__dashao.getState()');
  assert(s5AutoRebuild.stage === 'splash' && s5RebuildState.scan.autoRebuild.attempted === true && s5RebuildState.scan.autoRebuild.count === 1, `first timeout must trigger auto-rebuild once: ${JSON.stringify(s5RebuildState.scan.autoRebuild)}`);
  // 第 2 轮补扫完成但证据再次持续 pending → 9s 后不再循环，直接失败态退出进只读终态
  await evaluate(`window.__mockTauri.setEvidenceDefault({ scanId: 2, generation: 2, root: 'C:\\\\', status: 'pending', evidenceReady: false, reason: null })`);
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify({ ...FIXTURE, scanId: 2 })})`);
  await tickSteps(17, 0.5); // +8.5s
  const s5TimedOut = await tickSteps(2, 0.5); // +9.5s >= 9.0s -> terminal exit
  assert(s5TimedOut.stage === 'morph', `second timeout must trigger morph exit, got ${s5TimedOut.stage}`);
  assert(s5TimedOut.startup.exitIsPartial === true && s5TimedOut.startup.evidenceTimedOut === true && s5TimedOut.startup.evidenceReason === 'timeout', `expected timeout metadata: ${JSON.stringify(s5TimedOut.startup)}`);
  assert(s5TimedOut.evidencePolling.active === false, `polling must stop immediately on timeout`);
  const s5Home = await tickSteps(15, 0.1);
  assert(s5Home.stage === 'home' && s5Home.startup === null, `timeout morph must settle to home`);
  assert(s5Home.scan.evidence.status === 'failed' && s5Home.scan.evidence.reason === 'timeout' && s5Home.scan.evidenceFailed === true, `home must expose timeout failure: ${JSON.stringify(s5Home.scan.evidence)}`);
  const s5PollBefore = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  await sleep(800);
  const s5PollAfter = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s5PollAfter === s5PollBefore, `polling must stay stopped after timeout: ${s5PollBefore} -> ${s5PollAfter}`);
  pass('⑤ 等待超时(9s) → 自动补扫一次后再超时失败态退出进首页且停止轮询', {
    timeoutSec: s5Home.evidencePolling.timeoutSec,
    autoRebuildCount: s5Home.scan.autoRebuild.count,
    evidence: s5Home.scan.evidence,
  });

  // =========================================================================
  // ⑥ stopped / error 出口不受门禁影响，仍立即退出且不触发轮询
  // =========================================================================
  await bootTauriSplash();
  await tickSteps(3, 0.1);
  await evaluate(`window.__mockTauri.emit('scan-cancelled', { scanId: 1, root: 'C:\\\\', visited: 10, bytesSoFar: 0, categories: [], children: [] })`);
  const s6StopMorph = await evaluate('window.__dashao.getState()');
  assert(s6StopMorph.stage === 'morph' && s6StopMorph.startup.terminal === 'stopped', `stopped must immediately enter morph: ${JSON.stringify(s6StopMorph.startup)}`);
  const s6StopHome = await tickSteps(15, 0.1);
  const s6StopPolls = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s6StopHome.stage === 'home' && s6StopHome.scan.status === 'stopped' && s6StopHome.bubble?.kind === 'rescanStopped', `stopped must land on rescanStopped`);
  assert(s6StopPolls === 0, `stopped must never trigger evidence polling, got ${s6StopPolls}`);

  await bootTauriSplash();
  await tickSteps(3, 0.1);
  await evaluate(`window.__mockTauri.emit('scan-error', { scanId: 1, root: 'C:\\\\', message: '访问被拒绝' })`);
  const s6ErrMorph = await evaluate('window.__dashao.getState()');
  assert(s6ErrMorph.stage === 'morph' && s6ErrMorph.startup.terminal === 'error', `error must immediately enter morph`);
  const s6ErrHome = await tickSteps(15, 0.1);
  const s6ErrPolls = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s6ErrHome.stage === 'home' && s6ErrHome.scan.status === 'error' && s6ErrHome.bubble?.kind === 'scanError', `error must land on scanError`);
  assert(s6ErrPolls === 0, `error must never trigger evidence polling, got ${s6ErrPolls}`);
  pass('⑥ stopped / error 出口保持原样立即退出且零轮询', {
    stoppedBubble: s6StopHome.bubble.kind,
    errorBubble: s6ErrHome.bubble.kind,
  });

  // =========================================================================
  // ⑦ 切回 demo / 浏览器降级模式零轮询
  // =========================================================================
  await bootTauriSplash();
  await tickSteps(1, 0.05);
  await evaluate(`window.__mockTauri.emit('scan-complete', ${JSON.stringify(FIXTURE)})`);
  const s7Wait = await tickSteps(15, 0.1);
  assert(s7Wait.evidencePolling.active === true, `expected active polling before switching to demo`);
  await evaluate('window.__dashao.seek(3.51, true)'); // 切回 demo hold 模式
  const s7Demo = await evaluate('window.__dashao.getState()');
  assert(s7Demo.evidencePolling.active === false, `polling must stop when leaving interactive/startup into demo hold`);
  const s7Before = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  await sleep(800);
  const s7After = await evaluate('window.__mockTauri.state.evidenceCalls.length');
  assert(s7After === s7Before, `polling must not fire in demo mode: ${s7Before} -> ${s7After}`);

  // 普通浏览器降级模式（无 window.__TAURI__）
  await clearMockScript();
  await navigateAndReady(`${baseUrl}/?frame=static&scale=1&dpr=1`);
  await sleep(800);
  const s7Browser = await evaluate('window.__dashao.getState()');
  assert(s7Browser.tauriDesktop === false && s7Browser.evidencePolling.active === false && s7Browser.evidencePolling.attempts === 0, `browser fallback must never poll`);
  pass('⑦ 切回 demo 与浏览器降级模式零轮询', {
    demoPollAfterSwitch: s7After - s7Before,
    browserPollAttempts: s7Browser.evidencePolling.attempts,
  });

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
  writeFileSync(join(verifyDir, 'evidence-gate-verify-report.json'), JSON.stringify(report, null, 2), 'utf8');
  try { ws.close(); } catch {}
  chrome.kill('SIGKILL');
  server.close();
  await sleep(300);
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
if (!report.ok) process.exit(1);
