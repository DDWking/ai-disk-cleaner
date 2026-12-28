//! AI 配置本机持久化与最小连通性探测模块（供设置页、快速配置栏及下一棒真实 AI 后端共享）。
//!
//! # 契约说明（供下一棒真实 AI 后端直接复用）
//! - [`AiConfig`] 只在内存使用；磁盘 v2 使用当前用户 DPAPI 保护整个配置，旧明文首次正常读取时迁移。
//! - 存储路径：Tauri `app_config_dir()` 下的 `ai-config.json`（测试隔离可用环境变量 `DASHAOHUO_TAURI_CONFIG_DIR` 覆盖）
//! - 读/写入口：[`load_ai_config`]、[`save_ai_config`]、[`config_file_path`]、[`resolve_chat_completions_url`]
//! - 前端安全视图：[`AiConfigPublic`] 永远不含明文密钥，只暴露 `has_api_key` 与 `api_key_len`
//! - 同步事件：保存后通过 Tauri 事件 [`AI_CONFIG_CHANGED_EVENT`] (`"ai-config-changed"`) 推送最新 [`AiConfigPublic`]

use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

pub(crate) mod storage;
static STORE: Mutex<()> = Mutex::new(());
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use url::{Host, Url};

pub const CONFIG_FILE_NAME: &str = "ai-config.json";
pub const CONFIG_DIR_ENV: &str = "DASHAOHUO_TAURI_CONFIG_DIR";
pub const AI_CONFIG_CHANGED_EVENT: &str = "ai-config-changed";

pub const PROVIDER_DEEPSEEK: &str = "deepseek";
pub const PROVIDER_GEMINI: &str = "gemini";
pub const PROVIDER_CUSTOM: &str = "custom";

pub const DEEPSEEK_BASE_URL: &str = "https://api.deepseek.com/v1";
pub const GEMINI_OPENAI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

pub const DEFAULT_DEEPSEEK_MODEL: &str = "deepseek-chat";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-pro";

const MAX_RESPONSE_BYTES: u64 = 512 * 1024;
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const PROBE_TOTAL_TIMEOUT: Duration = Duration::from_secs(15);

static CHAT_CLIENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout_connect(PROBE_CONNECT_TIMEOUT)
        .timeout(PROBE_TOTAL_TIMEOUT)
        .build()
});

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// 内存配置；账号为空代表原先的单账号。
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    #[serde(default = "default_schema_version")]
    pub version: u32,
    pub provider: String,
    pub model: String,
    #[serde(alias = "api_key")]
    pub api_key: String,
    #[serde(default)]
    pub account_id: String,
    #[serde(alias = "base_url")]
    pub base_url: String,
    #[serde(default)]
    pub saved: bool,
    #[serde(default, alias = "updated_at_ms")]
    pub updated_at_ms: u64,
}

fn default_schema_version() -> u32 {
    1
}

impl fmt::Debug for AiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiConfig")
            .field("version", &self.version)
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field(
                "api_key",
                &format!("<redacted:{} chars>", self.api_key.chars().count()),
            )
            .field("base_url", &self.base_url)
            .field("saved", &self.saved)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            version: 1,
            provider: PROVIDER_DEEPSEEK.to_owned(),
            model: DEFAULT_DEEPSEEK_MODEL.to_owned(),
            api_key: String::new(),
            account_id: String::new(),
            base_url: DEEPSEEK_BASE_URL.to_owned(),
            saved: false,
            updated_at_ms: 0,
        }
    }
}

