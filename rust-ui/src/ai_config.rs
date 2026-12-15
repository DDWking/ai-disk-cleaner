//! WPF-compatible provider settings and per-user DPAPI secrets. Opening the
//! settings panel is read-only; migrate old plaintext fields on explicit save.
use crate::tr;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

mod usage;
pub use usage::{DriveUsage, RequestMeter};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Health {
    #[default]
    Unknown,
    Ok,
    Failed,
}
impl Health {
    fn read(value: &Value) -> Self {
        if value == "Ok" || value.as_u64() == Some(1) {
            Self::Ok
        } else if value == "Failed" || value.as_u64() == Some(2) {
            Self::Failed
        } else {
            Self::Unknown
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => tr!("尚未测试"),
            Self::Ok => tr!("上次连接成功"),
            Self::Failed => tr!("上次连接失败"),
        }
    }
}
const DEEPSEEK: &str = "https://api.deepseek.com/v1";
const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta";
fn bad_settings() -> &'static str {
    tr!("AI 设置格式异常，已保留原文件")
}
fn bad_secrets() -> &'static str {
    tr!("密钥文件格式异常，已保留原文件")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Chat,
    Responses,
    Anthropic,
    Gemini,
}

impl Protocol {
    pub fn key(self) -> &'static str {
        match self {
            Self::Chat => "openai-completions",
            Self::Responses => "openai-responses",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }

    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai-responses" | "responses" => Self::Responses,
            "anthropic" | "anthropic-messages" | "claude" => Self::Anthropic,
            "gemini" | "gemini-generate-content" => Self::Gemini,
            _ => Self::Chat,
        }
    }
}

// No Debug or Serialize: this value can contain a decrypted API key.
#[derive(Clone)]
pub struct Config {
    saved: Option<Account>,
    revision: Option<[u8; 32]>,
    pub name: String,
    pub provider: String,
    pub protocol: Protocol,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub health: Health,
    pub meter: RequestMeter,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub model: String,
    pub active: bool,
    pub health: Health,
    provider: &'static str,
    endpoint: String,
}

pub enum Choice {
    Preset(&'static str),
    Saved(String),
    Active,
    NewCustom,
}

pub struct Editor {
    pub config: Config,
    pub accounts: Vec<Account>,
}

fn provider_name(provider: &str) -> &'static str {
    match provider {
        "deepseek" => "DeepSeek",
        "gemini" => "Gemini",
        _ => tr!("自定义"),
    }
}

/// A name that was never chosen by the user: blank, the generated row id, or
/// a default that an older build persisted in the language of the day. These
/// are displayed with the current language instead of the stored text.
fn is_default_name(provider: &str, id: Option<&str>, raw: &str) -> bool {
    let name = raw.trim();
    name.is_empty()
        || id == Some(name)
        || name == provider_name(provider)
        || (provider == "custom" && (name == "自定义" || name == "Custom"))
}

impl Default for Config {
    fn default() -> Self {
        Self::preset("deepseek")
    }
}

impl Config {
    pub fn preset(name: &str) -> Self {
        let (provider, protocol, endpoint, model) = match name.to_ascii_lowercase().as_str() {
            "deepseek" => ("deepseek", Protocol::Chat, DEEPSEEK, "deepseek-chat"),
            "gemini" => ("gemini", Protocol::Gemini, GEMINI, "gemini-2.5-flash"),
            _ => ("custom", Protocol::Chat, "", ""),
        };
        Self {
            saved: None,
            revision: None,
            name: if provider == "custom" {
                String::new()
            } else {
                provider_name(provider).into()
            },
            provider: provider.into(),
            protocol,
            endpoint: endpoint.into(),
            model: model.into(),
            api_key: String::new(),
            health: Health::Unknown,
            meter: RequestMeter::default(),
        }
    }

    pub fn load() -> Result<Self, String> {
        Self::read(&directory()?, None)
    }

    pub fn load_preset(name: &str) -> Result<Self, String> {
        Self::read(&directory()?, Some(name))
    }

    pub fn save(&self) -> Result<(), String> {
        self.write(&directory()?)
    }

    pub fn account(&self) -> Option<&Account> {
        self.saved.as_ref()
    }

