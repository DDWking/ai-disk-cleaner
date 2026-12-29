// F3：离线 dist + 合成 Tauri IPC，通过真实入口、F2 bridge、DOM 和浏览器滚动事件验收。
// 运行方式与 F1 相同：node verify/verify-files-readonly.mjs（可选 CHROME_PATH）。
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir, cpus, release, platform, arch } from 'node:os';
import { join } from 'node:path';

const outDir = new URL('./files-detail-f4/', import.meta.url);
mkdirSync(outDir, { recursive: true });

const profile = mkdtempSync(join(tmpdir(), 'tauri-files-readonly-f3-'));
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
const pending = new Map(), errors = [], network = [];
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

function installMock() {
  const handlers = new Map(), ipcCalls = [];
  const emit = (event, payload) => (handlers.get(event) || []).forEach(fn => fn({ event, payload }));
  const drives = [{ key: 'C', letter: 'C:', root: 'C:\\', label: '测试盘', totalBytes: 2 ** 40, freeBytes: 2 ** 39, volumeSerial: '0011-2233' }];
  drives.push({ ...drives[0], key: 'D', letter: 'D:', root: 'D:\\', volumeSerial: '3344-5566' });
  const root = drives[0].root;
  let scanId = 0;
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
        if (cmd === 'start_scan') return { scanId: ++scanId, root };
        if (cmd === 'browse_directory') return browse(args);
        if (cmd === 'browse_detail') return detail(args);
        if (cmd === 'get_ai_config' && mock.published) return { saved: true, configured: true, provider: 'deepseek', hasApiKey: true, model: 'fixture' };
        if (cmd === 'ai_prepare' && mock.published) return {
          configured: true, model: 'fixture', scope: { scanId, generation: scanId + 10, total: 2 }, evidenceReady: true,
          publications: [{ publicationId: 'ledger', publishedAt: 1798300190, scopeTotal: 2,
            summary: { suggested: 0, review: 1, protected: 1, insufficient: 0, selected: 0 } }],
        };
        if (cmd === 'ai_items') return { items: [args.cursor ? card : { ...card, objectId: 'decoy', verdict: 'protected' }], nextCursor: args.cursor ? null : 'page-two' };
        return null;
      },
    },
  };

  const entry = (entryId, name, sizeBytes, dirToken = null, isLink = false) => ({
    entryId, name, sizeBytes, dirToken, isDir: !!dirToken, isLink,
    mtime: isLink ? null : 1735722000000, ext: dirToken ? null : name.split('.').at(-1),
  });
  const demo = [
    entry('b', 'B 项目', 48000000000, 'projects'), entry('a', 'A 备份', 41000000000, 'empty'),
    entry('iso', '工作镜像.iso', 38000000000), entry('zip', '离线包.zip', 27000000000),
    entry('doc', '说明.pdf', 24600000), entry('ln', '归档快捷方式', null, null, true),
  ];
  const tree = {
    root: demo,
    projects: [entry('sub', '资料', null, 'docs'), entry('inside', '目录内.txt', 0)],
    docs: [entry('deep', '记录.md', 300)], empty: [],
  };
  const many = Array.from({ length: 80 }, (_, i) => entry(`p${i}`, `项目-${i}`, 9000000 - i, 'projects'));
  const paths = { root: [root], projects: [root, 'B 项目'], docs: [root, 'B 项目', '资料'], empty: [root, 'A 备份'] };
  const card = { publicationId: 'ledger', objectId: 'object-77', verdict: 'review', displayName: '同名',
    displayPath: '本地展示名', source: 'ai', bucket: 'data', reason: '存在工作资料。', impact: '可能影响项目。',
    purpose: '个人项目', facts: ['有资料'], bytes: 25, allowedActions: ['locate', 'keep'] };
  const branch = [entry('left', '左侧', 40, 'left'), entry('right', '右侧', 45, 'right')];
  tree.left = [entry('exact', '同名', 25, 'nested')];
  tree.right = [entry('other', '同名', 25, 'empty')];
  tree.nested = [entry('child', '同名', 10, 'empty')];
  Object.assign(paths, { left: [root, '左侧'], right: [root, '右侧'], nested: [root, '左侧', '同名'] });
  async function detail({ dirToken, entryId, generation }) {
    const item = [...(tree[dirToken] || []), ...many, ...branch].find(v => v.entryId === entryId);
    if (!item) throw Error('missing fixture ' + entryId);
    const path = paths[dirToken].map(v => v.replace(/\\+$/, '')).join('\\').replace(/\\+$/, '') + '\\' + item.name;
    const response = { scanId, generation, snapshotVersion: 3, ...item, path, readonly: true,
      childCount: item.isDir ? 4 : null, stale: false, totalBytes: [10, 20, 30, 40, 100].reduce((a,b) => a+b),
      card: dirToken === 'left' && entryId === 'exact' && mock.published ? card : null };
    if (mock.delay) await new Promise(resolve => { mock.release = resolve; });
    if (mock.renamed) throw { code: 'stale', action: 'retry', stale: true, message: '已变化' };
    return { ...response, ...mock.patch };
  }
  const calls = [], pending = new Map();
  let fixture = 'demo', fail = null, activeCursors = 0, maxCursors = 0;
  const record = (n) => entry(`r${n}`, `样本-${String(n).padStart(6, '0')}.log`, 100000 - n, n < 2000 ? `d${n}` : null);
  async function browse(args) {
    const { dirToken, query, sort, cursor, limit } = args;
    const token = dirToken || 'root';
    calls.push({ ...args, time: performance.now() });
    if (fail && token === 'projects') throw { code: fail, message: `测试：${fail}`, stale: fail !== 'permission_denied', action: fail === 'volume_changed' ? 'rescan' : 'parent' };
    const offset = cursor ? Number(cursor.split(':').at(-1)) : 0;
    if (cursor) {
      maxCursors = Math.max(++activeCursors, maxCursors);
      await new Promise(resolve => setTimeout(resolve, 2));
      activeCursors--;
    }
    if (query === '离线' || query === '说明') await new Promise(resolve => pending.set(query, resolve));
    let items, totalEntries, matchedEntries;
    if (token === 'root' && fixture === 'large') {
      totalEntries = matchedEntries = 100000;
      items = Array.from({ length: Math.min(limit, totalEntries - offset) }, (_, i) => record(i + offset));
    } else {
      let all = tree[token];
      if (token === 'root' && fixture === 'detail') all = branch;
      if (token === 'root' && fixture === 'many') all = [...demo, ...many];
      if (token === 'root' && fixture === 'mixed') {
        all = Array.from({ length: 400 }, (_, i) => entry(`mixed${i}`, `混合-${i}.txt`, 400 - i, i === 200 ? 'projects' : null));
      }
      totalEntries = all.length;
      const matches = all.filter(x => x.name.toLowerCase().includes(query.toLowerCase()));
      matches.sort(sort === 'name_asc' ? (a, b) => a.name < b.name ? -1 : 1 : (a, b) => (b.sizeBytes ?? -1) - (a.sizeBytes ?? -1));
      matchedEntries = matches.length;
      items = matches.slice(offset, offset + limit);
    }
    const end = offset + items.length;
    const crumbs = paths[token].map((name, i) => ({ name, token: i === 0 ? 'root' : i === 1 && token === 'docs' ? 'projects' : i === 1 && token === 'nested' ? 'left' : token }));
    return {
      scanId: args.scanId, generation: args.scanId + 10, snapshotVersion: 3, token,
      breadcrumbs: crumbs, parentToken: crumbs.at(-2)?.token ?? null, query, sort, limit, items,
      ...(fixture === 'mixed' ? {} : { totalEntries, matchedEntries }),
      nextCursor: end < matchedEntries ? `c:${token}:${sort}:${query}:${end}` : null, hasMore: end < matchedEntries,
    };
  }
  window.mock = {
    calls, ipcCalls, pending, get maxCursors() { return maxCursors; },
    setFixture(value) { fixture = value; }, fail(value) { fail = value; },
    complete() {
      emit('scan-complete', { scanId, root, totalBytes: 2 ** 39, visited: 100, skipped: 0, sourceKind: 'Mft', indexedDirs: 24, categories: [], children: [] });
      emit('scan-enhanced', { scanId, root, generation: scanId + 10, status: 'ready', evidenceReady: true });
    },
  };
  window.$ = s => document.querySelector(s);
  window.$$ = s => [...document.querySelectorAll(s)];
  window.state = () => window.__dashao.getState().files;
  window.waitFor = async (predicate, timeout = 4000) => {
    const start = performance.now();
    while (!predicate()) {
      if (performance.now() - start > timeout) throw Error(`Timeout: ${predicate} ${JSON.stringify(state())}`);
      await new Promise(resolve => requestAnimationFrame(resolve));
    }
  };
  window.search = (text, enter = false) => {
    const input = $('#files-search-input');
    input.focus();
    input.value = text;
    input.dispatchEvent(new InputEvent('input', { bubbles: true, data: text }));
    if (enter) key('Enter');
  };
  window.key = (key, isComposing = false) => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, key, isComposing }));
  window.enter = id => row(id).dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  window.row = id => $(`[data-entry-id="${id}"]`);
  window.go = async page => {
    __dashao.navigatePage(page);
    await waitFor(() => __dashao.getState().activePage === page && !__dashao.getState().nav.transition.active);
  };
  window.fixture = async name => {
    mock.setFixture(name);
    $('#files-btn-refresh').click();
    await waitFor(() => !state().loading && !state().error);
  };
}