impl AiConfig {
    /// 返回归一化后的有效服务商枚举值。
    pub fn normalized_provider(&self) -> &'static str {
        normalize_provider(&self.provider)
    }

    /// 返回归一化后的有效 Base URL（预设服务商强制返回官方 OpenAI 兼容地址）。
    pub fn effective_base_url(&self) -> String {
        resolve_base_url(self.normalized_provider(), &self.base_url)
    }

    /// 是否已完成有效配置（已保存、模型非空、密钥非空、接口地址非空）。
    pub fn is_configured(&self) -> bool {
        self.saved
            && !self.model.trim().is_empty()
            && !self.api_key.trim().is_empty()
            && !self.effective_base_url().is_empty()
    }

    /// 生成供前端界面与事件广播使用的脱敏视图（绝不包含明文密钥）。
    pub fn to_public(&self) -> AiConfigPublic {
        let provider = self.normalized_provider().to_owned();
        let model = self.model.trim().to_owned();
        let base_url = self.effective_base_url();
        let api_key_len = self.api_key.trim().chars().count();
        let has_api_key = api_key_len > 0;
        let configured = self.saved && !model.is_empty() && has_api_key && !base_url.is_empty();
        AiConfigPublic {
            provider,
            model,
            base_url,
            has_api_key,
            api_key_len,
            saved: self.saved,
            configured,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// 返回给前端的脱敏配置视图（永不暴露明文 API Key）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigPublic {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub api_key_len: usize,
    pub saved: bool,
    pub configured: bool,
    pub updated_at_ms: u64,
}

/// 前端提交保存或测试连接时的输入载荷。
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigInput {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub keep_existing_key: bool,
}

impl fmt::Debug for AiConfigInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key_len = self
            .api_key
            .as_deref()
            .map(|s| s.chars().count())
            .unwrap_or(0);
        f.debug_struct("AiConfigInput")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field("api_key", &format!("<redacted:{key_len} chars>"))
            .field("keep_existing_key", &self.keep_existing_key)
            .finish()
    }
}

/// 一次性连接测试结果（无轮询，单次 invoke 直接返回）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiConnectionTestResult {
    pub ok: bool,
    pub message: String,
    pub status_code: Option<u16>,
    pub elapsed_ms: u64,
    pub endpoint: String,
}

/// 关于页应用元信息（版本号直接取自 `CARGO_PKG_VERSION`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub scan_method: String,
}

pub fn app_info() -> AppInfo {
    AppInfo {
        name: "大扫货".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        scan_method: "MFT 快速扫描".to_owned(),
    }
}

pub fn normalize_provider(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "deepseek" => PROVIDER_DEEPSEEK,
        "gemini" => PROVIDER_GEMINI,
        "custom" => PROVIDER_CUSTOM,
        _ => PROVIDER_DEEPSEEK,
    }
}

pub fn default_base_url_for(provider: &str) -> &'static str {
    match normalize_provider(provider) {
        PROVIDER_DEEPSEEK => DEEPSEEK_BASE_URL,
        PROVIDER_GEMINI => GEMINI_OPENAI_BASE_URL,
        _ => "",
    }
}

pub fn resolve_base_url(provider: &str, raw_base_url: &str) -> String {
    match normalize_provider(provider) {
        PROVIDER_DEEPSEEK => DEEPSEEK_BASE_URL.to_owned(),
        PROVIDER_GEMINI => GEMINI_OPENAI_BASE_URL.to_owned(),
        _ => raw_base_url.trim().trim_end_matches('/').to_owned(),
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 解析本机配置目录：若设置 `DASHAOHUO_TAURI_CONFIG_DIR`（测试隔离用）则优先使用，
/// 否则严格使用 Tauri `app_config_dir()`。
pub fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Ok(custom) = env::var(CONFIG_DIR_ENV) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    app.path()
        .app_config_dir()
        .map_err(|e| format!("无法获取应用配置目录：{e}"))
}

/// 返回 `ai-config.json` 完整路径（供下一棒与调试使用）。
pub fn config_file_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(config_dir(app)?.join(CONFIG_FILE_NAME))
}

/// Normal reads perform the v1 -> v2 migration; ai_prepare is strictly read-only.
pub fn load_from_dir(dir: &Path) -> Result<AiConfig, String> {
    let _guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    storage::load(dir, true)
}

pub(crate) fn read_for_prepare(dir: &Path) -> Result<AiConfig, String> {
    let _guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    storage::load(dir, false)
}

pub fn save_to_dir(dir: &Path, config: &AiConfig) -> Result<(), String> {
    let _guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    storage::save(dir, config)
}

