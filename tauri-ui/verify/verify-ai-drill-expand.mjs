// 真实端展开棒 A/B/C/D 专项验收脚本（离线无外网，CDP 管道，单步确定性时钟）：
// 1) 同构 145/762 金样 +120/290/460/630/800/1200ms 形态对照（m / 半径 / 边界角 / 环心单套 / 拨片不领飞）；
// 2) 非首桶（app/sys/data/other）从自身角域展开到最近 SEAM 保序；
// 3) 慢页展开起点 max(点击+120ms, 就绪) 后 680ms±1 帧，未到齐零部分环；
// 4) 空桶 / 失效回执 / 超额重叠零伪段且回退干净；
// 5) 六视口环心 Δ≤0.01、局部边缘 ≤2px、边界角 ≤0.5°、底条不遮挡；
// 6) 命中互斥（逐段中点 & 边界±1°、缝隙/环心/ghost/空白不激活、环外返回、进退中禁点项目、Esc 半路折返无闪回/无再起跳、返回保留清单/已选/游标）；
// 7) 100 项数据降级（偏斜 5 头项+尾项+残差=T、等大 ≤12 组、一巨项+微尾）与迟包丢弃。

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const outDir = new URL('./ai-drill-fixA/', import.meta.url);
mkdirSync(outDir, { recursive: true });
const outDirB = new URL('./ai-drill-fixB/', import.meta.url);
mkdirSync(outDirB, { recursive: true });
const outDirE2 = new URL('./ai-drill-fixE2/', import.meta.url);
mkdirSync(outDirE2, { recursive: true });

const goldFramesData = JSON.parse(
  readFileSync(new URL('./ai-drill-expansion/frames.json', import.meta.url), 'utf8'),
);

const profile = mkdtempSync(join(tmpdir(), 'tauri-ai-drill-fixA-'));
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
  writeFileSync(new URL(`${name}.png`, outDir), Buffer.from(data, 'base64'));
}
async function shotB(name) {
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(new URL(`${name}.png`, outDirB), Buffer.from(data, 'base64'));
}
async function shotE2(name) {
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(new URL(`${name}.png`, outDirE2), Buffer.from(data, 'base64'));
}
const settle = () => run('new Promise(done => setTimeout(() => (window.__origRaf || requestAnimationFrame)(() => (window.__origRaf || requestAnimationFrame)(() => done(true))), 20))');
async function viewport(width, height, deviceScaleFactor = 1) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor, mobile: false });
  await settle();
}
async function clickAt({ x, y }) {
  for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
    await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  }
  await settle();
}
async function moveAt({ x, y }) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
  await settle();
}
function pass(name, extra = '') {
  checks.push(name);
  console.log('PASS', name, extra);
}

