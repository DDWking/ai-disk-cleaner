use super::*;
use crate::theme::Theme;
use dashao_huo::i18n::{self, Lang};
use dashao_huo::tr;
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const PREFERENCE_FILE: &str = "rust-preferences.json";
const SETTINGS_FILE: &str = "settings.json";

fn format_error() -> String {
    tr!("设置文件格式错误，未覆盖").to_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Values {
    background: bool,
    request_admin: bool,
    lang: Lang,
    theme: Theme,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            background: false,
            request_admin: true,
            lang: Lang::Zh,
            theme: Theme::Light,
        }
    }
}

/// A setting change is saved to the same file the original application reads:
/// the admin preference lives in settings.json, while background snapshots are
/// Rust-only and stay in rust-preferences.json.
#[derive(Clone, Copy)]
enum Change {
    Background(bool),
    RequestAdmin(bool),
    Language(Lang),
}

struct Loaded {
    values: Values,
    error: Option<String>,
}

pub struct Preferences {
    pub background: bool,
    pub request_admin: bool,
    pub lang: Lang,
    pub theme: Theme,
    pub admin: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub start_allowed: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            background: false,
            request_admin: true,
            lang: Lang::Zh,
            theme: Theme::Light,
            admin: false,
            busy: false,
            error: None,
            start_allowed: false,
        }
    }
}

fn directory() -> Result<PathBuf, String> {
    match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => Ok(PathBuf::from(dir.trim())),
        Err(env::VarError::NotUnicode(_)) => Err(tr!("配置目录路径无效").to_owned()),
        _ => env::var_os("APPDATA")
            .filter(|s| !s.is_empty())
            .map(|path| PathBuf::from(path).join("DashaoHuo"))
            .ok_or_else(|| tr!("找不到配置目录").to_owned()),
    }
}

fn read_object(path: &Path) -> Result<Value, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = std::str::from_utf8(&bytes).map_err(|_| format_error())?;
            serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
                .ok()
                .filter(Value::is_object)
                .ok_or_else(format_error)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(_) => Err(tr!("设置读取失败").to_owned()),
    }
}

fn write_object(path: &Path, value: &Value) -> Result<(), String> {
    use std::io::Write;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .ok_or_else(|| tr!("无法保存设置").to_owned())?;
    fs::create_dir_all(dir).map_err(|_| tr!("无法创建配置目录").to_owned())?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| tr!("无法保存设置").to_owned())?;
    let temp = dir.join(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| tr!("无法生成设置").to_owned())?;
    let mut file = fs::File::create_new(&temp).map_err(|_| tr!("无法写入设置").to_owned())?;
    let written = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    if written.is_err() || fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(tr!("无法保存设置").to_owned());
    }
    Ok(())
}

fn read_background(dir: &Path) -> Result<bool, String> {
    let data = read_object(&dir.join(PREFERENCE_FILE))?;
    Ok(data["background"].as_bool().unwrap_or_default())
}

fn save_background(dir: &Path, enabled: bool) -> Result<(), String> {
    let path = dir.join(PREFERENCE_FILE);
    let mut data = read_object(&path)?;
    data["background"] = Value::Bool(enabled);
    write_object(&path, &data)
}

fn read_admin(dir: &Path) -> Result<bool, String> {
    let settings = read_object(&dir.join(SETTINGS_FILE))?;
    match settings.get("RequestAdminOnStartup") {
        None => Ok(true),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format_error()),
    }
}

/// Validates the fields this build writes back (`RequestAdminOnStartup`,
/// `Lang`, `Theme`) before a toggle rewrites the shared file, so a value that
/// would be silently dropped or misread is reported instead of overwritten.
/// Other fields are kept verbatim and are not type-checked here.
fn validate_settings(settings: &Value) -> Result<(), String> {
    if settings
        .get("RequestAdminOnStartup")
        .is_some_and(|value| !value.is_boolean())
    {
        return Err(format_error());
    }
    if settings
        .get("Lang")
        .is_some_and(|value| parse_lang(value).is_none())
    {
        return Err(format_error());
    }
    if settings
        .get("Theme")
        .is_some_and(|value| !matches!(value, Value::String(text) if Theme::parse(text).is_some()))
    {
        return Err(format_error());
    }
    Ok(())
}

