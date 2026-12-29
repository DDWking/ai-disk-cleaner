// Tauri 桥接适配层：
// - 在 Tauri WebView 内调用真实后端命令（list_drives / start_scan / stop_scan）、监听扫描事件、调用窗口控制 API；
// - 在普通浏览器（无 window.__TAURI__ / __TAURI_INTERNALS__）中静默降级为纯 demo 演示，绝不抛错。

import { DISK, OTHER_DISK } from './demo/data.js';

/** 获取 Tauri v2 invoke 函数；非 Tauri 环境返回 null。 */
export function getInvoke() {
  if (typeof window === 'undefined') return null;
  if (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === 'function') {
    return (cmd, args = {}) => window.__TAURI__.core.invoke(cmd, args);
  }
  if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === 'function') {
    return (cmd, args = {}) => window.__TAURI_INTERNALS__.invoke(cmd, args);
  }
  return null;
}

/** 是否运行在完整 Tauri v2 桌面壳（withGlobalTauri: true，具备 window/event/core 全局对象）。 */
export function isFullTauriDesktop() {
  if (typeof window === 'undefined') return false;
  return Boolean(window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === 'function');
}

/** 归一化后端 DriveInfo 字段（兼容 camelCase 与 snake_case）。 */
function normalizeDrive(d) {
  if (!d || typeof d !== 'object') return null;
  const key = String(d.key ?? d.letter ?? '').replace(':', '').toUpperCase();
  const totalBytes = Number(d.totalBytes ?? d.total_bytes ?? 0);
  const freeBytes = Number(d.freeBytes ?? d.free_bytes ?? 0);
  const availableBytes = Number(d.availableBytes ?? d.available_bytes ?? freeBytes);
  const rawVol = d.volumeSerial ?? d.volume_serial ?? d.volumeId ?? d.volume_id ?? d.volumeGuid ?? d.volume_guid ?? null;
  const volumeSerial = rawVol != null && String(rawVol).trim() !== '' ? String(rawVol).trim().toUpperCase() : null;
  if (!key || !Number.isFinite(totalBytes) || totalBytes <= 0) return null;
  return {
    key,
    letter: `${key}:`,
    label: String(d.label ?? ''),
    kind: String(d.kind ?? '固定盘'),
    root: String(d.root ?? `${key}:\\`),
    totalBytes,
    freeBytes,
    availableBytes,
    volumeSerial,
  };
}

/**
 * 调用真实后端 list_drives。
 * 返回 { ok, mode: 'tauri' | 'browser-fallback' | 'error', drives, error? }
 * 普通浏览器打开时 mode = 'browser-fallback' 属于预期行为，不报错、不告警弹窗。
 */
export async function fetchRealDrives() {
  const invoke = getInvoke();
  if (!invoke) {
    return {
      ok: false,
      mode: 'browser-fallback',
      drives: null,
      error: 'Tauri API 不存在（普通浏览器静态打开），使用 demo 盘符演示数据',
    };
  }
  try {
    const raw = await invoke('list_drives', {});
    const drives = Array.isArray(raw) ? raw.map(normalizeDrive).filter(Boolean) : [];
    return { ok: true, mode: 'tauri', drives };
  } catch (err) {
    return { ok: false, mode: 'error', drives: null, error: String(err && err.message ? err.message : err) };
  }
}

/**
 * 容量口径（试水约定）：
 * - GB 数值按 1024^3 字节（GiB）折算并四舍五入取整，沿用 demo 的整数「GB」单位显示以保持版式不跳动；
 * - 「共」= GetDiskFreeSpaceExW 的 lpTotalNumberOfBytes（totalBytes，卷总容量）；
 * - 「余」= lpTotalNumberOfFreeBytes（freeBytes，卷总剩余空间）。
 */
export function formatCapacityPair(drive) {
  const toGb = (b) => String(Math.max(0, Math.round(Number(b || 0) / 1073741824)));
  return `共 ${toGb(drive.totalBytes)} GB · 余 ${toGb(drive.freeBytes)} GB`;
}

/**
 * 把真实盘列表映射到 demo 的 DISK / OTHER_DISK 可变对象属性（无需改动 demo 源文件）。
 * 支持通过 activeIndex 指定当前主盘（缺省优先 C:，否则第 0 块盘）；另一块盘取循环下一块。
 */
export function applyRealDrives(drives, activeIndex = -1) {
  if (!Array.isArray(drives) || drives.length === 0) {
    return { applied: false, activeIndex: -1, primary: null, other: null, otherIsReal: false };
  }
  let idx = activeIndex;
  if (idx < 0 || idx >= drives.length) {
    idx = drives.findIndex((d) => d.key === 'C');
    if (idx < 0) idx = 0;
  }
  const primary = drives[idx];
  const other = drives.length > 1 ? drives[(idx + 1) % drives.length] : null;

  DISK.key = primary.key;
  DISK.letter = primary.letter;
  DISK.name = primary.label || primary.kind || '本地磁盘';

  let otherIsReal = false;
  if (other) {
    OTHER_DISK.key = other.key;
    OTHER_DISK.letter = other.letter;
    OTHER_DISK.name = other.label || other.kind || '本地磁盘';
    otherIsReal = true;
  }

  return { applied: true, activeIndex: idx, primary, other, otherIsReal };
}

/** 启动后端真实扫描（调用正式版 dashao_huo::scan::browse；path 缺省时由后端自动选当前主固定盘根）。 */
export async function startRealScan(path = null) {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', ack: null, error: '非 Tauri 运行时' };
  }
  try {
    const args = path != null && String(path).trim() !== '' ? { path: String(path) } : {};
    const ack = await invoke('start_scan', args);
    return { ok: true, mode: 'tauri', ack };
  } catch (err) {
    return { ok: false, mode: 'error', ack: null, error: String(err && err.message ? err.message : err) };
  }
}

/** 停止当前正在运行的真实扫描任务。 */
export async function stopRealScan() {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', stopped: false };
  }
  try {
    const stopped = Boolean(await invoke('stop_scan', {}));
    return { ok: true, mode: 'tauri', stopped };
  } catch (err) {
    return { ok: false, mode: 'error', stopped: false, error: String(err && err.message ? err.message : err) };
  }
}

/** 只读回读后端指定 scanId 的证据登记状态（不触发扫描、不建索引、不发网络请求）。 */
export async function fetchScanEvidenceStatus(scanId) {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', status: null };
  }
  const id = Number(scanId) || 0;
  if (!Number.isFinite(id) || id <= 0) {
    return { ok: false, mode: 'invalid', status: null };
  }
  try {
    const raw = await invoke('get_scan_evidence_status', { scanId: id });
    const status = normalizeScanEvidenceStatus(raw);
    if (!status) {
      return { ok: false, mode: 'unsupported', status: null };
    }
    return { ok: true, mode: 'tauri', status };
  } catch (err) {
    return { ok: false, mode: 'error', status: null, error: String(err && err.message ? err.message : err) };
  }
}

export const BROWSE_SORT = Object.freeze({
  SIZE_DESC: 'size_desc',
  NAME_ASC: 'name_asc',
});

const KNOWN_BROWSE_ERROR_CODES = new Set([
  'stale',
  'not_found',
  'volume_changed',
  'permission_denied',
  'link_blocked',
  'path_outside_root',
  'invalid_token',
  'invalid_cursor',
  'invalid_argument',
  'io_error',
  'unsupported',
]);