/// 供下一棒真实 AI 后端直接调用的读取入口。
pub fn load_ai_config(app: &AppHandle) -> Result<AiConfig, String> {
    let dir = config_dir(app)?;
    load_from_dir(&dir)
}

/// 供下一棒或内部使用的写入入口。
pub fn save_ai_config(app: &AppHandle, config: &AiConfig) -> Result<(), String> {
    let dir = config_dir(app)?;
    save_to_dir(&dir, config)
}

/// 校验并解析 Base URL（远程地址要求 HTTPS；本机 loopback 允许 HTTP）。
pub fn validate_base_url(raw: &str) -> Result<Url, String> {
    let base = raw.trim();
    if base.is_empty() {
        return Err("请填写 API 地址".to_owned());
    }
    if base.contains('\\') || base.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("API 地址包含空格或非法字符，请检查后重试".to_owned());
    }
    let url = Url::parse(base)
        .map_err(|_| "API 地址格式无效，请以 https:// 开头填写完整地址".to_owned())?;
    let is_local = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => return Err("API 地址缺少主机名".to_owned()),
    };
    if !(url.scheme() == "https" || (url.scheme() == "http" && is_local)) {
        return Err("远程 API 地址必须使用 https://，http:// 仅限本机调试地址".to_owned());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("API 地址不能包含账号密码、查询参数或锚点".to_owned());
    }
    Ok(url)
}

/// 统一拼装 OpenAI 兼容 `/chat/completions` 请求地址（DeepSeek、Gemini OpenAI 兼容、自定义同源）。
pub fn resolve_chat_completions_url(provider: &str, base_url: &str) -> Result<Url, String> {
    let effective = resolve_base_url(provider, base_url);
    if effective.is_empty() {
        return Err("未填写 API 地址，自定义服务商请先填写接口地址".to_owned());
    }
    let mut url = validate_base_url(&effective)?;
    let path = url.path().trim_end_matches('/');
    let lower = path.to_ascii_lowercase();
    if !lower.ends_with("/chat/completions") {
        let next_path = if path.is_empty() {
            "/chat/completions".to_owned()
        } else {
            format!("{path}/chat/completions")
        };
        url.set_path(&next_path);
    }
    Ok(url)
}

fn resolve_effective_api_key(existing: &AiConfig, input: &AiConfigInput) -> String {
    if let Some(raw) = input.api_key.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if input.keep_existing_key {
        let next_provider = normalize_provider(&input.provider);
        let prev_provider = existing.normalized_provider();
        let next = resolve_chat_completions_url(next_provider, &input.base_url);
        let prev = resolve_chat_completions_url(prev_provider, &existing.base_url);
        if next_provider == prev_provider
            && input.provider.trim().eq_ignore_ascii_case(next_provider)
            && existing.account_id == input.account_id.trim()
            && matches!((next, prev), (Ok(a), Ok(b)) if a == b)
        {
            return existing.api_key.trim().to_owned();
        }
    }
    String::new()
}

/// 将前端提交的 [`AiConfigInput`] 合并校验并生成待落盘的 [`AiConfig`]。
pub fn build_config_to_save(
    existing: &AiConfig,
    input: &AiConfigInput,
) -> Result<AiConfig, String> {
    let provider = normalize_provider(&input.provider).to_owned();
    let model = input.model.trim().to_owned();
    let base_url = resolve_base_url(&provider, &input.base_url);
    let api_key = resolve_effective_api_key(existing, input);

    if model.is_empty() {
        return Err("请填写模型名称".to_owned());
    }
    if model.chars().any(char::is_control) || model.chars().count() > 120 {
        return Err("模型名称格式无效或过长".to_owned());
    }
    if provider == PROVIDER_CUSTOM {
        if base_url.is_empty() {
            return Err("自定义服务商请先填写 API 地址".to_owned());
        }
        validate_base_url(&base_url)?;
    }
    if !api_key.is_empty() && !api_key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("API 密钥包含空格或无效字符，请检查是否多复制了换行或空格".to_owned());
    }
    if !api_key.is_empty() && (model.contains(&api_key) || base_url.contains(&api_key)) {
        return Err("请勿在模型名称或 API 地址中填写密钥".to_owned());
    }

    Ok(AiConfig {
        version: 1,
        provider,
        model,
        api_key,
        account_id: input.account_id.trim().to_owned(),
        base_url,
        saved: true,
        updated_at_ms: now_epoch_ms(),
    })
}

