// 浏览器 / Tauri WebView 统一入口：
// - Tauri 桌面壳（withGlobalTauri）：
//   1) 隐藏时即按工作区居中到主窗尺寸，扫描期仅中央 380×420 可交互；
//   2) 交接只绘制画布，底色完全不透明后再恢复阴影、调整大小和标题栏；
//   3) 全视口绝对定位 canvas + ResizeObserver 即时重绘，四边底色统一 #f3f0e8，拉伸不露灰边；
//   4) 配置栏模型/密钥使用真实原生 HTML <input> 覆盖层（text/password），同步缩放/透明度/外壳裁切，支持键盘/退格/粘贴/IME/Tab；
// - 普通浏览器降级模式：保持纯 demo replay 与本地交互桩，无 Tauri API 时静默降级、零报错。

import { DISK, OTHER_DISK } from './demo/data.js';
import {
  BACKDROP_SOLID,
  HOME_MIN_H,
  HOME_MIN_W,
  computeConfigOverlayLayout,
  createStage,
} from './stage.js';
import {
  createFlow,
  createRealScanController,
  ANCHORS,
  CONTENT_PAGES,
  CONTENT_PAGE_INDEX,
  EVIDENCE_WAIT,
  PAGE_TRANSITION,
  evaluateDriveSwitchGate,
  isEvidenceFailedForScan,
  isEvidencePollEligible,
  isEvidenceReadyForScan,
  isScanPreparingEvidence,
  normRoot,
  resolveDriveVolumeIdentity,
} from './flow.js';
import { createDriveSwitchController } from './driveSwitch.js';
import { createAiAnalysis } from './aiAnalysis.js';
import { createAiConfigStore } from './aiConfigStore.js';
import { createSettingsPageController } from './settingsPage.js';
import { createFilesPageController } from './filesPage.js';
import { createRecyclePageController } from './recyclePage.js';
import {
  computeWarnDetailRect,
  computeWarnRowRect,
  getDockedBladeGeometry,
  isBladeInteractive,
} from './hover.js';
import {
  applyRealDrives,
  fetchRealDrives,
  fetchScanEvidenceStatus,
  getCurrentWindowApi,
  isFullTauriDesktop,
  listenTauriEvent,
  startRealScan,
  stopRealScan,
} from './bridge.js';

const params = new URLSearchParams(window.location.search);
const viewport = document.getElementById('viewport');
const canvas = document.getElementById('stage');
const box = document.getElementById('stage-box');
const stopBar = document.getElementById('scan-stop-bar');
const stopStatusEl = document.getElementById('scan-stop-status');
const btnStop = document.getElementById('btn-scan-stop');
const btnWinMin = document.getElementById('btn-win-min');
const btnWinMax = document.getElementById('btn-win-max');
const btnWinClose = document.getElementById('btn-win-close');
const configOverlayEl = document.getElementById('ai-config-overlay');
const configClipEl = document.getElementById('ai-config-clip');
const modelInput = document.getElementById('ai-model-input');
const keyInput = document.getElementById('ai-key-input');
const settingsOverlayEl = document.getElementById('settings-input-overlay');
const settingsClipEl = document.getElementById('settings-input-clip');
const settingsModelInput = document.getElementById('settings-model-input');
const settingsKeyInput = document.getElementById('settings-key-input');
const settingsUrlInput = document.getElementById('settings-url-input');
const navTablistEl = document.getElementById('nav-tablist');
const navTabButtons = [
  document.getElementById('nav-tab-overview'),
  document.getElementById('nav-tab-files'),
  document.getElementById('nav-tab-recycle'),
];

const tauriDesktop = isFullTauriDesktop();
const lockScaleParam = params.get('scale') === '1';
const lockDprParam = params.get('dpr') === '1';

// 仅在真实 Tauri 桌面壳启用无边框标题栏与真实扫描流；普通浏览器保持纯净 demo
document.body.dataset.tauri = tauriDesktop ? '1' : '0';

const flow = createFlow(tauriDesktop ? {
  onAnalyze: () => analysis.start(),
  onConfirmOk: () => analysis.confirmLaunch(),
  onCancelConfirm: () => analysis.cancelConfirm(),
  onBubbleAction: (key) => analysis.handleBubbleAction(key),
  onConfigure: () => analysis.guide(),
  onAutoRebuild: (opts) => triggerAutoRebuild(opts),
  onEvidenceLocked: (reason) => analysis.notifyEvidenceLocked(reason),
} : {});
const realScan = createRealScanController();
const configStore = createAiConfigStore();
const bridgeState = {
  mode: 'loading', // 'loading' | 'tauri' | 'browser-fallback' | 'error'
  ok: false,
  real: false,
  error: null,
  rawDrives: null,
  mapping: { applied: false, activeIndex: -1, primary: null, other: null, otherIsReal: false },
};
const driveSwitch = createDriveSwitchController({
  realScan,
  onNeedScan: ({ seq, drive, root }) => {
    startDriveSwitchScan(seq, drive, root);
  },
});
const analysis = createAiAnalysis({
  configStore, scan: realScan.state, flow, bridgeState, renderNow,
  isSwitching: () => driveSwitch.isFlying(),
  openSettings: () => openSettingsView('ai'),
  onScanInvalidated: (scanId, root) => {
    realScan.invalidateDriveOnBackendEvict(scanId, root);
  },
});

const stage = createStage({ canvas, box, viewport, values: flow.getValues(), bridgeState });

const aiControl = document.getElementById('ai-control');
const filesHost = document.getElementById('files-page');
filesHost.addEventListener('pointerdown', () => {
  // 原生列表接管指针后，上一笔画布命中（如 nav:1）不再代表当前点击。
  flow.state.lastClickTarget = null;
});
const filesPage = createFilesPageController({
  hostEl: filesHost,
  getScanContext() {
    const scan = realScan.state;
    // F2 读取的是已登记的当前槽。索引不全仍可列目录，未覆盖的大小由后端返回 null。
    const registered = isEvidenceReadyForScan(scan) ||
      (isEvidenceFailedForScan(scan) && ['truncated', 'missing_index'].includes(scan.evidence.reason));
    return {
      ready: tauriDesktop && scan.active && scan.status === 'complete' && scan.scanId > 0 &&
        scan.complete?.scanId === scan.scanId && registered,
      preparing: isScanPreparingEvidence(scan),
      reason: scan.status,
      scanId: scan.scanId,
      generation: scan.evidence?.generation || null,
      root: scan.root,
      volumeIdentity: scan.volumeIdentity,
    };
  },
  onNavigateOverview: (source) => navigateToContentPage('overview', { source }),
  matchesCard: target => analysis.matchesPublishedCard(target),
  onOpenCard(target) {
    if (!analysis.matchesPublishedCard(target)) return;
    navigateToContentPage('overview', { source: 'files' });
    if (flow.state.activePage === 'overview') analysis.openBucket('all', target);
  },
});

const recycleHost = document.getElementById('recycle-page');
recycleHost.addEventListener('pointerdown', () => {
  // 原生列表接管指针后，上一笔画布命中（如 nav:2）不再代表当前点击。
  flow.state.lastClickTarget = null;
});
const recyclePage = createRecyclePageController({
  hostEl: recycleHost,
  getDriveContext() {
    const primary = bridgeState.mapping && bridgeState.mapping.primary ? bridgeState.mapping.primary : null;
    const driveKey = primary ? primary.key : '';
    const driveLetter = primary ? primary.letter : '';
    const driveLabel = primary ? (primary.label || primary.kind || '本地磁盘') : '';
    const kind = primary ? primary.kind : '';
    const root = primary ? primary.root : '';
    const volumeIdentity = primary ? resolveDriveVolumeIdentity(primary) : 'unknown';
    return {
      tauriDesktop,
      loadingDrives: bridgeState.mode === 'loading',
      driveKey,
      driveLetter,
      driveLabel,
      kind,
      root,
      volumeIdentity,
    };
  },
  onNavigateOverview: (source) => navigateToContentPage('overview', { source }),
});

const settingsPage = createSettingsPageController({
  configStore,
  overlayEl: settingsOverlayEl,
  clipEl: settingsClipEl,
  modelInput: settingsModelInput,
  keyInput: settingsKeyInput,
  urlInput: settingsUrlInput,
  canOpen: () => !flow.state.startup,
  onRequestRender: () => {
    renderNow();
  },
});

// 统一配置源同步：无论从设置页、快速配置栏保存还是后端事件推送，全界面即时一致
configStore.subscribe((canonical, source) => {
  if (tauriDesktop) analysis.configChanged();
  if (source !== 'quick-config') {
    flow.syncFromPersistedConfig(canonical);
  }
  renderNow();
});

// ---- 无边框自定义标题栏与启动透明窗→主页展开窗口生命周期（仅 Tauri 模式）
const winApi = tauriDesktop ? getCurrentWindowApi() : null;
const windowApiLog = [];
let lastWindowStage = null;
let splashOverviewWarmed = false;

function recordWinCall(fn, args) {
  windowApiLog.push({ fn, args, t: Math.round(performance.now() * 100) / 100 });
}

function setSurfaceState(surface, startupStage) {
  if (document.documentElement.dataset.surface !== surface) {
    document.documentElement.dataset.surface = surface;
  }
  if (document.body.dataset.surface !== surface) {
    document.body.dataset.surface = surface;
  }
  if (document.body.dataset.startupStage !== startupStage) {
    document.body.dataset.startupStage = startupStage;
  }
}

async function finalizeHomeWindowMode() {
  recordWinCall('finalizeHomeWindow', { minWidth: HOME_MIN_W, minHeight: HOME_MIN_H, shadow: true });
  try {
    await winApi.finalizeHomeWindow();
  } catch {
    await Promise.allSettled([
      winApi.setMinSize(HOME_MIN_W, HOME_MIN_H), winApi.setResizable(true),
      winApi.setShadow(true), winApi.setBackgroundColor(BACKDROP_SOLID),
    ]);
  }
  syncMaximizedIcon();
}

function currentStartupStage() {
  if (flow.state.startup) {
    return flow.state.startup.phase === 'morph' ? 'morph' : 'splash';
  }
  return 'home';
}