fn save_admin(dir: &Path, enabled: bool) -> Result<(), String> {
    let path = dir.join(SETTINGS_FILE);
    let mut settings = read_object(&path)?;
    validate_settings(&settings)?;
    settings["RequestAdminOnStartup"] = Value::Bool(enabled);
    write_object(&path, &settings)
}

/// Interface language. The original application stores `Lang` as a number
/// (Zh = 0, En = 1); hand-edited or previously migrated files may use the enum
/// names, which are accepted on read and normalized to numbers on write.
fn parse_lang(value: &Value) -> Option<Lang> {
    match value {
        Value::Number(number) => match number.as_u64() {
            Some(0) => Some(Lang::Zh),
            Some(1) => Some(Lang::En),
            _ => None,
        },
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "zh" => Some(Lang::Zh),
            "en" => Some(Lang::En),
            _ => None,
        },
        _ => None,
    }
}

fn read_lang(dir: &Path) -> Result<Lang, String> {
    let settings = read_object(&dir.join(SETTINGS_FILE))?;
    match settings.get("Lang") {
        None => Ok(Lang::Zh),
        Some(value) => parse_lang(value).ok_or_else(format_error),
    }
}

fn save_lang(dir: &Path, lang: Lang) -> Result<(), String> {
    let path = dir.join(SETTINGS_FILE);
    let mut settings = read_object(&path)?;
    validate_settings(&settings)?;
    settings["Lang"] = Value::Number(
        match lang {
            Lang::Zh => 0,
            Lang::En => 1,
        }
        .into(),
    );
    write_object(&path, &settings)
}

fn read_theme(dir: &Path) -> Result<Theme, String> {
    let settings = read_object(&dir.join(SETTINGS_FILE))?;
    match settings.get("Theme") {
        None => Ok(Theme::Light),
        Some(Value::String(text)) => Theme::parse(text).ok_or_else(format_error),
        Some(_) => Err(format_error()),
    }
}

/// Used before the window exists. An unreadable file keeps the original
/// defaults (elevation requested, Chinese UI, light theme) instead of silently
/// lowering the process privilege or changing the language. Only the light
/// theme is available today, so a stored Dark value resolves to Light without
/// rewriting the file.
pub(crate) fn startup_ui() -> (Lang, Theme) {
    let Ok(dir) = directory() else {
        return (Lang::Zh, Theme::Light);
    };
    let lang = read_lang(&dir).unwrap_or_default();
    let theme = read_theme(&dir)
        .map(Theme::effective)
        .unwrap_or(Theme::Light);
    (lang, theme)
}

/// Used before the window exists; an unreadable file keeps the original default
/// (request elevation) instead of silently lowering the process privilege.
pub(crate) fn request_admin() -> bool {
    directory()
        .ok()
        .and_then(|dir| read_admin(&dir).ok())
        .unwrap_or(true)
}

fn preferences_in(dir: &Path, change: Option<Change>) -> Loaded {
    let mut values = Values::default();
    let mut error = None;
    let mut fail = |message: String| {
        if error.is_none() {
            error = Some(message);
        }
    };
    match read_background(dir) {
        Ok(background) => values.background = background,
        Err(message) => fail(message),
    }
    match read_admin(dir) {
        Ok(request_admin) => values.request_admin = request_admin,
        Err(message) => fail(message),
    }
    match read_lang(dir) {
        Ok(lang) => values.lang = lang,
        Err(message) => fail(message),
    }
    match read_theme(dir) {
        Ok(theme) => values.theme = theme.effective(),
        Err(message) => fail(message),
    }
    match change {
        Some(Change::Background(enabled)) => match save_background(dir, enabled) {
            Ok(()) => values.background = enabled,
            Err(message) => fail(message),
        },
        Some(Change::RequestAdmin(enabled)) => match save_admin(dir, enabled) {
            Ok(()) => values.request_admin = enabled,
            Err(message) => fail(message),
        },
        Some(Change::Language(lang)) => match save_lang(dir, lang) {
            Ok(()) => values.lang = lang,
            Err(message) => fail(message),
        },
        None => (),
    }
    Loaded { values, error }
}

