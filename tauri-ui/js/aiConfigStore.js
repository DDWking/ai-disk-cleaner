// 统一 AI 配置状态源（设置页、快速配置栏、气泡模型名三处共用，绝不分叉）：
// - Tauri 桌面端：启动时一次性读取 `get_ai_config`，保存走 `set_ai_config` 落盘并通过 `ai-config-changed` 事件推送同步；
// - 浏览器降级 / 旧版模拟 Tauri 环境：保持同结构内存态与订阅广播，零异常静默降级；
// - 本模块严禁任何定时轮询，所有连接测试与保存均为一次性请求-响应或事件推送。

import { AI_PROVIDERS } from './demo/data.js';
import {
  fetchAiConfig,
  fetchAppInfo,
  isFullTauriDesktop,
  listenTauriEvent,
  normalizeAiConfigPublic,
  saveAiConfig,
  testAiConnection,
} from './bridge.js';

export const AI_PROVIDER_PRESETS = Object.freeze({
  deepseek: Object.freeze({
    id: 'deepseek',
    label: AI_PROVIDERS[0].label,
    defaultModel: AI_PROVIDERS[0].model || 'deepseek-chat',
    defaultBaseUrl: 'https://api.deepseek.com/v1',
  }),
  gemini: Object.freeze({
    id: 'gemini',
    label: AI_PROVIDERS[1].label,
    defaultModel: AI_PROVIDERS[1].model || 'gemini-2.5-pro',
    defaultBaseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai',
  }),
  custom: Object.freeze({
    id: 'custom',
    label: AI_PROVIDERS[2].label,
    defaultModel: '',
    defaultBaseUrl: '',
  }),
});

export const AI_PROVIDER_LIST = Object.freeze([
  AI_PROVIDER_PRESETS.deepseek,
  AI_PROVIDER_PRESETS.gemini,
  AI_PROVIDER_PRESETS.custom,
]);

export function normalizeProviderId(raw) {
  const v = String(raw || '').trim().toLowerCase();
  if (v === 'gemini' || v === 'custom') return v;
  return 'deepseek';
}

export function getProviderPreset(provider) {
  return AI_PROVIDER_PRESETS[normalizeProviderId(provider)];
}

export function getProviderLabel(provider) {
  return getProviderPreset(provider).label;
}

export function resolveEffectiveBaseUrl(provider, rawBaseUrl = '') {
  const id = normalizeProviderId(provider);
  if (id === 'deepseek') return AI_PROVIDER_PRESETS.deepseek.defaultBaseUrl;
  if (id === 'gemini') return AI_PROVIDER_PRESETS.gemini.defaultBaseUrl;
  return String(rawBaseUrl || '').trim().replace(/\/+$/, '');
}

/** 仅当已保存且模型非空且有密钥时返回气泡展示用模型标签（如「DeepSeek · deepseek-chat」），未配置返回 null。 */
export function formatConfiguredModelBadge(cfg, maxChars = 30) {
  if (!cfg || !cfg.saved) return null;
  const model = String(cfg.model || '').trim();
  const hasKey = Boolean(cfg.hasApiKey || (cfg.apiKeyLen || 0) > 0);
  const baseUrl = resolveEffectiveBaseUrl(cfg.provider, cfg.baseUrl);
  if (!model || !hasKey || !baseUrl) return null;
  const text = `${getProviderLabel(cfg.provider)} · ${model}`;
  if (text.length <= maxChars) return text;
  return `${text.slice(0, maxChars - 1)}…`;
}

function defaultPersistedState() {
  return {
    provider: 'deepseek',
    model: AI_PROVIDER_PRESETS.deepseek.defaultModel,
    baseUrl: AI_PROVIDER_PRESETS.deepseek.defaultBaseUrl,
    hasApiKey: false,
    apiKeyLen: 0,
    saved: false,
    configured: false,
    updatedAtMs: 0,
  };
}

function validateUrlClient(rawUrl) {
  const u = String(rawUrl || '').trim();
  if (!u) return '未填写 API 地址，自定义服务商请先填写接口地址';
  if (u.includes('\\') || /\s/.test(u)) return 'API 地址包含空格或非法字符，请检查后重试';
  let parsed;
  try {
    parsed = new URL(u);
  } catch {
    return 'API 地址格式无效，请以 https:// 开头填写完整地址';
  }
  const host = (parsed.hostname || '').toLowerCase();
  const isLocal = host === 'localhost' || host === '127.0.0.1' || host === '::1' || host === '[::1]';
  if (!(parsed.protocol === 'https:' || (parsed.protocol === 'http:' && isLocal))) {
    return '远程 API 地址必须使用 https://，http:// 仅限本机调试地址';
  }
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    return 'API 地址不能包含账号密码、查询参数或锚点';
  }
  return null;
}