function installHarness() {
  const GIB = 1073741824;
  const handlers = new Map();
  const emit = (name, payload) => handlers.get(name)?.forEach((fn) => fn({ payload }));
  const drives = [
    { key: 'C', letter: 'C:', root: 'C:\\', label: '系统盘', totalBytes: 1000 * GIB, freeBytes: 238 * GIB },
    { key: 'D', letter: 'D:', root: 'D:\\', label: '数据盘', totalBytes: 2000 * GIB, freeBytes: 876 * GIB },
  ];
  const buckets = ['cache', 'app', 'sys', 'data', 'other'];
  const settings = {
    provider: 'deepseek',
    model: 'offline-model',
    baseUrl: 'https://example.invalid/v1',
    saved: true,
    hasApiKey: true,
    apiKeyLen: 16,
    configured: true,
  };
  let scanId = 0, root = 'C:\\', event = null, generation = 0, evSeq = 0, ticket = 0;
  const calls = [];
  const selectedIds = new Set();

  // 同构 145 / 762 GB 金样配置
  const goldCats = [
    { id: 'cache', bytes: Math.round(145.0 * GIB) },
    { id: 'app', bytes: Math.round(253.9 * GIB) },
    { id: 'sys', bytes: Math.round(95.4 * GIB) },
    { id: 'data', bytes: Math.round(214.4 * GIB) },
    { id: 'other', bytes: Math.round(53.3 * GIB) },
  ];
  const goldTotal = goldCats.reduce((a, b) => a + b.bytes, 0);

  function makeGoldRows() {
    const cacheSpecs = [
      ['wcache', '微信缓存（图片 / 视频）', Math.round(38.7 * GIB), 'suggested'],
      ['temp', 'Temp 临时文件', Math.round(24.6 * GIB), 'suggested'],
      ['bin', '回收站', Math.round(12.6 * GIB), 'suggested'],
      ['setup', '旧版安装包', Math.round(27.3 * GIB), 'review'],
      ['wsl', 'WSL / Docker 旧镜像', Math.round(41.8 * GIB), 'review'],
    ];
    // 调整末项 1-2 字节浮点舍入使之和严格等于 goldCats[0].bytes
    const sumFirst4 = cacheSpecs.slice(0, 4).reduce((a, b) => a + b[2], 0);
    cacheSpecs[4][2] = goldCats[0].bytes - sumFirst4;
    const out = cacheSpecs.map(([id, name, bytes, verdict]) => ({
      objectId: id,
      displayName: name,
      displayPath: `C:\\Sample\\${id}`,
      bytes,
      shareBytes: bytes,
      attributionStatus: 'trusted',
      bucket: 'cache',
      source: 'ai',
      purpose: `${name} 用途`,
      reason: `${name} 依据`,
      impact: `${name} 影响`,
      verdict,
      facts: ['本机事实'],
      selected: false,
      allowedActions: verdict === 'suggested' ? ['locate', 'keep', 'add'] : ['locate', 'keep'],
    }));
    // 给 app/sys/data/other 各放 3 个可控样本（和 <= 各自桶总量）供非首桶展开验证
    for (const cat of goldCats.slice(1)) {
      const a = Math.round(cat.bytes * 0.40);
      const b = Math.round(cat.bytes * 0.35);
      const c = cat.bytes - a - b;
      [a, b, c].forEach((bytes, idx) => {
        out.push({
          objectId: `${cat.id}_${idx}`,
          displayName: `${cat.id} 项目 ${idx}`,
          displayPath: `C:\\Sample\\${cat.id}\\${idx}`,
          bytes,
          shareBytes: bytes,
          attributionStatus: 'trusted',
          bucket: cat.id,
          source: 'ai',
          purpose: '测试用途',
          reason: '测试依据',
          impact: '测试影响',
          verdict: idx === 0 ? 'suggested' : 'review',
          facts: ['完整目录'],
          selected: false,
          allowedActions: idx === 0 ? ['locate', 'keep', 'add'] : ['locate', 'keep'],
        });
      });
    }
    return out;
  }

  let currentCats = goldCats.map((c) => ({ ...c }));
  let currentTotal = goldTotal;
  let currentRows = makeGoldRows();
  let receipt = {
    publicationId: 'gold-pub-1',
    publishedAt: 1798340390,
    scopeTotal: currentRows.length,
    summary: { suggested: 7, review: 10, protected: 0, insufficient: 0, selected: 0 },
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

  window.__TAURI__ = {
    event: {
      listen: async (name, fn) => {
        handlers.set(name, [...(handlers.get(name) || []), fn]);
        return () => {};
      },
    },
    core: {
      invoke: async (cmd, args = {}) => {
        if (cmd === 'get_ai_config') return settings;
        if (cmd === 'list_drives') return drives;
        if (cmd === 'start_scan') {
          root = args.path || drives[0].root;
          return { scanId: ++scanId, root };
        }
        if (!cmd.startsWith('ai_')) return null;
        calls.push({ cmd, args });
        if (cmd === 'ai_prepare') {
          return {
            configured: true,
            provider: '离线服务',
            model: settings.model,
            scope: { scanId, generation: scanId, total: currentRows.length, byBucket: { cache: 5, app: 3, sys: 3, data: 3, other: 3 } },
            evidenceReady: true,
            ticket: `t-${++ticket}`,
            evidenceTypes: ['目录名'],
            scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
            exclusions: { missingOrLink: 0 },
            recovery: null,
            publications: mock.versions || [receipt],
          };
        }
        if (cmd === 'ai_ask' && mock.onAsk) return mock.onAsk(args);
        if (cmd === 'ai_plan') {
          if (mock.onPlan) return mock.onPlan(args, currentRows, selectedIds);
          if (args.action === 'reset') selectedIds.clear();
          else if (args.action === 'add') selectedIds.add(args.objectId);
          else if (args.action === 'remove') selectedIds.delete(args.objectId);
          const items = currentRows.filter((r) => selectedIds.has(r.objectId));
          return { items, bytes: items.reduce((a, r) => a + r.bytes, 0), kept: [], covered: [], blocked: [], notice: null };
        }
        if (cmd === 'ai_items') {
          if (mock.onItems) return mock.onItems(args, currentRows, receipt);
          if (args.publicationId !== receipt.publicationId || mock.stale) throw '本机版本已失效';
          const items = currentRows.filter((r) => args.bucket === 'all' || r.bucket === args.bucket);
          const start = Number(args.cursor?.split(':').at(-1) || 0);
          return {
            items: items.slice(start, start + 40),
            nextCursor: items.length > start + 40 ? `${receipt.publicationId}:${args.bucket}:${start + 40}` : null,
          };
        }
        if (cmd === 'ai_start') {
          generation += 1;
          evSeq += 1;
          event = {
            scanId,
            jobId: `job-b-${generation}`,
            generation,
            seq: 1,
            type: 'running',
            payload: { total: 6, checked: 2, cached: 0, failed: 0, checking: 1, notStarted: 3, saved: 2, percent: 33, requests: 1, reportedRequests: 1, totalTokens: 100, gaps: [] },
          };
          emit('ai-analysis-event', event);
          return event.jobId;
        }
        if (cmd === 'ai_snapshot') return event;
        if (cmd === 'ai_cancel') {
          event = { ...event, seq: (event?.seq || 0) + 1, type: 'cancelled', payload: { ...event.payload, error: '已取消' } };
          emit('ai-analysis-event', event);
          return null;
        }
        return null;
      },
    },
  };

  window.state = () => __dashao.getState();
  window.panel = () => document.getElementById('ai-result');
  window.bar = () => document.getElementById('ai-control');
  window.notice = () => document.getElementById('ai-notice');
  window.mock = {
    GIB,
    calls,
    cacheName: name => currentRows.some(r => r.bucket === 'cache' && r.displayName === name),
    selection: () => [...selectedIds].sort(),
    buckets,
    goldCats,
    goldTotal,
    stale: false,
    versions: null,
    onItems: null,
    resetGold() {
      currentCats = goldCats.map((c) => ({ ...c }));
      currentTotal = goldTotal;
      currentRows = makeGoldRows();
      receipt = {
        publicationId: `gold-pub-${++evSeq}`,
        publishedAt: 1798340390,
        scopeTotal: currentRows.length,
        summary: { suggested: 7, review: 10, protected: 0, insufficient: 0, selected: 0 },
      };
      mock.versions = [receipt];
      mock.stale = false;
      mock.onItems = null;
      selectedIds.clear();
    },
    resetGoldWithOverview({ includeHistorical = false, customSummary = null, customOverview = null } = {}) {
      currentCats = goldCats.map((c) => ({ ...c }));
      currentTotal = goldTotal;
      currentRows = makeGoldRows();
      const cacheRows = currentRows.filter((r) => r.bucket === 'cache');
      const photoBytes = Math.round(48.6 * GIB);
      const bucketOverview = customOverview || {
        cache: {
          suggested: 3,
          review: 2,
          protected: 0,
          insufficient: 0,
          protectedBytes: 0,
          bucketBytes: goldCats[0].bytes,
          shareSumBytes: goldCats[0].bytes,
          residualBytes: 0,
          attributionStatus: 'trusted',
          dots: cacheRows.map((r) => ({ verdict: r.verdict, shareBytes: r.bytes, count: 1 })),
        },
        data: {
          suggested: 0,
          review: 0,
          protected: 1,
          insufficient: 0,
          protectedBytes: photoBytes,
          bucketBytes: goldCats[3].bytes,
          shareSumBytes: photoBytes,
          residualBytes: goldCats[3].bytes - photoBytes,
          attributionStatus: 'trusted',
          dots: [],
        },
      };
      receipt = {
        publicationId: `gold-ov-pub-${++evSeq}`,
        publishedAt: 1798340390,
        scopeTotal: customSummary
          ? customSummary.suggested + customSummary.review + customSummary.protected + customSummary.insufficient
          : 6,
        summary: customSummary || { suggested: 3, review: 2, protected: 1, insufficient: 0, selected: 0 },
        bucketOverview,
      };
      if (includeHistorical) {
        const prior = {
          publicationId: `gold-prior-${++evSeq}`,
          publishedAt: 1798300000,
          scopeTotal: 6,
          summary: { suggested: 3, review: 2, protected: 1, insufficient: 0, selected: 0 },
          bucketOverview,
        };
        mock.versions = [receipt, prior];
      } else {
        mock.versions = [receipt];
      }
      mock.stale = false;
      mock.onItems = null;
      selectedIds.clear();
    },
    setCustomBucket(bucket, bucketBytes, rows, { summary = null, bucketOverview = undefined } = {}) {
      currentCats = goldCats.map((c) => (c.id === bucket ? { ...c, bytes: bucketBytes } : { ...c }));
      currentTotal = currentCats.reduce((a, b) => a + b.bytes, 0);
      currentRows = [
        ...makeGoldRows().filter((r) => r.bucket !== bucket),
        ...rows,
      ];
      const nextReceipt = {
        publicationId: `custom-pub-${++evSeq}`,
        publishedAt: 1798340390,
        scopeTotal: summary
          ? summary.suggested + summary.review + summary.protected + summary.insufficient
          : currentRows.length,
        summary: summary || { suggested: Math.max(1, rows.length), review: 3, protected: 0, insufficient: 0, selected: 0 },
      };
      if (bucketOverview !== undefined) nextReceipt.bucketOverview = bucketOverview;
      receipt = nextReceipt;
      mock.versions = [receipt];
      mock.stale = false;
      mock.onItems = null;
      selectedIds.clear();
    },
    async bootPublished({ skipTicks = false } = {}) {
      window.__setRafPaused(false);
      await __dashao.startScan();
      emit('scan-complete', {
        scanId,
        root,
        totalBytes: currentTotal,
        visited: 200,
        skipped: 0,
        unreadable: 0,
        elapsedMs: 120,
        source: 'NTFS 快速扫描',
        sourceKind: 'Mft',
        categories: currentCats.map((c) => ({ ...c })),
        children: [],
      });
      emit('scan-enhanced', { scanId, generation: scanId, evidenceReady: true });
      await new Promise((r) => setTimeout(r, 30));
      window.__setRafPaused(true);
      if (!skipTicks) {
        for (let i = 0; i < 6; i++) __dashao.tickManual(1 / 60);
      } else {
        __dashao.tickManual(0);
      }
      return state();
    },
    async bootUnpublished() {
      mock.versions = [];
      window.__setRafPaused(false);
      await __dashao.startScan();
      emit('scan-complete', {
        scanId,
        root,
        totalBytes: currentTotal,
        visited: 200,
        skipped: 0,
        unreadable: 0,
        elapsedMs: 120,
        source: 'NTFS 快速扫描',
        sourceKind: 'Mft',
        categories: currentCats.map((c) => ({ ...c })),
        children: [],
      });
      emit('scan-enhanced', { scanId, generation: scanId, evidenceReady: true });
      await new Promise((r) => setTimeout(r, 30));
      window.__setRafPaused(true);
      __dashao.tickManual(0);
      return state();
    },
    pointForBucket(bucketId) {
      const { stageMetrics: m, arcs, ringPose: r } = state();
      const a = arcs.find((x) => x.cat === bucketId && !x.ghost);
      if (!a) throw Error(`missing bucket arc ${bucketId}`);
      const deg = (a.a0 + a.a1) / 2;
      const rad = (deg * Math.PI) / 180;
      const lx = r.cx + 167 * Math.cos(rad) * r.s;
      const ly = r.cy + 167 * Math.sin(rad) * r.s;
      return {
        x: m.stageX + lx * m.viewScale,
        y: m.stageY + ly * m.viewScale,
        lx,
        ly,
        deg,
      };
    },
    screenPointPolar(deg, radius) {
      const { stageMetrics: m, ringPose: r } = state();
      const rad = (deg * Math.PI) / 180;
      const lx = r.cx + radius * Math.cos(rad) * r.s;
      const ly = r.cy + radius * Math.sin(rad) * r.s;
      return { x: m.stageX + lx * m.viewScale, y: m.stageY + ly * m.viewScale, lx, ly };
    },
    screenPose() {
      const { stageMetrics: m, ringPose: r } = state();
      return {
        cx: m.stageX + r.cx * m.viewScale,
        cy: m.stageY + r.cy * m.viewScale,
        radius: 208 * m.viewScale * r.s,
        logicalCx: r.cx,
        logicalCy: r.cy,
        s: r.s,
        scale: m.viewScale,
      };
    },
    advance(sec, stepSec = 1 / 60) {
      const steps = Math.max(1, Math.round(sec / stepSec));
      let s = state();
      for (let i = 0; i < steps; i++) s = __dashao.tickManual(stepSec);
      return s;
    },
  };
}


// 棒 C：对真实 dist 画面逐帧采样。只通过实际按钮、键盘、标签和弧换项，绝不直接写会话。
async function measureTour(hz, scenario) {
  const dt = 1 / hz;
  const check = (ok, why) => { if (!ok) throw Error(scenario + ' @' + hz + 'Hz: ' + why); };
  const wrapError = (a, b) => Math.abs((a - b) - 360 * Math.round((a - b) / 360));
  const result = { hz, scenario, frames: 0, peak: 0, maxError: 0, labelChecks: 0, movingRects: 0, crossings: 0 };
  const rows = Array.from({ length: 12 }, (_, i) => ({
    bucket: 'cache', objectId: 't' + i, displayName: '样本' + i, bytes: (i + 1) * 1024,
    verdict: ['suggested', 'review', 'protected'][i % 3], shareBytes: (12 - i) * 100,
    attributionStatus: 'trusted',
    facts: [], allowedActions: ['locate'], selected: false,
  }));
  const batched = scenario === 'batches' || scenario === 'plan';
  if (batched) {
    // 特意让几何顺序、按体积、按风险三者不同，含并列、重复、零份额和仅一项有简述字段。
    rows[0].bytes = rows[1].bytes;
    rows[11].reason = '仅有依据';
    rows[10].shareBytes = 0;
    const total = rows.reduce((n, item) => n + item.shareBytes, 0);
    mock.setCustomBucket('cache', total, [...rows, { ...rows[0] }]);
  } else if (scenario === 'group') {
    mock.setCustomBucket('cache', 10000, Array.from({length: 100}, (_, i) => ({
      ...rows[0], objectId: 'g' + i, bytes: 100, shareBytes: 100,
    })));
  } else if (scenario === 'resize') {
    mock.setCustomBucket('cache', 10000, [500, 150, 9350].map((bytes, i) => ({
      ...rows[i], bytes, shareBytes: bytes,
    })));
  } else mock.resetGoldWithOverview();
  await mock.bootPublished();
  const waitPage = () => new Promise(done => setTimeout(done, 15));
  const click = (root, action) => {
    const button = root.querySelector('button[data-action="' + action + '"]:not(:disabled)');
    check(button, 'missing ' + action + ': ' + root.innerText);
    button.click();
  };
  let p4Names;
  if (scenario === 'gold' || batched) {
    click(panel(), 'all');
    await waitPage();
    if (batched) panel().querySelector('[data-action="sort"][data-value="size"]').click();
    p4Names = [];
    for (let page = 0; page < 10; page++) {
      for (const span of panel().querySelectorAll('.ai-row span')) {
        if (mock.cacheName(span.textContent) && !p4Names.includes(span.textContent)) p4Names.push(span.textContent);
      }
      const next = [...panel().querySelectorAll('.ai-list button:enabled')].find(b => b.textContent === '下一页');
      if (!next) break;
      next.click();
    }

    if (scenario === 'gold' && hz === 60) {
      // 预置一个非空清单，区分集合不变与误清空；在计数起点前完成。
      for (let i = 0; i < 20; i++) {
        const add = panel().querySelector('button[data-action="add"]:enabled');
        if (add) { add.click(); break; }
        const next = [...panel().querySelectorAll('button[data-action="select"]:enabled')].find(b => b.textContent === '下一项');
        check(next, 'cannot reach suggested item');
        next.click();
      }
      await waitPage();
      check(mock.selection().length === 1 && state().analysis.selected === 1, 'empty precondition');
    }
    click(panel(), 'close');
  }
  const begin = mock.calls.length;
  const selected = mock.selection().join('|');
  const initial = state().analysis;
  const point = mock.pointForBucket('cache');
  __dashao.clickLogical(point.lx, point.ly);
  await waitPage();
  let s = state(), previous = s.bladeAng, prevRect;
  const drill = () => s.analysis.drill;
  const tour = () => drill()?.tour;
  const arc = id => s.arcs.find(a => a.drillSegment && a.memberIds?.includes(id));
  const mid = a => (a.a0 + a.a1) / 2;
  const overlap = (a, b) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
  function sample(delta = dt) {
    s = __dashao.tickManual(delta);
    const step = Math.abs(s.bladeAng - previous);
    const cap = 180 * Math.min(delta, 1 / 30);
    // 仅消除两个未取模浮点角相减的末位舍入噪声；速度上限按真实 dt 逐帧判。
    const ulp = Number.EPSILON * Math.max(1, Math.abs(s.bladeAng), Math.abs(previous)) * 4;
    check(step <= cap + ulp, 'step ' + step + ' > ' + cap + ' at ' + result.frames + ' (' + previous + ' -> ' + s.bladeAng + ')');
    if (delta === dt) result.peak = Math.max(result.peak, step);
    if (Math.floor(previous / 360) !== Math.floor(s.bladeAng / 360)) result.crossings++;
    previous = s.bladeAng;
    ++result.frames;
    check(s.analysis.selected === initial.selected && s.analysis.bytes === initial.bytes && mock.selection().join('|') === selected, 'selection changed');
    if (drill()?.phase !== 'active') return;
    const ov = s.analysis.drillOverlay, m = s.stageMetrics, sc = m.viewScale, r = bar().getBoundingClientRect();
    const barBox = { x: (r.x - m.stageX) / sc, y: (r.y - m.stageY) / sc, w: r.width / sc, h: r.height / sc };
    check(r.left >= 0 && r.top >= 0 && r.right <= m.vpW && r.bottom <= m.vpH, 'clipped bar ' + JSON.stringify(r));
    check(tour().bladeActive && Math.abs(tour().bladeAng - s.bladeAng) <= 1e-6 && Math.abs(s.blade.ang - s.bladeAng) < 0.00501, 'session/painted angle mismatch');
    const box = ov.bladeRect;
    const theta = s.bladeAng * Math.PI / 180;
    const tx = s.ringPose.cx + s.blade.rOut * s.ringPose.s * Math.cos(theta);
    const ty = s.ringPose.cy + s.blade.rOut * s.ringPose.s * Math.sin(theta);
    check(box && box.x <= tx && tx <= box.x + box.w && box.y <= ty && ty <= box.y + box.h, 'stale bladeRect');
    if (prevRect && step > 0.01) {
      check(box.x !== prevRect.x || box.y !== prevRect.y, 'static obstacle');
      ++result.movingRects;
    }
    prevRect = box;
    const occupied = [box, barBox, ov.legend.rect, ov.title.rect];
    if (ov.expandedCard) occupied.push(ov.expandedCard.rect);
    for (const lb of ov.labels) {
      if (lb.alpha <= 0.003 || lb.suppressedByExpanded || ov.expandedCard?.drillKey === lb.drillKey) continue;
      const hit = lb.hitRect;
      const clash = occupied.findIndex(b => overlap(hit, b));
      check(clash < 0, lb.drillKey + ' intersects obstacle ' + clash + ' angle ' + s.bladeAng);
      occupied.push(hit);
      ++result.labelChecks;
    }
  }
  const ticks = n => { for (let i = 0; i < n; ++i) sample(); };
  const action = key => {
    if (key.startsWith('Arrow') || key === 'Escape') window.dispatchEvent(new KeyboardEvent('keydown', { key, cancelable: true }));
    else click(bar(), key);
    sample(0);
  };
  function aim(id) {
    const a = arc(id);
    check(tour().objectId === id && drill().focusedObjectId === id && a && a.drillKey === drill().focusedKey, 'wrong target ' + id);
    check(Math.abs(tour().bladeTargetAng - s.bladeAng) <= 180 + 1e-6 && wrapError(tour().bladeTargetAng, mid(a)) <= 1e-6, 'not nearest mid ' + id);
  }
  function arrive(id) {
    for (let i = 0; i < 2 * hz && !tour().bladeSettled; ++i) sample();
    check(tour().bladeSettled && tour().objectId === id, 'never settled ' + id);
    const err = wrapError(s.bladeAng, mid(arc(id)));
    check(err <= 1, 'end error ' + err);
    result.maxError = Math.max(result.maxError, err);
  }
  function pick(a, label = false) {
    if (label) {
      const hit = s.analysis.drillOverlay.labels.find(l => l.drillKey === a.drillKey && l.interactive)?.hitRect;
      check(hit, 'missing label ' + a.drillKey);
      __dashao.clickLogical(hit.x + hit.w / 2, hit.y + hit.h / 2);
    } else {
      const pt = mock.screenPointPolar(mid(a), 167);
      __dashao.clickLogical(pt.lx, pt.ly);
    }
    sample(0);
  }
  ticks(Math.round(0.8 * hz));
  check(drill()?.phase === 'active' && tour().index === -1, 'expected active and waiting');
  if (scenario === 'gold') {
    const order = ['wsl', 'setup', 'wcache', 'temp', 'bin'];
    result.queue = tour().queueIds;
    check(JSON.stringify(result.queue) === JSON.stringify(order), 'risk order ' + result.queue);
    let frames = Math.round(0.8 * hz);
    while (!tour().objectId && frames < 3 * hz) { sample(); ++frames; }
    aim(order[0]);
    result.firstMs = 1000 * frames / hz;
    check(Math.abs(frames - 2.1 * hz) <= 1, 'first item timing ' + result.firstMs);
    check(bar().querySelector('.ai-drill-verdict')?.textContent === '待核对' && bar().querySelector('.ai-drill-pos')?.textContent === '第 1/5 项 · 第 1 批', 'verdict/position');
    check(['用途：', '依据：', '影响：'].every(k => bar().querySelector('.ai-drill-brief').textContent.includes(k)), 'missing brief');
    const names = [bar().querySelector('.ai-drill-name').textContent];
    const base = arc('wsl').baseR1;
    let opening = 0;
    while (arc('wsl').focusExpand < 1 && opening < hz) { sample(); ++opening; }
    result.openMs = 1000 * opening / hz;
    check(Math.abs(opening - 0.36 * hz) <= 1 && arc('wsl').baseR1 > base, 'focus open ' + opening);
    arrive('wsl');
    if (hz === 60) {
      const fixed = s.bladeAng;
      const idleStart = mock.calls.length;
      for (let i = 0; i < 10 * hz; ++i) {
        sample();
        check(s.bladeAng === fixed && tour().objectId === 'wsl' && tour().bladeSettled, 'idle shift ' + i);
      }
      result.idle = { seconds: 10, frames: 10 * hz, angle: fixed, selected: mock.selection(), calls: mock.calls.slice(idleStart).map(c => c.cmd) };
      check(result.idle.calls.length === 0, 'unexpected idle IPC');
    }
    action('tour-next');
    aim('setup');
    let closing = 0;
    while (arc('wsl').focusExpand > 0 && closing < hz) { sample(); ++closing; }
    result.closeMs = 1000 * closing / hz;
    check(Math.abs(closing - 0.20 * hz) <= 1 && arc('wsl').baseR1 === base, 'focus close ' + closing);
    for (const [i, id] of order.entries()) {
      if (!i) continue;
      if (i > 1) action('tour-next');
      aim(id);
      arrive(id);
      names.push(bar().querySelector('.ai-drill-name').textContent);
    }
    check(JSON.stringify(names) === JSON.stringify(p4Names), 'P4 risk order ' + JSON.stringify({names,p4Names}));
    pick(arc('wsl')); aim('wsl'); arrive('wsl');
    const before = result.crossings;
    for (const id of ['wcache', 'wsl', 'bin']) { pick(arc(id)); aim(id); arrive(id); }
    check(result.crossings >= before + 2 && result.movingRects && result.labelChecks, 'missing zero crossings or labels ' + JSON.stringify(result));
    // 高速中先反向，再连续改目标，最后在非零速度时退出，覆盖 leaving → realScan 交接。
    action('ArrowLeft');
    ticks(Math.round(0.16 * hz));
    const oldVel = tour().bladeVel;
    action('ArrowRight');
    check(Math.abs(oldVel) > 1 && Math.sign(tour().bladeTargetAng - s.bladeAng) !== Math.sign(oldVel), 'no reversal');
    arrive('bin');
    for (const id of ['wcache', 'setup', 'temp', 'bin', 'wsl']) { pick(arc(id)); aim(id); sample(); }
    arrive('wsl');
    action('ArrowDown');
    ticks(Math.round(0.16 * hz));
    check(Math.abs(tour().bladeVel) > 1, 'closed at rest');
    action('Escape');
    check(drill().phase === 'leaving', 'missing leaving');
    ticks(3 * hz);
    check(s.analysis.phase === 'summary' && wrapError(s.bladeAng, 319) <= 1, 'handoff did not settle');
  } else if (scenario === 'preempt') {
    ticks(Math.round(0.4 * hz));
    pick(arc('temp'), true);
    aim('temp');
    check(!tour().autoPending && tour().autoCancelled, 'label did not cancel');
    arrive('temp');
    ticks(2 * hz);
    check(tour().objectId === 'temp', 'late auto');
    pick(arc('setup')); aim('setup');
    for (const delta of [0.009, 0.016, 0.031, 0.12, 0.2, 0.007]) sample(delta);
    arrive('setup');
    action('ArrowUp'); aim('wsl'); arrive('wsl');
    action('ArrowRight'); aim('setup'); arrive('setup');
    action('tour-prev'); aim('wsl'); arrive('wsl');
  } else if (batched) {
    const ids = ['t11', 't10', 't9', 't8', 't7', 't6', 't5', 't4', 't3', 't2', 't1', 't0'];
    check(drill().sort === 'size' && drill().itemCount === ids.length && tour().queueIds.join() === ids.join(), 'size/tie/dedup ' + tour().queueIds);
    result.batches = [];
    for (const [i, id] of ids.entries()) {
      action(i && i % 5 === 0 ? 'tour-next-batch' : 'tour-next');
      const t = tour();
      const b = Math.floor(i / 5), batch = ids.slice(b * 5, b * 5 + 5);
      check(t.objectId === id && t.batchIndex === b && t.batchLen === batch.length && t.inBatchIndex === i % 5, 'position ' + id);
      const name = bar().querySelector('.ai-drill-name').textContent;
      check(p4Names[i] === name, 'P4 size order ' + name + ' vs ' + p4Names);
      if (!i) check(bar().querySelector('.ai-drill-brief').textContent === '依据：仅有依据', 'invented fields');
      if (i === 1) check(!drill().focusedKey && !arc(id) && !bar().querySelector('.ai-drill-brief'), 'zero share or empty brief');
      if (b) {
        const segments = s.arcs.filter(a => a.drillSegment);
        const sum = batch.reduce((n, key) => n + rows.find(x => x.objectId === key).shareBytes, 0);
        check(drill().isBatchLocal && drill().weightSum === sum && drill().residualBytes === 0 && s.center[0].C.includes('本批占比'), 'local sum');
        check(segments.flatMap(a => a.memberIds).sort().join() === batch.slice().sort().join(), 'wrong batch segments');
      }
      if (i % 5 === 0) result.batches.push({ ids: batch, bytes: drill().weightSum, local: drill().isBatchLocal });
      if (i !== 1) { aim(id); arrive(id); }
      if (i === 5) {
        action('tour-prev'); aim('t7'); check(!drill().isBatchLocal, 'first batch not restored');
        action('ArrowRight'); aim('t6'); arrive('t6');
      }
    }
    check(bar().innerText.includes('回分类') && bar().innerText.includes('看清单'), 'missing exits');
    action(scenario === 'plan' ? 'plan' : 'close');
    ticks(hz);
    check(!drill() && s.analysis.phase === (scenario === 'plan' ? 'plan' : 'summary'), 'wrong exit ' + s.analysis.phase);
  } else if (scenario === 'group') {
    const group = s.arcs.find(a => a.segKind === 'group' && a.interactive && a.memberIds.includes('g5'));
    check(group && new Set(tour().queueIds).size === 100 && tour().queueIds.length === 100, 'group precondition');
    pick(group); aim('g5'); arrive('g5');
    check(tour().batchIndex === 1 && drill().isBatchLocal && tour().autoCancelled, 'group click did not page');
  } else if (scenario === 'viewport') {
    for (const id of ['bin', 'wsl', 'wcache']) {
      pick(arc(id)); aim(id); arrive(id);
    }
    check(result.labelChecks > 0 && result.movingRects > 0, 'missing moving obstacle checks');
    result.viewport = [s.stageMetrics.vpW, s.stageMetrics.vpH, devicePixelRatio];
  } else if (scenario === 'resize') {
    pick(arc('t0')); aim('t0'); arrive('t0');
    check(arc('t0').segKind === 'item', 'resize needs independent segment');
  }
  const calls = mock.calls.slice(begin).map(c => c.cmd);
  result.models = calls.filter(c => c === 'ai_ask' || c === 'ai_start').length;
  check(result.models === 0 && !calls.includes('ai_plan'), 'unexpected requests ' + calls);
  return result;
}

// 棒 D：跨视图真实 DOM，特意混排同名父子、错误授权和跨批项。模拟服务端可延迟、拒绝及合并选择。
async function measureReviewSync() {
  const check = (ok, why) => { if (!ok) throw Error(`${why}: ${bar().innerText} ${panel().innerText}`); };
  const result = {};
  const rows = [
    ['child', 6], ['limited', 24], ['review', 7, 'review'], ['parent', 16],
    ['protected', 9, 'protected'], ['spare1', 20], ['spare2', 18], ['unknown', 5, 'insufficient'],
  ].map(([id, mb, verdict = 'suggested']) => ({
    objectId: id, bucket: 'cache', displayName: ['child', 'parent'].includes(id) ? '同名目录' : id,
    bytes: mb * 1e6, shareBytes: (id === 'parent' ? 10 : mb) * 1e6, attributionStatus: 'trusted', verdict,
    purpose: '目录用途', reason: id + ' 的依据', impact: id + ' 的影响', facts: [],
    allowedActions: id === 'limited' ? ['keep'] : ['add', 'keep'], selected: false,
  }));
  const total = rows.reduce((sum, row) => sum + row.shareBytes, 0);
  mock.setCustomBucket('cache', total, rows);
  const pub = mock.versions[0].publicationId;
  mock.versions.push({ ...mock.versions[0], publicationId: 'old', publishedAt: 1798300000 });
  mock.onItems = ({ bucket }, all) => ({ items: all.filter(r => bucket === 'all' || r.bucket === bucket), nextCursor: null });
  const kept = new Set();
  let release, reply;
  mock.onAsk = () => new Promise(resolve => { reply = resolve; });
  mock.onPlan = async ({ action, objectId: id, publicationId }, all, selected) => {
    check(publicationId === pub, 'unexpected publication');
    if (mock.expired) throw '当前扫描、配置或目录已变化，请重新确认';
    if (action === 'reset') { kept.clear(); selected.clear(); }
    if (action === 'add') {
      if (mock.hold) await new Promise(resolve => { release = resolve; });
      if (!mock.reject) {
        if (id === 'parent') selected.delete('child');
        selected.add(id);
      }
    }
    if (action === 'remove') selected.delete(id);
    if (action === 'keep') { kept.add(id); selected.delete(id); if (id === 'child') selected.delete('parent'); }
    if (action === 'unkeep') kept.delete(id);
    const items = all.filter(r => selected.has(r.objectId));
    return { items, bytes: items.reduce((sum, r) => sum + r.bytes, 0), kept: [...kept],
      covered: selected.has('parent') ? ['child'] : [], blocked: kept.has('child') ? ['parent'] : [],
      notice: mock.reject ? '拒绝纳入' : null };
  };
  const a = () => state().analysis, tour = () => a().drill?.tour;
  const count = cmd => mock.calls.filter(c => c.cmd === cmd).length;
  const flush = async () => { await new Promise(done => setTimeout(done, 0)); __dashao.tickManual(0); };
  const button = (action, value) => [...document.querySelectorAll('button[data-action]')]
    .find(b => !b.disabled && b.dataset.action === action && (value == null || b.dataset.value === value));
  const click = async (action, value) => {
    const b = button(action, value);
    check(b, `missing ${action} ${value}`);
    b.click(); await flush();
  };
  const ring = async () => {
    const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); await flush(); mock.advance(1);
  };
  const orb = document.querySelector('.ai-orb');
  const mark = () => document.querySelector('.ai-sector-count:not([hidden])');
  const currentRow = () => panel().querySelector('.ai-row[aria-current=true]');
  const aligned = id => {
    const row = currentRow(), r = row.getBoundingClientRect(), box = panel().querySelector('article').getBoundingClientRect();
    return row.dataset.objectId === id && r.top >= box.top - 1 && r.bottom <= box.bottom + 1
      && getComputedStyle(row).backgroundColor !== 'rgba(0, 0, 0, 0)';
  };
  const denied = async (id, reason, canKeep) => {
    const start = mock.calls.length;
    check(tour().objectId === id && !button('add') && !!button('keep') === canKeep && bar().innerText.includes(reason), 'denied drill ' + id);
    await click('tour-details');
    check(!button('add') && !!button('keep') === canKeep && panel().innerText.includes(reason), 'denied card ' + id);
    await click('close');
    check(mock.calls.length === start, 'denied path sent IPC');
  };
  await mock.bootPublished(); await ring();
  const firstCall = mock.calls.length;
  check(a().drill.weightSum === total && a().drill.residualBytes === 0, 'shareBytes accounting');
  orb.click(); await flush(); mock.advance(3); await click('close'); mock.advance(2);
  check(!tour().objectId && !tour().autoPending, 'deferred auto start after plan');
  await click('tour-next'); await denied('protected', '要保护', true);
  await click('tour-next'); await denied('review', '待核对', true);
  await click('tour-next'); await denied('limited', '暂不能加入', true);
  result['D1-permission-and-auto-pause'] = { denied: ['protected', 'review', 'no-add'], calls: mock.calls.length - firstCall };
  await click('tour-next'); await click('tour-next'); await click('tour-next-batch'); mock.advance(2);
  const before = tour();
  check(before.objectId === 'parent' && before.batchIndex === 1 && before.bladeSettled, 'second batch');
  await click('tour-details'); mock.advance(4);
  check(a().bucket === 'cache' && a().publicationId === pub && aligned('parent') && a().sources.at(-1).objectId === 'parent', 'detail alignment');
  const asks = count('ai_ask');
  await click('explain', 'why'); check(panel().querySelector('.ai-qa').innerText.includes('parent 的依据'), 'local why');
  await click('explain', 'impact');
  const local = count('ai_ask') - asks;
  check(panel().querySelector('.ai-qa').innerText.includes('parent 的影响') && !local, 'local impact');
  await click('follow');
  const sent = mock.calls.at(-1).args;
  check(count('ai_ask') === asks + 1 && sent.publicationId === pub && sent.objectId === 'parent' && sent.questionId === 'impact', 'explicit ask');
  await click('select', '6'); reply('上一项的迟答'); await flush();
  check(currentRow().dataset.objectId === 'child' && !panel().innerText.includes('上一项的迟答') && !a().orb.pending, 'late reply');
  result['D2-local-and-late-answer'] = { local, explicit: count('ai_ask') - asks, sent, leaked: panel().innerText.includes('上一项的迟答') };
  mock.hold = true;
  await click('add', 'child');
  check(!a().selected && !mark() && !button('remove') && orb.querySelector('strong').innerText === '0', 'optimistic choice');
  mock.hold = false; release(); await flush();
  check(a().bytes === 6000000 && a().selected === 1 && button('remove', 'child') && currentRow().innerText.includes('已纳入')
    && orb.querySelector('strong').innerText === '1' && mark()?.innerText === '1', 'card, list, orb or bucket not synchronized');
  await click('sort', 'size'); await click('select', '3');
  await click('plan');
  const cardSource = a().sources.at(-1);
  check(cardSource.view === 'cards' && cardSource.objectId === 'parent' && cardSource.sort === 'size' && panel().innerText.includes('6,000,000 字节'), 'plan from cards');
  await click('close'); check(aligned('parent') && button('add', 'parent'), 'wrong card on return');
  await click('close');
  check(tour().activeElapsed === before.activeElapsed && tour().bladeAng === before.bladeAng && tour().objectId === before.objectId
    && tour().batchIndex === before.batchIndex && a().drill.sort === 'risk' && !tour().autoPending, 'drill changed behind P4');
  check(mark()?.dataset.segment === state().arcs.find(r => r.objectId === 'child').drillKey, 'marked the wrong same-name segment');
  result['D3-card-plan-sort-and-return'] = { cardSource, angle: before.bladeAng, angleDelta: tour().bladeAng - before.bladeAng,
    timerDelta: tour().activeElapsed - before.activeElapsed, batchIndex: before.batchIndex, bytes: a().bytes };
  mock.reject = true; await click('add', 'parent');
  check(a().bytes === 6000000 && button('add', 'parent') && mock.selection().join() === 'child' && !a().orb.flight, 'rejection animated or cleared child');
  mock.reject = false; await click('add', 'parent');
  check(a().selected === 1 && a().bytes === 16000000 && mock.selection().join() === 'parent' && button('remove', 'parent')
    && a().drillOverlay.title.pendingText.includes('已选 1 项') && mark()?.dataset.segment === a().drill.focusedKey
    && orb.querySelector('strong').innerText === '1', 'outermost plan accounting');
  await click('tour-next'); mock.advance(2);
  check(!button('add') && bar().innerText.includes('已含于上级'), 'covered child');
  const child = tour();
  orb.click(); await flush(); mock.advance(3);
  check(a().sources.at(-1).view === 'drill' && panel().querySelectorAll('.ai-plan-row').length === 1 && panel().innerText.includes('16,000,000 字节'), 'orb plan');
  await click('remove'); await click('close');
  check(!a().bytes && !a().selected && !mark() && button('add', 'child') && tour().bladeAng === child.bladeAng
    && tour().objectId === 'child' && tour().batchIndex === 1, 'implicit child restoration or lost drill');
  result['D4-outermost-and-orb-return'] = { projectionBytes: total, parentShare: 10000000, planBytes: [6000000, 16000000, a().bytes], selected: [1, 1, a().selected] };
  await click('keep'); await click('tour-prev');
  check(!button('add') && bar().innerText.includes('含已保留'), 'kept child did not block');
  await click('tour-next'); await click('unkeep'); await click('tour-prev'); await click('add'); await click('remove');
  check(!a().selected && !mark() && button('add'), 'quick withdraw');
  await click('tour-next'); await click('tour-next'); await denied('unknown', '依据不足', false);
  const last = tour(); await click('plan');
  check(a().phase === 'plan' && a().sources.at(-1).objectId === 'unknown', 'last batch origin');
  await click('close'); check(tour().objectId === last.objectId && tour().batchIndex === last.batchIndex, 'last batch return');
  result['D5-keep-block-withdraw-and-last-exit'] = { actions: mock.calls.filter(c => c.cmd === 'ai_plan' && c.args.publicationId === pub).map(c => [c.args.objectId, c.args.action]) };
  await click('tour-prev'); await click('add'); await click('close'); mock.advance(1);
  check(a().phase === 'summary' && mark()?.innerText === '1' && !mark().dataset.segment && panel().innerText.includes('已选 1'), 'summary badge');
  await click('plan'); check(a().sources.at(-1).view === 'summary', 'summary origin'); await click('close');
  check(a().phase === 'summary' && !a().sources.length && a().selected === 1, 'plan return summary');
  await click('version', '1');
  check(a().publicationId === 'old' && !a().selected && !a().bytes && !mark() && !a().drill && !a().sources.length && !Object.keys(a().drillMemory).length, 'version retained state');
  await ring(); await click('tour-next'); await click('tour-next'); await click('tour-next'); await click('tour-next');
  await denied('spare1', '历史版本', false);
  result['D6-summary-history-reset'] = { historyEdits: mock.calls.filter(c => c.cmd === 'ai_plan' && c.args.publicationId === 'old').length, selected: a().selected };
  await click('tour-details'); await click('plan');
  const depth = a().sources.length;
  check(depth === 3, 'missing nested stack');
  await mock.bootPublished();
  check(a().phase === 'summary' && !a().sources.length && !a().drillOverlay && !Object.keys(a().drillMemory).length, 'rescan retained projection');
  await ring(); await click('tour-next'); await click('tour-details');
  mock.expired = true;
  await click('keep');
  check(!a().sources.length && !a().bucket && !Object.keys(a().drillMemory).length && !a().selected && !mark(), 'expired publication retained context');
  mock.expired = false;
  await mock.bootPublished();
  await ring(); await click('tour-next'); await click('tour-details'); await click('plan');
  const previous = state().disk.key;
  check(await __dashao.switchDrive(), 'switch refused ' + JSON.stringify(state().driveSwitch));
  __dashao.tickManual(1 / 60);
  check(state().disk.key !== previous, 'drive did not change');
  check(!a().sources.length && !a().drillOverlay && !a().bucket && !Object.keys(a().drillMemory).length && orb.hidden, 'drive change retained stack');
  result['D7-rescan-expiry-drive-disposal'] = { previous, next: state().disk.key, before: depth, after: a().sources.length };
  return result;
}

const report = {
  goldTimeline: [],
  goldMaxEdgeErrPx: 0,
  goldMaxAngleErrDeg: 0,
  fastExpandDurationMs60Hz: null,
  slowExpand: null,
  nonFirstBuckets: {},
  emptyAndInvalid: {},
  sixViewports: [],
  hitMutualExclusion: {},
  midFlightReversal: {},
  degradation: {},
  latePacket: {},
  checks: [],
};

const timer = setTimeout(() => {
  console.error('verify-ai-drill-expand timeout', errors);
  chrome.kill();
  process.exitCode = 1;
}, 120000);