function syncStartupWindow() {
  const st = currentStartupStage();
  const surface = st === 'splash' || st === 'morph' ? 'transparent' : 'solid';
  setSurfaceState(surface, st);

  if (st !== lastWindowStage) {
    const prev = lastWindowStage;
    lastWindowStage = st;
    // Only lift the Win32 hit-test clip. No size, position or background IPC during the fade.
    if (winApi && (st === 'morph' || (st === 'home' && prev !== 'morph'))) {
      recordWinCall('revealStartup', {});
      winApi.revealStartup().catch(() => winApi.revealStartup().catch(() => {}));
    }
    if (st === 'home') {
      applyResize();
      if (winApi) finalizeHomeWindowMode();
    }
  }

  if (st === 'splash' && !splashOverviewWarmed && flow.state.startup) {
    splashOverviewWarmed = true;
    stage.warmOverviewPipeline(flow.getValues(), viewHookForCurrentMode());
  }
}

function applyResize() {
  stage.resize({ lockScale: lockScaleParam, lockDpr: lockDprParam });
}

async function syncMaximizedIcon() {
  if (!winApi || !btnWinMax) return;
  try {
    const maximized = Boolean(await winApi.isMaximized());
    btnWinMax.dataset.maximized = maximized ? '1' : '0';
    btnWinMax.title = maximized ? '还原' : '最大化';
    btnWinMax.setAttribute('aria-label', maximized ? '还原' : '最大化');
  } catch {
    // 忽略窗口查询异常
  }
}

if (winApi) {
  if (btnWinMin) {
    btnWinMin.addEventListener('click', () => {
      winApi.minimize().catch(() => {});
    });
  }
  if (btnWinMax) {
    btnWinMax.addEventListener('click', () => {
      winApi
        .toggleMaximize()
        .then(() => syncMaximizedIcon())
        .catch(() => {});
    });
  }
  if (btnWinClose) {
    btnWinClose.addEventListener('click', () => {
      winApi.close().catch(() => {});
    });
  }
  syncMaximizedIcon();
}

// ---- 原生 HTML 配置栏 <input> 覆盖层（模型=text、密钥=password）
let modelComposing = false;
let keyComposing = false;
let pendingFocusField = null;
let lastConfigOverlay = {
  visible: false,
  modelOpacity: 0,
  keyOpacity: 0,
  clipPath: 'none',
  modelRect: null,
  keyRect: null,
};

function blurConfigInputs() {
  pendingFocusField = null;
  if (modelInput && document.activeElement === modelInput) modelInput.blur();
  if (keyInput && document.activeElement === keyInput) keyInput.blur();
}

function applyFocusConfigInput(field) {
  const target = field === 'key' ? keyInput : modelInput;
  if (!target || (configOverlayEl && configOverlayEl.hidden)) return;
  target.readOnly = false;
  target.tabIndex = 0;
  target.style.pointerEvents = 'auto';
  try {
    target.focus({ preventScroll: true });
    if (target.type === 'text' && typeof target.setSelectionRange === 'function') {
      const len = target.value.length;
      target.setSelectionRange(len, len);
    }
  } catch {
    // 忽略聚焦异常
  }
}

function focusConfigInput(field) {
  pendingFocusField = field === 'key' ? 'key' : 'model';
  // 若当前覆盖层已处于可编辑态，立即聚焦；否则由下一帧 syncConfigOverlay 定位显现后立即消费
  if (configOverlayEl && !configOverlayEl.hidden && flow.state.stage === 'config' && !flow.state.advance) {
    const f = pendingFocusField;
    pendingFocusField = null;
    applyFocusConfigInput(f);
  }
}

function bindNativeConfigInput(el, field) {
  if (!el) return;
  el.addEventListener('compositionstart', () => {
    if (field === 'model') modelComposing = true;
    else keyComposing = true;
  });
  el.addEventListener('compositionend', () => {
    if (field === 'model') {
      modelComposing = false;
      flow.setModelValue(el.value);
    } else {
      keyComposing = false;
      flow.setKeyValue(el.value);
    }
    renderNow();
  });
  el.addEventListener('input', () => {
    if (field === 'model') flow.setModelValue(el.value);
    else flow.setKeyValue(el.value);
    renderNow();
  });
  el.addEventListener('focus', () => {
    flow.setConfigFocus(field);
  });
  el.addEventListener('blur', (ev) => {
    const next = ev.relatedTarget;
    if (next !== modelInput && next !== keyInput) {
      flow.setConfigFocus('none');
    }
  });
  el.addEventListener('keydown', (ev) => {
    ev.stopPropagation();
    if (ev.isComposing || ev.keyCode === 229) return;
    if (ev.key === 'Tab') {
      ev.preventDefault();
      const targetField = field === 'model' ? 'key' : 'model';
      flow.setConfigFocus(targetField);
      focusConfigInput(targetField);
      return;
    }
    if (ev.key === 'Enter') {
      ev.preventDefault();
      flow.handleAction('test');
      renderNow();
      return;
    }
    if (ev.key === 'Escape') {
      ev.preventDefault();
      blurConfigInputs();
      flow.handleAction('closeConfig');
      renderNow();
    }
  });
  el.addEventListener('pointerdown', (ev) => {
    ev.stopPropagation();
  });
}

bindNativeConfigInput(modelInput, 'model');
bindNativeConfigInput(keyInput, 'key');

flow.setConfigListeners({
  onFocusField: (field) => {
    focusConfigInput(field);
  },
  onBlurFields: () => {
    blurConfigInputs();
  },
  onConfigChanged: () => {
    if (modelInput && !modelComposing && modelInput.value !== flow.localConfig.model) {
      modelInput.value = flow.localConfig.model;
    }
    if (keyInput && !keyComposing && keyInput.value !== flow.localConfig.key) {
      keyInput.value = flow.localConfig.key;
    }
    if (keyInput) {
      keyInput.placeholder =
        flow.localConfig.hasApiKey && !flow.localConfig.key ? '已保存密钥（留空沿用）' : 'API 密钥';
    }
    renderNow();
  },
  onSaveConfig: (payload) => configStore.save(payload, 'quick-config'),
  onTestConfig: tauriDesktop
    ? (payload) => configStore.testConnection(payload)
    : null,
});

function placeConfigInput(el, rect, scale, alpha, editable) {
  if (!el || !rect) return;
  const x = rect.x * scale;
  const y = rect.y * scale;
  const w = rect.w * scale;
  const h = rect.h * scale;
  el.style.left = `${x}px`;
  el.style.top = `${y}px`;
  el.style.width = `${w}px`;
  el.style.height = `${h}px`;
  el.style.borderRadius = `${Math.max(4, 10 * scale)}px`;
  el.style.fontSize = `${Math.max(9, 13.5 * scale)}px`;
  el.style.padding = `0 ${Math.max(6, 11 * scale)}px`;
  el.style.opacity = String(alpha);
  el.style.visibility = alpha > 0.003 ? 'visible' : 'hidden';
  const active = editable && alpha > 0.95;
  el.style.pointerEvents = active ? 'auto' : 'none';
  el.readOnly = !editable;
  el.tabIndex = active ? 0 : -1;
}

function syncConfigOverlay(frame) {
  if (!configOverlayEl || !configClipEl || !modelInput || !keyInput) return;
  const allowNative =
    flow.state.mode === 'interactive' &&
    flow.state.activePage === 'overview' &&
    !flow.state.startup &&
    !settingsPage.isVisible() &&
    frame &&
    frame.L &&
    frame.S;
  if (!allowNative) {
    blurConfigInputs();
    configOverlayEl.hidden = true;
    lastConfigOverlay = {
      visible: false,
      modelOpacity: 0,
      keyOpacity: 0,
      clipPath: 'none',
      modelRect: null,
      keyRect: null,
    };
    return;
  }

  const ov = computeConfigOverlayLayout(frame.L, frame.S);
  if (!ov.visible) {
    blurConfigInputs();
    configOverlayEl.hidden = true;
    modelInput.style.pointerEvents = 'none';
    keyInput.style.pointerEvents = 'none';
    lastConfigOverlay = {
      visible: false,
      modelOpacity: 0,
      keyOpacity: 0,
      clipPath: ov.clipPath,
      modelRect: null,
      keyRect: null,
    };
    return;
  }

  const editable = flow.state.stage === 'config' && !flow.state.advance;
  if (!editable) blurConfigInputs();

  if (!modelComposing && modelInput.value !== flow.localConfig.model) {
    modelInput.value = flow.localConfig.model;
  }
  if (!keyComposing && keyInput.value !== flow.localConfig.key) {
    keyInput.value = flow.localConfig.key;
  }
  keyInput.placeholder =
    flow.localConfig.hasApiKey && !flow.localConfig.key ? '已保存密钥（留空沿用）' : 'API 密钥';

  const scale = stage.getMetrics().viewScale;
  configOverlayEl.hidden = false;
  configClipEl.style.clipPath = ov.clipPath;
  placeConfigInput(modelInput, ov.modelRect, scale, ov.modelAlpha, editable);
  placeConfigInput(keyInput, ov.keyRect, scale, ov.keyAlpha, editable);

  if (editable && pendingFocusField) {
    const f = pendingFocusField;
    pendingFocusField = null;
    applyFocusConfigInput(f);
  }

  lastConfigOverlay = {
    visible: true,
    modelOpacity: ov.modelAlpha,
    keyOpacity: ov.keyAlpha,
    clipPath: ov.clipPath,
    modelRect: ov.modelRect
      ? { x: ov.modelRect.x * scale, y: ov.modelRect.y * scale, w: ov.modelRect.w * scale, h: ov.modelRect.h * scale }
      : null,
    keyRect: ov.keyRect
      ? { x: ov.keyRect.x * scale, y: ov.keyRect.y * scale, w: ov.keyRect.w * scale, h: ov.keyRect.h * scale }
      : null,
  };
}