/// 持久化更新配置（供 Tauri command `set_ai_config` 调用）。
pub fn update_config_in_dir(dir: &Path, input: &AiConfigInput) -> Result<AiConfig, String> {
    let _guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let existing = storage::load(dir, false)?;
    let next = build_config_to_save(&existing, input)?;
    storage::save(dir, &next)?;
    Ok(next)
}

/// 将 HTTP 状态码映射为通俗易懂的中文原因说明（不回显服务端可能携带隐私数据的原文）。
pub fn map_http_status_message(code: u16) -> String {
    match code {
        300..=399 => format!("服务要求跳转（{code}）：请直接填写最终的 API 地址"),
        401 => "鉴权失败（401）：API 密钥无效或已过期，请检查密钥是否正确".to_owned(),
        403 => "访问被拒绝（403）：当前 API 密钥无权访问该模型或接口".to_owned(),
        404 => "接口或模型不存在（404）：请检查 API 地址与模型名称是否正确".to_owned(),
        408 | 504 => format!("连接超时（{code}）：服务商响应太慢，请检查网络或稍后重试"),
        429 => "请求过于频繁或额度不足（429）：请检查账户余额或稍后再试".to_owned(),
        500..=599 => format!("服务端暂时异常（{code}）：服务商当前不可用，请稍后重试"),
        _ => format!("请求失败（HTTP {code}）：请检查 API 地址、密钥与模型设置"),
    }
}

fn map_transport_error(err: &ureq::Transport) -> String {
    match err.kind() {
        ureq::ErrorKind::Io => {
            if let Some(io_err) = err.source().and_then(|src| src.downcast_ref::<io::Error>()) {
                if matches!(
                    io_err.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) {
                    return "连接超时：规定时间内未收到服务商响应，请检查网络或代理设置".to_owned();
                }
            }
            "网络连接中断：无法连接到服务商，请检查网络、代理或 API 地址".to_owned()
        }
        ureq::ErrorKind::Dns => "域名解析失败：请检查网络连接与 API 地址拼写是否正确".to_owned(),
        ureq::ErrorKind::ConnectionFailed => {
            "无法连接到服务器：请检查 API 地址、端口及本机网络环境".to_owned()
        }
        ureq::ErrorKind::ProxyConnect | ureq::ErrorKind::ProxyUnauthorized => {
            "代理连接失败：请检查系统代理或网络环境".to_owned()
        }
        ureq::ErrorKind::TooManyRedirects => "服务要求重定向：请填写最终可用的 API 地址".to_owned(),
        _ => "无法连接 AI 服务：请检查网络、TLS 证书与 API 地址是否正确".to_owned(),
    }
}

/// 探测与分析共用同一个连接池、安全选项、大小限制和错误映射。不向 IPC 透传服务端错误正文。
pub(crate) fn post_chat(
    url: &Url,
    api_key: &str,
    body: &Value,
    timeout: Duration,
) -> Result<(u16, Value), (Option<u16>, String)> {
    let response = CHAT_CLIENT
        .request_url("POST", url)
        .timeout(timeout)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("Authorization", &format!("Bearer {api_key}"))
        .send_bytes(body.to_string().as_bytes())
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => (Some(code), map_http_status_message(code)),
            ureq::Error::Transport(err) => (None, map_transport_error(&err)),
        })?;
    let code = response.status();
    if !(200..300).contains(&code) {
        return Err((Some(code), map_http_status_message(code)));
    }
    let fail = |msg: &str| (Some(code), msg.to_owned());
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| fail("读取服务商响应超时或中断，请稍后重试"))?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(fail("服务商响应过长，请更换模型后重试"));
    }
    let parsed: Value = serde_json::from_slice(&bytes)
        .map_err(|_| fail("返回内容不是有效的 JSON，请检查 API 地址是否兼容 OpenAI 接口"))?;
    if !parsed["error"].is_null() {
        return Err(fail(
            "服务商返回业务错误，请检查密钥权限、模型名称或账户额度",
        ));
    }
    Ok((code, parsed))
}

