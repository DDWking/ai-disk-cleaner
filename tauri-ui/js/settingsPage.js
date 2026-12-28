// 设置页与关于页（陶瓷暖白大面板 + 弹簧展开/收起 + 原生 HTML <input> 覆盖层 + 统一配置源同步）：
// - 不含主题色切换行与语言切换行（唯一暖白陶瓷视觉 + 纯中文界面，零占位假行）；
// - 不参与启动动画，启动期（splash / morph）拒绝打开，绝不破坏 splash 状态；
// - 原生 <input>（模型=text、API Key=password、API 地址=text）与现有快速配置栏同源定位、clip-path 裁切与失焦隐藏机制。

import {
  E,
  Icon,
  clamp01,
  clearShadow,
  fillRR,
  lerp,
  mix,
  mixRgba,
  rgba,
  setShadow,
  strokeRR,
  text,
  textW,
} from './demo/kit.js';
import { makeProjector, paintRing } from './demo/ring.js';
import {
  AI_PROVIDER_LIST,
  formatConfiguredModelBadge,
  getProviderPreset,
  normalizeProviderId,
  resolveEffectiveBaseUrl,
} from './aiConfigStore.js';

const LOGICAL_W = 1280;
const LOGICAL_H = 800;

const INK = '#181817';
const INK2 = '#5b574f';
const INK3 = '#8d887e';
const SURFACE = '#fffef9';
const CARD_BG = '#fffdf9';
const STONE = '#f3f0e8';
const HAIR = 'rgba(24,24,23,0.14)';
const HAIR2 = 'rgba(24,24,23,0.08)';
const ACCENT = '#f25408';
const OK_GREEN = '#2f7d63';
const WARN_AMBER = '#a5630a';
const ERR_RUST = '#c2400a';

const MAX_SUBSTEP = 0.008;

/** 设置页在 1280×800 逻辑舞台内的固定几何定义（随 viewScale 等比缩放，720×450 最小尺寸下仍留足 26px 标题栏安全边距）。 */
export const SETTINGS_LAYOUT = Object.freeze({
  sheet: Object.freeze({ x: 140, y: 74, w: 1000, h: 662, r: 22 }),
  headerH: 74,
  backBtn: Object.freeze({ x: 168, y: 93, w: 140, h: 36, r: 18 }),
  tabBar: Object.freeze({ x: 516, y: 91, w: 248, h: 40, r: 20 }),
  tabAi: Object.freeze({ x: 520, y: 95, w: 120, h: 32, r: 16 }),
  tabAbout: Object.freeze({ x: 640, y: 95, w: 120, h: 32, r: 16 }),
  closeBtn: Object.freeze({ x: 1084, y: 95, w: 32, h: 32, r: 16 }),
  formCard: Object.freeze({ x: 184, y: 214, w: 912, h: 422, r: 16 }),
  providers: Object.freeze({
    deepseek: Object.freeze({ x: 216, y: 264, w: 118, h: 36, r: 18 }),
    gemini: Object.freeze({ x: 344, y: 264, w: 106, h: 36, r: 18 }),
    custom: Object.freeze({ x: 460, y: 264, w: 104, h: 36, r: 18 }),
  }),
  modelInput: Object.freeze({ x: 216, y: 344, w: 848, h: 42, r: 11 }),
  keyInput: Object.freeze({ x: 216, y: 430, w: 848, h: 42, r: 11 }),
  clearKeyBtn: Object.freeze({ x: 992, y: 402, w: 72, h: 24, r: 12 }),
  urlInput: Object.freeze({ x: 216, y: 516, w: 848, h: 42, r: 11 }),
  privacyBox: Object.freeze({ x: 216, y: 578, w: 848, h: 40, r: 10 }),
  testBtn: Object.freeze({ x: 820, y: 660, w: 124, h: 42, r: 12 }),
  saveBtn: Object.freeze({ x: 958, y: 660, w: 138, h: 42, r: 12 }),
});

function makeSpring(x = 0) {
  return { x, v: 0 };
}

function stepSpring(s, target, dt, stiffness = 300, damping = 24, returnZeta = 0.94) {
  if (dt <= 0) return s.x;
  const effStiff = target === 0 ? stiffness * 1.24 : stiffness;
  const effDamp = target === 0 ? Math.max(damping, 2 * returnZeta * Math.sqrt(effStiff)) : damping;
  let rem = Math.min(dt, 0.05);
  while (rem > 1e-6) {
    const h = rem > MAX_SUBSTEP ? MAX_SUBSTEP : rem;
    rem -= h;
    const acc = (target - s.x) * effStiff - s.v * effDamp;
    s.v += acc * h;
    s.x += s.v * h;
  }
  if (Math.abs(target - s.x) < 0.0018 && Math.abs(s.v) < 0.02) {
    s.x = target;
    s.v = 0;
  }
  return s.x;
}

function inRect(x, y, r, pad = 0) {
  return Boolean(r) && x >= r.x - pad && x <= r.x + r.w + pad && y >= r.y - pad && y <= r.y + r.h + pad;
}

function drawBackArrow(ctx, x, y, s, color) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.6;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  ctx.moveTo(x + s * 0.28, y);
  ctx.lineTo(x - s * 0.28, y);
  ctx.moveTo(x - s * 0.02, y - s * 0.26);
  ctx.lineTo(x - s * 0.28, y);
  ctx.lineTo(x - s * 0.02, y + s * 0.26);
  ctx.stroke();
  ctx.restore();
}

function drawCloseX(ctx, x, y, s, color) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.65;
  ctx.lineCap = 'round';
  const d = s * 0.26;
  ctx.beginPath();
  ctx.moveTo(x - d, y - d);
  ctx.lineTo(x + d, y + d);
  ctx.moveTo(x + d, y - d);
  ctx.lineTo(x - d, y + d);
  ctx.stroke();
  ctx.restore();
}

function drawBolt(ctx, x, y, s, color) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.6;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  ctx.moveTo(x + s * 0.06, y - s * 0.34);
  ctx.lineTo(x - s * 0.22, y + s * 0.04);
  ctx.lineTo(x + s * 0.02, y + s * 0.04);
  ctx.lineTo(x - s * 0.08, y + s * 0.34);
  ctx.lineTo(x + s * 0.24, y - s * 0.05);
  ctx.lineTo(x, y - s * 0.05);
  ctx.closePath();
  ctx.stroke();
  ctx.restore();
}

function drawShieldCheck(ctx, x, y, s, color) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.55;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  ctx.moveTo(x, y - s * 0.36);
  ctx.lineTo(x + s * 0.3, y - s * 0.22);
  ctx.lineTo(x + s * 0.27, y + s * 0.06);
  ctx.quadraticCurveTo(x + s * 0.22, y + s * 0.28, x, y + s * 0.37);
  ctx.quadraticCurveTo(x - s * 0.22, y + s * 0.28, x - s * 0.27, y + s * 0.06);
  ctx.lineTo(x - s * 0.3, y - s * 0.22);
  ctx.closePath();
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(x - s * 0.13, y + s * 0.01);
  ctx.lineTo(x - s * 0.03, y + s * 0.11);
  ctx.lineTo(x + s * 0.15, y - s * 0.09);
  ctx.stroke();
  ctx.restore();
}

