// 真实端 F3 只读文件浏览页控制器：
// - 接线：activePage=files 时通过 bridge.browseDirectory 拉取当前盘当前目录（根 token 由空 token 首调取得），
//   严格只读：无勾选框、无加入清理、无还原/删除、无全盘搜索、无全树预取、不在文件页自动 start_scan；
// - Token 栈：每级记录 token / name / query / inputQuery / scrollTop / unfilteredScrollTop / selectedEntryId / 已加载项缓存，
//   点面包屑任意一级或「上一级」回该级并保留其滚动与搜索词状态；
// - 虚拟列表（平表）：对齐 Demo 文件页几何常量（x=56..1224、搜索 452×42 @ y=214、表头 y=274 h=34、行高 66、组头 36），
//   分组呈现（文件夹组在前、文件组在后，组内保持后端排序），仅挂载可见行 + 上下各 12 行，DOM 复用，滚动接近末尾串行翻页，
//   乱序响应按请求序号丢弃；
// - 搜索与排序：250ms 防抖后端 query 搜索（清空恢复整目录与已加载滚动）、IME 组合期不触发回车导航、排序切换「大小/名称」回栈顶重拉；
// - 键盘与焦点：列表行 roving tabindex（↑/↓/Home/End/PageUp/PageDown/Enter）、搜索框内导航键不误触页面快捷键、Esc 回概览并恢复焦点。

import { verdicts } from './aiPanel.js';
import { BROWSE_SORT, browseDirectory, browseDetail } from './bridge.js';
import { PAGE } from './demo/layout.js';
import { fmtInt, normRoot } from './flow.js';

export const FILES_GEOMETRY = Object.freeze({
  stageW: 1280,
  stageH: 800,
  x0: PAGE.x0, // 56
  x1: PAGE.x1, // 1224
  contentW: PAGE.x1 - PAGE.x0, // 1168
  titleY: PAGE.titleY, // 150
  subY: PAGE.subY, // 180
  search: Object.freeze({ ...PAGE.search }), // { x: 56, y: 214, w: 452, h: 42 }
  chipsX: PAGE.chipsX, // 528
  listY: PAGE.listY, // 274
  headH: PAGE.headH, // 34
  rowH: PAGE.rowH, // 66
  groupH: PAGE.groupH, // 36
  overscan: 12,
  prefetchRows: 12,
  pageLimit: 200,
  searchDebounceMs: 250,
  col: Object.freeze({
    iconCenter: PAGE.col.icon,
    name: PAGE.col.name,
    sizeRight: PAGE.col.size, // 716
    kind: PAGE.col.tag, // 746
    mtime: PAGE.col.state, // 930
    actionRight: PAGE.col.act, // 1200
  }),
});

const KIB = 1024;
const MIB = 1024 * 1024;
const GIB = 1024 * 1024 * 1024;
const TIB = 1024 * 1024 * 1024 * 1024;