/** 归一化后端 BrowseEntry 字段（sizeBytes 严格保留 null，绝不把未知大小强转成 0）。 */
export function normalizeBrowseEntry(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const entryId = String(raw.entryId ?? raw.entry_id ?? '').trim();
  if (!entryId) return null;
  const name = String(raw.name ?? '');
  const isDir = Boolean(raw.isDir ?? raw.is_dir);
  const isLink = Boolean(raw.isLink ?? raw.is_link);
  const rawSize = raw.sizeBytes !== undefined ? raw.sizeBytes : raw.size_bytes;
  let sizeBytes = null;
  if (!isLink && rawSize !== null && rawSize !== undefined && rawSize !== '') {
    const n = Number(rawSize);
    if (Number.isFinite(n) && n >= 0) sizeBytes = Math.trunc(n);
  }
  const rawMtime = raw.mtime !== undefined ? raw.mtime : (raw.mtimeMs !== undefined ? raw.mtimeMs : raw.mtime_ms);
  let mtime = null;
  if (rawMtime !== null && rawMtime !== undefined && rawMtime !== '') {
    const m = Number(rawMtime);
    if (Number.isFinite(m) && m >= 0) mtime = Math.trunc(m);
  }
  const rawExt = raw.ext;
  const ext = !isDir && !isLink && rawExt != null && String(rawExt).trim() !== ''
    ? String(rawExt).trim().toLowerCase()
    : null;
  const rawDirTok = raw.dirToken ?? raw.dir_token ?? null;
  const dirToken = isDir && !isLink && rawDirTok != null && String(rawDirTok).trim() !== ''
    ? String(rawDirTok).trim()
    : null;
  return {
    entryId,
    name,
    isDir,
    isLink,
    sizeBytes,
    mtime,
    ext,
    dirToken,
  };
}

/** 归一化后端 BrowseDirectoryResponse 字段（兼容 camelCase 与 snake_case）。 */
export function normalizeBrowseDirectoryResponse(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const scanId = Number(raw.scanId ?? raw.scan_id ?? 0);
  if (!Number.isFinite(scanId) || scanId <= 0) return null;
  const token = String(raw.token ?? raw.dirToken ?? raw.dir_token ?? '').trim();
  if (!token) return null;
  if (!Array.isArray(raw.items)) return null;

  const generation = Math.max(0, Math.trunc(Number(raw.generation ?? 0) || 0));
  const snapshotVersion = Math.max(0, Math.trunc(Number(raw.snapshotVersion ?? raw.snapshot_version ?? 0) || 0));
  const rawParent = raw.parentToken ?? raw.parent_token ?? null;
  const parentToken = rawParent != null && String(rawParent).trim() !== '' ? String(rawParent).trim() : null;
  const breadcrumbs = Array.isArray(raw.breadcrumbs)
    ? raw.breadcrumbs
        .filter((b) => b && typeof b === 'object' && String(b.token ?? '').trim() !== '')
        .map((b) => ({ name: String(b.name ?? ''), token: String(b.token).trim() }))
    : [];
  const rootLabel = String(raw.rootLabel ?? raw.root_label ?? '');
  const rawSort = String(raw.sort ?? BROWSE_SORT.SIZE_DESC).trim().toLowerCase();
  const sort = rawSort === BROWSE_SORT.NAME_ASC ? BROWSE_SORT.NAME_ASC : BROWSE_SORT.SIZE_DESC;
  const query = String(raw.query ?? '');
  const rawLimit = Number(raw.limit ?? 200);
  const limit = Number.isFinite(rawLimit) ? Math.max(1, Math.min(200, Math.trunc(rawLimit))) : 200;
  const items = raw.items.map(normalizeBrowseEntry).filter(Boolean);
  const totalEntries = Math.max(0, Math.trunc(Number(raw.totalEntries ?? raw.total_entries ?? items.length) || 0));
  const matchedEntries = Math.max(0, Math.trunc(Number(raw.matchedEntries ?? raw.matched_entries ?? items.length) || 0));
  const unreadableEntries = Math.max(0, Math.trunc(Number(raw.unreadableEntries ?? raw.unreadable_entries ?? 0) || 0));
  const rawNext = raw.nextCursor ?? raw.next_cursor ?? null;
  const nextCursor = rawNext != null && String(rawNext).trim() !== '' ? String(rawNext).trim() : null;
  const truncated = Boolean(raw.truncated);
  const rawHasMore = raw.hasMore !== undefined ? raw.hasMore : raw.has_more;
  const hasMore = rawHasMore != null ? Boolean(rawHasMore) : nextCursor !== null;

  return {
    scanId: Math.trunc(scanId),
    generation,
    snapshotVersion,
    token,
    parentToken,
    breadcrumbs,
    rootLabel,
    sort,
    query,
    limit,
    totalEntries,
    matchedEntries,
    unreadableEntries,
    items,
    nextCursor,
    truncated,
    hasMore,
  };
}

/** 归一化后端 browse_directory 错误为结构化对象，旧缓存/旧代错误统一按 stale 收敛而不抛散。 */
export function normalizeBrowseError(err) {
  let obj = err;
  if (typeof err === 'string') {
    const trimmed = err.trim();
    if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
      try {
        obj = JSON.parse(trimmed);
      } catch {
        obj = { message: trimmed };
      }
    } else {
      obj = { message: trimmed };
    }
  } else if (err instanceof Error) {
    const trimmed = String(err.message || '').trim();
    if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
      try {
        obj = JSON.parse(trimmed);
      } catch {
        obj = { message: trimmed };
      }
    } else {
      obj = { message: trimmed || String(err) };
    }
  } else if (!err || typeof err !== 'object') {
    obj = { message: String(err ?? '未知目录查询错误') };
  }

  const rawCode = String(obj.code ?? '').trim().toLowerCase();
  const message = String(obj.message ?? obj.error ?? '目录查询失败').trim() || '目录查询失败';
  if (KNOWN_BROWSE_ERROR_CODES.has(rawCode)) {
    const defaultStale =
      rawCode === 'stale' || rawCode === 'not_found' || rawCode === 'volume_changed' || rawCode === 'invalid_token';
    const defaultAction =
      rawCode === 'volume_changed' || rawCode === 'stale'
        ? 'rescan'
        : rawCode === 'not_found' || rawCode === 'permission_denied' || rawCode === 'link_blocked'
          ? 'parent'
          : rawCode === 'invalid_cursor'
            ? 'reset_cursor'
            : rawCode === 'path_outside_root' || rawCode === 'invalid_token'
              ? 'root'
              : 'retry';
    return {
      code: rawCode,
      message,
      stale: obj.stale != null ? Boolean(obj.stale) : defaultStale,
      action: obj.action != null && String(obj.action).trim() !== '' ? String(obj.action).trim() : defaultAction,
    };
  }

  const lower = message.toLowerCase();
  if (lower.includes('volume') || lower.includes('换卷') || lower.includes('卷身份')) {
    return { code: 'volume_changed', message, stale: true, action: 'rescan' };
  }
  if (lower.includes('stale') || lower.includes('generation') || lower.includes('过期') || lower.includes('失效')) {
    return { code: 'stale', message, stale: true, action: 'rescan' };
  }
  if (lower.includes('not_found') || lower.includes('不存在') || lower.includes('改名')) {
    return { code: 'not_found', message, stale: true, action: 'parent' };
  }
  if (lower.includes('permission') || lower.includes('无权限') || lower.includes('denied')) {
    return { code: 'permission_denied', message, stale: false, action: 'parent' };
  }
  if (lower.includes('cursor') || lower.includes('游标')) {
    return { code: 'invalid_cursor', message, stale: false, action: 'reset_cursor' };
  }
  return { code: 'io_error', message, stale: false, action: 'retry' };
}