// ---- 底部 HTML 固定停止胶囊同步（常规 splash / morph 启动阶段一律隐藏；自动补扫进行中与首页真实扫描中显示）
function syncStopOverlay() {
  if (!stopBar) return;
  const inMorph = Boolean(flow.state.startup && flow.state.startup.phase === 'morph') || flow.state.stage === 'morph';
  const inSplash = Boolean(flow.state.startup && flow.state.startup.phase !== 'morph');
  const preparingHome = Boolean(
    !inSplash &&
      !inMorph &&
      realScan.state.active &&
      isScanPreparingEvidence(realScan.state),
  );
  const autoRebuildRunning = Boolean(
    realScan.state.active &&
      (realScan.state.status === 'scanning' || isScanPreparingEvidence(realScan.state)) &&
      realScan.state.autoRebuild?.active,
  );
  const autoRebuildSplash = inSplash && autoRebuildRunning;
  const nextAutoAttr = autoRebuildSplash ? '1' : '0';
  if (document.body.dataset.autoRebuild !== nextAutoAttr) {
    document.body.dataset.autoRebuild = nextAutoAttr;
  }

  const visible =
    !inMorph &&
    (!inSplash || autoRebuildSplash) &&
    !settingsPage.isVisible() &&
    !driveSwitch.isFlying() &&
    !driveSwitch.hasStagedTerminal() &&
    realScan.state.active &&
    (realScan.state.status === 'scanning' || preparingHome) &&
    (autoRebuildSplash || flow.state.t >= flow.t0);
  stopBar.hidden = !visible;
  stopBar.classList.remove('splash-stop');
  btnStop.disabled = stopping;
  if (visible && stopStatusEl) {
    const status = autoRebuildRunning
      ? '目录还没理齐，我再理一遍'
      : preparingHome
        ? '整理中'
        : realScan.state.complete
          ? '重扫中'
          : '扫描中';
    if (stopStatusEl.textContent !== status) stopStatusEl.textContent = status;
    const label = stopping ? '正在停止' : '停止';
    if (btnStop.lastElementChild.textContent !== label) btnStop.lastElementChild.textContent = label;
  }
}

// ---- 真实扫描控制
let stopping = false;
let listenersPromise = null;
const eventLog = [];
let progressTelemetry = {
  count: 0,
  mftCount: 0,
  maxMftDone: 0,
  maxMftTotal: 0,
  sources: [],
  phases: [],
  samples: [],
};

function resetProgressTelemetry() {
  progressTelemetry = {
    count: 0,
    mftCount: 0,
    maxMftDone: 0,
    maxMftTotal: 0,
    sources: [],
    phases: [],
    samples: [],
  };
}

function recordProgressTelemetry(payload) {
  if (!payload || typeof payload !== 'object') return;
  progressTelemetry.count += 1;
  const mftDone = Number(payload.mftDone ?? payload.mft_done ?? 0);
  const mftTotal = Number(payload.mftTotal ?? payload.mft_total ?? 0);
  if (mftTotal > 0) {
    progressTelemetry.mftCount += 1;
    if (mftDone > progressTelemetry.maxMftDone) progressTelemetry.maxMftDone = mftDone;
    if (mftTotal > progressTelemetry.maxMftTotal) progressTelemetry.maxMftTotal = mftTotal;
  }
  const src = String(payload.source || '');
  if (src && !progressTelemetry.sources.includes(src)) progressTelemetry.sources.push(src);
  const ph = String(payload.phase || '');
  if (ph && !progressTelemetry.phases.includes(ph)) progressTelemetry.phases.push(ph);
  if (progressTelemetry.samples.length < 16) {
    progressTelemetry.samples.push({
      scanId: payload.scanId ?? payload.scan_id,
      phase: ph,
      source: src,
      visited: payload.visited,
      mftDone,
      mftTotal,
      doneChildren: payload.doneChildren ?? payload.done_children,
      totalChildren: payload.totalChildren ?? payload.total_children,
      bytesSoFar: payload.bytesSoFar ?? payload.bytes_so_far,
      elapsedMs: payload.elapsedMs ?? payload.elapsed_ms,
    });
  }
}

async function ensureScanListeners() {
  if (!tauriDesktop) return;
  if (listenersPromise) return listenersPromise;
  if (typeof window.__TAURI__.event?.listen !== 'function') throw new Error('无法监听扫描进度');
  listenersPromise = Promise.all([
    listenTauriEvent('ai-analysis-event', analysis.onProgress),
    listenTauriEvent('scan-progress', (payload) => {
      recordProgressTelemetry(payload);
      if (!driveSwitch.interceptScanEvent('progress', payload, lastFrame, bridgeState)) {
        realScan.onProgress(payload);
      }
      renderNow();
    }),
    listenTauriEvent('scan-complete', (payload) => {
      eventLog.push({ event: 'scan-complete', payload });
      if (!driveSwitch.interceptScanEvent('complete', payload, lastFrame, bridgeState)) {
        realScan.onComplete(payload);
      }
      renderNow();
    }),
    listenTauriEvent('scan-enhanced', (payload) => {
      eventLog.push({ event: 'scan-enhanced', payload });
      if (!driveSwitch.interceptScanEvent('enhanced', payload, lastFrame, bridgeState)) {
        realScan.onEnhanced(payload);
      }
      renderNow();
    }),
    listenTauriEvent('scan-cancelled', (payload) => {
      eventLog.push({ event: 'scan-cancelled', payload });
      if (!driveSwitch.interceptScanEvent('cancelled', payload, lastFrame, bridgeState)) {
        realScan.onCancelled(payload);
      }
      renderNow();
    }),
    listenTauriEvent('scan-error', (payload) => {
      eventLog.push({ event: 'scan-error', payload });
      if (!driveSwitch.interceptScanEvent('error', payload, lastFrame, bridgeState)) {
        realScan.onError(payload);
      }
      renderNow();
    }),
  ]).catch((err) => {
    listenersPromise = null;
    throw err;
  });
  return listenersPromise;
}

async function dispatchStartScan(targetPath) {
  try {
    await ensureScanListeners();
  } catch (err) {
    realScan.onError({ message: String(err) });
    renderNow();
    return { ok: false, error: String(err) };
  }
  const res = await startRealScan(targetPath);
  if (res.ok && res.ack) {
    realScan.bindAck({
      scanId: res.ack.scanId ?? res.ack.scan_id,
      root: res.ack.root,
    });
    renderNow();
  } else {
    realScan.onError({ message: res.error || '未能启动扫描' });
    renderNow();
  }
  return res;
}

function volumeIdentityForPath(targetPath) {
  const drives = bridgeState.rawDrives;
  if (!Array.isArray(drives) || drives.length === 0) return null;
  const nr = normRoot(targetPath);
  const matched = nr
    ? drives.find((d) => normRoot(d.root) === nr)
    : bridgeState.mapping?.primary || null;
  return matched ? resolveDriveVolumeIdentity(matched) : null;
}

function getDriveSwitchGate() {
  const hasMultipleDrives = Boolean(
    bridgeState.real && Array.isArray(bridgeState.rawDrives) && bridgeState.rawDrives.length >= 2,
  );
  return evaluateDriveSwitchGate({
    tauriDesktop,
    hasMultipleDrives,
    startup: flow.state.startup,
    scan: realScan.state,
    aiSessionActive: tauriDesktop ? analysis.isSessionActive() : false,
    settingsOpen: settingsPage.isOpen(),
  });
}

async function triggerRealScan(path = null) {
  if (!tauriDesktop) {
    return { ok: false, mode: 'browser-fallback', error: '普通浏览器模式不支持真实扫描' };
  }
  const targetPath = path != null && String(path).trim() !== ''
    ? String(path)
    : (bridgeState.mapping && bridgeState.mapping.primary ? bridgeState.mapping.primary.root : null);

  // 手动/初始扫描开启全新轮次（重置本轮自动补扫机会）；scanId=0 表示等待后端分配的新 id，不误伤快速完成事件
  stopEvidencePolling();
  flow.closeWarnDetail?.();
  if (!flow.state.startup) flow.clearHomeSettle?.();
  filesPage.invalidateDetail('正在重新扫描，详情已关闭');
  analysis.invalidate('重新扫描');
  driveSwitch.cancelSettle();
  const rootPath = targetPath || `${DISK.letter}\\`;
  realScan.beginScan({
    scanId: 0,
    root: rootPath,
    volumeIdentity: volumeIdentityForPath(rootPath),
    isAutoRebuild: false,
  });
  stopping = false;
  renderNow();
  return dispatchStartScan(targetPath);
}

function triggerAutoRebuild({ root = null, reason = null, parentScanId = 0 } = {}) {
  if (!tauriDesktop) return false;
  const targetPath = root != null && String(root).trim() !== ''
    ? String(root)
    : (realScan.state.root || (bridgeState.mapping && bridgeState.mapping.primary ? bridgeState.mapping.primary.root : `${DISK.letter}\\`));
  if (!realScan.canAutoRebuild(reason, targetPath)) return false;

  // 同步切入自动补扫态并防循环标记 attempted=true，防止在途帧或异步竞态二次触发；保留切盘等待落定标记
  stopEvidencePolling();
  flow.closeWarnDetail?.();
  analysis.invalidate(null);
  driveSwitch.cancelSettle({ keepAwaiting: true });
  const started = realScan.beginAutoRebuild({
    root: targetPath,
    volumeIdentity: volumeIdentityForPath(targetPath) || realScan.state.volumeIdentity || null,
    reason,
    parentScanId,
  });
  if (!started) return false;
  if (flow.state.startup) {
    flow.resetStartupForAutoRebuild(reason);
  }
  stopping = false;
  dispatchStartScan(targetPath).catch(() => {});
  return true;
}

async function triggerStopScan() {
  if (!tauriDesktop || stopping) return { ok: false, stopped: false };
  const inPreparing = isScanPreparingEvidence(realScan.state);
  if (realScan.state.status !== 'scanning' && !inPreparing) return { ok: false, stopped: false };
  stopping = true;
  if (inPreparing) {
    stopEvidencePolling();
    driveSwitch.cancelSettle();
    realScan.stopPreparing();
    stopping = false;
    renderNow();
    const res = await stopRealScan().catch(() => ({ ok: true, stopped: false }));
    return { ...res, stopped: true };
  }
  renderNow();
  const res = await stopRealScan();
  if (!res.stopped) stopping = false;
  renderNow();
  return res;
}

function startDriveSwitchScan(seq, drive, root) {
  if (!tauriDesktop) return;
  stopEvidencePolling();
  stopping = false;
  const volId = drive ? resolveDriveVolumeIdentity(drive) : volumeIdentityForPath(root);
  realScan.beginScan({
    scanId: 0,
    root,
    volumeIdentity: volId,
    isAutoRebuild: false,
  });
  renderNow();
  ensureScanListeners()
    .then(() => startRealScan(root))
    .then((res) => {
      driveSwitch.onScanStartResult(seq, res, root);
      renderNow();
    })
    .catch((err) => {
      driveSwitch.onScanStartResult(seq, { ok: false, error: String(err) }, root);
      renderNow();
    });
}