const EXT_GROUPS = Object.freeze({
  image: new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg', 'ico', 'heic', 'heif', 'raw', 'psd', 'tif', 'tiff', 'avif']),
  video: new Set(['mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'm4v', 'ts', 'rmvb', 'mpeg', 'mpg']),
  audio: new Set(['mp3', 'wav', 'flac', 'aac', 'ogg', 'm4a', 'wma', 'opus', 'mid']),
  diskImage: new Set(['iso', 'vhdx', 'vhd', 'img', 'dmg', 'vmdk', 'qcow2', 'wim', 'esd']),
  archive: new Set(['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz', 'zst', 'cab', 'tgz']),
  installer: new Set(['msi', 'msix', 'appx', 'msu']),
  app: new Set(['exe', 'dll', 'sys', 'bat', 'cmd', 'ps1', 'com', 'scr']),
  doc: new Set(['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'md', 'csv', 'rtf', 'odt', 'ods', 'epub']),
  log: new Set(['log', 'tmp', 'temp', 'bak', 'dmp', 'cache', 'old']),
  code: new Set(['js', 'mjs', 'cjs', 'ts', 'tsx', 'jsx', 'rs', 'py', 'go', 'java', 'c', 'cpp', 'cc', 'h', 'hpp', 'cs', 'json', 'toml', 'yaml', 'yml', 'xml', 'html', 'css', 'scss', 'sql', 'ini', 'cfg', 'sh']),
});

function classifyEntry(entry) {
  if (entry.isLink) {
    return {
      icon: entry.isDir ? 'link-folder' : 'link-file',
      badge: entry.isDir ? '目录链接' : '符号链接',
      tone: 'link',
    };
  }
  if (entry.isDir) {
    return { icon: 'folder', badge: '文件夹', tone: 'folder' };
  }
  const ext = entry.ext ? String(entry.ext).toLowerCase() : '';
  if (EXT_GROUPS.diskImage.has(ext)) return { icon: 'layers', badge: '磁盘镜像', tone: 'image-disk' };
  if (EXT_GROUPS.archive.has(ext)) return { icon: 'archive', badge: '压缩包', tone: 'archive' };
  if (EXT_GROUPS.image.has(ext)) return { icon: 'image', badge: '图片', tone: 'media' };
  if (EXT_GROUPS.video.has(ext)) return { icon: 'video', badge: '视频', tone: 'media' };
  if (EXT_GROUPS.audio.has(ext)) return { icon: 'audio', badge: '音频', tone: 'media' };
  if (EXT_GROUPS.installer.has(ext)) return { icon: 'package', badge: '安装包', tone: 'app' };
  if (EXT_GROUPS.app.has(ext)) return { icon: 'app', badge: '程序文件', tone: 'app' };
  if (EXT_GROUPS.doc.has(ext)) return { icon: 'doc', badge: '文档', tone: 'doc' };
  if (EXT_GROUPS.log.has(ext)) return { icon: 'log', badge: ext === 'log' ? '日志' : '临时文件', tone: 'log' };
  if (EXT_GROUPS.code.has(ext)) return { icon: 'code', badge: '代码/配置', tone: 'doc' };
  if (ext) return { icon: 'file', badge: `${ext.slice(0, 8).toUpperCase()} 文件`, tone: 'file' };
  return { icon: 'file', badge: '文件', tone: 'file' };
}

const SVG_ICONS = Object.freeze({
  folder:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7.2A2.2 2.2 0 0 1 5.2 5h4.1l2 2.2h7.5A2.2 2.2 0 0 1 21 9.4v8.4A2.2 2.2 0 0 1 18.8 20H5.2A2.2 2.2 0 0 1 3 17.8V7.2Z"/></svg>',
  'link-folder':
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7.2A2.2 2.2 0 0 1 5.2 5h4.1l2 2.2h7.5A2.2 2.2 0 0 1 21 9.4v2.8"/><path d="M3 7.2v10.6A2.2 2.2 0 0 0 5.2 20h6.2"/><path d="M14.2 17.8 18.5 13.5m0 0h-3.2m3.2 0v3.2"/></svg>',
  'link-file':
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h4.5"/><path d="M14 3v5h5"/><path d="M19 8v4"/><path d="M14.2 18.2 18.5 13.9m0 0h-3.2m3.2 0v3.2"/></svg>',
  layers:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 3 9 4.8-9 4.8-9-4.8L12 3Z"/><path d="m3 12.6 9 4.8 9-4.8"/><path d="m3 17.2 9 4.8 9-4.8"/></svg>',
  archive:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="4.5" width="17" height="15" rx="2.4"/><path d="M3.5 9.5h17"/><path d="M10 13.5h4"/></svg>',
  image:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="4.5" width="17" height="15" rx="2.4"/><circle cx="9" cy="10" r="1.5"/><path d="m20.5 15.8-4.8-4.6-6.2 6.2"/><path d="m11.5 15.4-2.4-2.3-4.6 4.4"/></svg>',
  video:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="5" width="17" height="14" rx="2.4"/><path d="m10.2 9.4 5 2.6-5 2.6V9.4Z"/></svg>',
  audio:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 17.5V7l10-2v10.5"/><circle cx="6.8" cy="17.5" r="2.2"/><circle cx="16.8" cy="15.5" r="2.2"/></svg>',
  package:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 3 8 4.5v9L12 21l-8-4.5v-9L12 3Z"/><path d="M12 12 4 7.5"/><path d="m12 12 8-4.5"/><path d="M12 12v9"/></svg>',
  app:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="4.5" width="17" height="15" rx="2.4"/><path d="M3.5 9h17"/><path d="M7.2 6.8h.01M10 6.8h.01"/></svg>',
  doc:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5L14 3.5Z"/><path d="M14 3.5v5h5"/><path d="M8.5 13h7M8.5 16.5h5"/></svg>',
  log:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.8V12l3 2"/></svg>',
  code:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m8.5 8-4 4 4 4"/><path d="m15.5 8 4 4-4 4"/><path d="m13.5 5.5-3 13"/></svg>',
  file:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5L14 3.5Z"/><path d="M14 3.5v5h5"/></svg>',
  chevron:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 3.5 4.5 4.5L6 12.5"/></svg>',
  search:
    '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="9" r="5.6"/><path d="m13.4 13.4 3.4 3.4"/></svg>',
  clear:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="m4.5 4.5 7 7m0-7-7 7"/></svg>',
  up:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 12.5V3.8"/><path d="m4.2 7.4 3.8-3.8 3.8 3.8"/></svg>',
  refresh:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.35-3.42"/><path d="M13 3.3v2.7h-2.7"/></svg>',
  warn:
    '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="10" cy="10" r="7.5"/><path d="M10 6.5v4.3"/><circle cx="10" cy="13.8" r="0.8" fill="currentColor" stroke="none"/></svg>',
});

/** 严格按字节格式化：null 或 undefined 一律返回「大小未知」，绝不用 0 冒充。 */
export function formatEntrySize(sizeBytes, isLink = false) {
  if (isLink || sizeBytes === null || sizeBytes === undefined) {
    return { unknown: true, num: '大小未知', unit: '' };
  }
  const b = Number(sizeBytes);
  if (!Number.isFinite(b) || b < 0) {
    return { unknown: true, num: '大小未知', unit: '' };
  }
  if (b === 0) return { unknown: false, num: '0', unit: 'B' };
  if (b < KIB) return { unknown: false, num: String(Math.trunc(b)), unit: 'B' };
  if (b < MIB) return { unknown: false, num: (b / KIB).toFixed(1), unit: 'KB' };
  if (b < GIB) return { unknown: false, num: (b / MIB).toFixed(1), unit: 'MB' };
  if (b < TIB) return { unknown: false, num: (b / GIB).toFixed(1), unit: 'GB' };
  return { unknown: false, num: (b / TIB).toFixed(2), unit: 'TB' };
}

/** 仅在 mtime 存在且为合法非负毫秒戳时格式化；否则返回空串。 */
export function formatEntryMtime(mtimeMs) {
  if (mtimeMs === null || mtimeMs === undefined) return '';
  const n = Number(mtimeMs);
  if (!Number.isFinite(n) || n < 0) return '';
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) return '';
  const pad2 = (v) => String(v).padStart(2, '0');
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function makeStackFrame({ name, token = null, parentToken = null, sort = BROWSE_SORT.SIZE_DESC }) {
  return {
    name: String(name || ''),
    token,
    parentToken,
    sort,
    query: '',
    inputQuery: '',
    scrollTop: 0,
    unfilteredScrollTop: 0,
    selectedEntryId: null,
    folders: [],
    files: [],
    itemIds: new Map(),
    nextCursor: null,
    hasMore: false,
    totalEntries: null,
    matchedEntries: null,
    unreadableEntries: 0,
    truncated: false,
    loaded: false,
    loading: false,
    loadingMore: false,
    error: null,
    unfilteredCache: null,
  };
}

function isEnterableDir(entry) {
  return Boolean(entry && entry.isDir && !entry.isLink && entry.dirToken);
}

/** O(1) 平表虚拟行映射（文件夹组在前、文件组在后，组内保持后端顺序）。 */
function buildVirtualModel(frame) {
  const F = frame ? frame.folders.length : 0;
  const N = frame ? frame.files.length : 0;
  const { rowH, groupH } = FILES_GEOMETRY;
  // Demo 39.12s 首组从表头底边起排；将首组的已加载计数并入表头，只在两组交界处插入组头。
  const both = F > 0 && N > 0;
  const fileGroupRowIndex = both ? F : -1;
  const totalRows = F + N + Number(both);
  const totalHeight = (F + N) * rowH + (both ? groupH : 0);

  function getRowMeta(index) {
    if (index < 0 || index >= totalRows) return null;
    if (index === fileGroupRowIndex) {
      return { kind: 'group', groupId: 'files', label: '文件', count: N, top: F * rowH, height: groupH };
    }
    const entryIndex = index - Number(both && index > F);
    const entry = index < F ? frame.folders[index] : frame.files[entryIndex - F];
    return { kind: 'entry', entry, top: entryIndex * rowH + (both && index > F ? groupH : 0), height: rowH };
  }

  function findRowIndexAtY(y) {
    const top = Math.max(0, y);
    const index = both && top >= F * rowH
      ? Math.max(F, 1 + Math.floor((top - groupH) / rowH))
      : Math.floor(top / rowH);
    return Math.min(totalRows - 1, index);
  }

  function findRowIndexByEntryId(entryId) {
    const offset = frame?.itemIds.get(entryId);
    if (offset == null) return -1;
    // 负数编码文件在本组中的下标，后续页向前组追加文件夹无需重排索引。
    return offset >= 0 ? offset : F + Number(both) + ~offset;
  }

  function firstEntryRowIndex() {
    return totalRows ? 0 : -1;
  }

  function lastEntryRowIndex() {
    if (totalRows === 0) return -1;
    return totalRows - 1;
  }

  function nextEntryRowIndex(fromRowIdx, delta) {
    if (totalRows === 0) return -1;
    let cur = fromRowIdx;
    if (cur < 0) return delta >= 0 ? firstEntryRowIndex() : lastEntryRowIndex();
    const step = delta >= 0 ? 1 : -1;
    let remaining = Math.abs(delta);
    while (remaining > 0) {
      let next = cur + step;
      while (next >= 0 && next < totalRows && next === fileGroupRowIndex) {
        next += step;
      }
      if (next < 0 || next >= totalRows) break;
      cur = next;
      remaining -= 1;
    }
    return cur;
  }

  return {
    totalRows,
    totalHeight,
    foldersCount: F,
    filesCount: N,
    fileGroupRowIndex,
    getRowMeta,
    findRowIndexAtY,
    findRowIndexByEntryId,
    firstEntryRowIndex,
    lastEntryRowIndex,
    nextEntryRowIndex,
  };
}

export function createFilesPageController({
  hostEl,
  getScanContext,
  onNavigateOverview,
  matchesCard = () => false,
  onOpenCard,
  browseFn = browseDirectory,
}) {
  if (!hostEl) {
    return {
      sync: () => {},
      handleKeyDown: () => false,
      handleDetailKey: () => false,
      invalidateDetail: () => {},
      getSnapshot: () => null,
    };
  }

  // ---- 状态
  let currentSlotKey = '';
  let boundScanId = 0;
  let boundGeneration = null;
  let boundSnapshotVersion = 0;
  let boundRoot = '';
  let currentSort = BROWSE_SORT.SIZE_DESC;
  let stack = [];
  let activeRequestSeq = 0;
  let staleResponsesDropped = 0;
  let debounceTimer = null;
  let searchComposing = false;
  let isVisibleNow = false;
  let lastAlpha = -1;
  let lastScale = -1;
  let lastBottomBar = false;
  let lastViewMode = 'hidden'; // 'hidden' | 'no_scan' | 'preparing' | 'ready'
  let lastRenderStart = -1;
  let lastRenderEnd = -1;
  let lastVisibleCount = 0;
  let lastMountedCount = 0;
  let virtualModel = buildVirtualModel(null);

  // DOM 池：仅挂载可见行 + 上下各 12 行，已离屏节点回收到闲置池复用，滚动期零批量 createElement
  const mountedNodes = new Map(); // rowIndex -> HTMLElement
  const entryPool = [];
  const groupPool = [];

  // ---- 构建静态 DOM 骨架（一次建好，后续增量更新）
  hostEl.innerHTML = `
    <div class="files-stage">
      <div class="files-surface">
        <header class="files-header">
          <div class="files-title-row">
            <div class="files-title-group">
              <h1 class="files-title">文件浏览</h1>
              <span class="files-readonly-badge">只读浏览</span>
            </div>
            <div class="files-header-actions" id="files-header-actions" hidden>
              <button id="files-btn-up" class="files-action-btn" type="button" disabled>
                <span class="files-btn-icon">${SVG_ICONS.up}</span>
                <span>上一级</span>
              </button>
              <button id="files-btn-refresh" class="files-action-btn" type="button">
                <span class="files-btn-icon">${SVG_ICONS.refresh}</span>
                <span>刷新</span>
              </button>
            </div>
          </div>
          <nav id="files-breadcrumbs" class="files-breadcrumbs" aria-label="目录路径" hidden></nav>
          <p id="files-sub-caption" class="files-sub-caption" hidden></p>
        </header>

        <section id="files-empty-guide" class="files-guide-card" aria-live="polite" hidden>
          <div class="files-guide-icon">${SVG_ICONS.layers}</div>
          <div class="files-guide-body">
            <h2 id="files-guide-title" class="files-guide-title">先回空间概览完成扫描再浏览</h2>
            <p id="files-guide-desc" class="files-guide-desc">文件浏览仅只读展示已完成扫描的磁盘目录，不会在此页自动启动扫描。</p>
            <div class="files-guide-actions">
              <button id="files-guide-overview-btn" class="files-primary-btn" type="button">返回空间概览</button>
            </div>
          </div>
        </section>

        <div id="files-toolbar" class="files-toolbar" hidden>
          <div id="files-search-box" class="files-search-box">
            <span class="files-search-icon" aria-hidden="true">${SVG_ICONS.search}</span>
            <input
              id="files-search-input"
              class="files-search-input"
              type="text"
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
              placeholder="搜索当前目录"
              aria-label="搜索当前目录"
            />
            <button id="files-search-clear" class="files-search-clear" type="button" aria-label="清除搜索" title="清除搜索" hidden>
              ${SVG_ICONS.clear}
            </button>
          </div>
          <div id="files-sort-group" class="files-sort-group" role="group" aria-label="排序方式">
            <button id="files-sort-size" class="files-sort-chip" type="button" data-sort="size_desc" aria-pressed="true">按大小</button>
            <button id="files-sort-name" class="files-sort-chip" type="button" data-sort="name_asc" aria-pressed="false">按名称</button>
          </div>
          <div id="files-result-stats" class="files-result-stats" aria-live="polite"></div>
        </div>

        <div id="files-table-head" class="files-table-head" hidden aria-hidden="true">
          <span class="files-col-head files-col-name">名称<span class="files-first-group"></span></span>
          <span class="files-col-head files-col-size">大小</span>
          <span class="files-col-head files-col-kind">类型</span>
          <span class="files-col-head files-col-mtime">修改时间</span>
          <span class="files-col-head files-col-act">详情</span>
        </div>

        <div id="files-body-panel" class="files-body-panel" hidden>
          <div id="files-error-banner" class="files-error-banner" role="alert" hidden>
            <span class="files-error-icon" aria-hidden="true">${SVG_ICONS.warn}</span>
            <div class="files-error-copy">
              <strong id="files-error-title" class="files-error-title">无法读取当前目录</strong>
              <span id="files-error-msg" class="files-error-msg"></span>
            </div>
            <div id="files-error-actions" class="files-error-actions"></div>
          </div>

          <div id="files-list-viewport" class="files-list-viewport" role="listbox" aria-label="目录内容列表" tabindex="-1">
            <div id="files-list-canvas" class="files-list-canvas"></div>
            <div id="files-search-tail" class="files-search-tail" hidden></div>
            <div id="files-loading-more" class="files-loading-more" hidden>正在加载更多项…</div>
          </div>

          <div id="files-state-empty" class="files-state-empty" hidden></div>
        </div>

        <footer id="files-footer" class="files-footer" hidden>
          <span class="files-footer-text">只读目录视图 · 双击文件夹或按 → 进入 · 点箭头、Enter 或空格查看详情 · Esc 返回</span>
        </footer>
      </div>
      <aside class="files-detail" role="dialog" aria-modal="true" aria-label="条目详情" hidden>
        <header>详情<button class="files-detail-close" type="button" aria-label="关闭详情">×</button></header>
        <div class="files-detail-body" aria-live="polite"></div>
      </aside>
    </div>
  `;

  const stageEl = hostEl.querySelector('.files-stage');
  const surfaceEl = hostEl.querySelector('.files-surface');
  const headerActionsEl = hostEl.querySelector('#files-header-actions');
  const btnUpEl = hostEl.querySelector('#files-btn-up');
  const btnRefreshEl = hostEl.querySelector('#files-btn-refresh');
  const breadcrumbsEl = hostEl.querySelector('#files-breadcrumbs');
  const subCaptionEl = hostEl.querySelector('#files-sub-caption');
  const guideCardEl = hostEl.querySelector('#files-empty-guide');
  const guideTitleEl = hostEl.querySelector('#files-guide-title');
  const guideDescEl = hostEl.querySelector('#files-guide-desc');
  const guideOverviewBtn = hostEl.querySelector('#files-guide-overview-btn');
  const toolbarEl = hostEl.querySelector('#files-toolbar');
  const searchInputEl = hostEl.querySelector('#files-search-input');
  const searchClearEl = hostEl.querySelector('#files-search-clear');
  const sortSizeBtn = hostEl.querySelector('#files-sort-size');
  const sortNameBtn = hostEl.querySelector('#files-sort-name');
  const resultStatsEl = hostEl.querySelector('#files-result-stats');
  const tableHeadEl = hostEl.querySelector('#files-table-head');
  const firstGroupEl = hostEl.querySelector('.files-first-group');
  const bodyPanelEl = hostEl.querySelector('#files-body-panel');
  const errorBannerEl = hostEl.querySelector('#files-error-banner');
  const errorTitleEl = hostEl.querySelector('#files-error-title');
  const errorMsgEl = hostEl.querySelector('#files-error-msg');
  const errorActionsEl = hostEl.querySelector('#files-error-actions');
  const viewportEl = hostEl.querySelector('#files-list-viewport');
  const canvasEl = hostEl.querySelector('#files-list-canvas');
  const searchTailEl = hostEl.querySelector('#files-search-tail');
  const loadingMoreEl = hostEl.querySelector('#files-loading-more');
  const stateEmptyEl = hostEl.querySelector('#files-state-empty');
  const footerEl = hostEl.querySelector('#files-footer');

  // F4: the opening transition and the request start together. A closed drawer
  // cannot accept a late result, even if the same row has since reopened.
  const drawer = stageEl.querySelector('.files-detail');
  const detailClose = drawer.querySelector('.files-detail-close');
  const detailBody = drawer.querySelector('.files-detail-body');
  const notice = document.createElement('div');
  notice.className = 'files-detail-notice';
  notice.setAttribute('role', 'status');
  notice.hidden = true;
  hostEl.after(notice);
  let noticeTimer;
  let detail = null;

  function closeDetail(restore = true) {
    if (!detail) return;
    const { entry, top, frame, resume } = detail;
    detail = null;
    drawer.hidden = true;
    detailBody.replaceChildren();
    surfaceEl.inert = false;
    viewportEl.style.overflowY = '';
    if (restore && frame === currentFrame()) {
      viewportEl.scrollTop = top;
      selectAndFocusRow(virtualModel.findRowIndexByEntryId(entry.entryId), { scrollIntoView: false });
      if (frame.inputQuery.trim() !== frame.query) applySearchQuery(frame.inputQuery);
    }
    resume?.();
  }

  function invalidateDetail(message) {
    if (!detail) return;
    closeDetail(false);
    clearTimeout(noticeTimer);
    notice.textContent = message;
    notice.hidden = false;
    noticeTimer = setTimeout(() => { notice.hidden = true; }, 2600);
  }

  function showDetail(item, { loading = false, error = null } = {}) {
    const add = (parent, tag, text, cls = '') => {
      const node = document.createElement(tag);
      node.className = cls;
      node.textContent = text;
      parent.append(node);
      return node;
    };
    detailBody.replaceChildren();
    const title = add(detailBody, 'h2', '', 'files-detail-name');
    const kind = classifyEntry(item);
    const icon = add(title, 'span', '');
    icon.dataset.tone = kind.tone;
    icon.innerHTML = SVG_ICONS[kind.icon] || SVG_ICONS.file;
    add(title, 'bdi', item.name);
    if (item.path) add(detailBody, 'p', item.path, 'files-detail-path');
    if (error || item.stale) {
      const status = add(detailBody, 'div', error && !error.stale ? error.message : '已变化，刷新后查看最新列表', 'files-detail-change');
      const refresh = add(status, 'button', '刷新', 'files-action-btn');
      refresh.onclick = () => { closeDetail(false); refreshCurrentDirectory(); btnRefreshEl.focus({ preventScroll: true }); };
      if (error) return;
    }
    const fields = add(detailBody, 'dl', '');
    const field = (label, value) => { add(fields, 'dt', label); add(fields, 'dd', value); };
    const size = formatEntrySize(item.sizeBytes, item.isLink);
    field('大小', size.unknown ? size.num : [size.num, size.unit].join(' '));
    field('类型', item.ext ? kind.badge + ' (.' + item.ext + ')' : kind.badge);
    field('修改时间', formatEntryMtime(item.mtime) || '未知');
    if (loading) { field('访问状态', '正在核对…'); return; }
    if (item.isDir && !item.isLink && Number.isSafeInteger(item.childCount) && item.childCount >= 0) field('直接子项', fmtInt(item.childCount) + ' 项');
    field('访问状态', item.isLink ? '仅链接本身，未跟随' : item.readonly ? '属性可读 · 只读标记' : '属性可读');
    if (item.stale || item.isLink) return;
    const { totalBytes, sizeBytes, card } = item;
    if (Number.isSafeInteger(totalBytes) && Number.isSafeInteger(sizeBytes) && sizeBytes > 0 &&
        totalBytes >= sizeBytes && !item.incomplete && !item.truncated) {
      const pct = 100 * sizeBytes / totalBytes;
      const share = add(detailBody, 'div', '', 'files-detail-share');
      add(share, 'span', '占当前盘总量 ' + (pct < .1 ? '<0.1' : Number(pct.toFixed(1))) + '%');
      add(share, 'div', '').style.setProperty('--pct', pct + '%');
    }
    const target = card && { objectId: card.objectId, publicationId: card.publicationId, scanId: boundScanId, generation: boundGeneration };
    if (!target || !matchesCard(target) || !Object.hasOwn(verdicts, card.verdict) || !card.reason || !card.impact) return;
    const section = add(detailBody, 'section', '', 'files-detail-ai');
    const heading = add(section, 'h3', 'AI 依据');
    add(heading, 'span', verdicts[card.verdict], 'files-kind-badge');
    add(section, 'p', card.reason);
    add(section, 'p', '影响：' + card.impact);
    const open = add(section, 'button', '打开卡片', 'files-action-btn');
    open.onclick = () => {
      if (!matchesCard(target)) return invalidateDetail('分析结果已变化，详情已关闭');
      closeDetail(false);
      onOpenCard(target);
    };
    detail.target = target;
  }

  async function openDetail(entry, rowIndex) {
    const frame = currentFrame();
    if (detail || !frame?.token || frame.loading || !boundGeneration) return;
    clearDebounce();
    const request = detail = { frame, entry, top: viewportEl.scrollTop };
    selectAndFocusRow(rowIndex, { scrollIntoView: false, focusDom: false });
    viewportEl.style.overflowY = 'hidden';
    surfaceEl.inert = true;
    drawer.hidden = false;
    showDetail(entry, { loading: true });
    detailBody.scrollTop = 0;
    detailClose.focus({ preventScroll: true });
    const { data, error } = await browseDetail({ dirToken: frame.token, entryId: entry.entryId,
      generation: boundGeneration, scanId: boundScanId, snapshotVersion: boundSnapshotVersion });
    if (request !== detail) return;
    if (error?.code === 'volume_changed' || error?.action === 'rescan') {
      invalidateDetail('磁盘或扫描结果已变化，详情已关闭');
      return;
    }
    if (error || data.name !== entry.name || data.isLink !== entry.isLink || data.isDir !== entry.isDir) {
      showDetail(entry, { error: error || { stale: true } });
      return;
    }
    data.stale ||= entry.sizeBytes !== data.sizeBytes || entry.mtime !== data.mtime;
    showDetail(data);
  }

  detailClose.onclick = () => closeDetail();
  function handleDetailKey(ev) {
    if (!detail) return false;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      closeDetail();
    } else if (ev.key === 'Tab') {
      ev.preventDefault();
      const stops = [...drawer.querySelectorAll('button:enabled')];
      const index = stops.indexOf(document.activeElement);
      stops[(index + (ev.shiftKey ? -1 : 1) + stops.length) % stops.length].focus();
    } else if (['PageUp', 'PageDown', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(ev.key)) {
      ev.preventDefault();
      if (ev.key === 'Home' || ev.key === 'End') detailBody.scrollTop = ev.key === 'Home' ? 0 : detailBody.scrollHeight;
      else detailBody.scrollBy(0, (ev.key.startsWith('Page') ? detailBody.clientHeight : 42) * (ev.key.endsWith('Up') ? -1 : 1));
    }
    return true;
  }

  function currentFrame() {
    return stack.length > 0 ? stack[stack.length - 1] : null;
  }

  function clearDebounce() {
    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }
  }

  function resetSlotState() {
    invalidateDetail('扫描结果已变化，详情已关闭');
    clearDebounce();
    searchComposing = false;
    activeRequestSeq += 1;
    stack = [];
    boundScanId = 0;
    boundGeneration = null;
    boundSnapshotVersion = 0;
    boundRoot = '';
    currentSort = BROWSE_SORT.SIZE_DESC;
    virtualModel = buildVirtualModel(null);
    clearAllMountedNodes();
    if (viewportEl) viewportEl.scrollTop = 0;
  }

  function clearAllMountedNodes() {
    for (const [, el] of mountedNodes) {
      recycleNode(el);
    }
    mountedNodes.clear();
    lastRenderStart = -1;
    lastRenderEnd = -1;
    lastVisibleCount = 0;
    lastMountedCount = 0;
  }

  function recycleNode(el) {
    if (!el) return;
    if (el.parentNode) el.parentNode.removeChild(el);
    if (el.dataset.vkind === 'group') {
      if (groupPool.length < 4) groupPool.push(el);
    } else if (entryPool.length < 80) {
      entryPool.push(el);
    }
  }

  function createGroupNode() {
    const el = document.createElement('div');
    el.className = 'files-group-row';
    el.dataset.vrow = '1';
    el.dataset.vkind = 'group';
    el.setAttribute('role', 'presentation');
    return el;
  }

  function createEntryNode() {
    const el = document.createElement('div');
    el.className = 'files-entry-row';
    el.dataset.vrow = '1';
    el.dataset.vkind = 'entry';
    el.setAttribute('role', 'option');
    el.setAttribute('aria-selected', 'false');
    el.tabIndex = -1;
    el.innerHTML = `
      <span class="files-cell-icon" aria-hidden="true"></span>
      <span class="files-cell-name"></span>
      <span class="files-cell-size"><span class="files-size-num"></span><span class="files-size-unit"></span></span>
      <span class="files-cell-kind"><span class="files-kind-badge"></span></span>
      <span class="files-cell-mtime"></span>
      <span class="files-cell-act">
        <button class="files-enter-btn" type="button" tabindex="-1" data-action="detail" aria-haspopup="dialog">${SVG_ICONS.chevron}</button>
      </span>
    `;
    return el;
  }

  function acquireNode(kind) {
    if (kind === 'group') return groupPool.pop() || createGroupNode();
    return entryPool.pop() || createEntryNode();
  }

  function populateRowNode(el, rowIndex, meta, frame) {
    el.dataset.rowIndex = String(rowIndex);
    el.style.transform = `translate3d(0, ${meta.top}px, 0)`;

    if (meta.kind === 'group') {
      const nextTitle = `${meta.label} · 已加载 ${fmtInt(meta.count)} 项`;
      if (el.textContent !== nextTitle) el.textContent = nextTitle;
      el.dataset.groupId = meta.groupId;
      return;
    }

    const entry = meta.entry;
    const isSelected = frame && frame.selectedEntryId === entry.entryId;
    const enterable = isEnterableDir(entry);
    const kindInfo = classifyEntry(entry);
    const sizeInfo = formatEntrySize(entry.sizeBytes, entry.isLink);
    const mtimeText = formatEntryMtime(entry.mtime);

    el.dataset.entryId = entry.entryId;
    el.dataset.enterable = enterable ? '1' : '0';
    el.dataset.isDir = entry.isDir ? '1' : '0';
    el.dataset.isLink = entry.isLink ? '1' : '0';
    el.classList.toggle('is-selected', Boolean(isSelected));
    el.classList.toggle('is-dir', Boolean(entry.isDir));
    el.classList.toggle('is-link', Boolean(entry.isLink));
    el.classList.toggle('is-enterable', enterable);
    el.setAttribute('aria-selected', isSelected ? 'true' : 'false');

    // Roving tabindex：被选中项为 0；若无选中项则首条可聚焦项为 0
    const isFirstEntry = rowIndex === virtualModel.firstEntryRowIndex();
    const shouldBeTabStop = isSelected || (!frame?.selectedEntryId && isFirstEntry);
    el.tabIndex = shouldBeTabStop ? 0 : -1;

    const iconEl = el.children[0];
    const nameEl = el.children[1];
    const sizeEl = el.children[2];
    const kindWrapEl = el.children[3];
    const mtimeEl = el.children[4];
    const actWrapEl = el.children[5];

    if (iconEl.dataset.iconKey !== kindInfo.icon) {
      iconEl.dataset.iconKey = kindInfo.icon;
      iconEl.innerHTML = SVG_ICONS[kindInfo.icon] || SVG_ICONS.file;
    }
    iconEl.dataset.tone = kindInfo.tone;

    if (nameEl.textContent !== entry.name) {
      nameEl.textContent = entry.name;
      nameEl.title = entry.name;
    }

    const numEl = sizeEl.firstElementChild;
    const unitEl = sizeEl.lastElementChild;
    sizeEl.classList.toggle('is-unknown', sizeInfo.unknown);
    if (numEl.textContent !== sizeInfo.num) numEl.textContent = sizeInfo.num;
    if (unitEl.textContent !== sizeInfo.unit) unitEl.textContent = sizeInfo.unit;

    const badgeEl = kindWrapEl.firstElementChild;
    if (badgeEl.textContent !== kindInfo.badge) badgeEl.textContent = kindInfo.badge;
    badgeEl.dataset.tone = kindInfo.tone;

    if (mtimeEl.textContent !== mtimeText) mtimeEl.textContent = mtimeText;

    const enterBtn = actWrapEl.firstElementChild;
    const label = '查看详情：' + entry.name;
    if (enterBtn.title !== label) {
      enterBtn.setAttribute('aria-label', label);
      enterBtn.title = label;
    }
  }

  function renderVirtualWindow(forceRepopulate = false) {
    const frame = currentFrame();
    if (!frame || !viewportEl || !canvasEl) {
      clearAllMountedNodes();
      return;
    }
    const totalRows = virtualModel.totalRows;
    const nextHeightPx = `${virtualModel.totalHeight}px`;
    if (canvasEl.style.height !== nextHeightPx) {
      canvasEl.style.height = nextHeightPx;
    }

    if (totalRows === 0) {
      clearAllMountedNodes();
      return;
    }

    const viewTop = Math.max(0, viewportEl.scrollTop);
    const viewH = viewportEl.clientHeight > 0 ? viewportEl.clientHeight : 440;
    const firstVis = virtualModel.findRowIndexAtY(viewTop);
    const lastVis = virtualModel.findRowIndexAtY(Math.max(viewTop, viewTop + viewH - 1));
    const visCount = firstVis >= 0 && lastVis >= firstVis ? lastVis - firstVis + 1 : 0;
    const startIdx = Math.max(0, firstVis - FILES_GEOMETRY.overscan);
    const endIdx = Math.min(totalRows - 1, lastVis + FILES_GEOMETRY.overscan);

    lastVisibleCount = visCount;

    // 先卸载离开窗口的节点，回收到池里复用
    for (const [idx, el] of mountedNodes) {
      if (idx < startIdx || idx > endIdx) {
        mountedNodes.delete(idx);
        recycleNode(el);
      }
    }

    const frag = document.createDocumentFragment();
    for (let idx = startIdx; idx <= endIdx; idx++) {
      const meta = virtualModel.getRowMeta(idx);
      if (!meta) continue;
      let el = mountedNodes.get(idx);
      if (el && el.dataset.vkind !== meta.kind) {
        mountedNodes.delete(idx);
        recycleNode(el);
        el = null;
      }
      if (!el) {
        el = acquireNode(meta.kind);
        populateRowNode(el, idx, meta, frame);
        mountedNodes.set(idx, el);
        frag.appendChild(el);
      } else {
        // 反向滚动时新行插在保留行之前，朗读顺序与视觉顺序一致。
        if (frag.childNodes.length) canvasEl.insertBefore(frag, el);
        if (forceRepopulate) populateRowNode(el, idx, meta, frame);
      }
    }
    if (frag.childNodes.length > 0) {
      canvasEl.appendChild(frag);
    }

    lastRenderStart = startIdx;
    lastRenderEnd = endIdx;
    lastMountedCount = mountedNodes.size;

    // 若已选中行在当前窗口外，确保容器可承接 Tab 焦点
    const hasFocusableRow =
      frame.selectedEntryId
        ? (() => {
            const rIdx = virtualModel.findRowIndexByEntryId(frame.selectedEntryId);
            return rIdx >= startIdx && rIdx <= endIdx;
          })()
        : startIdx <= virtualModel.firstEntryRowIndex() && endIdx >= virtualModel.firstEntryRowIndex();
    viewportEl.tabIndex = hasFocusableRow ? -1 : 0;
  }

  function renderBreadcrumbs() {
    if (!breadcrumbsEl) return;
    if (stack.length === 0) {
      breadcrumbsEl.innerHTML = '';
      return;
    }
    const frag = document.createDocumentFragment();
    stack.forEach((f, idx) => {
      if (idx > 0) {
        const sep = document.createElement('span');
        sep.className = 'files-crumb-sep';
        sep.setAttribute('aria-hidden', 'true');
        sep.textContent = '›';
        frag.appendChild(sep);
      }
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'files-crumb';
      btn.dataset.crumbIndex = String(idx);
      btn.textContent = f.name || boundRoot || '根目录';
      btn.title = f.name || boundRoot || '根目录';
      if (idx === stack.length - 1) {
        btn.classList.add('is-current');
        btn.setAttribute('aria-current', 'location');
      }
      frag.appendChild(btn);
    });
    breadcrumbsEl.innerHTML = '';
    breadcrumbsEl.appendChild(frag);
    breadcrumbsEl.scrollLeft = breadcrumbsEl.scrollWidth;
  }

  function renderToolbarAndHeader() {
    const frame = currentFrame();
    const folders = frame?.folders.length || 0;
    const files = frame?.files.length || 0;
    firstGroupEl.textContent = folders || files
      ? `${folders ? '文件夹' : '文件'} · 已加载 ${fmtInt(folders || files)} 项` : '';
    if (btnUpEl) {
      btnUpEl.disabled = stack.length <= 1;
    }
    if (btnRefreshEl) {
      btnRefreshEl.disabled = Boolean(!frame || frame.loading);
    }

    if (sortSizeBtn && sortNameBtn) {
      const isSize = currentSort === BROWSE_SORT.SIZE_DESC;
      sortSizeBtn.classList.toggle('is-active', isSize);
      sortSizeBtn.setAttribute('aria-pressed', isSize ? 'true' : 'false');
      sortNameBtn.classList.toggle('is-active', !isSize);
      sortNameBtn.setAttribute('aria-pressed', !isSize ? 'true' : 'false');
    }

    if (searchInputEl && !searchComposing) {
      const wantVal = frame ? frame.inputQuery : '';
      if (searchInputEl.value !== wantVal) searchInputEl.value = wantVal;
    }
    if (searchClearEl) {
      const hasInput = Boolean(frame && frame.inputQuery.length > 0);
      searchClearEl.hidden = !hasInput;
    }

    if (resultStatsEl) {
      resultStatsEl.textContent = formatResultStats(frame);
    }
  }

  function formatResultStats(frame) {
    if (!frame) return '';
    if (frame.loading && !frame.loaded) return '正在加载…';
    if (!frame.loaded) return '';
    const loadedCount = frame.folders.length + frame.files.length;
    const totalTrusted =
      Number.isInteger(frame.totalEntries) &&
      frame.totalEntries >= 0 &&
      (frame.query !== ''
        ? frame.totalEntries > loadedCount &&
          frame.totalEntries >= (frame.matchedEntries ?? 0)
        : frame.hasMore
          ? frame.totalEntries > loadedCount
          : frame.totalEntries === loadedCount);
    const matchedTrusted =
      Number.isInteger(frame.matchedEntries) &&
      (frame.hasMore ? frame.matchedEntries > loadedCount : frame.matchedEntries === loadedCount);

    if (frame.query !== '') {
      if (loadedCount === 0) return '';
      if (!totalTrusted) return `已加载 ${fmtInt(loadedCount)} 项${frame.hasMore ? ' · 还有更多' : ''}`;
      const parts = [];
      if (totalTrusted) parts.push(`本目录共 ${fmtInt(frame.totalEntries)} 项`);
      if (matchedTrusted) parts.push(`匹配 ${fmtInt(frame.matchedEntries)} 项`);
      parts.push(`已加载 ${fmtInt(loadedCount)} 项`);
      return parts.join(' · ');
    }

    const parts = [];
    if (totalTrusted) {
      parts.push(`本目录共 ${fmtInt(frame.totalEntries)} 项`);
      parts.push(`已加载 ${fmtInt(loadedCount)} 项`);
    } else {
      parts.push(`已加载 ${fmtInt(loadedCount)} 项`);
      if (frame.hasMore) parts.push('还有更多');
    }
    if (frame.unreadableEntries > 0) {
      parts.push(`${fmtInt(frame.unreadableEntries)} 项不可读`);
    }
    return parts.join(' · ');
  }

  function renderErrorAndStates() {
    const frame = currentFrame();
    if (!frame) {
      errorBannerEl.hidden = true;
      stateEmptyEl.hidden = true;
      searchTailEl.hidden = true;
      loadingMoreEl.hidden = true;
      return;
    }

    // 1) 页内错误条（目录失效/无权限/换卷 stale 等），不静默白屏、不自动重扫
    if (frame.error) {
      errorBannerEl.hidden = false;
      const err = frame.error;
      const titleMap = {
        permission_denied: '无权限访问该目录',
        not_found: '目录不存在或已改名',
        volume_changed: '磁盘卷已变化或离线',
        link_blocked: '已跳过符号链接或重解析点',
        stale: '目录快照已过期',
        invalid_token: '目录位置已失效',
        invalid_cursor: '翻页状态已变化',
        path_outside_root: '目录超出本次扫描范围',
      };
      errorTitleEl.textContent = titleMap[err.code] || '无法读取当前目录';
      errorMsgEl.textContent = err.message || '目录读取失败，请返回上级或刷新重试';
      errorBannerEl.dataset.errorCode = err.code || 'io_error';

      const btns = [];
      if (stack.length > 1) {
        btns.push({ action: 'error-parent', label: '返回上级', primary: err.action === 'parent' });
      }
      if (err.code === 'volume_changed' || (err.code === 'stale' && err.action === 'rescan')) {
        btns.push({ action: 'go-overview', label: '返回空间概览', primary: true });
      }
      if (err.action === 'root' && stack.length > 1) {
        btns.push({ action: 'error-root', label: '回到根目录', primary: false });
      }
      btns.push({
        action: 'error-retry',
        label: '刷新',
        primary: !btns.some((b) => b.primary),
      });

      errorActionsEl.innerHTML = '';
      for (const b of btns) {
        const el = document.createElement('button');
        el.type = 'button';
        el.className = b.primary ? 'files-error-btn is-primary' : 'files-error-btn';
        el.dataset.action = b.action;
        el.textContent = b.label;
        errorActionsEl.appendChild(el);
      }
    } else {
      errorBannerEl.hidden = true;
      errorBannerEl.dataset.errorCode = '';
    }

    const loadedCount = frame.folders.length + frame.files.length;

    // 2) 空目录 / 加载中 / 无匹配提示
    if (frame.loading && !frame.loaded && loadedCount === 0) {
      stateEmptyEl.hidden = false;
      stateEmptyEl.innerHTML = '<div class="files-empty-msg">正在读取目录内容…</div>';
      viewportEl.hidden = true;
    } else if (frame.error && loadedCount === 0) {
      stateEmptyEl.hidden = true;
      viewportEl.hidden = true;
    } else if (frame.loaded && loadedCount === 0) {
      viewportEl.hidden = true;
      stateEmptyEl.hidden = false;
      if (frame.query !== '') {
        stateEmptyEl.innerHTML = `
          <div class="files-empty-circle">${SVG_ICONS.search}</div>
          <div class="files-empty-title"></div>
          <div class="files-empty-sub"></div>
          <button type="button" class="files-action-btn" data-action="clear-search">清除搜索</button>
        `;
        stateEmptyEl.querySelector('.files-empty-title').textContent = `当前目录没有匹配「${frame.query}」的项`;
        stateEmptyEl.querySelector('.files-empty-sub').textContent =
          Number.isInteger(frame.totalEntries) && frame.totalEntries > 0
            ? `清除搜索可查看本目录全部 ${fmtInt(frame.totalEntries)} 项`
            : '清除搜索可恢复完整目录列表';
      } else {
        stateEmptyEl.innerHTML = frame.unreadableEntries
          ? '<div class="files-empty-title">没有可读取的项目</div>'
          : '<div class="files-empty-title">当前目录为空</div><div class="files-empty-sub">该目录下没有可显示的文件或子文件夹。</div>';
      }
    } else {
      viewportEl.hidden = false;
      stateEmptyEl.hidden = true;
    }

    // 3) 搜索命中收尾提示（对齐 Demo 搜索短结果收尾视觉，非虚拟行，零假数据）
    if (frame.loaded && frame.query !== '' && loadedCount > 0 && !frame.hasMore && loadedCount <= 12) {
      searchTailEl.hidden = false;
      searchTailEl.innerHTML = `
        <div class="files-search-tail-icon">${SVG_ICONS.search}</div>
        <div class="files-search-tail-title"></div>
        <div class="files-search-tail-sub"></div>
      `;
      searchTailEl.querySelector('.files-search-tail-title').textContent = `已显示全部 ${fmtInt(loadedCount)} 项匹配「${frame.query}」`;
      searchTailEl.querySelector('.files-search-tail-sub').textContent =
        Number.isInteger(frame.totalEntries) && frame.totalEntries > loadedCount
          ? `清除搜索可查看全部 ${fmtInt(frame.totalEntries)} 项`
          : '清除搜索可恢复完整目录列表';
    } else {
      searchTailEl.hidden = true;
    }

    loadingMoreEl.hidden = !frame.loadingMore;
  }

  function refreshView(forceRepopulate = true) {
    const frame = currentFrame();
    virtualModel = buildVirtualModel(frame);
    renderBreadcrumbs();
    renderToolbarAndHeader();
    renderErrorAndStates();
    renderVirtualWindow(forceRepopulate);
  }

  function saveCurrentFrameScroll() {
    const frame = currentFrame();
    if (!frame || !viewportEl) return;
    frame.scrollTop = viewportEl.scrollTop;
    if (frame.query === '') {
      frame.unfilteredScrollTop = viewportEl.scrollTop;
    }
  }

  function snapshotUnfilteredCache(frame) {
    if (!frame || frame.query !== '' || !frame.loaded || frame.error) return;
    frame.unfilteredCache = {
      sort: frame.sort,
      // 搜索会替换整个数组和索引，直接移交所有权，避免每次翻页都复制累计已加载项。
      folders: frame.folders,
      files: frame.files,
      itemIds: frame.itemIds,
      selectedEntryId: frame.selectedEntryId,
      nextCursor: frame.nextCursor,
      hasMore: frame.hasMore,
      totalEntries: frame.totalEntries,
      matchedEntries: frame.matchedEntries,
      unreadableEntries: frame.unreadableEntries,
      truncated: frame.truncated,
    };
  }

  function restoreUnfilteredCache(frame) {
    if (!frame || !frame.unfilteredCache || frame.unfilteredCache.sort !== currentSort) return false;
    const c = frame.unfilteredCache;
    frame.query = '';
    frame.inputQuery = '';
    frame.sort = c.sort;
    frame.folders = c.folders;
    frame.files = c.files;
    frame.itemIds = c.itemIds;
    frame.selectedEntryId = c.selectedEntryId;
    frame.unfilteredCache = null;
    frame.nextCursor = c.nextCursor;
    frame.hasMore = c.hasMore;
    frame.totalEntries = c.totalEntries;
    frame.matchedEntries = c.matchedEntries;
    frame.unreadableEntries = c.unreadableEntries;
    frame.truncated = c.truncated;
    frame.loaded = true;
    frame.loading = false;
    frame.loadingMore = false;
    frame.error = null;
    frame.scrollTop = frame.unfilteredScrollTop;
    return true;
  }

  async function fetchDirectoryPage(frame, { cursor = null, restoreScrollTop = null, focusFirstAfter = false } = {}) {
    if (!frame || !boundScanId) return;
    const isAppend = Boolean(cursor);
    if (isAppend && (frame.loading || frame.loadingMore)) return;

    const reqSeq = ++activeRequestSeq;
    const expectSlotKey = currentSlotKey;
    const expectToken = frame.token;
    const expectQuery = frame.query;
    const expectSort = currentSort;

    if (isAppend) {
      frame.loadingMore = true;
      renderErrorAndStates();
    } else {
      frame.loading = true;
      frame.loadingMore = false;
      frame.error = null;
      frame.sort = expectSort;
      if (!frame.loaded) {
        frame.folders = [];
        frame.files = [];
        frame.itemIds = new Map();
        frame.nextCursor = null;
        frame.hasMore = false;
      }
      refreshView(true);
    }

    const res = await browseFn({
      scanId: boundScanId,
      generation: boundGeneration,
      dirToken: expectToken,
      cursor,
      limit: FILES_GEOMETRY.pageLimit,
      query: expectQuery,
      sort: expectSort,
    });

    // 乱序响应按请求序号 + 当前槽/目录/搜索/排序严格丢弃，杜绝串页
    if (isAppend && detail?.frame === frame) await new Promise(resolve => { detail.resume = resolve; });
    const stillActiveFrame = currentFrame() === frame;
    if (
      reqSeq !== activeRequestSeq ||
      currentSlotKey !== expectSlotKey ||
      !stillActiveFrame ||
      frame.query !== expectQuery ||
      currentSort !== expectSort ||
      frame.token !== expectToken
    ) {
      staleResponsesDropped += 1;
      return;
    }
    frame.loading = false;
    frame.loadingMore = false;

    if (!res || !res.ok || !res.data) {
      frame.error = (res && res.error) || {
        code: 'io_error',
        message: '读取目录失败，请重试',
        stale: false,
        action: 'retry',
      };
      refreshView(true);
      return;
    }

    const data = res.data;
    if (boundGeneration === null && data.generation > 0) {
      boundGeneration = data.generation;
    }
    if (data.snapshotVersion > 0) {
      boundSnapshotVersion = data.snapshotVersion;
    }

    // 首次拉取根目录时由后端返回根 token 与根显示名；子目录同步最新 token 与面包屑元数据
    frame.token = data.token;
    frame.parentToken = data.parentToken;
    if (Array.isArray(data.breadcrumbs) && data.breadcrumbs.length > 0) {
      const lastCrumb = data.breadcrumbs[data.breadcrumbs.length - 1];
      if (lastCrumb && lastCrumb.name) frame.name = lastCrumb.name;
      // 对齐栈中各祖先的 token 与显示名（保留各自滚动/搜索态）
      if (data.breadcrumbs.length === stack.length) {
        for (let i = 0; i < stack.length; i++) {
          if (data.breadcrumbs[i].name) stack[i].name = data.breadcrumbs[i].name;
          if (data.breadcrumbs[i].token) stack[i].token = data.breadcrumbs[i].token;
        }
      }
    }

    let deltaFolders = 0;
    const prevFoldersLen = frame.folders.length;
    const hadFiles = frame.files.length > 0;
    if (!isAppend) {
      frame.folders = [];
      frame.files = [];
      frame.itemIds = new Map();
    }
    for (const item of data.items) {
      if (!item || !item.entryId || frame.itemIds.has(item.entryId)) continue;
      frame.itemIds.set(item.entryId, item.isDir ? frame.folders.length : ~frame.files.length);
      if (item.isDir) {
        frame.folders.push(item);
        deltaFolders += 1;
      } else {
        frame.files.push(item);
      }
    }

    frame.totalEntries = Number.isInteger(data.totalEntries) ? data.totalEntries : null;
    frame.matchedEntries = Number.isInteger(data.matchedEntries) ? data.matchedEntries : null;
    frame.unreadableEntries = Number.isInteger(data.unreadableEntries) ? data.unreadableEntries : 0;
    frame.nextCursor = data.nextCursor || null;
    frame.hasMore = Boolean(data.hasMore && frame.nextCursor);
    frame.truncated = Boolean(data.truncated);
    frame.loaded = true;
    frame.error = null;

    // 若所选行已不在新列表中则清空选中
    if (frame.selectedEntryId && !frame.itemIds.has(frame.selectedEntryId)) {
      frame.selectedEntryId = null;
    }

    // 滚动续拉若在文件组上方插入了新文件夹，补偿 scrollTop 保持当前视野行静止无跳动
    const prevScrollTop = viewportEl ? viewportEl.scrollTop : 0;
    const prevFolderSectionBottom = prevFoldersLen * FILES_GEOMETRY.rowH;
    const focusedEntry = isAppend && deltaFolders && canvasEl.contains(document.activeElement)
      ? document.activeElement.closest('.files-entry-row')?.dataset.entryId : null;

    refreshView(true);

    if (viewportEl) {
      if (!isAppend) {
        const targetScroll = restoreScrollTop !== null ? restoreScrollTop : 0;
        viewportEl.scrollTop = Math.max(0, targetScroll);
        frame.scrollTop = viewportEl.scrollTop;
        renderVirtualWindow(false);
      } else if (deltaFolders > 0 && hadFiles && prevScrollTop > 0 && prevScrollTop >= prevFolderSectionBottom) {
        const nextTop = prevScrollTop + deltaFolders * FILES_GEOMETRY.rowH + (prevFoldersLen ? 0 : FILES_GEOMETRY.groupH);
        viewportEl.scrollTop = nextTop;
        frame.scrollTop = viewportEl.scrollTop;
        renderVirtualWindow(false);
      }
    }

    if (focusedEntry) {
      mountedNodes.get(virtualModel.findRowIndexByEntryId(focusedEntry))?.focus({ preventScroll: true });
    } else if (isVisibleNow && focusFirstAfter && !hostEl.inert && document.activeElement === document.body) {
      selectAndFocusRow(virtualModel.firstEntryRowIndex(), { scrollIntoView: false });
    }

    if (frame.nextCursor !== cursor) maybeLoadMore();
  }

  function enterDirectory(entry, { fromKeyboard = false } = {}) {
    if (!isEnterableDir(entry)) return false;
    invalidateDetail('已切换目录，详情已关闭');
    const cur = currentFrame();
    if (!cur) return false;
    clearDebounce();
    saveCurrentFrameScroll();
    cur.selectedEntryId = entry.entryId;

    const nextFrame = makeStackFrame({
      name: entry.name,
      token: entry.dirToken,
      parentToken: cur.token,
      sort: currentSort,
    });
    stack.push(nextFrame);
    if (viewportEl) viewportEl.scrollTop = 0;
    fetchDirectoryPage(nextFrame, { cursor: null, restoreScrollTop: 0, focusFirstAfter: fromKeyboard });
    return true;
  }

  function navigateToStackIndex(targetIdx, { focusList = false } = {}) {
    invalidateDetail('已切换目录，详情已关闭');
    if (targetIdx < 0 || targetIdx >= stack.length) return false;
    if (targetIdx === stack.length - 1) return false;
    clearDebounce();
    saveCurrentFrameScroll();
    activeRequestSeq += 1; // 作废离开目录的在途响应
    stack = stack.slice(0, targetIdx + 1);
    const top = currentFrame();
    if (!top) return false;
    top.loading = false;
    top.loadingMore = false;
    if (top.inputQuery.trim() !== top.query) {
      applySearchQuery(top.inputQuery, { immediate: true });
      return true;
    }

    // 若返回层级在离开期间切换过排序或尚未加载完，则保留其搜索词按当前排序重拉并尽量还原滚动；否则直接瞬间还原其栈内状态！
    if (top.loaded && !top.error && top.sort === currentSort) {
      refreshView(true);
      if (viewportEl) {
        viewportEl.scrollTop = Math.max(0, top.scrollTop || 0);
        renderVirtualWindow(false);
      }
      if (focusList) {
        const idx = top.selectedEntryId
          ? virtualModel.findRowIndexByEntryId(top.selectedEntryId)
          : virtualModel.firstEntryRowIndex();
        if (idx >= 0) selectAndFocusRow(idx, { scrollIntoView: false, focusDom: true });
      }
      maybeLoadMore();
      return true;
    }

    const wantScroll = top.scrollTop || 0;
    top.loaded = false;
    fetchDirectoryPage(top, { cursor: null, restoreScrollTop: wantScroll, focusFirstAfter: focusList });
    return true;
  }

  function navigateParent({ focusList = false } = {}) {
    if (stack.length <= 1) return false;
    return navigateToStackIndex(stack.length - 2, { focusList });
  }

  function refreshCurrentDirectory() {
    invalidateDetail('目录已刷新，详情已关闭');
    const frame = currentFrame();
    if (!frame) return false;
    clearDebounce();
    frame.query = frame.inputQuery.trim();
    if (stack.length === 1) frame.token = null;
    frame.unfilteredCache = null;
    frame.loaded = false;
    frame.error = null;
    frame.scrollTop = 0;
    if (frame.query === '') frame.unfilteredScrollTop = 0;
    if (viewportEl) viewportEl.scrollTop = 0;
    fetchDirectoryPage(frame, { cursor: null, restoreScrollTop: 0 });
    return true;
  }

  function setSort(nextSort) {
    const normalized = nextSort === BROWSE_SORT.NAME_ASC ? BROWSE_SORT.NAME_ASC : BROWSE_SORT.SIZE_DESC;
    if (normalized === currentSort) return false;
    currentSort = normalized;
    const frame = currentFrame();
    if (!frame) return true;
    clearDebounce();
    frame.query = frame.inputQuery.trim();
    frame.unfilteredCache = null;
    frame.sort = currentSort;
    frame.loaded = false;
    frame.error = null;
    frame.scrollTop = 0;
    frame.unfilteredScrollTop = 0;
    if (viewportEl) viewportEl.scrollTop = 0;
    fetchDirectoryPage(frame, { cursor: null, restoreScrollTop: 0 });
    return true;
  }

  function applySearchQuery(rawValue, { immediate = false } = {}) {
    const frame = currentFrame();
    if (!frame) return;
    const rawStr = String(rawValue ?? '');
    frame.inputQuery = rawStr;
    const trimmed = rawStr.trim();
    if (frame.loading && trimmed !== frame.query) activeRequestSeq += 1;
    if (searchClearEl) searchClearEl.hidden = rawStr.length === 0;

    const execute = () => {
      debounceTimer = null;
      const top = currentFrame();
      if (!top || top !== frame) return;
      const nextQ = top.inputQuery.trim();
      if (nextQ === top.query && top.loaded && !top.error) {
        renderToolbarAndHeader();
        return;
      }

      // 进入搜索前保存当前完整目录列表与滚动位置
      if (top.query === '' && nextQ !== '') {
        if (viewportEl) top.unfilteredScrollTop = viewportEl.scrollTop;
        snapshotUnfilteredCache(top);
      }

      // 清空搜索：优先即时还原已加载整目录与滚动位置；若排序已变或无缓存则回后端重拉整目录
      if (nextQ === '') {
        activeRequestSeq += 1; // 立即丢弃仍在途的旧搜索请求，防止乱序串页
        if (restoreUnfilteredCache(top)) {
          refreshView(true);
          if (viewportEl) {
            viewportEl.scrollTop = Math.max(0, top.unfilteredScrollTop || 0);
            renderVirtualWindow(false);
          }
          maybeLoadMore();
          return;
        }
        top.query = '';
        top.loaded = false;
        fetchDirectoryPage(top, { cursor: null, restoreScrollTop: top.unfilteredScrollTop || 0 });
        return;
      }

      top.query = nextQ;
      top.loaded = false;
      top.scrollTop = 0;
      if (viewportEl) viewportEl.scrollTop = 0;
      fetchDirectoryPage(top, { cursor: null, restoreScrollTop: 0 });
    };

    clearDebounce();
    if (immediate || trimmed === '') {
      execute();
    } else {
      debounceTimer = setTimeout(execute, FILES_GEOMETRY.searchDebounceMs);
    }
  }

  function clearSearch({ focusInput = false } = {}) {
    if (searchInputEl) {
      searchInputEl.value = '';
      if (focusInput) searchInputEl.focus({ preventScroll: true });
    }
    applySearchQuery('', { immediate: true });
  }

  function maybeLoadMore() {
    if (detail) return;
    const frame = currentFrame();
    if (!isVisibleNow || hostEl.inert || lastViewMode !== 'ready') return;
    if (!frame || !viewportEl || !frame.hasMore || !frame.nextCursor) return;
    if (frame.loading || frame.loadingMore || frame.error) return;
    const viewBottom = viewportEl.scrollTop + (viewportEl.clientHeight || 440);
    const thresholdPx = FILES_GEOMETRY.prefetchRows * FILES_GEOMETRY.rowH;
    if (virtualModel.totalHeight - viewBottom <= thresholdPx) {
      fetchDirectoryPage(frame, { cursor: frame.nextCursor });
    }
  }

  function selectAndFocusRow(rowIndex, { scrollIntoView = true, focusDom = true } = {}) {
    const frame = currentFrame();
    if (!frame) return false;
    const meta = virtualModel.getRowMeta(rowIndex);
    if (!meta || meta.kind !== 'entry') return false;

    const prevId = frame.selectedEntryId;
    frame.selectedEntryId = meta.entry.entryId;

    if (scrollIntoView && viewportEl) {
      const viewTop = viewportEl.scrollTop;
      const viewH = viewportEl.clientHeight || 440;
      const rowTop = meta.top;
      const rowBottom = rowTop + meta.height;
      if (rowTop < viewTop) {
        viewportEl.scrollTop = rowTop;
      } else if (rowBottom > viewTop + viewH) {
        viewportEl.scrollTop = Math.max(0, rowBottom - viewH);
      }
      frame.scrollTop = viewportEl.scrollTop;
      if (frame.query === '') frame.unfilteredScrollTop = viewportEl.scrollTop;
    }

    // 更新窗口并刷新原/新选中行状态
    renderVirtualWindow(false);
    if (prevId !== frame.selectedEntryId) {
      const prevIdx = prevId ? virtualModel.findRowIndexByEntryId(prevId) : virtualModel.firstEntryRowIndex();
      const prevEl = mountedNodes.get(prevIdx);
      const prevMeta = prevIdx >= 0 ? virtualModel.getRowMeta(prevIdx) : null;
      if (prevEl && prevMeta) populateRowNode(prevEl, prevIdx, prevMeta, frame);
    }
    const curEl = mountedNodes.get(rowIndex);
    if (curEl) {
      populateRowNode(curEl, rowIndex, meta, frame);
      if (focusDom) {
        try {
          curEl.focus({ preventScroll: true });
        } catch {
          // 忽略聚焦异常
        }
      }
    }
    maybeLoadMore();
    return true;
  }

  // ---- DOM 事件绑定
  guideOverviewBtn?.addEventListener('click', () => {
    onNavigateOverview?.('button');
  });

  btnUpEl?.addEventListener('click', () => {
    navigateParent({ focusList: true });
  });

  btnRefreshEl?.addEventListener('click', () => {
    refreshCurrentDirectory();
  });

  breadcrumbsEl?.addEventListener('click', (ev) => {
    const btn = ev.target instanceof Element ? ev.target.closest('button[data-crumb-index]') : null;
    if (!btn) return;
    const idx = Number(btn.dataset.crumbIndex);
    if (Number.isInteger(idx)) navigateToStackIndex(idx, { focusList: true });
  });

  sortSizeBtn?.addEventListener('click', () => setSort(BROWSE_SORT.SIZE_DESC));
  sortNameBtn?.addEventListener('click', () => setSort(BROWSE_SORT.NAME_ASC));

  searchClearEl?.addEventListener('click', () => {
    clearSearch({ focusInput: true });
  });

  searchInputEl?.addEventListener('compositionstart', () => {
    searchComposing = true;
    clearDebounce();
  });
  searchInputEl?.addEventListener('compositionend', () => {
    searchComposing = false;
    applySearchQuery(searchInputEl.value, { immediate: false });
  });
  searchInputEl?.addEventListener('input', () => {
    const frame = currentFrame();
    if (frame) frame.inputQuery = searchInputEl.value;
    if (searchClearEl) searchClearEl.hidden = searchInputEl.value.length === 0;
    if (searchComposing) return;
    applySearchQuery(searchInputEl.value, { immediate: false });
  });
  searchInputEl?.addEventListener('keydown', (ev) => {
    // IME 组合期绝不触发回车导航或页面快捷键
    if (ev.isComposing || ev.keyCode === 229 || searchComposing) {
      ev.stopPropagation();
      return;
    }
    if (ev.key === 'Escape') return; // 交由全局按设置、AI 详情、文件页的优先级处理
    if (ev.key === 'Enter') {
      ev.preventDefault();
      ev.stopPropagation();
      applySearchQuery(searchInputEl.value, { immediate: true });
      return;
    }
    // 焦点在搜索框时方向键/Home/End/字母键不误触任何页面或列表快捷键
    ev.stopPropagation();
  });

  errorActionsEl?.addEventListener('click', (ev) => {
    const btn = ev.target instanceof Element ? ev.target.closest('button[data-action]') : null;
    if (!btn) return;
    const act = btn.dataset.action;
    if (act === 'error-parent') navigateParent();
    else if (act === 'error-root') navigateToStackIndex(0);
    else if (act === 'error-retry') refreshCurrentDirectory();
    else if (act === 'go-overview') onNavigateOverview?.('button');
  });

  stateEmptyEl?.addEventListener('click', (ev) => {
    const btn = ev.target instanceof Element ? ev.target.closest('button[data-action="clear-search"]') : null;
    if (btn) clearSearch({ focusInput: true });
  });

  viewportEl?.addEventListener('scroll', () => {
    if (!isVisibleNow || viewportEl.hidden) return;
    if (detail) { viewportEl.scrollTop = detail.top; return; }
    const frame = currentFrame();
    if (frame) {
      frame.scrollTop = viewportEl.scrollTop;
      if (frame.query === '') frame.unfilteredScrollTop = viewportEl.scrollTop;
    }
    renderVirtualWindow(false);
    maybeLoadMore();
  }, { passive: true });

  viewportEl?.addEventListener('focus', () => {
    const frame = currentFrame();
    if (!frame || virtualModel.totalRows === 0) return;
    const firstVisible = virtualModel.findRowIndexAtY(viewportEl.scrollTop);
    const idx = firstVisible === virtualModel.fileGroupRowIndex ? firstVisible + 1 : firstVisible;
    if (idx >= 0) {
      selectAndFocusRow(idx, { scrollIntoView: true, focusDom: true });
    }
  });

  canvasEl?.addEventListener('click', (ev) => {
    const target = ev.target instanceof Element ? ev.target : null;
    if (!target) return;
    const enterBtn = target.closest('button[data-action="detail"]');
    const rowEl = target.closest('.files-entry-row');
    if (!rowEl) return;
    const rowIndex = Number(rowEl.dataset.rowIndex);
    const meta = virtualModel.getRowMeta(rowIndex);
    if (!meta || meta.kind !== 'entry') return;
    if (enterBtn) {
      ev.stopPropagation();
      openDetail(meta.entry, rowIndex);
      return;
    }
    selectAndFocusRow(rowIndex, { scrollIntoView: false, focusDom: true });
  });

  canvasEl?.addEventListener('dblclick', (ev) => {
    const rowEl = ev.target instanceof Element ? ev.target.closest('.files-entry-row') : null;
    if (!rowEl) return;
    const rowIndex = Number(rowEl.dataset.rowIndex);
    const meta = virtualModel.getRowMeta(rowIndex);
    if (!meta || meta.kind !== 'entry') return;
    if (isEnterableDir(meta.entry)) {
      enterDirectory(meta.entry, { fromKeyboard: false });
    }
  });

  viewportEl?.addEventListener('keydown', (ev) => {
    if (ev.isComposing || ev.keyCode === 229) return;
    if (ev.ctrlKey || ev.metaKey || ev.altKey) return;
    const frame = currentFrame();
    if (!frame || virtualModel.totalRows === 0) return;

    const focusedRowEl = document.activeElement instanceof Element ? document.activeElement.closest('.files-entry-row') : null;
    const currentIdx = focusedRowEl
      ? Number(focusedRowEl.dataset.rowIndex)
      : frame.selectedEntryId
        ? virtualModel.findRowIndexByEntryId(frame.selectedEntryId)
        : -1;

    if (ev.key === 'ArrowDown') {
      ev.preventDefault();
      ev.stopPropagation();
      const next = virtualModel.nextEntryRowIndex(currentIdx, 1);
      if (next >= 0) selectAndFocusRow(next, { scrollIntoView: true, focusDom: true });
      return;
    }
    if (ev.key === 'ArrowUp') {
      ev.preventDefault();
      ev.stopPropagation();
      const prev = virtualModel.nextEntryRowIndex(currentIdx, -1);
      if (prev >= 0) selectAndFocusRow(prev, { scrollIntoView: true, focusDom: true });
      return;
    }
    if (ev.key === 'Home') {
      ev.preventDefault();
      ev.stopPropagation();
      const first = virtualModel.firstEntryRowIndex();
      if (first >= 0) selectAndFocusRow(first, { scrollIntoView: true, focusDom: true });
      return;
    }
    if (ev.key === 'End') {
      ev.preventDefault();
      ev.stopPropagation();
      const last = virtualModel.lastEntryRowIndex();
      if (last >= 0) selectAndFocusRow(last, { scrollIntoView: true, focusDom: true });
      return;
    }
    if (ev.key === 'PageDown' || ev.key === 'PageUp') {
      ev.preventDefault();
      ev.stopPropagation();
      const pageRows = Math.max(1, Math.floor((viewportEl.clientHeight || 440) / FILES_GEOMETRY.rowH));
      const next = virtualModel.nextEntryRowIndex(currentIdx, ev.key === 'PageDown' ? pageRows : -pageRows);
      if (next >= 0) selectAndFocusRow(next, { scrollIntoView: true, focusDom: true });
      return;
    }
    if (ev.key === 'Enter' || ev.key === ' ' || ev.key === 'ArrowRight') {
      ev.preventDefault();
      ev.stopPropagation();
      const idx = currentIdx >= 0 ? currentIdx : virtualModel.firstEntryRowIndex();
      if (idx < 0) return;
      const meta = virtualModel.getRowMeta(idx);
      if (!meta || meta.kind !== 'entry') return;
      if (ev.key === 'ArrowRight') enterDirectory(meta.entry, { fromKeyboard: true });
      else openDetail(meta.entry, idx);
    }
  });

  // ---- 主同步循环（保持热路径 O(1) 零多余 DOM 读写）
  let lastGuideSignature = '';

  function setModeUi(mode, ctx) {
    const guideSig = mode === 'no_scan' ? `no_scan:${ctx?.reason || ''}` : mode;
    if (mode === lastViewMode && guideSig === lastGuideSignature) return;
    lastViewMode = mode;
    lastGuideSignature = guideSig;

    const showReady = mode === 'ready';
    const showGuide = mode === 'no_scan' || mode === 'preparing';

    headerActionsEl.hidden = !showReady;
    breadcrumbsEl.hidden = !showReady;
    subCaptionEl.hidden = !showGuide;
    guideCardEl.hidden = !showGuide;
    toolbarEl.hidden = !showReady;
    tableHeadEl.hidden = !showReady;
    bodyPanelEl.hidden = !showReady;
    footerEl.hidden = !showReady;

    if (mode === 'no_scan') {
      const isScanning = ctx && ctx.reason === 'scanning';
      subCaptionEl.textContent = isScanning
        ? '当前磁盘正在扫描，完成后可在此只读浏览目录结构'
        : '尚无已完成的扫描结果';
      guideTitleEl.textContent = '先回空间概览完成扫描再浏览';
      guideDescEl.textContent = isScanning
        ? '当前扫描尚未完成，请返回空间概览查看进度；本页不会自动启动或重扫磁盘。'
        : '文件浏览基于当前盘最近一次已完成的扫描快照进行只读展示，不会在此页自动启动扫描。';
      guideOverviewBtn.hidden = false;
    } else if (mode === 'preparing') {
      subCaptionEl.textContent = '正在准备目录快照…';
      guideTitleEl.textContent = '正在整理目录快照';
      guideDescEl.textContent = '扫描容量已完成，正在等待目录索引就绪，马上即可浏览。';
      guideOverviewBtn.hidden = false;
    }
  }

  function sync({ activePage, alpha, visible, metrics, bottomBarVisible = false }) {
    // 退场仅淡出原图层，停止交互、搜索和续拉，不影响下一页焦点。
    const show = Boolean(visible && alpha > 0.003 && (activePage === 'files' || isVisibleNow));
    if (detail && (!show || activePage !== 'files')) closeDetail(false);
    if (detail?.target && !matchesCard(detail.target)) invalidateDetail('分析结果已更新，详情已关闭');
    if (!show) {
      if (isVisibleNow) {
        saveCurrentFrameScroll();
        if (hostEl.contains(document.activeElement)) {
          document.activeElement.blur();
        }
        hostEl.hidden = true;
        clearDebounce();
        searchComposing = false;
        isVisibleNow = false;
        lastAlpha = 0;
        lastViewMode = 'hidden';
        lastGuideSignature = '';
      }
      return;
    }

    if (!isVisibleNow) {
      hostEl.hidden = false;
      isVisibleNow = true;
    }

    if (hostEl.inert !== (activePage !== 'files')) {
      hostEl.inert = activePage !== 'files';
      if (hostEl.inert) clearDebounce();
      else lastViewMode = 'hidden';
    }
    const sc = metrics && Number.isFinite(metrics.viewScale) && metrics.viewScale > 0 ? metrics.viewScale : 1;
    const clampedAlpha = Math.max(0, Math.min(1, Number(alpha) || 0));
    if (Math.abs(clampedAlpha - lastAlpha) > 0.001) {
      lastAlpha = clampedAlpha;
      hostEl.style.opacity = clampedAlpha >= 0.999 ? '1' : clampedAlpha.toFixed(4);
      if (surfaceEl) surfaceEl.style.pointerEvents = clampedAlpha >= 0.9 ? 'auto' : 'none';
      const dy = clampedAlpha >= 0.999 ? 0 : (1 - clampedAlpha) * 8;
      if (stageEl) {
        const useScale = Math.abs(sc - 1) > 1e-4;
        stageEl.style.transform = useScale
          ? `scale(${sc}) translateY(${dy.toFixed(2)}px)`
          : dy > 0.01
            ? `translateY(${dy.toFixed(2)}px)`
            : 'none';
      }
      lastScale = sc;
    } else if (Math.abs(sc - lastScale) > 1e-4) {
      lastScale = sc;
      if (stageEl) {
        stageEl.style.transform = Math.abs(sc - 1) > 1e-4 ? `scale(${sc})` : 'none';
      }
    }

    const bb = Boolean(bottomBarVisible);
    if (bb !== lastBottomBar) {
      lastBottomBar = bb;
      hostEl.dataset.bottomBar = bb ? '1' : '0';
      if (lastViewMode === 'ready') renderVirtualWindow();
    }

    if (hostEl.inert) return;
    const ctx = getScanContext ? getScanContext() : null;
    if (!ctx || !ctx.ready) {
      if (currentSlotKey !== '') {
        currentSlotKey = '';
        resetSlotState();
      }
      setModeUi(ctx?.preparing ? 'preparing' : 'no_scan', ctx);
      return;
    }

    const nextSlotKey = `${ctx.scanId}|${ctx.generation || 0}|${normRoot(ctx.root)}|${ctx.volumeIdentity || ''}`;
    if (nextSlotKey !== currentSlotKey) {
      currentSlotKey = nextSlotKey;
      resetSlotState();
      boundScanId = ctx.scanId;
      boundGeneration = ctx.generation ?? null;
      boundRoot = ctx.root || '';
      const rootName = ctx.root || '根目录';
      stack = [makeStackFrame({ name: rootName, token: null, parentToken: null, sort: currentSort })];
      setModeUi('ready', ctx);
      fetchDirectoryPage(stack[0], { cursor: null, restoreScrollTop: 0 });
      return;
    }

    // 同一扫描槽从别的页面切回：恢复展示并确保虚拟窗口同步
    if (lastViewMode !== 'ready') {
      setModeUi('ready', ctx);
      const frame = currentFrame();
      refreshView(true);
      if (frame && viewportEl) {
        viewportEl.scrollTop = Math.max(0, frame.scrollTop || 0);
        renderVirtualWindow(false);
      }
      if (frame && frame.inputQuery.trim() !== frame.query) applySearchQuery(frame.inputQuery);
    }
  }

  function handleKeyDown(ev) {
    if (!isVisibleNow || hostEl.inert) return false;
    if (ev.isComposing || ev.keyCode === 229 || searchComposing) return false;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      if (hostEl.contains(document.activeElement)) {
        document.activeElement.blur();
      }
      onNavigateOverview?.('escape');
      return true;
    }
    return false;
  }

  function getSnapshot() {
    const frame = currentFrame();
    const loadedCount = frame ? frame.folders.length + frame.files.length : 0;
    return {
      visible: isVisibleNow,
      viewMode: lastViewMode,
      detailEntryId: detail?.entry.entryId || null,
      slotKey: currentSlotKey,
      scanId: boundScanId,
      generation: boundGeneration,
      snapshotVersion: boundSnapshotVersion,
      root: boundRoot,
      sort: currentSort,
      stackDepth: stack.length,
      breadcrumbs: stack.map((f) => ({ name: f.name, token: f.token, query: f.query, scrollTop: Math.round(f.scrollTop || 0) })),
      currentToken: frame ? frame.token : null,
      parentToken: frame ? frame.parentToken : null,
      query: frame ? frame.query : '',
      inputQuery: frame ? frame.inputQuery : '',
      searchComposing,
      loadedCount,
      foldersCount: frame ? frame.folders.length : 0,
      filesCount: frame ? frame.files.length : 0,
      totalEntries: frame ? frame.totalEntries : null,
      matchedEntries: frame ? frame.matchedEntries : null,
      unreadableEntries: frame ? frame.unreadableEntries : 0,
      hasMore: Boolean(frame && frame.hasMore),
      loading: Boolean(frame && frame.loading),
      loadingMore: Boolean(frame && frame.loadingMore),
      error: frame && frame.error ? { ...frame.error } : null,
      selectedEntryId: frame ? frame.selectedEntryId : null,
      scrollTop: viewportEl ? Math.round(viewportEl.scrollTop) : 0,
      totalVirtualRows: virtualModel.totalRows,
      totalVirtualHeight: virtualModel.totalHeight,
      visibleRowCount: lastVisibleCount,
      mountedRowCount: lastMountedCount,
      renderRange: lastRenderStart >= 0 ? [lastRenderStart, lastRenderEnd] : null,
      overscan: FILES_GEOMETRY.overscan,
      requestSeq: activeRequestSeq,
      staleResponsesDropped,
      resultStatsText: resultStatsEl ? resultStatsEl.textContent : '',
    };
  }

  return {
    sync,
    handleDetailKey, invalidateDetail, handleKeyDown,
    getSnapshot,
  };
}