async function geometry() {
  const { PAGE: p, buildLayout } = await import('./js/demo/layout.js');
  const { computeState } = await import('./js/demo/state.js');
  const { DEMO_DEFAULT_VALUES: v } = await import('./js/flow.js');
  const ctx = document.createElement('canvas').getContext('2d');
  const t0 = v.initialHold + v.sweepDuration;
  const demo = computeState(t0 + 39.12, t0, buildLayout(ctx, 1280, 800, v.brandName), v).files;
  const { viewScale: sc, stageX, stageY } = __dashao.getState().stageMetrics;
  const bounds = selector => {
    const { left, right, top, bottom, width, height } = $(selector).getBoundingClientRect();
    if (left < 0 || right > innerWidth || top < 0 || bottom > innerHeight || !width || !height) throw Error(`clipped ${selector}`);
    return { x: (left - stageX) / sc, right: (right - stageX) / sc, y: (top - stageY) / sc, w: width / sc, h: height / sc, cx: ((left + right) / 2 - stageX) / sc };
  };
  const anchors = {};
  const compare = (key, actual, expected) => {
    anchors[key] = { expected, actual: +actual.toFixed(3), delta: +Math.abs(actual - expected).toFixed(3) };
  };
  const h = bounds('#files-table-head'), g = bounds('.files-group-row'), search = bounds('.files-search-box');
  compare('left', h.x, p.x0); compare('right', h.right, p.x1);
  compare('headerY', h.y, p.listY); compare('headerH', h.h, p.headH);
  compare('groupY', g.y, demo.groupY); compare('groupH', g.h, p.groupH);
  for (const k of ['x', 'y', 'w', 'h']) compare(`search.${k}`, search[k], p.search[k]);
  compare('sortX', bounds('.files-sort-group').x, p.chipsX);
  compare('icon', bounds('.files-cell-icon').cx, p.col.icon);
  compare('name', bounds('.files-cell-name').x, p.col.name);
  compare('size', bounds('.files-cell-size').right, p.col.size);
  compare('kind', bounds('.files-kind-badge').x, p.col.tag);
  compare('mtime', bounds('.files-cell-mtime').x, p.col.state);
  compare('action', bounds('.files-enter-btn').cx, p.col.act - 4);
  const rows = $$('.files-entry-row').sort((a, b) => a.dataset.rowIndex - b.dataset.rowIndex);
  if (rows.length !== 6 || demo.rows.length !== 6) throw Error('expected six rows');
  rows.forEach((el, i) => {
    const r = bounds(`[data-row-index="${el.dataset.rowIndex}"]`);
    compare(`row${i+1}.y`, r.y, demo.rows[i].y); compare(`row${i+1}.h`, r.h, p.rowH);
    if (el.getBoundingClientRect().bottom > $('#files-list-viewport').getBoundingClientRect().bottom + .1) throw Error('row outside viewport');
    for (const cell of el.children) {
      if (cell.scrollWidth > cell.clientWidth + 1 && !cell.matches('.files-cell-act')) throw Error(`clipped column ${cell.className}`);
    }
  });
  return { sc, anchors, maxDelta: Math.max(...Object.values(anchors).map(x => x.delta)) };
}

