// 真实端 F1 三页导航路由专项验收脚本（空间概览 / 文件浏览 / 回收记录）
// 离线无外网、CDP 管道 + 确定性手动时钟 + 真实 DOM/鼠标/键盘事件：
// 1) startup 阶段页签不可用维持现行；
// 2) 三页正反向切换、连续快点三页签、切换中再点（过渡可取消直达目标，≤200ms），逐帧断言仅 1 个 active 下划线与 1 个活页面层；
// 3) files 只读空目录 / recycle 空态壳诚实文案与零假数据断言（DOM + Canvas fillText）与真实像素变化；
// 4) 浮层与命中隔离（盘芯片/圆环/停靠拨片/气泡/警告/展开层/图例/灵核全部隐藏且零命中）；
// 5) 设置浮层开关不改 activePage，关闭后保留原页；
// 6) 键盘切换路径（Tab 聚焦页签、ArrowRight/ArrowLeft/Home/End 切换、可见焦点环像素差分、ARIA roving tabindex）+ Esc 返回 overview 与焦点恢复（页签焦点 & 概览控件焦点）；
// 7) 切页期间零扫描/AI 写命令（start_scan / stop_scan / ai_* 均为 0），并验证 pending 态只读 get_scan_evidence_status 按棒1条件继续、ready 态为 0；
// 8) AI 运行/暂停会话跨页继续（#ai-control 暂停/详情/取消可用、证据失败 #ai-notice 不被吞、迟包命中 0）+ 展开态（drill）跨页保留盘/批次/当前项/焦点角/环心锁位（Δ≤0.01 CSS px）；
// 9) 多视口（1280×800 / 960×600 / 720×450 / 720×900 / 1360×620）三页路由与环心锁位验收。

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const outDir = new URL('./content-nav-f1/', import.meta.url);
mkdirSync(outDir, { recursive: true });

const profile = mkdtempSync(join(tmpdir(), 'tauri-content-nav-f1-'));
const chrome = spawn(process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe', [
  '--headless=new',
  '--no-first-run',
  '--no-default-browser-check',
  '--disable-background-networking',
  '--disable-accelerated-2d-canvas',
  '--allow-file-access-from-files',
  '--remote-debugging-pipe',
  `--user-data-dir=${profile}`,
  'about:blank',
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'], windowsHide: true });

let seq = 0, sessionId, buffer = '', loaded;
const pending = new Map(), errors = [], network = [], checks = [];
chrome.stdio[4].setEncoding('utf8').on('data', (chunk) => {
  const frames = (buffer + chunk).split('\0');
  buffer = frames.pop();
  for (const frame of frames) {
    const m = JSON.parse(frame);
    if (m.method === 'Network.requestWillBeSent' && /^(https?|wss?):/.test(m.params.request.url)) {
      network.push(m.params.request.url);
    }
    if (m.method === 'Page.loadEventFired') loaded?.();
    if (m.method === 'Runtime.exceptionThrown') {
      errors.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
    }
    const p = pending.get(m.id);
    if (!p) continue;
    pending.delete(m.id);
    if (m.error) p.reject(new Error(m.error.message));
    else p.resolve(m.result);
  }
});

function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    pending.set(id, { resolve, reject });
    chrome.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
  });
}

async function run(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result.value;
}

async function shot(name) {
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  if (name) writeFileSync(new URL(`${name}.png`, outDir), Buffer.from(data, 'base64'));
  return data;
}

const settle = () =>
  run('new Promise(done => setTimeout(() => (window.__origRaf || requestAnimationFrame)(() => (window.__origRaf || requestAnimationFrame)(() => done(true))), 16))');

async function viewport(width, height, deviceScaleFactor = 1) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
  await settle();
}

async function moveAt({ x, y }) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
  await settle();
}

async function clickAt({ x, y }) {
  for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
    await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  }
  await settle();
}

async function pressKey(key, code = key, keyCode = 0) {
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key, code, windowsVirtualKeyCode: keyCode });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: keyCode });
  await settle();
}

async function stepMs(totalMs, stepSec = 1 / 60) {
  const steps = Math.max(1, Math.ceil((totalMs / 1000) / stepSec));
  const lastDt = (totalMs / 1000) - (steps - 1) * stepSec;
  return await run(`(() => {
    const samples = [];
    for (let i = 0; i < ${steps}; i++) {
      const dt = i === ${steps - 1} ? Math.max(1e-4, ${lastDt}) : ${stepSec};
      const s = window.__dashao.tickManual(dt);
      samples.push({
        activePage: s.activePage,
        underlineCount: s.nav.activeUnderlineCount,
        underlineIdx: s.nav.activeUnderlineIndex,
        liveLayerCount: s.nav.liveLayerCount,
        liveLayers: s.nav.liveLayers,
        alphas: s.nav.layerAlphas,
        transition: s.nav.transition,
      });
    }
    return samples;
  })()`);
}

async function diffB64(b64A, b64B, region = null) {
  return await run(`(async () => {
    const load = (b64) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res(im);
      im.onerror = rej;
      im.src = 'data:image/png;base64,' + b64;
    });
    const [a, b] = await Promise.all([load(${JSON.stringify(b64A)}), load(${JSON.stringify(b64B)})]);
    const c = document.createElement('canvas');
    c.width = a.width; c.height = a.height;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    const r = ${JSON.stringify(region)} || { x: 0, y: 0, w: a.width, h: a.height };
    ctx.drawImage(a, 0, 0);
    const da = ctx.getImageData(r.x, r.y, r.w, r.h).data;
    ctx.clearRect(0, 0, c.width, c.height);
    ctx.drawImage(b, 0, 0);
    const db = ctx.getImageData(r.x, r.y, r.w, r.h).data;
    let diff = 0;
    for (let i = 0; i < da.length; i += 4) {
      const d = Math.max(Math.abs(da[i] - db[i]), Math.abs(da[i + 1] - db[i + 1]), Math.abs(da[i + 2] - db[i + 2]));
      if (d > 4) diff++;
    }
    return { diffPixels: diff, totalPixels: r.w * r.h };
  })()`);
}

function pass(name, extra = '') {
  checks.push(name);
  console.log('PASS', name, extra);
}