let driveRefreshSeq = 0;

function refreshDrivesDuringSwitch(switchSeq, expectedKey) {
  if (!tauriDesktop) return;
  const token = ++driveRefreshSeq;
  fetchRealDrives()
    .then((res) => {
      if (token !== driveRefreshSeq || !res.ok || !Array.isArray(res.drives) || res.drives.length === 0) return;
      bridgeState.rawDrives = res.drives;
      const curKey = bridgeState.mapping?.primary?.key || expectedKey;
      const idx = res.drives.findIndex((d) => d.key === curKey);
      bridgeState.mapping = applyRealDrives(res.drives, idx >= 0 ? idx : 0);
      driveSwitch.updateFreshDrives(res.drives);
      const primary = bridgeState.mapping.primary;
      // 若同步步进导致飞行已先按旧缓存落地，随后异步 list_drives 才回报该盘已换卷，则立即失效旧缓存并补发重扫
      if (
        primary &&
        primary.key === expectedKey &&
        !driveSwitch.isFlying() &&
        realScan.state.status === 'complete' &&
        normRoot(realScan.state.root) === normRoot(primary.root)
      ) {
        const freshVol = resolveDriveVolumeIdentity(primary);
        if (
          freshVol !== 'unknown' &&
          realScan.state.volumeIdentity &&
          realScan.state.volumeIdentity !== 'unknown' &&
          realScan.state.volumeIdentity !== freshVol
        ) {
          recyclePage.onVolumeChange();
          realScan.invalidateCache(primary.root);
          driveSwitch.markAwaitingDriveSettle(primary.root);
          startDriveSwitchScan(switchSeq, primary, primary.root);
          return;
        }
      }
      renderNow();
    })
    .catch(() => {});
}

async function switchRealDrive(targetIndex = -1) {
  const gate = getDriveSwitchGate();
  if (!gate.allowed) return false;
  const drives = bridgeState.rawDrives;
  if (!Array.isArray(drives) || drives.length < 2) return false;
  const curIdx = bridgeState.mapping ? bridgeState.mapping.activeIndex : 0;

  blurConfigInputs();
  flow.closeWarnDetail?.();
  flow.clearHomeSettle?.();

  // 先冻结当前视觉帧快照并启动 0.72s 轨道交换（飞行期间并发只读刷新盘卷身份，落位后再决定命中缓存或发 start_scan）
  const sw = driveSwitch.beginSwitch({
    drives,
    currentActiveIndex: curIdx,
    targetIndex,
    lastFrame,
    bridgeState,
    chromeOffset: currentChromeOffset(),
  });
  if (!sw) return false;
  filesPage.invalidateDetail('已切换磁盘，详情已关闭');
  recyclePage.onDriveSwitch();
  analysis.invalidate('切换磁盘');

  bridgeState.mapping = applyRealDrives(drives, sw.toIndex);
  flow.enterHomeInteractive();
  stopping = false;
  renderNow();

  refreshDrivesDuringSwitch(sw.seq, sw.targetDrive.key);
  return true;
}

if (btnStop) {
  btnStop.addEventListener('click', (ev) => {
    ev.stopPropagation();
    if (flow.state.startup && !realScan.state.autoRebuild?.active) return;
    triggerStopScan();
  });
}

function currentChromeOffset() {
  if (flow.state.startup) return null;
  const m = stage.getMetrics();
  if (!m.fullViewportMode || (m.headerLeftDx === 0 && m.headerRightDx === 0 && m.headerTopDy === 0)) return null;
  return { leftDx: m.headerLeftDx, rightDx: m.headerRightDx, topDy: m.headerTopDy };
}

function viewHookForCurrentMode() {
  const chromeOffset = currentChromeOffset();
  const modelBadge = configStore.getModelBadge();
  const settingsOpen = settingsPage.isOpen();
  if (realScan.state.active) {
    const gate = getDriveSwitchGate();
    const switchLocked = Boolean(
      !gate.allowed &&
        gate.reason !== 'unavailable' &&
        gate.reason !== 'startup' &&
        gate.reason !== 'settings',
    );
    const effectiveScanStatus =
      realScan.state.status === 'scanning' || isScanPreparingEvidence(realScan.state)
        ? 'scanning'
        : realScan.state.status;
    return (S, L) => {
      if (flow.state.mode === 'interactive') flow.applyViewOverrides(S, L, chromeOffset, { modelBadge, settingsOpen });
      realScan.applyOverrides(S, L, {
        bridgeState,
        mouse: flow.state.mouse,
        flowStage: flow.state.stage,
        startup: flow.state.startup,
        chromeOffset,
        modelBadge,
        homeSettleAge: flow.state.homeSettleAge,
      });
      const metrics = stage.getMetrics();
      analysis.syncDrillScale(metrics.viewScale, S.poseC?.s || 1);
      analysis.decorate(S, metrics, chromeOffset, L);
      driveSwitch.applyOverrides(S, L, {
        bridgeState,
        chromeOffset,
        switchLocked,
        lockReason: gate.reason,
      });
      flow.applyHoverFx(S, L, {
        chromeOffset,
        scanStatus: effectiveScanStatus,
        pipAvailable: gate.allowed,
        settingsOpen,
      });
    };
  }
  return flow.state.mode === 'interactive'
    ? (S, L) => {
        flow.applyViewOverrides(S, L, chromeOffset, { modelBadge, settingsOpen });
        flow.applyHoverFx(S, L, { chromeOffset, scanStatus: null, pipAvailable: true, settingsOpen });
      }
    : null;
}

let lastFrame = null;
function syncCanvasCursor() {
  if (!canvas) return;
  if (!flow.state.mouse.inside || !lastFrame) {
    if (canvas.style.cursor !== 'default') canvas.style.cursor = 'default';
    return;
  }
  const next = settingsPage.isOpen()
    ? settingsPage.cursorAt(flow.state.mouse.x, flow.state.mouse.y)
    : flow.cursorStyleAt(flow.state.mouse.x, flow.state.mouse.y, lastFrame.L, lastFrame.S, interactionHooks());
  if (canvas.style.cursor !== next) canvas.style.cursor = next;
}

// ---- 只读证据状态回读兜底轮询（仅真实 Tauri 模式 && 已容量完成 && 证据 pending 时运行；绝不触发扫描）
const evidencePoll = {
  timer: null,
  inFlight: false,
  scanId: 0,
  attempts: 0,
};

function stopEvidencePolling() {
  if (evidencePoll.timer !== null) {
    clearTimeout(evidencePoll.timer);
    evidencePoll.timer = null;
  }
  evidencePoll.scanId = 0;
}

function shouldPollEvidenceNow() {
  if (!tauriDesktop) return false;
  if (flow.state.mode !== 'interactive') return false;
  if (flow.state.startup) {
    if (flow.state.startup.phase === 'morph') return false;
  } else if (flow.state.stage !== 'home') {
    return false;
  }
  if (driveSwitch.isFlying()) return false;
  return isEvidencePollEligible(realScan.state);
}

async function runEvidencePollOnce() {
  evidencePoll.timer = null;
  if (!shouldPollEvidenceNow() || evidencePoll.inFlight) {
    if (!shouldPollEvidenceNow()) stopEvidencePolling();
    return;
  }
  const targetScanId = realScan.state.scanId;
  evidencePoll.inFlight = true;
  evidencePoll.attempts += 1;
  try {
    const res = await fetchScanEvidenceStatus(targetScanId);
    if (res.ok && res.status && realScan.state.scanId === targetScanId) {
      const updated = realScan.onEvidenceStatus(res.status);
      if (updated) driveSwitch.onEvidenceResolved(lastFrame, bridgeState);
    }
  } finally {
    evidencePoll.inFlight = false;
  }
  renderNow();
}

function syncEvidencePolling() {
  if (!shouldPollEvidenceNow()) {
    stopEvidencePolling();
    return;
  }
  const currentId = realScan.state.scanId;
  if (evidencePoll.scanId !== currentId) {
    if (evidencePoll.timer !== null) {
      clearTimeout(evidencePoll.timer);
      evidencePoll.timer = null;
    }
    evidencePoll.scanId = currentId;
  }
  if (evidencePoll.timer === null && !evidencePoll.inFlight) {
    evidencePoll.timer = setTimeout(() => {
      runEvidencePollOnce().catch(() => {});
    }, EVIDENCE_WAIT.pollIntervalMs);
  }
}

  // ---- 主导航语义 tablist 焦点代理与返回栈恢复（不截获鼠标事件，仅承载键盘聚焦/左右键/Esc 返回恢复）
let pendingFocusRestore = null;
let lastOffOverviewEvidenceFailedKey = null;

function isNavTabElement(el) {
  return Boolean(el && navTabButtons.includes(el));
}

function captureFocusDescriptor(el) {
  if (!el || el === document.body || el === document.documentElement) return null;
  const container = typeof el.closest === 'function' ? el.closest('#ai-result, #ai-control, #nav-tablist') : null;
  return {
    element: el,
    id: el.id || null,
    containerId: container ? container.id : null,
    action: el.dataset?.action || null,
    value: el.dataset?.value ?? null,
    page: el.dataset?.page || null,
    wasNavTab: isNavTabElement(el),
  };
}

function isElementFocusableNow(el) {
  if (!el || !el.isConnected || el.disabled || el.hidden) return false;
  if (typeof el.closest === 'function' && el.closest('[hidden]')) return false;
  return el.tabIndex >= 0;
}

function tryFocusDescriptor(desc) {
  if (!desc) return false;
  if (isElementFocusableNow(desc.element)) {
    try {
      desc.element.focus({ preventScroll: true });
      return document.activeElement === desc.element;
    } catch {
      return false;
    }
  }
  if (desc.id) {
    const byId = document.getElementById(desc.id);
    if (isElementFocusableNow(byId)) {
      try {
        byId.focus({ preventScroll: true });
        return document.activeElement === byId;
      } catch {
        return false;
      }
    }
  }
  if (desc.containerId && desc.action) {
    const host = document.getElementById(desc.containerId);
    if (host && !host.hidden) {
      const candidates = [...host.querySelectorAll('button[data-action]')];
      const exact = candidates.find(
        (b) => b.dataset.action === desc.action && (desc.value == null || b.dataset.value === desc.value) && isElementFocusableNow(b),
      );
      const fallback = exact || candidates.find((b) => b.dataset.action === desc.action && isElementFocusableNow(b));
      if (fallback) {
        try {
          fallback.focus({ preventScroll: true });
          return document.activeElement === fallback;
        } catch {
          return false;
        }
      }
    }
  }
  return false;
}