export function createAiConfigStore() {
  let state = defaultPersistedState();
  let appInfo = {
    name: '大扫货',
    version: '0.1.0',
    scanMethod: 'MFT 快速扫描',
  };
  let hydrated = false;
  let backendSupported = false;
  let eventListening = false;
  const listeners = new Set();

  function cloneState() {
    return { ...state };
  }

  function notify(source = 'sync') {
    const snap = cloneState();
    for (const fn of listeners) {
      try {
        fn(snap, source);
      } catch {
        // 隔离单订阅者异常，防止阻断其他视图同步
      }
    }
  }

  function applyCanonical(next, source = 'sync') {
    const normalized = normalizeAiConfigPublic(next);
    if (!normalized) return cloneState();
    state = normalized;
    notify(source);
    return cloneState();
  }

  function subscribe(fn) {
    if (typeof fn !== 'function') return () => {};
    listeners.add(fn);
    return () => {
      listeners.delete(fn);
    };
  }

  async function hydrate() {
    const tauri = isFullTauriDesktop();
    if (tauri && !eventListening) {
      eventListening = true;
      listenTauriEvent('ai-config-changed', (payload) => {
        const parsed = normalizeAiConfigPublic(payload);
        if (parsed) {
          backendSupported = true;
          applyCanonical(parsed, 'tauri-event');
        }
      }).catch(() => {
        eventListening = false;
      });
    }

    const [cfgRes, infoRes] = await Promise.all([fetchAiConfig(), fetchAppInfo()]);
    if (infoRes.ok && infoRes.info) {
      appInfo = { ...appInfo, ...infoRes.info };
    }
    if (cfgRes.ok && cfgRes.config) {
      backendSupported = true;
      hydrated = true;
      applyCanonical(cfgRes.config, 'hydrate');
      return { ok: true, persisted: true, config: cloneState() };
    }
    hydrated = true;
    return { ok: false, persisted: false, config: cloneState() };
  }

  async function save(rawInput, source = 'ui') {
    const provider = normalizeProviderId(rawInput?.provider ?? state.provider);
    const model = String(rawInput?.model ?? '').trim();
    const baseUrl = resolveEffectiveBaseUrl(provider, rawInput?.baseUrl ?? state.baseUrl);
    const rawKey = rawInput?.apiKey != null ? String(rawInput.apiKey).trim() : '';
    const keepExistingKey = Boolean(rawInput?.keepExistingKey);

    if (!model) {
      return { ok: false, error: '请填写模型名称', config: cloneState() };
    }
    if (provider === 'custom') {
      const urlErr = validateUrlClient(baseUrl);
      if (urlErr) return { ok: false, error: urlErr, config: cloneState() };
    }
    if (rawKey && !/^[\x21-\x7E]+$/.test(rawKey)) {
      return { ok: false, error: 'API 密钥包含空格或无效字符，请检查是否多复制了换行或空格', config: cloneState() };
    }

    const payload = {
      provider,
      model,
      baseUrl,
      apiKey: rawKey ? rawKey : null,
      keepExistingKey,
    };

    const res = await saveAiConfig(payload);
    if (res.ok && res.config) {
      backendSupported = true;
      const updated = applyCanonical(res.config, source);
      return { ok: true, persisted: true, config: updated };
    }
    if (res.mode === 'error') {
      return { ok: false, error: res.error || '保存配置失败', config: cloneState() };
    }

    // 浏览器降级或旧模拟环境（未注册 set_ai_config）：在共享内存源中完成同步更新
    const preservedLen =
      rawKey.length > 0
        ? rawKey.length
        : keepExistingKey && provider === state.provider
          ? state.apiKeyLen
          : 0;
    const hasApiKey = preservedLen > 0;
    const updated = applyCanonical(
      {
        provider,
        model,
        baseUrl,
        hasApiKey,
        apiKeyLen: preservedLen,
        saved: true,
        configured: Boolean(model && hasApiKey && baseUrl),
        updatedAtMs: Date.now(),
      },
      source,
    );
    return { ok: true, persisted: false, config: updated };
  }

  async function testConnection(rawInput) {
    const provider = normalizeProviderId(rawInput?.provider ?? state.provider);
    const model = String(rawInput?.model ?? '').trim();
    const baseUrl = resolveEffectiveBaseUrl(provider, rawInput?.baseUrl ?? state.baseUrl);
    const rawKey = rawInput?.apiKey != null ? String(rawInput.apiKey).trim() : '';
    const keepExistingKey = Boolean(rawInput?.keepExistingKey);
    const hasEffectiveKey = Boolean(rawKey || (keepExistingKey && provider === state.provider && state.hasApiKey));

    if (!hasEffectiveKey) {
      return {
        ok: false,
        message: '未配置 API 密钥，请先填写 API Key 后再测试连接',
        statusCode: null,
        elapsedMs: 0,
        endpoint: '',
      };
    }
    if (rawKey && !/^[\x21-\x7E]+$/.test(rawKey)) {
      return {
        ok: false,
        message: 'API 密钥包含空格或无效字符，请检查是否多复制了换行或空格',
        statusCode: null,
        elapsedMs: 0,
        endpoint: '',
      };
    }
    if (!model) {
      return {
        ok: false,
        message: '未填写模型名称，请先填写模型名后再测试连接',
        statusCode: null,
        elapsedMs: 0,
        endpoint: '',
      };
    }
    if (provider === 'custom') {
      const urlErr = validateUrlClient(baseUrl);
      if (urlErr) {
        return { ok: false, message: urlErr, statusCode: null, elapsedMs: 0, endpoint: '' };
      }
    }

    const payload = {
      provider,
      model,
      baseUrl,
      apiKey: rawKey ? rawKey : null,
      keepExistingKey,
    };

    const res = await testAiConnection(payload);
    if (res.ok && res.result) {
      backendSupported = true;
      return res.result;
    }
    if (res.mode === 'error') {
      return {
        ok: false,
        message: res.error || '连接测试失败，请稍后重试',
        statusCode: null,
        elapsedMs: 0,
        endpoint: '',
      };
    }
    // 浏览器静态预览模式（无 Rust 后端）：提示请在桌面端测试，不伪造成功
    return {
      ok: false,
      message: '当前为浏览器静态预览，请在桌面端应用内执行真实连接测试',
      statusCode: null,
      elapsedMs: 0,
      endpoint: '',
    };
  }

  return {
    getState: cloneState,
    getAppInfo: () => ({ ...appInfo }),
    isHydrated: () => hydrated,
    isBackendSupported: () => backendSupported,
    getModelBadge: (maxChars = 30) => formatConfiguredModelBadge(state, maxChars),
    subscribe,
    hydrate,
    save,
    testConnection,
  };
}