/** 只传所在目录票据和不透明行 ID；路径只用于展示。 */
export async function browseDetail({ dirToken, entryId, generation, scanId, snapshotVersion }) {
  const invoke = getInvoke();
  if (!invoke) return { error: { code: 'unsupported', message: '当前环境无法核对详情' } };
  try {
    const raw = await invoke('browse_detail', { dirToken, entryId, generation });
    const entry = normalizeBrowseEntry(raw);
    if (!entry || entry.entryId !== entryId || raw.scanId !== scanId || raw.generation !== generation ||
        raw.snapshotVersion !== snapshotVersion) {
      return { error: { code: 'stale', stale: true, action: 'rescan' } };
    }
    return { data: { ...raw, ...entry } };
  } catch (err) {
    return { error: normalizeBrowseError(err) };
  }
}

/**
 * 调用后端只读目录分页查询 `browse_directory(scanId, generation, dirToken, cursor, limit, query, sort)`。
 * - 不接受前端直传路径：首次调用 `dirToken` 为空定位卷根，子目录只能传后端返回的 `dirToken`；
 * - 旧缓存/旧代 token 或错误均返回结构化 `{ ok: false, error: { code, message, stale, action } }`，绝不抛散未捕获异常。
 */
export async function browseDirectory(params = {}) {
  const invoke = getInvoke();
  if (!invoke) {
    return {
      ok: false,
      mode: 'browser-fallback',
      data: null,
      error: {
        code: 'unsupported',
        message: '非 Tauri 运行时，暂不支持只读目录查询',
        stale: false,
        action: 'none',
      },
    };
  }
  const id = Number(params.scanId ?? params.scan_id ?? 0);
  if (!Number.isFinite(id) || id <= 0) {
    return {
      ok: false,
      mode: 'invalid',
      data: null,
      error: {
        code: 'stale',
        message: '当前扫描快照无效或已过期，请重新扫描',
        stale: true,
        action: 'rescan',
      },
    };
  }
  const hasGen = params.generation !== undefined && params.generation !== null;
  let generation = null;
  if (hasGen) {
    const g = Number(params.generation);
    if (!Number.isFinite(g) || g <= 0) {
      return {
        ok: false,
        mode: 'invalid',
        data: null,
        error: {
          code: 'stale',
          message: '当前目录视图代际已过期，请刷新或重新扫描',
          stale: true,
          action: 'rescan',
        },
      };
    }
    generation = Math.trunc(g);
  }
  const rawToken = params.dirToken ?? params.dir_token ?? null;
  const dirToken = rawToken != null && String(rawToken).trim() !== '' ? String(rawToken).trim() : null;
  const rawCursor = params.cursor ?? null;
  const cursor = rawCursor != null && String(rawCursor).trim() !== '' ? String(rawCursor).trim() : null;
  const rawLimit = params.limit;
  const limit = rawLimit != null && Number.isFinite(Number(rawLimit)) ? Math.max(1, Math.trunc(Number(rawLimit))) : 200;
  const query = params.query != null ? String(params.query) : '';
  const sort = params.sort != null && String(params.sort).trim() !== '' ? String(params.sort).trim() : BROWSE_SORT.SIZE_DESC;

  try {
    const raw = await invoke('browse_directory', {
      scanId: Math.trunc(id),
      generation,
      dirToken,
      cursor,
      limit,
      query,
      sort,
    });
    const data = normalizeBrowseDirectoryResponse(raw);
    if (!data) {
      return {
        ok: false,
        mode: 'error',
        data: null,
        error: {
          code: 'stale',
          message: '目录查询返回结构无效，请刷新重试',
          stale: true,
          action: 'retry',
        },
      };
    }
    if (data.scanId !== Math.trunc(id) || (generation !== null && data.generation !== generation)) {
      return {
        ok: false,
        mode: 'tauri',
        data: null,
        error: {
          code: 'stale',
          message: '目录查询响应与当前扫描轮次或代际不匹配，已按过期处理',
          stale: true,
          action: 'rescan',
        },
      };
    }
    return { ok: true, mode: 'tauri', data, error: null };
  } catch (err) {
    return {
      ok: false,
      mode: 'tauri',
      data: null,
      error: normalizeBrowseError(err),
    };
  }
}

export const RECYCLE_PREVIEW_LIMITS = Object.freeze({
  MAX_CHECKED: 2048,
  MAX_RETAINED: 80,
});

export const RECYCLE_PREVIEW_SOURCE = 'system_recycle_bin_preview';

const KNOWN_RECYCLE_ERROR_CODES = new Set([
  'invalid_argument',
  'drive_offline',
  'unsupported_drive',
  'volume_changed',
  'cancelled',
  'permission_denied',
  'shell_unavailable',
  'stats_unavailable',
  'entries_unavailable',
  'unsupported',
  'stale',
  'io_error',
]);

let recycleRequestSeq = 0;

function normalizeRecycleDriveKey(raw) {
  const s = String(raw ?? '').trim();
  const m = s.match(/^([A-Za-z])(?::(?:\\|\/)?)?$/);
  return m ? m[1].toUpperCase() : '';
}

function normalizeRecycleVolumeIdentity(raw) {
  const s = String(raw ?? '').trim();
  if (!s || s.length > 160 || /[\u0000-\u001f\u007f]/.test(s)) return '';
  if (s.toLowerCase() === 'unknown') return '';
  const colonIdx = s.indexOf(':');
  if (colonIdx > 0) {
    const prefix = s.slice(0, colonIdx).trim();
    const rest = s.slice(colonIdx + 1).trim();
    if (!prefix || !rest) return '';
    if (prefix.toLowerCase() === 'serial') return `serial:${rest.toUpperCase()}`;
    if (prefix.toLowerCase() === 'fallback') return `fallback:${rest}`;
    return `${prefix.toLowerCase()}:${rest}`;
  }
  if (/^[0-9A-Fa-f-]+$/.test(s) && /[0-9A-Fa-f]/.test(s)) {
    return `serial:${s.toUpperCase()}`;
  }
  return '';
}

function toNullableSafeUint(raw) {
  if (raw === null || raw === undefined || raw === '') return null;
  const n = typeof raw === 'number' ? raw : Number(raw);
  if (!Number.isFinite(n) || n < 0) return null;
  const t = Math.trunc(n);
  if (!Number.isSafeInteger(t)) return null;
  return t;
}