fn preferences(change: Option<Change>) -> Loaded {
    match directory() {
        Ok(dir) => preferences_in(&dir, change),
        Err(error) => Loaded {
            values: Values::default(),
            error: Some(error),
        },
    }
}

impl Browser {
    pub fn load_preferences(&mut self, auto: bool, cx: &mut Context<Self>) {
        self.prefs.start_allowed = auto;
        self.prefs.admin = dashao_huo::shell::is_admin();
        self.update_preferences(None, cx);
    }
    pub fn toggle_background(&mut self, cx: &mut Context<Self>) {
        if self.prefs.busy {
            return;
        }
        self.prefs.start_allowed = true;
        self.update_preferences(Some(Change::Background(!self.prefs.background)), cx);
    }
    pub fn toggle_request_admin(&mut self, cx: &mut Context<Self>) {
        if self.prefs.busy {
            return;
        }
        self.update_preferences(Some(Change::RequestAdmin(!self.prefs.request_admin)), cx);
    }
    /// Switching language is applied only after the file is written: a failed
    /// write never leaves the interface in a language that was not persisted.
    pub fn set_language(&mut self, lang: Lang, cx: &mut Context<Self>) {
        if self.prefs.busy || self.prefs.lang == lang {
            return;
        }
        self.update_preferences(Some(Change::Language(lang)), cx);
    }
    fn update_preferences(&mut self, change: Option<Change>, cx: &mut Context<Self>) {
        if self.prefs.busy {
            return;
        }
        self.prefs.busy = true;
        let job = cx
            .background_executor()
            .spawn(async move { preferences(change) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.prefs.busy = false;
                let was_background = this.prefs.background;
                let was_lang = this.prefs.lang;
                this.prefs.error = result.error;
                this.prefs.background = result.values.background;
                this.prefs.request_admin = result.values.request_admin;
                this.prefs.lang = result.values.lang;
                this.prefs.theme = result.values.theme;
                if this.prefs.lang != was_lang {
                    this.apply_language(cx);
                }
                if !this.prefs.background {
                    this.refresh.stop();
                } else if !was_background
                    && this.prefs.start_allowed
                    && !this.cleanup.busy()
                    && !this.page.sample()
                {
                    this.start_refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    /// Applies a language change that has already been persisted: updates the
    /// process-wide language, rebuilds stored page hints, drops the stale
    /// notice, and lets the next render refresh the search placeholder. The
    /// preferences are re-read once so any stored error is rebuilt in the new
    /// language as well.
    fn apply_language(&mut self, cx: &mut Context<Self>) {
        i18n::set_lang(self.prefs.lang);
        self.page.relocalize();
        for page in &mut self.cache {
            page.relocalize();
        }
        // Stored progress and result text were written in the previous
        // language. Drop or re-run what can be rebuilt in place; a job that is
        // still running is left alone and writes the new language on its next
        // event.
        if !self.ai.busy() {
            self.ai.status.clear();
        }
        self.cleanup.reset();
        self.duplicate_check.error = None;
        if self.keep_error.is_some() {
            self.update_keep(None, cx);
        }
        self.notice = None;
        self.update_preferences(None, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Import only what is needed: the crate root glob-imports gpui_kit, whose
    // test macro would otherwise shadow Rust's built-in #[test].
    use super::{
        Change, PREFERENCE_FILE, SETTINGS_FILE, preferences_in, read_admin, read_lang, read_theme,
    };
    use crate::theme::Theme;
    use dashao_huo::i18n::Lang;
    use serde_json::Value;
    use std::{
        env, fs,
        path::{Path, PathBuf},
    };

    fn isolated(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("prefs-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        fs::remove_dir_all(dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn inherits_request_admin_from_original_settings() {
        let dir = isolated("inherit");
        assert!(preferences_in(&dir, None).values.request_admin);
        assert!(read_admin(&dir).unwrap());

        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"Lang":"Zh","RequestAdminOnStartup":false,"AiProviders":[]}"#,
        )
        .unwrap();
        let loaded = preferences_in(&dir, None);
        assert_eq!(loaded.error, None);
        assert!(!loaded.values.request_admin);
        assert!(!read_admin(&dir).unwrap());

        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"Lang":"Zh","RequestAdminOnStartup":true}"#,
        )
        .unwrap();
        assert!(read_admin(&dir).unwrap());
        cleanup(&dir);
    }

    #[core::prelude::v1::test]
    fn toggling_admin_off_persists_and_keeps_unrelated_settings() {
        let dir = isolated("toggle");
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"Lang":"Zh","Theme":"Light","UiRev":3,"RequestAdminOnStartup":true,"AiProviders":[{"Id":"a"}]}"#,
        )
        .unwrap();
        let loaded = preferences_in(&dir, Some(Change::RequestAdmin(false)));
        assert_eq!(loaded.error, None);
        assert!(!loaded.values.request_admin);
        assert!(!read_admin(&dir).unwrap());

        let saved: Value =
            serde_json::from_slice(&fs::read(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["RequestAdminOnStartup"], Value::Bool(false));
        assert_eq!(saved["Lang"], "Zh");
        assert_eq!(saved["UiRev"], 3);
        assert_eq!(saved["AiProviders"][0]["Id"], "a");

        // Turning it back on must also be reflected for the next launch.
        let enabled = preferences_in(&dir, Some(Change::RequestAdmin(true)));
        assert_eq!(enabled.error, None);
        assert!(enabled.values.request_admin);
        assert!(read_admin(&dir).unwrap());
        cleanup(&dir);
    }

    #[core::prelude::v1::test]
    fn corrupt_settings_are_reported_and_never_overwritten() {
        for raw in [
            "{\"RequestAdminOnStartup\":false",
            "[]",
            "{\"RequestAdminOnStartup\":\"no\"}",
            "not json",
            "{\"Lang\":7}",
            "{\"Theme\":\"Blue\"}",
            "{\"Lang\":\"En\",\"Theme\":1}",
        ] {
            let dir = isolated("corrupt-settings");
            fs::write(dir.join(SETTINGS_FILE), raw).unwrap();
            let loaded = preferences_in(&dir, None);
            assert!(loaded.values.request_admin, "default stays enabled");
            assert!(loaded.error.is_some(), "corruption must be reported");
            let failed = preferences_in(&dir, Some(Change::RequestAdmin(false)));
            assert!(failed.error.is_some());
            assert!(failed.values.request_admin);
            assert_eq!(fs::read(dir.join(SETTINGS_FILE)).unwrap(), raw.as_bytes());
            cleanup(&dir);
        }
    }

    #[core::prelude::v1::test]
    fn background_preference_round_trips_and_bad_file_is_preserved() {
        let dir = isolated("background");
        assert!(!preferences_in(&dir, None).values.background);
        let enabled = preferences_in(&dir, Some(Change::Background(true)));
        assert_eq!(enabled.error, None);
        assert!(enabled.values.background);
        assert!(preferences_in(&dir, None).values.background);

        let raw = "{broken";
        fs::write(dir.join(PREFERENCE_FILE), raw).unwrap();
        let loaded = preferences_in(&dir, None);
        assert!(!loaded.values.background);
        assert!(loaded.error.is_some());
        let failed = preferences_in(&dir, Some(Change::Background(true)));
        assert!(failed.error.is_some());
        assert_eq!(fs::read(dir.join(PREFERENCE_FILE)).unwrap(), raw.as_bytes());
        cleanup(&dir);
    }

    #[core::prelude::v1::test]
    fn inherits_language_and_theme_from_original_settings() {
        let dir = isolated("ui-inherit");
        let loaded = preferences_in(&dir, None);
        assert_eq!(loaded.error, None);
        assert_eq!(loaded.values.lang, Lang::Zh);
        assert_eq!(loaded.values.theme, Theme::Light);

        // The original application writes Lang as a number and Theme as a name.
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"Lang":1,"Theme":"Light","RequestAdminOnStartup":true}"#,
        )
        .unwrap();
        assert_eq!(read_lang(&dir).unwrap(), Lang::En);
        assert_eq!(read_theme(&dir).unwrap(), Theme::Light);
        let loaded = preferences_in(&dir, None);
        assert_eq!(loaded.error, None);
        assert_eq!(loaded.values.lang, Lang::En);

        // Enum names in old/hand-edited files are accepted on read.
        fs::write(dir.join(SETTINGS_FILE), r#"{"Lang":"en","Theme":"Light"}"#).unwrap();
        assert_eq!(read_lang(&dir).unwrap(), Lang::En);
        assert_eq!(read_theme(&dir).unwrap(), Theme::Light);

        // Dark is readable but unavailable, so it resolves to the light theme.
        fs::write(dir.join(SETTINGS_FILE), r#"{"Lang":0,"Theme":"Dark"}"#).unwrap();
        assert_eq!(read_theme(&dir).unwrap(), Theme::Dark);
        let loaded = preferences_in(&dir, None);
        assert_eq!(loaded.error, None);
        assert_eq!(loaded.values.theme, Theme::Light);

        // Unknown values are reported and fall back to defaults.
        for raw in [
            r#"{"Lang":7}"#,
            r#"{"Lang":"fr"}"#,
            r#"{"Theme":"Blue"}"#,
            r#"{"Theme":1}"#,
        ] {
            fs::write(dir.join(SETTINGS_FILE), raw).unwrap();
            let loaded = preferences_in(&dir, None);
            assert!(loaded.error.is_some(), "{raw} must be reported");
            assert_eq!(loaded.values.lang, Lang::Zh);
            assert_eq!(loaded.values.theme, Theme::Light);
        }
        cleanup(&dir);
    }

    #[core::prelude::v1::test]
    fn changing_language_persists_and_keeps_other_settings() {
        let dir = isolated("ui-save");
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"Lang":0,"Theme":"Dark","UiRev":3,"RequestAdminOnStartup":false,"AiProviders":[{"Id":"a"}]}"#,
        )
        .unwrap();
        let loaded = preferences_in(&dir, Some(Change::Language(Lang::En)));
        assert_eq!(loaded.error, None);
        assert_eq!(loaded.values.lang, Lang::En);
        assert_eq!(loaded.values.theme, Theme::Light);
        assert!(!loaded.values.request_admin);

        let saved: Value =
            serde_json::from_slice(&fs::read(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["Lang"], 1);
        assert_eq!(saved["Theme"], "Dark");
        assert_eq!(saved["UiRev"], 3);
        assert_eq!(saved["RequestAdminOnStartup"], Value::Bool(false));
        assert_eq!(saved["AiProviders"][0]["Id"], "a");
        assert_eq!(read_lang(&dir).unwrap(), Lang::En);

        // Switching back writes 0 and keeps the same unrelated fields.
        let back = preferences_in(&dir, Some(Change::Language(Lang::Zh)));
        assert_eq!(back.error, None);
        assert_eq!(back.values.lang, Lang::Zh);
        let saved: Value =
            serde_json::from_slice(&fs::read(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["Lang"], 0);
        assert_eq!(saved["Theme"], "Dark");
        cleanup(&dir);
    }

    #[core::prelude::v1::test]
    fn corrupt_language_or_theme_blocks_language_save() {
        for raw in [
            r#"{"Lang":7}"#,
            r#"{"Lang":null}"#,
            r#"{"Theme":"Blue"}"#,
            r#"{"Lang":0,"Theme":1}"#,
        ] {
            let dir = isolated("ui-corrupt");
            fs::write(dir.join(SETTINGS_FILE), raw).unwrap();
            let loaded = preferences_in(&dir, Some(Change::Language(Lang::En)));
            assert!(loaded.error.is_some(), "{raw} must be reported");
            assert_eq!(loaded.values.lang, Lang::Zh);
            assert_eq!(fs::read(dir.join(SETTINGS_FILE)).unwrap(), raw.as_bytes());
            cleanup(&dir);
        }
    }
}
