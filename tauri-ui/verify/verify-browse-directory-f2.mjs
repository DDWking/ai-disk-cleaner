// 真实端 F2 只读目录查询前端桥接冒烟脚本（mock IPC 夹具）
// 方式说明：使用现有离线 CDP Headless Chrome + mock IPC harness（window.__TAURI__.core.invoke 模拟后端 browse_directory 多槽契约），
// 加载真实 dist/index.html 并通过 ES Module 直接调用真实 dist/js/bridge.js 的 browseDirectory 包装：
// 1) 证明 bridge 包装能翻完根目录前两页（limit 钳制 ≤200、无重复无漏行、sizeBytes=null 严格保留不为 0、isLink 不给 dirToken）；
// 2) 证明仅靠返回的 dirToken 逐级进入子目录（Root -> Level 1 -> Level 2），不传任意路径；
// 3) 证明 query + sort 跨页一致、乱序游标拒绝返回结构化 invalid_cursor；
// 4) 证明旧缓存/旧代 token、错 generation、not_found、volume_changed、permission_denied、原始字符串报错及浏览器降级全部返回结构化错误而非抛散；
// 5) 证明调用期间零 start_scan/stop_scan/ai_* 写命令，且 F3 文件页可直接读取同一根目录首屏。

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
const profileDir = mkdtempSync(join(tmpdir(), 'browse-dir-f2-smoke-'));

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

  // 在文档加载前注入贴合 F2 后端契约的 mock Tauri IPC
  const initScript = `(() => {
    const GIB = 1073741824;
    const listeners = new Map();
    const emit = (name, payload) => (listeners.get(name) || []).forEach((fn) => fn({ event: name, payload }));
    const ipcLog = [];
    window.__f2IpcLog = ipcLog;

    const drives = [
      { key: 'C', letter: 'C:', root: 'C:\\\\', label: '系统盘', kind: '固定盘', totalBytes: 500 * GIB, freeBytes: 120 * GIB, availableBytes: 120 * GIB, volumeSerial: 'AAAA1111' },
    ];
    const cats = [
      { id: 'cache', label: '缓存与残留', bytes: 40 * GIB },
      { id: 'app', label: '应用与游戏', bytes: 120 * GIB },
      { id: 'sys', label: '系统', bytes: 80 * GIB },
      { id: 'data', label: '个人数据', bytes: 100 * GIB },
      { id: 'other', label: '其他', bytes: 40 * GIB },
    ];

    // 构造 320 项根目录（用于翻完前两页：200 + 120）与两级子目录
    const rootEntries = [
      { entryId: 'e_0000_projects', name: 'Projects', isDir: true, isLink: false, sizeBytes: 50 * GIB, mtime: 1735500000001, ext: null, dirToken: 'dt1.root_projects.sig' },
      { entryId: 'e_0001_empty_idx', name: 'EmptyIndexed', isDir: true, isLink: false, sizeBytes: 0, mtime: 1735500000002, ext: null, dirToken: 'dt1.root_empty.sig' },
      { entryId: 'e_0002_uncovered', name: 'UncoveredNewDir', isDir: true, isLink: false, sizeBytes: null, mtime: 1735500000003, ext: null, dirToken: 'dt1.root_uncovered.sig' },
      { entryId: 'e_0003_junction', name: 'LinkOut', isDir: true, isLink: true, sizeBytes: null, mtime: 1735500000004, ext: null, dirToken: null },
    ];
    for (let i = 0; i < 316; i++) {
      const idx = String(i).padStart(4, '0');
      const isLog = i % 8 === 0;
      rootEntries.push({
        entryId: 'e_file_' + idx,
        name: isLog ? ('Log_' + idx + '.log') : ('Chunk_' + idx + '.bin'),
        isDir: false,
        isLink: false,
        sizeBytes: (320 - i) * 4096,
        mtime: 1735500001000 + i,
        ext: isLog ? 'log' : 'bin',
        dirToken: null,
      });
    }

    const dirsByToken = {
      'dt1.root.sig': {
        parentToken: null,
        breadcrumbs: [{ name: 'C:\\\\', token: 'dt1.root.sig' }],
        entries: rootEntries,
      },
      'dt1.root_projects.sig': {
        parentToken: 'dt1.root.sig',
        breadcrumbs: [
          { name: 'C:\\\\', token: 'dt1.root.sig' },
          { name: 'Projects', token: 'dt1.root_projects.sig' },
        ],
        entries: [
          { entryId: 'e_sub_deep', name: 'DeepSub', isDir: true, isLink: false, sizeBytes: 12 * 1024 * 1024, mtime: 1735500002000, ext: null, dirToken: 'dt1.root_projects_deep.sig' },
          { entryId: 'e_sub_pdf', name: 'report.PDF', isDir: false, isLink: false, sizeBytes: 65536, mtime: 1735500002001, ext: 'pdf', dirToken: null },
        ],
      },
      'dt1.root_projects_deep.sig': {
        parentToken: 'dt1.root_projects.sig',
        breadcrumbs: [
          { name: 'C:\\\\', token: 'dt1.root.sig' },
          { name: 'Projects', token: 'dt1.root_projects.sig' },
          { name: 'DeepSub', token: 'dt1.root_projects_deep.sig' },
        ],
        entries: [
          { entryId: 'e_leaf_notes', name: 'notes.txt', isDir: false, isLink: false, sizeBytes: 1234, mtime: 1735500003000, ext: 'txt', dirToken: null },
        ],
      },
    };

    function sortEntries(list, sort) {
      const copy = list.slice();
      if (sort === 'name_asc') {
        copy.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.entryId.localeCompare(b.entryId));
      } else {
        copy.sort((a, b) => {
          const sa = a.sizeBytes;
          const sb = b.sizeBytes;
          if (sa !== null && sb !== null) return (sb - sa) || a.entryId.localeCompare(b.entryId);
          if (sa !== null) return -1;
          if (sb !== null) return 1;
          return a.entryId.localeCompare(b.entryId);
        });
      }
      return copy;
    }

    let forcedBrowseError = null;
    let forceMismatchedGenResponse = false;
    window.__f2MockCtl = {
      setForcedError: (err) => { forcedBrowseError = err; },
      setForceMismatchedGen: (v) => { forceMismatchedGenResponse = Boolean(v); },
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
                insightCount: 0, suggestionCount: 0, identityCount: 0,
              });
            }, 20);
            return { scanId: 1, root: 'C:\\\\' };
          }
          if (cmd === 'get_scan_evidence_status') {
            return { scanId: 1, generation: 1, root: 'C:\\\\', status: 'ready', evidenceReady: true, reason: null };
          }
          if (cmd === 'browse_directory') {
            if (forcedBrowseError !== null) {
              const e = forcedBrowseError;
              forcedBrowseError = null;
              throw e;
            }
            if (args.scanId !== 1) {
              throw { code: 'stale', message: '扫描快照不存在或已失效', stale: true, action: 'rescan' };
            }
            if (args.generation != null && args.generation !== 1) {
              throw { code: 'stale', message: '当前目录视图代际已过期', stale: true, action: 'rescan' };
            }
            const tok = args.dirToken ? String(args.dirToken) : 'dt1.root.sig';
            const dir = dirsByToken[tok];
            if (!dir) {
              throw { code: 'not_found', message: '目录不存在或已改名', stale: true, action: 'parent' };
            }
            const sort = args.sort === 'name_asc' ? 'name_asc' : 'size_desc';
            const query = String(args.query || '').trim();
            const qLower = query.toLowerCase();
            const reqLimit = Number(args.limit || 200);
            const effLimit = Math.max(1, Math.min(200, reqLimit));
            const sorted = sortEntries(dir.entries, sort);
            const matched = qLower ? sorted.filter((e) => e.name.toLowerCase().includes(qLower)) : sorted;
            const binding = [tok, qLower, sort, '1', '1'].join('|');
            let offset = 0;
            if (args.cursor) {
              const parts = String(args.cursor).split('::');
              if (parts.length !== 2 || parts[0] !== binding) {
                throw { code: 'invalid_cursor', message: '分页游标与当前查询条件不匹配', stale: false, action: 'reset_cursor' };
              }
              offset = Number(parts[1]);
            }
            const items = matched.slice(offset, offset + effLimit);
            const nextOffset = offset + items.length;
            const hasMore = nextOffset < matched.length;
            const nextCursor = hasMore ? (binding + '::' + nextOffset) : null;
            return {
              scanId: 1,
              generation: forceMismatchedGenResponse ? 99 : 1,
              snapshotVersion: 1,
              token: tok,
              parentToken: dir.parentToken,
              breadcrumbs: dir.breadcrumbs,
              rootLabel: 'C:\\\\',
              sort,
              query,
              limit: effLimit,
              totalEntries: dir.entries.length,
              matchedEntries: matched.length,
              unreadableEntries: 0,
              items,
              nextCursor,
              truncated: reqLimit > 200 && hasMore,
              hasMore,
            };
          }
          return null;
        },
      },
    };
  })();`;

  await send('Page.addScriptToEvaluateOnNewDocument', { source: initScript });
  await send('Page.navigate', { url: `${baseUrl}/index.html` });

  // 等待应用进入稳定 home 态
  for (let i = 0; i < 120; i++) {
    const st = await evaluate('window.__dashao && window.__dashao.getState ? window.__dashao.getState() : null');
    if (st && st.stage === 'home' && !st.startup) break;
    await new Promise((r) => setTimeout(r, 50));
  }

  const beforeBrowseIpcCount = await evaluate('window.__f2IpcLog.length');

  // 通过真实 dist/js/bridge.js 运行全套 F2 前端桥接冒烟断言
  const report = await evaluate(`(async () => {
    const bridge = await import('./js/bridge.js');
    const results = {};

    // 1) 根目录第 1 页（传 limit=250 验钳制 ≤200 与 truncated=true）
    const p1 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: null, limit: 250, sort: 'size_desc' });
    if (!p1.ok) throw new Error('p1 failed: ' + JSON.stringify(p1));
    if (p1.data.items.length !== 200) throw new Error('expected 200 items on p1, got ' + p1.data.items.length);
    if (!p1.data.truncated) throw new Error('expected p1.truncated=true for limit=250');
    if (!p1.data.nextCursor) throw new Error('expected p1.nextCursor');
    if (!p1.data.token || p1.data.parentToken !== null) throw new Error('invalid root tokens');

    // 2) 根目录第 2 页（翻完剩余 120 行）
    const p2 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token, cursor: p1.data.nextCursor, limit: 200, sort: 'size_desc' });
    if (!p2.ok) throw new Error('p2 failed: ' + JSON.stringify(p2));
    if (p2.data.items.length !== 120) throw new Error('expected 120 items on p2, got ' + p2.data.items.length);
    if (p2.data.nextCursor !== null || p2.data.hasMore !== false) throw new Error('expected end of pagination on p2');

    const allRoot = [...p1.data.items, ...p2.data.items];
    const idSet = new Set(allRoot.map((x) => x.entryId));
    if (allRoot.length !== 320 || idSet.size !== 320) throw new Error('root dup/gap: ' + allRoot.length + '/' + idSet.size);

    // 验证 sizeBytes=null 严格保留不为 0，且排在已知大小末尾；isLink 标志正确
    const uncovered = allRoot.find((x) => x.name === 'UncoveredNewDir');
    const emptyIdx = allRoot.find((x) => x.name === 'EmptyIndexed');
    const linkItem = allRoot.find((x) => x.name === 'LinkOut');
    if (!uncovered || uncovered.sizeBytes !== null) throw new Error('uncovered sizeBytes must be strictly null: ' + JSON.stringify(uncovered));
    if (!emptyIdx || emptyIdx.sizeBytes !== 0) throw new Error('empty indexed dir must be 0: ' + JSON.stringify(emptyIdx));
    if (!linkItem || linkItem.isLink !== true || linkItem.sizeBytes !== null || linkItem.dirToken !== null) {
      throw new Error('link normalization failed: ' + JSON.stringify(linkItem));
    }
    const idxEmpty = allRoot.indexOf(emptyIdx);
    const idxUncovered = allRoot.indexOf(uncovered);
    if (!(idxUncovered > idxEmpty)) throw new Error('unknown size must sort after known 0-byte dir');

    // 3) 仅凭 dirToken 逐级进入子目录（Root -> Projects -> DeepSub）
    const projects = p1.data.items.find((x) => x.name === 'Projects');
    if (!projects || !projects.dirToken) throw new Error('Projects dirToken missing');
    const lv1 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: projects.dirToken });
    if (!lv1.ok) throw new Error('level 1 failed: ' + JSON.stringify(lv1));
    if (lv1.data.breadcrumbs.length !== 2 || lv1.data.parentToken !== p1.data.token) throw new Error('level 1 breadcrumbs/parent mismatch');
    const deepSub = lv1.data.items.find((x) => x.name === 'DeepSub');
    const pdf = lv1.data.items.find((x) => x.name === 'report.PDF');
    if (!deepSub || !deepSub.dirToken || !pdf || pdf.ext !== 'pdf') throw new Error('level 1 entries mismatch');

    const lv2 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: deepSub.dirToken });
    if (!lv2.ok) throw new Error('level 2 failed: ' + JSON.stringify(lv2));
    if (lv2.data.breadcrumbs.length !== 3 || lv2.data.parentToken !== lv1.data.token) throw new Error('level 2 breadcrumbs/parent mismatch');
    if (lv2.data.items.length !== 1 || lv2.data.items[0].name !== 'notes.txt' || lv2.data.items[0].ext !== 'txt' || lv2.data.items[0].sizeBytes !== 1234) {
      throw new Error('level 2 leaf mismatch: ' + JSON.stringify(lv2.data.items));
    }

    // 4) query + sort 跨页与乱序游标拒绝
    const qp1 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token, limit: 20, query: 'log_', sort: 'name_asc' });
    if (!qp1.ok || qp1.data.items.length !== 20 || !qp1.data.nextCursor) throw new Error('qp1 failed');
    const qp2 = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token, cursor: qp1.data.nextCursor, limit: 20, query: 'log_', sort: 'name_asc' });
    if (!qp2.ok || qp2.data.items.length !== 20 || qp2.data.nextCursor !== null) throw new Error('qp2 failed: ' + JSON.stringify(qp2));
    const badCursorRes = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token, cursor: qp1.data.nextCursor, limit: 20, query: 'chunk_', sort: 'name_asc' });
    if (badCursorRes.ok || badCursorRes.error?.code !== 'invalid_cursor') throw new Error('expected invalid_cursor: ' + JSON.stringify(badCursorRes));

    // 5) 旧缓存/旧代 token 与各类错误均返回结构化错误而非抛散
    const staleGen = await bridge.browseDirectory({ scanId: 1, generation: 99, dirToken: p1.data.token });
    if (staleGen.ok || staleGen.error?.code !== 'stale' || staleGen.error?.stale !== true) throw new Error('staleGen failed: ' + JSON.stringify(staleGen));

    const invalidZeroScan = await bridge.browseDirectory({ scanId: 0, generation: 1 });
    if (invalidZeroScan.ok || invalidZeroScan.error?.code !== 'stale' || invalidZeroScan.error?.stale !== true) throw new Error('invalidZeroScan failed');

    const invalidZeroGen = await bridge.browseDirectory({ scanId: 1, generation: 0 });
    if (invalidZeroGen.ok || invalidZeroGen.error?.code !== 'stale' || invalidZeroGen.error?.stale !== true) throw new Error('invalidZeroGen failed');

    window.__f2MockCtl.setForceMismatchedGen(true);
    const mismatchResp = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token });
    window.__f2MockCtl.setForceMismatchedGen(false);
    if (mismatchResp.ok || mismatchResp.error?.code !== 'stale' || mismatchResp.error?.stale !== true) {
      throw new Error('response generation mismatch must become stale: ' + JSON.stringify(mismatchResp));
    }

    window.__f2MockCtl.setForcedError({ code: 'volume_changed', message: '卷身份变化', stale: true, action: 'rescan' });
    const volErr = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token });
    if (volErr.ok || volErr.error?.code !== 'volume_changed' || volErr.error?.stale !== true) throw new Error('volErr failed');

    window.__f2MockCtl.setForcedError('old token stale');
    const rawStrErr = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: p1.data.token });
    if (rawStrErr.ok || rawStrErr.error?.code !== 'stale' || rawStrErr.error?.stale !== true) throw new Error('rawStrErr failed');

    const notFoundErr = await bridge.browseDirectory({ scanId: 1, generation: 1, dirToken: 'dt1.deleted_dir.sig' });
    if (notFoundErr.ok || notFoundErr.error?.code !== 'not_found' || notFoundErr.error?.stale !== true || notFoundErr.error?.action !== 'parent') {
      throw new Error('notFoundErr failed: ' + JSON.stringify(notFoundErr));
    }

    // 6) 浏览器降级态（无 __TAURI__）不抛散
    const savedTauri = window.__TAURI__;
    delete window.__TAURI__;
    const fallbackErr = await bridge.browseDirectory({ scanId: 1, generation: 1 });
    window.__TAURI__ = savedTauri;
    if (fallbackErr.ok || fallbackErr.mode !== 'browser-fallback' || fallbackErr.error?.code !== 'unsupported') {
      throw new Error('fallbackErr failed: ' + JSON.stringify(fallbackErr));
    }

    // 7) 切到 F3 文件页确认与上面直接调用 bridge 读到的根目录首屏一致
    const navRes = window.__dashao.navigatePage('files');
    for (let i = 0; i < 20; i++) window.__dashao.tickManual(0.02);
    await new Promise(resolve => requestAnimationFrame(resolve));
    const afterFiles = window.__dashao.getState();

    results.rootPage1Count = p1.data.items.length;
    results.rootPage2Count = p2.data.items.length;
    results.rootUniqueIds = idSet.size;
    results.level1Breadcrumbs = lv1.data.breadcrumbs.map((b) => b.name);
    results.level2Breadcrumbs = lv2.data.breadcrumbs.map((b) => b.name);
    results.queryTotalMatched = qp1.data.items.length + qp2.data.items.length;
    results.filesPageActive = afterFiles.activePage;
    results.filesPageTitle = document.querySelector('#files-page .files-title')?.innerText;
    results.filesFirstPage = [afterFiles.files.loadedCount, afterFiles.files.totalEntries, afterFiles.files.hasMore];
    if (afterFiles.files.currentToken !== p1.data.token) throw new Error('unexpected F3 root token');
    results.navChanged = navRes.changed;
    return results;
  })()`);

  const postIpcSlice = await evaluate(`window.__f2IpcLog.slice(${beforeBrowseIpcCount})`);
  const forbiddenWrites = postIpcSlice.filter((c) => c.cmd !== 'browse_directory');
  assert.equal(forbiddenWrites.length, 0, 'browse smoke triggered non-browse IPC: ' + JSON.stringify(forbiddenWrites));
  for (const call of postIpcSlice) {
    assert.equal('path' in call.args, false, 'browse_directory must never pass raw path argument');
  }
  assert.equal(report.rootPage1Count, 200);
  assert.equal(report.rootPage2Count, 120);
  assert.equal(report.rootUniqueIds, 320);
  assert.deepEqual(report.level1Breadcrumbs, ['C:\\', 'Projects']);
  assert.deepEqual(report.level2Breadcrumbs, ['C:\\', 'Projects', 'DeepSub']);
  assert.equal(report.queryTotalMatched, 40);
  assert.equal(report.filesPageActive, 'files');
  assert.equal(report.filesPageTitle, '文件浏览');
  assert.deepEqual(report.filesFirstPage, [200, 320, true]);
  assert.equal(exceptions.length, 0, 'unexpected page exceptions: ' + exceptions.join('; '));
  assert.equal(consoleErrors.length, 0, 'unexpected console errors: ' + consoleErrors.join('; '));

  const out = {
    mode: 'mock-ipc-cdp',
    passed: true,
    browseCalls: postIpcSlice.length,
    nonBrowseCallsDuringSmoke: forbiddenWrites.length,
    ...report,
    exceptions: exceptions.length,
    consoleErrors: consoleErrors.length,
  };
  writeFileSync(join(verifyDir, 'browse-directory-f2-smoke-report.json'), JSON.stringify(out, null, 2));
  console.log('PASS verify-browse-directory-f2', JSON.stringify(out));
} finally {
  try { ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  try { server.close(); } catch {}
  try { rmSync(profileDir, { recursive: true, force: true }); } catch {}
}