/** 归一化后端 recycle_preview 错误为结构化对象，永不抛散。 */
export function normalizeRecycleError(err) {
  let obj = err;
  if (typeof err === 'string') {
    const trimmed = err.trim();
    if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
      try {
        obj = JSON.parse(trimmed);
      } catch {
        obj = { message: trimmed };
      }
    } else {
      obj = { message: trimmed };
    }
  } else if (err instanceof Error) {
    const trimmed = String(err.message || '').trim();
    if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
      try {
        obj = JSON.parse(trimmed);
      } catch {
        obj = { message: trimmed };
      }
    } else {
      obj = { message: trimmed || String(err) };
    }
  } else if (!err || typeof err !== 'object') {
    obj = { message: String(err ?? '系统回收站只读预览失败') };
  }

  const rawCode = String(obj.code ?? '').trim().toLowerCase();
  const message = String(obj.message ?? obj.error ?? '系统回收站只读预览失败').trim() || '系统回收站只读预览失败';
  if (KNOWN_RECYCLE_ERROR_CODES.has(rawCode)) {
    const defaultStale =
      rawCode === 'drive_offline' ||
      rawCode === 'volume_changed' ||
      rawCode === 'cancelled' ||
      rawCode === 'stale';
    const defaultRetryable =
      rawCode !== 'invalid_argument' &&
      rawCode !== 'unsupported_drive' &&
      rawCode !== 'unsupported' &&
      rawCode !== 'cancelled';
    const defaultAction =
      rawCode === 'drive_offline' || rawCode === 'volume_changed'
        ? 'refresh_drives'
        : defaultRetryable
          ? 'retry'
          : 'none';
    return {
      code: rawCode,
      message,
      stale: obj.stale != null ? Boolean(obj.stale) : defaultStale,
      retryable: obj.retryable != null ? Boolean(obj.retryable) : defaultRetryable,
      action: obj.action != null && String(obj.action).trim() !== '' ? String(obj.action).trim() : defaultAction,
    };
  }

  const lower = message.toLowerCase();
  if (lower.includes('volume') || lower.includes('换卷') || lower.includes('卷身份')) {
    return { code: 'volume_changed', message, stale: true, retryable: true, action: 'refresh_drives' };
  }
  if (lower.includes('offline') || lower.includes('离线') || lower.includes('not ready')) {
    return { code: 'drive_offline', message, stale: true, retryable: true, action: 'refresh_drives' };
  }
  if (lower.includes('cancel') || lower.includes('取消') || lower.includes('取代')) {
    return { code: 'cancelled', message, stale: true, retryable: false, action: 'none' };
  }
  if (lower.includes('permission') || lower.includes('denied') || lower.includes('无权限') || lower.includes('拒绝访问')) {
    return { code: 'permission_denied', message, stale: false, retryable: true, action: 'retry' };
  }
  return { code: 'io_error', message, stale: false, retryable: true, action: 'retry' };
}

/** 归一化单条系统回收站预览条目（严格保留 null 语义，绝不编造 0 字节、1970 时间或可还原位置）。 */
export function normalizeRecycleEntry(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const name = String(raw.name ?? '').trim();
  if (!name) return null;

  const rawOrig =
    raw.originalLocation !== undefined
      ? raw.originalLocation
      : raw.original_location !== undefined
        ? raw.original_location
        : raw.folder;
  const originalLocation =
    rawOrig !== null && rawOrig !== undefined && String(rawOrig).trim() !== ''
      ? String(rawOrig).trim()
      : null;

  const rawSize =
    raw.sizeBytes !== undefined ? raw.sizeBytes : raw.size_bytes !== undefined ? raw.size_bytes : raw.size;
  const sizeBytes = toNullableSafeUint(rawSize);

  const rawDeleted =
    raw.deletedAt !== undefined
      ? raw.deletedAt
      : raw.deleted_at !== undefined
        ? raw.deleted_at
        : raw.deleted;
  const deletedAt = toNullableSafeUint(rawDeleted);

  const rawAttr = String(raw.attribution ?? '').trim().toLowerCase();
  const attribution =
    originalLocation === null || rawAttr === 'original_location_unknown'
      ? 'original_location_unknown'
      : 'original_volume';

  return {
    name,
    originalLocation,
    sizeBytes,
    deletedAt,
    attribution,
  };
}

/**
 * 归一化后端 recycle_preview 响应：
 * - 统计（statistics）与明细（preview）严格分离，各自保留独立 status 与 error；
 * - 严格保留 null 语义：stats 失败时 totalBytes/itemCount 为 null；明细失败时 preview.entries 为 null；
 * - 严格复核 isReliablyEmpty：仅可靠零统计（totalBytes === 0 && itemCount === 0）且明细成功为空且未触达上限时才为 true。
 */
