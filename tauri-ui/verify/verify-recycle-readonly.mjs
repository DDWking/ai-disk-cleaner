// 真实端 R2 回收记录页（只读预览列表）专项验收脚本：
// 离线 dist + 合成 Tauri IPC（模拟 R1 recycle_preview 契约），通过真实入口、bridge.js、recyclePage.js 与 DOM 验收：
// 1) 四行样本对照 Demo Δ48.60s 量测：行高 84、统计卡 / 搜索框 / 表头 / 全部列锚点与四行坐标五视口偏差 ≤4px 逐项报；
//    同时校验 null→原位置未知/大小未知/删除时间未知、真实 0→0 B、归属徽标（本盘 / 归属未知）、状态仅标「预览」、行内零操作按钮、无假筛选芯片；
//    以及 720×450 小窗下超长原路径完整折行可读、无省略裁切；
// 2) 空 / 截断（含 80 上限与 checkedCount=null 不编造及 0 条非零统计明细暂不可用）/ 统计失败 / 明细失败 / 非固定盘（+离线/换卷 stale）/ 换盘 六态文案与独立重试断言；
// 3) 预览内搜索过滤（前端防抖过滤、零后端调用、大小写不敏感按 R1 归一、IME 安全、清空还原全量与滚动位置、同盘往返保留搜索/滚动）；
// 4) 切页后迟包丢弃计数（staleResponsesDropped）与零写命令全程审计（recycle_preview 之外零 IPC、start_scan 0、restore/delete/empty 类命令不存在）；
// 5) 返回空间概览后容量读数、环心锁位与已发布 AI 建议状态严格不变（含截图零像素差断言）。

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { arch, cpus, platform, release, tmpdir } from 'node:os';
import { join } from 'node:path';

const outDir = new URL('./recycle-readonly-r2/', import.meta.url);
mkdirSync(outDir, { recursive: true });

const profile = mkdtempSync(join(tmpdir(), 'tauri-recycle-readonly-r2-'));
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
const pending = new Map(), errors = [], consoleErrors = [], network = [];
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
    if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') {
      consoleErrors.push(m.params.args.map((a) => a.value ?? a.description ?? '').join(' '));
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

const invoke = (fn, ...args) => run(`(${fn})(...${JSON.stringify(args)})`);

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

async function diffB64(b64A, b64B) {
  return await invoke(async (a64, b64) => {
    const load = (src) => new Promise((res, rej) => {
      const im = new Image();
      im.onload = () => res(im);
      im.onerror = rej;
      im.src = 'data:image/png;base64,' + src;
    });
    const [a, b] = await Promise.all([load(a64), load(b64)]);
    const c = document.createElement('canvas');
    c.width = a.width; c.height = a.height;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(a, 0, 0);
    const da = ctx.getImageData(0, 0, a.width, a.height).data;
    ctx.clearRect(0, 0, c.width, c.height);
    ctx.drawImage(b, 0, 0);
    const db = ctx.getImageData(0, 0, b.width, b.height).data;
    let diff = 0;
    for (let i = 0; i < da.length; i += 4) {
      const d = Math.max(Math.abs(da[i] - db[i]), Math.abs(da[i + 1] - db[i + 1]), Math.abs(da[i + 2] - db[i + 2]));
      if (d > 4) diff++;
    }
    return { diffPixels: diff, totalPixels: a.width * a.height };
  }, b64A, b64B);
}