/// 同步执行一次最小连通性与鉴权测试（应在后台线程调用；无轮询，结果一次性返回）。
pub fn test_connection_blocking(
    existing: &AiConfig,
    input: &AiConfigInput,
) -> AiConnectionTestResult {
    let started = Instant::now();
    let provider = normalize_provider(&input.provider);
    let model = input.model.trim();
    let api_key = resolve_effective_api_key(existing, input);

    if api_key.is_empty() {
        return AiConnectionTestResult {
            ok: false,
            message: "未配置 API 密钥，请先填写 API Key 后再测试连接".to_owned(),
            status_code: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            endpoint: String::new(),
        };
    }
    if !api_key.bytes().all(|b| b.is_ascii_graphic()) {
        return AiConnectionTestResult {
            ok: false,
            message: "API 密钥包含空格或无效字符，请检查是否多复制了换行或空格".to_owned(),
            status_code: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            endpoint: String::new(),
        };
    }
    if model.is_empty() || model.chars().any(char::is_control) {
        return AiConnectionTestResult {
            ok: false,
            message: "未填写有效的模型名称，请先填写模型名后再测试连接".to_owned(),
            status_code: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            endpoint: String::new(),
        };
    }

    let url = match resolve_chat_completions_url(provider, &input.base_url) {
        Ok(u) => u,
        Err(msg) => {
            return AiConnectionTestResult {
                ok: false,
                message: msg,
                status_code: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                endpoint: String::new(),
            };
        }
    };
    let endpoint_str = url.to_string();

    let mut body = json!({
        "model": model,
        "stream": false,
        "messages": [
            { "role": "user", "content": "ping" }
        ]
    });
    let lower_model = model.to_ascii_lowercase();
    let uses_completion_tokens = ["o1", "o3", "o4", "gpt-5"]
        .iter()
        .any(|prefix| lower_model.starts_with(prefix));
    body[if uses_completion_tokens {
        "max_completion_tokens"
    } else {
        "max_tokens"
    }] = json!(16);

    let status = match post_chat(&url, &api_key, &body, PROBE_TOTAL_TIMEOUT) {
        Ok((status, _)) => status,
        Err((status_code, message)) => {
            return AiConnectionTestResult {
                ok: false,
                message,
                status_code,
                elapsed_ms: started.elapsed().as_millis() as u64,
                endpoint: endpoint_str,
            };
        }
    };

    let elapsed_ms = started.elapsed().as_millis() as u64;
    AiConnectionTestResult {
        ok: true,
        message: format!("连接成功（{elapsed_ms} ms）"),
        status_code: Some(status),
        elapsed_ms,
        endpoint: endpoint_str,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "dashao-huo-tauri-ai-cfg-{}-{tag}-{}",
            std::process::id(),
            TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn load_missing_returns_default_unconfigured() {
        let dir = make_temp_dir("missing");
        let cfg = load_from_dir(&dir).expect("load default");
        assert_eq!(cfg.provider, PROVIDER_DEEPSEEK);
        assert_eq!(cfg.model, DEFAULT_DEEPSEEK_MODEL);
        assert_eq!(cfg.base_url, DEEPSEEK_BASE_URL);
        assert!(cfg.api_key.is_empty());
        assert!(!cfg.saved);
        assert!(!cfg.is_configured());
        let pub_view = cfg.to_public();
        assert!(!pub_view.has_api_key);
        assert_eq!(pub_view.api_key_len, 0);
        assert!(!pub_view.configured);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn legacy_migration_preserves_original_on_locked_replace_and_retries() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = make_temp_dir("migration");
        let file = dir.join(CONFIG_FILE_NAME);
        let old = br#"{"version":1,"provider":"custom","model":"demo-model","apiKey":"migration-sentinel","baseUrl":"https://example.invalid/v1","saved":true}"#;
        fs::write(&file, old).unwrap();
        let expected = read_for_prepare(&dir).unwrap();
        assert_eq!(fs::read(&file).unwrap(), old);
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(load_from_dir(&dir).unwrap_err().contains("替换"));
        assert_eq!(fs::read(&file).unwrap(), old);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        drop(lock);
        assert_eq!(load_from_dir(&dir).unwrap(), expected);
        let encrypted = fs::read_to_string(&file).unwrap();
        assert!(!encrypted.contains("migration-sentinel") && !encrypted.contains("apiKey"));
        let mut envelope: Value = serde_json::from_str(&encrypted).unwrap();
        assert_eq!(envelope["version"], 2);
        assert_eq!(load_from_dir(&dir).unwrap(), expected);
        envelope["protected"] = json!("corrupt");
        fs::write(&file, envelope.to_string()).unwrap();
        assert!(load_from_dir(&dir).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), envelope.to_string());
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn existing_key_is_bound_to_account_and_full_endpoint_even_for_probes() {
        let existing = AiConfig {
            provider: "custom".into(),
            base_url: "https://example.invalid/v1".into(),
            account_id: "one".into(),
            api_key: "test-value".into(),
            ..AiConfig::default()
        };
        let mut next = AiConfigInput {
            provider: "custom".into(),
            model: "changed".into(),
            base_url: existing.base_url.clone(),
            account_id: "two".into(),
            api_key: None,
            keep_existing_key: true,
        };
        assert!(resolve_effective_api_key(&existing, &next).is_empty());
        next.account_id = "one".into();
        assert_eq!(
            resolve_effective_api_key(&existing, &next),
            existing.api_key
        );
        for url in ["https://other.invalid/v1", "https://example.invalid/tenant"] {
            next.base_url = url.into();
            assert!(build_config_to_save(&existing, &next)
                .unwrap()
                .api_key
                .is_empty());
            assert!(resolve_effective_api_key(&existing, &next).is_empty());
        }
    }

    #[test]
    fn save_reload_preserve_and_redact_api_key() {
        let dir = make_temp_dir("roundtrip");
        let saved = update_config_in_dir(
            &dir,
            &AiConfigInput {
                provider: "deepseek".to_owned(),
                model: "deepseek-chat".to_owned(),
                base_url: String::new(),
                api_key: Some("sk-secret-unit-123456".to_owned()),
                account_id: String::new(),
                keep_existing_key: false,
            },
        )
        .expect("initial save");
        assert!(saved.saved);
        assert!(saved.is_configured());
        assert_eq!(saved.base_url, DEEPSEEK_BASE_URL);
        assert!(!format!("{saved:?}").contains("sk-secret-unit-123456"));

        let reloaded = load_from_dir(&dir).expect("reload");
        assert_eq!(reloaded.api_key, "sk-secret-unit-123456");
        assert_eq!(reloaded.model, "deepseek-chat");
        assert!(reloaded.is_configured());

        // 更新模型并沿用已存密钥（不重新传明文）
        let updated = update_config_in_dir(
            &dir,
            &AiConfigInput {
                provider: "deepseek".to_owned(),
                model: "deepseek-reasoner".to_owned(),
                base_url: String::new(),
                api_key: None,
                account_id: String::new(),
                keep_existing_key: true,
            },
        )
        .expect("update model keeping key");
        assert_eq!(updated.model, "deepseek-reasoner");
        assert_eq!(updated.api_key, "sk-secret-unit-123456");
        assert!(updated.to_public().configured);

        // 切换服务商时不会把 DeepSeek 密钥串到 Gemini
        let switched = update_config_in_dir(
            &dir,
            &AiConfigInput {
                provider: "gemini".to_owned(),
                model: "gemini-2.5-pro".to_owned(),
                base_url: String::new(),
                api_key: None,
                account_id: String::new(),
                keep_existing_key: true,
            },
        )
        .expect("switch provider");
        assert_eq!(switched.provider, PROVIDER_GEMINI);
        assert_eq!(switched.base_url, GEMINI_OPENAI_BASE_URL);
        assert!(switched.api_key.is_empty());
        assert!(!switched.to_public().has_api_key);
        assert!(!switched.to_public().configured);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_openai_compatible_endpoints_for_all_providers() {
        let ds = resolve_chat_completions_url("deepseek", "https://ignored.example").unwrap();
        assert_eq!(ds.as_str(), "https://api.deepseek.com/v1/chat/completions");

        let gm = resolve_chat_completions_url("gemini", "").unwrap();
        assert_eq!(
            gm.as_str(),
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        );

        let c1 = resolve_chat_completions_url("custom", "https://proxy.example.com/v1/").unwrap();
        assert_eq!(c1.as_str(), "https://proxy.example.com/v1/chat/completions");

        let c2 =
            resolve_chat_completions_url("custom", "https://proxy.example.com/v1/chat/completions")
                .unwrap();
        assert_eq!(c2.as_str(), "https://proxy.example.com/v1/chat/completions");

        assert!(resolve_chat_completions_url("custom", "http://remote.example.com/v1").is_err());
        assert!(resolve_chat_completions_url("custom", "http://127.0.0.1:8080/v1").is_ok());
    }

    #[test]
    fn test_connection_without_key_returns_friendly_chinese_message() {
        let res = test_connection_blocking(
            &AiConfig::default(),
            &AiConfigInput {
                provider: "deepseek".to_owned(),
                model: "deepseek-chat".to_owned(),
                base_url: String::new(),
                api_key: Some(String::new()),
                account_id: String::new(),
                keep_existing_key: false,
            },
        );
        assert!(!res.ok);
        assert!(res.status_code.is_none());
        assert!(res.message.contains("未配置") && res.message.contains("密钥"));
    }

    fn spawn_single_http_response(status_line: &'static str, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut raw = Vec::new();
                let mut chunk = [0u8; 2048];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            raw.extend_from_slice(&chunk[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                    header_end = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&raw[..pos]);
                                    for line in head.lines() {
                                        if let Some((k, v)) = line.split_once(':') {
                                            if k.trim().eq_ignore_ascii_case("content-length") {
                                                content_len = v.trim().parse().unwrap_or(0);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(end) = header_end {
                                if raw.len() >= end + content_len {
                                    break;
                                }
                            }
                        }
                    }
                }
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });
        format!("http://127.0.0.1:{}/v1", addr.port())
    }

    #[test]
    fn test_connection_maps_200_401_404_429_cleanly() {
        let base_ok = spawn_single_http_response(
            "200 OK",
            r#"{"id":"cmpl-1","choices":[{"message":{"role":"assistant","content":"pong"}}]}"#,
        );
        let ok_res = test_connection_blocking(
            &AiConfig::default(),
            &AiConfigInput {
                provider: "custom".to_owned(),
                model: "test-model".to_owned(),
                base_url: base_ok,
                api_key: Some("sk-local-test".to_owned()),
                account_id: String::new(),
                keep_existing_key: false,
            },
        );
        assert!(ok_res.ok, "expected ok, got: {ok_res:?}");
        assert_eq!(ok_res.status_code, Some(200));
        assert!(ok_res.message.contains("连接成功"));

        for (status_line, expected_code, keyword) in [
            ("401 Unauthorized", 401u16, "401"),
            ("404 Not Found", 404u16, "404"),
            ("429 Too Many Requests", 429u16, "429"),
        ] {
            let base = spawn_single_http_response(status_line, r#"{"error":{"message":"err"}}"#);
            let res = test_connection_blocking(
                &AiConfig::default(),
                &AiConfigInput {
                    provider: "custom".to_owned(),
                    model: "test-model".to_owned(),
                    base_url: base,
                    api_key: Some("sk-local-test".to_owned()),
                    account_id: String::new(),
                    keep_existing_key: false,
                },
            );
            assert!(!res.ok);
            assert_eq!(res.status_code, Some(expected_code));
            assert!(
                res.message.contains(keyword),
                "expected {keyword} in {}",
                res.message
            );
        }
    }
}