export function normalizeRecyclePreview(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const requestId = String(raw.requestId ?? raw.request_id ?? '').trim();
  const driveKey = normalizeRecycleDriveKey(raw.driveKey ?? raw.drive_key ?? raw.root ?? '');
  const volumeIdentity = normalizeRecycleVolumeIdentity(raw.volumeIdentity ?? raw.volume_identity ?? '');
  if (!requestId || !driveKey || !volumeIdentity) return null;

  const root = String(raw.root ?? `${driveKey}:\\`);
  const source = String(raw.source ?? RECYCLE_PREVIEW_SOURCE).trim() || RECYCLE_PREVIEW_SOURCE;

  const rawStats = raw.statistics ?? raw.stats ?? null;
  let statistics;
  if (rawStats && typeof rawStats === 'object') {
    const statsStatusRaw = String(rawStats.status ?? '').trim().toLowerCase();
    const totalBytes = toNullableSafeUint(
      rawStats.totalBytes !== undefined ? rawStats.totalBytes : rawStats.total_bytes,
    );
    const itemCount = toNullableSafeUint(
      rawStats.itemCount !== undefined ? rawStats.itemCount : rawStats.item_count,
    );
    const statsError = rawStats.error ? normalizeRecycleError(rawStats.error) : null;
    const statsOk = statsStatusRaw !== 'error' && statsError === null && totalBytes !== null && itemCount !== null;
    statistics = statsOk
      ? {
          status: 'ok',
          totalBytes,
          itemCount,
          error: null,
        }
      : {
          status: 'error',
          totalBytes: null,
          itemCount: null,
          error: statsError || {
            code: 'stats_unavailable',
            message: '总量未知：无法查询此盘回收站统计',
            stale: false,
            retryable: true,
            action: 'retry',
          },
        };
  } else {
    statistics = {
      status: 'error',
      totalBytes: null,
      itemCount: null,
      error: {
        code: 'stats_unavailable',
        message: '总量未知：缺少此盘回收站统计',
        stale: false,
        retryable: true,
        action: 'retry',
      },
    };
  }

  const rawPrev = raw.preview ?? null;
  const checkedLimit =
    toNullableSafeUint(rawPrev?.checkedLimit ?? rawPrev?.checked_limit) ?? RECYCLE_PREVIEW_LIMITS.MAX_CHECKED;
  const retainedLimit = Math.min(
    RECYCLE_PREVIEW_LIMITS.MAX_RETAINED,
    toNullableSafeUint(rawPrev?.retainedLimit ?? rawPrev?.retained_limit) ?? RECYCLE_PREVIEW_LIMITS.MAX_RETAINED,
  );

  let preview;
  const rawPrevStatus = String(rawPrev?.status ?? '').trim().toLowerCase();
  const rawPrevError = rawPrev?.error ? normalizeRecycleError(rawPrev.error) : null;
  const rawEntries = rawPrev && Array.isArray(rawPrev.entries) ? rawPrev.entries : null;

  if (!rawPrev || typeof rawPrev !== 'object' || rawPrevStatus === 'error' || rawPrevError !== null || rawEntries === null) {
    preview = {
      status: 'error',
      entries: null,
      checkedCount: null,
      checkedLimit,
      retainedCount: null,
      retainedLimit,
      excludedUnknownCount: null,
      unknownOriginCount: null,
      truncated: false,
      mayBeTruncated: true,
      hitCheckedLimit: false,
      hitRetainedLimit: false,
      isPreviewOnly: true,
      error: rawPrevError || {
        code: 'entries_unavailable',
        message: '无法读取系统回收站预览明细',
        stale: false,
        retryable: true,
        action: 'retry',
      },
    };
  } else {
    const normalizedAll = rawEntries.map(normalizeRecycleEntry).filter(Boolean);
    const capped = normalizedAll.slice(0, retainedLimit);
    const overflowedCap = normalizedAll.length > retainedLimit;
    const checkedCount = toNullableSafeUint(
      rawPrev.checkedCount !== undefined ? rawPrev.checkedCount : rawPrev.checked_count,
    );
    const retainedCount = capped.length;
    const excludedUnknownCount =
      toNullableSafeUint(
        rawPrev.excludedUnknownCount !== undefined ? rawPrev.excludedUnknownCount : rawPrev.excluded_unknown_count,
      ) ?? 0;
    const unknownOriginCount = capped.filter((entry) => entry.originalLocation === null).length;
    const hitCheckedLimit =
      Boolean(rawPrev.hitCheckedLimit ?? rawPrev.hit_checked_limit) ||
      (checkedCount !== null && checkedCount >= checkedLimit);
    const hitRetainedLimit =
      Boolean(rawPrev.hitRetainedLimit ?? rawPrev.hit_retained_limit) ||
      overflowedCap ||
      retainedCount >= retainedLimit;
    const statsExceedsRetained =
      statistics.status === 'ok' &&
      ((statistics.itemCount !== null && statistics.itemCount > retainedCount) ||
        (retainedCount === 0 && statistics.totalBytes !== null && statistics.totalBytes > 0));
    const truncated = Boolean(rawPrev.truncated) || hitCheckedLimit || hitRetainedLimit || statsExceedsRetained;
    const statsReliablyZero =
      statistics.status === 'ok' && statistics.totalBytes === 0 && statistics.itemCount === 0;
    const emptyHere = statsReliablyZero && retainedCount === 0 && !hitCheckedLimit && !hitRetainedLimit;
    const mayBeTruncated = emptyHere
      ? false
      : Boolean(rawPrev.mayBeTruncated ?? rawPrev.may_be_truncated) ||
        truncated ||
        checkedCount === null ||
        statistics.status !== 'ok';

    preview = {
      status: 'ok',
      entries: capped,
      checkedCount,
      checkedLimit,
      retainedCount,
      retainedLimit,
      excludedUnknownCount,
      unknownOriginCount,
      truncated,
      mayBeTruncated,
      hitCheckedLimit,
      hitRetainedLimit,
      isPreviewOnly: true,
      error: null,
    };
  }

  const isReliablyEmpty =
    statistics.status === 'ok' &&
    statistics.totalBytes === 0 &&
    statistics.itemCount === 0 &&
    preview.status === 'ok' &&
    Array.isArray(preview.entries) &&
    preview.entries.length === 0 &&
    !preview.hitCheckedLimit &&
    !preview.hitRetainedLimit;

  return {
    requestId,
    driveKey,
    volumeIdentity,
    root,
    source,
    readOnly: true,
    statistics,
    preview,
    isReliablyEmpty,
  };
}

/**
 * 调用后端只读命令 `recycle_preview(driveKey, volumeIdentity, requestId)`。
 * - 校验 `(driveKey, volumeIdentity, requestId)` 请求与响应三元组；
 * - 若调用期间 signal 已中止或 isActive 返回 false，立即丢弃迟到结果；
 * - 仅读系统回收站元数据预览，不触发任何写操作、不抛散未捕获异常。
 */
export async function recyclePreview(params = {}) {
  const driveKey = normalizeRecycleDriveKey(params.driveKey ?? params.drive_key ?? params.root ?? '');
  const volumeIdentity = normalizeRecycleVolumeIdentity(
    params.volumeIdentity ?? params.volume_identity ?? params.volumeSerial ?? params.volume_serial ?? '',
  );
  const explicitRequestId = params.requestId !== undefined ? params.requestId : params.request_id;
  const requestId =
    explicitRequestId !== undefined && explicitRequestId !== null
      ? String(explicitRequestId).trim()
      : `rp_${++recycleRequestSeq}_${Date.now().toString(36)}`;
  const signal = params.signal ?? null;
  const isActive = typeof params.isActive === 'function' ? params.isActive : null;

  const invoke = getInvoke();
  if (!invoke) {
    return {
      ok: false,
      mode: 'browser-fallback',
      stale: false,
      dropped: false,
      dropReason: null,
      requestId,
      driveKey,
      volumeIdentity,
      data: null,
      error: {
        code: 'unsupported',
        message: '非 Tauri 运行时，暂不支持系统回收站只读预览',
        stale: false,
        retryable: false,
        action: 'none',
      },
    };
  }

  if (!driveKey || !volumeIdentity || !requestId) {
    return {
      ok: false,
      mode: 'invalid',
      stale: false,
      dropped: false,
      dropReason: null,
      requestId,
      driveKey,
      volumeIdentity,
      data: null,
      error: {
        code: 'invalid_argument',
        message: '缺少有效的 driveKey / volumeIdentity / requestId 三元组参数',
        stale: false,
        retryable: false,
        action: 'none',
      },
    };
  }

  const droppedResult = (dropReason, errorCode = 'cancelled', message = '回收站预览请求已取消或已切换盘卷，迟到结果已丢弃') => ({
    ok: false,
    mode: 'tauri',
    stale: true,
    dropped: true,
    dropReason,
    requestId,
    driveKey,
    volumeIdentity,
    data: null,
    error: {
      code: errorCode,
      message,
      stale: true,
      retryable: errorCode === 'stale',
      action: errorCode === 'stale' ? 'retry' : 'none',
    },
  });

  if (signal && signal.aborted) {
    return droppedResult('cancelled');
  }

  try {
    const raw = await invoke('recycle_preview', {
      driveKey,
      volumeIdentity,
      requestId,
    });
    if ((signal && signal.aborted) || (isActive && !isActive({ requestId, driveKey, volumeIdentity }))) {
      return droppedResult('cancelled_or_superseded');
    }
    const data = normalizeRecyclePreview(raw);
    if (!data) {
      return droppedResult('invalid_payload', 'stale', '系统回收站只读预览返回结构无效，已丢弃');
    }
    if (
      data.requestId !== requestId ||
      data.driveKey !== driveKey ||
      data.volumeIdentity !== volumeIdentity
    ) {
      return droppedResult(
        'triplet_mismatch',
        'stale',
        '系统回收站预览响应与当前 requestId/driveKey/volumeIdentity 三元组不匹配，迟到结果已丢弃',
      );
    }
    return {
      ok: true,
      mode: 'tauri',
      stale: false,
      dropped: false,
      dropReason: null,
      requestId,
      driveKey,
      volumeIdentity,
      data,
      error: null,
    };
  } catch (err) {
    if ((signal && signal.aborted) || (isActive && !isActive({ requestId, driveKey, volumeIdentity }))) {
      return droppedResult('cancelled_or_superseded');
    }
    const normalizedErr = normalizeRecycleError(err);
    return {
      ok: false,
      mode: 'tauri',
      stale: normalizedErr.stale,
      dropped: false,
      dropReason: null,
      requestId,
      driveKey,
      volumeIdentity,
      data: null,
      error: normalizedErr,
    };
  }
}