function installHarness() {
  const GIB = 1073741824;
  const handlers = new Map();
  const emit = (event, payload) => (handlers.get(event) || []).forEach((fn) => fn({ event, payload }));
  const ipcAll = [];
  const ipcWindow = [];

  // Canvas fillText 探针：确保旧 F1 回收空态壳文案已完全退场
  const drawnTexts = [];
  const origFillText = CanvasRenderingContext2D.prototype.fillText;
  CanvasRenderingContext2D.prototype.fillText = function spyFillText(str, x, y, ...rest) {
    if (this.canvas && this.canvas.id === 'stage' && typeof str === 'string' && str.trim()) {
      drawnTexts.push(str);
    }
    return origFillText.call(this, str, x, y, ...rest);
  };

  const drives = [
    { key: 'C', letter: 'C:', root: 'C:\\', label: '系统盘', kind: '固定盘', totalBytes: 1000 * GIB, freeBytes: 238 * GIB, availableBytes: 238 * GIB, volumeSerial: 'AAAA-1111' },
    { key: 'D', letter: 'D:', root: 'D:\\', label: '数据盘', kind: '固定盘', totalBytes: 2000 * GIB, freeBytes: 876 * GIB, availableBytes: 876 * GIB, volumeSerial: 'BBBB-2222' },
  ];
  const catsC = [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(145.0 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(253.9 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(95.4 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(214.4 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(53.3 * GIB) },
  ];
  const totalBytesC = catsC.reduce((a, c) => a + c.bytes, 0);
  const catsD = [
    { id: 'cache', label: '缓存与残留', bytes: Math.round(64.0 * GIB) },
    { id: 'app', label: '应用与游戏', bytes: Math.round(320.0 * GIB) },
    { id: 'sys', label: '系统', bytes: Math.round(12.0 * GIB) },
    { id: 'data', label: '个人数据', bytes: Math.round(480.0 * GIB) },
    { id: 'other', label: '其他', bytes: Math.round(48.0 * GIB) },
  ];
  const totalBytesD = catsD.reduce((a, c) => a + c.bytes, 0);

  const publishedReceipt = {
    publicationId: 'pub-r2-1',
    publishedAt: 1798340390,
    scopeTotal: 8,
    summary: { suggested: 5, review: 2, protected: 1, insufficient: 0, selected: 0 },
    bucketOverview: {
      cache: {
        attributionStatus: 'trusted',
        bucketBytes: catsC[0].bytes,
        shareSumBytes: catsC[0].bytes,
        residualBytes: 0,
        suggested: 5,
        review: 2,
        protected: 1,
        insufficient: 0,
      },
    },
  };

  let scanId = 0;
  let currentRoot = 'C:\\';
  let recycleMode = 'four';
  let deferredQueue = [];
  let deferNextRecycle = false;

  const FOUR_SAMPLE_ENTRIES = [
    {
      name: 'Report_Alpha.XLSX',
      originalLocation: 'C:\\Work\\Docs\\Quarterly',
      sizeBytes: Math.round(38.7 * GIB),
      deletedAt: 1766212200000,
      attribution: 'original_volume',
    },
    {
      name: 'TempDump_01.tmp',
      originalLocation: 'C:\\Users\\Demo\\AppData\\Local\\Temp',
      sizeBytes: Math.round(24.6 * GIB),
      deletedAt: 1766106900000,
      attribution: 'original_volume',
    },
    {
      name: 'zero_marker.txt',
      originalLocation: 'C:\\Sandbox\\Empty',
      sizeBytes: 0,
      deletedAt: null,
      attribution: 'original_volume',
    },
    {
      name: 'mystery_orphan.bin',
      originalLocation: null,
      sizeBytes: null,
      deletedAt: 1766010000000,
      attribution: 'original_location_unknown',
    },
  ];

  const LONG_PATH = 'C:\\Users\\Developer\\Documents\\Workspace\\2025\\ReleaseArchive\\SubsystemAlpha\\ModuleBeta\\DeepNestedDirectory\\BuildOutput\\Cache';

  const TWENTY_ENTRIES = [
    {
      name: 'Report_Alpha.XLSX',
      originalLocation: 'C:\\Work\\Docs\\Quarter',
      sizeBytes: 84000000,
      deletedAt: 1766212200000,
      attribution: 'original_volume',
    },
    {
      name: 'Archive_Beta.zip',
      originalLocation: 'C:\\Downloads\\Packages',
      sizeBytes: 62000000,
      deletedAt: 1766200000000,
      attribution: 'original_volume',
    },
    ...Array.from({ length: 18 }, (_, idx) => ({
      name: `Sample_Item_${String(idx + 3).padStart(2, '0')}.log`,
      originalLocation: idx % 3 === 0 ? 'C:\\Logs\\Archive' : 'C:\\Temp\\Session',
      sizeBytes: (idx + 1) * 4096,
      deletedAt: 1766190000000 - idx * 60000,
      attribution: 'original_volume',
    })),
  ];

  const EIGHTY_ENTRIES = Array.from({ length: 80 }, (_, idx) => ({
    name: `Truncated_${String(idx + 1).padStart(3, '0')}.dat`,
    originalLocation: `C:\\Bulk\\Batch_${Math.floor(idx / 10)}`,
    sizeBytes: (80 - idx) * 1048576,
    deletedAt: 1766212200000 - idx * 1000,
    attribution: 'original_volume',
  }));

  const D_DRIVE_ENTRIES = [
    {
      name: 'MediaBackup_D.mp4',
      originalLocation: 'D:\\Media\\Clips',
      sizeBytes: Math.round(14.2 * GIB),
      deletedAt: 1766220000000,
      attribution: 'original_volume',
    },
    {
      name: 'ProjectSnapshot.tar.gz',
      originalLocation: 'D:\\Projects\\Archive',
      sizeBytes: Math.round(3.5 * GIB),
      deletedAt: 1766210000000,
      attribution: 'original_volume',
    },
  ];

  function buildRecyclePayload(args) {
    const base = {
      requestId: args.requestId,
      driveKey: args.driveKey,
      volumeIdentity: args.volumeIdentity,
      root: `${args.driveKey}:\\`,
      source: 'system_recycle_bin_preview',
      readOnly: true,
    };

    if (args.driveKey === 'D' && recycleMode === 'drive_d') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: Math.round(17.7 * GIB), itemCount: 2, error: null },
        preview: {
          status: 'ok',
          entries: D_DRIVE_ENTRIES,
          checkedCount: 2,
          checkedLimit: 2048,
          retainedCount: 2,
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
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'four') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: Math.round(103.2 * GIB), itemCount: 4, error: null },
        preview: {
          status: 'ok',
          entries: FOUR_SAMPLE_ENTRIES,
          checkedCount: null,
          checkedLimit: 2048,
          retainedCount: 4,
          retainedLimit: 80,
          excludedUnknownCount: 3,
          unknownOriginCount: 1,
          truncated: false,
          mayBeTruncated: true,
          hitCheckedLimit: false,
          hitRetainedLimit: false,
          isPreviewOnly: true,
          error: null,
        },
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'longpath') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: Math.round(12.4 * GIB), itemCount: 2, error: null },
        preview: {
          status: 'ok',
          entries: [
            {
              name: 'DeepBuildCache.bin',
              originalLocation: LONG_PATH,
              sizeBytes: Math.round(10.0 * GIB),
              deletedAt: 1766212200000,
              attribution: 'original_volume',
            },
            FOUR_SAMPLE_ENTRIES[1],
          ],
          checkedCount: 2,
          checkedLimit: 2048,
          retainedCount: 2,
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
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'twenty') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: 256000000, itemCount: 20, error: null },
        preview: {
          status: 'ok',
          entries: TWENTY_ENTRIES,
          checkedCount: 20,
          checkedLimit: 2048,
          retainedCount: 20,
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
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'empty') {
      return {
        ...base,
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

    if (recycleMode === 'truncated_80') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: Math.round(45.6 * GIB), itemCount: 420, error: null },
        preview: {
          status: 'ok',
          entries: EIGHTY_ENTRIES,
          checkedCount: 2048,
          checkedLimit: 2048,
          retainedCount: 80,
          retainedLimit: 80,
          excludedUnknownCount: 19,
          unknownOriginCount: 0,
          truncated: true,
          mayBeTruncated: true,
          hitCheckedLimit: true,
          hitRetainedLimit: true,
          isPreviewOnly: true,
          error: null,
        },
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'zero_entries_nonzero_stats') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: 512000000, itemCount: 12, error: null },
        preview: {
          status: 'ok',
          entries: [],
          checkedCount: null,
          checkedLimit: 2048,
          retainedCount: 0,
          retainedLimit: 80,
          excludedUnknownCount: 12,
          unknownOriginCount: 0,
          truncated: true,
          mayBeTruncated: true,
          hitCheckedLimit: false,
          hitRetainedLimit: false,
          isPreviewOnly: true,
          error: null,
        },
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'stats_failed') {
      return {
        ...base,
        statistics: {
          status: 'error',
          totalBytes: null,
          itemCount: null,
          error: { code: 'stats_unavailable', message: 'SHQueryRecycleBinW 拒绝访问，总量未知', stale: false, retryable: true, action: 'retry' },
        },
        preview: {
          status: 'ok',
          entries: FOUR_SAMPLE_ENTRIES,
          checkedCount: null,
          checkedLimit: 2048,
          retainedCount: 4,
          retainedLimit: 80,
          excludedUnknownCount: 0,
          unknownOriginCount: 1,
          truncated: false,
          mayBeTruncated: true,
          hitCheckedLimit: false,
          hitRetainedLimit: false,
          isPreviewOnly: true,
          error: null,
        },
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'preview_failed') {
      return {
        ...base,
        statistics: { status: 'ok', totalBytes: Math.round(103.2 * GIB), itemCount: 4, error: null },
        preview: {
          status: 'error',
          entries: null,
          checkedCount: null,
          checkedLimit: 2048,
          retainedCount: null,
          retainedLimit: 80,
          excludedUnknownCount: null,
          unknownOriginCount: null,
          truncated: false,
          mayBeTruncated: true,
          hitCheckedLimit: false,
          hitRetainedLimit: false,
          isPreviewOnly: true,
          error: { code: 'entries_unavailable', message: '系统回收站明细枚举受限', stale: false, retryable: true, action: 'retry' },
        },
        isReliablyEmpty: false,
      };
    }

    if (recycleMode === 'unsupported_drive') {
      throw { code: 'unsupported_drive', message: '仅支持本地固定磁盘，非固定盘不支持系统回收站只读预览', stale: false, retryable: false, action: 'none' };
    }
    if (recycleMode === 'drive_offline') {
      throw { code: 'drive_offline', message: '磁盘 C: 已离线或不可访问', stale: true, retryable: true, action: 'refresh_drives' };
    }
    if (recycleMode === 'volume_changed') {
      throw { code: 'volume_changed', message: '磁盘 C: 卷序列号已变化，旧预览失效', stale: true, retryable: true, action: 'refresh_drives' };
    }

    throw new Error('unknown recycleMode: ' + recycleMode);
  }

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
        const entry = { cmd, args: JSON.parse(JSON.stringify(args || {})) };
        ipcAll.push(entry);
        ipcWindow.push(entry);
        if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
        if (cmd === 'list_drives') return drives;
        if (cmd === 'get_ai_config') {
          return { provider: 'deepseek', model: 'offline-model', baseUrl: 'https://example.invalid/v1', saved: true, hasApiKey: true, apiKeyLen: 16, configured: true };
        }
        if (cmd === 'start_scan') {
          currentRoot = args.path || drives[0].root;
          scanId += 1;
          return { scanId, root: currentRoot };
        }
        if (cmd === 'get_scan_evidence_status') {
          return { scanId: args.scanId || scanId, generation: scanId, root: currentRoot, status: 'ready', evidenceReady: true, reason: null };
        }
        if (cmd === 'ai_prepare') {
          return {
            configured: true,
            provider: '离线服务',
            model: 'offline-model',
            scope: { scanId, generation: scanId, total: 8, byBucket: { cache: 8, app: 0, sys: 0, data: 0, other: 0 } },
            evidenceReady: true,
            ticket: 'ticket-r2',
            evidenceTypes: ['目录名'],
            scanGaps: { skipped: 0, incomplete: false, needsIndex: false, truncated: false },
            exclusions: {},
            recovery: null,
            publications: currentRoot.toUpperCase().startsWith('C:') ? [publishedReceipt] : [],
          };
        }
        if (cmd === 'recycle_preview') {
          if (deferNextRecycle) {
            deferNextRecycle = false;
            return await new Promise((resolve, reject) => {
              deferredQueue.push({ args, resolve, reject });
            });
          }
          return buildRecyclePayload(args);
        }
        return null;
      },
    },
  };

  window.$ = (s) => document.querySelector(s);
  window.$$ = (s) => [...document.querySelectorAll(s)];
  window.r2State = () => window.__dashao.getState().recycle;
  window.waitFor = async (predicate, timeout = 4000) => {
    const start = performance.now();
    while (!predicate()) {
      if (performance.now() - start > timeout) throw Error(`Timeout waiting for predicate; recycle=${JSON.stringify(r2State())}`);
      await new Promise((r) => requestAnimationFrame(r));
    }
  };
  window.goPage = async (page) => {
    window.__dashao.navigatePage(page);
    await waitFor(() => window.__dashao.getState().activePage === page && !window.__dashao.getState().nav.transition.active);
    await new Promise((r) => requestAnimationFrame(r));
  };
  window.r2Mock = {
    LONG_PATH,
    emitCompleteC: () => {
      emit('scan-complete', {
        scanId,
        root: 'C:\\',
        totalBytes: totalBytesC,
        visited: 2450,
        skipped: 0,
        unreadable: 0,
        incomplete: false,
        source: 'NTFS 快速扫描',
        sourceKind: 'Mft',
        elapsedMs: 90,
        truncated: false,
        hiddenFileBytes: 0,
        indexedDirs: 24,
        fallback: null,
        categories: catsC,
        children: [],
      });
      emit('scan-enhanced', { scanId, generation: scanId, root: 'C:\\', status: 'ready', evidenceReady: true, reason: null });
    },
    emitCompleteD: () => {
      emit('scan-complete', {
        scanId,
        root: 'D:\\',
        totalBytes: totalBytesD,
        visited: 1800,
        skipped: 0,
        unreadable: 0,
        incomplete: false,
        source: 'NTFS 快速扫描',
        sourceKind: 'Mft',
        elapsedMs: 80,
        truncated: false,
        hiddenFileBytes: 0,
        indexedDirs: 18,
        fallback: null,
        categories: catsD,
        children: [],
      });
      emit('scan-enhanced', { scanId, generation: scanId, root: 'D:\\', status: 'ready', evidenceReady: true, reason: null });
    },
    setRecycleMode: (m) => { recycleMode = m; },
    setDeferNext: (v) => { deferNextRecycle = Boolean(v); },
    getDeferredCount: () => deferredQueue.length,
    resolveFirstDeferred: (customPayload = null) => {
      const item = deferredQueue.shift();
      if (!item) throw new Error('no deferred recycle_preview request');
      if (customPayload) {
        item.resolve({
          requestId: item.args.requestId,
          driveKey: item.args.driveKey,
          volumeIdentity: item.args.volumeIdentity,
          root: `${item.args.driveKey}:\\`,
          source: 'system_recycle_bin_preview',
          readOnly: true,
          ...customPayload,
        });
      } else {
        item.resolve(buildRecyclePayload(item.args));
      }
    },
    getIpcAll: () => ipcAll.slice(),
    getIpcWindow: () => ipcWindow.slice(),
    clearIpcWindow: () => { ipcWindow.length = 0; },
    clearDrawnTexts: () => { drawnTexts.length = 0; },
    getDrawnTexts: () => drawnTexts.slice(),
  };
}

