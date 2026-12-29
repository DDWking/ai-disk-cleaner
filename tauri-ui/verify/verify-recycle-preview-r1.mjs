// 真实端 R1 系统回收站只读预览前端桥接冒烟脚本（mock IPC + CDP）
// 方式说明：使用现有离线 CDP Headless Chrome + mock IPC harness（window.__TAURI__.core.invoke 模拟后端 recycle_preview 契约），
// 加载真实 dist/index.html 并通过 ES Module 直接调用真实 dist/js/bridge.js 的 recyclePreview / normalizeRecyclePreview / createRecyclePreviewSession：
// 1) 断言 statistics 与 preview（entries）结构分离、截断口径（2048/80，超过 80 条前端二次钳制 ≤80、无 cursor）；
// 2) 断言 null 语义严格保留（sizeBytes/deletedAt/originalLocation 为 null 绝不编造为 0 或空串，真实 0 字节保留为 0）；
// 3) 断言 0 条但总量非零、stats 失败、entries 失败均禁止 isReliablyEmpty=true，仅可靠零统计+空明细才为 true；
// 4) 断言 requestId + driveKey + volumeIdentity 三元组绑定，切盘/换卷/离线/取消后迟包按 requestId 丢弃并计入 staleResponsesDropped；
// 5) 断言浏览器降级、drive_offline/volume_changed/unsupported_drive 全部结构化返回不抛散，且调用期间零非只读命令；
// 6) 断言 F1 回收记录页空态壳保持原貌（未画回收页 UI，零假数据，零页面异常/console 错误）。

import assert from 'node:assert/strict';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createReadStream, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const verifyDir = fileURLToPath(new URL('.', import.meta.url));
const uiRoot = resolve(verifyDir, '..');
const distRoot = join(uiRoot, 'dist');
const chromeExe = process.env.CHROME_PATH || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
};

const server = http.createServer((req, res) => {
  const url = new URL(req.url || '/', 'http://127.0.0.1');
  let p = decodeURIComponent(url.pathname);
  if (p.endsWith('/')) p += 'index.html';
  const full = normalize(join(distRoot, p));
  if (!full.startsWith(distRoot)) return res.writeHead(403).end();
  const st = statSync(full, { throwIfNoEntry: false });
  if (!st || !st.isFile()) return res.writeHead(404).end('Not Found');
  res.writeHead(200, {
    'Content-Type': MIME[extname(full).toLowerCase()] || 'application/octet-stream',
    'Cache-Control': 'no-store',
  });
  createReadStream(full).pipe(res);
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const baseUrl = `http://127.0.0.1:${server.address().port}`;
const profileDir = mkdtempSync(join(tmpdir(), 'recycle-preview-r1-smoke-'));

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
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description ?? '').join(' '));
  }
};

const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = ++seq;
    pending.set(id, { resolve: res, reject: rej });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error('evaluate exception: ' + JSON.stringify(r.exceptionDetails).slice(0, 1000));
  return r.result.value;
};