    /// Name the user typed; empty when the stored name is only a generated
    /// default, so the form shows the placeholder instead of "custom".
    pub fn editable_name(&self) -> String {
        let id = self.saved.as_ref().map(|account| account.id.as_str());
        if is_default_name(&self.provider, id, &self.name) {
            String::new()
        } else {
            self.name.trim().to_owned()
        }
    }

    /// Account name for display only; never written back to settings.
    pub fn display_name(&self) -> String {
        let name = self.editable_name();
        if name.is_empty() {
            provider_name(&self.provider).into()
        } else {
            name
        }
    }

    pub fn remove_account(&self) -> Result<(), String> {
        self.remove_from(&directory()?)
    }
}

fn directory() -> Result<PathBuf, String> {
    match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => Ok(PathBuf::from(dir.trim())),
        Err(env::VarError::NotUnicode(_)) => Err(tr!("配置目录路径无效").into()),
        _ => env::var_os("APPDATA")
            .filter(|s| !s.is_empty())
            .map(|path| PathBuf::from(path).join("DashaoHuo"))
            .ok_or_else(|| tr!("找不到配置目录").into()),
    }
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

fn kind(row: &Value) -> &'static str {
    if text(row, "Mode").eq_ignore_ascii_case("Custom") || row["Mode"] == 1 {
        return "custom";
    }
    match text(row, "PresetId").to_ascii_lowercase().as_str() {
        "deepseek" => "deepseek",
        "gemini" => "gemini",
        _ => {
            let endpoint = text(row, "BaseUrl").trim_end_matches('/');
            if endpoint.eq_ignore_ascii_case(DEEPSEEK) {
                "deepseek"
            } else if endpoint.eq_ignore_ascii_case(GEMINI) {
                "gemini"
            } else {
                "custom"
            }
        }
    }
}

fn read_json(file: &Path, default: Value, error: &str) -> Result<Value, String> {
    match fs::read_to_string(file) {
        Ok(raw) => serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| error.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(default),
        Err(_) => Err(error.into()),
    }
}

fn load_settings(dir: &Path) -> Result<Value, String> {
    let mut settings = read_json(&dir.join("settings.json"), json!({}), bad_settings())?;
    if settings["AiProviders"].is_null() {
        settings["AiProviders"] = json!([]);
    }
    let rows = settings["AiProviders"].as_array().ok_or(bad_settings())?;
    let mut ids = HashSet::new();
    for row in rows {
        let id = text(row, "Id");
        if id.is_empty()
            || !ids.insert(id.to_ascii_lowercase())
            || !(row["Models"].is_null() || row["Models"].is_array())
            || !(row["ApiKey"].is_null() || row["ApiKey"].is_string())
        {
            return Err(bad_settings().into());
        }
    }
    if rows.is_empty()
        && ["AiBaseUrl", "AiModel", "AiApiKey", "AiDecisionModel"]
            .iter()
            .any(|field| !text(&settings, field).is_empty())
    {
        let mut models = settings["AiModels"].as_array().cloned().unwrap_or_default();
        let model = text(&settings, "AiModel");
        if !model.is_empty()
            && !models
                .iter()
                .any(|m| m.as_str().is_some_and(|s| s.eq_ignore_ascii_case(model)))
        {
            models.insert(0, json!(model));
        }
        settings["AiProviders"] = json!([{
            "Id":"default", "Name":text(&settings,"AiName"),
            "BaseUrl":text(&settings,"AiBaseUrl"), "Protocol":text(&settings,"AiProtocol"),
            "Models":models, "ApiKey":text(&settings,"AiApiKey"),
        }]);
    }
    Ok(settings)
}

fn load_secrets(dir: &Path) -> Result<Value, String> {
    let data = read_json(
        &dir.join("secrets.dat"),
        json!({"Version":1, "Items":{}}),
        bad_secrets(),
    )?;
    let mut ids = HashSet::new();
    if data.get("Version").is_some_and(|v| v != 1)
        || data["Items"].as_object().is_none_or(|items| {
            items.iter().any(|(id, v)| {
                id.trim().is_empty() || !ids.insert(id.to_ascii_lowercase()) || !v.is_string()
            })
        })
    {
        return Err(bad_secrets().into());
    }
    Ok(data)
}