async function stress() {
  await fixture('large');
  const viewport = $('#files-list-viewport'), canvas = $('#files-list-canvas');
  const start = mock.calls.length - 1;
  // 只靠滚动触发后续游标，不直接调用控制器或把十万项一次灌入 DOM。
  const loadStart = performance.now();
  while (state().hasMore) {
    const count = state().loadedCount;
    viewport.scrollTop = viewport.scrollHeight;
    await waitFor(() => state().loadedCount > count);
  }
  const pages = mock.calls.slice(start);
  if (pages.length !== 500 || pages.some((p, i) => p.limit !== 200 || p.query || p.sort !== 'size_desc' ||
    (i ? p.cursor !== `c:root:size_desc::${i*200}` || p.dirToken !== 'root' : p.cursor !== null))) throw Error('cursor sequence');
  const loadMs = Math.round(performance.now() - loadStart);
  viewport.scrollTop = viewport.scrollHeight;
  await waitFor(() => row('r99999'));
  if (state().loadedCount !== 100000 || viewport.scrollHeight !== 6600036) throw Error('incomplete data');
  row('r99999').click();
  viewport.scrollTop = 0;
  await waitFor(() => row('r0'));
  if (!PerformanceObserver.supportedEntryTypes.includes('longtask')) throw Error('Long Tasks API unavailable');
  const events = [];
  const observer = new PerformanceObserver(list => events.push(...list.getEntries()));
  observer.observe({ type: 'longtask' });
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const max = viewport.scrollHeight - viewport.clientHeight;
  const begin = await frame();
  let now = begin, frames = 0, peak = 0, maxVisible = 0, maxBefore = 0, maxAfter = 0;
  const rowIndex = y => y < 2000*66 ? Math.floor(y/66) : y < 2000*66+36 ? 2000 : 1 + Math.floor((y-36)/66);
  do {
    viewport.scrollTop = Math.min(1, (now - begin) / 5000) * max;
    now = await frame();
    const first = rowIndex(viewport.scrollTop), last = rowIndex(viewport.scrollTop + viewport.clientHeight - 1);
    const nodes = [...canvas.children];
    const indices = nodes.map(n => Number(n.dataset.rowIndex));
    const before = first - Math.min(...indices), after = Math.max(...indices) - last;
    if (before < 0 || after < 0 || before > 12 || after > 12 || nodes.length !== last - first + 1 + before + after || new Set(indices).size !== nodes.length) {
      throw Error(`bad window: ${JSON.stringify({ first, last, before, after, indices })}`);
    }
    for (const i of indices) {
      if (i !== 2000 && !row(`r${i > 2000 ? i-1 : i}`)) throw Error(`wrong row ${i}`);
    }
    frames++; peak = Math.max(peak, nodes.length); maxVisible = Math.max(maxVisible, last-first+1);
    maxBefore = Math.max(maxBefore, before); maxAfter = Math.max(maxAfter, after);
  } while (viewport.scrollTop < max);
  await frame(); await frame();
  events.push(...observer.takeRecords());
  observer.disconnect();
  const longTasks = events.filter(e => e.duration > 50 && e.startTime < now && e.startTime + e.duration > begin).map(e => e.duration);
  return { pages: pages.length, entries: state().loadedCount, maxCursors: mock.maxCursors, loadMs,
    elapsedMs: Math.round(now-begin), frames, peak, maxVisible, maxBefore, maxAfter, longTasks };
}