function drawWarnCircle(ctx, x, y, s, color) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = 1.55;
  ctx.lineCap = 'round';
  ctx.beginPath();
  ctx.arc(x, y, s * 0.38, 0, Math.PI * 2);
  ctx.stroke();
  ctx.beginPath();
  ctx.moveTo(x, y - s * 0.16);
  ctx.lineTo(x, y + s * 0.04);
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(x, y + s * 0.17, 1.15, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function truncateLine(ctx, str, maxW, size, weight = 500) {
  const s = String(str || '');
  if (textW(ctx, s, size, weight) <= maxW) return s;
  let lo = 0;
  let hi = s.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (textW(ctx, `${s.slice(0, mid)}…`, size, weight) <= maxW) lo = mid;
    else hi = mid - 1;
  }
  return `${s.slice(0, Math.max(1, lo))}…`;
}

export function createSettingsPageController({
  configStore,
  overlayEl,
  clipEl,
  modelInput,
  keyInput,
  urlInput,
  onRequestRender,
  canOpen,
}) {
  const openSpring = makeSpring(0);
  const tabSlideSpring = makeSpring(0); // 0 = 'ai', 1 = 'about'

  const hoverKeys = [
    'back',
    'close',
    'tab_ai',
    'tab_about',
    'prov_deepseek',
    'prov_gemini',
    'prov_custom',
    'clearKey',
    'test',
    'save',
  ];
  const hoverSprings = new Map(hoverKeys.map((k) => [k, makeSpring(0)]));

  let isOpen = false;
  let activeTab = 'ai'; // 'ai' | 'about'
  let hoveredKey = null;
  let busyTest = false;
  let busySave = false;
  let feedback = { kind: 'idle', message: '' }; // 'idle' | 'testing' | 'ok' | 'error'
  let customUrlMemory = '';
  let composing = { model: false, key: false, url: false };

  const draft = {
    provider: 'deepseek',
    model: 'deepseek-chat',
    baseUrl: 'https://api.deepseek.com/v1',
    keyText: '',
    hasSavedKey: false,
    savedKeyLen: 0,
    keyCleared: false,
  };

  let lastOverlaySnapshot = {
    visible: false,
    clipPath: 'none',
    opacity: 0,
    modelRect: null,
    keyRect: null,
    urlRect: null,
    urlReadOnly: true,
  };

  function render() {
    if (typeof onRequestRender === 'function') onRequestRender();
  }

  function syncDraftFromStore(canonical = configStore.getState()) {
    draft.provider = normalizeProviderId(canonical.provider);
    draft.model = String(canonical.model || '');
    draft.baseUrl = resolveEffectiveBaseUrl(draft.provider, canonical.baseUrl);
    if (draft.provider === 'custom' && draft.baseUrl) {
      customUrlMemory = draft.baseUrl;
    }
    draft.keyText = '';
    draft.hasSavedKey = Boolean(canonical.hasApiKey);
    draft.savedKeyLen = Math.max(0, Number(canonical.apiKeyLen || 0));
    draft.keyCleared = false;
    syncInputsFromDraft();
  }

  function syncInputsFromDraft() {
    if (modelInput && !composing.model && modelInput.value !== draft.model) {
      modelInput.value = draft.model;
    }
    if (keyInput && !composing.key && keyInput.value !== draft.keyText) {
      keyInput.value = draft.keyText;
    }
    if (urlInput && !composing.url && urlInput.value !== draft.baseUrl) {
      urlInput.value = draft.baseUrl;
    }
    if (keyInput) {
      keyInput.placeholder =
        draft.hasSavedKey && !draft.keyCleared
          ? `已保存密钥（${draft.savedKeyLen || '若干'} 位），留空沿用；输入新值覆盖`
          : '粘贴或输入 API Key（仅存本机）';
    }
    if (urlInput) {
      const isCustom = draft.provider === 'custom';
      urlInput.readOnly = !isCustom;
      urlInput.dataset.readonly = isCustom ? '0' : '1';
      urlInput.placeholder = isCustom ? 'https://api.example.com/v1' : '';
    }
  }

  function blurAllInputs() {
    for (const el of [modelInput, keyInput, urlInput]) {
      if (el && document.activeElement === el) el.blur();
    }
  }

  function selectProvider(nextProv) {
    const prov = normalizeProviderId(nextProv);
    if (draft.provider === prov) return;
    const prevPreset = getProviderPreset(draft.provider);
    const nextPreset = getProviderPreset(prov);
    if (draft.provider === 'custom' && draft.baseUrl.trim()) {
      customUrlMemory = draft.baseUrl.trim();
    }
    draft.provider = prov;
    if (prov === 'custom') {
      draft.baseUrl = customUrlMemory || '';
    } else {
      draft.baseUrl = nextPreset.defaultBaseUrl;
    }
    const curModel = draft.model.trim();
    if (!curModel || (prevPreset.defaultModel && curModel === prevPreset.defaultModel)) {
      draft.model = nextPreset.defaultModel;
    }
    const canonical = configStore.getState();
    draft.hasSavedKey = Boolean(canonical.hasApiKey && canonical.provider === prov);
    draft.savedKeyLen = draft.hasSavedKey ? canonical.apiKeyLen : 0;
    draft.keyCleared = false;
    feedback = { kind: 'idle', message: '' };
    syncInputsFromDraft();
    render();
  }

  function clearSavedKey() {
    draft.keyText = '';
    draft.keyCleared = true;
    draft.hasSavedKey = false;
    draft.savedKeyLen = 0;
    feedback = { kind: 'idle', message: '点击「保存配置」后将清除本机已存密钥' };
    syncInputsFromDraft();
    render();
  }

  async function runTestConnection() {
    if (busyTest) return null;
    busyTest = true;
    feedback = { kind: 'testing', message: '正在向服务商发送最小连通性验证…' };
    render();
    try {
      const res = await configStore.testConnection({
        provider: draft.provider,
        model: draft.model,
        baseUrl: draft.baseUrl,
        apiKey: draft.keyText,
        keepExistingKey: draft.hasSavedKey && !draft.keyCleared,
      });
      feedback = {
        kind: res.ok ? 'ok' : 'error',
        message: res.message || (res.ok ? '连接成功' : '连接测试失败'),
      };
      return res;
    } finally {
      busyTest = false;
      render();
    }
  }

  async function runSaveConfig() {
    if (busySave) return null;
    busySave = true;
    render();
    try {
      const res = await configStore.save(
        {
          provider: draft.provider,
          model: draft.model,
          baseUrl: draft.baseUrl,
          apiKey: draft.keyText,
          keepExistingKey: draft.hasSavedKey && !draft.keyCleared,
        },
        'settings-page',
      );
      if (res.ok) {
        syncDraftFromStore(res.config);
        feedback = {
          kind: 'ok',
          message: res.config.configured
            ? '已保存到本机配置，空间概览与快速配置已同步'
            : '已保存配置（尚未填写 API Key，分析前请补齐密钥）',
        };
      } else {
        feedback = { kind: 'error', message: res.error || '保存配置失败' };
      }
      return res;
    } finally {
      busySave = false;
      render();
    }
  }

  function open(tab = 'ai') {
    if (typeof canOpen === 'function' && !canOpen()) return false;
    activeTab = tab === 'about' ? 'about' : 'ai';
    tabSlideSpring.x = activeTab === 'about' ? 1 : 0;
    tabSlideSpring.v = 0;
    if (!isOpen) {
      syncDraftFromStore(configStore.getState());
      feedback = { kind: 'idle', message: '' };
    }
    isOpen = true;
    hoveredKey = null;
    render();
    return true;
  }

  function close() {
    if (!isOpen) return false;
    blurAllInputs();
    isOpen = false;
    hoveredKey = null;
    render();
    return true;
  }

  function setTab(tab) {
    const next = tab === 'about' ? 'about' : 'ai';
    if (activeTab === next) return;
    if (next !== 'ai') blurAllInputs();
    activeTab = next;
    render();
  }

  function bindInput(el, field) {
    if (!el) return;
    el.addEventListener('compositionstart', () => {
      composing[field] = true;
    });
    el.addEventListener('compositionend', () => {
      composing[field] = false;
      applyInputValue(field, el.value);
    });
    el.addEventListener('input', () => {
      applyInputValue(field, el.value);
    });
    el.addEventListener('pointerdown', (ev) => {
      ev.stopPropagation();
    });
    el.addEventListener('keydown', (ev) => {
      ev.stopPropagation();
      if (ev.isComposing || ev.keyCode === 229) return;
      if (ev.key === 'Escape') {
        ev.preventDefault();
        close();
        return;
      }
      if (ev.key === 'Tab') {
        ev.preventDefault();
        const order = draft.provider === 'custom' ? [modelInput, keyInput, urlInput] : [modelInput, keyInput];
        const valid = order.filter(Boolean);
        const idx = valid.indexOf(el);
        if (idx >= 0 && valid.length > 0) {
          const nextIdx = (idx + (ev.shiftKey ? -1 : 1) + valid.length) % valid.length;
          valid[nextIdx].focus({ preventScroll: true });
        }
      }
    });
  }

  function applyInputValue(field, value) {
    const v = String(value ?? '');
    if (field === 'model') {
      draft.model = v;
    } else if (field === 'key') {
      draft.keyText = v;
      if (v.length > 0) draft.keyCleared = false;
    } else if (field === 'url') {
      if (draft.provider !== 'custom') return;
      draft.baseUrl = v;
      customUrlMemory = v;
    }
    if (feedback.kind !== 'idle' && !busyTest && !busySave) {
      feedback = { kind: 'idle', message: '' };
    }
    render();
  }

  bindInput(modelInput, 'model');
  bindInput(keyInput, 'key');
  bindInput(urlInput, 'url');

  // 订阅统一配置源：从快速配置栏或后端事件保存后，设置页立刻同步，杜绝状态分叉
  configStore.subscribe((canonical, source) => {
    if (source !== 'settings-page') {
      syncDraftFromStore(canonical);
      render();
    }
  });

  function sheetTransform() {
    const p = clamp01(openSpring.x);
    const ov = Math.max(0, openSpring.x);
    const sh = SETTINGS_LAYOUT.sheet;
    const cx = sh.x + sh.w / 2;
    const cy = sh.y + sh.h / 2;
    const sc = lerp(0.955, 1.0, ov);
    const dy = lerp(18, 0, ov);
    return { p, ov, cx, cy, sc, dy };
  }

  function toAnimatedRect(r, tf) {
    return {
      x: tf.cx + (r.x - tf.cx) * tf.sc,
      y: tf.cy + (r.y - tf.cy) * tf.sc + tf.dy,
      w: r.w * tf.sc,
      h: r.h * tf.sc,
    };
  }

  function update(dtReal) {
    const dt = Math.min(Math.max(Number(dtReal) || 0, 0), 0.05);
    stepSpring(openSpring, isOpen ? 1 : 0, dt, 300, 24, 0.95);
    stepSpring(tabSlideSpring, activeTab === 'about' ? 1 : 0, dt, 340, 26, 0.94);
    for (const [k, sp] of hoverSprings.entries()) {
      stepSpring(sp, isOpen && hoveredKey === k ? 1 : 0, dt, 320, 22, 0.92);
    }
  }

  function hitTest(x, y) {
    if (!isOpen && openSpring.x <= 0.15) return null;
    const L = SETTINGS_LAYOUT;
    if (inRect(x, y, L.backBtn, 3)) return 'back';
    if (inRect(x, y, L.closeBtn, 4)) return 'close';
    if (inRect(x, y, L.tabAi, 2)) return 'tab_ai';
    if (inRect(x, y, L.tabAbout, 2)) return 'tab_about';
    if (activeTab === 'ai') {
      if (inRect(x, y, L.providers.deepseek, 2)) return 'prov_deepseek';
      if (inRect(x, y, L.providers.gemini, 2)) return 'prov_gemini';
      if (inRect(x, y, L.providers.custom, 2)) return 'prov_custom';
      if (draft.hasSavedKey && !draft.keyCleared && inRect(x, y, L.clearKeyBtn, 4)) return 'clearKey';
      if (inRect(x, y, L.testBtn, 2)) return 'test';
      if (inRect(x, y, L.saveBtn, 2)) return 'save';
      if (inRect(x, y, L.modelInput, 0)) return 'input_model';
      if (inRect(x, y, L.keyInput, 0)) return 'input_key';
      if (inRect(x, y, L.urlInput, 0)) return 'input_url';
    }
    if (inRect(x, y, L.sheet, 0)) return 'sheet';
    return 'backdrop';
  }

  function setPointer(x, y, inside) {
    if (!isOpen) {
      hoveredKey = null;
      return;
    }
    if (!inside) {
      hoveredKey = null;
      return;
    }
    const h = hitTest(x, y);
    hoveredKey = h && hoverSprings.has(h) ? h : null;
  }

  function cursorAt(x, y) {
    const h = hitTest(x, y);
    if (!h || h === 'sheet' || h === 'backdrop') return 'default';
    if (h === 'input_model' || h === 'input_key') return 'text';
    if (h === 'input_url') return draft.provider === 'custom' ? 'text' : 'default';
    if (h === 'test' && busyTest) return 'default';
    if (h === 'save' && busySave) return 'default';
    return 'pointer';
  }

  function handleClick(x, y) {
    if (!isOpen) return false;
    const h = hitTest(x, y);
    if (h === 'back' || h === 'close' || h === 'backdrop') {
      close();
      return true;
    }
    if (h === 'tab_ai') {
      setTab('ai');
      return true;
    }
    if (h === 'tab_about') {
      setTab('about');
      return true;
    }
    if (h === 'prov_deepseek') {
      selectProvider('deepseek');
      return true;
    }
    if (h === 'prov_gemini') {
      selectProvider('gemini');
      return true;
    }
    if (h === 'prov_custom') {
      selectProvider('custom');
      return true;
    }
    if (h === 'clearKey') {
      clearSavedKey();
      return true;
    }
    if (h === 'test') {
      runTestConnection();
      return true;
    }
    if (h === 'save') {
      runSaveConfig();
      return true;
    }
    if (h === 'input_model' && modelInput) {
      modelInput.focus({ preventScroll: true });
      return true;
    }
    if (h === 'input_key' && keyInput) {
      keyInput.focus({ preventScroll: true });
      return true;
    }
    if (h === 'input_url' && urlInput && draft.provider === 'custom') {
      urlInput.focus({ preventScroll: true });
      return true;
    }
    return true; // 拦截穿透底层画布
  }

  function handleKeyDown(ev) {
    if (!isOpen) return false;
    if (ev.isComposing) return true;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      close();
      return true;
    }
    return false;
  }

  function placeInput(el, logicalRect, tf, scale, alpha, editable, readOnly = false) {
    if (!el) return null;
    const ar = toAnimatedRect(logicalRect, tf);
    const x = ar.x * scale;
    const y = ar.y * scale;
    const w = ar.w * scale;
    const h = ar.h * scale;
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
    el.style.width = `${w}px`;
    el.style.height = `${h}px`;
    el.style.borderRadius = `${Math.max(5, (logicalRect.r || 11) * tf.sc * scale)}px`;
    el.style.fontSize = `${Math.max(9.5, 13.5 * tf.sc * scale)}px`;
    el.style.padding = `0 ${Math.max(7, 13 * tf.sc * scale)}px`;
    el.style.opacity = String(alpha);
    el.style.visibility = alpha > 0.005 ? 'visible' : 'hidden';
    const active = editable && !readOnly && alpha > 0.92;
    el.style.pointerEvents = editable && alpha > 0.92 ? 'auto' : 'none';
    el.readOnly = !editable || readOnly;
    el.dataset.readonly = readOnly ? '1' : '0';
    el.tabIndex = active ? 0 : -1;
    return { x, y, w, h };
  }

  function syncOverlay(metrics) {
    if (!overlayEl || !clipEl || !modelInput || !keyInput || !urlInput) return;
    const tf = sheetTransform();
    const showInputs = tf.p > 0.005 && activeTab === 'ai';
    if (!showInputs) {
      blurAllInputs();
      overlayEl.hidden = true;
      for (const el of [modelInput, keyInput, urlInput]) {
        el.style.pointerEvents = 'none';
        el.tabIndex = -1;
      }
      lastOverlaySnapshot = {
        visible: false,
        clipPath: 'none',
        opacity: 0,
        modelRect: null,
        keyRect: null,
        urlRect: null,
        urlReadOnly: draft.provider !== 'custom',
      };
      return;
    }

    syncInputsFromDraft();

    const editable = isOpen && tf.p > 0.92;
    if (!editable) blurAllInputs();

    const scale = metrics && metrics.viewScale > 0 ? metrics.viewScale : 1;
    const sheetAnim = toAnimatedRect(SETTINGS_LAYOUT.sheet, tf);
    const topPct = Math.max(0, (sheetAnim.y / LOGICAL_H) * 100).toFixed(3);
    const leftPct = Math.max(0, (sheetAnim.x / LOGICAL_W) * 100).toFixed(3);
    const rightPct = Math.max(0, ((LOGICAL_W - (sheetAnim.x + sheetAnim.w)) / LOGICAL_W) * 100).toFixed(3);
    const bottomPct = Math.max(0, ((LOGICAL_H - (sheetAnim.y + sheetAnim.h)) / LOGICAL_H) * 100).toFixed(3);
    const radPx = Math.max(8, SETTINGS_LAYOUT.sheet.r * tf.sc * scale).toFixed(1);
    const clipPath = `inset(${topPct}% ${rightPct}% ${bottomPct}% ${leftPct}% round ${radPx}px)`;

    overlayEl.hidden = false;
    clipEl.style.clipPath = clipPath;

    const alpha = clamp01(E.outCubic(tf.p));
    const urlReadOnly = draft.provider !== 'custom';
    const modelRect = placeInput(modelInput, SETTINGS_LAYOUT.modelInput, tf, scale, alpha, editable, false);
    const keyRect = placeInput(keyInput, SETTINGS_LAYOUT.keyInput, tf, scale, alpha, editable, false);
    const urlRect = placeInput(urlInput, SETTINGS_LAYOUT.urlInput, tf, scale, alpha, editable, urlReadOnly);

    lastOverlaySnapshot = {
      visible: true,
      clipPath,
      opacity: Number(alpha.toFixed(3)),
      modelRect,
      keyRect,
      urlRect,
      urlReadOnly,
    };
  }

  function paintAiTab(ctx) {
    const L = SETTINGS_LAYOUT;
    const canonical = configStore.getState();
    const badge = formatConfiguredModelBadge(canonical, 34);

    // 标题行 + 配置状态徽章
    Icon.sparkle(ctx, 196, 186, 18, ACCENT);
    text(ctx, 'AI 模型与接口配置', 214, 186, { size: 19, weight: 700, color: INK, baseline: 'middle' });

    const statusLabel = badge ? `已配置 · ${badge}` : '尚未配置';
    const statusW = Math.ceil(textW(ctx, statusLabel, 12, 600) + 28);
    const statusX = 1096 - statusW;
    const statusY = 172;
    fillRR(ctx, statusX, statusY, statusW, 28, 14, badge ? 'rgba(47,125,99,0.11)' : STONE);
    strokeRR(
      ctx,
      statusX + 0.5,
      statusY + 0.5,
      statusW - 1,
      27,
      14,
      badge ? 'rgba(47,125,99,0.34)' : HAIR,
      1,
    );
    ctx.beginPath();
    ctx.arc(statusX + 13, statusY + 14, 3.6, 0, Math.PI * 2);
    ctx.fillStyle = badge ? OK_GREEN : INK3;
    ctx.fill();
    text(ctx, statusLabel, statusX + 22, statusY + 14.5, {
      size: 12,
      weight: 600,
      color: badge ? OK_GREEN : INK2,
      baseline: 'middle',
    });

    // 主表单卡片
    const fc = L.formCard;
    setShadow(ctx, 'rgba(46,34,16,0.06)', 16, 4);
    fillRR(ctx, fc.x, fc.y, fc.w, fc.h, fc.r, CARD_BG);
    clearShadow(ctx);
    strokeRR(ctx, fc.x + 0.5, fc.y + 0.5, fc.w - 1, fc.h - 1, fc.r, HAIR2, 1);

    // 1) 服务商胶囊
    text(ctx, '服务商', 216, 246, { size: 13, weight: 600, color: INK2, baseline: 'middle' });
    text(ctx, 'DeepSeek 与 Gemini 自动填入官方 OpenAI 兼容端点', 1064, 246, {
      size: 12,
      color: INK3,
      align: 'right',
      baseline: 'middle',
    });

    for (const prov of AI_PROVIDER_LIST) {
      const r = L.providers[prov.id];
      const selected = draft.provider === prov.id;
      const hp = clamp01(hoverSprings.get(`prov_${prov.id}`)?.x || 0);
      const ov = Math.max(0, hoverSprings.get(`prov_${prov.id}`)?.x || 0);
      ctx.save();
      if (hp > 0.002) {
        const cx = r.x + r.w / 2;
        const cy = r.y + r.h / 2;
        const sc = 1 + 0.024 * ov;
        ctx.translate(cx, cy - 1.2 * ov);
        ctx.scale(sc, sc);
        ctx.translate(-cx, -cy);
      }
      if (selected) {
        setShadow(ctx, rgba(INK, 0.14 + 0.08 * hp), 10 + 4 * hp, 3);
        fillRR(ctx, r.x, r.y, r.w, r.h, r.r, hp > 0.002 ? mix(INK, '#2f2c27', 0.45 * hp) : INK);
        clearShadow(ctx);
        if (hp > 0.002) {
          strokeRR(ctx, r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, r.r, rgba(ACCENT, 0.45 * hp), 1);
        }
        text(ctx, prov.label, r.x + r.w / 2, r.y + r.h / 2 + 0.5, {
          size: 13.5,
          weight: 600,
          color: '#fffdf9',
          align: 'center',
          baseline: 'middle',
        });
      } else {
        if (hp > 0.002) setShadow(ctx, `rgba(46,34,16,${(0.09 * hp).toFixed(3)})`, 10 * hp, 3 * hp);
        fillRR(ctx, r.x, r.y, r.w, r.h, r.r, hp > 0.002 ? mix(SURFACE, '#fff8f2', 0.5 * hp) : SURFACE);
        clearShadow(ctx);
        strokeRR(
          ctx,
          r.x + 0.5,
          r.y + 0.5,
          r.w - 1,
          r.h - 1,
          r.r,
          hp > 0.002 ? mixRgba('#181817', ACCENT, 0.8 * hp, lerp(0.14, 0.58, hp)) : HAIR,
          1,
        );
        text(ctx, prov.label, r.x + r.w / 2, r.y + r.h / 2 + 0.5, {
          size: 13.5,
          weight: 600,
          color: hp > 0.002 ? mix(INK2, INK, hp) : INK2,
          align: 'center',
          baseline: 'middle',
        });
      }
      ctx.restore();
    }

    // 2) 模型名称标签（实际输入框由原生 HTML <input id="settings-model-input"> 覆合）
    text(ctx, '模型名称', 216, 328, { size: 13, weight: 600, color: INK2, baseline: 'middle' });
    text(ctx, '保存后将显示在分析气泡中并供 AI 识别调用', 1064, 328, {
      size: 12,
      color: INK3,
      align: 'right',
      baseline: 'middle',
    });
    fillRR(ctx, L.modelInput.x, L.modelInput.y, L.modelInput.w, L.modelInput.h, L.modelInput.r, SURFACE);
    strokeRR(ctx, L.modelInput.x + 0.5, L.modelInput.y + 0.5, L.modelInput.w - 1, L.modelInput.h - 1, L.modelInput.r, HAIR, 1);

    // 3) API Key 标签 + 清除密钥入口
    text(ctx, 'API Key', 216, 414, { size: 13, weight: 600, color: INK2, baseline: 'middle' });
    if (draft.hasSavedKey && !draft.keyCleared) {
      text(ctx, `已保存（${draft.savedKeyLen || '若干'} 位，留空沿用）`, 982, 414, {
        size: 12,
        weight: 600,
        color: OK_GREEN,
        align: 'right',
        baseline: 'middle',
      });
      const ck = L.clearKeyBtn;
      const ckh = clamp01(hoverSprings.get('clearKey')?.x || 0);
      fillRR(ctx, ck.x, ck.y, ck.w, ck.h, ck.r, rgba(ERR_RUST, 0.06 + 0.1 * ckh));
      strokeRR(ctx, ck.x + 0.5, ck.y + 0.5, ck.w - 1, ck.h - 1, ck.r, rgba(ERR_RUST, 0.25 + 0.35 * ckh), 1);
      text(ctx, '清除密钥', ck.x + ck.w / 2, ck.y + ck.h / 2 + 0.5, {
        size: 11.5,
        weight: 600,
        color: ERR_RUST,
        align: 'center',
        baseline: 'middle',
      });
    } else if (draft.keyCleared) {
      text(ctx, '保存后将移除本机已存密钥', 1064, 414, {
        size: 12,
        weight: 600,
        color: WARN_AMBER,
        align: 'right',
        baseline: 'middle',
      });
    } else {
      text(ctx, '界面始终掩码显示 · 仅存本机配置文件', 1064, 414, {
        size: 12,
        color: INK3,
        align: 'right',
        baseline: 'middle',
      });
    }
    fillRR(ctx, L.keyInput.x, L.keyInput.y, L.keyInput.w, L.keyInput.h, L.keyInput.r, SURFACE);
    strokeRR(ctx, L.keyInput.x + 0.5, L.keyInput.y + 0.5, L.keyInput.w - 1, L.keyInput.h - 1, L.keyInput.r, HAIR, 1);

    // 4) API 地址标签
    const isCustom = draft.provider === 'custom';
    text(ctx, 'API 地址', 216, 500, { size: 13, weight: 600, color: INK2, baseline: 'middle' });
    text(
      ctx,
      isCustom
        ? '自定义 OpenAI 兼容地址，自动拼接 /chat/completions'
        : '预设服务商默认地址（自动拼接 /chat/completions）',
      1064,
      500,
      { size: 12, color: INK3, align: 'right', baseline: 'middle' },
    );
    fillRR(
      ctx,
      L.urlInput.x,
      L.urlInput.y,
      L.urlInput.w,
      L.urlInput.h,
      L.urlInput.r,
      isCustom ? SURFACE : '#f5f2ea',
    );
    strokeRR(ctx, L.urlInput.x + 0.5, L.urlInput.y + 0.5, L.urlInput.w - 1, L.urlInput.h - 1, L.urlInput.r, HAIR, 1);

    // 5) 隐私说明行
    const pb = L.privacyBox;
    fillRR(ctx, pb.x, pb.y, pb.w, pb.h, pb.r, 'rgba(47,125,99,0.065)');
    strokeRR(ctx, pb.x + 0.5, pb.y + 0.5, pb.w - 1, pb.h - 1, pb.r, 'rgba(47,125,99,0.20)', 1);
    Icon.lock(ctx, pb.x + 20, pb.y + pb.h / 2, 15, OK_GREEN, 1.65);
    text(
      ctx,
      '隐私说明：API 密钥只保存在本机应用配置目录，界面永远掩码显示，绝不上传第三方服务器。',
      pb.x + 36,
      pb.y + pb.h / 2 + 0.5,
      { size: 12.5, weight: 500, color: '#275c4a', baseline: 'middle' },
    );

    // 6) 底部反馈状态 + 测试连接 / 保存按钮
    const fbY = 681;
    const fbMaxW = 602;
    if (feedback.kind === 'ok') {
      Icon.check(ctx, 194, fbY, 15, OK_GREEN, 2.0);
      text(ctx, truncateLine(ctx, feedback.message, fbMaxW, 13, 600), 210, fbY + 0.5, {
        size: 13,
        weight: 600,
        color: OK_GREEN,
        baseline: 'middle',
      });
    } else if (feedback.kind === 'error') {
      drawWarnCircle(ctx, 194, fbY, 17, ERR_RUST);
      text(ctx, truncateLine(ctx, feedback.message, fbMaxW, 13, 600), 210, fbY + 0.5, {
        size: 13,
        weight: 600,
        color: ERR_RUST,
        baseline: 'middle',
      });
    } else if (feedback.kind === 'testing') {
      ctx.beginPath();
      ctx.arc(194, fbY, 4.2, 0, Math.PI * 2);
      ctx.fillStyle = ACCENT;
      ctx.fill();
      text(ctx, feedback.message, 208, fbY + 0.5, {
        size: 13,
        weight: 600,
        color: ACCENT,
        baseline: 'middle',
      });
    } else {
      text(ctx, feedback.message || '保存后写入本机配置，空间概览气泡与快速配置栏即时同步。', 186, fbY + 0.5, {
        size: 12.5,
        color: INK3,
        baseline: 'middle',
      });
    }

    // 测试连接按钮
    const tb = L.testBtn;
    const thp = clamp01(hoverSprings.get('test')?.x || 0);
    const tov = Math.max(0, hoverSprings.get('test')?.x || 0);
    ctx.save();
    if (!busyTest && thp > 0.002) {
      const cx = tb.x + tb.w / 2;
      const cy = tb.y + tb.h / 2;
      ctx.translate(cx, cy - 1.3 * tov);
      ctx.scale(1 + 0.022 * tov, 1 + 0.022 * tov);
      ctx.translate(-cx, -cy);
      setShadow(ctx, `rgba(46,34,16,${(0.1 * thp).toFixed(3)})`, 11 * thp, 3.5 * thp);
    }
    fillRR(ctx, tb.x, tb.y, tb.w, tb.h, tb.r, busyTest ? STONE : SURFACE);
    clearShadow(ctx);
    strokeRR(
      ctx,
      tb.x + 0.5,
      tb.y + 0.5,
      tb.w - 1,
      tb.h - 1,
      tb.r,
      !busyTest && thp > 0.002 ? mixRgba('#181817', ACCENT, 0.82 * thp, lerp(0.16, 0.65, thp)) : HAIR,
      1 + 0.25 * thp,
    );
    text(ctx, busyTest ? '测试中…' : '测试连接', tb.x + tb.w / 2, tb.y + tb.h / 2 + 0.5, {
      size: 13.5,
      weight: 600,
      color: busyTest ? INK3 : thp > 0.002 ? mix(INK, ACCENT, 0.28 * thp) : INK,
      align: 'center',
      baseline: 'middle',
    });
    ctx.restore();

    // 保存配置按钮
    const sb = L.saveBtn;
    const shp = clamp01(hoverSprings.get('save')?.x || 0);
    const sov = Math.max(0, hoverSprings.get('save')?.x || 0);
    ctx.save();
    if (!busySave && shp > 0.002) {
      const cx = sb.x + sb.w / 2;
      const cy = sb.y + sb.h / 2;
      ctx.translate(cx, cy - 1.5 * sov);
      ctx.scale(1 + 0.026 * sov, 1 + 0.026 * sov);
      ctx.translate(-cx, -cy);
    }
    setShadow(ctx, rgba(ACCENT, busySave ? 0.14 : 0.28 + 0.18 * shp), 14 + 8 * shp, 5 + 2 * shp);
    fillRR(
      ctx,
      sb.x,
      sb.y,
      sb.w,
      sb.h,
      sb.r,
      busySave ? rgba(ACCENT, 0.65) : mix(ACCENT, '#ff6a1f', 0.16 * shp),
    );
    clearShadow(ctx);
    text(ctx, busySave ? '保存中…' : '保存配置', sb.x + sb.w / 2, sb.y + sb.h / 2 + 0.5, {
      size: 13.5,
      weight: 700,
      color: '#fffdf9',
      align: 'center',
      baseline: 'middle',
    });
    ctx.restore();
  }

  function paintAboutTab(ctx) {
    const info = configStore.getAppInfo();
    const versionText = `v${info.version || '0.1.0'}`;

    // Hero 品牌卡
    const hero = { x: 184, y: 174, w: 912, h: 152, r: 18 };
    setShadow(ctx, 'rgba(46,34,16,0.07)', 18, 5);
    fillRR(ctx, hero.x, hero.y, hero.w, hero.h, hero.r, CARD_BG);
    clearShadow(ctx);
    strokeRR(ctx, hero.x + 0.5, hero.y + 0.5, hero.w - 1, hero.h - 1, hero.r, HAIR2, 1);

    // 品牌圆环矢量徽标
    const P = makeProjector({ cx: 256, cy: 250, s: 0.42, tilt: 0, yaw: 0 });
    paintRing(ctx, P, {
      arcs: [
        { a0: 339.5, a1: 492, r0: 31.6, r1: 84, color: INK, rc: 0 },
        { a0: 498, a1: 659.4, r0: 31.6, r1: 84, color: INK, rc: 0 },
      ],
      blade: {
        ang: 319,
        rIn: 11,
        rOut: 101.3,
        half: 15.5,
        color: ACCENT,
        z: 0,
        thick: 0,
        alpha: 1,
        lean: 0,
        glow: 0.18,
      },
      disc: { r: 25.5, alpha: 1 },
      h: 0,
      shadow: 0,
    });

    const titleX = 328;
    text(ctx, info.name || '大扫货', titleX, 224, { size: 28, weight: 700, color: INK, baseline: 'middle' });
    const titleW = textW(ctx, info.name || '大扫货', 28, 700);
    const verW = Math.ceil(textW(ctx, versionText, 12.5, 700) + 20);
    const verX = titleX + titleW + 14;
    fillRR(ctx, verX, 211, verW, 25, 12.5, '#fdeee3');
    strokeRR(ctx, verX + 0.5, 211.5, verW - 1, 24, 12.5, rgba(ACCENT, 0.32), 1);
    text(ctx, versionText, verX + verW / 2, 224, {
      size: 12.5,
      weight: 700,
      color: ERR_RUST,
      align: 'center',
      baseline: 'middle',
    });

    text(
      ctx,
      '直观可视化 Windows 磁盘空间占用，按需借力 AI 辅助识别可清理项的桌面空间整理工具。',
      titleX,
      262,
      { size: 14, weight: 500, color: INK2, baseline: 'middle' },
    );
    text(ctx, `Windows x64 · Tauri v2 桌面壳 + Rust 原生扫描引擎 · 版本 ${versionText}`, titleX, 294, {
      size: 12,
      color: INK3,
      baseline: 'middle',
    });

    // 三项核心说明卡（扫描方式 / 本机配置隐私 / 清理安全口径）
    const cards = [
      {
        y: 348,
        title: `扫描方式 · ${info.scanMethod || 'MFT 快速扫描'}`,
        badge: '快速索引',
        badgeBg: '#fdeee3',
        badgeFg: ERR_RUST,
        icon: 'bolt',
        iconColor: ACCENT,
        desc: '优先直接读取 NTFS 主文件表（MFT）快速统计卷空间构成；在非 NTFS 卷或受限权限下自动平滑回退为目录遍历。',
      },
      {
        y: 452,
        title: 'AI 配置只存本机',
        badge: '本机隐私',
        badgeBg: 'rgba(47,125,99,0.11)',
        badgeFg: OK_GREEN,
        icon: 'lock',
        iconColor: OK_GREEN,
        desc: '服务商、模型名称与 API 密钥仅保存在本机应用配置目录的 JSON 文件中，界面永远掩码显示，仅在你主动请求时直连目标服务商。',
      },
      {
        y: 556,
        title: '清理默认不预选',
        badge: '安全口径',
        badgeBg: 'rgba(165,99,10,0.11)',
        badgeFg: WARN_AMBER,
        icon: 'shield',
        iconColor: WARN_AMBER,
        desc: '所有清理候选与目录项默认一律保持 0 项预选；AI 分析仅给出参考建议与依据，必须由你亲自勾选并确认后才会执行清理。',
      },
    ];

    for (const c of cards) {
      setShadow(ctx, 'rgba(46,34,16,0.05)', 12, 3);
      fillRR(ctx, 184, c.y, 912, 88, 16, CARD_BG);
      clearShadow(ctx);
      strokeRR(ctx, 184.5, c.y + 0.5, 911, 87, 16, HAIR2, 1);

      // 左侧圆形图标托盘
      ctx.beginPath();
      ctx.arc(224, c.y + 44, 19, 0, Math.PI * 2);
      ctx.fillStyle = c.badgeBg;
      ctx.fill();
      if (c.icon === 'bolt') drawBolt(ctx, 224, c.y + 44, 22, c.iconColor);
      else if (c.icon === 'lock') Icon.lock(ctx, 224, c.y + 44, 17, c.iconColor, 1.7);
      else drawShieldCheck(ctx, 224, c.y + 44, 22, c.iconColor);

      text(ctx, c.title, 258, c.y + 31, { size: 15, weight: 700, color: INK, baseline: 'middle' });
      const tw = textW(ctx, c.title, 15, 700);
      const bw = Math.ceil(textW(ctx, c.badge, 11, 600) + 16);
      fillRR(ctx, 258 + tw + 10, c.y + 21, bw, 20, 10, c.badgeBg);
      text(ctx, c.badge, 258 + tw + 10 + bw / 2, c.y + 31.5, {
        size: 11,
        weight: 600,
        color: c.badgeFg,
        align: 'center',
        baseline: 'middle',
      });

      text(ctx, c.desc, 258, c.y + 60, { size: 12.5, color: INK2, baseline: 'middle' });
    }

    // 底部信息行
    text(ctx, `当前构建版本：${versionText}（与 Cargo.toml 版本号保持一致）`, 188, 684, {
      size: 12,
      color: INK3,
      baseline: 'middle',
    });
    text(ctx, '陶瓷暖白 · 简体中文', 1092, 684, {
      size: 12,
      color: INK3,
      align: 'right',
      baseline: 'middle',
    });
  }

  function paint(ctx, { metrics, applyStageTransform }) {
    const tf = sheetTransform();
    if (tf.p <= 0.003) return;
    const L = SETTINGS_LAYOUT;
    const sh = L.sheet;
    const alpha = clamp01(E.outCubic(tf.p));

    ctx.save();
    // 1) 全视口柔和陶瓷底幕，拉伸任意宽高比均无缝覆盖
    if (metrics && metrics.fullViewportMode) {
      ctx.setTransform(metrics.dpr, 0, 0, metrics.dpr, 0, 0);
      ctx.fillStyle = `rgba(243, 240, 232, ${(0.88 * alpha).toFixed(4)})`;
      ctx.fillRect(0, 0, metrics.canvasW, metrics.canvasH);
      applyStageTransform();
    } else {
      ctx.fillStyle = `rgba(243, 240, 232, ${(0.88 * alpha).toFixed(4)})`;
      ctx.fillRect(0, 0, LOGICAL_W, LOGICAL_H);
    }

    // 2) 弹簧展开陶瓷大面板
    ctx.globalAlpha *= alpha;
    ctx.translate(tf.cx, tf.cy + tf.dy);
    ctx.scale(tf.sc, tf.sc);
    ctx.translate(-tf.cx, -tf.cy);

    setShadow(ctx, 'rgba(46,34,16,0.16)', 34, 12);
    fillRR(ctx, sh.x, sh.y, sh.w, sh.h, sh.r, SURFACE);
    clearShadow(ctx);
    strokeRR(ctx, sh.x + 0.5, sh.y + 0.5, sh.w - 1, sh.h - 1, sh.r, HAIR, 1);

    // 顶栏底部分割线
    ctx.fillStyle = HAIR2;
    ctx.fillRect(sh.x + 24, sh.y + L.headerH, sh.w - 48, 1);

    // 左上：返回空间概览按钮
    const bb = L.backBtn;
    const bhp = clamp01(hoverSprings.get('back')?.x || 0);
    const bov = Math.max(0, hoverSprings.get('back')?.x || 0);
    ctx.save();
    if (bhp > 0.002) {
      const cx = bb.x + bb.w / 2;
      const cy = bb.y + bb.h / 2;
      ctx.translate(cx - 1.5 * bov, cy);
      ctx.scale(1 + 0.02 * bov, 1 + 0.02 * bov);
      ctx.translate(-cx, -cy);
    }
    fillRR(ctx, bb.x, bb.y, bb.w, bb.h, bb.r, bhp > 0.002 ? mix(STONE, '#fff8f2', 0.65 * bhp) : STONE);
    strokeRR(
      ctx,
      bb.x + 0.5,
      bb.y + 0.5,
      bb.w - 1,
      bb.h - 1,
      bb.r,
      bhp > 0.002 ? mixRgba('#181817', ACCENT, 0.78 * bhp, lerp(0.12, 0.48, bhp)) : 'rgba(24,24,23,0.10)',
      1,
    );
    drawBackArrow(ctx, bb.x + 20, bb.y + bb.h / 2, 16, bhp > 0.002 ? mix(INK2, ACCENT, 0.85 * bhp) : INK2);
    text(ctx, '返回空间概览', bb.x + 34, bb.y + bb.h / 2 + 0.5, {
      size: 13,
      weight: 600,
      color: bhp > 0.002 ? mix(INK2, INK, bhp) : INK2,
      baseline: 'middle',
    });
    ctx.restore();

    // 居中：设置分区切换胶囊（AI 配置 / 关于）
    const bar = L.tabBar;
    fillRR(ctx, bar.x, bar.y, bar.w, bar.h, bar.r, STONE);
    strokeRR(ctx, bar.x + 0.5, bar.y + 0.5, bar.w - 1, bar.h - 1, bar.r, 'rgba(24,24,23,0.08)', 1);

    const slideT = clamp01(tabSlideSpring.x);
    const pillX = lerp(L.tabAi.x, L.tabAbout.x, slideT);
    setShadow(ctx, 'rgba(24,24,23,0.16)', 8, 2);
    fillRR(ctx, pillX, L.tabAi.y, L.tabAi.w, L.tabAi.h, L.tabAi.r, INK);
    clearShadow(ctx);

    const tabAiHov = clamp01(hoverSprings.get('tab_ai')?.x || 0);
    const tabAboutHov = clamp01(hoverSprings.get('tab_about')?.x || 0);
    text(ctx, 'AI 配置', L.tabAi.x + L.tabAi.w / 2, L.tabAi.y + L.tabAi.h / 2 + 0.5, {
      size: 13.5,
      weight: activeTab === 'ai' ? 700 : 600,
      color: mix('#fffdf9', tabAiHov > 0.01 ? INK : INK2, slideT),
      align: 'center',
      baseline: 'middle',
    });
    text(ctx, '关于', L.tabAbout.x + L.tabAbout.w / 2, L.tabAbout.y + L.tabAbout.h / 2 + 0.5, {
      size: 13.5,
      weight: activeTab === 'about' ? 700 : 600,
      color: mix(tabAboutHov > 0.01 ? INK : INK2, '#fffdf9', slideT),
      align: 'center',
      baseline: 'middle',
    });

    // 右上：关闭 × 钮
    const cb = L.closeBtn;
    const chp = clamp01(hoverSprings.get('close')?.x || 0);
    const cov = Math.max(0, hoverSprings.get('close')?.x || 0);
    const ccx = cb.x + cb.w / 2;
    const ccy = cb.y + cb.h / 2;
    ctx.save();
    if (chp > 0.002) {
      fillRR(ctx, cb.x, cb.y, cb.w, cb.h, cb.r, `rgba(24,24,23,${(0.065 * chp).toFixed(3)})`);
      strokeRR(ctx, cb.x + 0.5, cb.y + 0.5, cb.w - 1, cb.h - 1, cb.r, rgba(ACCENT, 0.34 * chp), 1);
    }
    ctx.translate(ccx, ccy);
    ctx.rotate((Math.PI / 2) * E.outCubic(chp));
    ctx.scale(1 + 0.06 * cov, 1 + 0.06 * cov);
    drawCloseX(ctx, 0, 0, 17, chp > 0.002 ? mix(INK3, ERR_RUST, chp) : INK3);
    ctx.restore();

    // 主内容区
    if (activeTab === 'about') {
      paintAboutTab(ctx);
    } else {
      paintAiTab(ctx);
    }

    ctx.restore();
  }

  function getSnapshot(metrics) {
    const sc = metrics && metrics.viewScale > 0 ? metrics.viewScale : 1;
    const sx = metrics ? metrics.stageX || 0 : 0;
    const sy = metrics ? metrics.stageY || 0 : 0;
    const r2 = (v) => Number(v.toFixed(2));
    const toScreen = (r) => ({
      x: r2(sx + r.x * sc),
      y: r2(sy + r.y * sc),
      w: r2(r.w * sc),
      h: r2(r.h * sc),
    });
    const L = SETTINGS_LAYOUT;
    const canonical = configStore.getState();
    return {
      open: isOpen,
      visible: openSpring.x > 0.003,
      openP: Number(clamp01(openSpring.x).toFixed(3)),
      tab: activeTab,
      busyTest,
      busySave,
      feedback: { ...feedback },
      draft: {
        provider: draft.provider,
        model: draft.model,
        baseUrl: draft.baseUrl,
        keyLen: draft.keyText.length,
        hasSavedKey: draft.hasSavedKey,
        savedKeyLen: draft.savedKeyLen,
        keyCleared: draft.keyCleared,
      },
      persisted: canonical,
      appInfo: configStore.getAppInfo(),
      overlay: {
        ...lastOverlaySnapshot,
        modelValue: modelInput ? modelInput.value : '',
        keyLen: keyInput ? keyInput.value.length : 0,
        keyType: keyInput ? keyInput.type : '',
        modelType: modelInput ? modelInput.type : '',
        urlValue: urlInput ? urlInput.value : '',
        urlType: urlInput ? urlInput.type : '',
        activeField:
          document.activeElement === modelInput
            ? 'model'
            : document.activeElement === keyInput
              ? 'key'
              : document.activeElement === urlInput
                ? 'url'
                : 'none',
      },
      controlsScreen: {
        sheet: toScreen(L.sheet),
        backBtn: toScreen(L.backBtn),
        closeBtn: toScreen(L.closeBtn),
        tabAi: toScreen(L.tabAi),
        tabAbout: toScreen(L.tabAbout),
        providers: {
          deepseek: toScreen(L.providers.deepseek),
          gemini: toScreen(L.providers.gemini),
          custom: toScreen(L.providers.custom),
        },
        modelInput: toScreen(L.modelInput),
        keyInput: toScreen(L.keyInput),
        clearKeyBtn: toScreen(L.clearKeyBtn),
        urlInput: toScreen(L.urlInput),
        testBtn: toScreen(L.testBtn),
        saveBtn: toScreen(L.saveBtn),
      },
    };
  }

  return {
    open,
    close,
    setTab,
    isOpen: () => isOpen,
    isVisible: () => isOpen || openSpring.x > 0.003,
    selectProvider,
    clearSavedKey,
    runTestConnection,
    runSaveConfig,
    update,
    setPointer,
    cursorAt,
    handleClick,
    handleKeyDown,
    syncOverlay,
    paint,
    getSnapshot,
  };
}