fn selected(settings: &Value, filter: Option<&str>) -> Option<usize> {
    let rows = settings["AiProviders"].as_array()?;
    let id = text(settings, "AiDecisionProviderId");
    let active = rows
        .iter()
        .position(|row| text(row, "Id") == id)
        .or_else(|| {
            rows.iter()
                .position(|row| !text(row, "BaseUrl").is_empty() || kind(row) != "custom")
        });
    match filter {
        Some(name) => active
            .filter(|i| kind(&rows[*i]).eq_ignore_ascii_case(name))
            .or_else(|| {
                rows.iter()
                    .position(|row| kind(row).eq_ignore_ascii_case(name))
            }),
        None => active,
    }
}

fn secret_id<'a>(secrets: &'a Value, id: &str) -> Option<&'a str> {
    secrets["Items"]
        .as_object()?
        .keys()
        .find(|k| k.eq_ignore_ascii_case(id))
        .map(String::as_str)
}

fn primary_model(row: &Value) -> Option<&str> {
    row["Models"].as_array().and_then(|models| {
        models
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|s| !s.is_empty())
    })
}

impl Account {
    fn from_row(row: &Value, active: bool) -> Self {
        let provider = kind(row);
        Self {
            id: text(row, "Id").into(),
            name: text(row, "Name").into(),
            model: primary_model(row).unwrap_or_default().into(),
            active,
            health: Health::read(&row["Health"]),
            provider,
            endpoint: text(row, "BaseUrl").trim_end_matches('/').into(),
        }
    }

    /// Account name for menus and headings; localized when the user never
    /// typed a name.
    pub fn display_name(&self) -> String {
        if is_default_name(self.provider, Some(&self.id), &self.name) {
            provider_name(self.provider).into()
        } else {
            self.name.trim().to_owned()
        }
    }
}

fn revision(row: &Value, secrets: &Value) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(row.to_string().as_bytes());
    if let Some(id) = secret_id(secrets, text(row, "Id")) {
        hash.update(text(&secrets["Items"], id).as_bytes());
    }
    hash.finalize().into()
}

impl Editor {
    pub fn load(choice: Choice) -> Result<Self, String> {
        Self::read(&directory()?, choice)
    }

    fn read(dir: &Path, choice: Choice) -> Result<Self, String> {
        let settings = load_settings(dir)?;
        let active = selected(&settings, None);
        let accounts: Vec<_> = settings["AiProviders"]
            .as_array()
            .ok_or(bad_settings())?
            .iter()
            .enumerate()
            .map(|(i, row)| Account::from_row(row, active == Some(i)))
            .collect();
        let (index, fallback) = match choice {
            Choice::Preset(name) => (selected(&settings, Some(name)), name),
            Choice::Active => (active, "deepseek"),
            Choice::NewCustom => (None, "custom"),
            Choice::Saved(id) => (
                Some(
                    accounts
                        .iter()
                        .position(|a| a.id == id)
                        .ok_or(tr!("未找到此账号，请重新读取"))?,
                ),
                "custom",
            ),
        };
        let config = match index {
            Some(i) => Config::from_row(dir, &settings, i)?,
            None => Config::preset(fallback),
        };
        Ok(Self { config, accounts })
    }
}

impl Config {
    fn read(dir: &Path, filter: Option<&str>) -> Result<Self, String> {
        let settings = load_settings(dir)?;
        let Some(i) = selected(&settings, filter) else {
            return Ok(Self::preset(filter.unwrap_or("deepseek")));
        };
        Self::from_row(dir, &settings, i)
    }