async function verifyDetail() {
  const motion = await invoke(async () => {
    const { PAGE } = await import('./js/demo/layout.js');
    await fixture('many');
    const vp = $('#files-list-viewport'), drawer = $('.files-detail');
    vp.scrollTop = 1716;
    await waitFor(() => row('p26'));
    const top = vp.scrollTop;
    row('p26').querySelector('button').click();
    const initial = document.activeElement.className;
    const anim = drawer.getAnimations()[0];
    await anim.ready;
    const start = anim.startTime;
    vp.scrollTop = 0;
    key('Tab');
    const trapped = document.activeElement === $('.files-detail-close');
    await anim.finished;
    const elapsed = document.timeline.currentTime - start;
    const rect = drawer.getBoundingClientRect();
    const actual = [rect.x, rect.y, rect.width, rect.height];
    const expected = ['x', 'y', 'w', 'h'].map(k => PAGE.drawer[k]);
    const frozen = vp.scrollTop;
    const noAI = !drawer.querySelector('.files-detail-ai, .files-kind-badge');
    key('Escape');
    const restored = [drawer.hidden, document.activeElement.dataset.entryId, vp.scrollTop, __dashao.getState().activePage];
    key('Escape');
    await waitFor(() => !__dashao.getState().nav.transition.active);
    return { initial, trapped, elapsed, duration: anim.effect.getTiming().duration, expected, actual,
      delta: actual.map((x,i) => x-expected[i]), top, frozen, noAI, restored, second: __dashao.getState().activePage };
  });
  assert.equal(motion.duration, 500); assert.ok(Math.abs(motion.elapsed - 500) <= 1000/60 + .1, JSON.stringify(motion));
  assert.ok(motion.delta.every(n => Math.abs(n) < 1));
  assert.deepEqual([motion.initial, motion.trapped, motion.noAI, motion.top, motion.frozen, motion.second],
    ['files-detail-close', true, true, 1716, 1716, 'overview']);
  assert.deepEqual(motion.restored, [true, 'p26', 1716, 'files']);
  pass('drawer vs Demo, frozen viewport and two Esc', motion);
  const changed = await invoke(async () => {
    await go('files'); await fixture('demo');
    mock.patch = { stale: true, sizeBytes: 175, mtime: 1735723000000 };
    row('iso').focus(); key('Enter');
    await waitFor(() => $('.files-detail-change'));
    const newer = $('.files-detail').innerText;
    $('.files-detail-close').click();
    const restored = document.activeElement.dataset.entryId;
    mock.patch = {}; mock.renamed = true; key(' ');
    await waitFor(() => $('.files-detail-change'));
    const renamed = $('.files-detail').innerText;
    const before = mock.calls.length;
    $('.files-detail-change button').click();
    mock.renamed = false;
    await waitFor(() => !state().loading);
    const refresh = mock.calls.length - before;
    row('ln').querySelector('button').click();
    await waitFor(() => $('.files-detail-path'));
    const link = $('.files-detail').innerText;
    key('Escape');
    return { newer, restored, renamed, refresh, link };
  });
  assert.match(changed.newer, /已变化，刷新/); assert.match(changed.newer, /175 B/);
  assert.doesNotMatch(changed.newer, /占当前盘/); assert.doesNotMatch(changed.renamed, /GB/);
  assert.match(changed.renamed, /已变化，刷新/); assert.match(changed.link, /未跟随/);
  assert.equal(changed.refresh, 1); assert.equal(changed.restored, 'iso');
  pass('stale, rename, refresh, link and focus', changed);
}