async function measureGeometry() {
  const { PAGE: p, buildLayout } = await import('./js/demo/layout.js');
  const { computeState } = await import('./js/demo/state.js');
  const { DEMO_DEFAULT_VALUES: v } = await import('./js/flow.js');
  const ctx = document.createElement('canvas').getContext('2d');
  const t0 = v.initialHold + v.sweepDuration;
  const L = buildLayout(ctx, 1280, 800, v.brandName);
  const demo = computeState(t0 + 48.60, t0, L, v).rec;
  const { viewScale: sc, stageX, stageY } = window.__dashao.getState().stageMetrics;
  const bounds = (sel) => {
    const el = $(sel);
    if (!el) throw Error(`missing selector ${sel}`);
    const { left, right, top, bottom, width, height } = el.getBoundingClientRect();
    if (left < -0.5 || right > innerWidth + 0.5 || top < -0.5 || bottom > innerHeight + 0.5 || !width || !height) {
      throw Error(`clipped or hidden ${sel}: ${JSON.stringify({ left, right, top, bottom, width, height, innerWidth, innerHeight })}`);
    }
    return {
      x: (left - stageX) / sc,
      right: (right - stageX) / sc,
      y: (top - stageY) / sc,
      w: width / sc,
      h: height / sc,
      cx: ((left + right) / 2 - stageX) / sc,
    };
  };
  const anchors = {};
  const cmp = (key, actual, expected) => {
    anchors[key] = { expected: +expected.toFixed(3), actual: +actual.toFixed(3), delta: +Math.abs(actual - expected).toFixed(3) };
  };

  const h = bounds('#recycle-table-head');
  const card = bounds('#recycle-stats-card');
  const search = bounds('#recycle-search-box');
  cmp('left', h.x, p.x0);
  cmp('right', h.right, p.x1);
  cmp('headerY', h.y, p.listY);
  cmp('headerH', h.h, p.headH);
  for (const k of ['x', 'y', 'w', 'h']) cmp(`card.${k}`, card[k], p.card[k]);
  for (const k of ['x', 'y', 'w', 'h']) cmp(`search.${k}`, search[k], p.search[k]);
  cmp('col.icon', bounds('.recycle-cell-icon').cx, p.col.icon);
  cmp('col.name', bounds('.recycle-cell-name').x, p.col.name);
  cmp('col.size', bounds('.recycle-cell-size').right, p.col.size);
  cmp('col.attr', bounds('.recycle-attr-badge').x, p.col.tag);
  cmp('col.time', bounds('.recycle-cell-time').x, p.col.state);
  cmp('col.state', bounds('.recycle-cell-state').right, p.col.act);

  const rows = $$('.recycle-entry-row');
  if (rows.length !== 4 || demo.rows.length !== 4) {
    throw Error(`expected 4 rows, got dom=${rows.length} demo=${demo.rows.length}`);
  }
  const vpBottom = $('#recycle-list-viewport').getBoundingClientRect().bottom;
  rows.forEach((el, i) => {
    const r = bounds(`.recycle-entry-row[data-row-index="${i}"]`);
    const expRow = L.recycleRow(i);
    cmp(`row${i + 1}.y`, r.y, expRow.y);
    cmp(`row${i + 1}.h`, r.h, p.rowHBig);
    if (el.getBoundingClientRect().bottom > vpBottom + 0.5) {
      throw Error(`row ${i} overflows viewport`);
    }
  });
  return {
    sc: +sc.toFixed(4),
    anchors,
    maxDelta: +Math.max(...Object.values(anchors).map((a) => a.delta)).toFixed(3),
  };
}