    fn from_row(dir: &Path, settings: &Value, i: usize) -> Result<Self, String> {
        let row = &settings["AiProviders"][i];
        let account = Account::from_row(row, selected(settings, None) == Some(i));
        let mut config = Self::preset(account.provider);
        config.name = account.name.clone();
        if config.provider == "custom" {
            config.protocol = Protocol::parse(text(row, "Protocol"));
            config.endpoint = text(row, "BaseUrl").into();
        }
        let primary = primary_model(row);
        let legacy = ["AiDecisionModel", "AiModel"]
            .iter()
            .map(|k| text(settings, k))
            .find(|s| !s.is_empty())
            .filter(|_| account.active);
        if let Some(model) = primary.or(legacy) {
            config.model = model.into();
        }
        let secrets = load_secrets(dir)?;
        config.api_key = text(row, "ApiKey").into();
        if config.api_key.is_empty()
            && let Some(id) = secret_id(&secrets, text(row, "Id"))
        {
            let cipher = text(&secrets["Items"], id);
            if !cipher.is_empty() {
                config.api_key = decrypt(cipher).unwrap_or_default();
            }
        }
        config.revision = Some(revision(row, &secrets));
        config.health = account.health;
        config.saved = Some(account);
        Ok(config)
    }
}

fn encrypt(plain: &str) -> Result<String, String> {
    dpapi(plain.as_bytes(), true)
        .map(|bytes| STANDARD.encode(bytes))
        .ok_or_else(|| tr!("Windows 无法加密密钥，未保存更改").into())
}

fn decrypt(cipher: &str) -> Option<String> {
    let bytes = STANDARD.decode(cipher).ok()?;
    String::from_utf8(dpapi(&bytes, false)?).ok()
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], protect: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    fn blob(data: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
        Some(CRYPT_INTEGER_BLOB {
            cbData: data.len().try_into().ok()?,
            pbData: data.as_ptr().cast_mut(),
        })
    }
    let input = blob(bytes)?;
    let entropy = blob(b"DashaoHuo.ApiKey.v1")?;
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI reads both input buffers synchronously and allocates the result
    // with LocalAlloc. Never permit interactive prompts or machine scope.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                windows_sys::core::w!("DashaoHuo API key"),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = buffer.to_vec();
        if !protect {
            for byte in buffer {
                std::ptr::write_volatile(byte, 0);
            }
        }
        LocalFree(output.pbData.cast());
        (!result.is_empty()).then_some(result)
    }
}

#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

fn update_key(secrets: &mut Value, id: &str, key: &str) -> Result<(), String> {
    let existing = secret_id(secrets, id).unwrap_or(id).to_owned();
    let cipher = text(&secrets["Items"], &existing);
    if key.is_empty() {
        // A blank field may mean an unreadable key on another account.
        if !cipher.is_empty() && decrypt(cipher).is_none() {
            return Err(tr!("原密钥无法解密，需重新填写后保存").into());
        }
        secrets["Items"]
            .as_object_mut()
            .ok_or(bad_secrets())?
            .remove(&existing);
    } else if decrypt(cipher).as_deref() != Some(key) {
        secrets["Items"][existing] = json!(encrypt(key)?);
    }
    Ok(())
}

fn remove_plaintext(settings: &mut Value, secrets: &mut Value) -> Result<(), String> {
    let legacy = settings
        .as_object_mut()
        .ok_or(bad_settings())?
        .remove("AiApiKey");
    if let Some(value) = legacy.filter(|v| !v.is_null()) {
        let key = value.as_str().ok_or(bad_settings())?.trim();
        if !key.is_empty() && secret_id(secrets, "default").is_none() {
            update_key(secrets, "default", key)?;
        }
    }
    for row in settings["AiProviders"]
        .as_array_mut()
        .ok_or(bad_settings())?
    {
        if let Some(value) = row.as_object_mut().ok_or(bad_settings())?.remove("ApiKey")
            && let Some(key) = value.as_str().map(str::trim).filter(|s| !s.is_empty())
        {
            update_key(secrets, text(row, "Id"), key)?;
        }
    }
    Ok(())
}

impl Config {
    fn saved_index(&self, settings: &Value, secrets: &Value) -> Result<Option<usize>, String> {
        let Some(saved) = &self.saved else {
            return Ok(None);
        };
        settings["AiProviders"]
            .as_array()
            .ok_or(bad_settings())?
            .iter()
            .position(|row| {
                text(row, "Id") == saved.id && Some(revision(row, secrets)) == self.revision
            })
            .map(Some)
            .ok_or_else(|| tr!("账号已被修改或移除，请重新读取").into())
    }

