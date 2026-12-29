// 真实端 R2 只读系统回收站预览页控制器：
// - 数据源严格限定为 R1 `recycle_preview(driveKey, volumeIdentity, requestId)`（系统回收站 · 此盘预览），
//   零写操作、零还原/删除/清空入口、不读应用日志、不修改扫描/AI 状态、不预取、不自动轮询；
// - 几何对齐 Demo 回收页（x=56..1224、统计卡 876,100,348×106、搜索 56,214,452×42、表头 y=274 h=34、行高 84）；
// - 统计与明细独立成败与独立重试（重试仅重发 recycle_preview 三元组）；
// - 仅可靠零统计且空明细才渲染此盘为空；0 条但总量非零渲染统计卡 +「明细暂不可用」；
// - 触达 80 条上限或 mayBeTruncated 时明示「仅显示前 80 条预览」，checkedCount=null 时不编造已检查数；
// - 预览内搜索纯前端防抖过滤（大小写不敏感按 R1 归一），零后端调用，无「可还原/已还原」假筛选；
// - 长原路径自然折行完整展示，绝不裁成误读路径；行内零操作按钮，状态仅标「预览」；
// - 同盘同请求会话内跨页往返保留搜索词与滚动位置；离页取消在途请求并丢弃迟包；换盘/换卷清栈重拉。

import {
  RECYCLE_PREVIEW_LIMITS,
  RECYCLE_PREVIEW_SOURCE,
  createRecyclePreviewSession,
} from './bridge.js';
import { PAGE } from './demo/layout.js';
import { fmtInt } from './flow.js';