const report = {
  env: {
    os: `${platform()} ${release()} ${arch()}`,
    cpu: cpus()[0].model.trim(),
    logicalCpus: cpus().length,
    node: process.version,
  },
  fixture: 'synthetic Tauri IPC (R1 contract), dist, Chrome headless, DPR 1',
  checks: [],
  geometry: {},
  ok: false,
};

const pass = (name, value) => {
  report.checks.push({ name, value });
  console.log('PASS', name, JSON.stringify(value));
};

try {
  const { targetInfos } = await send('Target.getTargets');
  const page = targetInfos.find((t) => t.type === 'page');
  ({ sessionId } = await send('Target.attachToTarget', { targetId: page.targetId, flatten: true }));
  report.env.browser = (await send('Browser.getVersion')).product;
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${installHarness})()` });

  await viewport(1280, 800, 1);
  const load = new Promise((r) => { loaded = r; });
  await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1', import.meta.url).href });
  await load;

  // =========================================================================
  // 1) 启动/概览零预取 + 建立已扫描 762.0 GB & 已发布 AI 建议基线（含截图）
  // =========================================================================
  const baseline = await invoke(async () => {
    await window.__dashao.ready;
    await window.__dashao.startScan('C:\\');
    window.r2Mock.emitCompleteC();
    await window.__dashao.hydrateConfig();
    await waitFor(() => window.__dashao.getState().analysis.publicationId === 'pub-r2-1');
    for (let i = 0; i < 6; i++) window.__dashao.tickManual(1 / 60);
    const s = window.__dashao.getState();
    const preRecycleCalls = window.r2Mock.getIpcAll().filter((c) => c.cmd === 'recycle_preview').length;
    window.r2Mock.clearIpcWindow();
    return {
      preRecycleCalls,
      activePage: s.activePage,
      totalBytes: s.scan.complete?.totalBytes,
      center: s.center,
      ringPose: s.ringPose,
      analysisPhase: s.analysis.phase,
      publicationId: s.analysis.publicationId,
      summary: s.analysis.summary,
    };
  });
  assert.equal(baseline.preRecycleCalls, 0, 'must NOT prefetch recycle_preview before entering recycle page');
  assert.equal(baseline.publicationId, 'pub-r2-1');
  assert.equal(baseline.analysisPhase, 'summary');
  const overviewBeforeB64 = await shot('01-overview-before');
  pass('01-no-prefetch-and-overview-baseline', {
    preRecycleCalls: baseline.preRecycleCalls,
    totalBytes: baseline.totalBytes,
    publicationId: baseline.publicationId,
  });

  // =========================================================================
  // 2) 四行样本 + 五视口 Demo 几何逐项量测（≤4px）+ 只读行与 null/0B/unknownOrigin 语义
  // =========================================================================
  const fourCheck = await invoke(async () => {
    window.r2Mock.clearDrawnTexts();
    window.r2Mock.setRecycleMode('four');
    await goPage('recycle');
    await waitFor(() => r2State().viewMode === 'ready' && !r2State().loading);
    const s = window.__dashao.getState();
    const domText = $('#recycle-page').innerText;
    const rows = $$('.recycle-entry-row').map((el) => ({
      index: Number(el.dataset.rowIndex),
      attribution: el.dataset.attribution,
      unknownOrigin: el.dataset.unknownOrigin || null,
      name: el.querySelector('.recycle-cell-name')?.innerText,
      path: el.querySelector('.recycle-cell-path')?.innerText,
      size: el.querySelector('.recycle-cell-size')?.innerText,
      attrBadge: el.querySelector('.recycle-attr-badge')?.innerText,
      time: el.querySelector('.recycle-cell-time')?.innerText,
      state: el.querySelector('.recycle-cell-state')?.innerText,
      buttonsInRow: el.querySelectorAll('button, input, a').length,
    }));
    return {
      legacyShellDrawn: window.r2Mock.getDrawnTexts().some((t) => t.includes('回收记录正在接入数据')),
      legacyShellInDom: domText.includes('回收记录正在接入数据'),
      shellCopy: s.nav.shellCopy,
      statsKicker: $('#recycle-stats-kicker').innerText,
      statsTotal: $('#recycle-stats-total').innerText,
      statsMeta: $('#recycle-stats-meta').innerText,
      truncNotice: $('#recycle-truncation-notice').hidden ? '' : $('#recycle-truncation-text').innerText,
      searchPlaceholder: $('#recycle-search-input').placeholder,
      checkboxes: $$('#recycle-page input[type=checkbox], #recycle-page [role=checkbox]').length,
      forbiddenActionBtns: $$('#recycle-page button').filter((b) => /还原|删除|清空|可还原|已还原/.test(b.innerText)).length,
      fakeFilterTextPresent: /可还原|已还原/.test(domText),
      rows,
    };
  });
  assert.equal(fourCheck.legacyShellDrawn, false, 'F1 recycle empty shell canvas copy must be retired');
  assert.equal(fourCheck.legacyShellInDom, false);
  assert.equal(fourCheck.shellCopy, null);
  assert.match(fourCheck.statsKicker, /系统回收站 · 此盘预览/);
  assert.equal(fourCheck.statsTotal, '103.2 GB · 4 项');
  assert.doesNotMatch(fourCheck.statsMeta, /已检查 4/, 'checkedCount=null must NOT fabricate checked count');
  assert.match(fourCheck.statsMeta, /保留上限 80/);
  assert.match(fourCheck.truncNotice, /仅显示前 80 条预览/);
  assert.match(fourCheck.truncNotice, /检查上限 2,048/);
  assert.equal(fourCheck.searchPlaceholder, '在预览中搜索');
  assert.equal(fourCheck.checkboxes, 0);
  assert.equal(fourCheck.forbiddenActionBtns, 0);
  assert.equal(fourCheck.fakeFilterTextPresent, false, 'must NOT contain fake 可还原/已还原 labels or filters');
  assert.equal(fourCheck.rows.length, 4);
  assert.ok(fourCheck.rows.every((r) => r.buttonsInRow === 0 && r.state === '预览'));
  assert.equal(fourCheck.rows[0].attrBadge, '本盘');
  assert.equal(fourCheck.rows[2].size.replace(/\s+/g, ' ').trim(), '0 B');
  assert.equal(fourCheck.rows[2].time, '删除时间未知');
  assert.equal(fourCheck.rows[3].path, '原位置未知');
  assert.equal(fourCheck.rows[3].size, '大小未知');
  assert.equal(fourCheck.rows[3].attrBadge, '归属未知');
  assert.equal(fourCheck.rows[3].unknownOrigin, '1');
  pass('02-four-rows-readonly-and-null-semantics', {
    statsTotal: fourCheck.statsTotal,
    truncNotice: fourCheck.truncNotice,
    row2Size: fourCheck.rows[2].size,
    row3Origin: fourCheck.rows[3].path,
    row3Attr: fourCheck.rows[3].attrBadge,
  });

  // 五视口对照 Demo 回收页逐项量测（≤4px）
  for (const [w, h] of [[1280, 800], [960, 600], [720, 450], [720, 900], [1360, 620]]) {
    await viewport(w, h, 1);
    const key = `${w}x${h}`;
    const geo = (report.geometry[key] = await invoke(measureGeometry));
    if (w === 1280) console.table(geo.anchors);
    assert.ok(geo.maxDelta <= 4, `${key} geometry maxDelta=${geo.maxDelta} > 4: ${JSON.stringify(geo.anchors)}`);
    if (w === 1280 || (w === 720 && h === 450)) await shot(`four-${key}`);
    pass(`03-geometry-${key}`, { maxDelta: geo.maxDelta, anchorCount: Object.keys(geo.anchors).length });
  }

  // =========================================================================
  // 3) 预览内搜索过滤（防抖、零后端调用、大小写不敏感按 R1 归一、IME 安全、清空还原、同盘往返保留）
  // =========================================================================
  await viewport(1280, 800, 1);
  const searchAndRoundtrip = await invoke(async () => {
    const ipcBeforeLeave = window.r2Mock.getIpcWindow().length;
    await goPage('overview');
    await goPage('recycle');
    const ipcAfterSameDriveReturn = window.r2Mock.getIpcWindow().length;

    // 针对四行样本直接做预览内搜索与大小写不敏感归一测试（零后端 IPC）
    const ipcBeforeSearch = window.r2Mock.getIpcWindow().length;
    const input = $('#recycle-search-input');
    input.focus();
    // IME 组合期不触发过滤
    input.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
    input.value = 'report';
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: 'report' }));
    await new Promise((r) => setTimeout(r, 240));
    const countDuringIme = $$('.recycle-entry-row').length;
    input.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true }));
    await waitFor(() => $$('.recycle-entry-row').length === 1);
    const matchLowerName = $$('.recycle-cell-name').map((e) => e.innerText);

    // 大写匹配原位置路径（C:\Work\Docs\Quarterly -> 搜 QUARTERLY）
    input.value = 'QUARTERLY';
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: 'QUARTERLY' }));
    await waitFor(() => r2State().query === 'QUARTERLY' && $$('.recycle-entry-row').length === 1);
    const matchUpperPath = $$('.recycle-cell-name').map((e) => e.innerText);

    // 往返 overview -> recycle 保留页内搜索状态（零新 IPC）
    await goPage('overview');
    await goPage('recycle');
    const preservedQuery = [$('#recycle-search-input').value, r2State().query, $$('.recycle-entry-row').length];

    // 无匹配提示 + 清空按钮还原全部 4 行
    input.value = 'no_match_xyz';
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: 'no_match_xyz' }));
    await waitFor(() => $('#recycle-state-panel').dataset.state === 'search-empty' && !$('#recycle-state-panel').hidden);
    const emptySearchText = $('#recycle-state-panel').innerText;

    $('#recycle-search-clear').click();
    await waitFor(() => $$('.recycle-entry-row').length === 4 && r2State().query === '');
    const ipcAfterSearch = window.r2Mock.getIpcWindow().length;

    return {
      sameDriveExtraIpc: ipcAfterSameDriveReturn - ipcBeforeLeave,
      searchExtraIpc: ipcAfterSearch - ipcBeforeSearch,
      countDuringIme,
      matchLowerName,
      matchUpperPath,
      preservedQuery,
      emptySearchText,
      restoredCount: $$('.recycle-entry-row').length,
    };
  });
  assert.equal(searchAndRoundtrip.sameDriveExtraIpc, 0, 'same-drive tab round-trip must NOT re-fetch recycle_preview');
  assert.equal(searchAndRoundtrip.searchExtraIpc, 0, 'in-preview search & clear must trigger 0 backend IPC');
  assert.equal(searchAndRoundtrip.countDuringIme, 4, 'IME composition must not prematurely filter');
  assert.deepEqual(searchAndRoundtrip.matchLowerName, ['Report_Alpha.XLSX']);
  assert.deepEqual(searchAndRoundtrip.matchUpperPath, ['Report_Alpha.XLSX']);
  assert.deepEqual(searchAndRoundtrip.preservedQuery, ['QUARTERLY', 'QUARTERLY', 1]);
  assert.match(searchAndRoundtrip.emptySearchText, /已加载的预览中没有匹配/);
  assert.equal(searchAndRoundtrip.restoredCount, 4);
  pass('04-in-preview-search-and-roundtrip-preserve', searchAndRoundtrip);

  // =========================================================================
  // 4) 六态文案与独立重试断言：
  //    空 / 截断(80+2048 & 0条非零统计) / 统计失败 / 明细失败 / 非固定盘(+离线/换卷) + 切页迟包丢弃 + 小窗长路径
  // =========================================================================
  async function loadFreshRecyclePage(mode, vp = [1280, 800]) {
    await viewport(vp[0], vp[1], 1);
    const l = new Promise((r) => { loaded = r; });
    await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1', import.meta.url).href });
    await l;
    return await invoke(async (m) => {
      await window.__dashao.ready;
      window.r2Mock.clearIpcWindow();
      window.r2Mock.setRecycleMode(m);
      await goPage('recycle');
      await waitFor(() => !r2State().loading && r2State().viewMode !== 'loading');
      const calls = window.r2Mock.getIpcWindow();
      return {
        state: r2State(),
        domText: $('#recycle-page').innerText,
        statsTotal: $('#recycle-stats-total').innerText,
        statsMeta: $('#recycle-stats-meta').innerText,
        truncNotice: $('#recycle-truncation-notice').hidden ? '' : $('#recycle-truncation-text').innerText,
        errorBannerHidden: $('#recycle-error-banner').hidden,
        errorCode: $('#recycle-error-banner').dataset.errorCode || '',
        errorTitle: $('#recycle-error-title').innerText,
        errorMsg: $('#recycle-error-msg').innerText,
        statePanelState: $('#recycle-state-panel').hidden ? '' : $('#recycle-state-panel').dataset.state,
        statePanelText: $('#recycle-state-panel').hidden ? '' : $('#recycle-state-panel').innerText,
        statsRetryVisible: !$('#recycle-stats-retry').hidden,
        previewRetryVisible: Boolean($('#recycle-preview-retry') && !$('#recycle-preview-retry').hidden),
        rowCount: $$('.recycle-entry-row').length,
        calls,
      };
    }, mode);
  }

  // State A: 可靠空态 (empty)
  const stEmpty = await loadFreshRecyclePage('empty');
  assert.equal(stEmpty.state.viewMode, 'empty');
  assert.equal(stEmpty.state.isReliablyEmpty, true);
  assert.equal(stEmpty.statsTotal, '0 B · 0 项');
  assert.equal(stEmpty.truncNotice, '', 'reliable empty bin must NOT show truncation notice');
  assert.equal(stEmpty.statePanelState, 'empty');
  assert.match(stEmpty.statePanelText, /此盘系统回收站为空/);
  assert.deepEqual(stEmpty.calls.map((c) => c.cmd), ['recycle_preview']);
  pass('05a-state-empty', { statsTotal: stEmpty.statsTotal, statePanel: stEmpty.statePanelState });

  // State B1: 截断态（80 保留上限 + 2048 已检查上限）
  const stTrunc80 = await loadFreshRecyclePage('truncated_80');
  assert.equal(stTrunc80.state.viewMode, 'ready');
  assert.equal(stTrunc80.rowCount, 80);
  assert.match(stTrunc80.statsTotal, /45\.6 GB · 420 项/);
  assert.match(stTrunc80.statsMeta, /已保留 80 \/ 80 条 · 已检查 2,048 \/ 2,048 条/);
  assert.match(stTrunc80.truncNotice, /仅显示前 80 条预览/);
  assert.match(stTrunc80.truncNotice, /2,048/);
  assert.deepEqual(stTrunc80.calls.map((c) => c.cmd), ['recycle_preview']);
  // 同时验证 80 条滚动 + 往返保留 scrollTop + 清空搜索恢复 scrollTop
  const scrollPreserve = await invoke(async () => {
    const beforeIpc = window.r2Mock.getIpcWindow().length;
    const vp = $('#recycle-list-viewport');
    vp.scrollTop = 420;
    vp.dispatchEvent(new Event('scroll'));
    await new Promise((r) => requestAnimationFrame(r));
    // 搜索 -> 恢复 scrollTop
    const input = $('#recycle-search-input');
    input.focus();
    input.value = 'truncated_005';
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: 'truncated_005' }));
    await waitFor(() => $$('.recycle-entry-row').length === 1);
    $('#recycle-search-clear').click();
    await waitFor(() => $$('.recycle-entry-row').length === 80);
    const afterClearTop = Math.round(vp.scrollTop);
    // 往返 overview -> recycle 保留 scrollTop
    await goPage('overview');
    await goPage('recycle');
    const afterRoundtripTop = Math.round($('#recycle-list-viewport').scrollTop);
    return {
      extraIpc: window.r2Mock.getIpcWindow().length - beforeIpc,
      afterClearTop,
      afterRoundtripTop,
    };
  });
  assert.equal(scrollPreserve.extraIpc, 0);
  assert.equal(scrollPreserve.afterClearTop, 420);
  assert.equal(scrollPreserve.afterRoundtripTop, 420);
  pass('05b-state-truncated-80-and-scroll-preserve', {
    rowCount: stTrunc80.rowCount,
    truncNotice: stTrunc80.truncNotice,
    ...scrollPreserve,
  });

  // State B2: 0 条但总量非零 -> 统计卡 + 「明细暂不可用」，绝不渲染空态
  const stZeroNonzero = await loadFreshRecyclePage('zero_entries_nonzero_stats');
  assert.equal(stZeroNonzero.state.viewMode, 'entries_unavailable');
  assert.equal(stZeroNonzero.state.isReliablyEmpty, false);
  assert.match(stZeroNonzero.statsTotal, /488\.3 MB · 12 项/);
  assert.equal(stZeroNonzero.statePanelState, 'entries-unavailable');
  assert.match(stZeroNonzero.statePanelText, /明细暂不可用/);
  assert.doesNotMatch(stZeroNonzero.domText, /此盘系统回收站为空/);
  assert.deepEqual(stZeroNonzero.calls.map((c) => c.cmd), ['recycle_preview']);
  pass('05c-state-zero-entries-nonzero-stats', {
    statsTotal: stZeroNonzero.statsTotal,
    statePanel: stZeroNonzero.statePanelState,
  });

  // State C: 统计失败（总量未知 + 仅预览口径 + 独立重试按钮）→ 点重试切入 State D（明细失败）→ 点重试切入 State E（离线/换卷）→ 迟包丢弃
  const stStatsFail = await loadFreshRecyclePage('stats_failed');
  assert.equal(stStatsFail.state.viewMode, 'ready');
  assert.equal(stStatsFail.statsTotal, '总量未知');
  assert.match(stStatsFail.statsMeta, /仅报预览口径/);
  assert.doesNotMatch(stStatsFail.statsMeta, /已检查 4/);
  assert.equal(stStatsFail.statsRetryVisible, true);
  assert.equal(stStatsFail.rowCount, 4, 'preview list must still render when only statistics failed');
  assert.deepEqual(stStatsFail.calls.map((c) => c.cmd), ['recycle_preview']);
  pass('05d-state-stats-failed', { statsTotal: stStatsFail.statsTotal, statsMeta: stStatsFail.statsMeta, rowCount: stStatsFail.rowCount });

  // 点统计独立重试按钮 -> 进入「明细失败」状态，验证重试只发 recycle_preview 同三元组
  const stPreviewFail = await invoke(async () => {
    window.r2Mock.clearIpcWindow();
    window.r2Mock.setRecycleMode('preview_failed');
    $('#recycle-stats-retry').click();
    await waitFor(() => r2State().viewMode === 'preview_error' && !r2State().loading);
    const calls = window.r2Mock.getIpcWindow();
    return {
      state: r2State(),
      statsTotal: $('#recycle-stats-total').innerText,
      statsRetryHidden: $('#recycle-stats-retry').hidden,
      statePanelState: $('#recycle-state-panel').dataset.state,
      statePanelText: $('#recycle-state-panel').innerText,
      previewRetryVisible: Boolean($('#recycle-preview-retry') && !$('#recycle-preview-retry').hidden),
      domText: $('#recycle-page').innerText,
      calls,
    };
  });
  assert.deepEqual(stPreviewFail.calls.map((c) => c.cmd), ['recycle_preview']);
  assert.deepEqual(Object.keys(stPreviewFail.calls[0].args).sort(), ['driveKey', 'requestId', 'volumeIdentity']);
  assert.equal(stPreviewFail.calls[0].args.driveKey, 'C');
  assert.equal(stPreviewFail.calls[0].args.volumeIdentity, 'serial:AAAA-1111');
  assert.equal(stPreviewFail.statsTotal, '103.2 GB · 4 项');
  assert.equal(stPreviewFail.statsRetryHidden, true);
  assert.equal(stPreviewFail.statePanelState, 'preview-error');
  assert.match(stPreviewFail.statePanelText, /预览明细读取失败/);
  assert.doesNotMatch(stPreviewFail.domText, /此盘系统回收站为空/);
  assert.equal(stPreviewFail.previewRetryVisible, true);
  pass('05e-state-preview-failed-and-independent-retry', {
    statsTotal: stPreviewFail.statsTotal,
    statePanel: stPreviewFail.statePanelState,
    retryArgs: Object.keys(stPreviewFail.calls[0].args).sort(),
  });

  // 点明细独立重试按钮 -> 进入 drive_offline -> 再点重试进入 volume_changed -> 再点重试 defer 并切页验证迟包丢弃！
  const offlineAndStaleAndLateDrop = await invoke(async () => {
    window.r2Mock.clearIpcWindow();
    window.r2Mock.setRecycleMode('drive_offline');
    $('#recycle-preview-retry').click();
    await waitFor(() => !$('#recycle-error-banner').hidden && $('#recycle-error-banner').dataset.errorCode === 'drive_offline');
    const offline = {
      code: $('#recycle-error-banner').dataset.errorCode,
      title: $('#recycle-error-title').innerText,
      hasOverviewBtn: Boolean($('#recycle-error-actions button[data-action="go-overview"]')),
    };

    window.r2Mock.setRecycleMode('volume_changed');
    $('#recycle-error-actions button[data-action="retry-top"]').click();
    await waitFor(() => $('#recycle-error-banner').dataset.errorCode === 'volume_changed');
    const volumeChanged = {
      code: $('#recycle-error-banner').dataset.errorCode,
      title: $('#recycle-error-title').innerText,
      hasOverviewBtn: Boolean($('#recycle-error-actions button[data-action="go-overview"]')),
    };

    // 切页后迟包丢弃：defer 重试 -> 切回 overview -> resolve 迟包 -> 验证 staleResponsesDropped += 1 且迟包数据未写入
    const droppedBefore = r2State().staleResponsesDropped;
    window.r2Mock.setDeferNext(true);
    $('#recycle-error-actions button[data-action="retry-top"]').click();
    await waitFor(() => window.r2Mock.getDeferredCount() === 1);
    await goPage('overview');
    window.r2Mock.resolveFirstDeferred({
      statistics: { status: 'ok', totalBytes: 99999, itemCount: 1, error: null },
      preview: {
        status: 'ok',
        entries: [{ name: 'STALE_LATE_PACKET.bin', originalLocation: 'C:\\Late', sizeBytes: 99999, deletedAt: 1766212200000, attribution: 'original_volume' }],
        checkedCount: 1,
        checkedLimit: 2048,
        retainedCount: 1,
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
      isReliablyEmpty: false,
    });
    await new Promise((r) => setTimeout(r, 40));
    const afterDrop = r2State();
    const calls = window.r2Mock.getIpcWindow();
    return {
      offline,
      volumeChanged,
      droppedDelta: afterDrop.staleResponsesDropped - droppedBefore,
      cancelledRequests: afterDrop.cancelledRequests,
      staleLeakedToDom: $('#recycle-page').innerText.includes('STALE_LATE_PACKET.bin'),
      calls,
    };
  });
  assert.equal(offlineAndStaleAndLateDrop.offline.code, 'drive_offline');
  assert.equal(offlineAndStaleAndLateDrop.offline.hasOverviewBtn, true);
  assert.equal(offlineAndStaleAndLateDrop.volumeChanged.code, 'volume_changed');
  assert.equal(offlineAndStaleAndLateDrop.volumeChanged.hasOverviewBtn, true);
  assert.equal(offlineAndStaleAndLateDrop.droppedDelta, 1, 'late response after leaving recycle page must increment staleResponsesDropped');
  assert.equal(offlineAndStaleAndLateDrop.staleLeakedToDom, false);
  assert.ok(offlineAndStaleAndLateDrop.calls.every((c) => c.cmd === 'recycle_preview'));
  pass('05f-offline-volume-changed-and-late-packet-drop', {
    offlineCode: offlineAndStaleAndLateDrop.offline.code,
    volumeChangedCode: offlineAndStaleAndLateDrop.volumeChanged.code,
    droppedDelta: offlineAndStaleAndLateDrop.droppedDelta,
    ipcCount: offlineAndStaleAndLateDrop.calls.length,
  });

  // State E: 非固定盘（unsupported_drive）+ 回概览入口
  const stNonFixed = await loadFreshRecyclePage('unsupported_drive');
  assert.equal(stNonFixed.state.viewMode, 'error');
  assert.equal(stNonFixed.errorBannerHidden, false);
  assert.equal(stNonFixed.errorCode, 'unsupported_drive');
  assert.match(stNonFixed.errorTitle, /不是本地固定盘/);
  assert.match(stNonFixed.statsTotal, /非固定盘暂不支持/);
  assert.deepEqual(stNonFixed.calls.map((c) => c.cmd), ['recycle_preview']);
  const backFromNonFixed = await invoke(async () => {
    $('#recycle-error-actions button[data-action="go-overview"]').click();
    await waitFor(() => window.__dashao.getState().activePage === 'overview' && !window.__dashao.getState().nav.transition.active);
    return window.__dashao.getState().activePage;
  });
  assert.equal(backFromNonFixed, 'overview');
  pass('05g-state-unsupported-drive-and-back-overview', { errorCode: stNonFixed.errorCode, backPage: backFromNonFixed });

  // 小窗 720×450 长原路径完整折行无裁切验证
  const stLongPath = await loadFreshRecyclePage('longpath', [720, 450]);
  const longPathMetrics = await invoke(() => {
    const pathEl = $('.recycle-entry-row[data-row-index="0"] .recycle-cell-path');
    const row0 = $('.recycle-entry-row[data-row-index="0"]');
    const row1 = $('.recycle-entry-row[data-row-index="1"]');
    const style = getComputedStyle(pathEl);
    const r0 = row0.getBoundingClientRect();
    const r1 = row1.getBoundingClientRect();
    const sc = window.__dashao.getState().stageMetrics.viewScale;
    return {
      fullPathPresent: pathEl.innerText.includes(window.r2Mock.LONG_PATH),
      textOverflow: style.textOverflow,
      whiteSpace: style.whiteSpace,
      scrollWidth: pathEl.scrollWidth,
      clientWidth: pathEl.clientWidth,
      scrollHeight: pathEl.scrollHeight,
      clientHeight: pathEl.clientHeight,
      row0LogicalH: +(r0.height / sc).toFixed(2),
      noOverlapWithNextRow: r0.bottom <= r1.top + 0.5,
    };
  });
  await shot('longpath-720x450');
  assert.equal(longPathMetrics.fullPathPresent, true, 'full long original path must be rendered completely');
  assert.notEqual(longPathMetrics.textOverflow, 'ellipsis');
  assert.ok(longPathMetrics.scrollWidth <= longPathMetrics.clientWidth + 1, `long path clipped horizontally: ${JSON.stringify(longPathMetrics)}`);
  assert.ok(longPathMetrics.scrollHeight <= longPathMetrics.clientHeight + 1, `long path clipped vertically: ${JSON.stringify(longPathMetrics)}`);
  assert.equal(longPathMetrics.noOverlapWithNextRow, true);
  assert.ok(longPathMetrics.row0LogicalH >= 84, `long path row should expand >=84px, got ${longPathMetrics.row0LogicalH}`);
  pass('06-smallwin-long-path-unclipped', longPathMetrics);

  // =========================================================================
  // 6) 换盘（C: -> D: 清栈重拉）+ 返回概览容量与发布状态不变（像素级断言）
  // =========================================================================
  await viewport(1280, 800, 1);
  const reloadFinal = new Promise((r) => { loaded = r; });
  await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1', import.meta.url).href });
  await reloadFinal;

  // 建立 C: 完整扫描 + AI 发布状态，拍 before 截图；先验证进 recycle -> 返回 overview 零变更 + 0 像素差；再验证切到 D: 清栈按新盘重新预览！
  const beforeReturn = await invoke(async () => {
    await window.__dashao.ready;
    await window.__dashao.startScan('C:\\');
    window.r2Mock.emitCompleteC();
    await window.__dashao.hydrateConfig();
    await waitFor(() => window.__dashao.getState().analysis.publicationId === 'pub-r2-1');
    for (let i = 0; i < 6; i++) window.__dashao.tickManual(1 / 60);
    const s = window.__dashao.getState();
    window.r2Mock.clearIpcWindow();
    return {
      totalBytes: s.scan.complete?.totalBytes,
      center: s.center,
      ringPose: s.ringPose,
      analysisPhase: s.analysis.phase,
      publicationId: s.analysis.publicationId,
      summary: s.analysis.summary,
    };
  });
  const ovBeforeReturnB64 = await shot('02-overview-before-return');

  const returnOverviewCheck = await invoke(async () => {
    window.r2Mock.setRecycleMode('four');
    await goPage('recycle');
    await waitFor(() => r2State().viewMode === 'ready' && !r2State().loading);
    // 在 C: 回收页输入搜索词，按 Esc 返回概览
    const input = $('#recycle-search-input');
    input.focus();
    input.value = 'alpha';
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: 'alpha' }));
    await waitFor(() => r2State().query === 'alpha' && $$('.recycle-entry-row').length === 1);
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await waitFor(() => window.__dashao.getState().activePage === 'overview' && !window.__dashao.getState().nav.transition.active);
    for (let i = 0; i < 6; i++) window.__dashao.tickManual(1 / 60);
    const s = window.__dashao.getState();
    const calls = window.r2Mock.getIpcWindow();
    return {
      activePage: s.activePage,
      activeElementId: s.nav.activeElementId,
      totalBytes: s.scan.complete?.totalBytes,
      center: s.center,
      ringPose: s.ringPose,
      analysisPhase: s.analysis.phase,
      publicationId: s.analysis.publicationId,
      summary: s.analysis.summary,
      calls,
    };
  });
  // 注意：Esc 返回聚焦到 #nav-tab-overview 会画焦点环，先 blur 再比对概览截图，单独断言焦点恢复！
  assert.equal(returnOverviewCheck.activePage, 'overview');
  assert.equal(returnOverviewCheck.activeElementId, 'nav-tab-overview');
  assert.equal(returnOverviewCheck.totalBytes, beforeReturn.totalBytes);
  assert.deepEqual(returnOverviewCheck.center, beforeReturn.center);
  assert.ok(Math.abs(returnOverviewCheck.ringPose.cx - beforeReturn.ringPose.cx) <= 0.01);
  assert.ok(Math.abs(returnOverviewCheck.ringPose.cy - beforeReturn.ringPose.cy) <= 0.01);
  assert.equal(returnOverviewCheck.analysisPhase, beforeReturn.analysisPhase);
  assert.equal(returnOverviewCheck.publicationId, beforeReturn.publicationId);
  assert.deepEqual(returnOverviewCheck.summary, beforeReturn.summary);
  assert.deepEqual(returnOverviewCheck.calls.map((c) => c.cmd), ['recycle_preview'], 'entering recycle & returning to overview must ONLY invoke recycle_preview (0 start_scan, 0 ai_*)');

  await invoke(() => { document.activeElement?.blur(); window.__dashao.tickManual(0); });
  const ovAfterReturnB64 = await shot('03-overview-after-return');
  const ovPixelDiff = await diffB64(ovBeforeReturnB64, ovAfterReturnB64);
  assert.equal(ovPixelDiff.diffPixels, 0, `overview after returning from recycle must have 0 pixel diff, got ${ovPixelDiff.diffPixels}`);
  pass('07-return-overview-capacity-and-publish-unchanged', {
    pixelDiff: ovPixelDiff.diffPixels,
    totalBytes: returnOverviewCheck.totalBytes,
    publicationId: returnOverviewCheck.publicationId,
    ipcCmds: returnOverviewCheck.calls.map((c) => c.cmd),
  });

  // 换盘 C: -> D:：验证切盘在概览不预取 recycle_preview，切进回收页后按 D: 清栈重拉（原搜索词已清空）
  const driveSwitchCheck = await invoke(async () => {
    window.r2Mock.clearIpcWindow();
    window.r2Mock.setRecycleMode('drive_d');
    const switched = await window.__dashao.switchDrive(1);
    // 步进完成 0.72s 切盘飞行
    for (let i = 0; i < 60; i++) window.__dashao.tickManual(1 / 60);
    window.r2Mock.emitCompleteD();
    for (let i = 0; i < 30; i++) window.__dashao.tickManual(1 / 60);
    const recycleCallsBeforeEnterD = window.r2Mock.getIpcWindow().filter((c) => c.cmd === 'recycle_preview').length;

    await goPage('recycle');
    await waitFor(() => r2State().viewMode === 'ready' && r2State().driveKey === 'D' && !r2State().loading);
    const stD = r2State();
    const callsD = window.r2Mock.getIpcWindow().filter((c) => c.cmd === 'recycle_preview');
    const forbiddenWrites = window.r2Mock.getIpcAll().filter((c) =>
      /restore|delete|empty|remove|unlink|purge|recovery|log|write/i.test(c.cmd),
    );
    return {
      switched,
      recycleCallsBeforeEnterD,
      driveKey: stD.driveKey,
      volumeIdentity: stD.volumeIdentity,
      queryCleared: stD.query === '' && $('#recycle-search-input').value === '',
      scrollReset: stD.scrollTop === 0,
      statsTotal: $('#recycle-stats-total').innerText,
      rowNames: $$('.recycle-cell-name').map((e) => e.innerText),
      recycleArgsD: callsD.at(-1)?.args,
      forbiddenWriteCount: forbiddenWrites.length,
    };
  });
  assert.equal(driveSwitchCheck.switched, true);
  assert.equal(driveSwitchCheck.recycleCallsBeforeEnterD, 0, 'drive switch on overview must NOT prefetch recycle_preview');
  assert.equal(driveSwitchCheck.driveKey, 'D');
  assert.equal(driveSwitchCheck.volumeIdentity, 'serial:BBBB-2222');
  assert.equal(driveSwitchCheck.queryCleared, true, 'drive switch must clear previous drive search stack');
  assert.equal(driveSwitchCheck.scrollReset, true);
  assert.equal(driveSwitchCheck.statsTotal, '17.7 GB · 2 项');
  assert.deepEqual(driveSwitchCheck.rowNames, ['MediaBackup_D.mp4', 'ProjectSnapshot.tar.gz']);
  assert.equal(driveSwitchCheck.recycleArgsD.driveKey, 'D');
  assert.equal(driveSwitchCheck.recycleArgsD.volumeIdentity, 'serial:BBBB-2222');
  assert.equal(driveSwitchCheck.forbiddenWriteCount, 0);
  pass('08-drive-switch-clears-stack-and-fetches-new-drive', driveSwitchCheck);

  assert.deepEqual(network, [], `unexpected network requests: ${network.join(', ')}`);
  assert.deepEqual(errors, [], `runtime exceptions: ${errors.join('; ')}`);
  assert.deepEqual(consoleErrors, [], `console errors: ${consoleErrors.join('; ')}`);

  report.ok = true;
  writeFileSync(new URL('measurements.json', outDir), JSON.stringify(report, null, 2) + '\n', 'utf8');
  console.log(`ALL ${report.checks.length} CHECKS PASSED (verify-recycle-readonly.mjs)`);
} finally {
  chrome.kill();
  await once(chrome, 'exit').catch(() => {});
  rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
}