async function verifyPublished() {
  await invoke(async () => {
    await go('overview'); mock.published = true;
    await __dashao.hydrateConfig();
    await waitFor(() => __dashao.getState().analysis.publicationId === 'ledger');
    await go('files'); await fixture('detail');
    enter('right'); await waitFor(() => row('other'));
  });
  const evidence = await invoke(async () => {
    const open = async id => {
      row(id).focus(); key('Enter');
      await waitFor(() => $('.files-detail-path'));
      const result = [$('.files-detail-name').innerText, !!$('.files-detail-ai'), $('.files-detail-share')?.innerText || null];
      key('Escape');
      return result;
    };
    const other = await open('other');
    $('#files-btn-up').click(); enter('left'); await waitFor(() => row('exact'));
    const exact = await open('exact');
    enter('exact'); await waitFor(() => row('child'));
    const child = await open('child');
    $('#files-btn-up').click();
    const invalid = [];
    for (const patch of [{ incomplete:true }, { truncated:true }, { totalBytes:null }, { totalBytes:0 }, { totalBytes:24 }, { sizeBytes:null }]) {
      mock.patch = patch; invalid.push((await open('exact'))[2]);
    }
    mock.patch = {};
    row('exact').querySelector('button').click();
    await waitFor(() => $('.files-detail-ai'));
    key('Tab'); const forward = document.activeElement.innerText;
    key('Tab'); const wrap = document.activeElement.className;
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey:true, bubbles:true, cancelable:true }));
    const back = document.activeElement.innerText;
    await $('.files-detail').getAnimations()[0]?.finished;
    return { other, exact, child, invalid, forward, wrap, back, text: $('.files-detail').innerText };
  });
  assert.deepEqual([evidence.other[0],evidence.exact[0],evidence.child[0]], ['同名','同名','同名']);
  assert.deepEqual([evidence.other[1],evidence.exact[1],evidence.child[1]], [false,true,false]);
  assert.equal(evidence.exact[2], '占当前盘总量 12.5%'); assert.ok(evidence.invalid.every(v => v === null));
  assert.deepEqual([evidence.forward, evidence.wrap, evidence.back], ['打开卡片','files-detail-close','打开卡片']);
  assert.match(evidence.text, /待核对/); assert.match(evidence.text, /工作资料/); assert.match(evidence.text, /可能影响项目/);
  assert.doesNotMatch(evidence.text, /加入清理|释放|追问|清单/);
  pass('exact path / complete denominator / focus loop', evidence);
  await shot('desktop');
  await viewport(720,450);
  const compact = await invoke(() => {
    const rect = $('.files-detail').getBoundingClientRect();
    const fields = $$('.files-detail :is(h2, .files-detail-path, dt, dd, .files-detail-share, .files-detail-close, .files-detail-ai button)');
    return { rect: [rect.x,rect.y,rect.width,rect.height], count: fields.length, clipped: fields.filter(el => {
      const r = el.getBoundingClientRect();
      return r.x < rect.x || r.right > rect.right || r.top < rect.top || r.bottom > rect.bottom || r.bottom > innerHeight || el.scrollWidth > el.clientWidth+1;
    }).map(e => e.textContent) };
  });
  assert.ok(compact.rect[2] > 650 && compact.count >= 14); assert.deepEqual(compact.clipped, []);
  pass('720x450', compact); await shot('compact');
  await viewport(1280,800);
  const opened = await invoke(async () => {
    $('.files-detail-ai button').click();
    await waitFor(() => !__dashao.getState().nav.transition.active && $('.ai-row[aria-current="true"]'));
    return [__dashao.getState().activePage, __dashao.getState().analysis.phase, $('.ai-row[aria-current="true"]').dataset.objectId];
  });
  assert.deepEqual(opened, ['overview','cards','object-77']); pass('P4 exact card on second page', opened);
  const closed = await invoke(async () => {
    await go('files');
    row('exact').querySelector('button').click();
    await waitFor(() => $('.files-detail-path'));
    $('#files-btn-up').click();
    const capture = () => [$('.files-detail').hidden, $('.files-detail-notice').innerText];
    const directory = capture();
    row('left').querySelector('button').click();
    await __dashao.startScan();
    const rescan = capture();
    mock.complete();
    await waitFor(() => row('left') && !state().loading);
    mock.delay = true;
    row('left').querySelector('button').click();
    await waitFor(() => mock.release);
    const switched = await __dashao.switchDrive(1);
    mock.release();
    await new Promise(resolve => requestAnimationFrame(resolve));
    return { directory, rescan, switched, disk: capture(), late: !!$('.files-detail-path') };
  });
  assert.ok(closed.directory[0] && closed.rescan[0] && closed.switched === true && closed.disk[0] && !closed.late);
  assert.match(closed.directory[1], /切换目录/); assert.match(closed.rescan[1], /重新扫描/); assert.match(closed.disk[1], /切换磁盘/);
  pass('invalidations and late packet', closed);
}