    fn merge(&self, settings: &mut Value, secrets: &mut Value) -> Result<(), String> {
        let preset = Self::preset(&self.provider);
        let custom = self.provider == "custom";
        let endpoint = self.endpoint.trim().trim_end_matches('/');
        let model = self.model.trim();
        let key = self.api_key.trim();
        let name = self.name.trim();
        if name.chars().any(char::is_control)
            || name.chars().count() > 80
            || (!key.is_empty() && (key == name || (key.len() >= 6 && name.contains(key))))
        {
            return Err(tr!("请检查账号名称，密钥只能填在密钥栏").into());
        }
        if !custom
            && (self.provider != preset.provider
                || self.protocol != preset.protocol
                || endpoint != preset.endpoint)
        {
            return Err(tr!("预设的服务地址与协议不可更改").into());
        }
        if endpoint.is_empty() || model.is_empty() {
            return Err(tr!("请填写服务地址和模型名称").into());
        }
        if endpoint.contains(['@', '?', '#', '\\'])
            || endpoint.chars().any(char::is_whitespace)
            || key.chars().any(char::is_control)
            || model.chars().any(char::is_control)
            || (!key.is_empty()
                && (model == key
                    || (key.len() >= 6 && (endpoint.contains(key) || model.contains(key)))))
        {
            return Err(tr!("请检查服务地址、模型和密钥，密钥只能填在密钥栏").into());
        }
        let saved_index = self.saved_index(settings, secrets)?;
        remove_plaintext(settings, secrets)?;
        let preset_index = selected(settings, Some(&self.provider));
        let rows = settings["AiProviders"]
            .as_array_mut()
            .ok_or(bad_settings())?;
        // Endpoint equality never implies account identity. A changed address
        // gets its own identity so a failed save cannot redirect a stored key.
        let rotate = self.saved.as_ref().is_some_and(|saved| {
            saved.provider != self.provider || (custom && saved.endpoint != endpoint)
        });
        let index = saved_index.or(if custom { None } else { preset_index });
        let i = if let Some(index) = index.filter(|_| !rotate) {
            index
        } else {
            let mut id = self.provider.clone();
            let mut counter = 1;
            while rows
                .iter()
                .any(|row| text(row, "Id").eq_ignore_ascii_case(&id))
                || secret_id(secrets, &id).is_some()
            {
                counter += 1;
                id = format!("{}-{counter}", self.provider);
            }
            if let Some(index) = index {
                update_key(secrets, text(&rows[index], "Id"), "")?;
                rows[index]["Id"] = json!(id);
                index
            } else {
                rows.push(json!({"Id":id}));
                rows.len() - 1
            }
        };
        let row = &mut rows[i];
        let id = text(row, "Id").to_owned();
        // Like the WPF build, an unnamed account stores its generated id
        // rather than a localized label, so the file stays language-neutral.
        row["Name"] = json!(if name.is_empty() { id.as_str() } else { name });
        update_key(secrets, &id, key)?;
        let mut models = row["Models"].as_array().cloned().unwrap_or_default();
        models.retain(|m| m.as_str().is_none_or(|s| s.trim() != model));
        models.insert(0, json!(model));
        row["Models"] = Value::Array(models);
        row["Mode"] = json!(if custom { "Custom" } else { "Preset" });
        row["PresetId"] = json!(if custom { "" } else { &self.provider });
        row["BaseUrl"] = json!(endpoint);
        row["Protocol"] = json!(self.protocol.key());
        row["Health"] = json!(match self.health {
            Health::Unknown => "Unknown",
            Health::Ok => "Ok",
            Health::Failed => "Failed",
        });
        row["LastError"] = json!("");
        settings["AiActiveId"] = json!(id);
        settings["AiDecisionProviderId"] = json!(id);
        settings["AiDecisionModel"] = json!(model);
        Ok(())
    }

    fn write(&self, dir: &Path) -> Result<(), String> {
        Self::persist(dir, |settings, secrets| self.merge(settings, secrets))
    }