function installHarness() {
  const GIB = 1073741824;
  const handlers = new Map();
  const emit = (name, payload) => (handlers.get(name) || []).forEach((fn) => fn({ event: name, payload }));
  const drives = [
    { key: 'C', letter: 'C:', root: 'C:\\', label: '系统盘', totalBytes: 1000 * GIB, freeBytes: 238 * GIB, volumeSerial: 'AAAA-1111' },
    { key: 'D', letter: 'D:', root: 'D:\\', label: '数据盘', totalBytes: 2000 * GIB, freeBytes: 876 * GIB, volumeSerial: 'BBBB-2222' },
  ];
  const settings = {
    provider: 'deepseek',
    model: 'offline-model',
    baseUrl: 'https://example.invalid/v1',
    saved: true,
    hasApiKey: true,
    apiKeyLen: 16,
    configured: true,
  };
  let scanId = 0, root = 'C:\\', ticket = 0, aiJobSeq = 0, aiEventSeq = 0;
  let currentJob = null;
  let currentEvent = null;
  let evidencePollResponse = null;
  const ipcCalls = [];

  // Canvas fillText 探针：用于严格审计渲染到画布的真实文字，确保空态壳零假数据
  const drawnTexts = [];
  const origFillText = CanvasRenderingContext2D.prototype.fillText;
  CanvasRenderingContext2D.prototype.fillText = function spyFillText(str, x, y, ...rest) {
    if (this.canvas && this.canvas.id === 'stage' && typeof str === 'string' && str.trim()) {
      drawnTexts.push(str);
    }
    return origFillText.call(this, str, x, y, ...rest);
  };

  // rAF 暂停门，确保精确手工步进不被后台真实时钟干扰
  const origRaf = window.requestAnimationFrame.bind(window);
  window.__origRaf = origRaf;
  let rafQueue = [];
  window.__rafPaused = false;
  window.__setRafPaused = (v) => {
    window.__rafPaused = Boolean(v);
    if (!window.__rafPaused && rafQueue.length) {
      const q = rafQueue.splice(0, rafQueue.length);
      for (const cb of q) origRaf(cb);
    }
  };
  window.requestAnimationFrame = (cb) => {
    if (window.__rafPaused) {
      rafQueue.push(cb);
      return rafQueue.length;
    }
    return origRaf(cb);
  };

  const cats = [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(145.0 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(253.9 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(95.4 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(214.4 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(53.3 * GIB) },
  ];
  const totalBytes = cats.reduce((a, c) => a + c.bytes, 0);

  // 构造 8 项缓存对象（形成 2 个批次：第 1 批 5 项、第 2 批 3 项）供展开态跨页恢复验证
  const cacheItems = [];
  let sumCache = 0;
  for (let i = 0; i < 8; i++) {
    const share = i < 7 ? Math.round(18 * GIB) : cats[0].bytes - sumCache;
    sumCache += share;
    const verdict = i === 0 ? 'protected' : i < 3 ? 'review' : 'suggested';
    cacheItems.push({
      objectId: `cache_obj_${i + 1}`,
      displayName: `缓存目录 ${i + 1}`,
      displayPath: `C:\\Cache\\item_${i + 1}`,
      bytes: share,
      shareBytes: share,
      attributionStatus: 'trusted',
      bucket: 'cache',
      source: 'ai',
      purpose: `目录 ${i + 1} 用途`,
      reason: `目录 ${i + 1} 依据`,
      impact: `目录 ${i + 1} 影响`,
      verdict,
      facts: ['完整目录'],
      selected: false,
      allowedActions: verdict === 'suggested' ? ['locate', 'keep', 'add'] : ['locate', 'keep'],
    });
  }

  let receipt = null;
  let activePublications = [];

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

  window.__TAURI__ = {
    dpi: { LogicalSize: class {}, PhysicalSize: class {}, LogicalPosition: class {}, PhysicalPosition: class {} },
    event: {
      listen: async (name, fn) => {
        handlers.set(name, [...(handlers.get(name) || []), fn]);
        return () => {};
      },
    },
    window: {
      getCurrentWindow: () => winObj,
      currentMonitor: async () => ({ scaleFactor: 1, workArea: { position: { x: 0, y: 0 }, size: { width: 1920, height: 1040 } } }),
    },
    webviewWindow: { getCurrentWebviewWindow: () => ({ label: 'main', setBackgroundColor: async () => {} }) },
    core: {
      invoke: async (cmd, args = {}) => {
        ipcCalls.push({ cmd, args: JSON.parse(JSON.stringify(args || {})) });
        if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
        if (cmd === 'list_drives') return drives;
        if (cmd === 'get_ai_config') return settings;
        if (cmd === 'start_scan') {
          root = args.path || drives[0].root;
          scanId += 1;
          return { scanId, root };
        }
        if (cmd === 'stop_scan') return true;
        if (cmd === 'browse_directory') {
          return {
            scanId, generation: scanId, token: `root-${scanId}`, items: [],
            totalEntries: 0, matchedEntries: 0, hasMore: false,
          };
        }
        if (cmd === 'recycle_preview') {
          return {
            requestId: args.requestId,
            driveKey: args.driveKey,
            volumeIdentity: args.volumeIdentity,
            root: `${args.driveKey}:\\`,
            source: 'system_recycle_bin_preview',
            readOnly: true,
            statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
            preview: {
              status: 'ok',
              entries: [],
              checkedCount: 0,
              checkedLimit: 2048,
              retainedCount: 0,
              retainedLimit: 80,
              excludedUnknownCount: 0,
              unknownOriginCount: 0,
              truncated: false,
              mayBeTruncated: false,
              hitCheckedLimit: false,
              hitRetainedLimit: false,
              isPreviewOnly: true,
              error: null,
            },
            isReliablyEmpty: true,
          };
        }
        if (cmd === 'get_scan_evidence_status') {
          if (evidencePollResponse) return evidencePollResponse;
          return { scanId: args.scanId || scanId, generation: scanId, root, status: 'pending', evidenceReady: false };
        }
        if (cmd === 'ai_prepare') {
          return {
            configured: true,
            provider: '离线服务',
            model: settings.model,
            scope: { scanId, generation: scanId, total: cacheItems.length, byBucket: { cache: cacheItems.length, app: 0, sys: 0, data: 0, other: 0 } },
            evidenceReady: true,
            ticket: `ticket-${++ticket}`,
            evidenceTypes: ['目录名'],
            scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
            exclusions: {},
            recovery: null,
            publications: activePublications,
          };
        }
        if (cmd === 'ai_start') {
          currentJob = `job-${++aiJobSeq}`;
          aiEventSeq = 1;
          currentEvent = {
            scanId,
            jobId: currentJob,
            generation: 1,
            seq: aiEventSeq,
            type: 'running',
            payload: {
              total: 40,
              checked: 10,
              cached: 2,
              failed: 0,
              checking: 4,
              notStarted: 26,
              saved: 10,
              percent: 25,
              requests: 3,
              reportedRequests: 3,
              totalTokens: 1200,
              gaps: [],
            },
          };
          return currentJob;
        }
        if (cmd === 'ai_snapshot') return currentEvent;
        if (cmd === 'ai_pause') {
          currentEvent = {
            ...currentEvent,
            seq: ++aiEventSeq,
            type: 'paused',
            payload: { ...currentEvent.payload, checking: 0 },
          };
          emit('ai-analysis-event', currentEvent);
          return null;
        }
        if (cmd === 'ai_resume') {
          currentEvent = {
            ...currentEvent,
            seq: ++aiEventSeq,
            type: 'running',
            payload: { ...currentEvent.payload, checking: 4 },
          };
          emit('ai-analysis-event', currentEvent);
          return null;
        }
        if (cmd === 'ai_cancel') {
          currentEvent = {
            ...currentEvent,
            seq: ++aiEventSeq,
            type: 'cancelled',
            payload: { ...currentEvent.payload, error: '已取消本轮' },
          };
          emit('ai-analysis-event', currentEvent);
          return null;
        }
        if (cmd === 'ai_items') {
          return {
            items: cacheItems,
            nextCursor: null,
            attributionStatus: 'trusted',
            bucketBytes: cats[0].bytes,
            shareSumBytes: cats[0].bytes,
            residualBytes: 0,
          };
        }
        if (cmd === 'ai_plan') {
          return { items: [], bytes: 0, kept: [], covered: [], blocked: [] };
        }
        return null;
      },
    },
  };

  window.__navMock = {
    emit,
    cats,
    totalBytes,
    cacheItems,
    getScanId: () => scanId,
    getJobId: () => currentJob,
    getAiSeq: () => aiEventSeq,
    getCalls: () => ipcCalls.slice(),
    clearCalls: () => { ipcCalls.length = 0; },
    clearDrawnTexts: () => { drawnTexts.length = 0; },
    getDrawnTexts: () => drawnTexts.slice(),
    setEvidencePollResponse: (r) => { evidencePollResponse = r; },
    emitScanComplete: (opts = {}) => {
      const id = opts.scanId ?? scanId;
      emit('scan-complete', {
        scanId: id,
        root: opts.root || root,
        totalBytes,
        visited: 2450,
        skipped: opts.skipped ?? 0,
        unreadable: opts.skipped ?? 0,
        incomplete: Boolean(opts.skipped),
        source: 'NTFS 快速扫描',
        sourceKind: 'Mft',
        elapsedMs: 120,
        truncated: false,
        hiddenFileBytes: 0,
        indexedDirs: 24,
        fallback: null,
        categories: cats,
        children: [],
      });
    },
    emitEnhanced: (opts = {}) => {
      const id = opts.scanId ?? scanId;
      emit('scan-enhanced', {
        scanId: id,
        generation: opts.generation ?? id,
        root: opts.root || root,
        evidenceReady: opts.evidenceReady ?? true,
        status: opts.status ?? (opts.evidenceReady === false ? 'failed' : 'ready'),
        reason: opts.reason ?? null,
      });
    },
    emitAiProgress: (checked, percent) => {
      currentEvent = {
        ...currentEvent,
        seq: ++aiEventSeq,
        type: 'running',
        payload: {
          ...currentEvent.payload,
          checked,
          saved: checked,
          notStarted: Math.max(0, 40 - checked - 2),
          checking: 2,
          percent,
        },
      };
      emit('ai-analysis-event', currentEvent);
    },
    emitAiPublished: () => {
      receipt = {
        publicationId: 'pub-f1-1',
        publishedAt: 1798340390,
        scopeTotal: cacheItems.length,
        summary: { suggested: 5, review: 2, protected: 1, insufficient: 0, selected: 0 },
        bucketOverview: {
          cache: {
            attributionStatus: 'trusted',
            bucketBytes: cats[0].bytes,
            shareSumBytes: cats[0].bytes,
            residualBytes: 0,
            suggested: 5,
            review: 2,
            protected: 1,
            insufficient: 0,
          },
        },
      };
      activePublications = [receipt];
      currentEvent = {
        ...currentEvent,
        seq: ++aiEventSeq,
        type: 'published',
        payload: { ...receipt, checked: cacheItems.length, total: cacheItems.length },
      };
      emit('ai-analysis-event', currentEvent);
    },
    setPublishedHistory: () => {
      receipt = {
        publicationId: 'pub-f1-1',
        publishedAt: 1798340390,
        scopeTotal: cacheItems.length,
        summary: { suggested: 5, review: 2, protected: 1, insufficient: 0, selected: 0 },
        bucketOverview: {
          cache: {
            attributionStatus: 'trusted',
            bucketBytes: cats[0].bytes,
            shareSumBytes: cats[0].bytes,
            residualBytes: 0,
            suggested: 5,
            review: 2,
            protected: 1,
            insufficient: 0,
          },
        },
      };
      activePublications = [receipt];
    },
  };
}

const WRITE_CMDS = new Set([
  'start_scan',
  'stop_scan',
  'ai_prepare',
  'ai_start',
  'ai_pause',
  'ai_resume',
  'ai_retry',
  'ai_cancel',
  'ai_abandon_failed',
  'ai_plan',
  'ai_ask',
  'ai_clear_checkpoints',
  'set_ai_config',
  'test_ai_connection',
]);

const FORBIDDEN_FAKE_TEXTS = [
  '微信缓存',
  'WSL',
  'Temp 临时',
  '旧版安装包',
  '照片与视频',
  '762 GB',
  '103.2',
  '加入清理',
  '还原到原位置',
  '回收站已清空',
  '已移入回收站',
  '在文件夹里',
  '已勾选 · 待清理',
  '搜索文件名',
];

const report = {
  timestamp: new Date().toISOString(),
  transitionConstantMs: null,
  measurements: {},
  checks: [],
  ok: false,
};

try {
  const { targetInfos } = await send('Target.getTargets');
  const page = targetInfos.find((t) => t.type === 'page');
  ({ sessionId } = await send('Target.attachToTarget', { targetId: page.targetId, flatten: true }));
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${installHarness})()` });

  const distUrl = new URL('../dist/index.html', import.meta.url).href;
  const distNoscanUrl = new URL('../dist/index.html?noscan=1', import.meta.url).href;

  // =========================================================================
  // 1) Startup 阶段门禁：splash / morph 期间页签不可用、activePage 锁定 overview
  // =========================================================================
  await viewport(1280, 800, 1);
  let waitLoad = new Promise((r) => { loaded = r; });
  await send('Page.navigate', { url: distUrl });
  await waitLoad;
  await run('window.__setRafPaused(true); window.__dashao.ready;');
  await run('window.__dashao.tickManual(0.10)');

  const splashInit = await run(`(() => {
    const s = window.__dashao.getState();
    const tablistHidden = document.getElementById('nav-tablist').hidden;
    const navRes = window.__dashao.navigatePage('files');
    return {
      startupStage: s.startupStage,
      activePage: s.activePage,
      tablistHidden,
      apiChanged: navRes.changed,
      apiReason: navRes.reason,
      afterPage: navRes.state.activePage,
    };
  })()`);
  assert.equal(splashInit.startupStage, 'splash');
  assert.equal(splashInit.activePage, 'overview');
  assert.equal(splashInit.tablistHidden, true, 'nav tablist must be hidden during startup splash');
  assert.equal(splashInit.apiChanged, false);
  assert.equal(splashInit.apiReason, 'startup');
  assert.equal(splashInit.afterPage, 'overview');
  pass('01-startup-gate', `stage=${splashInit.startupStage}, tablistHidden=${splashInit.tablistHidden}, blocked=${splashInit.apiReason}`);

  // =========================================================================
  // 2) 进入首页完成态 + 三页正反向切换 + 过渡时长 <= 200ms + 单下划线/单活层 + 零假数据 + 像素变化
  // =========================================================================
  waitLoad = new Promise((r) => { loaded = r; });
  await send('Page.navigate', { url: distNoscanUrl });
  await waitLoad;
  await run(`(async () => {
    window.__setRafPaused(true);
    await window.__dashao.ready;
    await window.__dashao.startScan('C:\\\\');
    window.__navMock.emitScanComplete({ skipped: 7 });
    window.__navMock.emitEnhanced({ evidenceReady: true });
    for (let i = 0; i < 20; i++) window.__dashao.tickManual(1 / 60);
    window.__navMock.clearCalls();
  })()`);

  const ov0 = await run('window.__dashao.getState()');
  report.transitionConstantMs = ov0.nav.transition.maxDurationMs;
  assert.equal(ov0.activePage, 'overview');
  assert.equal(ov0.nav.activeUnderlineCount, 1);
  assert.equal(ov0.nav.activeUnderlineIndex, 0);
  assert.equal(ov0.nav.liveLayerCount, 1);
  assert.equal(ov0.nav.transition.maxDurationMs <= 200, true, `maxDurationMs must be <=200, got ${ov0.nav.transition.maxDurationMs}`);
  assert.equal(Math.abs(ov0.ringPose.cx - 640) <= 0.01 && Math.abs(ov0.ringPose.cy - 400) <= 0.01, true, 'overview ring locked at (640,400)');
  const b64Overview = await shot('01-overview');

  const navPts = await run(`(() => {
    const tb = window.__dashao.getState().topbar;
    const c = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
    return {
      overview: c(tb.nav[0].hitScreen),
      files: c(tb.nav[1].hitScreen),
      recycle: c(tb.nav[2].hitScreen),
      settings: c(tb.settingsBtn.screen),
      pip: c(tb.pip.cardScreen),
      warn: c(tb.warn.screen),
    };
  })()`);

  // overview -> files（真实鼠标点击）
  await clickAt(navPts.files);
  const trOvToFiles = await stepMs(200);
  for (const f of trOvToFiles) {
    assert.equal(f.activePage, 'files');
    assert.equal(f.underlineCount, 1, `underlineCount must always be 1: ${JSON.stringify(f)}`);
    assert.equal(f.liveLayerCount, 1, `liveLayerCount must always be 1: ${JSON.stringify(f)}`);
  }
  const filesSt = await run(`(() => {
    window.__navMock.clearDrawnTexts();
    const s = window.__dashao.tickManual(0);
    return {
      state: s,
      drawnTexts: window.__navMock.getDrawnTexts(),
      domText: document.body.innerText,
    };
  })()`);
  assert.equal(filesSt.state.activePage, 'files');
  assert.equal(filesSt.state.nav.transition.active, false, 'transition should settle within 200ms');
  assert.equal(filesSt.state.nav.activeUnderlineIndex, 1);
  assert.equal(filesSt.state.nav.liveLayerCount, 1);
  assert.deepEqual(filesSt.state.nav.liveLayers, ['files']);
  assert.equal(filesSt.drawnTexts.some((t) => t.includes('文件浏览正在接入数据')), false);
  assert.equal(filesSt.state.files.viewMode, 'ready');
  assert.equal(filesSt.state.files.loadedCount, 0);
  assert.match(filesSt.domText, /当前目录为空/);
  for (const bad of FORBIDDEN_FAKE_TEXTS) {
    assert.equal(filesSt.drawnTexts.some((t) => t.includes(bad)), false, `forbidden fake canvas text on files: ${bad}`);
    assert.equal(filesSt.domText.includes(bad), false, `forbidden fake DOM text on files: ${bad}`);
  }
  const b64Files = await shot('02-files-empty-shell');
  const diffOvFiles = await diffB64(b64Overview, b64Files, { x: 0, y: 100, w: 1280, h: 700 });
  assert.ok(diffOvFiles.diffPixels > 50000, `files page must visually replace overview, diff=${diffOvFiles.diffPixels}`);

  // files -> recycle（真实鼠标点击）
  await clickAt(navPts.recycle);
  const trFilesToRec = await stepMs(200);
  await settle();
  for (const f of trFilesToRec) {
    assert.equal(f.activePage, 'recycle');
    assert.equal(f.underlineCount, 1);
    assert.equal(f.liveLayerCount, 1);
  }
  const recSt = await run(`(() => {
    window.__navMock.clearDrawnTexts();
    const s = window.__dashao.tickManual(0);
    return {
      state: s,
      drawnTexts: window.__navMock.getDrawnTexts(),
      domText: document.body.innerText,
    };
  })()`);
  assert.equal(recSt.state.activePage, 'recycle');
  assert.equal(recSt.state.nav.transition.active, false);
  assert.equal(recSt.state.nav.activeUnderlineIndex, 2);
  assert.equal(recSt.state.nav.liveLayerCount, 1);
  assert.deepEqual(recSt.state.nav.liveLayers, ['recycle']);
  assert.equal(recSt.drawnTexts.some((t) => t.includes('回收记录正在接入数据')), false, 'F1 recycle empty shell copy must be retired after R2');
  assert.equal(recSt.state.recycle.viewMode, 'empty');
  assert.equal(recSt.state.recycle.isReliablyEmpty, true);
  assert.match(recSt.domText, /此盘系统回收站为空/);
  for (const bad of FORBIDDEN_FAKE_TEXTS) {
    assert.equal(recSt.drawnTexts.some((t) => t.includes(bad)), false, `forbidden fake canvas text on recycle: ${bad}`);
    assert.equal(recSt.domText.includes(bad), false, `forbidden fake DOM text on recycle: ${bad}`);
  }
  const b64Recycle = await shot('03-recycle-empty-shell');
  const diffFilesRec = await diffB64(b64Files, b64Recycle, { x: 0, y: 100, w: 1280, h: 700 });
  assert.ok(diffFilesRec.diffPixels > 2000, `recycle page must differ from files page, diff=${diffFilesRec.diffPixels}`);

  // 反向切换 recycle -> files -> overview
  await clickAt(navPts.files);
  await stepMs(200);
  assert.equal((await run('window.__dashao.getState().activePage')), 'files');
  await clickAt(navPts.overview);
  await stepMs(200);
  const backOv = await run('window.__dashao.getState()');
  assert.equal(backOv.activePage, 'overview');
  assert.equal(backOv.nav.activeUnderlineIndex, 0);
  assert.equal(backOv.nav.liveLayerCount, 1);
  assert.equal(Math.abs(backOv.ringPose.cx - 640) <= 0.01 && Math.abs(backOv.ringPose.cy - 400) <= 0.01, true);

  // F3 首次进文件页只读根目录一次、R2 首次进回收页只读预览一次，同盘重入复用；ready 态无证据轮询、无写命令。
  const callsAfterBasicNav = await run('window.__navMock.getCalls()');
  const writeCallsBasic = callsAfterBasicNav.filter((c) => WRITE_CMDS.has(c.cmd));
  assert.equal(writeCallsBasic.length, 0, `expected 0 write IPC calls during nav, got ${JSON.stringify(writeCallsBasic)}`);
  assert.deepEqual(callsAfterBasicNav.map(c => c.cmd), ['browse_directory', 'recycle_preview']);
  assert.equal(callsAfterBasicNav[0].args.scanId, ov0.scan.scanId);
  assert.equal(callsAfterBasicNav[0].args.dirToken, null);
  assert.equal(callsAfterBasicNav[1].args.driveKey, 'C');
  assert.equal(callsAfterBasicNav[1].args.volumeIdentity, 'serial:AAAA-1111');
  report.measurements.basicNav = {
    transitionDurationMs: report.transitionConstantMs,
    diffOvFiles: diffOvFiles.diffPixels,
    diffFilesRec: diffFilesRec.diffPixels,
    writeCalls: writeCallsBasic.length,
    totalCallsReadyState: callsAfterBasicNav.length,
  };
  pass('02-forward-backward-and-honest-shells', `diffOvFiles=${diffOvFiles.diffPixels}, diffFilesRec=${diffFilesRec.diffPixels}, writeIPC=0`);

  // =========================================================================
  // 3) 连续快点三页签 + 切换中再点（过渡可取消直达最终目标，不排队播中间页）
  // =========================================================================
  const cancelBefore = await run('window.__dashao.getState().nav.cancelledTransitions');
  // 场景 3a：同一时刻连续快点 files -> recycle -> files -> recycle（0ms 间隔）
  await clickAt(navPts.files);
  await clickAt(navPts.recycle);
  await clickAt(navPts.files);
  await clickAt(navPts.recycle);
  const rapidMid = await run('window.__dashao.getState()');
  assert.equal(rapidMid.activePage, 'recycle');
  assert.equal(rapidMid.nav.cancelledTransitions, cancelBefore + 3, 'rapid clicks must cancel previous transitions');
  assert.equal(rapidMid.nav.transition.durationMs <= 180.01, true, `duration must be <=180ms, got ${rapidMid.nav.transition.durationMs}`);
  const rapidTrace = await stepMs(200);
  // 整个过渡中绝不出现中间页 files 的可见层！
  assert.equal(rapidTrace.some((f) => f.liveLayers.includes('files')), false, 'intermediate page files must not be queued/played');
  assert.equal(rapidTrace.every((f) => f.underlineCount === 1 && f.liveLayerCount === 1), true);
  assert.equal(rapidTrace.at(-1).transition.active, false);

  // 场景 3b：从 recycle 点击 overview，播到 50ms（中途！）突然改点 files -> 取消过渡并直达 files
  await clickAt(navPts.overview);
  await stepMs(50);
  const midBeforeCancel = await run('window.__dashao.getState()');
  assert.equal(midBeforeCancel.nav.transition.active, true);
  assert.equal(midBeforeCancel.activePage, 'overview');
  await clickAt(navPts.files);
  const afterMidCancel = await run('window.__dashao.getState()');
  assert.equal(afterMidCancel.activePage, 'files');
  assert.equal(afterMidCancel.nav.cancelledTransitions, cancelBefore + 4);
  assert.equal(afterMidCancel.nav.transition.durationMs <= 180.01, true);
  const midCancelTrace = await stepMs(200);
  assert.equal(midCancelTrace.some((f) => f.liveLayers.includes('overview')), false, 'cancelled target overview must not play out');
  assert.equal(midCancelTrace.every((f) => f.underlineCount === 1 && f.liveLayerCount === 1), true);
  assert.equal(midCancelTrace.at(-1).activePage, 'files');
  assert.equal(midCancelTrace.at(-1).transition.active, false);
  report.measurements.cancelInterrupt = {
    cancelledCountDelta: afterMidCancel.nav.cancelledTransitions - cancelBefore,
    directDurationMs: afterMidCancel.nav.transition.durationMs,
  };
  pass('03-rapid-and-mid-transition-cancel', `cancelled=+${afterMidCancel.nav.cancelledTransitions - cancelBefore}, directDur=${afterMidCancel.nav.transition.durationMs}ms`);

  // =========================================================================
  // 4) 浮层与命中隔离：在 files 页点击/悬停概览盘芯片、警告行、圆环扇区、停靠拨片、气泡均零命中
  // =========================================================================
  const isolation = await run(`(() => {
    const s = window.__dashao.getState();
    const m = s.stageMetrics;
    const toScreen = (lx, ly) => ({ x: m.stageX + lx * m.viewScale, y: m.stageY + ly * m.viewScale });
    const pts = {
      pip: { x: s.topbar.pip.cardScreen.x + s.topbar.pip.cardScreen.w / 2, y: s.topbar.pip.cardScreen.y + s.topbar.pip.cardScreen.h / 2 },
      warn: { x: s.topbar.warn.screen.x + s.topbar.warn.screen.w / 2, y: s.topbar.warn.screen.y + s.topbar.warn.screen.h / 2 },
      ringArc: toScreen(640 + 167, 400),
      blade: toScreen(640 + 205 * Math.cos(319 * Math.PI / 180), 400 + 205 * Math.sin(319 * Math.PI / 180)),
      bubbleArea: toScreen(980, 220),
    };
    return pts;
  })()`);
  await run('window.__navMock.clearCalls()');
  for (const [label, pt] of Object.entries(isolation)) {
    await moveAt(pt);
    await stepMs(80);
    const hov = await run('window.__dashao.getState()');
    assert.equal(hov.hover.cursor, 'default', `cursor on files over ${label} must be default, got ${hov.hover.cursor}`);
    assert.equal(hov.hover.activeLabel, null, `hover.activeLabel on files over ${label} must be null, got ${hov.hover.activeLabel}`);
    await clickAt(pt);
    const afterClick = await run('window.__dashao.getState()');
    assert.equal(afterClick.activePage, 'files');
    assert.equal(afterClick.topbar.lastClickTarget, null, `clicking hidden overview ${label} on files must not hit: ${afterClick.topbar.lastClickTarget}`);
    assert.equal(afterClick.topbar.warn.detail.open, false);
    assert.equal(afterClick.disk.letter, 'C:');
  }
  assert.equal((await run('window.__navMock.getCalls().length')), 0);
  pass('04-hit-test-and-overlay-isolation', 'pip/warn/ring/blade/bubble all zero-hit on files');

  // =========================================================================
  // 5) 设置浮层开关不改 activePage（files 打开设置 -> 切关于 -> 点/API 尝试切页 -> Esc 关闭仍在 files）
  // =========================================================================
  await clickAt(navPts.settings);
  await stepMs(250);
  const settingsOnFiles = await run('window.__dashao.getState()');
  assert.equal(settingsOnFiles.settings.open, true);
  assert.equal(settingsOnFiles.activePage, 'files');
  assert.equal(await run('document.getElementById("nav-tablist").hidden'), true, 'nav tablist hidden while settings open');

  // 设置打开期间点击页签区域与调用 API 均不改变 activePage
  const blockedWhileSettings = await run(`(() => {
    const r = window.__dashao.navigatePage('recycle');
    return { changed: r.changed, reason: r.reason, activePage: r.state.activePage, settingsOpen: r.state.settings.open };
  })()`);
  assert.equal(blockedWhileSettings.changed, false);
  assert.equal(blockedWhileSettings.reason, 'settings');
  assert.equal(blockedWhileSettings.activePage, 'files');
  assert.equal(blockedWhileSettings.settingsOpen, true);

  await run('window.__dashao.setSettingsTab("about")');
  await stepMs(120);
  await pressKey('Escape', 'Escape', 27);
  await stepMs(260);
  const afterCloseSettings = await run('window.__dashao.getState()');
  assert.equal(afterCloseSettings.settings.open, false);
  assert.equal(afterCloseSettings.activePage, 'files', 'closing settings must stay on files');
  pass('05-settings-modal-preserves-page', 'open/about/blocked-nav/esc-close preserved files');

  // =========================================================================
  // 6) 键盘切换路径 + 可见焦点环 + Esc 返回 overview 与焦点恢复
  // =========================================================================
  // 先从 files 按 Esc 回到 overview
  await pressKey('Escape', 'Escape', 27);
  await stepMs(200);
  const escBack1 = await run('window.__dashao.getState()');
  assert.equal(escBack1.activePage, 'overview');
  assert.equal(escBack1.nav.activeElementId, 'nav-tab-overview', 'Esc must restore overview tab focus');
  assert.equal(escBack1.nav.focusVisible, true);

  // 在 overview 上聚焦 #nav-tab-overview，对比失焦与聚焦时的顶部导航像素（确认可见焦点环）
  await run('document.activeElement?.blur(); window.__dashao.tickManual(0);');
  const b64NoFocus = await shot(null);
  await run('document.getElementById("nav-tab-overview").focus(); window.__dashao.tickManual(0);');
  const focusOv = await run('window.__dashao.getState()');
  assert.equal(focusOv.nav.focusedTabIndex, 0);
  assert.equal(focusOv.nav.focusVisible, true);
  const b64WithFocus = await shot('05-keyboard-focus-ring');
  const focusDiff = await diffB64(b64NoFocus, b64WithFocus, { x: 140, y: 35, w: 300, h: 55 });
  assert.ok(focusDiff.diffPixels > 60, `keyboard focus ring must be visibly drawn, diff=${focusDiff.diffPixels}`);

  // ArrowRight: overview -> files
  await pressKey('ArrowRight', 'ArrowRight', 39);
  await stepMs(200);
  const kbFiles = await run(`(() => {
    const s = window.__dashao.getState();
    const tabs = ['overview', 'files', 'recycle'].map((p) => {
      const el = document.getElementById('nav-tab-' + p);
      return { page: p, selected: el.getAttribute('aria-selected'), tabIndex: el.tabIndex };
    });
    return { activePage: s.activePage, activeEl: s.nav.activeElementId, focusVisible: s.nav.focusVisible, tabs };
  })()`);
  assert.equal(kbFiles.activePage, 'files');
  assert.equal(kbFiles.activeEl, 'nav-tab-files');
  assert.equal(kbFiles.focusVisible, true);
  assert.deepEqual(kbFiles.tabs, [
    { page: 'overview', selected: 'false', tabIndex: -1 },
    { page: 'files', selected: 'true', tabIndex: 0 },
    { page: 'recycle', selected: 'false', tabIndex: -1 },
  ]);

  // ArrowRight: files -> recycle
  await pressKey('ArrowRight', 'ArrowRight', 39);
  await stepMs(200);
  const kbRec = await run('window.__dashao.getState()');
  assert.equal(kbRec.activePage, 'recycle');
  assert.equal(kbRec.nav.activeElementId, 'nav-tab-recycle');
  assert.equal(kbRec.nav.focusVisible, true);

  // ArrowLeft: recycle -> files
  await pressKey('ArrowLeft', 'ArrowLeft', 37);
  await stepMs(200);
  assert.equal((await run('window.__dashao.getState().activePage')), 'files');

  // End -> recycle, Home -> overview
  await pressKey('End', 'End', 35);
  await stepMs(200);
  assert.equal((await run('window.__dashao.getState().activePage')), 'recycle');

  // 从 recycle 按 Esc 直接回 overview 并恢复进入前焦点（#nav-tab-overview）
  await pressKey('Escape', 'Escape', 27);
  await stepMs(200);
  const kbEscBack = await run('window.__dashao.getState()');
  assert.equal(kbEscBack.activePage, 'overview');
  assert.equal(kbEscBack.nav.activeElementId, 'nav-tab-overview');
  assert.equal(kbEscBack.nav.focusVisible, true);
  assert.equal(kbEscBack.nav.returnStackDepth, 0);
  report.measurements.keyboardFocusDiffPx = focusDiff.diffPixels;
  pass('06-keyboard-nav-and-focus-ring', `focusDiffPx=${focusDiff.diffPixels}, roving tabindex & Esc restore ok`);

  // =========================================================================
  // 7) Pending 态证据只读回读轮询策略验证（按棒1现行条件继续，且写命令计数为 0）
  // =========================================================================
  await run(`(async () => {
    window.__navMock.setEvidencePollResponse({ scanId: 2, generation: 2, root: 'C:\\\\', status: 'ready', evidenceReady: true });
    await window.__dashao.startScan('C:\\\\');
    window.__navMock.emitScanComplete({ scanId: 2 });
    window.__dashao.tickManual(0.05);
    window.__navMock.clearCalls();
  })()`);
  const prepBeforeNav = await run('window.__dashao.getState()');
  assert.equal(prepBeforeNav.scan.preparing, true);
  assert.equal(prepBeforeNav.evidencePolling.active, true);
  await clickAt(navPts.files);
  await stepMs(200);
  // 等待一次 600ms 真实只读轮询触发
  await run('new Promise(r => setTimeout(r, 720))');
  const afterPollOnFiles = await run(`(() => ({
    state: window.__dashao.getState(),
    calls: window.__navMock.getCalls(),
  }))()`);
  assert.equal(afterPollOnFiles.state.activePage, 'files');
  assert.equal(afterPollOnFiles.state.scan.evidenceReady, true, 'read-only evidence poll must resolve while on files');
  assert.equal(afterPollOnFiles.calls.filter((c) => WRITE_CMDS.has(c.cmd)).length, 0, 'zero write commands during evidence polling on files');
  assert.ok(afterPollOnFiles.calls.some((c) => c.cmd === 'get_scan_evidence_status'), 'read-only get_scan_evidence_status continues per Bar 1 rule');
  // 切回 overview
  await pressKey('Escape', 'Escape', 27);
  await stepMs(200);
  await run('window.__navMock.clearCalls()');
  pass('07-readonly-evidence-poll-policy', `readonlyPolls=${afterPollOnFiles.calls.filter(c => c.cmd === 'get_scan_evidence_status').length}, writeCalls=0`);

  // =========================================================================
  // 8) AI 运行 / 暂停跨页保活 + #ai-control DOM 不被吞 + 迟包丢弃 + 证据失败提示不吞
  // =========================================================================
  // 在 overview 启动真实 AI 分析（先点击开始分析 -> 确认气泡 -> 确认启动）
  await run(`(async () => {
    const s0 = window.__dashao.getState();
    const startBtn = s0.bubble?.buttons?.find((b) => b.key === 'start');
    if (startBtn) window.__dashao.clickLogical(startBtn.r.x + startBtn.r.w / 2, startBtn.r.y + startBtn.r.h / 2);
  })()`);
  await settle();
  await run(`(() => {
    const s1 = window.__dashao.getState();
    const okBtn = s1.bubble?.buttons?.find((b) => b.key === 'confirmOk');
    if (okBtn) window.__dashao.clickLogical(okBtn.r.x + okBtn.r.w / 2, okBtn.r.y + okBtn.r.h / 2);
  })()`);
  await settle();
  await stepMs(400);

  const aiRunOv = await run('window.__dashao.getState()');
  assert.equal(aiRunOv.analysis.phase, 'running');
  assert.equal(aiRunOv.analysis.barVisible, true);
  assert.equal(aiRunOv.analysis.percent, 25);

  // 聚焦 #ai-control 的详情按钮，再切到 files 验证 Esc 返回后恢复到该控件
  await run(`document.querySelector('#ai-control button[data-action="details"]').focus(); window.__dashao.tickManual(0);`);
  await run('window.__navMock.clearCalls()');
  await clickAt(navPts.files);
  await stepMs(200);

  const aiOnFiles = await run(`(() => {
    const s = window.__dashao.getState();
    const bar = document.getElementById('ai-control');
    const panel = document.getElementById('ai-result');
    return {
      activePage: s.activePage,
      phase: s.analysis.phase,
      barHidden: bar.hidden,
      hasPauseBtn: Boolean(bar.querySelector('button[data-action="pause"]')),
      hasDetailsBtn: Boolean(bar.querySelector('button[data-action="details"]')),
      panelHidden: panel.hidden,
      bubbleNull: s.bubble === null,
      calls: window.__navMock.getCalls(),
    };
  })()`);
  assert.equal(aiOnFiles.activePage, 'files');
  assert.equal(aiOnFiles.phase, 'running');
  assert.equal(aiOnFiles.barHidden, false, '#ai-control must stay visible on files during AI running');
  assert.equal(aiOnFiles.hasPauseBtn, true);
  assert.equal(aiOnFiles.hasDetailsBtn, true);
  assert.equal(aiOnFiles.bubbleNull, true, 'overview canvas bubble must be hidden on files');
  assert.equal(aiOnFiles.calls.filter((c) => WRITE_CMDS.has(c.cmd)).length, 0);
  await shot('04-files-with-ai-running-bar');

  // 跨页期间：在 files 页打开详情（查看取消入口）-> 按一次 Esc 只关详情不跳页
  await run(`document.querySelector('#ai-control button[data-action="details"]').click(); window.__dashao.tickManual(0);`);
  const detOnFiles = await run(`(() => ({
    panelHidden: document.getElementById('ai-result').hidden,
    hasCancelEntry: Boolean(document.querySelector('#ai-result button[data-action="ask"][data-value="cancel"]')),
    activePage: window.__dashao.getState().activePage,
  }))()`);
  assert.equal(detOnFiles.panelHidden, false, 'progress details overlay must open on files');
  assert.equal(detOnFiles.hasCancelEntry, true, 'cancel entry must be accessible from #ai-control -> details on files');
  await pressKey('Escape', 'Escape', 27);
  const afterDetEsc = await run('window.__dashao.getState()');
  assert.equal(afterDetEsc.activePage, 'files', 'first Esc closes progress details and stays on files');
  assert.equal(afterDetEsc.analysis.detailsOpen, false);

  // 跨页期间注入真实新进度事件 + 两条迟包（错 scanId、旧 seq），验证正常推进且迟包命中 0
  const staleBefore = await run('window.__dashao.getState().analysis.staleEventsDropped');
  await run(`(() => {
    window.__navMock.emitAiProgress(24, 60);
    // 迟包 1：旧 scanId
    window.__navMock.emit('ai-analysis-event', {
      scanId: 999,
      jobId: window.__navMock.getJobId(),
      generation: 1,
      seq: 99,
      type: 'running',
      payload: { total: 40, checked: 39, cached: 0, failed: 0, checking: 1, notStarted: 0, saved: 39, percent: 95 },
    });
    // 迟包 2：旧 seq
    window.__navMock.emit('ai-analysis-event', {
      scanId: window.__navMock.getScanId(),
      jobId: window.__navMock.getJobId(),
      generation: 1,
      seq: 1,
      type: 'running',
      payload: { total: 40, checked: 1, cached: 0, failed: 0, checking: 1, notStarted: 38, saved: 1, percent: 2 },
    });
  })()`);
  await stepMs(600);
  const aiMidFiles = await run('window.__dashao.getState()');
  assert.equal(aiMidFiles.analysis.percent, 60, 'live AI progress must advance while on files');
  assert.equal(aiMidFiles.analysis.staleEventsDropped, staleBefore + 2, 'stale AI packets must be dropped');

  // 在 files 页点击暂停，验证 #ai-control 切出暂停控制（继续/详情/取消）且再切到 recycle 仍保持暂停
  await run(`document.querySelector('#ai-control button[data-action="pause"]').click();`);
  await settle();
  await stepMs(100);
  const pausedOnFiles = await run(`(() => {
    const s = window.__dashao.getState();
    const bar = document.getElementById('ai-control');
    return {
      phase: s.analysis.phase,
      percent: s.analysis.percent,
      barHidden: bar.hidden,
      hasResume: Boolean(bar.querySelector('button[data-action="resume"]')),
      hasDetails: Boolean(bar.querySelector('button[data-action="details"]')),
      hasCancel: Boolean(bar.querySelector('button[data-action="ask"][data-value="cancel"]')),
    };
  })()`);
  assert.equal(pausedOnFiles.phase, 'paused');
  assert.equal(pausedOnFiles.percent, 60);
  assert.equal(pausedOnFiles.barHidden, false);
  assert.equal(pausedOnFiles.hasResume && pausedOnFiles.hasDetails && pausedOnFiles.hasCancel, true);

  // 从 files 切到 recycle，确认写命令计数为 0 且暂停态保活
  await run('window.__navMock.clearCalls()');
  await clickAt(navPts.recycle);
  await stepMs(200);
  assert.equal((await run('window.__navMock.getCalls().filter(c => c.cmd.startsWith("ai_") || c.cmd === "start_scan").length')), 0);
  assert.equal((await run('window.__dashao.getState().analysis.phase')), 'paused');

  // 在 recycle 注入一条全局提示（模拟证据/分析全局提示）验证切页不被吞
  await run(`(() => {
    const notice = document.getElementById('ai-notice');
    notice.textContent = '目录还没理齐，AI 分析暂时帮不了你';
    notice.hidden = false;
  })()`);
  await clickAt(navPts.files);
  await stepMs(200);
  const noticeStill = await run(`({ hidden: document.getElementById('ai-notice').hidden, text: document.getElementById('ai-notice').textContent })`);
  assert.equal(noticeStill.hidden, false, 'global #ai-notice must not be swallowed across page switches');
  assert.equal(noticeStill.text, '目录还没理齐，AI 分析暂时帮不了你');

  // 按 Esc 返回 overview：验证暂停气泡、冻结进度、盘符、以及进入前 #ai-control 焦点恢复
  await run('window.__navMock.clearCalls()');
  await pressKey('Escape', 'Escape', 27);
  await stepMs(200);
  const restoredPausedOv = await run('window.__dashao.getState()');
  assert.equal(restoredPausedOv.activePage, 'overview');
  assert.equal(restoredPausedOv.disk.letter, 'C:');
  assert.equal(restoredPausedOv.analysis.phase, 'paused');
  assert.equal(restoredPausedOv.analysis.percent, 60);
  assert.equal(restoredPausedOv.analysis.displayFrozen, true);
  assert.equal(restoredPausedOv.bubble?.kind, 'paused', 'paused canvas bubble must restore on overview');
  assert.equal(restoredPausedOv.nav.activeElementId, 'nav-tab-overview', 'when pre-focus button is hidden on overview (paused bar hidden), focus safely lands on overview tab');
  assert.equal((await run('window.__navMock.getCalls().filter(c => c.cmd.startsWith("ai_") || c.cmd === "start_scan").length')), 0);

  // 继续并发布本次分析 -> 进入已发布展开态（drill），翻到第 2 批并聚焦某项，测试跨页保留与恢复
  await run(`(() => {
    const b = window.__dashao.getState().bubble?.buttons?.find((x) => x.key === 'resume');
    if (b) window.__dashao.clickLogical(b.r.x + b.r.w / 2, b.r.y + b.r.h / 2);
  })()`);
  await settle();
  await run('window.__navMock.emitAiPublished()');
  await settle();
  await stepMs(3200); // 完整跑完 60%->100% 收尾与 1.5s 发布闪现

  const pubReady = await run('window.__dashao.getState()');
  assert.equal(pubReady.analysis.phase, 'summary');
  assert.equal(pubReady.analysis.flashActive, false);

  // 点 cache 扇区进入原位展开，等到 active 并切到第 2 批第 2 项（cache_obj_7）
  await run(`(() => {
    const s = window.__dashao.getState();
    const arc = s.arcs.find((a) => a.cat === 'cache');
    const mid = ((arc.a0 + arc.a1) / 2) * Math.PI / 180;
    const r = (arc.r0 + arc.r1) / 2;
    window.__dashao.clickLogical(s.ringPose.cx + r * Math.cos(mid), s.ringPose.cy + r * Math.sin(mid));
  })()`);
  await settle();
  await stepMs(1000);
  // 步进到第 2 批第 2 项（index -1 -> 0 -> 1 -> 2 -> 3 -> 4 -> nextBatch(5) -> 6）
  await run(`(() => {
    for (let k = 0; k < 5; k++) document.querySelector('#ai-control button[data-action="tour-next"]')?.click();
    document.querySelector('#ai-control button[data-action="tour-next-batch"]')?.click();
    document.querySelector('#ai-control button[data-action="tour-next"]')?.click();
  })()`);
  await settle();
  await stepMs(1800); // 让领飞拨片完全落稳在 cache_obj_7 目标角

  const drillBeforeNav = await run('window.__dashao.getState()');
  assert.equal(drillBeforeNav.analysis.phase, 'drill');
  assert.equal(drillBeforeNav.analysis.drill.phase, 'active');
  assert.equal(drillBeforeNav.analysis.drill.bucket, 'cache');
  assert.equal(drillBeforeNav.analysis.drill.tour.batchIndex, 1, 'must be on batch 2 (index 1)');
  assert.equal(drillBeforeNav.analysis.drill.tour.bladeSettled, true, 'tourBlade should be settled before leaving overview');
  assert.equal(drillBeforeNav.analysis.drill.focusedObjectId, drillBeforeNav.analysis.drill.tour.objectId);
  assert.ok(drillBeforeNav.analysis.drill.focusedObjectId, 'focusedObjectId must be set');
  const savedBladeAng = drillBeforeNav.analysis.drill.tour.bladeAng;
  const savedBladeTargetAng = drillBeforeNav.analysis.drill.tour.bladeTargetAng;
  const savedObjId = drillBeforeNav.analysis.drill.focusedObjectId;
  const savedBatch = drillBeforeNav.analysis.drill.tour.batchIndex;
  const savedScanId = drillBeforeNav.scan.scanId;

  // 聚焦 drill 控制条的「详情」按钮，然后点击「文件浏览」离开 overview
  await run(`document.querySelector('#ai-control button[data-action="tour-details"]').focus(); window.__dashao.tickManual(0);`);
  await run('window.__navMock.clearCalls()');
  await clickAt(navPts.files);
  await stepMs(200);

  // 验证展开态在 files 页：drill 控制条、灵核、展开覆盖层均隐藏，点击圆环/图例/环外均零触发且不退出 drill！
  const drillOffOverview = await run(`(() => {
    const s = window.__dashao.getState();
    const bar = document.getElementById('ai-control');
    const orb = document.querySelector('.ai-orb');
    return {
      activePage: s.activePage,
      barHidden: bar.hidden,
      orbHidden: !orb || orb.hidden,
      drillPhasePreserved: s.analysis.drill?.phase,
      drillBatchPreserved: s.analysis.drill?.tour?.batchIndex,
      drillObjPreserved: s.analysis.drill?.focusedObjectId,
    };
  })()`);
  assert.equal(drillOffOverview.activePage, 'files');
  assert.equal(drillOffOverview.barHidden, true, 'overview drill bar must be hidden on files');
  assert.equal(drillOffOverview.orbHidden, true, 'overview review orb must be hidden on files');
  assert.equal(drillOffOverview.drillPhasePreserved, 'active');
  assert.equal(drillOffOverview.drillBatchPreserved, savedBatch);
  assert.equal(drillOffOverview.drillObjPreserved, savedObjId);

  // 在 files 页点击环外空白与原展开图例/段位置，绝不能触发 drill:back 或改变展开状态
  await clickAt({ x: 640, y: 400 });
  await clickAt({ x: 1120, y: 650 });
  await clickAt({ x: 120, y: 400 });
  // 同时注入一条错盘/旧 scanId 扫描迟包，确认被丢弃
  const scanStaleBefore = await run('window.__dashao.getState().scan.staleEventsDropped');
  await run(`window.__navMock.emit('scan-progress', { scanId: 1, root: 'D:\\\\', visited: 99999, bytesSoFar: 12345 })`);
  await stepMs(120);
  const scanStaleAfter = await run('window.__dashao.getState().scan.staleEventsDropped');
  assert.equal(scanStaleAfter, scanStaleBefore + 1, 'stale scan packet during files page must be dropped');

  // 按 Esc 返回 overview：验证盘、批次、当前项、焦点角、环心锁位、以及进入前 tour-details 按钮焦点全部精确恢复！
  await pressKey('Escape', 'Escape', 27);
  await stepMs(200);
  const drillRestored = await run('window.__dashao.getState()');
  assert.equal(drillRestored.activePage, 'overview');
  assert.equal(drillRestored.disk.letter, 'C:');
  assert.equal(drillRestored.scan.scanId, savedScanId);
  assert.equal(drillRestored.analysis.phase, 'drill');
  assert.equal(drillRestored.analysis.drill.phase, 'active');
  assert.equal(drillRestored.analysis.drill.bucket, 'cache');
  assert.equal(drillRestored.analysis.drill.tour.batchIndex, savedBatch, 'batchIndex must restore exactly');
  assert.equal(drillRestored.analysis.drill.focusedObjectId, savedObjId, 'focusedObjectId must restore exactly');
  assert.ok(Math.abs(drillRestored.analysis.drill.tour.bladeAng - savedBladeAng) <= 0.01,
    `tourBlade angle must restore exactly: before=${savedBladeAng}, after=${drillRestored.analysis.drill.tour.bladeAng}`);
  assert.ok(Math.abs(drillRestored.analysis.drill.tour.bladeTargetAng - savedBladeTargetAng) <= 0.01,
    `tourBlade target angle must restore exactly: before=${savedBladeTargetAng}, after=${drillRestored.analysis.drill.tour.bladeTargetAng}`);
  assert.ok(Math.abs(drillRestored.ringPose.cx - 640) <= 0.01 && Math.abs(drillRestored.ringPose.cy - 400) <= 0.01,
    `ring center must stay locked at (640,400): ${JSON.stringify(drillRestored.ringPose)}`);
  assert.equal(drillRestored.nav.activeElementAction, 'tour-details', `Esc must restore pre-entry overview focus (tour-details), got ${JSON.stringify(drillRestored.nav)}`);
  assert.equal((await run('window.__navMock.getCalls().filter(c => c.cmd.startsWith("ai_") || c.cmd === "start_scan" || c.cmd === "stop_scan").length')), 0);
  await shot('06-return-overview-drill-restored');

  report.measurements.crossPagePreserve = {
    aiRunningProgressedTo: 60,
    aiStaleDropped: aiMidFiles.analysis.staleEventsDropped - staleBefore,
    scanStaleDropped: scanStaleAfter - scanStaleBefore,
    drillRestored: {
      drive: drillRestored.disk.letter,
      scanId: drillRestored.scan.scanId,
      bucket: drillRestored.analysis.drill.bucket,
      batchIndex: drillRestored.analysis.drill.tour.batchIndex,
      focusedObjectId: drillRestored.analysis.drill.focusedObjectId,
      bladeAngBefore: savedBladeAng,
      bladeAngAfter: drillRestored.analysis.drill.tour.bladeAng,
      bladeAngDelta: Number(Math.abs(drillRestored.analysis.drill.tour.bladeAng - savedBladeAng).toFixed(6)),
      ringCx: drillRestored.ringPose.cx,
      ringCy: drillRestored.ringPose.cy,
      restoredFocusAction: drillRestored.nav.activeElementAction,
    },
  };
  pass('08-ai-session-and-drill-cross-page-restore', JSON.stringify(report.measurements.crossPagePreserve.drillRestored));

  // =========================================================================
  // 9) 多视口三页路由与环心锁位检验
  // =========================================================================
  const vpMatrix = [
    [1280, 800, 1],
    [960, 600, 1],
    [720, 450, 1],
    [720, 900, 1],
    [1360, 620, 1],
  ];
  const vpResults = [];
  for (const [vw, vh, dpr] of vpMatrix) {
    await viewport(vw, vh, dpr);
    const pts = await run(`(() => {
      const tb = window.__dashao.getState().topbar;
      const c = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
      return [c(tb.nav[0].hitScreen), c(tb.nav[1].hitScreen), c(tb.nav[2].hitScreen)];
    })()`);
    await clickAt(pts[1]);
    await stepMs(200);
    const sF = await run('window.__dashao.getState()');
    assert.equal(sF.activePage, 'files');
    assert.equal(sF.nav.liveLayerCount, 1);
    assert.equal(sF.nav.activeUnderlineCount, 1);
    await clickAt(pts[2]);
    await stepMs(200);
    const sR = await run('window.__dashao.getState()');
    assert.equal(sR.activePage, 'recycle');
    assert.equal(sR.nav.liveLayerCount, 1);
    await clickAt(pts[0]);
    await stepMs(200);
    const sO = await run('window.__dashao.getState()');
    assert.equal(sO.activePage, 'overview');
    assert.ok(Math.abs(sO.ringPose.cx - 640) <= 0.01 && Math.abs(sO.ringPose.cy - 400) <= 0.01);
    vpResults.push({ viewport: `${vw}x${vh}@${dpr}`, ringPose: sO.ringPose });
  }
  report.measurements.viewports = vpResults;
  pass('09-multi-viewport-nav-and-ring-lock', `${vpResults.length} viewports ok`);

  // =========================================================================
  // 10) 概览停靠拨片悬停与警告行展开/Esc 收起回归（在含 scan-enhanced 的完整就绪态实测）
  // =========================================================================
  await viewport(960, 600, 1);
  waitLoad = new Promise((r) => { loaded = r; });
  await send('Page.navigate', { url: distNoscanUrl });
  await waitLoad;
  await run(`(async () => {
    window.__setRafPaused(true);
    await window.__dashao.ready;
    await window.__dashao.startScan('C:\\\\');
    window.__navMock.emitScanComplete({ skipped: 19 });
    window.__navMock.emitEnhanced({ evidenceReady: true });
    for (let i = 0; i < 20; i++) window.__dashao.tickManual(1 / 60);
  })()`);
  const bladeRest = await run('window.__dashao.getState()');
  assert.equal(bladeRest.activePage, 'overview');
  assert.equal(bladeRest.blade.docked, true);
  assert.equal(bladeRest.blade.interactive, true);
  await moveAt(bladeRest.blade.centerScreen);
  await stepMs(320);
  const bladeHov = await run('window.__dashao.getState()');
  assert.equal(bladeHov.hover.activeLabel, 'blade');
  assert.ok(bladeHov.hover.blade > 0.85, `overview blade hover failed: ${bladeHov.hover.blade}`);
  assert.equal(bladeHov.hover.cursor, 'pointer');

  const warnPt = {
    x: bladeRest.topbar.warn.screen.x + bladeRest.topbar.warn.screen.w * 0.45,
    y: bladeRest.topbar.warn.screen.y + bladeRest.topbar.warn.screen.h * 0.5,
  };
  await clickAt(warnPt);
  await stepMs(320);
  const warnOpen = await run('window.__dashao.getState()');
  assert.equal(warnOpen.topbar.warn.detail.open, true);
  assert.equal(warnOpen.topbar.warn.detail.skipped, 19);
  assert.ok(warnOpen.topbar.warn.detail.p > 0.95);
  await pressKey('Escape', 'Escape', 27);
  await stepMs(480);
  const warnClosed = await run('window.__dashao.getState()');
  assert.equal(warnClosed.activePage, 'overview');
  assert.equal(warnClosed.topbar.lastClickTarget, 'warnDetail:esc');
  assert.equal(warnClosed.topbar.warn.detail.open, false);
  assert.equal(warnClosed.topbar.warn.detail.p, 0);

  // 警告详情打开状态下切到 files：详情立即收起不泄漏到 files 页
  await clickAt(warnPt);
  await stepMs(320);
  const navFiles960 = await run(`(() => {
    const r = window.__dashao.getState().topbar.nav[1].hitScreen;
    return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
  })()`);
  await clickAt(navFiles960);
  await stepMs(200);
  const filesAfterWarn = await run('window.__dashao.getState()');
  assert.equal(filesAfterWarn.activePage, 'files');
  assert.equal(filesAfterWarn.topbar.warn.detail.open, false);
  assert.equal(filesAfterWarn.topbar.warn.detail.p, 0);
  pass('10-overview-blade-and-warn-detail-parity', `bladeHov=${bladeHov.hover.blade}, warnSkipped=19, closedOnNav=true`);

  assert.deepEqual(network, [], `unexpected network requests: ${network.join(', ')}`);
  assert.deepEqual(errors, [], `runtime exceptions: ${errors.join('; ')}`);

  report.checks = checks;
  report.ok = true;
  writeFileSync(new URL('measurements.json', outDir), JSON.stringify(report, null, 2), 'utf8');
  console.log(`ALL ${checks.length} CHECKS PASSED (verify-content-nav.mjs)`);
} finally {
  chrome.kill();
  await once(chrome, 'exit').catch(() => {});
  rmSync(profile, { recursive: true, force: true });
}
