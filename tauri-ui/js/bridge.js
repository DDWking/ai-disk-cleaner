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