    fn remove_from(&self, dir: &Path) -> Result<(), String> {
        let saved = self.saved.as_ref().ok_or(tr!("账号尚未保存"))?;
        Self::persist(dir, |settings, secrets| {
            let active = selected(settings, None);
            let i = self
                .saved_index(settings, secrets)?
                .ok_or(tr!("账号尚未保存"))?;
            let rows = settings["AiProviders"]
                .as_array_mut()
                .ok_or(bad_settings())?;
            rows.remove(i);
            if rows.is_empty() {
                // Otherwise an old single-provider file would resurrect this account.
                for field in [
                    "AiName",
                    "AiBaseUrl",
                    "AiModel",
                    "AiModels",
                    "AiApiKey",
                    "AiProtocol",
                ] {
                    settings
                        .as_object_mut()
                        .ok_or(bad_settings())?
                        .remove(field);
                }
            }
            if active == Some(i) || active.is_none() {
                settings["AiDecisionProviderId"] = json!("");
                let next = selected(settings, None).map(|j| &settings["AiProviders"][j]);
                let id = next.map(|r| text(r, "Id")).unwrap_or_default().to_owned();
                let model = next.and_then(primary_model).unwrap_or_default().to_owned();
                settings["AiActiveId"] = json!(id);
                settings["AiDecisionProviderId"] = json!(id);
                settings["AiDecisionModel"] = json!(model);
            }
            remove_plaintext(settings, secrets)?;
            update_key(secrets, &saved.id, "")
        })
    }

    fn persist(
        dir: &Path,
        edit: impl FnOnce(&mut Value, &mut Value) -> Result<(), String>,
    ) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|_| tr!("无法创建设置目录"))?;
        let mut config_file = Staged::new(dir, "settings.json")?;
        let mut settings = load_settings(dir)?;
        let original = load_secrets(dir)?;
        let mut secrets = original.clone();
        edit(&mut settings, &mut secrets)?;
        config_file.write(&settings)?;
        if original == secrets {
            return config_file.publish();
        }
        let mut secret_file = Staged::new(dir, "secrets.dat")?;
        secret_file.write(&secrets)?;
        secret_file.publish()?;
        if let Err(error) = config_file.publish() {
            // Restore only our own ciphertext, never overwrite another edit.
            if load_secrets(dir)? == secrets {
                let mut rollback = Staged::new(dir, "secrets.dat")?;
                rollback.write(&original)?;
                rollback.publish()?;
            }
            return Err(error);
        }
        Ok(())
    }
}

struct Staged {
    path: PathBuf,
    dest: PathBuf,
    file: Option<fs::File>,
    published: bool,
}

impl Staged {
    fn new(dir: &Path, name: &str) -> Result<Self, String> {
        let path = dir.join(format!("{name}.tmp"));
        let file = fs::File::create_new(&path)
            .map_err(|_| tr!("无法创建临时设置文件，可能有未完成的更改"))?;
        Ok(Self {
            path,
            dest: dir.join(name),
            file: Some(file),
            published: false,
        })
    }