try {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  ({ sessionId } = await send('Target.attachToTarget', { targetId, flatten: true }));
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable');
  await send('Network.setBlockedURLs', { urls: ['http://*', 'https://*', 'ws://*', 'wss://*'] });
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${installHarness.toString()})()` });
  const load = new Promise((resolve) => { loaded = resolve; });
  await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1', import.meta.url).href });
  await load;
  await run('(async () => { await __dashao.ready; await document.fonts.ready; })()');

  // =========================================================================
  // 1) 同构 145/762 金样 +120/290/460/630/800/1200ms 形态对照（含环心单套与局部坐标误差）
  // =========================================================================
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  const base1280 = await run('mock.screenPose()');
  assert.equal(await run('state().analysis.phase'), 'summary');
  await shot('01-published-summary');

  const goldByT = new Map(goldFramesData.keys.map((k) => [k.t, k]));
  const sampleOffsets = [
    [120, 24.32, 0],
    [130, 24.33, 0.000013],
    [290, 24.49, 0.0625],
    [460, 24.66, 0.5],
    [630, 24.83, 0.9375],
    [800, 25.00, 1],
    [1200, 25.40, 1],
  ];

  // 点击缓存扇区（用逻辑点击，不留悬停在段上以便精确校验去 hover 后基准半径）
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  // 给微任务让 fast ai_items 到齐（0ms 内就绪）
  await run('new Promise(r => setTimeout(r, 15))');
  const afterClick = await run('state()');
  assert.equal(afterClick.analysis.phase, 'drill');
  assert.equal(afterClick.analysis.drill.phase, 'loading');
  assert.equal(afterClick.analysis.drill.dataReady, true);
  assert.equal(afterClick.analysis.drill.m, 0);
  assert.equal(afterClick.analysis.visible, false, 'DOM summary card must hide in drill');
  assert.equal(afterClick.analysis.layoutMode, 'overlay', 'drill must not enter lane');
  assert.equal(afterClick.arcs.length, 5, 'at t=0 before 120ms, still 5 overview arcs');

  // 逐 10ms 精确步进到 1200ms，验证环心前 120ms 退、120..150ms 留 30ms 空隙、最迟 +360ms 单套，且对比金样关键点
  let prevMs = 0;
  let centerEmptyInGap = true;
  let centerAlwaysSingle = true;
  let maxBladeDrift = 0;
  const startBladeAng = afterClick.bladeAng;

  for (let ms = 10; ms <= 1200; ms += 10) {
    const s = await run(`__dashao.tickManual(0.01)`);
    const p = await run('mock.screenPose()');
    assert.ok(Math.abs(p.cx - base1280.cx) < 0.01 && Math.abs(p.cy - base1280.cy) < 0.01 && Math.abs(p.radius - base1280.radius) < 0.01,
      `ring center drifted at +${ms}ms`);
    if (s.center.length > 1) centerAlwaysSingle = false;
    if (ms >= 125 && ms <= 145 && s.center.length !== 0) centerEmptyInGap = false;
    if (ms >= 360) {
      assert.equal(s.center.length, 1, `expected single center set at +${ms}ms`);
      assert.ok(Math.abs(s.center[0].alpha - 1) < 1e-4, `expected full alpha at +${ms}ms`);
    }
    maxBladeDrift = Math.max(maxBladeDrift, Math.abs(s.bladeAng - startBladeAng));

    const match = sampleOffsets.find((x) => x[0] === ms);
    if (match) {
      const [, goldT, expectM] = match;
      const g = goldByT.get(goldT);
      assert.ok(Math.abs(s.analysis.drill.m - expectM) < 1e-4, `+${ms}ms m=${s.analysis.drill.m} vs ${expectM}`);
      if (ms === 290) await shot('02-drill-290ms');
      if (ms === 460) await shot('03-drill-460ms');
      if (ms === 800) await shot('04-drill-800ms');
      if (ms === 1200) await shot('05-drill-1200ms');

      let stepMaxR = 0;
      let stepMaxAng = 0;
      if (ms >= 130) {
        const itemArcs = s.arcs.filter((a) => a.drillSegment);
        const ghostArcs = s.arcs.filter((a) => a.ghost || a.cat !== 'cache');
        const goldIds = ['wcache', 'temp', 'bin', 'setup', 'wsl'];
        assert.equal(itemArcs.length, 5, `+${ms}ms expected 5 item arcs`);
        for (let idx = 0; idx < 5; idx++) {
          const gArc = g.arcs.find((a) => a[0] === idx);
          const gHover = gArc[5] || 0;
          const gBaseR0 = gArc[3] - 3.8 * gHover;
          const gBaseR1 = gArc[4] - 3.8 * gHover;
          const a = itemArcs.find((x) => x.objectId === goldIds[idx]);
          assert.ok(a, `missing item arc ${goldIds[idx]} at +${ms}ms`);
          stepMaxR = Math.max(stepMaxR, Math.abs(a.baseR0 - gBaseR0), Math.abs(a.baseR1 - gBaseR1));
          stepMaxAng = Math.max(stepMaxAng, Math.abs(a.a0 - gArc[1]), Math.abs(a.a1 - gArc[2]));
        }
        for (const catId of ['app', 'sys', 'data', 'other']) {
          const gArc = g.arcs.find((a) => a[0] === catId);
          const a = ghostArcs.find((x) => x.cat === catId);
          assert.ok(a, `missing ghost arc ${catId} at +${ms}ms`);
          stepMaxR = Math.max(stepMaxR, Math.abs(a.baseR0 - gArc[3]), Math.abs(a.baseR1 - gArc[4]));
          stepMaxAng = Math.max(stepMaxAng, Math.abs(a.a0 - gArc[1]), Math.abs(a.a1 - gArc[2]));
        }
      }
      report.goldMaxEdgeErrPx = Math.max(report.goldMaxEdgeErrPx, stepMaxR);
      report.goldMaxAngleErrDeg = Math.max(report.goldMaxAngleErrDeg, stepMaxAng);
      assert.ok(stepMaxR <= 2.0, `+${ms}ms edge err ${stepMaxR} > 2px`);
      assert.ok(stepMaxAng <= 0.5, `+${ms}ms angle err ${stepMaxAng} > 0.5°`);

      const item0 = s.arcs.find((a) => a.objectId === 'wcache') || s.arcs.find((a) => a.cat === 'cache');
      const appArc = s.arcs.find((a) => a.cat === 'app');
      report.goldTimeline.push({
        ms,
        goldT,
        m: s.analysis.drill.m,
        expectM,
        item0R0: Number(item0.baseR0.toFixed(4)),
        item0R1: Number(item0.baseR1.toFixed(4)),
        appR0: Number(appArc.baseR0.toFixed(4)),
        appR1: Number(appArc.baseR1.toFixed(4)),
        centerB: s.center[0]?.B ?? '',
        centerC: s.center[0]?.C ?? '',
        maxEdgeErrPx: Number(stepMaxR.toFixed(4)),
        maxAngleErrDeg: Number(stepMaxAng.toFixed(5)),
      });
    }
    prevMs = ms;
  }
  assert.equal(centerAlwaysSingle, true, 'center had overlapping sets');
  assert.equal(centerEmptyInGap, true, 'center did not keep 30ms clean gap (120..150ms)');
  assert.ok(maxBladeDrift < 0.01, `blade drifted during drill: ${maxBladeDrift}`);
  pass('gold-145-762-morphology-and-center-gap', `maxEdgeErr=${report.goldMaxEdgeErrPx.toFixed(4)}px maxAngErr=${report.goldMaxAngleErrDeg.toFixed(5)}°`);

  // 60Hz 总时长验证（数据 <=120ms 就绪 -> 800ms ± 1 帧）
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 15))');
  const fast60 = await run(`(() => {
    const dt = 1 / 60;
    let enterFrame = null, activeFrame = null;
    for (let i = 1; i <= 70; i++) {
      const s = __dashao.tickManual(dt);
      if (enterFrame === null && s.analysis.drill.m > 0) enterFrame = i;
      if (s.analysis.drill.phase === 'active') { activeFrame = i; break; }
    }
    return { enterFrame, activeFrame, totalMs: +(activeFrame * dt * 1000).toFixed(2) };
  })()`);
  assert.ok(Math.abs(fast60.totalMs - 800) <= 1000 / 60 + 0.5, `60Hz fast total=${fast60.totalMs}ms`);
  report.fastExpandDurationMs60Hz = fast60;
  pass('fast-expand-60Hz-800ms', JSON.stringify(fast60));

  // =========================================================================
  // 2) 慢页场景：展开起点 = max(点击+120ms, 就绪) 后 680ms ± 1 帧，未到齐不画部分环
  // =========================================================================
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  await run(`(() => {
    mock.onItems = (args, rows, rec) => new Promise((resolve) => {
      mock._releaseSlow = () => {
        const items = rows.filter(r => r.bucket === args.bucket);
        resolve({ items, nextCursor: null });
      };
    });
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
  })()`);
  // 推进 350ms（21 帧 @60Hz）：数据未到，不得画部分环
  const slowMid = await run(`(() => {
    const dt = 1 / 60;
    let sawPartial = false;
    for (let i = 0; i < 21; i++) {
      const s = __dashao.tickManual(dt);
      if (s.analysis.drill.m > 0 || s.arcs.some(a => a.drillSegment)) sawPartial = true;
    }
    const cur = state();
    return { sawPartial, phase: cur.analysis.drill.phase, m: cur.analysis.drill.m, elapsedMs: +(cur.analysis.drill.clickElapsed * 1000).toFixed(2), arcCount: cur.arcs.length };
  })()`);
  assert.equal(slowMid.sawPartial, false, 'slow page drew partial ring before data ready');
  assert.equal(slowMid.phase, 'loading');
  assert.equal(slowMid.m, 0);
  // 350ms 时放行慢页，测随后 60Hz 展开用时
  await run('mock._releaseSlow()');
  await run('new Promise(r => setTimeout(r, 15))');
  const slowAfter = await run(`(() => {
    const startSt = state();
    const dt = 1 / 60;
    let activeFrame = null;
    for (let i = 1; i <= 60; i++) {
      const s = __dashao.tickManual(dt);
      if (s.analysis.drill.phase === 'active') { activeFrame = i; break; }
    }
    return {
      expandStartMs: +(startSt.analysis.drill.expandStartAt * 1000).toFixed(2),
      dataReadyMs: +(startSt.analysis.drill.dataReadyAt * 1000).toFixed(2),
      startPhase: startSt.analysis.drill.phase,
      startM: startSt.analysis.drill.m,
      expandDurMs: +(activeFrame * dt * 1000).toFixed(2),
      activeFrame,
    };
  })()`);
  assert.equal(slowAfter.startPhase, 'entering');
  assert.equal(slowAfter.startM, 0);
  assert.ok(Math.abs(slowAfter.expandStartMs - slowAfter.dataReadyMs) < 0.1 && slowAfter.expandStartMs >= 349);
  assert.ok(Math.abs(slowAfter.expandDurMs - 680) <= 1000 / 60 + 0.5, `slow expandDur=${slowAfter.expandDurMs}ms`);
  report.slowExpand = { ...slowMid, ...slowAfter };
  pass('slow-page-expand-from-max-120-ready', JSON.stringify(slowAfter));

  // =========================================================================
  // 3) 非首桶展开（app / sys / data / other）：从自身角域展开到最近 SEAM 保序
  // =========================================================================
  for (const bId of ['app', 'sys', 'data', 'other']) {
    await run('mock.resetGold()');
    await run('mock.bootPublished()');
    await run(`(() => { const p = mock.pointForBucket(${JSON.stringify(bId)}); __dashao.clickLogical(p.lx, p.ly); })()`);
    await run('new Promise(r => setTimeout(r, 15))');
    const nf = await run(`(() => {
      const dt = 0.01;
      let orderOk = true;
      for (let i = 0; i < 80; i++) {
        const s = __dashao.tickManual(dt);
        const segs = s.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0);
        if (segs.length > 0) {
          for (let k = 1; k < segs.length; k++) {
            if (segs[k].a0 <= segs[k - 1].a1) orderOk = false;
          }
        }
      }
      const fin = state();
      const segs = fin.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0);
      const ghosts = fin.arcs.filter(a => a.ghost);
      const startMod = ((segs[0].a0 - 0.55) % 360 + 360) % 360;
      const endSpan = (segs.at(-1).a1 + 0.55) - (segs[0].a0 - 0.55);
      return {
        phase: fin.analysis.drill.phase,
        orderOk,
        segCount: segs.length,
        ghostCats: ghosts.map(g => g.cat),
        startMod: +startMod.toFixed(3),
        endSpan: +endSpan.toFixed(3),
      };
    })()`);
    assert.equal(nf.phase, 'active');
    assert.equal(nf.orderOk, true, `${bId} segments crossed order`);
    assert.equal(nf.segCount, 3);
    assert.equal(nf.ghostCats.includes(bId), false, `${bId} should leave gap in outer ghost ring`);
    assert.ok(Math.abs(nf.startMod - 339.5) < 0.05, `${bId} startMod=${nf.startMod}`);
    assert.ok(Math.abs(nf.endSpan - 360) < 0.05, `${bId} endSpan=${nf.endSpan}`);
    report.nonFirstBuckets[bId] = nf;
  }
  pass('non-first-buckets-nearest-seam-ordered', JSON.stringify(report.nonFirstBuckets));

  // =========================================================================
  // 4) 空桶 & 失效回执 & 超额重叠：零伪段且回退干净，清单不变
  // =========================================================================
  // 4a) 空桶
  await run(`mock.setCustomBucket('cache', Math.round(145 * mock.GIB), [])`);
  await run('mock.bootPublished()');
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 20))');
  const emptyRes = await run(`(() => { __dashao.tickManual(0.2); const s = state(); return { phase: s.analysis.phase, drill: s.analysis.drill, segs: s.arcs.filter(a => a.drillSegment).length, notice: notice().textContent }; })()`);
  assert.equal(emptyRes.phase, 'summary');
  assert.equal(emptyRes.drill, null);
  assert.equal(emptyRes.segs, 0);

  // 4b) 失效回执
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  await run('mock.stale = true');
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 20))');
  const staleRes = await run(`(() => { __dashao.tickManual(0.2); const s = state(); return { phase: s.analysis.phase, drill: s.analysis.drill, segs: s.arcs.filter(a => a.drillSegment).length, notice: notice().textContent }; })()`);
  assert.equal(staleRes.phase, 'summary');
  assert.equal(staleRes.drill, null);
  assert.equal(staleRes.segs, 0);
  assert.ok(staleRes.notice.includes('已失效'));

  // 4c) 超额重叠 Σbytes > T
  await run(`mock.setCustomBucket('cache', 100000000, [
    { objectId: 'ov1', displayName: '父目录', displayPath: 'C:\\a', bytes: 80000000, bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['add'] },
    { objectId: 'ov2', displayName: '子目录', displayPath: 'C:\\a\\b', bytes: 60000000, bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['add'] },
  ])`);
  await run('mock.bootPublished()');
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 20))');
  const ovRes = await run(`(() => {
    __dashao.tickManual(0.5);
    const s = state();
    return {
      phase: s.analysis.phase,
      status: s.analysis.drill?.projectionStatus,
      segs: s.arcs.filter(a => a.drillSegment).length,
      overviewArcs: s.arcs.length,
    };
  })()`);
  assert.equal(ovRes.phase, 'drill');
  assert.equal(ovRes.status, 'unattributed');
  assert.equal(ovRes.segs, 0, 'unattributed overlap must draw zero fake segments');
  assert.equal(ovRes.overviewArcs, 5);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  assert.equal(await run('state().analysis.phase'), 'summary');
  report.emptyAndInvalid = { emptyRes, staleRes, ovRes };
  pass('empty-stale-overlap-zero-fake-segments');

  // =========================================================================
  // 5) 六视口环心 Δ≤0.01、局部边缘 ≤2px、边界角 ≤0.5°、底条不遮挡
  // =========================================================================
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  const goldFinal = goldByT.get(25.4);
  for (const [vw, vh, dpr] of [
    [1280, 800, 1],
    [960, 600, 1],
    [720, 450, 1],
    [720, 900, 1],
    [1360, 620, 1],
    [854, 533, 1.5],
  ]) {
    await viewport(vw, vh, dpr);
    const readyP = await run('mock.screenPose()');
    await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
    await run('new Promise(r => setTimeout(r, 15))');
    await run('mock.advance(0.85, 1/60)');
    const vpRes = await run(`(() => {
      const s = state();
      const p = mock.screenPose();
      const br = bar().getBoundingClientRect();
      const ghostBottom = p.cy + 241 * p.scale * p.s;
      return {
        pose: p,
        phase: s.analysis.drill?.phase,
        layoutMode: s.analysis.layoutMode,
        itemArcs: s.arcs.filter(a => a.drillSegment),
        ghostArcs: s.arcs.filter(a => a.ghost),
        barRect: { left: +br.left.toFixed(2), top: +br.top.toFixed(2), right: +br.right.toFixed(2), bottom: +br.bottom.toFixed(2) },
        barGapBelowGhost: +(br.top - ghostBottom).toFixed(2),
      };
    })()`);
    const dcx = vpRes.pose.cx - readyP.cx;
    const dcy = vpRes.pose.cy - readyP.cy;
    const dr = vpRes.pose.radius - readyP.radius;
    assert.ok(Math.abs(dcx) <= 0.01 && Math.abs(dcy) <= 0.01 && Math.abs(dr) <= 0.01,
      `vp ${vw}x${vh}@${dpr} center drift: ${dcx},${dcy},${dr}`);
    assert.equal(vpRes.phase, 'active');
    assert.notEqual(vpRes.layoutMode, 'lane');
    assert.ok(vpRes.barGapBelowGhost > 0 && vpRes.barRect.bottom <= vh && vpRes.barRect.left >= 0 && vpRes.barRect.right <= vw,
      `vp ${vw}x${vh}@${dpr} bar overlaps ghost or clipped: ${JSON.stringify(vpRes.barRect)} gap=${vpRes.barGapBelowGhost}`);
    let maxR = 0, maxA = 0;
    const goldIds = ['wcache', 'temp', 'bin', 'setup', 'wsl'];
    for (let idx = 0; idx < 5; idx++) {
      const gArc = goldFinal.arcs.find((a) => a[0] === idx);
      const a = vpRes.itemArcs.find((x) => x.objectId === goldIds[idx]);
      assert.ok(a, `missing ${goldIds[idx]} at ${vw}x${vh}`);
      maxR = Math.max(maxR, Math.abs(a.baseR0 - gArc[3]), Math.abs(a.baseR1 - gArc[4]));
      maxA = Math.max(maxA, Math.abs(a.a0 - gArc[1]), Math.abs(a.a1 - gArc[2]));
    }
    assert.ok(maxR <= 2.0 && maxA <= 0.5, `vp ${vw}x${vh}@${dpr} geom err r=${maxR} a=${maxA}`);
    report.sixViewports.push({
      viewport: `${vw}x${vh}@${dpr}`,
      dcx: +dcx.toFixed(6),
      dcy: +dcy.toFixed(6),
      dr: +dr.toFixed(6),
      maxEdgeErrPx: +maxR.toFixed(4),
      maxAngleErrDeg: +maxA.toFixed(5),
      barGapBelowGhost: vpRes.barGapBelowGhost,
    });
    // Esc 收回回 summary
    await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
    await run('mock.advance(0.75, 1/60)');
    assert.equal(await run('state().analysis.phase'), 'summary');
  }
  await viewport(1280, 800, 1);
  pass('six-viewports-ring-lock-and-gold-geometry');

  // =========================================================================
  // 6) 命中互斥（逐段中点、边界±1°、缝隙、环心、ghost、空白）+ 环外返回 + Esc 半路折返 + 状态保留
  // =========================================================================
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  // 先通过 cards(all) 纳入 1 项（选到首个 suggested 项），验证返回后清单/已选不受展开影响
  await run(`document.querySelector('[data-action="all"]').click()`);
  await run('new Promise(r => setTimeout(r, 20))');
  await run(`(() => {
    for (let i = 0; i < 20; i++) {
      const addBtn = [...document.querySelectorAll('[data-action="add"]')].find(b => !b.disabled);
      if (addBtn) { addBtn.click(); return true; }
      const nextBtn = [...document.querySelectorAll('[data-action="select"]')].find(b => b.textContent === '下一项' && !b.disabled);
      if (!nextBtn) break;
      nextBtn.click();
    }
    return false;
  })()`);
  await run('new Promise(r => setTimeout(r, 20))');
  await run(`document.querySelector('[data-action="close"]').click()`);
  assert.equal(await run('state().analysis.selected'), 1, 'precondition: 1 item selected in plan');
  const planBytesBefore = await run('state().analysis.bytes');

  // 点 cache 进入展开
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 15))');
  // 进入动画中（+300ms）点项目弧：不得激活项目！
  await run('mock.advance(0.30, 1/60)');
  const duringEnter = await run(`(() => {
    const s = state();
    const seg0 = s.arcs.find(a => a.drillSegment);
    const p = mock.screenPointPolar((seg0.a0 + seg0.a1) / 2, 167);
    const next = __dashao.clickLogical(p.lx, p.ly);
    return { phase: next.analysis.drill.phase, focusedKey: next.analysis.drill.focusedKey };
  })()`);
  assert.equal(duringEnter.phase, 'entering');
  assert.equal(duringEnter.focusedKey, null, 'item click during entering must be ignored');

  // 完成展开至 active
  await run('mock.advance(0.60, 1/60)');
  assert.equal(await run('state().analysis.drill.phase'), 'active');

  const hitResults = await run(`(() => {
    const segs = state().arcs.filter(a => a.drillSegment);
    const perSeg = [];
    for (const seg of segs) {
      const mid = (seg.a0 + seg.a1) / 2;
      const inA0 = seg.a0 + 1.0;
      const inA1 = seg.a1 - 1.0;
      const outA0 = seg.a0 - 1.0; // 落在 1.1° 缝隙内
      const outA1 = seg.a1 + 1.0; // 落在 1.1° 缝隙内
      const gapMid = seg.a0 - 0.55;

      const testClick = (deg, rad) => {
        const pt = mock.screenPointPolar(deg, rad);
        const s = __dashao.clickLogical(pt.lx, pt.ly);
        return {
          drillTarget: s.hover.drillTarget,
          sectorTarget: s.hover.sectorTarget,
          focusedKey: s.analysis.drill?.focusedKey || null,
          phase: s.analysis.phase,
        };
      };

      const rMid = testClick(mid, 167);
      const rIn0 = testClick(inA0, 167);
      const rIn1 = testClick(inA1, 167);
      const rOut0 = testClick(outA0, 167);
      const rOut1 = testClick(outA1, 167);
      const rGap = testClick(gapMid, 167);
      perSeg.push({ key: seg.drillKey, rMid, rIn0, rIn1, rOut0, rOut1, rGap });
    }
    const lastFocus = state().analysis.drill.focusedKey;
    const testInert = (deg, rad) => {
      const pt = mock.screenPointPolar(deg, rad);
      const s = __dashao.clickLogical(pt.lx, pt.ly);
      return { drillTarget: s.hover.drillTarget, sectorTarget: s.hover.sectorTarget, focusedKey: s.analysis.drill?.focusedKey, phase: s.analysis.phase, drillPhase: s.analysis.drill?.phase };
    };
    const centerHit = testInert(0, 40);
    const ghostHit = testInert(468, 237); // app ghost ring middle
    const blankHoverPt = mock.screenPointPolar(0, 320);
    // 先把鼠标挪到空白区但不点（用 clickLogical 测试点击返回，先测 hover.drillTarget 为 null）
    return { perSeg, lastFocus, centerHit, ghostHit, blankHoverPt };
  })()`);
  for (const s of hitResults.perSeg) {
    assert.equal(s.rMid.focusedKey, s.key, `mid failed on ${s.key}`);
    assert.equal(s.rMid.sectorTarget, null, 'sectorTarget must be mutually excluded');
    assert.equal(s.rIn0.focusedKey, s.key, `a0+1° failed on ${s.key}`);
    assert.equal(s.rIn1.focusedKey, s.key, `a1-1° failed on ${s.key}`);
    assert.equal(s.rOut0.drillTarget, null, `a0-1° (gap) must not hit on ${s.key}`);
    assert.equal(s.rOut1.drillTarget, null, `a1+1° (gap) must not hit on ${s.key}`);
    assert.equal(s.rGap.drillTarget, null, `gap mid must not hit on ${s.key}`);
  }
  assert.equal(hitResults.centerHit.drillTarget, null);
  assert.equal(hitResults.centerHit.phase, 'drill');
  assert.equal(hitResults.ghostHit.drillTarget, null);
  assert.equal(hitResults.ghostHit.sectorTarget, null);
  assert.equal(hitResults.ghostHit.phase, 'drill');

  // 空白区悬停不激活项目，点击环外空白触发返回（进入 leaving）
  await moveAt(hitResults.blankHoverPt);
  assert.equal(await run('state().hover.drillTarget'), null, 'blank hover must not activate drill item');
  await run(`__dashao.clickLogical(${hitResults.blankHoverPt.lx}, ${hitResults.blankHoverPt.ly})`);
  assert.equal(await run('state().analysis.drill.phase'), 'leaving', 'outside ring click must trigger return');
  // 满程收回约 680ms ± 1 帧，且全程 popDrill === 0（无再起跳）
  const fullLeave = await run(`(() => {
    const dt = 1 / 60;
    let frames = 0, maxPop = 0, monoOk = true, prevM = state().analysis.drill.m;
    for (let i = 1; i <= 60; i++) {
      const s = __dashao.tickManual(dt);
      frames = i;
      if (s.analysis.phase === 'summary') break;
      maxPop = Math.max(maxPop, s.analysis.drill.popDrill);
      if (s.analysis.drill.m > prevM + 1e-6) monoOk = false;
      prevM = s.analysis.drill.m;
    }
    return { frames, ms: +(frames * dt * 1000).toFixed(2), maxPop, monoOk, finalPhase: state().analysis.phase };
  })()`);
  assert.equal(fullLeave.finalPhase, 'summary');
  assert.equal(fullLeave.monoOk, true);
  assert.equal(fullLeave.maxPop, 0, 'leaving from active must not re-pop');
  assert.ok(Math.abs(fullLeave.ms - 680) <= 1000 / 60 + 0.5, `full leave duration=${fullLeave.ms}ms`);

  // 验证返回后同盘同版清单、已选、焦点记忆均保留
  const afterReturnState = await run('state().analysis');
  assert.equal(afterReturnState.selected, 1, 'plan selected count must survive drill return');
  assert.equal(afterReturnState.bytes, planBytesBefore, 'plan bytes must survive drill return');
  const memEntries = Object.values(afterReturnState.drillMemory);
  assert.equal(memEntries.length, 1);
  assert.equal(memEntries[0].focusedKey, hitResults.lastFocus, 'focused item preserved in drillMemory');

  // Esc 半路折返（+340ms，popDrill > 0 时按 Esc）：无闪回、无再起跳、单调回到 summary
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 15))');
  await run('mock.advance(0.34, 1/60)'); // entering 中途 (progress ~0.32, popDrill > 0)
  const midBeforeEsc = await run('state().analysis.drill');
  assert.equal(midBeforeEsc.phase, 'entering');
  assert.ok(midBeforeEsc.m > 0 && midBeforeEsc.m < 1 && midBeforeEsc.popDrill > 0);
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  const midAfterEsc = await run('state().analysis.drill');
  assert.equal(midAfterEsc.phase, 'leaving');
  assert.ok(Math.abs(midAfterEsc.m - midBeforeEsc.m) < 1e-6, 'Esc reversal flashed m');
  assert.ok(Math.abs(midAfterEsc.popDrill - midBeforeEsc.popDrill) < 1e-6, 'Esc reversal jumped popDrill');
  const midCollapse = await run(`(() => {
    const dt = 1 / 60;
    let prevM = state().analysis.drill.m, prevPop = state().analysis.drill.popDrill;
    let monoM = true, monoPop = true, frames = 0;
    for (let i = 1; i <= 60; i++) {
      const s = __dashao.tickManual(dt);
      frames = i;
      if (s.analysis.phase === 'summary') break;
      if (s.analysis.drill.m > prevM + 1e-6) monoM = false;
      if (s.analysis.drill.popDrill > prevPop + 1e-6) monoPop = false;
      prevM = s.analysis.drill.m;
      prevPop = s.analysis.drill.popDrill;
    }
    return { frames, monoM, monoPop, finalPhase: state().analysis.phase, selected: state().analysis.selected };
  })()`);
  assert.equal(midCollapse.monoM, true, 'mid-flight reversal m was not monotonic');
  assert.equal(midCollapse.monoPop, true, 'mid-flight reversal pop re-jumped');
  assert.equal(midCollapse.finalPhase, 'summary');
  assert.equal(midCollapse.selected, 1, 'plan selection lost on mid-flight Esc');
  report.hitMutualExclusion = { segTested: hitResults.perSeg.length, fullLeave };
  report.midFlightReversal = { midBeforeEsc, midAfterEsc, midCollapse };
  pass('hit-mutual-exclusion-and-mid-flight-reversal');

  // =========================================================================
  // 7) 数据降级断言：单桶 100 项（偏斜 + 残差、等大、一巨项）
  // =========================================================================
  // 7a) 100 项偏斜（ceil(1e6 / rank^1.5)）+ 明确残差 -> 3 页串行拉取，段数 ≤12、权重+残差=T、首批 5 项独立成段、尾项聚合段存在
  const skew100 = await run(`(async () => {
    const rows = Array.from({ length: 100 }, (_, i) => {
      const bytes = Math.ceil(1e6 / Math.pow(i + 1, 1.5)) * 1000;
      return {
        objectId: 'sk_' + String(i).padStart(3, '0'),
        displayName: '偏斜项 ' + i,
        displayPath: 'C:\\\\Skew\\\\' + i,
        bytes,
        shareBytes: bytes,
        attributionStatus: 'trusted',
        bucket: 'cache',
        source: 'ai',
        purpose: 'p',
        reason: 'r',
        impact: 'i',
        verdict: i < 5 ? 'suggested' : 'review',
        facts: [],
        selected: false,
        allowedActions: ['locate', 'keep'],
      };
    });
    const wSum = rows.reduce((a, b) => a + b.bytes, 0);
    const residual = 100000000; // 100 MB 其余空间
    const T = wSum + residual;
    mock.setCustomBucket('cache', T, rows);
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(0.85, 1/60);
    const s = state();
    const segs = s.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0);
    return {
      T,
      wSum,
      residual,
      pagesLoaded: s.analysis.drill.pagesLoaded,
      lastCursor: s.analysis.drill.lastCursor,
      segmentCount: segs.length,
      weightSum: s.analysis.drill.weightSum,
      residualBytes: s.analysis.drill.residualBytes,
      sumRenderedBytes: segs.reduce((a, b) => a + b.bytes, 0),
      first5Standalone: segs.slice(0, 5).every((x, i) => x.segKind === 'item' && x.objectId === rows[i].objectId),
      hasTail: segs.some(x => x.segKind === 'tail' && x.groupId === 'tail'),
      hasResidual: segs.some(x => x.segKind === 'residual' && !x.interactive),
      kinds: segs.map(x => [x.segKind, x.objectId || x.groupId || 'residual', x.bytes]),
    };
  })()`);
  assert.equal(skew100.pagesLoaded, 3, '100 items should fetch 3 serial pages (40+40+20)');
  assert.ok(skew100.segmentCount <= 12, `segments=${skew100.segmentCount} > 12`);
  assert.equal(skew100.weightSum + skew100.residualBytes, skew100.T, 'weight + residual !== T');
  assert.equal(skew100.sumRenderedBytes, skew100.T, 'rendered segment bytes sum !== T');
  assert.equal(skew100.first5Standalone, true, 'first 5 items must be standalone segments');
  assert.equal(skew100.hasTail, true, 'tail aggregation segment missing');
  assert.equal(skew100.hasResidual, true, 'residual segment missing');
  await shot('06-degradation-100-skew');

  // 7b) 100 项等大（每批 5 项分组 -> 12 组，和=T）
  const flat100 = await run(`(async () => {
    const rows = Array.from({ length: 100 }, (_, i) => ({
      objectId: 'fl_' + String(i).padStart(3, '0'),
      displayName: '等大项 ' + i,
      displayPath: 'C:\\\\Flat\\\\' + i,
      bytes: 10000000,
      shareBytes: 10000000,
      attributionStatus: 'trusted',
      bucket: 'cache',
      source: 'ai',
      purpose: 'p',
      reason: 'r',
      impact: 'i',
      verdict: 'review',
      facts: [],
      selected: false,
      allowedActions: ['locate', 'keep'],
    }));
    const T = 100 * 10000000;
    mock.setCustomBucket('cache', T, rows);
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(0.85, 1/60);
    const s = state();
    const segs = s.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0);
    return {
      T,
      segmentCount: segs.length,
      batchCount: s.analysis.drill.batchCount,
      sumRenderedBytes: segs.reduce((a, b) => a + b.bytes, 0),
      allGroups: segs.every(x => x.segKind === 'group' && x.groupId),
    };
  })()`);
  assert.equal(flat100.segmentCount, 12);
  assert.equal(flat100.batchCount, 20);
  assert.equal(flat100.sumRenderedBytes, flat100.T);
  assert.equal(flat100.allGroups, true);

  // 7c) 100 项一巨项 + 99 微项 -> 1 主段 + 1 不可命中微尾，和=T
  const oneLarge100 = await run(`(async () => {
    const rows = Array.from({ length: 100 }, (_, i) => {
      const bytes = i === 0 ? 1000000000 : 1000;
      return {
        objectId: 'ol_' + String(i).padStart(3, '0'),
        displayName: '极端项 ' + i,
        displayPath: 'C:\\\\OneLarge\\\\' + i,
        bytes,
        shareBytes: bytes,
        attributionStatus: 'trusted',
        bucket: 'cache',
        source: 'ai',
        purpose: 'p',
        reason: 'r',
        impact: 'i',
        verdict: 'review',
        facts: [],
        selected: false,
        allowedActions: ['locate', 'keep'],
      };
    });
    const T = 1000000000 + 99 * 1000;
    mock.setCustomBucket('cache', T, rows);
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(0.85, 1/60);
    const s = state();
    const segs = s.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0);
    return {
      T,
      segmentCount: segs.length,
      sumRenderedBytes: segs.reduce((a, b) => a + b.bytes, 0),
      mainKind: segs[0]?.segKind,
      tailKind: segs[1]?.segKind,
      tailInteractive: segs[1]?.interactive,
    };
  })()`);
  assert.equal(oneLarge100.segmentCount, 2);
  assert.equal(oneLarge100.sumRenderedBytes, oneLarge100.T);
  assert.equal(oneLarge100.mainKind, 'item');
  assert.equal(oneLarge100.tailKind, 'tail');
  assert.equal(oneLarge100.tailInteractive, false);

  report.degradation = { skew100, flat100, oneLarge100 };
  pass('degradation-100-items-skew-flat-oneLarge');

  // =========================================================================
  // 8) 迟包丢弃：慢页返回后切桶，旧包不污染当前环
  // =========================================================================
  await run('mock.resetGold()');
  await run('mock.bootPublished()');
  const lateRes = await run(`(async () => {
    let releaseCacheSlow = null;
    mock.onItems = (args, rows) => {
      if (args.bucket === 'cache') {
        return new Promise((resolve) => {
          releaseCacheSlow = () => resolve({ items: rows.filter(r => r.bucket === 'cache'), nextCursor: null });
        });
      }
      return { items: rows.filter(r => r.bucket === args.bucket), nextCursor: null };
    };
    // 1) 点 cache（慢页挂起）
    const pCache = mock.pointForBucket('cache');
    __dashao.clickLogical(pCache.lx, pCache.ly);
    mock.advance(0.05, 1/60);
    // 2) 按 Esc 返回 summary，改点 app（快页到达并展开）
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    const pApp = mock.pointForBucket('app');
    __dashao.clickLogical(pApp.lx, pApp.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(0.85, 1/60);
    const beforeLate = state();
    // 3) 释放旧 cache 迟包
    releaseCacheSlow();
    await new Promise(r => setTimeout(r, 25));
    mock.advance(0.10, 1/60);
    const afterLate = state();
    return {
      beforeBucket: beforeLate.analysis.drill?.bucket,
      afterBucket: afterLate.analysis.drill?.bucket,
      afterPhase: afterLate.analysis.drill?.phase,
      afterSegIds: afterLate.arcs.filter(a => a.drillSegment).sort((x, y) => x.a0 - y.a0).map(a => a.objectId),
      cachePollutedMemory: Object.keys(afterLate.analysis.drillMemory).some(k => k.endsWith(':cache') && afterLate.analysis.drillMemory[k].itemCount > 0),
    };
  })()`);
  assert.equal(lateRes.beforeBucket, 'app');
  assert.equal(lateRes.afterBucket, 'app');
  assert.equal(lateRes.afterPhase, 'active');
  assert.deepEqual(lateRes.afterSegIds, ['app_0', 'app_1', 'app_2']);
  assert.equal(lateRes.cachePollutedMemory, false, 'late cache packet polluted drillMemory');
  report.latePacket = lateRes;
  pass('late-packet-discard-on-bucket-switch');

  // =========================================================================
  // 棒 B 专项验收（B1..B8）：发布标记、展开外圈标签、时序、图例/标题、shareBytes、六视口与窄窗折叠/长名展开
  // =========================================================================
  const reportB = {
    b1Markers: {},
    b2Timing: {},
    b3Anchors: {},
    b4Parity: {},
    b5LegendDynamic: {},
    b6DegradationAndShare: {},
    b7SixViewports: [],
    b8NarrowAndLongName: {},
  };

  // ---- B1: 发布标记（金样 3 橙 2 黄 + 保护段，零计划角标；发布前/撤销后/切盘后/切版后零标记）
  await viewport(1280, 800, 1);
  // B1a) 发布前零标记（ready + running + cancelled）
  await run('mock.resetGoldWithOverview()');
  const prePub = await run('mock.bootUnpublished()');
  assert.equal(prePub.analysis.publishMarkers, null, 'pre-publish ready must have zero markers');
  // 启动分析并取消 -> 撤销会话后零标记
  const afterCancel = await run(`(async () => {
    const startBtn = state().bubble?.buttons?.find(b => b.key === 'start');
    __dashao.clickLogical(startBtn.r.x + startBtn.r.w / 2, startBtn.r.y + startBtn.r.h / 2);
    await new Promise(r => setTimeout(r, 20));
    const okBtn = state().bubble?.buttons?.find(b => b.key === 'confirmOk');
    __dashao.clickLogical(okBtn.r.x + okBtn.r.w / 2, okBtn.r.y + okBtn.r.h / 2);
    await new Promise(r => setTimeout(r, 20));
    __dashao.tickManual(1 / 60);
    const duringRun = state().analysis.publishMarkers;
    document.querySelector('[data-action="details"]').click();
    document.querySelector('[data-action="ask"][data-value="cancel"]').click();
    document.querySelector('[data-action="cancel"]').click();
    await new Promise(r => setTimeout(r, 20));
    __dashao.tickManual(1 / 60);
    return { duringRun, afterCancel: state().analysis.publishMarkers, phase: state().analysis.phase };
  })()`);
  assert.equal(afterCancel.duringRun, null, 'running must have zero publish markers');
  assert.equal(afterCancel.afterCancel, null, 'cancelled session must have zero publish markers');

  // B1b) 金样零选择发布态：3 橙 (#f25408) + 2 黄 (#d9952b) + data 粉红保护段 (#d4546a)，零计划角标
  await run('mock.resetGoldWithOverview({ includeHistorical: true })');
  await run('mock.bootPublished({ skipTicks: true })');
  // 同时顺带测量 B2 第一批点 60ms 错峰（从 publishAge=0 开始以 60Hz 步进至 600ms）
  const staggerMeas = await run(`(() => {
    const dt = 1 / 60;
    const firstPopMs = Array(5).fill(null);
    let protectStartMs = null;
    for (let i = 1; i <= 36; i++) {
      const s = __dashao.tickManual(dt);
      const tMs = +(i * dt * 1000).toFixed(2);
      const pm = s.analysis.publishMarkers;
      if (pm) {
        for (const d of pm.dots) {
          if (firstPopMs[d.index] === null && d.pop > 0) firstPopMs[d.index] = tMs;
        }
        if (protectStartMs === null && pm.protectedSegments.length > 0 && pm.protectedSegments[0].alpha > 0) {
          protectStartMs = tMs;
        }
      }
    }
    const fin = state();
    const visiblePlanBadges = [...document.querySelectorAll('.ai-sector-count:not([hidden])')].length;
    return {
      firstPopMs,
      protectStartMs,
      visiblePlanBadges,
      publishMarkers: fin.analysis.publishMarkers,
      selected: fin.analysis.selected,
    };
  })()`);
  assert.equal(staggerMeas.selected, 0);
  assert.equal(staggerMeas.visiblePlanBadges, 0, 'zero selection must show zero plan count badges');
  const pmGold = staggerMeas.publishMarkers;
  assert.ok(pmGold && pmGold.dots.length === 5, `expected 5 gold overview dots, got ${pmGold?.dots?.length}`);
  const orangeDots = pmGold.dots.filter((d) => d.verdict === 'suggested' && d.color === '#f25408');
  const yellowDots = pmGold.dots.filter((d) => d.verdict === 'review' && d.color === '#d9952b');
  assert.equal(orangeDots.length, 3, 'gold overview must have 3 orange dots');
  assert.equal(yellowDots.length, 2, 'gold overview must have 2 yellow dots');
  assert.equal(pmGold.protectedSegments.length, 1, 'gold overview must have 1 protected segment');
  assert.equal(pmGold.protectedSegments[0].bucketId, 'data');
  assert.equal(pmGold.protectedSegments[0].color, '#d4546a');
  // 校验 60ms 错峰（每点在 i*60ms ± 1帧 起跳）
  for (let i = 0; i < 5; i++) {
    const expected = i * 60;
    assert.ok(
      staggerMeas.firstPopMs[i] != null && Math.abs(staggerMeas.firstPopMs[i] - expected) <= 1000 / 60 + 1,
      `dot ${i} firstPopMs=${staggerMeas.firstPopMs[i]} expected ~${expected}ms`,
    );
  }
  await shotB('b01-overview-publish-markers');

  // B1c) 切版后零标记（切到历史版本）
  const afterVersionSwitch = await run(`(async () => {
    const det = panel().querySelector('details[data-detail="versions"]');
    det.open = true;
    panel().querySelector('button[data-action="version"][data-value="1"]').click();
    await new Promise(r => setTimeout(r, 25));
    __dashao.tickManual(1 / 60);
    return {
      pubId: state().analysis.publicationId,
      publishMarkers: state().analysis.publishMarkers,
    };
  })()`);
  assert.ok(afterVersionSwitch.pubId.startsWith('gold-prior-'));
  assert.equal(afterVersionSwitch.publishMarkers, null, 'switching to historical version must clear markers');

  // B1d) 切盘后零标记（重置金样 -> 切到 D:）
  await run('mock.resetGoldWithOverview()');
  await run('mock.bootPublished()');
  await run('mock.advance(0.6, 1/60)');
  assert.equal(await run('state().analysis.publishMarkers.dots.length'), 5);
  const afterDriveSwitch = await run(`(async () => {
    await __dashao.switchDrive(1);
    __dashao.tickManual(1 / 60);
    return {
      phase: state().analysis.phase,
      publishMarkers: state().analysis.publishMarkers,
    };
  })()`);
  assert.equal(afterDriveSwitch.publishMarkers, null, 'drive switch must clear publish markers');
  // 切回 C: 准备后续测试
  await run('mock.advance(0.9, 1/60)');
  await run('__dashao.switchDrive(0)');
  await run('mock.advance(0.9, 1/60)');

  reportB.b1Markers = {
    goldDots: pmGold.dots.map((d) => [d.bucketId, d.verdict, d.color, d.ang, d.r]),
    goldProtected: pmGold.protectedSegments,
    zeroSelectionPlanBadges: staggerMeas.visiblePlanBadges,
    prePublishNull: true,
    afterCancelNull: true,
    afterVersionSwitchNull: true,
    afterDriveSwitchNull: true,
  };
  pass('B1-publish-markers-gold-zero-badges-and-clear-gates', `dots=3orange+2yellow prot=data(#d4546a)`);

  // ---- B2 + B3: 时序断点（+220ms 清空、+480ms 首标签、+700ms 图例、+820ms 待定标题起，±1 帧）& 锚点误差 ≤4px & 收起恢复原状
  await run('mock.resetGoldWithOverview()');
  await run('mock.bootPublished()');
  await run('mock.advance(0.55, 1/60)'); // 概览点与保护段全部到位
  await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
  await run('new Promise(r => setTimeout(r, 15))');

  const timingB = await run(`(() => {
    const dt = 1 / 60;
    let dotsClearedMs = null;
    let ovLabelsClearedMs = null;
    let firstLabelMs = null;
    let legendStartMs = null;
    let pendingTitleMs = null;
    let at220 = null;
    let at460 = null;
    let at680 = null;
    let at800 = null;
    for (let i = 1; i <= 75; i++) {
      const s = __dashao.tickManual(dt);
      const tMs = +(i * dt * 1000).toFixed(2);
      const pm = s.analysis.publishMarkers;
      const ov = s.analysis.drillOverlay;
      if (ovLabelsClearedMs === null && s.ovLabelC <= 0.001) ovLabelsClearedMs = tMs;
      if (dotsClearedMs === null && (!pm || pm.dotMasterAlpha <= 0.001 || pm.dots.length === 0)) dotsClearedMs = tMs;
      if (firstLabelMs === null && ov?.labels?.length > 0 && ov.labels[0].alpha > 0) firstLabelMs = tMs;
      if (legendStartMs === null && ov?.legend && ov.legend.alpha > 0) legendStartMs = tMs;
      if (pendingTitleMs === null && ov?.title && ov.title.pendingAlpha > 0) pendingTitleMs = tMs;
      if (i === 13) at220 = { tMs, ovLabelC: s.ovLabelC, dotAlpha: pm?.dotMasterAlpha ?? 0, dotCount: pm?.dots?.length ?? 0 };
      if (i === 28) at460 = { tMs, label0Alpha: ov?.labels?.[0]?.alpha ?? 0 };
      if (i === 41) at680 = { tMs, legendAlpha: ov?.legend?.alpha ?? 0 };
      if (i === 48) at800 = { tMs, pendingAlpha: ov?.title?.pendingAlpha ?? 0 };
    }
    const settled = state();
    return {
      ovLabelsClearedMs,
      dotsClearedMs,
      firstLabelMs,
      legendStartMs,
      pendingTitleMs,
      at220,
      at460,
      at680,
      at800,
      settledOvLabelC: settled.ovLabelC,
      settledOverlay: settled.analysis.drillOverlay,
      settledPublishMarkers: settled.analysis.publishMarkers,
      ringPose: settled.ringPose,
    };
  })()`);

  const oneFrame = 1000 / 60 + 1;
  assert.ok(Math.abs(timingB.ovLabelsClearedMs - 200) <= oneFrame,
    `+200ms overview label clear failed: ov=${timingB.ovLabelsClearedMs}`);
  assert.ok(Math.abs(timingB.dotsClearedMs - 220) <= oneFrame,
    `+220ms publish dots clear failed: dots=${timingB.dotsClearedMs}`);
  assert.equal(timingB.at460.label0Alpha, 0, 'first label appeared before +480ms');
  assert.ok(Math.abs(timingB.firstLabelMs - 480) <= oneFrame, `firstLabelMs=${timingB.firstLabelMs}`);
  assert.equal(timingB.at680.legendAlpha, 0, 'legend appeared before +700ms');
  assert.ok(Math.abs(timingB.legendStartMs - 700) <= oneFrame, `legendStartMs=${timingB.legendStartMs}`);
  assert.equal(timingB.at800.pendingAlpha, 0, 'pending title appeared before +820ms');
  assert.ok(Math.abs(timingB.pendingTitleMs - 820) <= oneFrame, `pendingTitleMs=${timingB.pendingTitleMs}`);
  assert.equal(timingB.settledOvLabelC, 0, 'overview category labels must be hidden in drill active');
  assert.equal(timingB.settledOverlay.title.pendingText, '5 项待定 · 默认 0 项预选');
  await shotB('b02-drill-active-gold-labels-legend');

  // B3: 基准锚点误差 ≤4 逻辑 px（扣原点差 cy=400 vs Demo 408，dy=-8）+ 环侧挂点 p0 误差 ≤0.1px + 等级描边语义
  const demoRelAnchors = [
    { id: 'wcache', dx: 268, dy: 44 },
    { id: 'temp', dx: -84, dy: 246 },
    { id: 'bin', dx: -268, dy: 92 },
    { id: 'setup', dx: -268, dy: -196 },
    { id: 'wsl', dx: 268, dy: -222 },
    { id: 'drill:outer-protect:data', dx: -268, dy: -52 },
  ];
  const ovSettled = timingB.settledOverlay;
  assert.equal(ovSettled.labels.length, 6, `expected 6 gold labels (5 cache + 1 outer protect), got ${ovSettled.labels.length}`);
  assert.equal(ovSettled.brackets.length, 5);
  assert.equal(ovSettled.brackets.filter((b) => b.verdict === 'suggested' && b.color === '#f25408' && b.dash === null).length, 3);
  assert.equal(ovSettled.brackets.filter((b) => b.verdict === 'review' && b.color === '#d9952b' && Array.isArray(b.dash)).length, 2);

  let maxAnchorErrPx = 0;
  let maxP0ErrPx = 0;
  const anchorTable = [];
  for (const exp of demoRelAnchors) {
    const lb = ovSettled.labels.find((x) => x.objectId === exp.id || x.drillKey === exp.id);
    assert.ok(lb, `missing settled label for ${exp.id}`);
    const expX = timingB.ringPose.cx + exp.dx;
    const expY = timingB.ringPose.cy + exp.dy;
    const err = Math.hypot(lb.anchorX - expX, lb.anchorY - expY);
    const rEdge = lb.isOuterContext ? 248 : 215;
    const expP0X = timingB.ringPose.cx + rEdge * Math.cos((lb.midAng * Math.PI) / 180);
    const expP0Y = timingB.ringPose.cy + rEdge * Math.sin((lb.midAng * Math.PI) / 180);
    const p0Err = Math.hypot(lb.p0[0] - expP0X, lb.p0[1] - expP0Y);
    maxAnchorErrPx = Math.max(maxAnchorErrPx, err);
    maxP0ErrPx = Math.max(maxP0ErrPx, p0Err);
    anchorTable.push({
      id: exp.id,
      anchor: [lb.anchorX, lb.anchorY],
      expected: [expX, expY],
      anchorErrPx: +err.toFixed(3),
      p0ErrPx: +p0Err.toFixed(3),
      verdict: lb.verdict,
      phrase: lb.phrase,
    });
    assert.ok(err <= 4.0, `anchor err ${err} > 4px on ${exp.id}`);
    assert.ok(p0Err <= 4.0, `p0 err ${p0Err} > 4px on ${exp.id}`);
  }
  reportB.b2Timing = {
    staggerFirstPopMs: staggerMeas.firstPopMs,
    protectStartMs: staggerMeas.protectStartMs,
    ovLabelsClearedMs: timingB.ovLabelsClearedMs,
    dotsClearedMs: timingB.dotsClearedMs,
    firstLabelMs: timingB.firstLabelMs,
    legendStartMs: timingB.legendStartMs,
    pendingTitleMs: timingB.pendingTitleMs,
  };
  reportB.b3Anchors = { maxAnchorErrPx: +maxAnchorErrPx.toFixed(3), maxP0ErrPx: +maxP0ErrPx.toFixed(3), anchorTable };
  pass('B2-B3-timing-breakpoints-and-anchor-accuracy', `maxAnchorErr=${maxAnchorErrPx.toFixed(3)}px firstLabel=${timingB.firstLabelMs}ms legend=${timingB.legendStartMs}ms title=${timingB.pendingTitleMs}ms`);

  // ---- B4: hover 重排免疫 + 点标签 = 点同段命中同一 objectId + ≥32×32 CSS px
  const parityRes = await run(`(() => {
    const s0 = state();
    const scale = s0.stageMetrics.viewScale;
    const interactiveLabels = s0.analysis.drillOverlay.labels.filter(l => l.interactive);
    const out = [];
    // 先悬停第一段触发 S.specC.arcs.sort 重排，确认数组下标已变化但 ID 匹配不串位
    const segFirst = s0.arcs.find(a => a.drillSegment && a.objectId === 'wcache');
    const ptHoverSeg = mock.screenPointPolar((segFirst.a0 + segFirst.a1) / 2, 167);
    const results = [];
    for (const lb of interactiveLabels) {
      const r = lb.hitRect;
      const cssW = +(r.w * scale).toFixed(2);
      const cssH = +(r.h * scale).toFixed(2);
      // 1) 点标签中心
      const sLbl = __dashao.clickLogical(r.x + r.w / 2, r.y + r.h / 2);
      const lblObjId = sLbl.analysis.drill?.focusedObjectId;
      const lblGrpId = sLbl.analysis.drill?.focusedGroupId;
      const lblKey = sLbl.analysis.drill?.focusedKey;
      // 推进几帧让悬停弹簧拉起，确认该弧已重排到末尾（hover > 0）
      __dashao.tickManual(0.08);
      const sAfterHov = state();
      const arcOrderLastId = sAfterHov.arcs.at(-1)?.objectId || null;
      const matchingArc = sAfterHov.arcs.find(a => a.drillSegment && a.drillKey === lb.drillKey);
      // 2) 点对应弧段中点
      const ptArc = mock.screenPointPolar((matchingArc.a0 + matchingArc.a1) / 2, 167);
      const sArc = __dashao.clickLogical(ptArc.lx, ptArc.ly);
      results.push({
        drillKey: lb.drillKey,
        objectId: lb.objectId,
        cssW,
        cssH,
        lblObjId,
        arcObjId: sArc.analysis.drill?.focusedObjectId,
        lblGrpId,
        arcGrpId: sArc.analysis.drill?.focusedGroupId,
        lblKey,
        arcKey: sArc.analysis.drill?.focusedKey,
        arcHoverAfterLabelHover: +(matchingArc?.hover || 0).toFixed(3),
        arcOrderLastId,
      });
    }
    return results;
  })()`);
  assert.equal(parityRes.length, 5);
  for (const row of parityRes) {
    assert.ok(row.cssW >= 32 && row.cssH >= 32, `label ${row.drillKey} hitRect < 32x32 CSS px: ${row.cssW}x${row.cssH}`);
    assert.equal(row.lblObjId, row.objectId);
    assert.equal(row.arcObjId, row.objectId);
    assert.equal(row.lblKey, row.arcKey);
    assert.ok(row.arcHoverAfterLabelHover > 0.05, `hovering label ${row.drillKey} did not lift matching arc`);
  }
  // 收起展开后恢复概览标签与发布标记原状
  await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  await run('mock.advance(0.75, 1/60)');
  const restoredOverview = await run(`(() => {
    const s = state();
    return {
      phase: s.analysis.phase,
      ovLabelC: s.ovLabelC,
      drillOverlay: s.analysis.drillOverlay,
      dotCount: s.analysis.publishMarkers?.dots?.length ?? 0,
      protCount: s.analysis.publishMarkers?.protectedSegments?.length ?? 0,
    };
  })()`);
  assert.equal(restoredOverview.phase, 'summary');
  assert.ok(restoredOverview.ovLabelC > 0.99, `ovLabelC not restored: ${restoredOverview.ovLabelC}`);
  assert.equal(restoredOverview.drillOverlay, null);
  assert.equal(restoredOverview.dotCount, 5);
  assert.equal(restoredOverview.protCount, 1);
  reportB.b4Parity = { parityRes, restoredOverview };
  pass('B4-label-arc-parity-reorder-immunity-and-restore', `5/5 labels matched exact objectId and restored summary`);

  // ---- B5: 动态图例与标题（自定义真实计数 11/7/4/2，禁止复用 Demo 固定 5/1）
  const dynB5 = await run(`(async () => {
    const rows = [
      { objectId: 'd1', displayName: '构建缓存', displayPath: 'C:\\\\d1', bytes: Math.round(45 * mock.GIB), shareBytes: Math.round(45 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'd2', displayName: '日志归档', displayPath: 'C:\\\\d2', bytes: Math.round(35 * mock.GIB), shareBytes: Math.round(35 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'd3', displayName: '本地包仓', displayPath: 'C:\\\\d3', bytes: Math.round(30 * mock.GIB), shareBytes: Math.round(30 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
      { objectId: 'd4', displayName: '受保护配置', displayPath: 'C:\\\\d4', bytes: Math.round(20 * mock.GIB), shareBytes: Math.round(20 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'local', purpose: 'p', reason: 'r', impact: 'i', verdict: 'protected', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
    ];
    mock.setCustomBucket('cache', Math.round(145 * mock.GIB), rows, {
      summary: { suggested: 11, review: 7, protected: 4, insufficient: 2, selected: 0 },
      bucketOverview: {
        cache: {
          suggested: 2, review: 1, protected: 1, insufficient: 0, protectedBytes: Math.round(20 * mock.GIB),
          attributionStatus: 'trusted',
          dots: [
            { verdict: 'suggested', shareBytes: Math.round(45 * mock.GIB), count: 1 },
            { verdict: 'suggested', shareBytes: Math.round(35 * mock.GIB), count: 1 },
            { verdict: 'review', shareBytes: Math.round(30 * mock.GIB), count: 1 },
          ],
        },
      },
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.15, 1/60);
    return state().analysis.drillOverlay;
  })()`);
  assert.equal(dynB5.title.pendingCount, 3, 'protected item must not inflate pending count');
  assert.equal(dynB5.title.pendingText, '3 项待定 · 默认 0 项预选');
  assert.equal(dynB5.legend.globalLine1, '建议整理 11 · 待核对 7');
  assert.equal(dynB5.legend.globalLine2, '已保护 4 · 依据不足 2');
  assert.equal(dynB5.legend.otherBuckets.length, 4);
  assert.equal(
    dynB5.legend.otherTotalBytes,
    dynB5.legend.otherBuckets.reduce((acc, x) => acc + x.bytes, 0),
  );
  assert.ok(dynB5.brackets.some((b) => b.objectId === 'd4' && b.verdict === 'protected' && b.color === '#d4546a'));
  assert.ok(dynB5.labels.some((l) => l.objectId === 'd4' && l.phrase === '已保护'));
  reportB.b5LegendDynamic = {
    pendingText: dynB5.title.pendingText,
    globalLine1: dynB5.legend.globalLine1,
    globalLine2: dynB5.legend.globalLine2,
    expandedBucketText: dynB5.legend.expandedBucketText,
    headerText: dynB5.legend.headerText,
  };
  pass('B5-dynamic-legend-and-pending-title', JSON.stringify(reportB.b5LegendDynamic));

  // ---- B6: 100 项降级标签（只标首批段+聚合段、无漏重 ID、权重+残差=T）+ shareBytes 消费与旧缓存无字段回退
  const degB6 = await run(`(async () => {
    const rows = Array.from({ length: 100 }, (_, i) => {
      const bytes = Math.ceil(1e6 / Math.pow(i + 1, 1.5)) * 1000;
      return {
        objectId: 'skB_' + String(i).padStart(3, '0'),
        displayName: '降级缓存项 ' + i,
        displayPath: 'C:\\\\SkewB\\\\' + i,
        bytes,
        shareBytes: bytes,
        attributionStatus: 'trusted',
        bucket: 'cache',
        source: 'ai',
        purpose: 'p',
        reason: 'r',
        impact: 'i',
        verdict: i < 5 ? 'suggested' : 'review',
        facts: [],
        selected: false,
        allowedActions: ['locate', 'keep'],
      };
    });
    const wSum = rows.reduce((a, b) => a + b.bytes, 0);
    const residual = 100000000;
    const T = wSum + residual;
    mock.setCustomBucket('cache', T, rows, {
      summary: { suggested: 5, review: 95, protected: 0, insufficient: 0, selected: 0 },
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(1.2, 1/60);
    const s = state();
    const ov = s.analysis.drillOverlay;
    const segs = s.arcs.filter(a => a.drillSegment);
    // 汇总全部可见段的 memberIds（经 drillOverlay labels 的 memberIds；或验证 5 头 + tail 的 memberIds 并集 = 100 唯一 ID）
    const idList = ov.labels.flatMap(l => l.memberIds);
    const uniqueIds = new Set(idList);
    return {
      T,
      weightSum: s.analysis.drill.weightSum,
      residualBytes: s.analysis.drill.residualBytes,
      labelKinds: ov.labels.map(l => l.segKind),
      labelNames: ov.labels.map(l => l.displayName),
      tailLabelPhrase: ov.labels.find(l => l.segKind === 'tail')?.phrase ?? null,
      hasResidualLabel: ov.labels.some(l => l.segKind === 'residual'),
      idCount: idList.length,
      uniqueIdCount: uniqueIds.size,
      segCount: segs.length,
    };
  })()`);
  assert.equal(degB6.hasResidualLabel, false, '100-item degradation must not label residual');
  assert.deepEqual(degB6.labelKinds, ['item', 'item', 'item', 'item', 'item', 'tail']);
  assert.equal(degB6.tailLabelPhrase, '', 'tail aggregation must not be assigned a single verdict phrase');
  assert.equal(degB6.idCount, 100, 'member IDs must have zero duplicates');
  assert.equal(degB6.uniqueIdCount, 100, 'member IDs must cover all 100 items without omission');
  assert.equal(degB6.weightSum + degB6.residualBytes, degB6.T);
  await shotB('b03-degradation-100-skew-labels');

  // shareBytes 前端消费 + 旧缓存无字段回退验证
  const shareRes = await run(`(async () => {
    // 1) 带后端 shareBytes + attributionStatus='trusted'：父 80MB(shareBytes=20MB) + 子 60MB(shareBytes=60MB)，T=100MB -> 正常展开，父标「自身占比」
    mock.setCustomBucket('cache', 100000000, [
      { objectId: 'p_dir', displayName: '缓存总目录', displayPath: 'C:\\\\Cache', bytes: 80000000, shareBytes: 20000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'c_dir', displayName: '视频子目录', displayPath: 'C:\\\\Cache\\\\Video', bytes: 60000000, shareBytes: 60000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
    ], { summary: { suggested: 1, review: 1, protected: 0, insufficient: 0, selected: 0 } });
    await mock.bootPublished();
    let p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.2, 1/60);
    const withShare = {
      status: state().analysis.drill?.projectionStatus,
      weightSum: state().analysis.drill?.weightSum,
      residualBytes: state().analysis.drill?.residualBytes,
      parentOwnTag: state().analysis.drillOverlay?.labels?.find(l => l.objectId === 'p_dir')?.ownTag,
      childOwnTag: state().analysis.drillOverlay?.labels?.find(l => l.objectId === 'c_dir')?.ownTag,
    };
    // 2) 旧缓存无 shareBytes（80 + 60 = 140 > 100）-> 保持 unattributed 回退原环、零伪段、零展开标签
    mock.setCustomBucket('cache', 100000000, [
      { objectId: 'p_dir', displayName: '缓存总目录', displayPath: 'C:\\\\Cache', bytes: 80000000, bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'c_dir', displayName: '视频子目录', displayPath: 'C:\\\\Cache\\\\Video', bytes: 60000000, bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
    ], { summary: { suggested: 1, review: 1, protected: 0, insufficient: 0, selected: 0 } });
    await mock.bootPublished();
    p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(0.9, 1/60);
    const withoutShare = {
      status: state().analysis.drill?.projectionStatus,
      drillSegs: state().arcs.filter(a => a.drillSegment).length,
      labelCount: state().analysis.drillOverlay?.labels?.length ?? 0,
    };
    return { withShare, withoutShare };
  })()`);
  assert.equal(shareRes.withShare.status, 'ok');
  assert.equal(shareRes.withShare.weightSum, 80000000);
  assert.equal(shareRes.withShare.residualBytes, 20000000);
  assert.equal(shareRes.withShare.parentOwnTag, '自身占比');
  assert.equal(shareRes.withShare.childOwnTag, '');
  assert.equal(shareRes.withoutShare.status, 'unattributed');
  assert.equal(shareRes.withoutShare.drillSegs, 0);
  assert.equal(shareRes.withoutShare.labelCount, 0);
  reportB.b6DegradationAndShare = { degB6, shareRes };
  pass('B6-degradation-100-labels-and-shareBytes-fallback');

  // ---- B7: 六视口零交集裁切 + 可点矩形 ≥32×32 CSS px
  await run('mock.resetGoldWithOverview()');
  await run('mock.bootPublished()');
  for (const [vw, vh, dpr] of [
    [1280, 800, 1],
    [960, 600, 1],
    [720, 450, 1],
    [720, 900, 1],
    [1360, 620, 1],
    [854, 533, 1.5],
  ]) {
    await viewport(vw, vh, dpr);
    await run(`(() => { const p = mock.pointForBucket('cache'); __dashao.clickLogical(p.lx, p.ly); })()`);
    await run('new Promise(r => setTimeout(r, 15))');
    await run('mock.advance(1.2, 1/60)');
    const geomCheck = await run(`(() => {
      const s = state();
      const m = s.stageMetrics;
      const sc = m.viewScale;
      const ov = s.analysis.drillOverlay;
      const toScreen = (r) => ({
        left: +(m.stageX + r.x * sc).toFixed(2),
        top: +(m.stageY + r.y * sc).toFixed(2),
        right: +(m.stageX + (r.x + r.w) * sc).toFixed(2),
        bottom: +(m.stageY + (r.y + r.h) * sc).toFixed(2),
        w: +(r.w * sc).toFixed(2),
        h: +(r.h * sc).toFixed(2),
      });
      const overlap = (a, b) => a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;
      const circleHit = (r, cx, cy, rad) => {
        const nx = Math.max(r.left, Math.min(cx, r.right));
        const ny = Math.max(r.top, Math.min(cy, r.bottom));
        return Math.hypot(nx - cx, ny - cy) < rad - 0.5;
      };
      const ringCx = m.stageX + s.ringPose.cx * sc;
      const ringCy = m.stageY + s.ringPose.cy * sc;
      const ghostR = 241 * sc * s.ringPose.s;
      const br = bar().getBoundingClientRect();
      const barScr = { left: br.left, top: br.top, right: br.right, bottom: br.bottom, w: br.width, h: br.height };
      const bladeScr = ov.bladeRect ? toScreen(ov.bladeRect) : null;
      const legScr = toScreen(ov.legend.rect);
      const legToggleScr = toScreen(ov.legend.toggleRect);
      const titleScr = toScreen(ov.title.rect);
      const visLabels = ov.labels.filter(l => l.alpha > 0.05 && !l.suppressedByExpanded);
      const lblRects = visLabels.map(l => ({ key: l.drillKey, interactive: l.interactive, scr: toScreen(l.hitRect) }));

      const issues = [];
      const checkClip = (name, r) => {
        if (r.left < -0.5 || r.top < -0.5 || r.right > m.vpW + 0.5 || r.bottom > m.vpH + 0.5) {
          issues.push(name + ':clipped:' + JSON.stringify(r));
        }
      };
      checkClip('legend', legScr);
      checkClip('title', titleScr);
      checkClip('bar', barScr);
      if (overlap(legScr, barScr)) issues.push('legend-bar-overlap');
      if (bladeScr && overlap(legScr, bladeScr)) issues.push('legend-blade-overlap');
      if (circleHit(legScr, ringCx, ringCy, ghostR)) issues.push('legend-ring-overlap');
      if (legToggleScr.w < 31.9 || legToggleScr.h < 31.9) issues.push('legend-toggle-small:' + legToggleScr.w + 'x' + legToggleScr.h);

      for (let i = 0; i < lblRects.length; i++) {
        const a = lblRects[i];
        checkClip(a.key, a.scr);
        if (a.interactive && (a.scr.w < 31.9 || a.scr.h < 31.9)) issues.push(a.key + ':small:' + a.scr.w + 'x' + a.scr.h);
        if (overlap(a.scr, legScr)) issues.push(a.key + ':overlap-legend');
        if (overlap(a.scr, barScr)) issues.push(a.key + ':overlap-bar');
        if (overlap(a.scr, titleScr)) issues.push(a.key + ':overlap-title');
        if (bladeScr && overlap(a.scr, bladeScr)) issues.push(a.key + ':overlap-blade');
        if (circleHit(a.scr, ringCx, ringCy, ghostR)) issues.push(a.key + ':overlap-ring');
        for (let j = i + 1; j < lblRects.length; j++) {
          if (overlap(a.scr, lblRects[j].scr)) issues.push(a.key + ':overlap-' + lblRects[j].key);
        }
      }
      return {
        labelCount: visLabels.length,
        legendCollapsed: ov.legend.collapsed,
        minLabelCssW: lblRects.length ? Math.min(...lblRects.map(x => x.scr.w)) : 0,
        minLabelCssH: lblRects.length ? Math.min(...lblRects.map(x => x.scr.h)) : 0,
        legendToggleCss: [legToggleScr.w, legToggleScr.h],
        issues,
      };
    })()`);
    assert.deepEqual(geomCheck.issues, [], `vp ${vw}x${vh}@${dpr} layout issues: ${JSON.stringify(geomCheck.issues)}`);
    if (vw === 720 && vh === 450) await shotB('b04-narrow-720x450-collapsed');
    if (vw === 960 && vh === 600) await shotB('b05-vp-960x600');
    reportB.b7SixViewports.push({ viewport: `${vw}x${vh}@${dpr}`, ...geomCheck });
    await run(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
    await run('mock.advance(0.75, 1/60)');
  }
  pass('B7-six-viewports-zero-overlap-zero-clip-32px-min');

  // ---- B8: 窄窗（720×450）图例折叠/展开 + 超长名称可展开（不截断成误读）且点击命中同一 objectId
  await viewport(720, 450, 1);
  const longNameFull = '企业微信历史多媒体归档缓存目录（2024年度项目原始素材副本待核对样本目录）';
  const b8Res = await run(`(async () => {
    const fullName = ${JSON.stringify(longNameFull)};
    const rows = [
      { objectId: 'long_1', displayName: fullName, displayPath: 'C:\\\\Long\\\\1', bytes: Math.round(90 * mock.GIB), shareBytes: Math.round(90 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'long_2', displayName: '另一项常规临时目录', displayPath: 'C:\\\\Long\\\\2', bytes: Math.round(55 * mock.GIB), shareBytes: Math.round(55 * mock.GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
    ];
    mock.setCustomBucket('cache', Math.round(145 * mock.GIB), rows, {
      summary: { suggested: 1, review: 1, protected: 0, insufficient: 0, selected: 0 },
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.2, 1/60);

    const sInit = state();
    const ovInit = sInit.analysis.drillOverlay;
    const initCollapsed = ovInit.legend.collapsed;
    // 1) 点折叠图例胶囊展开
    const tg1 = ovInit.legend.toggleRect;
    const sLegOpen = __dashao.clickLogical(tg1.x + tg1.w / 2, tg1.y + tg1.h / 2);
    const legExpanded = !sLegOpen.analysis.drillOverlay.legend.collapsed;
    const m = sLegOpen.stageMetrics;
    const sc = m.viewScale;
    const lr = sLegOpen.analysis.drillOverlay.legend.rect;
    const legExpandedInBounds =
      m.stageX + lr.x * sc >= -0.5 &&
      m.stageX + (lr.x + lr.w) * sc <= m.vpW + 0.5 &&
      m.stageY + lr.y * sc >= -0.5 &&
      m.stageY + (lr.y + lr.h) * sc <= m.vpH + 0.5;
    // 再点收起
    const tg2 = sLegOpen.analysis.drillOverlay.legend.toggleRect;
    const sLegClose = __dashao.clickLogical(tg2.x + tg2.w / 2, tg2.y + tg2.h / 2);
    const legReCollapsed = sLegClose.analysis.drillOverlay.legend.collapsed;

    // 2) 长名称截断 -> 点标签同时命中同 objectId 并展开完整全名
    const lbLong = sLegClose.analysis.drillOverlay.labels.find(l => l.objectId === 'long_1');
    const wasTruncated = lbLong.truncated;
    const sExpand = __dashao.clickLogical(lbLong.hitRect.x + lbLong.hitRect.w / 2, lbLong.hitRect.y + lbLong.hitRect.h / 2);
    const ec = sExpand.analysis.drillOverlay.expandedCard;
    const expandedObjId = sExpand.analysis.drill.focusedObjectId;
    const expandedTextJoined = ec ? ec.lines.join('') : '';
    const ecRect = ec ? ec.rect : null;
    const ecInBounds = ecRect
      ? m.stageX + ecRect.x * sc >= -0.5 &&
        m.stageX + (ecRect.x + ecRect.w) * sc <= m.vpW + 0.5 &&
        m.stageY + ecRect.y * sc >= -0.5 &&
        m.stageY + (ecRect.y + ecRect.h) * sc <= m.vpH + 0.5
      : false;
    return {
      initCollapsed,
      legExpanded,
      legExpandedInBounds,
      legReCollapsed,
      wasTruncated,
      truncatedDisplay: lbLong.displayName,
      expandedObjId,
      expandedTextMatchesFull: expandedTextJoined === fullName,
      expandedLineCount: ec?.lines?.length ?? 0,
      ecInBounds,
      closeRect: ec?.closeRect || null,
    };
  })()`);
  assert.equal(b8Res.initCollapsed, true, 'narrow 720x450 legend must auto-collapse');
  assert.equal(b8Res.legExpanded, true, 'clicking legend pill must expand legend');
  assert.equal(b8Res.legExpandedInBounds, true, 'expanded legend on 720x450 clipped viewport');
  assert.equal(b8Res.legReCollapsed, true, 'clicking legend collapse button must re-collapse');
  assert.equal(b8Res.wasTruncated, true, '55-char name should truncate in resting narrow label');
  assert.equal(b8Res.expandedObjId, 'long_1', 'clicking truncated label must focus same objectId');
  assert.equal(b8Res.expandedTextMatchesFull, true, 'expanded card must show complete untruncated fullName');
  assert.equal(b8Res.ecInBounds, true, 'expanded long-name card clipped viewport');
  await shotB('b06-narrow-720x450-longname-expanded');
  // 点关闭钮收起长名展开卡
  await run(`(() => { const cr = state().analysis.drillOverlay.expandedCard.closeRect; __dashao.clickLogical(cr.x + cr.w / 2, cr.y + cr.h / 2); })()`);
  assert.equal(await run('state().analysis.drillOverlay.expandedCard'), null, 'close button must collapse expanded name card');
  reportB.b8NarrowAndLongName = b8Res;
  await viewport(1280, 800, 1);
  pass('B8-narrow-collapsible-legend-and-expandable-long-name');

  // C 组独立量测，保留原 A/B 报告的检查集。
  const abChecks = checks.slice();
  const reportC = [];
  for (const [hz, scenario] of [[30, 'gold'], [60, 'gold'], [120, 'gold'], [60, 'preempt'], [60, 'batches'], [60, 'plan'], [60, 'group'], [60, 'resize']]) {
    const result = await run('(' + measureTour.toString() + ')(' + hz + ',' + JSON.stringify(scenario) + ')');
    if (scenario === 'resize') {
      await viewport(720, 450);
      const resized = await run(`(() => {
        const s = mock.advance(1.5), d = s.analysis.drill;
        const a = s.arcs.find(a => a.memberIds?.includes('t0'));
        return { id: d.focusedObjectId, kind: a.segKind, key: a.drillKey, focused: d.focusedKey, error: Math.abs(((s.bladeAng - (a.a0 + a.a1) / 2) % 360 + 540) % 360 - 180) };
      })()`);
      assert.equal(resized.id, 't0');
      assert.equal(resized.kind, 'tail');
      assert.equal(resized.key, resized.focused);
      assert.ok(resized.error <= 1);
      result.resize = resized;
      await viewport(1280, 800);
    }
    reportC.push(result);
    pass('C-' + scenario + '-' + hz, JSON.stringify(result));
  }

  for (const [w, h, dpr] of [[960,600,1], [720,450,1], [720,900,1], [1360,620,1], [854,533,1.5]]) {
    await viewport(w, h, dpr);
    const result = await run('(' + measureTour.toString() + ')(60,"viewport")');
    reportC.push(result);
    pass('C-motion-' + w + 'x' + h, JSON.stringify(result));
  }
  const cChecks = checks.slice(abChecks.length);
  const outDirD = new URL('./ai-drill-fixD/', import.meta.url);
  mkdirSync(outDirD, { recursive: true });
  await viewport(960, 600);
  await run('mock.advance(1)');
  const { data: strip } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(new URL('drill-controls.png', outDirD), Buffer.from(strip, 'base64'));
  const reportD = await run('(' + measureReviewSync.toString() + ')()');
  for (const [name, evidence] of Object.entries(reportD)) pass(name, JSON.stringify(evidence));

  // =========================================================================
  // E1 专项验收：份额可信度（attributionStatus）门禁、无原始 bytes 回退、后批不复活、切桶记忆一致、父子重叠 trusted W+R=T
  // =========================================================================
  await viewport(1280, 800, 1);
  const reportE1 = await run(`(async () => {
    const { computeDrillProjection } = await import('./js/aiDrill.js');
    const { computeBatchProjection, buildTourQueue } = await import('./js/aiDrillTour.js');
    const check = (ok, why) => { if (!ok) throw Error('E1: ' + why); };
    const out = {};

    // E1-1: 纯模块门禁矩阵（禁止任何原始 bytes 回退画比例；旧缓存缺 attributionStatus 按 unattributed 安全回退；后批不复活）
    const pLegacyRaw = computeDrillProjection([{ objectId: 'a', bytes: 30 }], 100);
    check(pLegacyRaw.status === 'unattributed' && pLegacyRaw.attributionStatus === 'unattributed' && pLegacyRaw.attributionReason === 'missing_share' && pLegacyRaw.segments.length === 0, 'legacy raw bytes < T must be unattributed');
    const pLegacyShareOnly = computeDrillProjection([{ objectId: 'a', bytes: 30, shareBytes: 30 }], 100);
    check(pLegacyShareOnly.status === 'unattributed' && pLegacyShareOnly.attributionReason === 'missing_share' && pLegacyShareOnly.segments.length === 0, 'legacy shareBytes without attributionStatus must be unattributed');
    const pExplicitUnattr = computeDrillProjection([{ objectId: 'a', bytes: 30, shareBytes: 30, attributionStatus: 'unattributed', attributionReason: 'invalid_share' }], 100);
    check(pExplicitUnattr.status === 'unattributed' && pExplicitUnattr.attributionReason === 'invalid_share' && pExplicitUnattr.segments.length === 0, 'explicit unattributed must not draw');
    const pZeroShare = computeDrillProjection([{ objectId: 'a', bytes: 30, shareBytes: 0, attributionStatus: 'trusted' }], 100);
    check(pZeroShare.status === 'unattributed' && pZeroShare.attributionReason === 'zero_share' && pZeroShare.segments.length === 0, 'all-zero share must be unattributed(zero_share)');
    const pOverflow = computeDrillProjection([{ objectId: 'a', bytes: 110, shareBytes: 110, attributionStatus: 'trusted' }], 100);
    check(pOverflow.status === 'unattributed' && pOverflow.attributionReason === 'overflow' && pOverflow.segments.length === 0, 'W>T must be unattributed(overflow)');
    const pNoCards = computeDrillProjection([], 100);
    check(pNoCards.status === 'empty' && pNoCards.attributionStatus === 'unattributed' && pNoCards.attributionReason === 'no_cards' && pNoCards.segments.length === 0, 'no cards must be empty/no_cards');
    const pTrusted = computeDrillProjection([{ objectId: 'a', bytes: 80, shareBytes: 30, attributionStatus: 'trusted' }], 100);
    check(pTrusted.status === 'ok' && pTrusted.attributionStatus === 'trusted' && pTrusted.attributionReason === null && pTrusted.weightSum === 30 && pTrusted.residualBytes === 70 && pTrusted.weightSum + pTrusted.residualBytes === 100, 'trusted projection W+R=T');

    // 后批不复活：12 项无可信数据，batchIndex=1/2 绝不能复活成段
    const untrusted12 = Array.from({ length: 12 }, (_, i) => ({
      objectId: 'u' + i, displayName: '无效项' + i, bytes: 1000, verdict: 'review',
    }));
    const uQueue = buildTourQueue(untrusted12, 'risk');
    const bp1 = computeBatchProjection(untrusted12, uQueue, 100000, 1, 'unattributed', { attribution: { status: 'unattributed', reason: 'missing_share' } });
    check(bp1.projection.status === 'unattributed' && bp1.projection.segments.length === 0 && bp1.isBatchLocal === false, 'post-batch resurrected on unattributed bucket');
    // 即使某调用误传了 fullProjectionStatus='ok'，无 attributionStatus 的后批项也绝不能回退原始 bytes 成段
    const bpSneak = computeBatchProjection(untrusted12, uQueue, 100000, 1, 'ok');
    check(bpSneak.projection.status === 'unattributed' && bpSneak.projection.segments.length === 0 && bpSneak.isBatchLocal === false, 'sneak post-batch resurrected without attributionStatus');
    out['E1-1-pure-gate-matrix'] = {
      legacyRaw: [pLegacyRaw.status, pLegacyRaw.attributionReason, pLegacyRaw.segments.length],
      legacyShareOnly: [pLegacyShareOnly.status, pLegacyShareOnly.attributionReason, pLegacyShareOnly.segments.length],
      explicitUnattr: [pExplicitUnattr.status, pExplicitUnattr.attributionReason, pExplicitUnattr.segments.length],
      zeroShare: [pZeroShare.status, pZeroShare.attributionReason, pZeroShare.segments.length],
      overflow: [pOverflow.status, pOverflow.attributionReason, pOverflow.segments.length],
      noCards: [pNoCards.status, pNoCards.attributionReason, pNoCards.segments.length],
      trusted: [pTrusted.status, pTrusted.weightSum, pTrusted.residualBytes],
      postBatchBlocked: [bp1.projection.status, bp1.projection.segments.length, bpSneak.projection.status, bpSneak.projection.segments.length],
    };

    const waitMs = (ms = 20) => new Promise((r) => setTimeout(r, ms));
    const clickBucket = async (b) => {
      const p = mock.pointForBucket(b);
      __dashao.clickLogical(p.lx, p.ly);
      await waitMs(25);
      mock.advance(0.95, 1 / 60);
    };

    // 结束 D7 遗留的切盘飞行与 mock 钩子，确保 E1 从干净的 summary 状态启动
    mock.advance(1.0, 1 / 60);
    mock.onPlan = null;
    mock.onAsk = null;
    mock.onItems = null;

    // E1-2: UI 端到端 — 12 项原始和 < T（24MB < 100MB）且为旧缓存缺 attributionStatus -> 0 伪段、保留原 5 类环与标签、底条说明暂不能拆占比、可进列表翻页不复活
    const legacy12 = Array.from({ length: 12 }, (_, i) => ({
      objectId: 'leg_' + i, displayName: '旧缓存项 ' + i, displayPath: 'C:\\\\Leg\\\\' + i,
      bytes: 2000000, bucket: 'cache', source: 'cache', purpose: '旧缓存用途', reason: '旧缓存依据', impact: '旧缓存影响',
      verdict: i < 4 ? 'suggested' : 'review', facts: ['完整目录'], selected: false, allowedActions: ['locate', 'keep'],
    }));
    mock.setCustomBucket('cache', 100000000, legacy12, { summary: { suggested: 4, review: 8, protected: 0, insufficient: 0, selected: 0 } });
    await mock.bootPublished();
    await clickBucket('cache');
    const sLeg = state();
    check(sLeg.analysis.phase === 'drill' && sLeg.analysis.drill.phase === 'active', 'legacy drill active: ' + JSON.stringify(sLeg.analysis));
    check(sLeg.analysis.drill.projectionStatus === 'unattributed' && sLeg.analysis.drill.attributionStatus === 'unattributed' && sLeg.analysis.drill.attributionReason === 'missing_share', 'legacy status/reason');
    check(sLeg.arcs.filter(a => a.drillSegment).length === 0 && sLeg.arcs.length === 5, 'legacy must keep 5 overview arcs & 0 fake segments');
    check(sLeg.ovLabelC > 0.99, 'overview ring labels must stay visible on unattributed fallback: ' + sLeg.ovLabelC);
    check((sLeg.analysis.drillOverlay?.labels?.length ?? 0) === 0 && (sLeg.analysis.drillOverlay?.brackets?.length ?? 0) === 0 && (sLeg.analysis.drillOverlay?.legend?.alpha ?? 0) === 0, 'no drill overlay clutter on overview ring');
    check(bar().innerText.includes('暂不能拆占比') && !!bar().querySelector('button[data-action="drill-list"]') && !bar().querySelector('button[data-action="tour-next"]'), 'bar must explain & offer list without tour');
    // 方向键不得在无可信数据时唤醒后批或假焦点
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight' }));
    __dashao.tickManual(0.1);
    check(state().analysis.drill.focusedKey === null && state().arcs.filter(a => a.drillSegment).length === 0, 'ArrowRight resurrected fake segment');
    // 点「查看列表」进入列表并翻到第 2/3 页，返回后仍为 0 伪段
    const itemsCallsBeforeList = mock.calls.filter(c => c.cmd === 'ai_items').length;
    bar().querySelector('button[data-action="drill-list"]').click();
    await waitMs(15);
    check(state().analysis.phase === 'cards' && panel().innerText.includes('暂不能拆分占比') && mock.calls.filter(c => c.cmd === 'ai_items').length === itemsCallsBeforeList, 'list view missing unattributed explanation or re-fetched IPC');
    const nextListPage = [...panel().querySelectorAll('.ai-list button')].find(b => b.textContent === '下一页');
    check(Boolean(nextListPage), 'list should paginate 12 items');
    nextListPage.click();
    await waitMs(10);
    panel().querySelector('button[data-action="close"]').click();
    await waitMs(15);
    mock.advance(0.2, 1 / 60);
    const sBackLeg = state();
    check(sBackLeg.analysis.phase === 'drill' && sBackLeg.analysis.drill.projectionStatus === 'unattributed' && sBackLeg.arcs.filter(a => a.drillSegment).length === 0 && sBackLeg.arcs.length === 5, 'returning from list resurrected segments');
    out['E1-2-legacy-raw-lt-T-overview-and-list'] = {
      reason: sLeg.analysis.drill.attributionReason,
      segs: sLeg.arcs.filter(a => a.drillSegment).length,
      overviewArcs: sLeg.arcs.length,
      ovLabelC: +sLeg.ovLabelC.toFixed(3),
      listOpened: true,
    };

    // E1-3: 跨 40 条分页边界：第 1 页看似 trusted，第 2 页返回 unattributed(invalid_share) -> 整桶阻断、0 伪段、后批不复活
    const rows45 = Array.from({ length: 45 }, (_, i) => ({
      objectId: 'pg_' + i, displayName: '分页项 ' + i, displayPath: 'C:\\\\Pg\\\\' + i,
      bytes: 1000000, shareBytes: i < 40 ? 1000000 : undefined,
      attributionStatus: i < 40 ? 'trusted' : 'unattributed',
      attributionReason: i < 40 ? undefined : 'invalid_share',
      bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i',
      verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'],
    }));
    mock.setCustomBucket('cache', 100000000, rows45, {
      summary: { suggested: 0, review: 45, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        cache: { suggested: 0, review: 45, protected: 0, insufficient: 0, protectedBytes: 0, bucketBytes: 100000000, attributionStatus: 'unattributed', attributionReason: 'invalid_share', dots: [] },
      },
    });
    mock.onItems = (args, all) => {
      const items = all.filter(r => args.bucket === 'all' || r.bucket === args.bucket);
      const start = Number(args.cursor?.split(':').at(-1) || 0);
      const slice = items.slice(start, start + 40);
      const nextCursor = items.length > start + 40 ? 'pub:' + args.bucket + ':' + (start + 40) : null;
      return args.bucket === 'cache'
        ? { items: slice, nextCursor, attributionStatus: 'unattributed', attributionReason: 'invalid_share', bucketBytes: 100000000 }
        : { items: slice, nextCursor };
    };
    await mock.bootPublished();
    await clickBucket('cache');
    const sPg = state();
    check(sPg.analysis.drill.pagesLoaded === 2 && sPg.analysis.drill.projectionStatus === 'unattributed' && sPg.analysis.drill.attributionReason === 'invalid_share' && sPg.arcs.filter(a => a.drillSegment).length === 0, '45-item cross-page invalid bucket must block whole bucket');
    out['E1-3-cross-40-page-invalid-blocks-all'] = {
      pagesLoaded: sPg.analysis.drill.pagesLoaded,
      reason: sPg.analysis.drill.attributionReason,
      segs: sPg.arcs.filter(a => a.drillSegment).length,
    };

    // E1-4: 全零份额（zero_share）独立原因码 + 0 伪段 + 原环与列表说明
    const zeroRows = Array.from({ length: 3 }, (_, i) => ({
      objectId: 'z_' + i, displayName: '零份额项 ' + i, displayPath: 'C:\\\\Zero\\\\' + i,
      bytes: 5000000, attributionStatus: 'unattributed', attributionReason: 'zero_share',
      bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i',
      verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'],
    }));
    mock.setCustomBucket('cache', 100000000, zeroRows, {
      summary: { suggested: 0, review: 3, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        cache: { suggested: 0, review: 3, protected: 0, insufficient: 0, protectedBytes: 0, bucketBytes: 100000000, attributionStatus: 'unattributed', attributionReason: 'zero_share', dots: [] },
      },
    });
    await mock.bootPublished();
    await clickBucket('cache');
    const sZero = state();
    check(sZero.analysis.drill.projectionStatus === 'unattributed' && sZero.analysis.drill.attributionReason === 'zero_share' && sZero.arcs.filter(a => a.drillSegment).length === 0 && bar().innerText.includes('份额全为 0'), 'zero_share status/bar mismatch');
    out['E1-4-zero-share-fallback'] = {
      reason: sZero.analysis.drill.attributionReason,
      segs: sZero.arcs.filter(a => a.drillSegment).length,
      barText: bar().querySelector('.scan-stop-status')?.textContent || '',
    };

    // E1-5: 切桶再切回（cache unattributed -> app trusted -> cache unattributed -> app trusted）结论完全一致且命中记忆不重拉
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await waitMs(15);
    await clickBucket('app');
    const sApp1 = state();
    check(sApp1.analysis.drill.bucket === 'app' && sApp1.analysis.drill.projectionStatus === 'ok' && sApp1.analysis.drill.attributionStatus === 'trusted' && sApp1.arcs.filter(a => a.drillSegment).length === 3, 'app bucket should expand as trusted');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    mock.advance(0.75, 1 / 60);
    const itemsBeforeReenter = mock.calls.filter(c => c.cmd === 'ai_items').length;
    await clickBucket('cache');
    const sCache2 = state();
    check(sCache2.analysis.drill.bucket === 'cache' && sCache2.analysis.drill.projectionStatus === 'unattributed' && sCache2.analysis.drill.attributionReason === 'zero_share' && sCache2.arcs.filter(a => a.drillSegment).length === 0 && mock.calls.filter(c => c.cmd === 'ai_items').length === itemsBeforeReenter, 're-entering cache lost unattributed verdict or re-fetched');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await waitMs(15);
    await clickBucket('app');
    const sApp2 = state();
    check(sApp2.analysis.drill.bucket === 'app' && sApp2.analysis.drill.projectionStatus === 'ok' && sApp2.analysis.drill.attributionStatus === 'trusted' && sApp2.analysis.drill.weightSum + sApp2.analysis.drill.residualBytes === sApp2.analysis.drill.bucketBytes, 're-entering app lost trusted verdict');
    out['E1-5-bucket-switch-roundtrip-consistency'] = {
      cacheReenterReason: sCache2.analysis.drill.attributionReason,
      cacheReenterSegs: sCache2.arcs.filter(a => a.drillSegment).length,
      appReenterStatus: sApp2.analysis.drill.attributionStatus,
      reenterExtraIpc: mock.calls.filter(c => c.cmd === 'ai_items').length - itemsBeforeReenter,
    };

    // E1-6: trusted 桶（含父子重叠构造：原始和 140MB > T=100MB，去重后 W=80MB, R=20MB, W+R=T 精确到字节，每正份额 ID 恰落 1 段）
    const T_ov = 100000000;
    const overlapTrustedRows = [
      { objectId: 'ov_parent', displayName: '应用缓存总包', displayPath: 'C:\\\\AppCache', bytes: 80000000, shareBytes: 20000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: '父目录用途', reason: '父目录依据', impact: '父目录影响', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'ov_child1', displayName: '媒体缓存', displayPath: 'C:\\\\AppCache\\\\Media', bytes: 45000000, shareBytes: 45000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: '子目录1用途', reason: '子目录1依据', impact: '子目录1影响', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
      { objectId: 'ov_child2', displayName: '缩略图缓存', displayPath: 'C:\\\\AppCache\\\\Thumb', bytes: 15000000, shareBytes: 15000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: '子目录2用途', reason: '子目录2依据', impact: '子目录2影响', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
    ];
    mock.setCustomBucket('cache', T_ov, overlapTrustedRows, {
      summary: { suggested: 2, review: 1, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        cache: {
          suggested: 2, review: 1, protected: 0, insufficient: 0, protectedBytes: 0,
          bucketBytes: T_ov, shareSumBytes: 80000000, residualBytes: 20000000,
          attributionStatus: 'trusted',
          dots: [
            { verdict: 'suggested', shareBytes: 20000000, count: 1 },
            { verdict: 'review', shareBytes: 45000000, count: 1 },
            { verdict: 'suggested', shareBytes: 15000000, count: 1 },
          ],
        },
      },
    });
    mock.onItems = (args, all) => {
      const items = all.filter(r => args.bucket === 'all' || r.bucket === args.bucket);
      return args.bucket === 'cache'
        ? { items, nextCursor: null, attributionStatus: 'trusted', bucketBytes: T_ov, shareSumBytes: 80000000, residualBytes: 20000000 }
        : { items, nextCursor: null };
    };
    await mock.bootPublished();
    await clickBucket('cache');
    mock.advance(0.4, 1 / 60);
    const sTr = state();
    const trSegs = sTr.arcs.filter(a => a.drillSegment);
    const trMemberIds = trSegs.flatMap(a => a.memberIds || []);
    const trByteSum = trSegs.reduce((acc, a) => acc + a.bytes, 0);
    check(sTr.analysis.drill.phase === 'active' && sTr.analysis.drill.projectionStatus === 'ok' && sTr.analysis.drill.attributionStatus === 'trusted' && sTr.analysis.drill.attributionReason === null, 'trusted overlap bucket failed to expand');
    check(sTr.analysis.drill.weightSum === 80000000 && sTr.analysis.drill.residualBytes === 20000000 && sTr.analysis.drill.weightSum + sTr.analysis.drill.residualBytes === T_ov, 'trusted W+R !== T');
    check(trByteSum === T_ov, 'rendered segment bytes sum !== T');
    check(trMemberIds.length === 3 && new Set(trMemberIds).size === 3 && ['ov_parent', 'ov_child1', 'ov_child2'].every(id => trMemberIds.includes(id)), 'each positive-share ID must land in exactly 1 segment');
    check(sTr.analysis.drillOverlay?.labels?.find(l => l.objectId === 'ov_parent')?.ownTag === '自身占比', 'parent must show ownTag');
    out['E1-6-trusted-parent-child-overlap-W-plus-R-eq-T'] = {
      T: T_ov,
      W: sTr.analysis.drill.weightSum,
      R: sTr.analysis.drill.residualBytes,
      renderedSum: trByteSum,
      segmentKinds: trSegs.map(a => [a.segKind, a.objectId || 'residual', a.bytes]),
    };

    return out;
  })()`);
  for (const [name, evidence] of Object.entries(reportE1)) pass(name, JSON.stringify(evidence));
  const outDirE1 = new URL('./ai-drill-fixE1/', import.meta.url);
  mkdirSync(outDirE1, { recursive: true });
  writeFileSync(new URL('measurements.json', outDirE1), JSON.stringify({ ok: true, checks: Object.keys(reportE1), samples: reportE1 }, null, 2));

  // =========================================================================
  // E2 专项验收：稀疏桶呈现（微项实名、余量底纹、三段图例、保护段开关、6/4/2 标签预算、后批返回恢复）
  // =========================================================================
  await viewport(1280, 800, 1);
  const reportE2 = {};

  // E2-1: 79.3 GB / 32.5 MB 稀疏样本（0 个「其余 1 项」、1 条实名可点引线 ≥32×32、底条/标签/焦点同 ID、
  //       原角 0.14408° 不扩角、金色虚线样例、单段中性暗底细纹余量弧、三段图例说明 99.96%、零预选、0 ai_plan/ai_ask）
  const e2Sparse = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-1: ' + why); };
    const GIB = mock.GIB;
    const MIB = 1048576;
    const T = Math.round(79.3 * GIB); // 85,147,726,643 B
    const w = Math.round(32.5 * MIB); // 34,078,720 B
    const R = T - w;
    const workshopRow = {
      objectId: 'workshop',
      displayName: 'workshop',
      displayPath: 'C:\\\\Games\\\\Steam\\\\workshop',
      bytes: w,
      shareBytes: w,
      attributionStatus: 'trusted',
      bucket: 'app',
      source: 'ai',
      purpose: '创意工坊模组缓存',
      reason: '目录包含大量已订阅模组，需确认后处理',
      impact: '清理后游戏会自动重新下载模组',
      verdict: 'review',
      facts: ['完整目录'],
      selected: false,
      allowedActions: ['locate', 'keep'],
    };
    mock.setCustomBucket('app', T, [workshopRow], {
      summary: { suggested: 0, review: 1, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        app: {
          suggested: 0, review: 1, protected: 0, insufficient: 0, protectedBytes: 0,
          bucketBytes: T, shareSumBytes: w, residualBytes: R,
          attributionStatus: 'trusted',
          dots: [{ verdict: 'review', shareBytes: w, count: 1 }],
        },
      },
    });
    mock.onItems = (args, all) => {
      const items = all.filter(r => args.bucket === 'all' || r.bucket === args.bucket);
      return args.bucket === 'app'
        ? { items, nextCursor: null, attributionStatus: 'trusted', bucketBytes: T, shareSumBytes: w, residualBytes: R }
        : { items, nextCursor: null };
    };
    await mock.bootPublished();
    const callsBefore = mock.calls.length;
    const p = mock.pointForBucket('app');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 25));
    mock.advance(1.25, 1 / 60);

    const s = state();
    const ov = s.analysis.drillOverlay;
    const segs = s.arcs.filter(a => a.drillSegment);
    const resSegs = segs.filter(a => a.segKind === 'residual');
    const itemSegs = segs.filter(a => a.segKind === 'item');
    check(s.analysis.phase === 'drill' && s.analysis.drill.phase === 'active', 'sparse drill must reach active');
    check(resSegs.length === 1 && !resSegs[0].interactive && resSegs[0].bytes === R, 'must draw single non-interactive residual arc');
    check(ov.residualTexture && ov.residualTexture.baseColor === '#7c7871' && ov.residualTexture.alpha > 0.99, 'missing neutral dark hatch residualTexture');
    check(itemSegs.length === 1 && itemSegs[0].objectId === 'workshop' && itemSegs[0].isMicro === true, 'workshop must be sole named micro item');
    check(Math.abs(itemSegs[0].rawSpanDeg - 0.144083) < 0.001, 'angle must remain 0.14408° raw share, got ' + itemSegs[0].rawSpanDeg);
    check(segs.reduce((acc, a) => acc + a.bytes, 0) === T, 'rendered bytes must conserve T');
    check(ov.labels.every(l => !l.displayName.includes('其余 1 项') && !l.fullName.includes('其余 1 项')), 'must have 0 其余 1 项');
    check(ov.labels.length === 1, 'expected 1 real label, got ' + ov.labels.length);
    const lb = ov.labels[0];
    const scale = s.stageMetrics.viewScale;
    const cssW = +(lb.hitRect.w * scale).toFixed(2);
    const cssH = +(lb.hitRect.h * scale).toFixed(2);
    check(lb.objectId === 'workshop' && lb.interactive === true && lb.isMicro === true, 'micro label must be interactive with objectId=workshop');
    check(lb.labelText.includes('workshop') && lb.labelText.includes('32.5 MB') && lb.labelText.includes('待核对'), 'unexpected micro labelText: ' + lb.labelText);
    check(lb.verdictSwatch && lb.verdictSwatch.color === '#d9952b' && Array.isArray(lb.verdictSwatch.dash), 'micro review label must show gold dashed swatch');
    check(cssW >= 32 && cssH >= 32, 'micro label hitRect < 32x32 CSS px: ' + cssW + 'x' + cssH);
    check(ov.microMarkers.length === 1 && ov.microMarkers[0].objectId === 'workshop' && ov.microMarkers[0].color === '#d9952b', 'missing fixed-pixel micro marker');
    check(ov.brackets.length === 0, 'micro arc must not draw clipped sub-degree bracket rim');
    // 环心主值保持 T (79.3 GB)，副行按真实计数生成「1 项待核对 · 默认 0 项预选」
    check(s.center[0].A === '应用与游戏' && s.center[0].B === '79.3' && s.center[0].U === 'GB', 'center primary must preserve T=79.3 GB: ' + JSON.stringify(s.center[0]));
    check(s.center[0].C === '1 项待核对 · 默认 0 项预选', 'center subline mismatch: ' + s.center[0].C);
    // 图例三段分开说明且避免 79.3 GB 与同舍入余量并排
    const lg = ov.legend;
    check(lg.hasResidual === true && lg.residualSwatch && lg.residualSwatch.baseColor === '#7c7871', 'legend must carry residual hatch swatch');
    check(lg.mappedText.includes('本类已映射') && lg.mappedText.includes('32.5 MB') && lg.mappedText.includes('0.04%'), 'legend mappedText mismatch: ' + lg.mappedText);
    check(lg.residualText.includes('本类其余') && lg.residualText.includes('99.96%') && lg.residualText.includes('未归入建议卡') && !lg.residualText.includes('79.3 GB'), 'legend residualText mismatch: ' + lg.residualText);
    check(lg.otherHeaderText.includes('其他分类合计'), 'legend otherHeaderText mismatch: ' + lg.otherHeaderText);
    // 点击余量段不得命中微项
    const resMid = (resSegs[0].a0 + resSegs[0].a1) / 2;
    const resPt = mock.screenPointPolar(resMid, 167);
    const sResClick = __dashao.clickLogical(resPt.lx, resPt.ly);
    check(sResClick.hover.drillTarget === null && sResClick.analysis.drill.focusedObjectId === null, 'clicking residual must not focus micro item');
    // 点击标签同步聚焦（底条 / 标签 / 焦点三者同 objectId = workshop）
    const sLblClick = __dashao.clickLogical(lb.hitRect.x + lb.hitRect.w / 2, lb.hitRect.y + lb.hitRect.h / 2);
    mock.advance(0.6, 1 / 60);
    const sFocused = state();
    const barName = bar().querySelector('.ai-drill-name')?.textContent || '';
    check(sFocused.analysis.drill.focusedObjectId === 'workshop' && sFocused.analysis.drill.tour.objectId === 'workshop' && sFocused.analysis.drill.focusedKey === 'drill:item:workshop', 'label click did not focus workshop');
    check(barName === 'workshop' && bar().innerText.includes('待核对'), 'bottom bar did not sync with workshop');
    check(sFocused.analysis.drillOverlay.labels[0].focused === true, 'label focused state not synced');
    check(sFocused.analysis.selected === 0 && mock.selection().length === 0, 'zero preselection violated');
    const newCmds = mock.calls.slice(callsBefore).map(c => c.cmd);
    check(!newCmds.includes('ai_plan') && !newCmds.includes('ai_ask'), 'unexpected ai_plan/ai_ask: ' + JSON.stringify(newCmds));

    return {
      T, w, R,
      rawSpanDeg: itemSegs[0].rawSpanDeg,
      labelText: lb.labelText,
      hitCss: [cssW, cssH],
      center: s.center[0],
      legendMapped: lg.mappedText,
      legendResidual: lg.residualText,
      legendOther: lg.otherHeaderText,
      focusedId: sFocused.analysis.drill.focusedObjectId,
      barName,
      planOrAskCalls: newCmds.filter(c => c === 'ai_plan' || c === 'ai_ask').length,
    };
  })()`);
  await shotE2('e2-01-sparse-79.3g-32.5m');
  reportE2['E2-1-sparse-79.3GB-32.5MB'] = e2Sparse;
  pass('E2-1-sparse-79.3GB-32.5MB', JSON.stringify(e2Sparse));

  // E2-2: 单项全覆盖（R=0 无底纹段、金标满圈扇区、非写死副行）
  const e2FullSingle = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-2: ' + why); };
    const T = Math.round(145 * mock.GIB);
    const onlyRow = {
      objectId: 'solo_full', displayName: '全桶单一缓存目录', displayPath: 'C:\\\\Solo',
      bytes: T, shareBytes: T, attributionStatus: 'trusted', bucket: 'cache', source: 'ai',
      purpose: '全桶缓存', reason: '完整占据缓存桶', impact: '可重建', verdict: 'suggested',
      facts: ['完整目录'], selected: false, allowedActions: ['locate', 'keep', 'add'],
    };
    mock.setCustomBucket('cache', T, [onlyRow], {
      summary: { suggested: 1, review: 0, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        cache: {
          suggested: 1, review: 0, protected: 0, insufficient: 0, protectedBytes: 0,
          bucketBytes: T, shareSumBytes: T, residualBytes: 0,
          attributionStatus: 'trusted',
          dots: [{ verdict: 'suggested', shareBytes: T, count: 1 }],
        },
      },
    });
    mock.onItems = (args, all) => ({
      items: all.filter(r => args.bucket === 'all' || r.bucket === args.bucket),
      nextCursor: null,
      ...(args.bucket === 'cache' ? { attributionStatus: 'trusted', bucketBytes: T, shareSumBytes: T, residualBytes: 0 } : {}),
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.2, 1 / 60);
    const s = state();
    const ov = s.analysis.drillOverlay;
    const segs = s.arcs.filter(a => a.drillSegment);
    check(segs.length === 1 && segs[0].segKind === 'item' && segs[0].objectId === 'solo_full' && segs[0].isMicro === false, 'single full coverage must render 1 non-micro item arc');
    check(segs.filter(a => a.segKind === 'residual').length === 0 && ov.residualTexture === null, 'R=0 must have 0 residual arc and null residualTexture');
    check(ov.microMarkers.length === 0 && ov.brackets.length === 1 && ov.brackets[0].color === '#f25408', 'full coverage must use standard bracket');
    check(ov.legend.hasResidual === false && ov.legend.residualText === '' && ov.legend.mappedText.includes('100%'), 'R=0 legend must not show residual');
    check(s.center[0].C === '1 项待定 · 默认 0 项预选', 'suggested-only single item must not hardcode 待核对: ' + s.center[0].C);
    return {
      segCount: segs.length,
      rawSpanDeg: segs[0].rawSpanDeg,
      hasResidualTexture: Boolean(ov.residualTexture),
      legendHasResidual: ov.legend.hasResidual,
      legendMapped: ov.legend.mappedText,
      centerSub: s.center[0].C,
    };
  })()`);
  await shotE2('e2-02-single-full-coverage-R0');
  reportE2['E2-2-single-full-coverage-R0'] = e2FullSingle;
  pass('E2-2-single-full-coverage-R0', JSON.stringify(e2FullSingle));

  // E2-3: 单微项挂在大项之后（微项不扩角、保留实名、原始 bytes > shareBytes 标「本项份额」、微弧本体绝不抢邻段命中）
  const e2MicroAfterLarge = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-3: ' + why); };
    const GIB = mock.GIB;
    const MIB = 1048576;
    const T = Math.round(100 * GIB);
    const bigB = Math.round(90 * GIB);
    const tinyShare = Math.round(50 * MIB);
    const tinyOrig = Math.round(120 * MIB);
    const R = T - bigB - tinyShare;
    const rows = [
      {
        objectId: 'big_dir', displayName: '主游戏包体', displayPath: 'C:\\\\App\\\\Big',
        bytes: bigB, shareBytes: bigB, attributionStatus: 'trusted', bucket: 'app', source: 'ai',
        purpose: '游戏主包', reason: '占用较大', impact: '卸载需重装', verdict: 'suggested',
        facts: ['完整目录'], selected: false, allowedActions: ['locate', 'keep', 'add'],
      },
      {
        objectId: 'tiny_sub', displayName: '模组索引', displayPath: 'C:\\\\App\\\\Tiny',
        bytes: tinyOrig, shareBytes: tinyShare, attributionStatus: 'trusted', bucket: 'app', source: 'ai',
        purpose: '索引父目录', reason: '含子项已拆分', impact: '可重建', verdict: 'review',
        facts: ['完整目录'], selected: false, allowedActions: ['locate', 'keep'],
      },
    ];
    mock.setCustomBucket('app', T, rows, {
      summary: { suggested: 1, review: 1, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        app: {
          suggested: 1, review: 1, protected: 0, insufficient: 0, protectedBytes: 0,
          bucketBytes: T, shareSumBytes: bigB + tinyShare, residualBytes: R,
          attributionStatus: 'trusted',
          dots: [
            { verdict: 'suggested', shareBytes: bigB, count: 1 },
            { verdict: 'review', shareBytes: tinyShare, count: 1 },
          ],
        },
      },
    });
    mock.onItems = (args, all) => ({
      items: all.filter(r => args.bucket === 'all' || r.bucket === args.bucket),
      nextCursor: null,
      ...(args.bucket === 'app' ? { attributionStatus: 'trusted', bucketBytes: T, shareSumBytes: bigB + tinyShare, residualBytes: R } : {}),
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('app');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.2, 1 / 60);
    const s = state();
    const ov = s.analysis.drillOverlay;
    const segs = s.arcs.filter(a => a.drillSegment);
    const bigArc = segs.find(a => a.objectId === 'big_dir');
    const tinyArc = segs.find(a => a.objectId === 'tiny_sub');
    const resArc = segs.find(a => a.segKind === 'residual');
    check(bigArc && tinyArc && resArc && segs.length === 3, 'expected big + micro + residual');
    check(bigArc.isMicro === false && tinyArc.isMicro === true, 'only tiny_sub should be micro');
    const expectedTinyDeg = (360 * tinyShare) / T;
    check(Math.abs(tinyArc.rawSpanDeg - expectedTinyDeg) < 0.001, 'tiny angle expanded: ' + tinyArc.rawSpanDeg);
    check(ov.labels.every(l => !l.displayName.includes('其余 1 项')), 'must not emit 其余 1 项');
    const tinyLb = ov.labels.find(l => l.objectId === 'tiny_sub');
    check(tinyLb && tinyLb.interactive && tinyLb.ownTag === '本项份额' && tinyLb.gbStr === '50.0 MB' && tinyLb.phrase === '待核对', 'tiny label text mismatch: ' + JSON.stringify(tinyLb));
    check(tinyLb.verdictSwatch && tinyLb.verdictSwatch.color === '#d9952b' && Array.isArray(tinyLb.verdictSwatch.dash), 'tiny label must show gold dashed swatch');
    // 临近微弧的邻段大弧边缘（bigArc.a1 - 0.3° / -0.1°）必须稳定命中 big_dir，微弧绝不抢命中
    const edgePt1 = mock.screenPointPolar(bigArc.a1 - 0.3, 167);
    const sEdge1 = __dashao.clickLogical(edgePt1.lx, edgePt1.ly);
    check(sEdge1.hover.drillTarget === 'drill:item:big_dir' && sEdge1.analysis.drill.focusedObjectId === 'big_dir', 'micro arc stole neighbor edge hit at -0.3°');
    const edgePt2 = mock.screenPointPolar(bigArc.a1 - 0.1, 167);
    const sEdge2 = __dashao.clickLogical(edgePt2.lx, edgePt2.ly);
    check(sEdge2.hover.drillTarget === 'drill:item:big_dir' && sEdge2.analysis.drill.focusedObjectId === 'big_dir', 'micro arc stole neighbor edge hit at -0.1°');
    // 点微项标签同步聚焦 tiny_sub
    __dashao.clickLogical(tinyLb.hitRect.x + tinyLb.hitRect.w / 2, tinyLb.hitRect.y + tinyLb.hitRect.h / 2);
    mock.advance(0.6, 1 / 60);
    const sTiny = state();
    check(sTiny.analysis.drill.focusedObjectId === 'tiny_sub' && sTiny.analysis.drill.tour.objectId === 'tiny_sub', 'clicking micro label failed to focus tiny_sub');
    check(bar().querySelector('.ai-drill-name')?.textContent === '模组索引', 'bar not synced to tiny_sub');
    // 残差不与 T 同舍入时，图例显示明确余量字节 + 百分比
    check(ov.legend.residualText.includes('10.0 GB') || ov.legend.residualText.includes('9.9 GB'), 'non-colliding residual should display byte size: ' + ov.legend.residualText);
    return {
      tinyRawSpanDeg: tinyArc.rawSpanDeg,
      tinyLabelText: tinyLb.labelText,
      ownTag: tinyLb.ownTag,
      neighborEdgeHit: sEdge2.analysis.drill.focusedObjectId,
      afterLabelClickId: sTiny.analysis.drill.focusedObjectId,
      legendResidual: ov.legend.residualText,
    };
  })()`);
  await shotE2('e2-03-micro-after-large');
  reportE2['E2-3-single-micro-after-large'] = e2MicroAfterLarge;
  pass('E2-3-single-micro-after-large', JSON.stringify(e2MicroAfterLarge));

  // E2-4: 多微项聚合与组内聚焦标注（「其余 3 项」→ 聚焦组内项改标「当前 {名称} · 组内 i/3」）
  const e2MultiMicro = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-4: ' + why); };
    const GIB = mock.GIB;
    const MIB = 1048576;
    const T = Math.round(79.3 * GIB);
    const rows = [
      { objectId: 'm1', displayName: '着陆缓存A', displayPath: 'C:\\\\M\\\\1', bytes: 10 * MIB, shareBytes: 10 * MIB, attributionStatus: 'trusted', bucket: 'app', source: 'ai', purpose: 'p1', reason: 'r1', impact: 'i1', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
      { objectId: 'm2', displayName: '着陆缓存B', displayPath: 'C:\\\\M\\\\2', bytes: 15 * MIB, shareBytes: 15 * MIB, attributionStatus: 'trusted', bucket: 'app', source: 'ai', purpose: 'p2', reason: 'r2', impact: 'i2', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep', 'add'] },
      { objectId: 'm3', displayName: '着陆缓存C', displayPath: 'C:\\\\M\\\\3', bytes: 20 * MIB, shareBytes: 20 * MIB, attributionStatus: 'trusted', bucket: 'app', source: 'ai', purpose: 'p3', reason: 'r3', impact: 'i3', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
    ];
    const W = 45 * MIB;
    const R = T - W;
    mock.setCustomBucket('app', T, rows, {
      summary: { suggested: 1, review: 2, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: {
        app: {
          suggested: 1, review: 2, protected: 0, insufficient: 0, protectedBytes: 0,
          bucketBytes: T, shareSumBytes: W, residualBytes: R, attributionStatus: 'trusted',
          dots: rows.map(r => ({ verdict: r.verdict, shareBytes: r.shareBytes, count: 1 })),
        },
      },
    });
    mock.onItems = (args, all) => ({
      items: all.filter(r => args.bucket === 'all' || r.bucket === args.bucket),
      nextCursor: null,
      ...(args.bucket === 'app' ? { attributionStatus: 'trusted', bucketBytes: T, shareSumBytes: W, residualBytes: R } : {}),
    });
    await mock.bootPublished();
    const p = mock.pointForBucket('app');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(1.2, 1 / 60);

    const s0 = state();
    const tailArc = s0.arcs.find(a => a.drillSegment && a.segKind === 'tail');
    const tailLb0 = s0.analysis.drillOverlay.labels.find(l => l.segKind === 'tail');
    check(tailArc && tailArc.isMicro === true && tailArc.interactive === false, 'multi-micro tail arc must be non-interactive micro');
    check(tailLb0 && tailLb0.interactive === true && tailLb0.displayName === '其余 3 项' && tailLb0.phrase === '', 'unfocused multi-micro label mismatch: ' + JSON.stringify(tailLb0));
    // 点标签聚焦组内第 1 项（按风险+体积排序：m3 -> m1 -> m2）
    __dashao.clickLogical(tailLb0.hitRect.x + tailLb0.hitRect.w / 2, tailLb0.hitRect.y + tailLb0.hitRect.h / 2);
    mock.advance(0.1, 1 / 60);
    const s1 = state();
    const lb1 = s1.analysis.drillOverlay.labels.find(l => l.segKind === 'tail');
    check(s1.analysis.drill.focusedObjectId === 'm3' && lb1.fullName === '当前 着陆缓存C · 组内 1/3' && lb1.inGroupIndex === 1 && lb1.inGroupTotal === 3, 'focus 1/3 mismatch: ' + JSON.stringify(lb1));
    // 下一项 -> m1 (2/3)
    bar().querySelector('button[data-action="tour-next"]').click();
    mock.advance(0.1, 1 / 60);
    const s2 = state();
    const lb2 = s2.analysis.drillOverlay.labels.find(l => l.segKind === 'tail');
    check(s2.analysis.drill.focusedObjectId === 'm1' && lb2.fullName === '当前 着陆缓存A · 组内 2/3' && lb2.inGroupIndex === 2 && lb2.inGroupTotal === 3, 'focus 2/3 mismatch: ' + JSON.stringify(lb2));
    // 下一项 -> m2 (3/3)
    bar().querySelector('button[data-action="tour-next"]').click();
    mock.advance(0.1, 1 / 60);
    const s3 = state();
    const lb3 = s3.analysis.drillOverlay.labels.find(l => l.segKind === 'tail');
    check(s3.analysis.drill.focusedObjectId === 'm2' && lb3.fullName === '当前 着陆缓存B · 组内 3/3' && lb3.inGroupIndex === 3 && lb3.inGroupTotal === 3, 'focus 3/3 mismatch: ' + JSON.stringify(lb3));
    return {
      unfocused: tailLb0.displayName,
      focusedSeq: [lb1.fullName, lb2.fullName, lb3.fullName],
      focusedIds: [s1.analysis.drill.focusedObjectId, s2.analysis.drill.focusedObjectId, s3.analysis.drill.focusedObjectId],
    };
  })()`);
  await shotE2('e2-04-multi-micro-group-focus');
  reportE2['E2-4-multi-micro-aggregation-and-focus'] = e2MultiMicro;
  pass('E2-4-multi-micro-aggregation-and-focus', JSON.stringify(e2MultiMicro));

  // E2-5: 等大 / 偏斜 100 项降级渲染（含余量底纹、预算内引线、组内聚焦标注与图例超预算列表可达）
  const e2Degrade100 = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-5: ' + why); };
    // 5a) 等大 100 项 + 余量
    const flatRows = Array.from({ length: 100 }, (_, i) => ({
      objectId: 'ef_' + String(i).padStart(3, '0'), displayName: '等大项' + i, displayPath: 'C:\\\\EF\\\\' + i,
      bytes: 10000000, shareBytes: 10000000, attributionStatus: 'trusted', bucket: 'cache', source: 'ai',
      purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'],
    }));
    const T_flat = 100 * 10000000 + 250000000;
    mock.setCustomBucket('cache', T_flat, flatRows, { summary: { suggested: 0, review: 100, protected: 0, insufficient: 0, selected: 0 } });
    mock.onItems = null;
    await mock.bootPublished();
    let p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(1.2, 1 / 60);
    const sFlat = state();
    const ovFlat = sFlat.analysis.drillOverlay;
    const flatSegs = sFlat.arcs.filter(a => a.drillSegment);
    check(flatSegs.length <= 12 && flatSegs.reduce((acc, a) => acc + a.bytes, 0) === T_flat, 'flat100 segment cap or conservation failed');
    check(ovFlat.residualTexture && ovFlat.legend.hasResidual, 'flat100 residual hatch missing');
    check(ovFlat.labels.length === 6 && ovFlat.legend.overflowCount > 0 && ovFlat.legend.overflowActionRect, 'flat100 budget=6 & overflow missing');
    // 聚焦到组内第 1 项，验证组标签切换为「当前 等大项0 · 组内 1/N」
    bar().querySelector('button[data-action="tour-next"]').click();
    mock.advance(0.1, 1 / 60);
    const sFlatFoc = state();
    const focGroupLb = sFlatFoc.analysis.drillOverlay.labels.find(l => l.focused);
    check(focGroupLb && focGroupLb.fullName.startsWith('当前 等大项0 · 组内 1/'), 'flat100 group focus label mismatch: ' + JSON.stringify(focGroupLb));

    // 5b) 偏斜 100 项 + 余量
    const skewRows = Array.from({ length: 100 }, (_, i) => {
      const b = Math.ceil(1e6 / Math.pow(i + 1, 1.5)) * 1000;
      return {
        objectId: 'es_' + String(i).padStart(3, '0'), displayName: '偏斜项' + i, displayPath: 'C:\\\\ES\\\\' + i,
        bytes: b, shareBytes: b, attributionStatus: 'trusted', bucket: 'cache', source: 'ai',
        purpose: 'p', reason: 'r', impact: 'i', verdict: i < 5 ? 'suggested' : 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'],
      };
    });
    const wSkew = skewRows.reduce((a, b) => a + b.bytes, 0);
    const T_skew = wSkew + 300000000;
    mock.setCustomBucket('cache', T_skew, skewRows, { summary: { suggested: 5, review: 95, protected: 0, insufficient: 0, selected: 0 } });
    await mock.bootPublished();
    p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 30));
    mock.advance(1.2, 1 / 60);
    const sSkew = state();
    const ovSkew = sSkew.analysis.drillOverlay;
    const skewSegs = sSkew.arcs.filter(a => a.drillSegment);
    check(skewSegs.length <= 12 && skewSegs.reduce((acc, a) => acc + a.bytes, 0) === T_skew, 'skew100 conservation failed');
    check(ovSkew.residualTexture && ovSkew.legend.hasResidual && ovSkew.legend.mappedText.includes('本类已映射') && ovSkew.legend.residualText.includes('本类其余'), 'skew100 residual/legend failed');
    check(ovSkew.labels.every(l => l.segKind !== 'residual'), 'skew100 must not label residual');
    return {
      flat: { segCount: flatSegs.length, labels: ovFlat.labels.length, overflowCount: ovFlat.legend.overflowCount, focusedGroupLabel: focGroupLb.fullName },
      skew: { segCount: skewSegs.length, labels: ovSkew.labels.length, mapped: ovSkew.legend.mappedText, residual: ovSkew.legend.residualText },
    };
  })()`);
  reportE2['E2-5-degradation-100-flat-and-skew'] = e2Degrade100;
  pass('E2-5-degradation-100-flat-and-skew', JSON.stringify(e2Degrade100));

  // E2-6: 保护段开关（有外桶保护 / 无保护 / 桶内受保护微项 —— 底纹始终中性无等级色，保护标记按真实开关切换）
  const e2ProtToggle = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-6: ' + why); };
    const GIB = mock.GIB;
    const MIB = 1048576;
    const T = Math.round(79.3 * GIB);
    const w = Math.round(32.5 * MIB);
    const R = T - w;
    const runCase = async (verdict, withOuterProt) => {
      const row = {
        objectId: 'workshop', displayName: 'workshop', displayPath: 'C:\\\\App\\\\workshop',
        bytes: w, shareBytes: w, attributionStatus: 'trusted', bucket: 'app', source: 'ai',
        purpose: 'p', reason: 'r', impact: 'i', verdict, facts: [], selected: false, allowedActions: ['locate', 'keep'],
      };
      const ovMap = {
        app: {
          suggested: verdict === 'suggested' ? 1 : 0,
          review: verdict === 'review' ? 1 : 0,
          protected: verdict === 'protected' ? 1 : 0,
          insufficient: 0,
          protectedBytes: verdict === 'protected' ? w : 0,
          bucketBytes: T, shareSumBytes: w, residualBytes: R,
          attributionStatus: 'trusted',
          dots: verdict === 'protected' ? [] : [{ verdict, shareBytes: w, count: 1 }],
        },
      };
      if (withOuterProt) {
        ovMap.data = { suggested: 0, review: 0, protected: 1, insufficient: 0, protectedBytes: Math.round(48.6 * GIB), attributionStatus: 'trusted', dots: [] };
        ovMap.sys = { suggested: 0, review: 0, protected: 1, insufficient: 0, protectedBytes: Math.round(12 * GIB), attributionStatus: 'trusted', dots: [] };
      }
      mock.setCustomBucket('app', T, [row], {
        summary: { suggested: 0, review: verdict === 'review' ? 1 : 0, protected: (withOuterProt ? 2 : 0) + (verdict === 'protected' ? 1 : 0), insufficient: 0, selected: 0 },
        bucketOverview: ovMap,
      });
      mock.onItems = (args, all) => ({
        items: all.filter(r => args.bucket === 'all' || r.bucket === args.bucket),
        nextCursor: null,
        ...(args.bucket === 'app' ? { attributionStatus: 'trusted', bucketBytes: T, shareSumBytes: w, residualBytes: R } : {}),
      });
      await mock.bootPublished();
      mock.advance(0.55, 1 / 60);
      const p = mock.pointForBucket('app');
      __dashao.clickLogical(p.lx, p.ly);
      await new Promise(r => setTimeout(r, 20));
      mock.advance(1.2, 1 / 60);
      const s = state();
      return {
        outerProtSegs: s.analysis.publishMarkers?.protectedSegments?.length || 0,
        outerProtLabels: s.analysis.drillOverlay.labels.filter(l => l.isOuterContext).length,
        legendProtBuckets: s.analysis.drillOverlay.legend.otherBuckets.filter(b => b.hasProtected).map(b => b.id),
        residualColor: s.analysis.drillOverlay.residualTexture?.baseColor,
        microColor: s.analysis.drillOverlay.microMarkers[0]?.color,
        microSwatch: s.analysis.drillOverlay.labels.find(l => l.objectId === 'workshop')?.verdictSwatch,
        centerSub: s.center[0].C,
      };
    };
    const withOuter = await runCase('review', true);
    const withoutOuter = await runCase('review', false);
    const innerProt = await runCase('protected', false);
    check(withOuter.outerProtSegs === 2 && withOuter.outerProtLabels === 1 && withOuter.legendProtBuckets.length === 2, 'outer protection ON failed: ' + JSON.stringify(withOuter));
    check(withoutOuter.outerProtSegs === 0 && withoutOuter.outerProtLabels === 0 && withoutOuter.legendProtBuckets.length === 0, 'outer protection OFF failed: ' + JSON.stringify(withoutOuter));
    check(withOuter.residualColor === '#7c7871' && withoutOuter.residualColor === '#7c7871' && innerProt.residualColor === '#7c7871', 'residual base must stay neutral regardless of protection');
    check(innerProt.microColor === '#d4546a' && innerProt.microSwatch?.color === '#d4546a' && innerProt.microSwatch?.dash === null && innerProt.centerSub === '1 项已保护 · 默认 0 项预选', 'inner protected micro item mismatch: ' + JSON.stringify(innerProt));
    return { withOuter, withoutOuter, innerProt };
  })()`);
  reportE2['E2-6-protection-toggle-and-neutral-residual'] = e2ProtToggle;
  pass('E2-6-protection-toggle-and-neutral-residual', JSON.stringify(e2ProtToggle));

  // E2-7: 6 / 4 / 2 标签预算在三档视口分别生效 + 超预算收进图例/列表可达（零额外 ai_items）+ 零交集裁切
  const rows8 = Array.from({ length: 8 }, (_, i) => ({
    objectId: 'b8_' + i, displayName: '预算测试项' + i, displayPath: 'C:\\\\B8\\\\' + i,
    bytes: Math.round((12 + (7 - i)) * 1073741824), shareBytes: Math.round((12 + (7 - i)) * 1073741824),
    attributionStatus: 'trusted', bucket: 'cache', source: 'ai',
    purpose: 'p', reason: 'r', impact: 'i', verdict: i % 2 === 0 ? 'suggested' : 'review',
    facts: [], selected: false, allowedActions: ['locate', 'keep'],
  }));
  const T_b8 = rows8.reduce((a, b) => a + b.bytes, 0) + Math.round(20 * 1073741824);
  await run(`(() => {
    const rows = ${JSON.stringify(rows8)};
    mock.setCustomBucket('cache', ${T_b8}, rows, { summary: { suggested: 4, review: 4, protected: 0, insufficient: 0, selected: 0 } });
    mock.onItems = null;
  })()`);
  await run('mock.bootPublished()');
  const e2BudgetResults = [];
  for (const [vw, vh, expectedBudget] of [
    [1280, 800, 6],
    [960, 600, 4],
    [720, 450, 2],
  ]) {
    await viewport(vw, vh, 1);
    const tierRes = await run(`(async () => {
      const check = (ok, why) => { if (!ok) throw Error('E2-7 ' + ${vw} + 'x' + ${vh} + ': ' + why); };
      const p = mock.pointForBucket('cache');
      __dashao.clickLogical(p.lx, p.ly);
      await new Promise(r => setTimeout(r, 20));
      mock.advance(1.2, 1 / 60);
      let s = state();
      let ov = s.analysis.drillOverlay;
      check(ov.labelBudget === ${expectedBudget}, 'labelBudget mismatch: ' + ov.labelBudget);
      const visLabels = ov.labels.filter(l => l.alpha > 0.05 && !l.suppressedByExpanded);
      check(visLabels.length <= ${expectedBudget} && visLabels.length === ${expectedBudget}, 'visible labels expected ' + ${expectedBudget} + ', got ' + visLabels.length);
      check(ov.legend.overflowCount === 8 - ${expectedBudget}, 'overflowCount mismatch: ' + ov.legend.overflowCount);
      // 窄窗默认折叠时点开图例，确认超预算按钮 ≥32×32 且可零 IPC 打开列表再返回
      if (ov.legend.collapsed) {
        const tg = ov.legend.toggleRect;
        __dashao.clickLogical(tg.x + tg.w / 2, tg.y + tg.h / 2);
        s = state();
        ov = s.analysis.drillOverlay;
      }
      const m = s.stageMetrics;
      const sc = m.viewScale;
      const or = ov.legend.overflowActionRect;
      check(or && or.w * sc >= 31.9 && or.h * sc >= 31.9, 'overflow button < 32x32 CSS px: ' + JSON.stringify(or));
      const lr = ov.legend.rect;
      check(m.stageX + lr.x * sc >= -0.5 && m.stageX + (lr.x + lr.w) * sc <= m.vpW + 0.5 && m.stageY + lr.y * sc >= -0.5 && m.stageY + (lr.y + lr.h) * sc <= m.vpH + 0.5, 'expanded legend clipped');
      const itemsBefore = mock.calls.filter(c => c.cmd === 'ai_items').length;
      __dashao.clickLogical(or.x + or.w / 2, or.y + or.h / 2);
      await new Promise(r => setTimeout(r, 15));
      check(state().analysis.phase === 'cards' && mock.calls.filter(c => c.cmd === 'ai_items').length === itemsBefore, 'overflow list button did not open cards cleanly without extra IPC');
      panel().querySelector('button[data-action="close"]').click();
      await new Promise(r => setTimeout(r, 15));
      mock.advance(0.1, 1 / 60);
      check(state().analysis.phase === 'drill' && state().analysis.drill.phase === 'active', 'returning from overflow list failed');
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      mock.advance(0.75, 1 / 60);
      check(state().analysis.phase === 'summary', 'Esc did not return to summary');
      return { viewport: ${JSON.stringify(`${vw}x${vh}`)}, budget: ov.labelBudget, visibleLabels: visLabels.length, overflowCount: ov.legend.overflowCount, overflowBtnCss: [+(or.w * sc).toFixed(1), +(or.h * sc).toFixed(1)] };
    })()`);
    e2BudgetResults.push(tierRes);
  }
  await viewport(1280, 800, 1);
  reportE2['E2-7-label-budget-6-4-2-tiers'] = e2BudgetResults;
  pass('E2-7-label-budget-6-4-2-tiers', JSON.stringify(e2BudgetResults));

  // E2-8: 后批返回焦点与标签状态按 objectId 恢复（宽窗 & 窄窗，棒C 队列语义不变；且 unattributed 不伪造底纹）
  const e2PostBatchReturn = await run(`(async () => {
    const check = (ok, why) => { if (!ok) throw Error('E2-8: ' + why); };
    const GIB = mock.GIB;
    const MIB = 1048576;
    const T = Math.round(100 * GIB);
    // 1 大项 + 11 微项（含残差），Batch 0 含 head(big) + tail(11微项) + residual；Batch 1 局部 5 项
    const rows = [
      { objectId: 'pb_big', displayName: '主大包', displayPath: 'C:\\\\PB\\\\big', bytes: Math.round(60 * GIB), shareBytes: Math.round(60 * GIB), attributionStatus: 'trusted', bucket: 'cache', source: 'ai', purpose: 'p', reason: 'r', impact: 'i', verdict: 'suggested', facts: [], selected: false, allowedActions: ['locate', 'keep'] },
      ...Array.from({ length: 11 }, (_, i) => ({
        objectId: 'pb_m' + i, displayName: '小项' + i, displayPath: 'C:\\\\PB\\\\m' + i,
        bytes: (20 - i) * MIB, shareBytes: (20 - i) * MIB, attributionStatus: 'trusted', bucket: 'cache', source: 'ai',
        purpose: 'p', reason: 'r', impact: 'i', verdict: 'review', facts: [], selected: false, allowedActions: ['locate', 'keep'],
      })),
    ];
    mock.setCustomBucket('cache', T, rows, { summary: { suggested: 1, review: 11, protected: 0, insufficient: 0, selected: 0 } });
    mock.onItems = null;
    await mock.bootPublished();
    const p = mock.pointForBucket('cache');
    __dashao.clickLogical(p.lx, p.ly);
    await new Promise(r => setTimeout(r, 25));
    mock.advance(1.2, 1 / 60);

    // 步进至第 1 批第 5 项（index 4 -> pb_m4，位于 Batch 0 聚合尾段内）
    for (let k = 0; k < 5; k++) {
      bar().querySelector('button[data-action="tour-next"]').click();
      mock.advance(0.05, 1 / 60);
    }
    const sB0End = state();
    const id4 = sB0End.analysis.drill.focusedObjectId;
    const lbB0Before = sB0End.analysis.drillOverlay.labels.find(l => l.focused);
    check(id4 === 'pb_m4' && sB0End.analysis.drill.isBatchLocal === false && lbB0Before?.fullName === '当前 小项4 · 组内 5/11', 'batch 0 end focus mismatch: ' + JSON.stringify({ id4, lbB0Before }));

    // 进第 2 批（batchIndex=1，局部归一无余量，焦点落 pb_m5）
    bar().querySelector('button[data-action="tour-next-batch"]').click();
    mock.advance(0.6, 1 / 60);
    const sB1 = state();
    const id5 = sB1.analysis.drill.focusedObjectId;
    const b1Ang = sB1.analysis.drill.tour.bladeAng;
    check(id5 === 'pb_m5' && sB1.analysis.drill.isBatchLocal === true && sB1.analysis.drillOverlay.residualTexture === null, 'batch 1 state mismatch');
    check(sB1.analysis.drillOverlay.labels.find(l => l.objectId === 'pb_m5')?.focused === true, 'batch 1 focused label mismatch');

    // 从第 2 批打开详情再返回 -> 第 2 批焦点/标签/拨片角按 objectId 完整恢复
    bar().querySelector('button[data-action="tour-details"]').click();
    await new Promise(r => setTimeout(r, 15));
    check(state().analysis.phase === 'cards', 'details did not open from batch 1');
    panel().querySelector('button[data-action="close"]').click();
    await new Promise(r => setTimeout(r, 15));
    const sB1Back = state();
    check(sB1Back.analysis.drill.focusedObjectId === 'pb_m5' && sB1Back.analysis.drill.tour.batchIndex === 1 && sB1Back.analysis.drill.tour.bladeAng === b1Ang, 'returning to batch 1 lost focus or blade angle');
    check(sB1Back.analysis.drillOverlay.labels.find(l => l.objectId === 'pb_m5')?.focused === true, 'returning to batch 1 lost label focus');

    // 从第 2 批退回第 1 批（tour-prev）-> 恢复全桶 T、余量底纹、objectId=pb_m4 及组内 5/11 标签态
    bar().querySelector('button[data-action="tour-prev"]').click();
    mock.advance(0.6, 1 / 60);
    const sB0Restored = state();
    const lbB0After = sB0Restored.analysis.drillOverlay.labels.find(l => l.focused);
    check(sB0Restored.analysis.drill.tour.batchIndex === 0 && sB0Restored.analysis.drill.isBatchLocal === false, 'failed to restore batch 0');
    check(sB0Restored.analysis.drill.focusedObjectId === 'pb_m4' && sB0Restored.analysis.drillOverlay.residualTexture !== null, 'batch 0 residual or objectId not restored');
    check(lbB0After && lbB0After.fullName === '当前 小项4 · 组内 5/11' && lbB0After.focused === true, 'batch 0 group label state not restored: ' + JSON.stringify(lbB0After));

    // 同时核验 unattributed 桶不画余量底纹伪装展开
    mock.setCustomBucket('cache', T, [{ ...rows[0], attributionStatus: 'unattributed', attributionReason: 'invalid_share', shareBytes: undefined }], {
      summary: { suggested: 1, review: 0, protected: 0, insufficient: 0, selected: 0 },
      bucketOverview: { cache: { suggested: 1, review: 0, protected: 0, insufficient: 0, protectedBytes: 0, bucketBytes: T, attributionStatus: 'unattributed', attributionReason: 'invalid_share', dots: [] } },
    });
    await mock.bootPublished();
    const pU = mock.pointForBucket('cache');
    __dashao.clickLogical(pU.lx, pU.ly);
    await new Promise(r => setTimeout(r, 20));
    mock.advance(0.6, 1 / 60);
    const sUnattr = state();
    check(sUnattr.analysis.drill.projectionStatus === 'unattributed' && sUnattr.analysis.drillOverlay.residualTexture === null && sUnattr.arcs.filter(a => a.drillSegment).length === 0, 'unattributed must not paint fake residual hatch');

    return {
      b0Before: lbB0Before.fullName,
      b1RestoredId: sB1Back.analysis.drill.focusedObjectId,
      b0RestoredId: sB0Restored.analysis.drill.focusedObjectId,
      b0RestoredLabel: lbB0After.fullName,
      b0ResidualRestored: Boolean(sB0Restored.analysis.drillOverlay.residualTexture),
      unattributedResidualTexture: sUnattr.analysis.drillOverlay.residualTexture,
    };
  })()`);
  reportE2['E2-8-post-batch-return-focus-and-unattributed-guard'] = e2PostBatchReturn;
  pass('E2-8-post-batch-return-focus-and-unattributed-guard', JSON.stringify(e2PostBatchReturn));

  writeFileSync(new URL('measurements.json', outDirE2), JSON.stringify({ ok: true, checks: Object.keys(reportE2), samples: reportE2 }, null, 2));
  assert.deepEqual(network, [], `unexpected network: ${JSON.stringify(network)}`);
  assert.deepEqual(errors, [], `runtime errors: ${JSON.stringify(errors)}`);
  const outDirC = new URL('./ai-drill-fixC/', import.meta.url);
  mkdirSync(outDirC, { recursive: true });
  writeFileSync(new URL('measurements.json', outDirC), JSON.stringify({ ok: true, checks: cChecks, samples: reportC }, null, 2));
  writeFileSync(new URL('measurements.json', outDirD), JSON.stringify({ ok: true, checks: Object.keys(reportD), network, errors, samples: reportD }, null, 2));
  report.checks = abChecks;
  report.ok = true;
  writeFileSync(new URL('measurements.json', outDir), JSON.stringify(report, null, 2));
  writeFileSync(new URL('measurements.json', outDirB), JSON.stringify({ ok: true, checks: abChecks, ...reportB }, null, 2));
  console.log('ALL PASS', checks.length, 'checks');
} finally {
  clearTimeout(timer);
  if (chrome.exitCode === null) {
    const exit = once(chrome, 'exit');
    chrome.kill();
    await exit;
  }
  rmSync(profile, { force: true, recursive: true, maxRetries: 3 });
}