function blurNavTabs() {
  for (const btn of navTabButtons) {
    if (btn && document.activeElement === btn) btn.blur();
  }
  flow.setNavTabFocus(-1, false);
}

function focusNavTab(index) {
  const btn = navTabButtons[index];
  if (!btn || !navTablistEl || navTablistEl.hidden) return false;
  for (let i = 0; i < navTabButtons.length; i++) {
    const b = navTabButtons[i];
    if (!b) continue;
    b.setAttribute('aria-selected', String(i === index));
    b.tabIndex = i === index ? 0 : -1;
  }
  try {
    btn.focus({ preventScroll: true });
    flow.setNavTabFocus(index, document.activeElement === btn);
    return document.activeElement === btn;
  } catch {
    return false;
  }
}

function syncNavTablist(frame) {
  if (!navTablistEl) return;
  const allow =
    flow.state.mode === 'interactive' &&
    !flow.state.startup &&
    !settingsPage.isOpen() &&
    Boolean(frame && frame.L && Array.isArray(frame.L.nav) && frame.L.nav.length >= 3);
  if (!allow) {
    blurNavTabs();
    navTablistEl.hidden = true;
    return;
  }
  const activeIdx = CONTENT_PAGE_INDEX[flow.state.activePage] ?? 0;
  const metrics = stage.getMetrics();
  const sc = metrics.viewScale || 1;
  const isLeft = Boolean(frame.L.topbarLeft);
  const nDx = metrics.fullViewportMode ? (isLeft ? metrics.headerLeftDx || 0 : metrics.headerRightDx || 0) : 0;
  const tDy = metrics.fullViewportMode ? metrics.headerTopDy || 0 : 0;
  navTablistEl.hidden = false;
  for (let i = 0; i < 3; i++) {
    const btn = navTabButtons[i];
    const n = frame.L.nav[i];
    if (!btn || !n) continue;
    const hit = typeof frame.L.navHitRect === 'function' ? frame.L.navHitRect(n) : { x: n.x - 8, y: n.y - 15, w: n.w + 16, h: 28 };
    btn.style.left = `${(hit.x + nDx) * sc}px`;
    btn.style.top = `${(hit.y + tDy) * sc}px`;
    btn.style.width = `${hit.w * sc}px`;
    btn.style.height = `${hit.h * sc}px`;
    btn.setAttribute('aria-selected', String(i === activeIdx));
    btn.tabIndex = i === activeIdx ? 0 : -1;
  }
  const focusedIdx = navTabButtons.indexOf(document.activeElement);
  flow.setNavTabFocus(focusedIdx, focusedIdx >= 0);
}

function flushPendingFocusRestore(layers) {
  if (!pendingFocusRestore) return;
  if (flow.state.activePage !== 'overview' || settingsPage.isVisible() || flow.state.startup) {
    pendingFocusRestore = null;
    return;
  }
  if (!layers || layers.overview <= 0.003) return;
  const desc = pendingFocusRestore;
  pendingFocusRestore = null;
  if (!tryFocusDescriptor(desc)) {
    focusNavTab(0);
  }
  const focusedIdx = navTabButtons.indexOf(document.activeElement);
  flow.setNavTabFocus(focusedIdx, focusedIdx >= 0);
}

function navigateToContentPage(targetPage, { source = 'click', preFocusEl = null } = {}) {
  const preEl = preFocusEl || document.activeElement;
  const returnFocus =
    flow.state.activePage === 'overview' && targetPage !== 'overview'
      ? captureFocusDescriptor(preEl)
      : null;
  const res = flow.navigateToPage(targetPage, {
    source,
    settingsOpen: settingsPage.isOpen(),
    isDriveSwitching: driveSwitch.isFlying(),
    returnFocus,
  });
  if (!res.changed) {
    if (source === 'keyboard' && !flow.state.startup && !settingsPage.isOpen()) {
      focusNavTab(CONTENT_PAGE_INDEX[flow.state.activePage] ?? 0);
      renderNow();
    }
    return res;
  }
  pendingFocusRestore = null;
  renderNow();
  const targetIdx = CONTENT_PAGE_INDEX[res.toPage] ?? 0;
  if (res.toPage === 'overview' && source === 'escape') {
    if (res.restoredFocus && tryFocusDescriptor(res.restoredFocus)) {
      const focusedIdx = navTabButtons.indexOf(document.activeElement);
      flow.setNavTabFocus(focusedIdx, focusedIdx >= 0);
    } else if (res.restoredFocus && !res.restoredFocus.wasNavTab && res.restoredFocus.containerId) {
      pendingFocusRestore = res.restoredFocus;
      focusNavTab(0);
    } else {
      focusNavTab(0);
    }
  } else {
    focusNavTab(targetIdx);
  }
  renderNow();
  return res;
}