    fn write(&mut self, value: &Value) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(value).map_err(|_| tr!("无法生成设置"))?;
        let mut file = self.file.take().ok_or(tr!("无法打开临时设置文件"))?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| tr!("无法写入设置").into())
    }

    fn publish(mut self) -> Result<(), String> {
        fs::rename(&self.path, &self.dest).map_err(|_| tr!("无法保存 AI 设置"))?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.published {
            drop(self.file.take());
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("ai-config-{}-{label}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        for name in ["settings.json", "secrets.dat"] {
            if dir.join(name).exists() {
                fs::remove_file(dir.join(name)).unwrap();
            }
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn active_provider_and_locked_protocol_match_wpf_and_preserve_others() {
        let dir = isolated("active");
        let old = json!({"Id":"a", "Mode":"Custom", "BaseUrl":DEEPSEEK, "Protocol":"responses", "Models":["alt"]});
        let settings = json!({"AiProviders":[old, {
            "Id":"B", "Name":"我的模型", "PresetId":"Gemini", "BaseUrl":"https://old.invalid",
            "Protocol":"chat", "Models":[" ","first","other"], "Extra":42
        }], "AiDecisionProviderId":"B", "Theme":"Light", "AiSendFullPaths":false});
        fs::write(dir.join("settings.json"), format!("\u{feff}{settings}")).unwrap();
        let mut config = Config::read(&dir, None).unwrap();
        assert_eq!(config.endpoint, GEMINI);
        assert_eq!(config.protocol, Protocol::Gemini);
        assert_eq!(config.model, "first");
        config.model = "other".into();
        config.write(&dir).unwrap();
        let value = load_settings(&dir).unwrap();
        assert_eq!(value["AiProviders"][0], old);
        assert_eq!(value["AiProviders"][1]["Extra"], 42);
        assert_eq!(
            value["AiProviders"][1]["Models"],
            json!(["other", " ", "first"])
        );
        assert_eq!(value["AiActiveId"], "B");
        assert_eq!(value["Theme"], "Light");
        assert_eq!(value["AiSendFullPaths"], false);
        assert_eq!(
            Config::read(&dir, Some("custom")).unwrap().protocol,
            Protocol::Responses
        );
        assert!(!dir.join("secrets.dat").exists());
        cleanup(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn legacy_fields_migrate_without_plaintext_or_cross_provider_keys() {
        let dir = isolated("legacy");
        let original = json!({"AiBaseUrl":"https://example.invalid/v1", "AiModel":"example",
            "AiProtocol":"claude", "AiApiKey":"fixture-旧"});
        fs::write(dir.join("settings.json"), original.to_string()).unwrap();
        let config = Config::read(&dir, None).unwrap();
        assert_eq!(config.protocol, Protocol::Anthropic);
        assert_eq!(config.api_key, "fixture-旧");
        let mut next = Config::read(&dir, Some("deepseek")).unwrap();
        assert!(next.api_key.is_empty());
        next.api_key = "fixture-other".into();
        next.write(&dir).unwrap();
        for file in ["settings.json", "secrets.dat"] {
            assert!(
                !fs::read_to_string(dir.join(file))
                    .unwrap()
                    .contains("fixture-")
            );
        }
        assert_eq!(Config::read(&dir, None).unwrap().api_key, next.api_key);
        assert_eq!(
            Config::read(&dir, Some("custom")).unwrap().api_key,
            config.api_key
        );
        next.api_key.clear();
        next.write(&dir).unwrap();
        assert!(Config::read(&dir, None).unwrap().api_key.is_empty());
        assert_eq!(
            Config::read(&dir, Some("custom")).unwrap().api_key,
            config.api_key
        );
        cleanup(&dir);
    }

    #[test]
    fn changes_target_saved_id_and_do_not_resurrect_deleted_accounts() {
        let dir = isolated("accounts");
        let url = "https://example.invalid/v1";
        fs::write(
            dir.join("settings.json"),
            json!({"AiName":"First","AiBaseUrl":url,"AiModel":"one","Theme":"Light"}).to_string(),
        )
        .unwrap();
        let mut next = Editor::read(&dir, Choice::NewCustom).unwrap().config;
        next.name = "Second".into();
        next.model = "two".into();
        next.endpoint = url.into();
        next.write(&dir).unwrap();
        let editor = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(editor.accounts.len(), 2);
        assert_eq!(editor.config.name, "Second");
        let mut first = Editor::read(&dir, Choice::Saved("default".into()))
            .unwrap()
            .config;
        first.name = "Work".into();
        first.model = "primary".into();
        first.write(&dir).unwrap();
        let saved = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(saved.config.name, "Work");
        assert_eq!(saved.config.account().unwrap().id, "default");
        assert_eq!(saved.accounts[1].model, "two");
        assert!(first.remove_from(&dir).is_err());
        saved.config.remove_from(&dir).unwrap();
        assert!(saved.config.write(&dir).is_err());
        let active = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(active.config.name, "Second");
        assert_eq!(load_settings(&dir).unwrap()["AiDecisionModel"], "two");
        active.config.remove_from(&dir).unwrap();
        let empty = load_settings(&dir).unwrap();
        assert_eq!(empty["AiProviders"], json!([]));
        assert_eq!(empty["AiActiveId"], "");
        assert_eq!(empty["Theme"], "Light");
        cleanup(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn same_endpoint_accounts_keep_separate_dpapi_entries() {
        let dir = isolated("same-endpoint");
        for name in ["work", "home"] {
            let mut account = Config::preset("custom");
            account.name = name.into();
            account.model = "tiny".into();
            account.endpoint = "https://example.invalid/v1".into();
            account.api_key = format!("fixture-{name}");
            account.write(&dir).unwrap();
        }
        let current = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(current.config.api_key, "fixture-home");
        let first = Editor::read(&dir, Choice::Saved(current.accounts[0].id.clone()))
            .unwrap()
            .config;
        assert_eq!(first.api_key, "fixture-work");
        first.remove_from(&dir).unwrap();
        assert_eq!(
            load_secrets(&dir).unwrap()["Items"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(Config::read(&dir, None).unwrap().api_key, "fixture-home");
        cleanup(&dir);
    }

    #[test]
    fn moving_an_account_replaces_the_row_and_rejects_stale_protocol_changes() {
        let dir = isolated("move-account");
        let mut custom = Config::preset("custom");
        custom.endpoint = "https://example.invalid/v1".into();
        custom.model = "tiny".into();
        custom.write(&dir).unwrap();
        let old = Config::read(&dir, None).unwrap();
        let mut edit = old.clone();
        edit.protocol = Protocol::Responses;
        edit.write(&dir).unwrap();
        assert!(old.write(&dir).is_err());
        assert!(old.remove_from(&dir).is_err());
        let mut fresh = Config::read(&dir, None).unwrap();
        fresh.endpoint = "https://new.invalid/v1".into();
        fresh.write(&dir).unwrap();
        let active = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(active.accounts.len(), 1);
        assert_eq!(active.config.endpoint, fresh.endpoint);
        assert_eq!(active.config.protocol, Protocol::Responses);
        assert_ne!(active.accounts[0].id, old.account().unwrap().id);
        cleanup(&dir);
    }

    #[test]
    fn unreadable_key_and_invalid_store_are_not_overwritten() {
        let dir = isolated("corrupt");
        let config = Config::default();
        config.write(&dir).unwrap();
        let file = dir.join("secrets.dat");
        for data in [r#"{"Version":1,"Items":{"DeepSeek":"not-base64"}}"#, "{bad"] {
            fs::write(&file, data).unwrap();
            assert!(config.write(&dir).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), data);
        }
        cleanup(&dir);
    }

    #[test]
    fn default_account_names_stay_language_neutral() {
        use crate::i18n::{Lang, set_lang};
        let dir = isolated("default-name");
        let mut custom = Config::preset("custom");
        assert!(custom.name.is_empty());
        assert_eq!(custom.display_name(), "自定义");
        custom.endpoint = "https://example.invalid/v1".into();
        custom.model = "tiny".into();
        custom.write(&dir).unwrap();
        let row = &load_settings(&dir).unwrap()["AiProviders"][0];
        assert_eq!(row["Id"], "custom");
        assert_eq!(row["Name"], "custom");
        let editor = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(editor.config.editable_name(), "");
        assert_eq!(editor.accounts[0].display_name(), "自定义");
        set_lang(Lang::En);
        assert_eq!(editor.config.display_name(), "Custom");
        assert_eq!(editor.accounts[0].display_name(), "Custom");
        set_lang(Lang::Zh);
        // A name the user typed is shown and kept as typed.
        let mut named = Editor::read(&dir, Choice::Active).unwrap().config;
        named.name = "Work".into();
        named.write(&dir).unwrap();
        let editor = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(editor.accounts.len(), 1);
        assert_eq!(editor.config.display_name(), "Work");
        assert_eq!(editor.config.editable_name(), "Work");
        assert_eq!(editor.accounts[0].name, "Work");
        // A localized default persisted by an older build is still shown in
        // the current language instead of being frozen.
        let mut legacy = Editor::read(&dir, Choice::Active).unwrap().config;
        legacy.name = "自定义".into();
        legacy.write(&dir).unwrap();
        let editor = Editor::read(&dir, Choice::Active).unwrap();
        assert_eq!(editor.accounts.len(), 1);
        assert_eq!(editor.config.editable_name(), "");
        assert_eq!(editor.config.display_name(), "自定义");
        set_lang(Lang::En);
        assert_eq!(editor.config.display_name(), "Custom");
        set_lang(Lang::Zh);
        cleanup(&dir);
    }
}