export const RECYCLE_GEOMETRY = Object.freeze({
  stageW: 1280,
  stageH: 800,
  x0: PAGE.x0, // 56
  x1: PAGE.x1, // 1224
  contentW: PAGE.x1 - PAGE.x0, // 1168
  titleY: PAGE.titleY, // 150
  subY: PAGE.subY, // 180
  card: Object.freeze({ ...PAGE.card }), // { x: 876, y: 100, w: 348, h: 106 }
  search: Object.freeze({ ...PAGE.search }), // { x: 56, y: 214, w: 452, h: 42 }
  chipsX: PAGE.chipsX, // 528
  listY: PAGE.listY, // 274
  headH: PAGE.headH, // 34
  rowH: PAGE.rowHBig, // 84
  searchDebounceMs: 180,
  col: Object.freeze({
    iconCenter: PAGE.col.icon, // 124
    name: PAGE.col.name, // 152
    sizeRight: PAGE.col.size, // 716
    attribution: PAGE.col.tag, // 746
    deletedAt: PAGE.col.state, // 930
    statusRight: PAGE.col.act, // 1200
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
  installer: new Set(['msi', 'msix', 'appx', 'msu', 'exe']),
  doc: new Set(['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'md', 'csv', 'rtf', 'odt', 'ods', 'epub']),
  log: new Set(['log', 'tmp', 'temp', 'bak', 'dmp', 'cache', 'old']),
});

const SVG_ICONS = Object.freeze({
  bin:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4.5 7h15"/><path d="M9.5 4h5"/><path d="M6.8 7l1 12.2A2 2 0 0 0 9.8 21h4.4a2 2 0 0 0 2-1.8l1-12.2"/><path d="M10.2 11v5.8M13.8 11v5.8"/></svg>',
  folder:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7.2A2.2 2.2 0 0 1 5.2 5h4.1l2 2.2h7.5A2.2 2.2 0 0 1 21 9.4v8.4A2.2 2.2 0 0 1 18.8 20H5.2A2.2 2.2 0 0 1 3 17.8V7.2Z"/></svg>',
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
  doc:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5L14 3.5Z"/><path d="M14 3.5v5h5"/><path d="M8.5 13h7M8.5 16.5h5"/></svg>',
  log:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path d="M12 7.8V12l3 2"/></svg>',
  file:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5L14 3.5Z"/><path d="M14 3.5v5h5"/></svg>',
  search:
    '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="9" r="5.6"/><path d="m13.4 13.4 3.4 3.4"/></svg>',
  clear:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="m4.5 4.5 7 7m0-7-7 7"/></svg>',
  warn:
    '<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="10" cy="10" r="7.5"/><path d="M10 6.5v4.3"/><circle cx="10" cy="13.8" r="0.8" fill="currentColor" stroke="none"/></svg>',
  info:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="8" cy="8" r="6.2"/><path d="M8 7.2v3.6"/><circle cx="8" cy="5.1" r="0.65" fill="currentColor" stroke="none"/></svg>',
  refresh:
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.35-3.42"/><path d="M13 3.3v2.7h-2.7"/></svg>',
});

function inferIconKey(name) {
  const s = String(name || '').trim();
  const dot = s.lastIndexOf('.');
  if (dot <= 0 || dot === s.length - 1) return { icon: 'folder', tone: 'folder' };
  const ext = s.slice(dot + 1).toLowerCase();
  if (EXT_GROUPS.archive.has(ext) || EXT_GROUPS.diskImage.has(ext)) return { icon: 'archive', tone: 'archive' };
  if (EXT_GROUPS.image.has(ext)) return { icon: 'image', tone: 'media' };
  if (EXT_GROUPS.video.has(ext)) return { icon: 'video', tone: 'media' };
  if (EXT_GROUPS.audio.has(ext)) return { icon: 'audio', tone: 'media' };
  if (EXT_GROUPS.installer.has(ext)) return { icon: 'package', tone: 'app' };
  if (EXT_GROUPS.doc.has(ext)) return { icon: 'doc', tone: 'doc' };
  if (EXT_GROUPS.log.has(ext)) return { icon: 'log', tone: 'log' };
  return { icon: 'file', tone: 'file' };
}

/** 严格按 R1 字节语义格式化：null/undefined → 「大小未知」，真实 0 → 「0 B」。 */
export function formatRecycleSize(sizeBytes) {
  if (sizeBytes === null || sizeBytes === undefined) {
    return { unknown: true, num: '大小未知', unit: '', text: '大小未知' };
  }
  const b = Number(sizeBytes);
  if (!Number.isFinite(b) || b < 0) {
    return { unknown: true, num: '大小未知', unit: '', text: '大小未知' };
  }
  if (b === 0) return { unknown: false, num: '0', unit: 'B', text: '0 B' };
  if (b < KIB) {
    const n = String(Math.trunc(b));
    return { unknown: false, num: n, unit: 'B', text: `${n} B` };
  }
  if (b < MIB) {
    const n = (b / KIB).toFixed(1);
    return { unknown: false, num: n, unit: 'KB', text: `${n} KB` };
  }
  if (b < GIB) {
    const n = (b / MIB).toFixed(1);
    return { unknown: false, num: n, unit: 'MB', text: `${n} MB` };
  }
  if (b < TIB) {
    const n = (b / GIB).toFixed(1);
    return { unknown: false, num: n, unit: 'GB', text: `${n} GB` };
  }
  const n = (b / TIB).toFixed(2);
  return { unknown: false, num: n, unit: 'TB', text: `${n} TB` };
}

/** 严格按 R1 时间语义格式化：null/undefined → 「删除时间未知」，合法 Unix 毫秒 → YYYY-MM-DD HH:MM。 */
export function formatRecycleDeletedAt(deletedAtMs) {
  if (deletedAtMs === null || deletedAtMs === undefined) {
    return { unknown: true, text: '删除时间未知' };
  }
  const n = Number(deletedAtMs);
  if (!Number.isFinite(n) || n < 0) {
    return { unknown: true, text: '删除时间未知' };
  }
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) {
    return { unknown: true, text: '删除时间未知' };
  }
  const pad2 = (v) => String(v).padStart(2, '0');
  return {
    unknown: false,
    text: `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`,
  };
}

/** R1 大小写不敏感归一化查询口径（Unicode NFC + 小写化），纯前端过滤已加载的 ≤80 条预览。 */
export function normalizeRecycleSearchText(raw) {
  const s = String(raw ?? '').trim();
  if (!s) return '';
  return typeof s.normalize === 'function' ? s.normalize('NFC').toLowerCase() : s.toLowerCase();
}

function isFixedDriveKind(kind) {
  const s = String(kind ?? '').trim();
  if (!s) return true;
  return /^(固定盘|本地磁盘|本地固定盘|fixed|local)$/i.test(s);
}

function formatRetentionMeta(preview, { includeOnlyPrefix = false } = {}) {
  if (!preview || preview.status !== 'ok') return '';
  const retained = Number.isInteger(preview.retainedCount) ? preview.retainedCount : 0;
  const retainedLimit = Number.isInteger(preview.retainedLimit)
    ? preview.retainedLimit
    : RECYCLE_PREVIEW_LIMITS.MAX_RETAINED;
  const checkedLimit = Number.isInteger(preview.checkedLimit)
    ? preview.checkedLimit
    : RECYCLE_PREVIEW_LIMITS.MAX_CHECKED;
  const prefix = includeOnlyPrefix ? '仅报预览口径 · ' : '';
  if (preview.checkedCount !== null && preview.checkedCount !== undefined) {
    return `${prefix}已保留 ${fmtInt(retained)} / ${fmtInt(retainedLimit)} 条 · 已检查 ${fmtInt(preview.checkedCount)} / ${fmtInt(checkedLimit)} 条`;
  }
  // R1 契约：checkedCount 为 null 时绝不编造已检查数，仅报保留数与上限口径
  return `${prefix}已保留 ${fmtInt(retained)} 条（保留上限 ${fmtInt(retainedLimit)} · 检查上限 ${fmtInt(checkedLimit)}）`;
}

function formatTruncationNotice(preview) {
  if (!preview || preview.status !== 'ok') return '';
  const shouldWarn = Boolean(
    preview.hitRetainedLimit || preview.hitCheckedLimit || preview.truncated || preview.mayBeTruncated,
  );
  if (!shouldWarn) return '';
  const retainedLimit = Number.isInteger(preview.retainedLimit)
    ? preview.retainedLimit
    : RECYCLE_PREVIEW_LIMITS.MAX_RETAINED;
  const checkedLimit = Number.isInteger(preview.checkedLimit)
    ? preview.checkedLimit
    : RECYCLE_PREVIEW_LIMITS.MAX_CHECKED;
  if (preview.checkedCount !== null && preview.checkedCount !== undefined) {
    const suffix = preview.hitCheckedLimit
      ? `已检查 ${fmtInt(preview.checkedCount)} / ${fmtInt(checkedLimit)} 条（触达上限）`
      : `已检查 ${fmtInt(preview.checkedCount)} 条（检查上限 ${fmtInt(checkedLimit)}）`;
    return `仅显示前 ${fmtInt(retainedLimit)} 条预览 · ${suffix}`;
  }
  // checkedCount 为 null 时绝不编造已检查数，仅明示保留上限与检查上限口径
  return `仅显示前 ${fmtInt(retainedLimit)} 条预览 · 检查上限 ${fmtInt(checkedLimit)} 条`;
}

function topErrorCopy(err, driveLetter) {
  const code = err?.code || 'io_error';
  const letterText = driveLetter || '当前磁盘';
  if (code === 'unsupported_drive') {
    return {
      cardMain: '非固定盘暂不支持',
      cardMeta: '仅支持本地固定磁盘的系统回收站只读预览',
      title: `${letterText} 不是本地固定盘，暂不支持系统回收站预览`,
      detail:
        err?.message ||
        '系统回收站只读预览仅支持本地固定磁盘，不支持可移动盘、网络驱动器或光驱。',
      retryable: false,
      retryLabel: '',
    };
  }
  if (code === 'drive_offline') {
    return {
      cardMain: '磁盘已离线',
      cardMeta: '无法访问此盘系统回收站，请返回概览确认',
      title: `${letterText} 已离线或暂不可访问`,
      detail: err?.message || '当前磁盘离线或未就绪，无法读取系统回收站只读预览。',
      retryable: true,
      retryLabel: '重试读取',
    };
  }
  if (code === 'volume_changed' || code === 'stale') {
    return {
      cardMain: '磁盘卷已变化',
      cardMeta: '旧预览已失效，请返回概览重新确认磁盘',
      title: `${letterText} 卷身份已变化，当前预览已失效`,
      detail:
        err?.message ||
        '检测到该盘符已更换存储卷或状态过期，已拦截旧预览结果。请返回空间概览重新确认磁盘，或重新预览。',
      retryable: true,
      retryLabel: '重新预览',
    };
  }
  if (code === 'unsupported') {
    return {
      cardMain: '当前环境不可用',
      cardMeta: '请在桌面端运行以查看系统回收站只读预览',
      title: '当前环境暂不支持系统回收站只读预览',
      detail: err?.message || '非 Tauri 桌面运行时，无法读取系统回收站只读元数据。',
      retryable: false,
      retryLabel: '',
    };
  }
  return {
    cardMain: '总量未知',
    cardMeta: '系统回收站只读预览读取失败',
    title: '无法读取系统回收站只读预览',
    detail: err?.message || '读取系统回收站预览失败，请重试或返回空间概览。',
    retryable: err?.retryable !== false,
    retryLabel: '重试读取',
  };
}

export function createRecyclePageController({
  hostEl,
  getDriveContext,
  onNavigateOverview,
  sessionFactory = createRecyclePreviewSession,
}) {
  if (!hostEl) {
    return {
      sync: () => {},
      handleKeyDown: () => false,
      onDriveSwitch: () => {},
      onVolumeChange: () => {},
      onDriveOffline: () => {},
      getSnapshot: () => null,
    };
  }

  const session = sessionFactory();

  // ---- 状态（仅当前活动盘会话，换盘即清栈）
  let currentSlotKey = '';
  let loadedSlotKey = '';
  let boundDriveKey = '';
  let boundVolumeIdentity = '';
  let boundDriveLabel = '';
  let boundDriveLetter = '';
  let boundRoot = '';
  let loading = false;
  let loaded = false;
  let lastRequestId = null;
  let previewData = null; // R1 normalizeRecyclePreview 后的结构
  let topError = null; // 顶层错误（unsupported_drive / drive_offline / volume_changed / stale / unsupported / io_error）
  let query = '';
  let inputQuery = '';
  let searchComposing = false;
  let debounceTimer = null;
  let savedScrollTop = 0;
  let unfilteredScrollTop = 0;
  let selectedRowIndex = -1;
  let filteredEntries = [];
  let isVisibleNow = false;
  let lastAlpha = -1;
  let lastScale = -1;
  let lastBottomBar = false;
  let currentViewMode = 'hidden'; // 'hidden' | 'loading' | 'ready' | 'empty' | 'entries_unavailable' | 'preview_error' | 'error'

  // ---- 构建静态 DOM 骨架（一次建好，严格对齐 Demo 回收页几何）
  hostEl.innerHTML = `
    <div class="recycle-stage">
      <div class="recycle-surface">
        <header class="recycle-header">
          <div class="recycle-title-row">
            <h1 class="recycle-title">回收记录</h1>
            <span class="recycle-readonly-badge">只读预览</span>
          </div>
          <p id="recycle-sub-caption" class="recycle-sub-caption"></p>
          <p id="recycle-sub-note" class="recycle-sub-note">仅展示当前固定盘的系统回收站只读预览，不提供还原、删除或清空操作</p>
        </header>

        <section id="recycle-stats-card" class="recycle-stats-card" aria-label="系统回收站此盘统计">
          <div class="recycle-stats-top">
            <span id="recycle-stats-kicker" class="recycle-stats-kicker">系统回收站 · 此盘预览</span>
            <div class="recycle-stats-right">
              <span id="recycle-stats-drive" class="recycle-stats-drive"></span>
              <button id="recycle-stats-retry" class="recycle-inline-retry" type="button" data-action="retry-stats" hidden>
                <span class="recycle-btn-icon">${SVG_ICONS.refresh}</span>
                <span>重试统计</span>
              </button>
            </div>
          </div>
          <div id="recycle-stats-total" class="recycle-stats-total" aria-live="polite">正在读取预览…</div>
          <div id="recycle-stats-meta" class="recycle-stats-meta"></div>
        </section>

        <div id="recycle-toolbar" class="recycle-toolbar">
          <div id="recycle-search-box" class="recycle-search-box">
            <span class="recycle-search-icon" aria-hidden="true">${SVG_ICONS.search}</span>
            <input
              id="recycle-search-input"
              class="recycle-search-input"
              type="text"
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
              placeholder="在预览中搜索"
              aria-label="在预览中搜索"
            />
            <button id="recycle-search-clear" class="recycle-search-clear" type="button" aria-label="清除搜索" title="清除搜索" hidden>
              ${SVG_ICONS.clear}
            </button>
          </div>
          <div id="recycle-truncation-notice" class="recycle-truncation-notice" role="status" hidden>
            <span class="recycle-trunc-icon" aria-hidden="true">${SVG_ICONS.info}</span>
            <span id="recycle-truncation-text" class="recycle-trunc-text"></span>
          </div>
          <div id="recycle-result-stats" class="recycle-result-stats" aria-live="polite"></div>
        </div>

        <div id="recycle-table-head" class="recycle-table-head" aria-hidden="true">
          <span class="recycle-col-head recycle-col-name">名称 / 原位置</span>
          <span class="recycle-col-head recycle-col-size">大小</span>
          <span class="recycle-col-head recycle-col-attr">归属</span>
          <span class="recycle-col-head recycle-col-time">删除时间</span>
          <span class="recycle-col-head recycle-col-state">状态</span>
        </div>

        <div id="recycle-body-panel" class="recycle-body-panel">
          <div id="recycle-error-banner" class="recycle-error-banner" role="alert" hidden>
            <span class="recycle-error-icon" aria-hidden="true">${SVG_ICONS.warn}</span>
            <div class="recycle-error-copy">
              <strong id="recycle-error-title" class="recycle-error-title"></strong>
              <span id="recycle-error-msg" class="recycle-error-msg"></span>
            </div>
            <div id="recycle-error-actions" class="recycle-error-actions"></div>
          </div>

          <div id="recycle-list-viewport" class="recycle-list-viewport" role="listbox" aria-label="系统回收站只读预览列表" tabindex="-1" hidden>
            <div id="recycle-list-rows" class="recycle-list-rows"></div>
            <div id="recycle-search-tail" class="recycle-search-tail" hidden></div>
          </div>

          <div id="recycle-state-panel" class="recycle-state-panel" aria-live="polite" hidden></div>
        </div>

        <footer id="recycle-footer" class="recycle-footer">
          <span id="recycle-footer-text" class="recycle-footer-text">只读元数据预览 · 不提供还原、删除或清空 · 不读取应用日志 · 按 Esc 返回空间概览</span>
          <span id="recycle-footer-extra" class="recycle-footer-extra"></span>
        </footer>
      </div>
    </div>
  `;

  const stageEl = hostEl.querySelector('.recycle-stage');
  const surfaceEl = hostEl.querySelector('.recycle-surface');
  const subCaptionEl = hostEl.querySelector('#recycle-sub-caption');
  const statsCardEl = hostEl.querySelector('#recycle-stats-card');
  const statsDriveEl = hostEl.querySelector('#recycle-stats-drive');
  const statsRetryBtn = hostEl.querySelector('#recycle-stats-retry');
  const statsTotalEl = hostEl.querySelector('#recycle-stats-total');
  const statsMetaEl = hostEl.querySelector('#recycle-stats-meta');
  const searchInputEl = hostEl.querySelector('#recycle-search-input');
  const searchClearEl = hostEl.querySelector('#recycle-search-clear');
  const truncNoticeEl = hostEl.querySelector('#recycle-truncation-notice');
  const truncTextEl = hostEl.querySelector('#recycle-truncation-text');
  const resultStatsEl = hostEl.querySelector('#recycle-result-stats');
  const errorBannerEl = hostEl.querySelector('#recycle-error-banner');
  const errorTitleEl = hostEl.querySelector('#recycle-error-title');
  const errorMsgEl = hostEl.querySelector('#recycle-error-msg');
  const errorActionsEl = hostEl.querySelector('#recycle-error-actions');
  const viewportEl = hostEl.querySelector('#recycle-list-viewport');
  const rowsHostEl = hostEl.querySelector('#recycle-list-rows');
  const searchTailEl = hostEl.querySelector('#recycle-search-tail');
  const statePanelEl = hostEl.querySelector('#recycle-state-panel');
  const footerExtraEl = hostEl.querySelector('#recycle-footer-extra');

  function clearDebounce() {
    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }
  }

  function resetSessionData() {
    clearDebounce();
    searchComposing = false;
    loading = false;
    loaded = false;
    loadedSlotKey = '';
    lastRequestId = null;
    previewData = null;
    topError = null;
    query = '';
    inputQuery = '';
    savedScrollTop = 0;
    unfilteredScrollTop = 0;
    selectedRowIndex = -1;
    filteredEntries = [];
    if (searchInputEl) searchInputEl.value = '';
    if (searchClearEl) searchClearEl.hidden = true;
    if (viewportEl) viewportEl.scrollTop = 0;
    if (rowsHostEl) rowsHostEl.replaceChildren();
  }

  function invalidateForDriveChange(reason) {
    if (reason === 'drive_switch') session.onDriveSwitch();
    else if (reason === 'volume_changed') session.onVolumeChange();
    else if (reason === 'drive_offline') session.onDriveOffline();
    else session.cancel(reason || 'cancelled');
    currentSlotKey = '';
    resetSessionData();
  }

  function computeFilteredEntries() {
    const entries =
      previewData && previewData.preview && previewData.preview.status === 'ok' && Array.isArray(previewData.preview.entries)
        ? previewData.preview.entries
        : [];
    const normQ = normalizeRecycleSearchText(query);
    if (!normQ) {
      filteredEntries = entries.slice();
      return filteredEntries;
    }
    filteredEntries = entries.filter((entry) => {
      const nameNorm = normalizeRecycleSearchText(entry.name);
      if (nameNorm.includes(normQ)) return true;
      if (entry.originalLocation !== null && entry.originalLocation !== undefined) {
        const locNorm = normalizeRecycleSearchText(entry.originalLocation);
        if (locNorm.includes(normQ)) return true;
      }
      return false;
    });
    return filteredEntries;
  }

  function buildRowElement(entry, index) {
    const row = document.createElement('div');
    row.className = 'recycle-entry-row';
    row.setAttribute('role', 'option');
    row.dataset.rowIndex = String(index);
    const isUnknownOrigin =
      entry.originalLocation === null || entry.attribution === 'original_location_unknown';
    row.dataset.attribution = isUnknownOrigin ? 'original_location_unknown' : 'original_volume';
    if (isUnknownOrigin) row.dataset.unknownOrigin = '1';

    const isSelected = selectedRowIndex === index;
    row.classList.toggle('is-selected', isSelected);
    row.setAttribute('aria-selected', isSelected ? 'true' : 'false');
    row.tabIndex = isSelected || (selectedRowIndex < 0 && index === 0) ? 0 : -1;

    const iconInfo = inferIconKey(entry.name);
    const sizeInfo = formatRecycleSize(entry.sizeBytes);
    const timeInfo = formatRecycleDeletedAt(entry.deletedAt);

    // 1. 图标
    const iconCell = document.createElement('span');
    iconCell.className = 'recycle-cell-icon';
    iconCell.dataset.iconKey = iconInfo.icon;
    iconCell.dataset.tone = iconInfo.tone;
    iconCell.setAttribute('aria-hidden', 'true');
    iconCell.innerHTML = SVG_ICONS[iconInfo.icon] || SVG_ICONS.file;

    // 2. 名称 + 原位置（完整折行展示，绝不省略裁切）
    const mainCell = document.createElement('div');
    mainCell.className = 'recycle-cell-main';

    const nameEl = document.createElement('div');
    nameEl.className = 'recycle-cell-name';
    nameEl.textContent = entry.name;
    nameEl.title = entry.name;

    const pathEl = document.createElement('div');
    pathEl.className = isUnknownOrigin ? 'recycle-cell-path is-unknown' : 'recycle-cell-path';
    if (isUnknownOrigin) {
      pathEl.textContent = '原位置未知';
      pathEl.title = '原位置未知（不可推断可还原）';
    } else {
      const labelSpan = document.createElement('span');
      labelSpan.className = 'recycle-path-prefix';
      labelSpan.textContent = '原位置';
      const valSpan = document.createElement('span');
      valSpan.className = 'recycle-path-value';
      valSpan.textContent = entry.originalLocation;
      pathEl.append(labelSpan, ' ', valSpan);
      pathEl.title = entry.originalLocation;
    }
    mainCell.append(nameEl, pathEl);

    // 3. 大小（null→大小未知，0→0 B）
    const sizeCell = document.createElement('span');
    sizeCell.className = sizeInfo.unknown ? 'recycle-cell-size is-unknown' : 'recycle-cell-size';
    const numSpan = document.createElement('span');
    numSpan.className = 'recycle-size-num';
    numSpan.textContent = sizeInfo.num;
    const unitSpan = document.createElement('span');
    unitSpan.className = 'recycle-size-unit';
    unitSpan.textContent = sizeInfo.unit;
    if (sizeInfo.unit) {
      sizeCell.append(numSpan, ' ', unitSpan);
    } else {
      sizeCell.append(numSpan);
    }

    // 4. 归属徽标（本盘 / 归属未知）
    const attrCell = document.createElement('span');
    attrCell.className = 'recycle-cell-attr';
    const attrBadge = document.createElement('span');
    attrBadge.className = isUnknownOrigin ? 'recycle-attr-badge is-unknown' : 'recycle-attr-badge is-volume';
    attrBadge.dataset.attribution = isUnknownOrigin ? 'original_location_unknown' : 'original_volume';
    attrBadge.textContent = isUnknownOrigin ? '归属未知' : '本盘';
    attrBadge.title = isUnknownOrigin
      ? '原位置缺失，仅由本盘回收站路径归入此盘，不可推断可还原'
      : '原位置路径显式归属当前固定盘';
    attrCell.appendChild(attrBadge);

    // 5. 删除时间（null→删除时间未知）
    const timeCell = document.createElement('span');
    timeCell.className = timeInfo.unknown ? 'recycle-cell-time is-unknown' : 'recycle-cell-time';
    timeCell.textContent = timeInfo.text;

    // 6. 状态（只读决策：严格仅标「预览」，行内无任何操作按钮）
    const stateCell = document.createElement('span');
    stateCell.className = 'recycle-cell-state';
    stateCell.textContent = '预览';

    row.append(iconCell, mainCell, sizeCell, attrCell, timeCell, stateCell);
    return row;
  }

  function renderHeaderAndStatsCard() {
    const driveTitle = boundDriveLetter
      ? `${boundDriveLetter}${boundDriveLabel ? ` ${boundDriveLabel}` : ''}`
      : '当前磁盘';
    subCaptionEl.textContent = `${driveTitle} › 系统回收站 · 此盘预览`;
    statsDriveEl.textContent = boundDriveLetter || '';
    statsDriveEl.hidden = !boundDriveLetter;

    // 默认隐藏统计独立重试按钮，仅 statistics.status === 'error' 时展示
    statsRetryBtn.hidden = true;
    statsRetryBtn.disabled = loading;
    statsCardEl.dataset.statsState = 'loading';
    statsTotalEl.classList.remove('is-error', 'is-muted');

    if (loading && !loaded && !topError) {
      statsTotalEl.textContent = '正在读取预览…';
      statsTotalEl.classList.add('is-muted');
      statsMetaEl.textContent = `保留上限 ${RECYCLE_PREVIEW_LIMITS.MAX_RETAINED} 条 · 检查上限 ${fmtInt(RECYCLE_PREVIEW_LIMITS.MAX_CHECKED)} 条`;
      statsMetaEl.title = statsMetaEl.textContent;
      return;
    }

    if (topError) {
      const info = topErrorCopy(topError, boundDriveLetter);
      statsCardEl.dataset.statsState = topError.code || 'error';
      statsTotalEl.textContent = info.cardMain;
      statsTotalEl.classList.add('is-error');
      statsMetaEl.textContent = info.cardMeta;
      statsMetaEl.title = info.detail;
      return;
    }

    if (!previewData) {
      statsCardEl.dataset.statsState = 'idle';
      statsTotalEl.textContent = '等待读取预览';
      statsTotalEl.classList.add('is-muted');
      statsMetaEl.textContent = '';
      statsMetaEl.title = '';
      return;
    }

    const { statistics, preview, isReliablyEmpty } = previewData;
    if (statistics.status === 'ok') {
      statsCardEl.dataset.statsState = isReliablyEmpty ? 'empty' : 'ok';
      const totalSize = formatRecycleSize(statistics.totalBytes);
      statsTotalEl.textContent = `${totalSize.text} · ${fmtInt(statistics.itemCount)} 项`;
      if (isReliablyEmpty) {
        statsMetaEl.textContent = '此盘系统回收站当前为空';
      } else if (preview.status === 'ok') {
        statsMetaEl.textContent = formatRetentionMeta(preview, { includeOnlyPrefix: false });
      } else {
        statsMetaEl.textContent = '统计已获取 · 预览明细读取失败';
      }
      statsMetaEl.title = statsMetaEl.textContent;
      return;
    }

    // 统计失败：独立文案「总量未知」+ 项数只报已检查/保留口径 + 独立重试按钮
    statsCardEl.dataset.statsState = 'error';
    statsTotalEl.textContent = '总量未知';
    statsTotalEl.classList.add('is-error');
    statsRetryBtn.hidden = false;
    statsRetryBtn.disabled = loading;
    if (preview.status === 'ok') {
      const retLine = formatRetentionMeta(preview, { includeOnlyPrefix: true });
      statsMetaEl.textContent = retLine || '统计查询失败，仅显示预览口径';
    } else {
      statsMetaEl.textContent = statistics.error?.message || '无法查询此盘回收站统计';
    }
    statsMetaEl.title = statistics.error?.message || statsMetaEl.textContent;
  }

  function renderToolbar() {
    const canSearch = Boolean(
      !topError && previewData && previewData.preview && previewData.preview.status === 'ok',
    );
    const totalEntries =
      canSearch && Array.isArray(previewData.preview.entries) ? previewData.preview.entries.length : 0;

    if (searchInputEl && !searchComposing && searchInputEl.value !== inputQuery) {
      searchInputEl.value = inputQuery;
    }
    if (searchInputEl) {
      searchInputEl.disabled = !canSearch || totalEntries === 0;
    }
    if (searchClearEl) {
      searchClearEl.hidden = inputQuery.length === 0;
    }

    // 截断提示（仅在 preview.ok 且未处于可靠空态、触达 80 上限或 mayBeTruncated 时显示）
    const truncText =
      !topError && previewData && !previewData.isReliablyEmpty
        ? formatTruncationNotice(previewData.preview)
        : '';
    if (truncText) {
      truncNoticeEl.hidden = false;
      truncTextEl.textContent = truncText;
      truncNoticeEl.title = truncText;
    } else {
      truncNoticeEl.hidden = true;
      truncTextEl.textContent = '';
      truncNoticeEl.title = '';
    }

    // 右侧计数口径
    if (loading && !loaded) {
      resultStatsEl.textContent = '正在加载…';
    } else if (topError || !previewData) {
      resultStatsEl.textContent = '';
    } else if (previewData.preview.status === 'error') {
      resultStatsEl.textContent = '明细不可用';
    } else if (query !== '') {
      resultStatsEl.textContent = `预览中匹配 ${fmtInt(filteredEntries.length)} / ${fmtInt(totalEntries)} 条`;
    } else {
      resultStatsEl.textContent = `已加载 ${fmtInt(totalEntries)} 条预览`;
    }

    // 页脚附加信息（跨卷跳过/原位置未知统计）
    const extras = [];
    if (previewData && previewData.preview && previewData.preview.status === 'ok') {
      if (Number(previewData.preview.excludedUnknownCount) > 0) {
        extras.push(`已跳过跨卷或归属不明 ${fmtInt(previewData.preview.excludedUnknownCount)} 条`);
      }
      if (Number(previewData.preview.unknownOriginCount) > 0) {
        extras.push(`其中原位置未知 ${fmtInt(previewData.preview.unknownOriginCount)} 条`);
      }
    }
    footerExtraEl.textContent = extras.join(' · ');
  }

  function renderBodyAndStates() {
    // 1) 顶层错误（非固定盘 / 离线 / 换卷 stale / 浏览器降级 / IO 错误）
    if (topError) {
      const info = topErrorCopy(topError, boundDriveLetter);
      currentViewMode = 'error';
      errorBannerEl.hidden = false;
      errorBannerEl.dataset.errorCode = topError.code || 'io_error';
      errorTitleEl.textContent = info.title;
      errorMsgEl.textContent = info.detail;
      errorActionsEl.replaceChildren();

      const backBtn = document.createElement('button');
      backBtn.type = 'button';
      backBtn.className = 'recycle-error-btn is-primary';
      backBtn.dataset.action = 'go-overview';
      backBtn.textContent = '返回空间概览';
      errorActionsEl.appendChild(backBtn);

      if (info.retryable && info.retryLabel) {
        const retryBtn = document.createElement('button');
        retryBtn.type = 'button';
        retryBtn.className = 'recycle-error-btn';
        retryBtn.dataset.action = 'retry-top';
        retryBtn.disabled = loading;
        retryBtn.textContent = loading ? '正在重试…' : info.retryLabel;
        errorActionsEl.appendChild(retryBtn);
      }

      viewportEl.hidden = true;
      statePanelEl.hidden = true;
      searchTailEl.hidden = true;
      return;
    }

    errorBannerEl.hidden = true;
    errorBannerEl.dataset.errorCode = '';

    // 2) 首次加载中
    if (loading && !loaded) {
      currentViewMode = 'loading';
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = false;
      statePanelEl.dataset.state = 'loading';
      statePanelEl.innerHTML = `
        <div class="recycle-state-icon">${SVG_ICONS.bin}</div>
        <div class="recycle-state-title">正在读取此盘系统回收站只读预览…</div>
        <div class="recycle-state-sub">仅读取当前固定盘回收站元数据，不触碰文件内容，不执行任何写操作。</div>
      `;
      return;
    }

    if (!previewData) {
      currentViewMode = 'loading';
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = true;
      return;
    }

    const { statistics, preview, isReliablyEmpty } = previewData;

    // 3) 明细段失败（独立文案 + 独立重试按钮，即使统计可靠零也绝不渲染空站）
    if (preview.status === 'error') {
      currentViewMode = 'preview_error';
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = false;
      statePanelEl.dataset.state = 'preview-error';
      statePanelEl.innerHTML = `
        <div class="recycle-state-icon is-warn">${SVG_ICONS.warn}</div>
        <div class="recycle-state-title">预览明细读取失败</div>
        <div class="recycle-state-sub"></div>
        <div class="recycle-state-actions">
          <button id="recycle-preview-retry" class="recycle-primary-btn" type="button" data-action="retry-preview">重试读取明细</button>
          <button class="recycle-action-btn" type="button" data-action="go-overview">返回空间概览</button>
        </div>
      `;
      const errMsg = preview.error?.message || '无法读取系统回收站预览明细，请重试。';
      const subEl = statePanelEl.querySelector('.recycle-state-sub');
      subEl.textContent =
        statistics.status === 'ok'
          ? `${errMsg}（上方统计卡已单独展示此盘回收站统计，暂不按空回收站处理。）`
          : `${errMsg}（统计与明细均未完整获取，暂不按空回收站处理。）`;
      const retryBtn = statePanelEl.querySelector('#recycle-preview-retry');
      if (retryBtn) {
        retryBtn.disabled = loading;
        if (loading) retryBtn.textContent = '正在重试…';
      }
      return;
    }

    // 4) 仅可靠零统计且空明细才渲染「此盘为空」
    if (isReliablyEmpty) {
      currentViewMode = 'empty';
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = false;
      statePanelEl.dataset.state = 'empty';
      statePanelEl.innerHTML = `
        <div class="recycle-state-icon">${SVG_ICONS.bin}</div>
        <div class="recycle-state-title">此盘系统回收站为空</div>
        <div class="recycle-state-sub">系统统计与只读预览均确认当前固定盘（${boundDriveLetter || '当前盘'}）系统回收站当前无项目。</div>
      `;
      return;
    }

    // 5) 0 条但非可靠空站（例如总量/项数非零、统计失败或触达检查上限）→ 绝不渲染空态，显式报「明细暂不可用」
    const loadedEntries = Array.isArray(preview.entries) ? preview.entries : [];
    if (loadedEntries.length === 0) {
      currentViewMode = 'entries_unavailable';
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = false;
      statePanelEl.dataset.state = 'entries-unavailable';
      statePanelEl.innerHTML = `
        <div class="recycle-state-icon is-warn">${SVG_ICONS.info}</div>
        <div class="recycle-state-title">明细暂不可用</div>
        <div class="recycle-state-sub"></div>
        <div class="recycle-state-actions">
          <button id="recycle-preview-retry" class="recycle-primary-btn" type="button" data-action="retry-preview">重试读取预览</button>
        </div>
      `;
      const subEl = statePanelEl.querySelector('.recycle-state-sub');
      if (statistics.status === 'ok') {
        const totalSize = formatRecycleSize(statistics.totalBytes);
        subEl.textContent = `上方统计显示此盘回收站有 ${fmtInt(statistics.itemCount)} 项（${totalSize.text}），但当前只读预览未获取到本盘明细（可能因检查上限或归属无法确认），暂不按空回收站处理。`;
      } else {
        subEl.textContent = '统计总量未知且当前预览未获取到本盘明细，暂不按空回收站处理，请重试查询。';
      }
      const retryBtn = statePanelEl.querySelector('#recycle-preview-retry');
      if (retryBtn) {
        retryBtn.disabled = loading;
        if (loading) retryBtn.textContent = '正在重试…';
      }
      return;
    }

    // 6) 正常列表态（含预览内前端搜索过滤）
    currentViewMode = 'ready';
    if (selectedRowIndex >= filteredEntries.length) {
      selectedRowIndex = filteredEntries.length > 0 ? 0 : -1;
    }

    if (filteredEntries.length === 0 && query !== '') {
      viewportEl.hidden = true;
      searchTailEl.hidden = true;
      statePanelEl.hidden = false;
      statePanelEl.dataset.state = 'search-empty';
      statePanelEl.innerHTML = `
        <div class="recycle-state-icon">${SVG_ICONS.search}</div>
        <div class="recycle-state-title"></div>
        <div class="recycle-state-sub"></div>
        <div class="recycle-state-actions">
          <button class="recycle-action-btn" type="button" data-action="clear-search">清除搜索</button>
        </div>
      `;
      statePanelEl.querySelector('.recycle-state-title').textContent = `已加载的预览中没有匹配「${query}」的项目`;
      statePanelEl.querySelector('.recycle-state-sub').textContent =
        `预览内搜索仅过滤当前已加载的 ${fmtInt(loadedEntries.length)} 条记录（不请求后端），清除搜索可恢复全部预览。`;
      return;
    }

    statePanelEl.hidden = true;
    viewportEl.hidden = false;

    const frag = document.createDocumentFragment();
    for (let i = 0; i < filteredEntries.length; i++) {
      frag.appendChild(buildRowElement(filteredEntries[i], i));
    }
    rowsHostEl.replaceChildren(frag);

    if (query !== '') {
      searchTailEl.hidden = false;
      searchTailEl.innerHTML = `
        <div class="recycle-search-tail-title"></div>
        <div class="recycle-search-tail-sub">预览内搜索仅过滤已加载的 ≤${RECYCLE_PREVIEW_LIMITS.MAX_RETAINED} 条记录，清除搜索可恢复全部预览。</div>
      `;
      searchTailEl.querySelector('.recycle-search-tail-title').textContent =
        `在已加载的 ${fmtInt(loadedEntries.length)} 条预览中匹配 ${fmtInt(filteredEntries.length)} 条`;
    } else {
      searchTailEl.hidden = true;
    }
  }

  function renderAll({ restoreScroll = null } = {}) {
    computeFilteredEntries();
    renderHeaderAndStatsCard();
    renderToolbar();
    renderBodyAndStates();
    if (restoreScroll !== null && viewportEl && !viewportEl.hidden) {
      viewportEl.scrollTop = Math.max(0, restoreScroll);
      savedScrollTop = viewportEl.scrollTop;
    }
  }

  function selectAndFocusRow(index, { scrollIntoView = true, focusDom = true } = {}) {
    if (index < 0 || index >= filteredEntries.length) return false;
    selectedRowIndex = index;
    const rows = rowsHostEl.children;
    for (let i = 0; i < rows.length; i++) {
      const el = rows[i];
      const on = i === index;
      el.classList.toggle('is-selected', on);
      el.setAttribute('aria-selected', on ? 'true' : 'false');
      el.tabIndex = on ? 0 : -1;
    }
    const target = rows[index];
    if (target) {
      if (scrollIntoView && typeof target.scrollIntoView === 'function') {
        target.scrollIntoView({ block: 'nearest' });
      }
      if (viewportEl) {
        savedScrollTop = viewportEl.scrollTop;
        if (query === '') unfilteredScrollTop = viewportEl.scrollTop;
      }
      if (focusDom) {
        try {
          target.focus({ preventScroll: true });
        } catch {
          // 忽略聚焦异常
        }
      }
    }
    return true;
  }

  function applySearchQuery(rawValue, { immediate = false } = {}) {
    const rawStr = String(rawValue ?? '');
    inputQuery = rawStr;
    if (searchClearEl) searchClearEl.hidden = rawStr.length === 0;

    const execute = () => {
      debounceTimer = null;
      const nextQ = inputQuery.trim();
      if (nextQ === query) {
        renderToolbar();
        return;
      }
      if (query === '' && nextQ !== '' && viewportEl) {
        unfilteredScrollTop = viewportEl.scrollTop;
      }
      query = nextQ;
      selectedRowIndex = -1;
      const targetScroll = nextQ === '' ? unfilteredScrollTop : 0;
      renderAll({ restoreScroll: targetScroll });
    };

    clearDebounce();
    if (immediate || rawStr.trim() === '') {
      execute();
    } else {
      debounceTimer = setTimeout(execute, RECYCLE_GEOMETRY.searchDebounceMs);
    }
  }

  function clearSearch({ focusInput = false } = {}) {
    if (searchInputEl) {
      searchInputEl.value = '';
      if (focusInput) searchInputEl.focus({ preventScroll: true });
    }
    applySearchQuery('', { immediate: true });
  }

  async function requestCurrentDrivePreview(ctx) {
    if (!ctx) return;

    // 1) 非 Tauri 浏览器降级
    if (!ctx.tauriDesktop) {
      session.cancel('unsupported');
      loadedSlotKey = currentSlotKey;
      loading = false;
      loaded = true;
      previewData = null;
      topError = {
        code: 'unsupported',
        message: '非 Tauri 运行时，暂不支持系统回收站只读预览',
        stale: false,
        retryable: false,
        action: 'none',
      };
      renderAll();
      return;
    }

    // 2) 盘列表尚未返回或无可用盘
    if (ctx.loadingDrives) {
      loading = true;
      loaded = false;
      topError = null;
      renderAll();
      return;
    }

    if (!ctx.driveKey) {
      session.cancel('drive_offline');
      loadedSlotKey = currentSlotKey;
      loading = false;
      loaded = true;
      previewData = null;
      topError = {
        code: 'drive_offline',
        message: '未检测到当前可用磁盘，请返回空间概览确认磁盘列表。',
        stale: true,
        retryable: false,
        action: 'refresh_drives',
      };
      renderAll();
      return;
    }

    // 3) 非固定盘前置拦截（同样匹配 R1 unsupported_drive 语义）
    if (!isFixedDriveKind(ctx.kind)) {
      session.cancel('unsupported_drive');
      loadedSlotKey = currentSlotKey;
      loading = false;
      loaded = true;
      previewData = null;
      topError = {
        code: 'unsupported_drive',
        message: `仅支持本地固定磁盘的系统回收站只读预览（当前类型：${ctx.kind}）`,
        stale: false,
        retryable: false,
        action: 'none',
      };
      renderAll();
      return;
    }

    // 4) 缺失有效卷身份（绝不传 'unknown' 给 R1）
    if (!ctx.volumeIdentity || ctx.volumeIdentity === 'unknown') {
      session.cancel('stale');
      loadedSlotKey = currentSlotKey;
      loading = false;
      loaded = true;
      previewData = null;
      topError = {
        code: 'stale',
        message: '当前磁盘卷身份不可用，请返回空间概览刷新磁盘信息。',
        stale: true,
        retryable: false,
        action: 'refresh_drives',
      };
      renderAll();
      return;
    }

    const expectSlotKey = currentSlotKey;
    loading = true;
    topError = null;
    renderAll();

    const res = await session.request({
      driveKey: ctx.driveKey,
      volumeIdentity: ctx.volumeIdentity,
    });

    // 切页/切盘/换卷/被取代的迟包一律丢弃，绝不污染界面状态
    if (!res || res.dropped || currentSlotKey !== expectSlotKey || !isVisibleNow || hostEl.inert) {
      return;
    }

    loading = false;
    loaded = true;
    loadedSlotKey = expectSlotKey;
    lastRequestId = res.requestId || null;

    if (!res.ok || !res.data) {
      previewData = null;
      topError = res.error || {
        code: 'io_error',
        message: '系统回收站只读预览失败，请重试',
        stale: false,
        retryable: true,
        action: 'retry',
      };
      renderAll();
      return;
    }

    topError = null;
    previewData = res.data;
    renderAll({ restoreScroll: query === '' ? unfilteredScrollTop : savedScrollTop });
  }

  function retryCurrentPreview() {
    const ctx = getDriveContext ? getDriveContext() : null;
    if (!ctx) return;
    requestCurrentDrivePreview(ctx);
  }

  // ---- DOM 事件绑定
  statsRetryBtn?.addEventListener('click', () => {
    retryCurrentPreview();
  });

  errorActionsEl?.addEventListener('click', (ev) => {
    const btn = ev.target instanceof Element ? ev.target.closest('button[data-action]') : null;
    if (!btn) return;
    const act = btn.dataset.action;
    if (act === 'go-overview') onNavigateOverview?.('button');
    else if (act === 'retry-top') retryCurrentPreview();
  });

  statePanelEl?.addEventListener('click', (ev) => {
    const btn = ev.target instanceof Element ? ev.target.closest('button[data-action]') : null;
    if (!btn) return;
    const act = btn.dataset.action;
    if (act === 'retry-preview') retryCurrentPreview();
    else if (act === 'go-overview') onNavigateOverview?.('button');
    else if (act === 'clear-search') clearSearch({ focusInput: true });
  });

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
    inputQuery = searchInputEl.value;
    if (searchClearEl) searchClearEl.hidden = searchInputEl.value.length === 0;
    if (searchComposing) return;
    applySearchQuery(searchInputEl.value, { immediate: false });
  });
  searchInputEl?.addEventListener('keydown', (ev) => {
    if (ev.isComposing || ev.keyCode === 229 || searchComposing) {
      ev.stopPropagation();
      return;
    }
    if (ev.key === 'Escape') return; // 交由全局 Esc 优先级处理
    if (ev.key === 'Enter') {
      ev.preventDefault();
      ev.stopPropagation();
      applySearchQuery(searchInputEl.value, { immediate: true });
      return;
    }
    ev.stopPropagation();
  });

  viewportEl?.addEventListener(
    'scroll',
    () => {
      if (!isVisibleNow || viewportEl.hidden) return;
      savedScrollTop = viewportEl.scrollTop;
      if (query === '') unfilteredScrollTop = viewportEl.scrollTop;
    },
    { passive: true },
  );

  rowsHostEl?.addEventListener('click', (ev) => {
    const rowEl = ev.target instanceof Element ? ev.target.closest('.recycle-entry-row') : null;
    if (!rowEl) return;
    const idx = Number(rowEl.dataset.rowIndex);
    if (Number.isInteger(idx)) {
      selectAndFocusRow(idx, { scrollIntoView: false, focusDom: true });
    }
  });

  viewportEl?.addEventListener('keydown', (ev) => {
    if (ev.isComposing || ev.keyCode === 229) return;
    if (ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (filteredEntries.length === 0) return;

    const focusedRow =
      document.activeElement instanceof Element
        ? document.activeElement.closest('.recycle-entry-row')
        : null;
    const cur = focusedRow ? Number(focusedRow.dataset.rowIndex) : selectedRowIndex;

    if (ev.key === 'ArrowDown') {
      ev.preventDefault();
      ev.stopPropagation();
      const next = cur < 0 ? 0 : Math.min(filteredEntries.length - 1, cur + 1);
      selectAndFocusRow(next, { scrollIntoView: true, focusDom: true });
    } else if (ev.key === 'ArrowUp') {
      ev.preventDefault();
      ev.stopPropagation();
      const prev = cur < 0 ? 0 : Math.max(0, cur - 1);
      selectAndFocusRow(prev, { scrollIntoView: true, focusDom: true });
    } else if (ev.key === 'Home') {
      ev.preventDefault();
      ev.stopPropagation();
      selectAndFocusRow(0, { scrollIntoView: true, focusDom: true });
    } else if (ev.key === 'End') {
      ev.preventDefault();
      ev.stopPropagation();
      selectAndFocusRow(filteredEntries.length - 1, { scrollIntoView: true, focusDom: true });
    } else if (ev.key === 'PageDown' || ev.key === 'PageUp') {
      ev.preventDefault();
      ev.stopPropagation();
      const step = Math.max(1, Math.floor((viewportEl.clientHeight || 420) / RECYCLE_GEOMETRY.rowH));
      const next =
        ev.key === 'PageDown'
          ? Math.min(filteredEntries.length - 1, Math.max(0, cur) + step)
          : Math.max(0, (cur < 0 ? 0 : cur) - step);
      selectAndFocusRow(next, { scrollIntoView: true, focusDom: true });
    }
  });

  // ---- 同步主循环（进入 recycle 时才触发 preview；同盘往返保留搜索/滚动；离页立即取消在途请求）
  function sync({ activePage, alpha, visible, metrics, bottomBarVisible = false }) {
    const show = Boolean(visible && alpha > 0.003 && (activePage === 'recycle' || isVisibleNow));
    if (!show) {
      if (isVisibleNow) {
        if (viewportEl && !viewportEl.hidden) {
          savedScrollTop = viewportEl.scrollTop;
          if (query === '') unfilteredScrollTop = viewportEl.scrollTop;
        }
        if (loading) {
          session.cancel('page_leave');
          loading = false;
        }
        if (hostEl.contains(document.activeElement)) {
          document.activeElement.blur();
        }
        hostEl.hidden = true;
        clearDebounce();
        searchComposing = false;
        isVisibleNow = false;
        lastAlpha = 0;
        currentViewMode = 'hidden';
      }
      return;
    }

    if (!isVisibleNow) {
      hostEl.hidden = false;
      isVisibleNow = true;
    }

    const shouldInert = activePage !== 'recycle';
    const becameActiveFromInert = hostEl.inert && !shouldInert;
    if (hostEl.inert !== shouldInert) {
      hostEl.inert = shouldInert;
      if (shouldInert) {
        clearDebounce();
        if (viewportEl && !viewportEl.hidden) {
          savedScrollTop = viewportEl.scrollTop;
          if (query === '') unfilteredScrollTop = viewportEl.scrollTop;
        }
        if (loading) {
          // 切页瞬间立刻中止在途请求，确保随后迟到回包被丢弃并计入 staleResponsesDropped
          session.cancel('page_leave');
          loading = false;
        }
      }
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
    }

    if (hostEl.inert) return;

    const ctx = getDriveContext ? getDriveContext() : null;
    if (!ctx) return;

    const nextSlotKey = ctx.loadingDrives
      ? 'loading_drives'
      : `${ctx.tauriDesktop ? 'tauri' : 'browser'}|${ctx.driveKey || ''}|${ctx.volumeIdentity || ''}|${ctx.kind || ''}`;

    const slotChanged = nextSlotKey !== currentSlotKey;
    if (slotChanged) {
      const hadPrevDrive = Boolean(currentSlotKey && currentSlotKey !== 'loading_drives');
      currentSlotKey = nextSlotKey;
      boundDriveKey = ctx.driveKey || '';
      boundVolumeIdentity = ctx.volumeIdentity || '';
      boundDriveLabel = ctx.driveLabel || '';
      boundDriveLetter = ctx.driveLetter || (boundDriveKey ? `${boundDriveKey}:` : '');
      boundRoot = ctx.root || '';

      if (hadPrevDrive) {
        session.onDriveSwitch();
      }
      resetSessionData();
      requestCurrentDrivePreview(ctx);
      return;
    }

    // 同一盘卷回访：若之前尚未成功落定且当前未在加载（例如上次在途离页取消），补发一次 preview
    if (loadedSlotKey !== currentSlotKey && !loading) {
      requestCurrentDrivePreview(ctx);
      return;
    }

    // 同一盘卷已加载后切回：不重复发 IPC，恢复保留的搜索词与滚动位置（并消费离页前未触发的防抖输入）
    if (loadedSlotKey === currentSlotKey && !loading && (currentViewMode === 'hidden' || becameActiveFromInert)) {
      if (inputQuery.trim() !== query) {
        applySearchQuery(inputQuery, { immediate: true });
      } else {
        renderAll({ restoreScroll: savedScrollTop });
      }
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
    const sess = session.getStats();
    const loadedEntries =
      previewData && previewData.preview && previewData.preview.status === 'ok' && Array.isArray(previewData.preview.entries)
        ? previewData.preview.entries.length
        : 0;
    return {
      visible: isVisibleNow,
      viewMode: currentViewMode,
      slotKey: currentSlotKey,
      loadedSlotKey,
      driveKey: boundDriveKey,
      driveLetter: boundDriveLetter,
      driveLabel: boundDriveLabel,
      volumeIdentity: boundVolumeIdentity,
      root: boundRoot,
      source: previewData ? previewData.source : RECYCLE_PREVIEW_SOURCE,
      readOnly: true,
      loading,
      loaded,
      requestId: lastRequestId,
      isReliablyEmpty: Boolean(previewData && previewData.isReliablyEmpty),
      statistics: previewData ? { ...previewData.statistics } : null,
      preview: previewData
        ? {
            status: previewData.preview.status,
            checkedCount: previewData.preview.checkedCount,
            checkedLimit: previewData.preview.checkedLimit,
            retainedCount: previewData.preview.retainedCount,
            retainedLimit: previewData.preview.retainedLimit,
            excludedUnknownCount: previewData.preview.excludedUnknownCount,
            unknownOriginCount: previewData.preview.unknownOriginCount,
            truncated: previewData.preview.truncated,
            mayBeTruncated: previewData.preview.mayBeTruncated,
            hitCheckedLimit: previewData.preview.hitCheckedLimit,
            hitRetainedLimit: previewData.preview.hitRetainedLimit,
            isPreviewOnly: previewData.preview.isPreviewOnly,
            error: previewData.preview.error ? { ...previewData.preview.error } : null,
          }
        : null,
      error: topError ? { ...topError } : null,
      query,
      inputQuery,
      searchComposing,
      totalLoadedEntries: loadedEntries,
      filteredCount: filteredEntries.length,
      selectedRowIndex,
      scrollTop: viewportEl && !viewportEl.hidden ? Math.round(viewportEl.scrollTop) : Math.round(savedScrollTop),
      sessionStats: sess,
      staleResponsesDropped: sess.staleResponsesDropped,
      cancelledRequests: sess.cancelledRequests,
      statsCardText: statsTotalEl ? statsTotalEl.textContent : '',
      statsMetaText: statsMetaEl ? statsMetaEl.textContent : '',
      truncationNoticeText: truncNoticeEl && !truncNoticeEl.hidden ? truncTextEl.textContent : '',
      resultStatsText: resultStatsEl ? resultStatsEl.textContent : '',
    };
  }

  return {
    sync,
    handleKeyDown,
    onDriveSwitch: () => invalidateForDriveChange('drive_switch'),
    onVolumeChange: () => invalidateForDriveChange('volume_changed'),
    onDriveOffline: () => invalidateForDriveChange('drive_offline'),
    getSnapshot,
  };
}