navTabButtons.forEach((btn, idx) => {
  if (!btn) return;
  btn.addEventListener('focus', () => {
    flow.setNavTabFocus(idx, true);
    renderNow();
  });
  btn.addEventListener('blur', (ev) => {
    if (!navTabButtons.includes(ev.relatedTarget)) {
      flow.setNavTabFocus(-1, false);
      renderNow();
    }
  });
  btn.addEventListener('keydown', (ev) => {
    if (ev.isComposing || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (settingsPage.isOpen() || flow.state.startup || driveSwitch.isFlying()) return;
    if (ev.key === 'ArrowRight') {
      ev.preventDefault();
      ev.stopPropagation();
      navigateToContentPage(CONTENT_PAGES[(idx + 1) % CONTENT_PAGES.length], { source: 'keyboard', preFocusEl: btn });
      return;
    }
    if (ev.key === 'ArrowLeft') {
      ev.preventDefault();
      ev.stopPropagation();
      navigateToContentPage(CONTENT_PAGES[(idx + CONTENT_PAGES.length - 1) % CONTENT_PAGES.length], { source: 'keyboard', preFocusEl: btn });
      return;
    }
    if (ev.key === 'Home') {
      ev.preventDefault();
      ev.stopPropagation();
      navigateToContentPage('overview', { source: 'keyboard', preFocusEl: btn });
      return;
    }
    if (ev.key === 'End') {
      ev.preventDefault();
      ev.stopPropagation();
      navigateToContentPage('recycle', { source: 'keyboard', preFocusEl: btn });
      return;
    }
    if (ev.key === 'Enter' || ev.key === ' ') {
      ev.preventDefault();
      ev.stopPropagation();
      navigateToContentPage(CONTENT_PAGES[idx], { source: 'keyboard', preFocusEl: btn });
    }
  });
});

function checkNonStartupEvidenceTimeout() {
  if (!tauriDesktop || flow.state.startup) return;
  if (isEvidencePollEligible(realScan.state)) {
    const waited = Math.max(0, realScan.state.clock - (realScan.state.completeAtClock || 0));
    if (waited >= EVIDENCE_WAIT.timeoutSec) {
      realScan.markEvidenceTimeout(realScan.state.scanId);
    }
  }
  // 首页非切盘态：手动重扫产生可自动补扫的证据失败时，同样遵守每轮仅自动补扫一次规则
  if (!driveSwitch.isFlying() && realScan.state.status === 'complete' && isEvidenceFailedForScan(realScan.state)) {
    const reason = realScan.state.evidence?.reason || 'cancelled_or_invalidated';
    if (realScan.canAutoRebuild(reason, realScan.state.root)) {
      triggerAutoRebuild({
        root: realScan.state.root,
        reason,
        parentScanId: realScan.state.scanId,
      });
    } else {
      if (realScan.state.autoRebuild?.active) {
        realScan.finishAutoRebuild();
      }
      if (reason !== 'scan_invalidated' && reason !== 'cancelled_or_invalidated') {
        realScan.commitCurrentCache('evidence_failed');
      }
      if (flow.state.activePage !== 'overview') {
        const failKey = `${realScan.state.scanId}:${reason}`;
        if (failKey !== lastOffOverviewEvidenceFailedKey) {
          lastOffOverviewEvidenceFailedKey = failKey;
          analysis.notifyEvidenceLocked(reason);
        }
      }
      driveSwitch.onEvidenceResolved(lastFrame, bridgeState);
    }
  }
}

function renderNow() {
  const layers = flow.getPageLayerAlphas();
  if (tauriDesktop) analysis.sync(settingsPage.isVisible(), flow.state.activePage, layers.overview);
  flushPendingFocusRestore(layers);
  flow.syncStartup(realScan.state);
  checkNonStartupEvidenceTimeout();
  syncEvidencePolling();
  syncStartupWindow();
  stage.syncViewportSizeIfNeeded();
  const overlayPainter = settingsPage.isVisible() && !flow.state.startup ? (ctx, info) => settingsPage.paint(ctx, info) : null;
  lastFrame = stage.prepareFrame(flow.state.t, flow.getValues(), viewHookForCurrentMode(), overlayPainter);
  syncNavTablist(lastFrame);
  syncConfigOverlay(lastFrame);
  settingsPage.syncOverlay(stage.getMetrics());
  syncStopOverlay();
  filesPage.sync({
    activePage: flow.state.activePage,
    alpha: layers.files,
    visible: flow.state.mode === 'interactive' && !flow.state.startup && !settingsPage.isVisible() && !driveSwitch.isFlying(),
    metrics: stage.getMetrics(),
    bottomBarVisible: !stopBar.hidden || !aiControl.hidden,
  });
  recyclePage.sync({
    activePage: flow.state.activePage,
    alpha: layers.recycle,
    visible: flow.state.mode === 'interactive' && !flow.state.startup && !settingsPage.isVisible() && !driveSwitch.isFlying(),
    metrics: stage.getMetrics(),
    bottomBarVisible: !stopBar.hidden || !aiControl.hidden,
  });
  syncCanvasCursor();
  return lastFrame;
}

function setInteractiveStage(stageName, relT) {
  blurConfigInputs();
  flow.state.mode = 'interactive';
  flow.state.stage = stageName;
  flow.state.advance = null;
  flow.state.runUntilRel = null;
  flow.state.t = flow.t0 + relT;
}

function applyNamedFrame(name) {
  switch (name) {
    case 'splash':
      flow.seekAbs(1.2, { showCursor: true });
      break;
    case 'static':
      flow.seekRel(ANCHORS.home, { showCursor: true });
      break;
    case 'running':
      flow.seekRel(16.0, { showCursor: false });
      break;
    case 'home':
      flow.enterHomeInteractive();
      break;
    case 'config':
      flow.enterConfig('model');
      break;
    case 'ready':
      setInteractiveStage('ready', ANCHORS.ready);
      break;
    case 'confirming':
      setInteractiveStage('confirming', ANCHORS.confirming);
      break;
    case 'paused':
      setInteractiveStage('paused', ANCHORS.paused);
      break;
    case 'incomplete':
      setInteractiveStage('incomplete', ANCHORS.incomplete);
      break;
    case 'published':
      setInteractiveStage('published', ANCHORS.published);
      break;
    default:
      return false;
  }
  return true;
}

if (params.get('t') != null) {
  flow.seekAbs(Number(params.get('t')), { showCursor: params.get('cursor') !== '0' });
} else if (params.get('trel') != null) {
  flow.seekRel(Number(params.get('trel')), { showCursor: params.get('cursor') !== '0' });
} else if (params.get('frame')) {
  applyNamedFrame(params.get('frame'));
} else if (params.get('autoplay') === '0' || params.get('paused') === '1') {
  flow.seekAbs(0, { showCursor: true });
} else if (tauriDesktop) {
  realScan.enable();
  if (params.get('noscan') === '1') flow.enterHomeInteractive();
  else flow.startTauriIntro();
}

// One canvas and one viewport from the first frame. Handle user resize / DPI changes as usual.
applyResize();
if (typeof ResizeObserver !== 'undefined' && viewport) {
  const resizeObserver = new ResizeObserver(() => {
    applyResize();
    renderNow();
  });
  resizeObserver.observe(viewport);
}
window.addEventListener('resize', () => {
  applyResize();
  renderNow();
  if (currentStartupStage() === 'home') syncMaximizedIcon();
});

let splashVisible = !winApi;
if (winApi) {
  requestAnimationFrame(() => {
    recordWinCall('show', {});
    winApi.show().catch(() => {}).finally(() => {
      // Start the sweep clock only after the window is visible, even on a cold WebView.
      requestAnimationFrame(() => { splashVisible = true; lastRafNow = null; });
    });
  });
}

// 真实盘列表桥接与 AI 持久化配置预加载（异步，不阻塞首帧开场动画）
const initialScan = flow.state.startup ? triggerRealScan() : Promise.resolve(null);
const configHydration = configStore.hydrate();
const readyBridge = Promise.all([fetchRealDrives(), initialScan, configHydration]).then(([res]) => {
  bridgeState.mode = res.mode;
  bridgeState.ok = res.ok;
  bridgeState.error = res.error || null;
  bridgeState.rawDrives = res.drives;
  if (res.ok && Array.isArray(res.drives) && res.drives.length > 0) {
    bridgeState.real = true;
    bridgeState.mapping = applyRealDrives(res.drives);
    if (bridgeState.mapping.primary) {
      realScan.setVolumeIdentityForRoot(
        bridgeState.mapping.primary.root,
        resolveDriveVolumeIdentity(bridgeState.mapping.primary),
      );
    }
    if (flow.state.startup) flow.state.startup.pipReady = true;
  } else {
    bridgeState.real = false;
  }
  document.body.dataset.bridge = bridgeState.mode;
  document.body.dataset.driveSource = bridgeState.real ? 'real' : 'demo';
  if (flow.state.startup && realScan.state.status === 'idle') triggerRealScan();
  renderNow();
  return bridgeState;
});

if (document.fonts && document.fonts.ready) {
  document.fonts.ready.then(() => {
    stage.invalidateLayout();
    renderNow();
  });
}

function openSettingsView(tab = 'ai') {
  if (flow.state.startup) return false;
  blurConfigInputs();
  blurNavTabs();
  if (flow.state.stage === 'config') {
    flow.enterHomeInteractive();
  }
  return settingsPage.open(tab);
}

function interactionHooks(preFocusEl = null) {
  const gate = getDriveSwitchGate();
  const isPreparingEvidence = realScan.state.active ? isScanPreparingEvidence(realScan.state) : false;
  return {
    tauriLive: realScan.state.active,
    scanStatus: realScan.state.active ? realScan.state.status : null,
    isPreparingEvidence,
    canSwitchDrive: gate.allowed,
    pipLockReason: gate.reason,
    isDriveSwitching: driveSwitch.isFlying(),
    settingsOpen: settingsPage.isOpen(),
    chromeOffset: currentChromeOffset(),
    onNavigatePage: (page, opts = {}) => navigateToContentPage(page, { ...opts, preFocusEl }),
    onSector: analysis.openBucket,
    onDrillSegment: analysis.selectDrillSegment,
    onDrillToggleLegend: analysis.toggleDrillLegend,
    onDrillOpenList: analysis.openDrillList,
    onDrillCloseExpanded: analysis.collapseExpandedLabel,
    onDrillBack: analysis.close,
    onOpenSettings: () => {
      openSettingsView('ai');
    },
    onSwitchDrive: () => {
      switchRealDrive();
    },
    onRescan: () => {
      triggerRealScan(realScan.state.root || (bridgeState.mapping?.primary?.root ?? null));
    },
    onStopScan: () => {
      triggerStopScan();
    },
  };
}

// 指针与键盘交互
function clearPointerHover() {
  flow.setMouse(0, 0, false);
  settingsPage.setPointer(0, 0, false);
  if (canvas.style.cursor !== 'default') canvas.style.cursor = 'default';
}

canvas.addEventListener('pointermove', (ev) => {
  const p = stage.toLogical(ev.clientX, ev.clientY);
  flow.setMouse(p.x, p.y, true);
  if (settingsPage.isOpen()) {
    settingsPage.setPointer(p.x, p.y, true);
    const cur = settingsPage.cursorAt(p.x, p.y);
    if (canvas.style.cursor !== cur) canvas.style.cursor = cur;
    return;
  }
  if (lastFrame) {
    const hooks = interactionHooks();
    flow.syncHoverTargets(lastFrame.L, lastFrame.S, hooks);
    const cur = flow.cursorStyleAt(p.x, p.y, lastFrame.L, lastFrame.S, hooks);
    if (canvas.style.cursor !== cur) canvas.style.cursor = cur;
  }
});
canvas.addEventListener('pointerleave', clearPointerHover);
canvas.addEventListener('pointercancel', clearPointerHover);
window.addEventListener('blur', clearPointerHover);
document.addEventListener('mouseleave', clearPointerHover);
canvas.addEventListener('pointerdown', (ev) => {
  if (ev.button !== 0) return;
  // 启动透明小窗支持按住 Logo 拖动悬浮窗口
  if (tauriDesktop && winApi && flow.state.stage === 'splash') {
    winApi.startDragging().catch(() => {});
    return;
  }
  const p = stage.toLogical(ev.clientX, ev.clientY);
  if (settingsPage.isOpen()) {
    settingsPage.handleClick(p.x, p.y);
    renderNow();
    return;
  }
  const preFocusEl = document.activeElement;
  flow.handleClick(p.x, p.y, lastFrame.L, lastFrame.S, interactionHooks(preFocusEl));
  if (flow.state.lastClickTarget && flow.state.lastClickTarget.startsWith('nav:')) {
    ev.preventDefault();
  }
  renderNow();
});
window.addEventListener('keydown', (ev) => {
  if (settingsPage.isOpen()) {
    if (settingsPage.handleKeyDown(ev)) renderNow();
    return;
  }
  if (filesPage.handleDetailKey(ev)) return;
  if (tauriDesktop && !settingsPage.isVisible() && analysis.keydown(ev)) return;
  if (filesPage.handleKeyDown(ev)) return;
  if (recyclePage.handleKeyDown(ev)) return;
  flow.handleKeyDown(ev, interactionHooks(document.activeElement));
  renderNow();
});

// 主循环：统一由 requestAnimationFrame 单调时间戳驱动（禁止混用 Date.now/外部时钟造成首帧或中途跳变）
let lastRafNow = null;
function tick(now) {
  const rawDt = !splashVisible || lastRafNow == null ? 0 : (now - lastRafNow) / 1000;
  lastRafNow = now;
  const dt = rawDt > 0 ? Math.min(rawDt, 0.05) : 0;
  flow.update(dt);
  realScan.update(dt);
  driveSwitch.update(dt);
  settingsPage.update(dt);
  if (tauriDesktop) analysis.advance(dt);

  renderNow();
  requestAnimationFrame(tick);
}

renderNow();
requestAnimationFrame(tick);

// 验收/调试 API（只读快照 + 扫描控制 + 确定性跳帧 + 窗口验证）
function snapshot() {
  const S = lastFrame ? lastFrame.S : null;
  const metrics = stage.getMetrics();
  const stStage = currentStartupStage();
  const startupView = flow.state.startup ? flow.getValues().startup : null;
  const layerAlphas = flow.getPageLayerAlphas();
  const navW = S && Array.isArray(S.navW) ? S.navW.map((v) => Number(v.toFixed(4))) : [1, 0, 0];
  const liveLayers = CONTENT_PAGES.filter((p) => layerAlphas[p] > 0.003);
  return {
    tauriDesktop,
    mode: flow.state.mode,
    stage: flow.state.stage,
    activePage: flow.state.activePage,
    nav: {
      activePage: flow.state.activePage,
      activeIndex: CONTENT_PAGE_INDEX[flow.state.activePage] ?? 0,
      navW,
      activeUnderlineCount: navW.filter((v) => v > 0.5).length,
      activeUnderlineIndex: navW.findIndex((v) => v > 0.5),
      navPos: Number((flow.state.pageNav.navPos || 0).toFixed(4)),
      transition: flow.state.pageNav.transition
        ? {
            active: true,
            from: flow.state.pageNav.transition.from,
            to: flow.state.pageNav.transition.to,
            elapsedMs: Number((flow.state.pageNav.transition.elapsed * 1000).toFixed(2)),
            durationMs: Number((flow.state.pageNav.transition.duration * 1000).toFixed(2)),
            maxDurationMs: PAGE_TRANSITION.durationMs,
          }
        : {
            active: false,
            from: null,
            to: null,
            elapsedMs: 0,
            durationMs: 0,
            maxDurationMs: PAGE_TRANSITION.durationMs,
          },
      layerAlphas: {
        overview: Number(layerAlphas.overview.toFixed(4)),
        files: Number(layerAlphas.files.toFixed(4)),
        recycle: Number(layerAlphas.recycle.toFixed(4)),
      },
      liveLayerCount: liveLayers.length,
      liveLayers,
      switchSeq: flow.state.pageNav.switchSeq,
      cancelledTransitions: flow.state.pageNav.cancelledTransitions,
      focusedTabIndex: flow.state.pageNav.focusedTabIndex,
      focusVisible: Boolean(flow.state.pageNav.focusVisible),
      returnStackDepth: flow.state.pageNav.returnStack.length,
      activeElementId: document.activeElement?.id || null,
      activeElementRole: document.activeElement?.getAttribute?.('role') || null,
      activeElementAction: document.activeElement?.dataset?.action || null,
      shellCopy: null,
    },
    files: filesPage.getSnapshot(),
    recycle: recyclePage.getSnapshot(),
    startupStage: stStage,
    windowSurface: document.body.dataset.surface || 'solid',
    backdropAlpha: metrics.backdropAlpha,
    windowSize: { innerWidth: window.innerWidth, innerHeight: window.innerHeight },
    stageMetrics: metrics,
    startup: flow.state.startup ? {
      ...flow.state.startup,
      frame: undefined,
      exitFrame: undefined,
      rebuildFade: startupView?.rebuildFade
        ? {
            active: true,
            alpha: Number(startupView.rebuildFade.alpha.toFixed(4)),
            elapsed: Number(startupView.rebuildFade.elapsed.toFixed(4)),
            duration: startupView.rebuildFade.duration,
            fromProgress: Number(startupView.rebuildFade.fromProgress.toFixed(4)),
            effectiveArc: Number((startupView.rebuildFade.fromProgress * startupView.rebuildFade.alpha).toFixed(4)),
          }
        : null,
      arc: lastFrame.frame.progress,
      revealFrontDeg: lastFrame.frame.revealFrontDeg,
      percent: lastFrame.frame.percent,
      badgeAlpha: lastFrame.frame.badgeAlpha,
      showPercent: Boolean(lastFrame.frame.badgeAlpha > 0.005),
      blade: lastFrame.frame.bladeAnglesDeg,
      cx: S.poseC.cx, cy: S.poseC.cy, radius: S.rOut,
      waitBreath: startupView?.waitBreath || null,
      captionPillWidth: lastFrame?.captionPillWidth ?? null,
      captionPillTargetWidth: lastFrame?.captionPillTargetWidth ?? null,
      caption: lastFrame.S && startupView
        ? startupView.caption || null
        : null,
    } : null,
    t: flow.state.t,
    tRel: flow.state.t - flow.t0,
    viewScale: metrics.viewScale,
    canvasSize: { width: canvas.width, height: canvas.height },
    titlebarVisible: Boolean(document.body.dataset.tauri === '1' && stStage === 'home'),
    stopBarVisible: Boolean(stopBar && !stopBar.hidden),
    spiritDocked: S ? Boolean(S.spiritDocked) : null,
    spirit: S && S.spirit
      ? { ax: S.spirit.ax, ay: S.spirit.ay, ang: S.spirit.ang, morph: S.spirit.morph, flying: S.spirit.flying }
      : null,
    configOverlay: {
      ...lastConfigOverlay,
      modelValue: modelInput ? modelInput.value : '',
      keyLen: keyInput ? keyInput.value.length : 0,
      keyValue: keyInput ? keyInput.value : '',
      keyType: keyInput ? keyInput.type : '',
      modelType: modelInput ? modelInput.type : '',
      activeField:
        document.activeElement === modelInput
          ? 'model'
          : document.activeElement === keyInput
            ? 'key'
            : 'none',
    },
    bridge: {
      mode: bridgeState.mode,
      ok: bridgeState.ok,
      real: bridgeState.real,
      error: bridgeState.error,
      drives: bridgeState.rawDrives,
      mapping: bridgeState.mapping
        ? {
            applied: bridgeState.mapping.applied,
            activeIndex: bridgeState.mapping.activeIndex,
            otherIsReal: bridgeState.mapping.otherIsReal,
            primaryLetter: bridgeState.mapping.primary ? bridgeState.mapping.primary.letter : null,
            otherLetter: bridgeState.mapping.other ? bridgeState.mapping.other.letter : null,
          }
        : null,
    },
    disk: { key: DISK.key, letter: DISK.letter, name: DISK.name },
    otherDisk: { key: OTHER_DISK.key, letter: OTHER_DISK.letter, name: OTHER_DISK.name },
    scan: realScan.getSnapshot(),
    evidencePolling: {
      active: Boolean(evidencePoll.timer !== null || evidencePoll.inFlight),
      scanId: evidencePoll.scanId,
      inFlight: evidencePoll.inFlight,
      attempts: evidencePoll.attempts,
      intervalMs: EVIDENCE_WAIT.pollIntervalMs,
      timeoutSec: EVIDENCE_WAIT.timeoutSec,
    },
    analysis: analysis.snapshot(),
    driveSwitch: (() => {
      const gate = getDriveSwitchGate();
      return {
        ...driveSwitch.getSnapshot(),
        canSwitchDrive: gate.allowed,
        lockReason: gate.reason,
      };
    })(),
    ovA: S ? S.ovA : 0,
    ovLabelC: S ? Number((S.ovLabelC || 0).toFixed(6)) : 0,
    logoAlpha: S ? S.logoAlpha : null,
    ringPose: S?.poseC ? { ...S.poseC } : null,
    bladeAng: S ? S.bladeAng : null,
    blade: (() => {
      if (!S || !S.specC || !S.specC.blade) return null;
      const g = getDockedBladeGeometry(S);
      const sc = metrics.viewScale || 1;
      const r2 = (v) => Number(v.toFixed(2));
      const bl = S.specC.blade;
      const interactive = isBladeInteractive(S, {
        stage: flow.state.stage,
        advancing: Boolean(flow.state.advance),
        startup: Boolean(flow.state.startup),
        scanStatus: realScan.state.active ? realScan.state.status : null,
      });
      return {
        docked: Boolean(S.spiritDocked),
        interactive,
        ang: r2(bl.ang),
        baseAng: r2(bl.baseAng ?? bl.ang),
        rIn: r2(bl.rIn),
        rOut: r2(bl.rOut),
        half: r2(bl.half),
        glow: r2(bl.glow ?? 0),
        lean: r2(bl.lean ?? 0),
        centerLogical: g ? { x: r2(g.centerLogical.x), y: r2(g.centerLogical.y) } : null,
        centerScreen: g
          ? {
              x: r2(metrics.stageX + g.centerLogical.x * sc),
              y: r2(metrics.stageY + g.centerLogical.y * sc),
            }
          : null,
        bubbleFocusSeq: flow.state.bubbleFocusSeq || 0,
        bubblePop: S.aiBubble ? r2(S.aiBubble.pop ?? 1) : null,
        bubblePulse: S.aiBubble ? r2(S.aiBubble.pulse ?? 0) : null,
      };
    })(),
    arcs: S && S.specC && S.specC.arcs
      ? S.specC.arcs.map((a) => ({
          cat: a.bucketId || a.cat,
          labelVisible: Boolean(a.cat),
          a0: a.a0,
          a1: a.a1,
          r0: a.r0,
          r1: a.r1,
          baseR0: a.baseR0 ?? a.r0,
          baseR1: a.baseR1 ?? a.r1,
          hover: a.hover || 0,
          ghost: Boolean(a.ghost),
          val: a.val,
          valA: a.valA ?? 0,
          bytes: a.bytes,
          drillSegment: Boolean(a.drillSegment),
          drillKey: a.drillKey || null,
          segKind: a.segKind || null,
          objectId: a.objectId || null,
          groupId: a.groupId || null,
          memberIds: a.drillSegment ? a.memberIds?.slice() : undefined,
          interactive: a.drillSegment ? Boolean(a.interactive) : !a.ghost,
          labelInteractive: a.drillSegment ? Boolean(a.labelInteractive ?? a.interactive) : !a.ghost,
          isMicro: a.drillSegment ? Boolean(a.isMicro) : false,
          rawSpanDeg: a.drillSegment && Number.isFinite(a.rawSpanDeg) ? Number(a.rawSpanDeg.toFixed(6)) : undefined,
          focusExpand: a.drillSegment ? (a.focusExpand || 0) : 0,
        }))
      : [],
    center: S && S.center ? S.center.map((s) => ({ A: s.A, B: s.B, U: s.U, C: s.C, D: s.D || '', alpha: s.alpha })) : null,
    bubble: S && S.aiBubble
      ? {
          kind: S.aiBubble.kind,
          alpha: S.aiBubble.alpha,
          x: S.aiBubble.x,
          y: S.aiBubble.y,
          w: S.aiBubble.w,
          h: S.aiBubble.h,
          tip: S.aiBubble.tip,
          lines: S.aiBubble.lines ? S.aiBubble.lines.map((l) => l.s) : [],
          buttons: S.aiBubble.buttons.map((b) => ({ key: b.key, label: b.label, disabled: b.disabled, r: b.r })),
        }
      : null,
    fixedAction: S && S.fixedAction
      ? {
          kind: S.fixedAction.kind,
          label: S.fixedAction.label,
          btn: S.fixedAction.btn,
          r: { x: S.fixedAction.x, y: S.fixedAction.y, w: S.fixedAction.w, h: S.fixedAction.h },
        }
      : null,
    ai: S && S.ai ? { model: S.ai.model, keyLen: S.ai.keyLen, test: S.ai.test, progress: S.ai.progress } : null,
    localConfig: {
      provider: flow.localConfig.provider,
      model: flow.localConfig.model,
      baseUrl: flow.localConfig.baseUrl,
      keyLen: flow.localConfig.key.length,
      hasApiKey: Boolean(flow.localConfig.hasApiKey),
      savedKeyLen: flow.localConfig.savedKeyLen || 0,
      test: flow.localConfig.test,
      saved: flow.localConfig.saved,
    },
    aiConfig: {
      ...configStore.getState(),
      modelBadge: configStore.getModelBadge(),
    },
    settings: settingsPage.getSnapshot(metrics),
    hover: {
      ...flow.hover.getDebugSnapshot(),
      cursor: canvas ? canvas.style.cursor || 'default' : 'default',
    },
    topbar: (() => {
      const L = (lastFrame && lastFrame.L) || stage.getLayout();
      if (!L) return null;
      const sc = metrics.viewScale || 1;
      const isLeft = Boolean(L.topbarLeft);
      const lDx = metrics.fullViewportMode ? metrics.headerLeftDx || 0 : 0;
      const nDx = metrics.fullViewportMode ? (isLeft ? metrics.headerLeftDx || 0 : metrics.headerRightDx || 0) : 0;
      const tDy = metrics.fullViewportMode ? metrics.headerTopDy || 0 : 0;
      const r2 = (v) => Number(v.toFixed(2));
      const toScreen = (r, dx, dy) => ({
        x: r2(metrics.stageX + (r.x + dx) * sc),
        y: r2(metrics.stageY + (r.y + dy) * sc),
        w: r2(r.w * sc),
        h: r2(r.h * sc),
      });
      const brandRect = (L.brand && L.brand.hitRect) || { x: 34, y: 34, w: 106, h: 46 };
      const navItems = (L.nav || []).map((n) => {
        const hit = typeof L.navHitRect === 'function' ? L.navHitRect(n) : { x: n.x - 4, y: n.y - 18, w: n.w + 8, h: n.h + 32 };
        return {
          i: n.i,
          label: n.label,
          logical: { x: r2(n.x + nDx), y: r2(n.y + tDy), w: r2(n.w), h: r2(n.h) },
          hitLogical: { x: r2(hit.x + nDx), y: r2(hit.y + tDy), w: r2(hit.w), h: r2(hit.h) },
          hitScreen: toScreen(hit, nDx, tDy),
        };
      });
      const pipCard = (L.pip && L.pip.card) || L.pipRect;
      const warnVisible = Boolean(S && S.rescan && S.rescan.a > 0.01 && S.rescan.line1 && S.rescan.line1.alpha > 0.01);
      const warnText = warnVisible ? S.rescan.line1.s : null;
      let warnLogical = null;
      let warnScreen = null;
      let warnDetailInfo = null;
      if (L.warn) {
        const computedWr = computeWarnRowRect(L, S);
        const tw = warnText && L.measureText ? Math.ceil(L.measureText(warnText, 12.5, 600)) : 230;
        const wr = computedWr || { x: L.warn.x - 8, y: L.warn.line1Y - 14, w: tw + 36, h: 28 };
        const wDx = isLeft ? lDx : 0;
        const wDy = isLeft ? tDy : 0;
        warnLogical = { x: r2(wr.x + wDx), y: r2(wr.y + wDy), w: r2(wr.w), h: r2(wr.h), line1Y: r2(L.warn.line1Y + wDy) };
        warnScreen = toScreen(wr, wDx, wDy);
        const wd = S && S.warnDetail ? S.warnDetail : null;
        const dr = computeWarnDetailRect(L);
        warnDetailInfo = {
          available: Boolean(wd && wd.available),
          open: Boolean(wd && wd.open),
          p: wd ? Number((wd.p || 0).toFixed(3)) : 0,
          skipped: wd ? wd.skipped : 0,
          visited: wd ? wd.visited : 0,
          total: wd ? wd.total : 0,
          logical: { x: r2(dr.x + wDx), y: r2(dr.y + wDy), w: r2(dr.w), h: r2(dr.h) },
          screen: toScreen(dr, wDx, wDy),
          closeLogical: { x: r2(dr.close.x + wDx), y: r2(dr.close.y + wDy), w: r2(dr.close.w), h: r2(dr.close.h) },
          closeScreen: toScreen(dr.close, wDx, wDy),
        };
      }
      const ctrlEl = document.querySelector('.titlebar-controls');
      const ctrlRect = ctrlEl && document.body.dataset.tauri === '1' && stStage === 'home' ? ctrlEl.getBoundingClientRect() : null;
      return {
        topbarLeft: isLeft,
        brand: {
          logical: { x: r2(brandRect.x + lDx), y: r2(brandRect.y + tDy), w: r2(brandRect.w), h: r2(brandRect.h) },
          screen: toScreen(brandRect, lDx, tDy),
        },
        divider: L.navDivider
          ? {
              logical: { x: r2(L.navDivider.x + nDx), y0: r2(L.navDivider.y0 + tDy), y1: r2(L.navDivider.y1 + tDy) },
              screen: {
                x: r2(metrics.stageX + (L.navDivider.x + nDx) * sc),
                y0: r2(metrics.stageY + (L.navDivider.y0 + tDy) * sc),
                y1: r2(metrics.stageY + (L.navDivider.y1 + tDy) * sc),
              },
            }
          : null,
        nav: navItems,
        settingsBtn: L.settingsBtn
          ? {
              logical: { x: r2(L.settingsBtn.x + nDx), y: r2(L.settingsBtn.y + tDy), w: r2(L.settingsBtn.w), h: r2(L.settingsBtn.h) },
              screen: toScreen(L.settingsBtn, nDx, tDy),
            }
          : null,
        pip: pipCard
          ? {
              visible: Boolean(S && (S.pipA || 0) > 0.01),
              alpha: S ? Number((S.pipA ?? 0).toFixed(3)) : 0,
              locked: Boolean(S && S.pipLocked),
              lockReason: S ? S.pipLockReason || null : null,
              labels: S && S.pipLabels ? S.pipLabels : null,
              centerLogical: { x: r2((L.pip ? L.pip.cx : 60) + nDx), y: r2((L.pip ? L.pip.cy : 114) + tDy) },
              centerScreen: {
                x: r2(metrics.stageX + ((L.pip ? L.pip.cx : 60) + nDx) * sc),
                y: r2(metrics.stageY + ((L.pip ? L.pip.cy : 114) + tDy) * sc),
              },
              cardLogical: { x: r2(pipCard.x + nDx), y: r2(pipCard.y + tDy), w: r2(pipCard.w), h: r2(pipCard.h) },
              cardScreen: toScreen(pipCard, nDx, tDy),
            }
          : null,
        warn: { visible: warnVisible, text: warnText, logical: warnLogical, screen: warnScreen, detail: warnDetailInfo },
        titlebarControls: ctrlRect
          ? { x: r2(ctrlRect.left), y: r2(ctrlRect.top), w: r2(ctrlRect.width), h: r2(ctrlRect.height) }
          : null,
        lastClickTarget: flow.state.lastClickTarget || null,
      };
    })(),
  };
}

function snapshotAfterRender() {
  renderNow();
  return snapshot();
}

window.__dashao = {
  ready: readyBridge.then(() => snapshot()),
  seek: (tAbs, showCursor = true) => {
    flow.seekAbs(tAbs, { showCursor });
    return snapshotAfterRender();
  },
  seekRel: (tRel, showCursor = true) => {
    flow.seekRel(tRel, { showCursor });
    return snapshotAfterRender();
  },
  frame: (name) => {
    applyNamedFrame(name);
    return snapshotAfterRender();
  },
  action: (key) => {
    flow.handleAction(key);
    return snapshotAfterRender();
  },
  clickLogical: (x, y) => {
    if (settingsPage.isOpen()) {
      settingsPage.handleClick(x, y);
      return snapshotAfterRender();
    }
    flow.handleClick(x, y, lastFrame.L, lastFrame.S, interactionHooks(document.activeElement));
    return snapshotAfterRender();
  },
  navigatePage: (page) => {
    const res = navigateToContentPage(page, { source: 'api', preFocusEl: document.activeElement });
    return { ...res, state: snapshotAfterRender() };
  },
  tickManual: (dtSeconds) => {
    flow.update(dtSeconds);
    realScan.update(dtSeconds);
    driveSwitch.update(dtSeconds);
    settingsPage.update(dtSeconds);
    if (tauriDesktop) analysis.advance(dtSeconds);
    return snapshotAfterRender();
  },
  openSettings: (tab = 'ai') => {
    const ok = openSettingsView(tab);
    return { ok, state: snapshotAfterRender() };
  },
  closeSettings: () => {
    const ok = settingsPage.close();
    return { ok, state: snapshotAfterRender() };
  },
  setSettingsTab: (tab = 'ai') => {
    settingsPage.setTab(tab);
    return snapshotAfterRender();
  },
  saveSettings: async () => {
    const result = await settingsPage.runSaveConfig();
    return { result, state: snapshotAfterRender() };
  },
  testSettingsConnection: async () => {
    const result = await settingsPage.runTestConnection();
    return { result, state: snapshotAfterRender() };
  },
  hydrateConfig: async () => {
    const result = await configStore.hydrate();
    return { result, state: snapshotAfterRender() };
  },
  startScan: (path = null) => triggerRealScan(path),
  stopScan: () => triggerStopScan(),
  switchDrive: (idx = -1) => switchRealDrive(idx),
  getScanEvents: () => eventLog.slice(),
  getScanProgressStats: () => ({
    count: progressTelemetry.count,
    mftCount: progressTelemetry.mftCount,
    maxMftDone: progressTelemetry.maxMftDone,
    maxMftTotal: progressTelemetry.maxMftTotal,
    sources: progressTelemetry.sources.slice(),
    phases: progressTelemetry.phases.slice(),
    samples: progressTelemetry.samples.slice(),
  }),
  clearScanEvents: () => {
    eventLog.length = 0;
    resetProgressTelemetry();
  },
  getWindowApiLog: () => windowApiLog.slice(),
  clearWindowApiLog: () => {
    windowApiLog.length = 0;
  },
  windowAction: async (act) => {
    if (!winApi) return { ok: false, error: 'no window api' };
    if (act === 'minimize') {
      await winApi.minimize();
      return { ok: true };
    }
    if (act === 'toggleMaximize') {
      await winApi.toggleMaximize();
      await syncMaximizedIcon();
      return { ok: true, maximized: await winApi.isMaximized() };
    }
    if (act === 'isMaximized') {
      return { ok: true, maximized: await winApi.isMaximized() };
    }
    if (act === 'close') {
      await winApi.close();
      return { ok: true };
    }
    return { ok: false, error: `unknown action: ${act}` };
  },
  getState: snapshot,
};