const report = {
  env: { os: `${platform()} ${release()} ${arch()}`, cpu: cpus()[0].model.trim(), logicalCpus: cpus().length, node: process.version },
  fixture: 'synthetic Tauri IPC, dist, Chrome headless, DPR 1', checks: [], geometry: {},
};
const pass = (name, value) => {
  report.checks.push({ name, value });
  console.log('PASS', name, JSON.stringify(value));
};
const invoke = fn => run(`(${fn})()`);
try {
  const { targetInfos } = await send('Target.getTargets');
  const page = targetInfos.find(t => t.type === 'page');
  ({ sessionId } = await send('Target.attachToTarget', { targetId: page.targetId, flatten: true }));
  report.env.browser = (await send('Browser.getVersion')).product;
  console.log(report.env);
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Network.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${installMock})()` });
  await viewport(1280, 800);
  const load = new Promise(r => { loaded = r; });
  await send('Page.navigate', { url: new URL('../dist/index.html?noscan=1', import.meta.url).href });
  await load;
  const guide = await invoke(async () => {
    await __dashao.ready;
    await go('files');
    const mode = state().viewMode, text = $('#files-page').innerText;
    $('#files-guide-overview-btn').click();
    await waitFor(() => !__dashao.getState().nav.transition.active);
    return { mode, page: __dashao.getState().activePage, reads: mock.calls.length,
      scans: mock.ipcCalls.filter(c => c.cmd === 'start_scan').length, guide: text.includes('先回空间概览') };
  });
  assert.deepEqual(guide, { mode: 'no_scan', page: 'overview', reads: 0, scans: 0, guide: true });
  pass('no-scan', guide);
  const initial = await invoke(async () => {
    await __dashao.startScan();
    mock.complete();
    await go('files');
    await waitFor(() => state().loadedCount === 6);
    return { calls: mock.calls.length, scan: mock.calls[0].scanId, generation: mock.calls[0].generation,
      token: mock.calls[0].dirToken, checkboxes: $$('#files-page input[type=checkbox], #files-page [role=checkbox]').length,
      rows: $$('.files-entry-row').map(el => el.dataset.entryId), link: row('ln').innerText, date: row('ln').querySelector('.files-cell-mtime').innerText,
      icon: row('iso').querySelector('.files-cell-icon').dataset.iconKey, mtime: row('iso').querySelector('.files-cell-mtime').innerText };
  });
  assert.equal(initial.calls, 1); assert.equal(initial.token, null); assert.equal(initial.scan, 1); assert.equal(initial.generation, 11);
  assert.equal(initial.checkboxes, 0); assert.equal(initial.date, ''); assert.match(initial.mtime, /^2025-/);
  assert.match(initial.link, /大小未知/); assert.match(initial.link, /符号链接/); assert.equal(initial.icon, 'layers');
  assert.deepEqual(initial.rows, ['b', 'a', 'iso', 'zip', 'doc', 'ln']);
  pass('read-only root', initial);
  for (const [w, h] of [[1280, 800], [720, 450], [720, 900], [1360, 620], [960, 600]]) {
    await viewport(w, h);
    const size = `${w}x${h}`;
    const result = report.geometry[size] = await invoke(geometry);
    if (w === 1280) console.table(result.anchors);
    assert.ok(result.maxDelta <= 4, `${size} ${JSON.stringify(result.anchors)}`);
    if (w === 1280 || h === 450) await shot(`six-${size}`);
    pass(`geometry ${size}`, { maxDelta: result.maxDelta, count: Object.keys(result.anchors).length });
  }
  await viewport(1280, 800);
  const keyboard = await invoke(async () => {
    const first = row('b');
    first.focus(); key('ArrowDown');
    const next = document.activeElement.dataset.entryId;
    key('ArrowUp');
    const prev = document.activeElement.dataset.entryId;
    key('ArrowRight');
    await waitFor(() => row('sub'));
    const sub = document.activeElement.dataset.entryId;
    const dirSize = row('sub').querySelector('.files-size-num').textContent;
    const zero = row('inside').querySelector('.files-size-num').textContent;
    row('sub').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await waitFor(() => row('deep'));
    const crumbs = $$('.files-crumb').map(x => x.innerText);
    $('[data-crumb-index="1"]').click();
    const level = state().currentToken;
    $('#files-btn-up').click();
    const root = state().currentToken;
    enter('a');
    await waitFor(() => !state().loading);
    const empty = $('#files-state-empty').innerText;
    $('#files-btn-up').click();
    const count = mock.calls.length;
    row('ln').focus(); key('ArrowRight');
    return { next, prev, sub, dirSize, zero, crumbs, level, root, empty, linkCalls: mock.calls.length - count };
  });
  assert.deepEqual(keyboard.crumbs, ['C:\\', 'B 项目', '资料']);
  assert.deepEqual([keyboard.next, keyboard.prev, keyboard.sub, keyboard.dirSize, keyboard.zero, keyboard.level, keyboard.root, keyboard.linkCalls],
    ['a', 'b', 'sub', '大小未知', '0', 'projects', 'root', 0]);
  assert.match(keyboard.empty, /当前目录为空/);
  pass('keys, double click, arrow, crumbs, up, empty, blocked link', keyboard);
  const recovery = await invoke(async () => {
    const results = [];
    for (const code of ['permission_denied', 'stale', 'volume_changed']) {
      mock.fail(code);
      enter('b');
      await waitFor(() => !$('#files-error-banner').hidden);
      const title = $('#files-error-title').innerText;
      $('[data-action="error-retry"]').click();
      await waitFor(() => !$('#files-error-banner').hidden);
      const error = state().error.code;
      $('[data-action="error-parent"]').click();
      results.push([error, title, state().currentToken, $('#files-error-banner').hidden]);
    }
    mock.fail(null);
    return results;
  });
  assert.deepEqual(recovery, [ ['permission_denied', '无权限访问该目录', 'root', true], ['stale', '目录快照已过期', 'root', true], ['volume_changed', '磁盘卷已变化或离线', 'root', true] ]);
  pass('retry and parent from errors', recovery);
  const sorting = await invoke(async () => {
    const sorted = [];
    for (const key of ['name', 'size']) {
      $(`#files-sort-${key}`).click();
      await waitFor(() => !state().loading);
      const args = mock.calls.at(-1);
      sorted.push([args.sort, args.cursor, args.dirToken, state().scrollTop, $('[data-row-index="0"]').dataset.entryId]);
    }
    return sorted;
  });
  assert.deepEqual(sorting, [['name_asc', null, 'root', 0, 'a'], ['size_desc', null, 'root', 0, 'b']]);
  pass('backend sort', sorting);
  const match = await invoke(async () => {
    await fixture('many');
    const viewport = $('#files-list-viewport');
    viewport.scrollTop = 1716;
    await waitFor(() => row('p24'));
    const count = mock.calls.length, input = $('#files-search-input');
    input.focus();
    input.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
    search('镜'); key('Enter'); key('Enter', true);
    await new Promise(resolve => setTimeout(resolve, 300));
    const imeCalls = mock.calls.length - count, imeDepth = state().stackDepth;
    input.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true }));
    const t = performance.now();
    search('镜像');
    await waitFor(() => row('iso') && state().loadedCount === 1);
    const call = mock.calls.at(-1);
    const result = { imeCalls, imeDepth, query: call.query, token: call.dirToken, debounce: Math.round(call.time - t), calls: mock.calls.length - count,
      names: $$('.files-cell-name').map(el => el.innerText) };
    $('#files-search-clear').click();
    result.restored = [state().loadedCount, viewport.scrollTop, !!row('p24')];
    search('项目', true);
    await waitFor(() => state().loadedCount === 81);
    viewport.scrollTop = 990;
    await waitFor(() => row('p14'));
    enter('p14');
    await waitFor(() => row('sub'));
    enter('sub');
    await waitFor(() => row('deep'));
    $('[data-crumb-index="0"]').click();
    result.ancestor = [input.value, state().query, viewport.scrollTop, state().loadedCount];
    $('#files-search-clear').click();
    result.unfilteredTop = viewport.scrollTop;
    return result;
  });
  assert.deepEqual([match.imeCalls, match.imeDepth, match.query, match.token, match.calls], [0, 1, '镜像', 'root', 1]);
  assert.ok(match.debounce >= 225 && match.debounce < 500);
  assert.deepEqual(match.names, ['工作镜像.iso']); assert.deepEqual(match.restored, [86, 1716, true]);
  assert.deepEqual(match.ancestor, ['项目', '项目', 990, 81]); assert.equal(match.unfilteredTop, 1716);
  pass('IME, debounce, search, clear, ancestor scroll', match);
  const race = await invoke(async () => {
    const before = state().staleResponsesDropped, wrong = [];
    search('离线', true); await waitFor(() => mock.pending.has('离线'));
    search('说明', true); await waitFor(() => mock.pending.has('说明'));
    search('镜像', true); await waitFor(() => state().loadedCount === 1 && row('iso'));
    const observer = new MutationObserver(() => {
      if (!row('iso') || $$('.files-entry-row').length !== 1 || state().query !== '镜像') wrong.push(state().query);
    });
    observer.observe($('#files-list-canvas'), { childList: true, subtree: true });
    for (const [i, q] of ['说明', '离线'].entries()) {
      mock.pending.get(q)();
      await waitFor(() => state().staleResponsesDropped === before+i+1);
      if (!row('iso')) wrong.push(q);
    }
    observer.disconnect();
    $('#files-search-clear').click();
    return { dropped: state().staleResponsesDropped - before, wrong, restored: state().scrollTop };
  });
  assert.deepEqual(race, { dropped: 2, wrong: [], restored: 1716 });
  pass('out-of-order search', race);
  const mixed = await invoke(async () => {
    await fixture('mixed');
    const stats = state().resultStatsText, vp = $('#files-list-viewport');
    vp.scrollTop = 11550;
    await waitFor(() => row('mixed188'));
    row('mixed188').focus({ preventScroll: true });
    vp.scrollTop = 12408;
    await waitFor(() => state().loadedCount === 400);
    const focus = document.activeElement.dataset.entryId;
    const offset = row('mixed188').getBoundingClientRect().top - vp.getBoundingClientRect().top;
    vp.scrollTop = 0;
    await waitFor(() => row('mixed200'));
    return { stats, focus, offset, folder: $('[data-row-index="0"]').dataset.entryId, firstFile: $('[data-row-index="2"]').dataset.entryId };
  });
  assert.deepEqual(mixed, { stats: '已加载 200 项 · 还有更多', focus: 'mixed188', offset: 0, folder: 'mixed200', firstFile: 'mixed0' });
  pass('unknown count and late folder insertion', mixed);
  const focus = await invoke(async () => {
    $('#files-search-input').focus(); key('Escape');
    await waitFor(() => !__dashao.getState().nav.transition.active);
    return [__dashao.getState().activePage, document.activeElement.id];
  });
  assert.deepEqual(focus, ['overview', 'nav-tab-overview']); pass('Esc focus', focus);
  await run("go('files')");
  await verifyDetail();
  const perf = await invoke(stress);
  console.log('stress', perf);
  assert.equal(perf.maxCursors, 1); assert.ok(perf.elapsedMs >= 5000 && perf.frames > 60);
  assert.ok(perf.peak <= perf.maxVisible + 24); assert.deepEqual(perf.longTasks, []);
  pass('100k / 5s', perf);
  assert.deepEqual(await run("mock.ipcCalls.filter(c => c.cmd === 'start_scan' || c.cmd === 'stop_scan' || c.cmd.startsWith('ai_')).map(c => c.cmd)"), ['start_scan']);
  await verifyPublished();
  const audit = await run(`({
    reads: mock.ipcCalls.filter(x => x.cmd === 'browse_detail').length,
    malformed: mock.ipcCalls.filter(x => x.cmd === 'browse_detail' && Object.keys(x.args).sort().join() !== 'dirToken,entryId,generation').length,
    prohibited: mock.ipcCalls.filter(x => /ai_ask|ai_plan|ai_start|ai_reidentify|local.?stash/i.test(x.cmd)).length,
    pages: mock.ipcCalls.filter(x => x.cmd === 'ai_items').length,
  })`);
  assert.deepEqual([audit.malformed, audit.prohibited, audit.pages], [0, 0, 2]);
  pass('detail IPC audit', audit);
  assert.deepEqual(network, []); assert.deepEqual(errors, []);
  writeFileSync(new URL('measurements.json', outDir), JSON.stringify(report, null, 2) + '\n');
  console.log(`ALL ${report.checks.length} CHECKS PASSED (verify-files-readonly.mjs)`);
} finally {
  chrome.kill();
  await once(chrome, 'exit').catch(() => {});
  rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
}