/**
 * 系统回收站只读预览请求隔离会话（前端桥接层）：
 * - 按 (requestId, driveKey, volumeIdentity) 三元组隔离在途请求；
 * - 切盘、换卷、磁盘离线或显式取消时立即作废旧请求并按 verify-drive-switch 同口径累计 staleResponsesDropped。
 */
export function createRecyclePreviewSession() {
  let active = null; // { requestId, driveKey, volumeIdentity, controller, inFlight }
  let totalRequests = 0;
  let cancelledRequests = 0;
  let staleResponsesDropped = 0;
  let lastDropReason = null;

  function invalidate(reason = 'cancelled') {
    if (active) {
      if (active.inFlight) {
        cancelledRequests += 1;
      }
      active.cancelReason = reason;
      if (active.controller && !active.controller.signal.aborted) {
        active.controller.abort(reason);
      }
      active = null;
    }
    lastDropReason = reason;
  }

  async function request({ driveKey, volumeIdentity, requestId } = {}) {
    const normDriveKey = normalizeRecycleDriveKey(driveKey);
    const normVolId = normalizeRecycleVolumeIdentity(volumeIdentity);
    const reqId =
      requestId !== undefined && requestId !== null
        ? String(requestId).trim()
        : `rp_${++recycleRequestSeq}_${Date.now().toString(36)}`;

    invalidate('superseded');
    totalRequests += 1;

    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    const slot = {
      requestId: reqId,
      driveKey: normDriveKey,
      volumeIdentity: normVolId,
      controller,
      inFlight: true,
      cancelReason: null,
    };
    active = slot;

    const result = await recyclePreview({
      driveKey: normDriveKey || driveKey,
      volumeIdentity: normVolId || volumeIdentity,
      requestId: reqId,
      signal: controller ? controller.signal : null,
      isActive: (triplet) =>
        active === slot &&
        slot.requestId === triplet.requestId &&
        slot.driveKey === triplet.driveKey &&
        slot.volumeIdentity === triplet.volumeIdentity,
    });

    slot.inFlight = false;
    const isStaleSlot = active !== slot;
    if (result.dropped || isStaleSlot) {
      staleResponsesDropped += 1;
      const reason = slot.cancelReason || result.dropReason || 'superseded';
      lastDropReason = reason;
      return {
        ...result,
        ok: false,
        stale: true,
        dropped: true,
        dropReason: reason,
        data: null,
      };
    }
    return result;
  }

  return {
    request,
    cancel: (reason = 'cancelled') => invalidate(reason),
    onDriveSwitch: () => invalidate('drive_switch'),
    onVolumeChange: () => invalidate('volume_changed'),
    onDriveOffline: () => invalidate('drive_offline'),
    getStats: () => ({
      activeRequestId: active ? active.requestId : null,
      activeDriveKey: active ? active.driveKey : null,
      activeVolumeIdentity: active ? active.volumeIdentity : null,
      totalRequests,
      cancelledRequests,
      staleResponsesDropped,
      lastDropReason,
    }),
  };
}

/** 归一化后端 AI 配置脱敏视图（兼容 camelCase 与 snake_case，永不含明文密钥）。 */
export function normalizeAiConfigPublic(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const providerRaw = String(raw.provider ?? 'deepseek').trim().toLowerCase();
  const provider = providerRaw === 'gemini' || providerRaw === 'custom' ? providerRaw : 'deepseek';
  const model = String(raw.model ?? '').trim();
  const baseUrl = String(raw.baseUrl ?? raw.base_url ?? '').trim();
  const apiKeyLen = Math.max(0, Number(raw.apiKeyLen ?? raw.api_key_len ?? 0) || 0);
  const hasApiKey = Boolean(raw.hasApiKey ?? raw.has_api_key ?? apiKeyLen > 0);
  const saved = Boolean(raw.saved);
  const configured = Boolean(
    raw.configured != null ? raw.configured : saved && model.length > 0 && hasApiKey && baseUrl.length > 0,
  );
  const updatedAtMs = Math.max(0, Number(raw.updatedAtMs ?? raw.updated_at_ms ?? 0) || 0);
  return {
    provider,
    model,
    baseUrl,
    hasApiKey,
    apiKeyLen,
    saved,
    configured,
    updatedAtMs,
  };
}

/** 读取 Rust 侧持久化 AI 配置（脱敏视图）。 */
export async function fetchAiConfig() {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', config: null };
  }
  try {
    const raw = await invoke('get_ai_config', {});
    const config = normalizeAiConfigPublic(raw);
    if (!config) {
      return { ok: false, mode: 'unsupported', config: null };
    }
    return { ok: true, mode: 'tauri', config };
  } catch (err) {
    return { ok: false, mode: 'error', config: null, error: String(err && err.message ? err.message : err) };
  }
}

/** 将 AI 配置写入 Rust 侧 app config 目录 JSON 文件。 */
export async function saveAiConfig(input) {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', config: null };
  }
  try {
    const raw = await invoke('set_ai_config', { input });
    const config = normalizeAiConfigPublic(raw);
    if (!config) {
      return { ok: false, mode: 'unsupported', config: null };
    }
    return { ok: true, mode: 'tauri', config };
  } catch (err) {
    return { ok: false, mode: 'error', config: null, error: String(err && err.message ? err.message : err) };
  }
}

/** 执行一次最小 OpenAI 兼容连通性与鉴权测试（单次返回，无轮询）。 */
export async function testAiConnection(input) {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', result: null };
  }
  try {
    const raw = await invoke('test_ai_connection', { input });
    if (!raw || typeof raw !== 'object') {
      return { ok: false, mode: 'unsupported', result: null };
    }
    return {
      ok: true,
      mode: 'tauri',
      result: {
        ok: Boolean(raw.ok),
        message: String(raw.message ?? ''),
        statusCode: raw.statusCode ?? raw.status_code ?? null,
        elapsedMs: Math.max(0, Number(raw.elapsedMs ?? raw.elapsed_ms ?? 0) || 0),
        endpoint: String(raw.endpoint ?? ''),
      },
    };
  } catch (err) {
    return {
      ok: false,
      mode: 'error',
      result: null,
      error: String(err && err.message ? err.message : err),
    };
  }
}