try {
  await send('Page.enable');
  await send('Runtime.enable');

  const initScript = `(() => {
    const GIB = 1073741824;
    const listeners = new Map();
    const emit = (name, payload) => (listeners.get(name) || []).forEach((fn) => fn({ event: name, payload }));
    const ipcLog = [];
    window.__r1IpcLog = ipcLog;

    // Canvas fillText 探针，核验 F1 回收页空态壳原貌
    const drawnTexts = [];
    const origFillText = CanvasRenderingContext2D.prototype.fillText;
    CanvasRenderingContext2D.prototype.fillText = function spyFillText(str, x, y, ...rest) {
      if (this.canvas && this.canvas.id === 'stage' && typeof str === 'string' && str.trim()) {
        drawnTexts.push(str);
      }
      return origFillText.call(this, str, x, y, ...rest);
    };
    window.__r1Drawn = { clear: () => { drawnTexts.length = 0; }, get: () => drawnTexts.slice() };

    const drives = [
      { key: 'C', letter: 'C:', root: 'C:\\\\', label: '系统盘', kind: '固定盘', totalBytes: 500 * GIB, freeBytes: 120 * GIB, availableBytes: 120 * GIB, volumeSerial: 'AAAA1111' },
      { key: 'D', letter: 'D:', root: 'D:\\\\', label: '数据盘', kind: '固定盘', totalBytes: 1000 * GIB, freeBytes: 420 * GIB, availableBytes: 420 * GIB, volumeSerial: 'BBBB2222' },
    ];
    const cats = [
      { id: 'cache', label: '缓存与残留', bytes: 40 * GIB },
      { id: 'app', label: '应用与游戏', bytes: 120 * GIB },
      { id: 'sys', label: '系统', bytes: 80 * GIB },
      { id: 'data', label: '个人数据', bytes: 100 * GIB },
      { id: 'other', label: '其他', bytes: 40 * GIB },
    ];

    let nextHandler = null;
    const deferredByReqId = new Map();
    window.__r1MockCtl = {
      setHandler: (fn) => { nextHandler = fn; },
      deferRequest: (reqId) => {
        let resFn, rejFn;
        const p = new Promise((res, rej) => { resFn = res; rejFn = rej; });
        deferredByReqId.set(reqId, { promise: p, resolve: resFn, reject: rejFn });
      },
      resolveDeferred: (reqId, val) => {
        const d = deferredByReqId.get(reqId);
        if (!d) throw new Error('missing deferred ' + reqId);
        deferredByReqId.delete(reqId);
        d.resolve(val);
      },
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

    window.__TAURI__ = {
      dpi: { LogicalSize: class {}, PhysicalSize: class {}, LogicalPosition: class {}, PhysicalPosition: class {} },
      event: {
        listen: async (name, fn) => {
          listeners.set(name, [...(listeners.get(name) || []), fn]);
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
          ipcLog.push({ cmd, args: JSON.parse(JSON.stringify(args || {})) });
          if (cmd === 'reveal_startup' || cmd === 'finalize_home_window') return null;
          if (cmd === 'list_drives') return drives;
          if (cmd === 'get_ai_config') return { provider: 'deepseek', model: 'offline', baseUrl: 'https://example.invalid/v1', saved: true, hasApiKey: true, apiKeyLen: 12, configured: true };
          if (cmd === 'start_scan') {
            setTimeout(() => {
              emit('scan-complete', {
                scanId: 1, root: 'C:\\\\', totalBytes: 380 * GIB, visited: 1000, incomplete: false, unreadable: 0, skipped: 0,
                source: 'NTFS 快速扫描', sourceKind: 'Mft', elapsedMs: 40, truncated: false, hiddenFileBytes: 0, indexedDirs: 100, fallback: null,
                categories: cats, children: [],
              });
              emit('scan-enhanced', {
                scanId: 1, generation: 1, evidenceReady: true, root: 'C:\\\\',
                diagnostics: { source: 'NTFS 快速扫描', sourceKind: 'Mft', elapsedMs: 45, truncated: false, indexedDirs: 100 },
              });
            }, 20);
            return { scanId: 1, root: 'C:\\\\' };
          }
          if (cmd === 'get_scan_evidence_status') {
            return { scanId: 1, generation: 1, root: 'C:\\\\', status: 'ready', evidenceReady: true, reason: null };
          }
          if (cmd === 'recycle_preview') {
            if (deferredByReqId.has(args.requestId)) {
              return deferredByReqId.get(args.requestId).promise;
            }
            if (typeof nextHandler === 'function') {
              const fn = nextHandler;
              nextHandler = null;
              return fn(args);
            }
            return {
              requestId: args.requestId,
              driveKey: args.driveKey,
              volumeIdentity: args.volumeIdentity,
              root: args.driveKey + ':\\\\',
              source: 'system_recycle_bin_preview',
              readOnly: true,
              statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
              preview: {
                status: 'ok',
                entries: [],
                checkedCount: null,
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
          return null;
        },
      },
    };
  })();`;

  await send('Page.addScriptToEvaluateOnNewDocument', { source: initScript });
  await send('Page.navigate', { url: `${baseUrl}/index.html` });

  for (let i = 0; i < 120; i++) {
    const st = await evaluate('window.__dashao && window.__dashao.getState ? window.__dashao.getState() : null');
    if (st && st.stage === 'home' && !st.startup) break;
    await new Promise((r) => setTimeout(r, 50));
  }

  const beforeSmokeIpcCount = await evaluate('window.__r1IpcLog.length');

  const report = await evaluate(`(async () => {
    const bridge = await import('./js/bridge.js');
    const summary = {};

    // 1) 截断（已检查 2048 / 保留 80）+ 超过 80 条防御钳制 + 条目 null 语义（含 0 字节保留）
    window.__r1MockCtl.setHandler((args) => {
      const rawEntries = [
        { name: 'mystery.bin', originalLocation: null, sizeBytes: null, deletedAt: null, attribution: 'original_volume' },
        { name: 'zero.txt', originalLocation: 'C:\\\\Docs', sizeBytes: 0, deletedAt: 1735600000000, attribution: 'original_volume' },
      ];
      for (let i = 2; i < 88; i++) {
        rawEntries.push({
          name: 'item-' + i + '.tmp',
          originalLocation: 'C:\\\\Temp',
          sizeBytes: i * 1024,
          deletedAt: 1735600000000 - i * 1000,
          attribution: 'original_volume',
        });
      }
      return {
        requestId: args.requestId,
        driveKey: args.driveKey,
        volumeIdentity: args.volumeIdentity,
        root: 'C:\\\\',
        source: 'system_recycle_bin_preview',
        readOnly: true,
        statistics: { status: 'ok', totalBytes: 512000000, itemCount: 420, error: null },
        preview: {
          status: 'ok',
          entries: rawEntries,
          checkedCount: 2048,
          checkedLimit: 2048,
          retainedCount: 88,
          retainedLimit: 80,
          excludedUnknownCount: 37,
          unknownOriginCount: 1,
          truncated: true,
          mayBeTruncated: true,
          hitCheckedLimit: true,
          hitRetainedLimit: true,
          isPreviewOnly: true,
          error: null,
        },
        isReliablyEmpty: false,
      };
    });

    const truncRes = await bridge.recyclePreview({ driveKey: 'c:', volumeIdentity: 'AAAA1111', requestId: 'req-r1-trunc' });
    if (!truncRes.ok) throw new Error('truncRes failed: ' + JSON.stringify(truncRes));
    if (truncRes.data.requestId !== 'req-r1-trunc' || truncRes.data.driveKey !== 'C' || truncRes.data.volumeIdentity !== 'serial:AAAA1111') {
      throw new Error('triplet mismatch in truncRes');
    }
    if (truncRes.data.statistics.status !== 'ok' || truncRes.data.statistics.totalBytes !== 512000000 || truncRes.data.statistics.itemCount !== 420) {
      throw new Error('statistics mismatch');
    }
    if (truncRes.data.preview.entries.length !== 80 || truncRes.data.preview.retainedCount !== 80) {
      throw new Error('expected preview capped to 80, got ' + truncRes.data.preview.entries.length);
    }
    if (truncRes.data.preview.checkedCount !== 2048 || truncRes.data.preview.checkedLimit !== 2048 || truncRes.data.preview.retainedLimit !== 80) {
      throw new Error('limit metadata mismatch');
    }
    if (truncRes.data.preview.excludedUnknownCount !== 37 || truncRes.data.preview.unknownOriginCount !== 1) {
      throw new Error('excluded/unknownOrigin count mismatch');
    }
    if (!truncRes.data.preview.truncated || !truncRes.data.preview.hitCheckedLimit || !truncRes.data.preview.hitRetainedLimit || !truncRes.data.preview.isPreviewOnly) {
      throw new Error('truncation flags mismatch');
    }
    if (truncRes.data.isReliablyEmpty !== false) throw new Error('truncated bin must not be reliably empty');
    const e0 = truncRes.data.preview.entries[0];
    const e1 = truncRes.data.preview.entries[1];
    if (e0.originalLocation !== null || e0.sizeBytes !== null || e0.deletedAt !== null || e0.attribution !== 'original_location_unknown') {
      throw new Error('null entry semantics broken: ' + JSON.stringify(e0));
    }
    if (e1.sizeBytes !== 0 || e1.deletedAt !== 1735600000000 || e1.originalLocation !== 'C:\\\\Docs' || e1.attribution !== 'original_volume') {
      throw new Error('zero-byte entry semantics broken: ' + JSON.stringify(e1));
    }

    // 2) 0 条但总量非零（即使原始载荷错标 isReliablyEmpty: true，前端归一化也必须强纠为 false）
    window.__r1MockCtl.setHandler((args) => ({
      requestId: args.requestId,
      driveKey: args.driveKey,
      volumeIdentity: args.volumeIdentity,
      root: 'D:\\\\',
      statistics: { status: 'ok', totalBytes: 819200, itemCount: 6, error: null },
      preview: { status: 'ok', entries: [], checkedCount: null, excludedUnknownCount: 0 },
      isReliablyEmpty: true, // 故意注入错误标记，测试前端防御复核
    }));
    const nonzeroRes = await bridge.recyclePreview({ driveKey: 'D', volumeIdentity: 'serial:BBBB2222', requestId: 'req-r1-nonzero' });
    if (!nonzeroRes.ok || nonzeroRes.data.isReliablyEmpty !== false || nonzeroRes.data.preview.truncated !== true || nonzeroRes.data.preview.checkedCount !== null) {
      throw new Error('nonzero 0-entry check failed: ' + JSON.stringify(nonzeroRes));
    }

    // 3) 统计失败（总量未知 null）与明细成功独立分离，绝不渲染空站
    window.__r1MockCtl.setHandler((args) => ({
      requestId: args.requestId,
      driveKey: args.driveKey,
      volumeIdentity: args.volumeIdentity,
      statistics: { status: 'error', totalBytes: null, itemCount: null, error: { code: 'stats_unavailable', message: '总量未知' } },
      preview: { status: 'ok', entries: [], checkedCount: 0, excludedUnknownCount: 0 },
    }));
    const statsFailRes = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-sfail' });
    if (!statsFailRes.ok || statsFailRes.data.statistics.status !== 'error' ||
        statsFailRes.data.statistics.totalBytes !== null || statsFailRes.data.statistics.itemCount !== null ||
        statsFailRes.data.statistics.error?.code !== 'stats_unavailable' ||
        statsFailRes.data.preview.status !== 'ok' || !Array.isArray(statsFailRes.data.preview.entries) ||
        statsFailRes.data.isReliablyEmpty !== false) {
      throw new Error('stats failure separation broken: ' + JSON.stringify(statsFailRes));
    }

    // 4) 统计可靠零但明细失败（entries=null + 独立错误码），绝不渲染空站
    window.__r1MockCtl.setHandler((args) => ({
      requestId: args.requestId,
      driveKey: args.driveKey,
      volumeIdentity: args.volumeIdentity,
      statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
      preview: { status: 'error', entries: null, error: { code: 'entries_unavailable', message: '无法读取回收站明细' } },
    }));
    const entriesFailRes = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-efail' });
    if (!entriesFailRes.ok || entriesFailRes.data.statistics.status !== 'ok' ||
        entriesFailRes.data.statistics.totalBytes !== 0 || entriesFailRes.data.statistics.itemCount !== 0 ||
        entriesFailRes.data.preview.status !== 'error' || entriesFailRes.data.preview.entries !== null ||
        entriesFailRes.data.preview.error?.code !== 'entries_unavailable' ||
        entriesFailRes.data.isReliablyEmpty !== false) {
      throw new Error('entries failure separation broken: ' + JSON.stringify(entriesFailRes));
    }

    // 5) 仅可靠零统计 + 空明细 -> isReliablyEmpty === true
    const reliableEmptyRes = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-empty' });
    if (!reliableEmptyRes.ok || reliableEmptyRes.data.isReliablyEmpty !== true || reliableEmptyRes.data.preview.truncated !== false) {
      throw new Error('reliable empty check failed: ' + JSON.stringify(reliableEmptyRes));
    }

    // 6) 请求三元组错配（错 requestId / 错 volumeIdentity）立即丢弃
    window.__r1MockCtl.setHandler((args) => ({
      requestId: 'wrong-req-id',
      driveKey: args.driveKey,
      volumeIdentity: args.volumeIdentity,
      statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
      preview: { status: 'ok', entries: [], checkedCount: 0, excludedUnknownCount: 0 },
    }));
    const badReqId = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-expect' });
    if (badReqId.ok || !badReqId.dropped || badReqId.dropReason !== 'triplet_mismatch' || badReqId.data !== null) {
      throw new Error('wrong requestId was not dropped: ' + JSON.stringify(badReqId));
    }

    window.__r1MockCtl.setHandler((args) => ({
      requestId: args.requestId,
      driveKey: args.driveKey,
      volumeIdentity: 'serial:SWAP9999',
      statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
      preview: { status: 'ok', entries: [], checkedCount: 0, excludedUnknownCount: 0 },
    }));
    const badVol = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-volcheck' });
    if (badVol.ok || !badVol.dropped || badVol.dropReason !== 'triplet_mismatch' || badVol.data !== null) {
      throw new Error('wrong volumeIdentity was not dropped: ' + JSON.stringify(badVol));
    }

    // 7) createRecyclePreviewSession：切盘 / 换卷 / 离线 / 取消迟包丢弃计数验证
    const session = bridge.createRecyclePreviewSession();
    // 7a 切盘迟包
    window.__r1MockCtl.deferRequest('sess-c-late');
    const pC = session.request({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'sess-c-late' });
    session.onDriveSwitch();
    const pD = session.request({ driveKey: 'D', volumeIdentity: 'serial:BBBB2222', requestId: 'sess-d-fresh' });
    const resD = await pD;
    if (!resD.ok || resD.data.driveKey !== 'D' || resD.data.requestId !== 'sess-d-fresh') {
      throw new Error('fresh D request failed: ' + JSON.stringify(resD));
    }
    window.__r1MockCtl.resolveDeferred('sess-c-late', {
      requestId: 'sess-c-late',
      driveKey: 'C',
      volumeIdentity: 'serial:AAAA1111',
      statistics: { status: 'ok', totalBytes: 999, itemCount: 1, error: null },
      preview: { status: 'ok', entries: [{ name: 'stale.txt', originalLocation: 'C:\\\\Old', sizeBytes: 999, deletedAt: 1000 }], checkedCount: 1, excludedUnknownCount: 0 },
    });
    const resCLate = await pC;
    if (resCLate.ok || !resCLate.dropped || resCLate.dropReason !== 'drive_switch' || resCLate.data !== null) {
      throw new Error('late C response after drive switch not dropped: ' + JSON.stringify(resCLate));
    }

    // 7b 换卷迟包
    window.__r1MockCtl.deferRequest('sess-vol-late');
    const pVol = session.request({ driveKey: 'D', volumeIdentity: 'serial:BBBB2222', requestId: 'sess-vol-late' });
    session.onVolumeChange();
    window.__r1MockCtl.resolveDeferred('sess-vol-late', {
      requestId: 'sess-vol-late',
      driveKey: 'D',
      volumeIdentity: 'serial:BBBB2222',
      statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
      preview: { status: 'ok', entries: [], checkedCount: 0, excludedUnknownCount: 0 },
    });
    const resVolLate = await pVol;
    if (resVolLate.ok || !resVolLate.dropped || resVolLate.dropReason !== 'volume_changed') {
      throw new Error('late response after volume change not dropped: ' + JSON.stringify(resVolLate));
    }

    // 7c 离线 + 显式取消迟包
    window.__r1MockCtl.deferRequest('sess-off-late');
    const pOff = session.request({ driveKey: 'D', volumeIdentity: 'serial:BBBB2222', requestId: 'sess-off-late' });
    session.onDriveOffline();
    window.__r1MockCtl.resolveDeferred('sess-off-late', {
      requestId: 'sess-off-late',
      driveKey: 'D',
      volumeIdentity: 'serial:BBBB2222',
      statistics: { status: 'ok', totalBytes: 0, itemCount: 0, error: null },
      preview: { status: 'ok', entries: [], checkedCount: 0, excludedUnknownCount: 0 },
    });
    const resOffLate = await pOff;
    if (resOffLate.ok || !resOffLate.dropped || resOffLate.dropReason !== 'drive_offline') {
      throw new Error('late response after drive offline not dropped: ' + JSON.stringify(resOffLate));
    }
    const sessStats = session.getStats();
    if (sessStats.staleResponsesDropped !== 3 || sessStats.cancelledRequests !== 3) {
      throw new Error('unexpected session drop stats: ' + JSON.stringify(sessStats));
    }

    // 8) 后端结构化错误（drive_offline / volume_changed）与浏览器降级不抛散
    window.__r1MockCtl.setHandler(() => {
      throw { code: 'drive_offline', message: '磁盘 E: 已离线', stale: true, retryable: true, action: 'refresh_drives' };
    });
    const offErr = await bridge.recyclePreview({ driveKey: 'E', volumeIdentity: 'serial:EEEE1111', requestId: 'req-r1-off' });
    if (offErr.ok || offErr.error?.code !== 'drive_offline' || offErr.stale !== true) {
      throw new Error('drive_offline error mismatch: ' + JSON.stringify(offErr));
    }

    const savedTauri = window.__TAURI__;
    delete window.__TAURI__;
    const fallbackRes = await bridge.recyclePreview({ driveKey: 'C', volumeIdentity: 'serial:AAAA1111', requestId: 'req-r1-fb' });
    window.__TAURI__ = savedTauri;
    if (fallbackRes.ok || fallbackRes.mode !== 'browser-fallback' || fallbackRes.error?.code !== 'unsupported') {
      throw new Error('browser fallback mismatch: ' + JSON.stringify(fallbackRes));
    }

    // 9) 切到 R2 回收记录页验证 F1 空态壳已退场，并与 bridge 可靠空站结果一致
    window.__r1Drawn.clear();
    const navRes = window.__dashao.navigatePage('recycle');
    for (let i = 0; i < 20; i++) window.__dashao.tickManual(0.02);
    await new Promise((resolve) => requestAnimationFrame(resolve));
    window.__r1Drawn.clear();
    const stRec = window.__dashao.tickManual(0);
    const drawnOnRecycle = window.__r1Drawn.get();
    const hasLegacyShell = drawnOnRecycle.some((t) => t.includes('回收记录正在接入数据'));
    const domRecText = document.querySelector('#recycle-page')?.innerText || '';
    if (stRec.activePage !== 'recycle' || hasLegacyShell || !stRec.recycle?.isReliablyEmpty || !domRecText.includes('此盘系统回收站为空')) {
      throw new Error('R2 recycle page mismatch: activePage=' + stRec.activePage + ' hasLegacyShell=' + hasLegacyShell + ' recycle=' + JSON.stringify(stRec.recycle));
    }

    summary.truncatedRetainedCount = truncRes.data.preview.retainedCount;
    summary.truncatedCheckedCount = truncRes.data.preview.checkedCount;
    summary.excludedUnknownCount = truncRes.data.preview.excludedUnknownCount;
    summary.unknownOriginCount = truncRes.data.preview.unknownOriginCount;
    summary.zeroEntryNonzeroStatsEmptyFlag = nonzeroRes.data.isReliablyEmpty;
    summary.statsFailEmptyFlag = statsFailRes.data.isReliablyEmpty;
    summary.entriesFailEmptyFlag = entriesFailRes.data.isReliablyEmpty;
    summary.reliableEmptyFlag = reliableEmptyRes.data.isReliablyEmpty;
    summary.staleResponsesDropped = sessStats.staleResponsesDropped;
    summary.cancelledRequests = sessStats.cancelledRequests;
    summary.recyclePageActive = stRec.activePage;
    summary.r2RecyclePageConnected = !hasLegacyShell && Boolean(stRec.recycle?.isReliablyEmpty);
    summary.navChanged = navRes.changed;
    return summary;
  })()`);

  const postIpcSlice = await evaluate(`window.__r1IpcLog.slice(${beforeSmokeIpcCount})`);
  const nonRecycleCalls = postIpcSlice.filter((c) => c.cmd !== 'recycle_preview');
  assert.equal(nonRecycleCalls.length, 0, 'R1 smoke triggered non-recycle IPC: ' + JSON.stringify(nonRecycleCalls));
  for (const call of postIpcSlice) {
    assert.deepEqual(
      Object.keys(call.args).sort(),
      ['driveKey', 'requestId', 'volumeIdentity'],
      'recycle_preview args must be strictly the triplet: ' + JSON.stringify(call.args),
    );
  }
  assert.equal(report.truncatedRetainedCount, 80);
  assert.equal(report.truncatedCheckedCount, 2048);
  assert.equal(report.excludedUnknownCount, 37);
  assert.equal(report.unknownOriginCount, 1);
  assert.equal(report.zeroEntryNonzeroStatsEmptyFlag, false);
  assert.equal(report.statsFailEmptyFlag, false);
  assert.equal(report.entriesFailEmptyFlag, false);
  assert.equal(report.reliableEmptyFlag, true);
  assert.equal(report.staleResponsesDropped, 3);
  assert.equal(report.cancelledRequests, 3);
  assert.equal(report.recyclePageActive, 'recycle');
  assert.equal(report.r2RecyclePageConnected, true);
  assert.equal(exceptions.length, 0, 'unexpected page exceptions: ' + exceptions.join('; '));
  assert.equal(consoleErrors.length, 0, 'unexpected console errors: ' + consoleErrors.join('; '));

  const out = {
    mode: 'mock-ipc-cdp',
    passed: true,
    recyclePreviewCalls: postIpcSlice.length,
    nonRecycleCallsDuringSmoke: nonRecycleCalls.length,
    ...report,
    exceptions: exceptions.length,
    consoleErrors: consoleErrors.length,
  };
  writeFileSync(join(verifyDir, 'recycle-preview-r1-smoke-report.json'), JSON.stringify(out, null, 2));
  console.log('PASS verify-recycle-preview-r1', JSON.stringify(out));
} finally {
  try { ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  try { server.close(); } catch {}
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