/** 读取关于页应用版本与扫描方式信息（与 Cargo 版本同步）。 */
export async function fetchAppInfo() {
  const invoke = getInvoke();
  if (!invoke) {
    return { ok: false, mode: 'browser-fallback', info: null };
  }
  try {
    const raw = await invoke('get_app_info', {});
    if (!raw || typeof raw !== 'object') {
      return { ok: false, mode: 'unsupported', info: null };
    }
    return {
      ok: true,
      mode: 'tauri',
      info: {
        name: String(raw.name ?? '大扫货'),
        version: String(raw.version ?? '0.1.0'),
        scanMethod: String(raw.scanMethod ?? raw.scan_method ?? 'MFT 快速扫描'),
      },
    };
  } catch {
    return { ok: false, mode: 'error', info: null };
  }
}

/** 归一化 scan-progress 载荷（兼容 camelCase 与 snake_case，接 MFT/目录进度与来源字段）。 */
export function normalizeScanProgress(payload) {
  if (!payload || typeof payload !== 'object') return null;
  const skippedRaw = payload.skipped ?? payload.unreadable;
  const skipped = skippedRaw != null ? Math.max(0, Number(skippedRaw) || 0) : undefined;
  return {
    scanId: Number(payload.scanId ?? payload.scan_id ?? 0),
    root: payload.root != null ? String(payload.root) : '',
    childName: payload.childName ?? payload.child_name ?? null,
    childBucket: payload.childBucket ?? payload.child_bucket ?? null,
    doneChildren: payload.doneChildren ?? payload.done_children,
    totalChildren: payload.totalChildren ?? payload.total_children,
    visited: payload.visited,
    bytesSoFar: payload.bytesSoFar ?? payload.bytes_so_far,
    unreadable: skipped,
    skipped,
    mftDone: payload.mftDone ?? payload.mft_done,
    mftTotal: payload.mftTotal ?? payload.mft_total,
    source: payload.source != null ? String(payload.source) : null,
    sourceKind: payload.sourceKind ?? payload.source_kind ?? null,
    phase: payload.phase != null ? String(payload.phase) : null,
    elapsedMs: payload.elapsedMs ?? payload.elapsed_ms,
    categories: Array.isArray(payload.categories) ? payload.categories : null,
  };
}

/** 归一化 scan-complete 载荷（包含 source / elapsedMs / hiddenFileBytes / fallback / skipped 等引擎元数据）。 */
export function normalizeScanComplete(payload) {
  if (!payload || typeof payload !== 'object') return null;
  const skipped = Math.max(0, Number(payload.skipped ?? payload.unreadable ?? 0) || 0);
  return {
    scanId: Number(payload.scanId ?? payload.scan_id ?? 0),
    root: payload.root != null ? String(payload.root) : '',
    totalBytes: Number(payload.totalBytes ?? payload.total_bytes ?? 0),
    visited: Math.max(0, Number(payload.visited ?? 0) || 0),
    unreadable: skipped,
    skipped,
    incomplete: Boolean(payload.incomplete),
    source: payload.source != null ? String(payload.source) : '目录扫描',
    sourceKind: String(payload.sourceKind ?? payload.source_kind ?? 'Directory'),
    elapsedMs: Math.max(0, Number(payload.elapsedMs ?? payload.elapsed_ms ?? 0)),
    truncated: Boolean(payload.truncated),
    hiddenFileBytes: Math.max(0, Number(payload.hiddenFileBytes ?? payload.hidden_file_bytes ?? 0)),
    indexedDirs: Math.max(0, Number(payload.indexedDirs ?? payload.indexed_dirs ?? 0)),
    fallback: payload.fallback != null ? String(payload.fallback) : null,
    categories: Array.isArray(payload.categories) ? payload.categories : [],
    children: Array.isArray(payload.children) ? payload.children : [],
  };
}

/** 归一化 scan-cancelled 载荷。 */
export function normalizeScanCancelled(payload) {
  if (!payload || typeof payload !== 'object') return null;
  const skippedRaw = payload.skipped ?? payload.unreadable;
  const skipped = skippedRaw != null ? Math.max(0, Number(skippedRaw) || 0) : undefined;
  return {
    scanId: Number(payload.scanId ?? payload.scan_id ?? 0),
    root: payload.root != null ? String(payload.root) : '',
    doneChildren: payload.doneChildren ?? payload.done_children,
    totalChildren: payload.totalChildren ?? payload.total_children,
    visited: payload.visited,
    bytesSoFar: payload.bytesSoFar ?? payload.bytes_so_far,
    unreadable: skipped,
    skipped,
    mftDone: payload.mftDone ?? payload.mft_done,
    mftTotal: payload.mftTotal ?? payload.mft_total,
    source: payload.source != null ? String(payload.source) : null,
    sourceKind: payload.sourceKind ?? payload.source_kind ?? null,
    elapsedMs: payload.elapsedMs ?? payload.elapsed_ms,
    incomplete: true,
    categories: Array.isArray(payload.categories) ? payload.categories : [],
    children: Array.isArray(payload.children) ? payload.children : [],
  };
}

/** 归一化 scan-error 载荷。 */
export function normalizeScanError(payload) {
  if (!payload || typeof payload !== 'object') return null;
  return {
    scanId: Number(payload.scanId ?? payload.scan_id ?? 0),
    root: payload.root != null ? String(payload.root) : '',
    message: String(payload.message ?? '未知扫描错误'),
  };
}

/** 归一化 scan-enhanced 事件载荷为统一证据状态结构。 */
export function normalizeScanEnhanced(payload) {
  if (!payload || typeof payload !== 'object') return null;
  const scanId = Number(payload.scanId ?? payload.scan_id ?? 0);
  if (!Number.isFinite(scanId) || scanId <= 0) return null;
  const generation = Math.max(0, Number(payload.generation ?? 0) || 0);
  const evidenceReady = Boolean(payload.evidenceReady ?? payload.evidence_ready);
  const root = payload.root != null ? String(payload.root) : '';
  const rawReason = payload.reason != null && String(payload.reason).trim() !== '' ? String(payload.reason).trim() : null;
  return {
    scanId,
    generation,
    root,
    status: evidenceReady ? 'ready' : 'failed',
    evidenceReady,
    reason: evidenceReady ? null : (rawReason || 'missing_index'),
    diagnostics: payload.diagnostics && typeof payload.diagnostics === 'object' ? payload.diagnostics : null,
  };
}

/** 归一化 get_scan_evidence_status 只读回读载荷为统一证据状态结构。 */
export function normalizeScanEvidenceStatus(payload) {
  if (!payload || typeof payload !== 'object') return null;
  const scanId = Number(payload.scanId ?? payload.scan_id ?? 0);
  if (!Number.isFinite(scanId) || scanId <= 0) return null;
  const rawStatus = String(payload.status ?? '').trim().toLowerCase();
  if (rawStatus !== 'pending' && rawStatus !== 'ready' && rawStatus !== 'failed') return null;
  const generation = Math.max(0, Number(payload.generation ?? 0) || 0);
  const root = payload.root != null ? String(payload.root) : '';
  const rawReady = payload.evidenceReady ?? payload.evidence_ready;
  const evidenceReady = rawStatus === 'ready' && (rawReady == null ? true : Boolean(rawReady));
  const rawReason = payload.reason != null && String(payload.reason).trim() !== '' ? String(payload.reason).trim() : null;
  const status = rawStatus === 'ready' ? (evidenceReady ? 'ready' : 'failed') : rawStatus;
  return {
    scanId,
    generation,
    root,
    status,
    evidenceReady,
    reason: status === 'failed' ? (rawReason || 'cancelled_or_invalidated') : null,
    diagnostics: null,
  };
}

/** 监听 Tauri 后端事件；浏览器降级模式下返回空注销函数。 */
export async function listenTauriEvent(eventName, handler) {
  if (
    typeof window !== 'undefined' &&
    window.__TAURI__ &&
    window.__TAURI__.event &&
    typeof window.__TAURI__.event.listen === 'function'
  ) {
    return window.__TAURI__.event.listen(eventName, (ev) => {
      handler(ev && ev.payload !== undefined ? ev.payload : ev);
    });
  }
  return () => {};
}

/** 获取当前主窗口控制 API（严格匹配 capabilities 中显式放行的窗口与 WebView 权限）。 */
export function getCurrentWindowApi() {
  const invoke = getInvoke();
  if (!invoke) return null;
  const winMod = typeof window !== 'undefined' && window.__TAURI__ && window.__TAURI__.window ? window.__TAURI__.window : null;
  const wvWinMod =
    typeof window !== 'undefined' && window.__TAURI__ && window.__TAURI__.webviewWindow
      ? window.__TAURI__.webviewWindow
      : null;
  const dpi = typeof window !== 'undefined' && window.__TAURI__ && window.__TAURI__.dpi ? window.__TAURI__.dpi : null;
  const win = winMod && typeof winMod.getCurrentWindow === 'function' ? winMod.getCurrentWindow() : null;
  const wvWin =
    wvWinMod && typeof wvWinMod.getCurrentWebviewWindow === 'function' ? wvWinMod.getCurrentWebviewWindow() : null;
  const label = (win && win.label) || (wvWin && wvWin.label) || 'main';

  const makeSize = (width, height, kind = 'Logical') => {
    if (kind === 'Physical') {
      return dpi && typeof dpi.PhysicalSize === 'function'
        ? new dpi.PhysicalSize(Math.round(width), Math.round(height))
        : { Physical: { width: Math.round(width), height: Math.round(height) } };
    }
    return dpi && typeof dpi.LogicalSize === 'function'
      ? new dpi.LogicalSize(width, height)
      : { Logical: { width, height } };
  };

  const makePosition = (x, y, kind = 'Logical') => {
    if (kind === 'Physical') {
      return dpi && typeof dpi.PhysicalPosition === 'function'
        ? new dpi.PhysicalPosition(Math.round(x), Math.round(y))
        : { Physical: { x: Math.round(x), y: Math.round(y) } };
    }
    return dpi && typeof dpi.LogicalPosition === 'function'
      ? new dpi.LogicalPosition(x, y)
      : { Logical: { x, y } };
  };

  return {
    minimize: () => (win && typeof win.minimize === 'function' ? win.minimize() : invoke('plugin:window|minimize', { label })),
    toggleMaximize: () =>
      win && typeof win.toggleMaximize === 'function'
        ? win.toggleMaximize()
        : invoke('plugin:window|toggle_maximize', { label }),
    isMaximized: () =>
      win && typeof win.isMaximized === 'function'
        ? win.isMaximized()
        : invoke('plugin:window|is_maximized', { label }),
    close: () => (win && typeof win.close === 'function' ? win.close() : invoke('plugin:window|close', { label })),
    startDragging: () =>
      win && typeof win.startDragging === 'function'
        ? win.startDragging()
        : invoke('plugin:window|start_dragging', { label }),
    show: () => (win && typeof win.show === 'function' ? win.show() : invoke('plugin:window|show', { label })),
    center: () => (win && typeof win.center === 'function' ? win.center() : invoke('plugin:window|center', { label })),
    scaleFactor: () =>
      win && typeof win.scaleFactor === 'function'
        ? win.scaleFactor()
        : invoke('plugin:window|scale_factor', { label }),
    currentMonitor: async () => {
      if (winMod && typeof winMod.currentMonitor === 'function') {
        const m = await winMod.currentMonitor();
        if (m) return m;
      } else {
        const m = await invoke('plugin:window|current_monitor', {}).catch(() => null);
        if (m) return m;
      }
      if (winMod && typeof winMod.primaryMonitor === 'function') {
        return winMod.primaryMonitor();
      }
      return invoke('plugin:window|primary_monitor', {}).catch(() => null);
    },
    setSize: (width, height, kind = 'Logical') => {
      const val = makeSize(width, height, kind);
      return win && typeof win.setSize === 'function'
        ? win.setSize(val)
        : invoke('plugin:window|set_size', { label, value: { [kind]: { width, height } } });
    },
    setPosition: (x, y, kind = 'Logical') => {
      const val = makePosition(x, y, kind);
      return win && typeof win.setPosition === 'function'
        ? win.setPosition(val)
        : invoke('plugin:window|set_position', { label, value: { [kind]: { x, y } } });
    },
    setMinSize: (width, height) => {
      const val = width == null || height == null ? null : makeSize(width, height, 'Logical');
      return win && typeof win.setMinSize === 'function'
        ? win.setMinSize(val)
        : invoke('plugin:window|set_min_size', {
            label,
            value: width == null || height == null ? null : { Logical: { width, height } },
          });
    },
    setResizable: (resizable) =>
      win && typeof win.setResizable === 'function'
        ? win.setResizable(Boolean(resizable))
        : invoke('plugin:window|set_resizable', { label, value: Boolean(resizable) }),
    setShadow: (shadow) =>
      win && typeof win.setShadow === 'function'
        ? win.setShadow(Boolean(shadow))
        : invoke('plugin:window|set_shadow', { label, value: Boolean(shadow) }),
    setBackgroundColor: async (color) => {
      if (wvWin && typeof wvWin.setBackgroundColor === 'function') {
        await wvWin.setBackgroundColor(color);
        return;
      }
      if (win && typeof win.setBackgroundColor === 'function') {
        await win.setBackgroundColor(color);
      } else {
        await invoke('plugin:window|set_background_color', { label, value: color });
      }
      await invoke('plugin:webview|set_webview_background_color', { label, value: color }).catch(() => {});
    },
    revealStartup: () => invoke('reveal_startup', {}),
    finalizeHomeWindow: () => invoke('finalize_home_window', {}),
  };
}

// Analysis IPC takes opaque handles only. In particular the UI never picks retry IDs.
export const analysisApi = {
  prepare: scanId => getInvoke()('ai_prepare', { scanId }),
  start: (ticket, mode) => getInvoke()('ai_start', { ticket, mode }),
  snapshot: jobId => getInvoke()('ai_snapshot', { jobId }),
  pause: jobId => getInvoke()('ai_pause', { jobId }),
  resume: jobId => getInvoke()('ai_resume', { jobId }),
  retry: jobId => getInvoke()('ai_retry_failed', { jobId }),
  abandonFailed: jobId => getInvoke()('ai_abandon_failed', { jobId }),
  cancel: jobId => getInvoke()('ai_cancel', { jobId }),
  items: (publicationId, bucket, cursor) => getInvoke()('ai_items', { publicationId, bucket, cursor }),
  ask: (publicationId, objectId, questionId) => getInvoke()('ai_ask', { publicationId, objectId, questionId }),
  plan: (publicationId, objectId, action) => getInvoke()('ai_plan', { publicationId, objectId, action }),
  clear: () => getInvoke()('ai_clear_checkpoints', {}),
};
