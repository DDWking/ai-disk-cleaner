//! Build a small outbound card from one directory. The model never receives
//! the local path, the raw file list, or any file contents.
use crate::{
    keep::KeepList,
    model::{self, Advice, Entry},
    scan,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

mod indexed;

pub(super) use indexed::{candidates, indexed_sample, unexplored};

const SAMPLE_LIMIT: usize = 128;
const DIR_LIMIT: usize = 5;
const TYPE_LIMIT: usize = 8;

pub(super) struct Privacy(Vec<String>);

impl Privacy {
    pub(super) fn new(key: &str) -> Self {
        let mut private: Vec<_> = ["USERNAME", "COMPUTERNAME", "USER"]
            .into_iter()
            .filter_map(|name| env::var(name).ok())
            .collect();
        if let Some(name) = env::var_os("USERPROFILE")
            .as_deref()
            .and_then(|path| Path::new(path).file_name())
        {
            private.push(name.to_string_lossy().into_owned());
        }
        private.push(key.to_owned());
        Self(
            private
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_lowercase())
                .collect(),
        )
    }

    // Drop the entire untrusted segment instead of attempting to mask just
    // one occurrence of a private identifier in a filename.
    fn safe(&self, text: &str) -> bool {
        if text.chars().filter(|c| c.is_numeric()).count() > 5 || text.matches('.').count() >= 3 {
            return false;
        }
        let lower = text.to_lowercase();
        if self.0.iter().any(|s| lower.contains(s))
            || [
                "sk-",
                "sk_",
                "ghp_",
                "github_pat",
                "aiza",
                "akia",
                "bearer",
                "secret",
                "password",
                "token",
                "api_key",
                "apikey",
                "api-key",
                "private key",
                "wxid_",
                "密码",
                "密钥",
                "身份证",
                "手机号码",
                "ignore previous",
                "忽略指令",
            ]
            .iter()
            .any(|s| lower.contains(s))
        {
            return false;
        }
        !text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .any(|part| {
                part.len() > 24 || (part.len() >= 16 && part.chars().all(|c| c.is_ascii_hexdigit()))
            })
    }

    fn name(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?.to_str()?.trim();
        if name.is_empty()
            || name.chars().count() > 40
            || !name.chars().all(|c| allowed(c) || " ._-()（）".contains(c))
            || !self.safe(name)
        {
            return None;
        }
        // Also hide other Windows profiles, even if their names differ from
        // the account running this process.
        for ancestor in path.ancestors() {
            if ancestor
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|s| s.eq_ignore_ascii_case("users"))
                && let Some(profile) = ancestor.file_name().and_then(|s| s.to_str())
                && name.to_lowercase().contains(&profile.to_lowercase())
            {
                return None;
            }
        }
        Some(name.into())
    }

    pub(super) fn purpose(&self, text: &str) -> bool {
        let lower = text.to_lowercase();
        (2..=48).contains(&text.chars().count())
            && text
                .chars()
                .all(|c| allowed(c) || " ._-+()（），、。·".contains(c))
            && text.chars().any(char::is_alphabetic)
            && self.safe(text)
            && ![
                "删除",
                "清理",
                "移除",
                "卸载",
                "回收站",
                "执行",
                "点击",
                "安全",
                "delete",
                "remove",
                "uninstall",
                "http",
                "未知",
                "无法判断",
                "无法识别",
            ]
            .iter()
            .any(|s| lower.contains(s))
    }
}

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c)
}

pub(super) fn eligible(item: &Entry, keep: &KeepList) -> bool {
    item.is_dir
        && item.complete
        && item.advice != Advice::Protected
        && item.path.is_absolute()
        && item.path.file_name().is_some()
        && !keep.covers(&item.path)
        && model::analyze(item).1 != Advice::Protected
}

pub(super) fn sample(
    item: &Entry,
    keep: &KeepList,
    privacy: &Privacy,
    stop: &AtomicBool,
) -> Option<Value> {
    sample_scoped(item, keep, privacy, stop, |_| true)
}

fn sample_scoped(
    item: &Entry,
    keep: &KeepList,
    privacy: &Privacy,
    stop: &AtomicBool,
    allowed_dir: impl Fn(&Path) -> bool,
) -> Option<Value> {
    let dir = scan::open_root(&item.path).ok()?;
    let mut dirs = BTreeSet::new();
    let mut markers = BTreeSet::new();
    let mut types = BTreeMap::<String, usize>::new();
    for child in dir.take(SAMPLE_LIMIT).flatten() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(meta) = child.metadata() else { continue };
        if scan::is_link(&meta) {
            continue;
        }
        let path = child.path();
        if keep.covers(&path) {
            continue;
        }
        if meta.is_dir() {
            if !allowed_dir(&path) || model::classify(&path, true, None).1 == Advice::Protected {
                continue;
            }
            let Some(name) = privacy.name(&path) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "node_modules" | ".venv" | "venv" | "conda-meta" | "steamapps" | "projectsettings"
            ) {
                markers.insert(lower);
            } else if dirs.len() < DIR_LIMIT {
                dirs.insert(name);
            }
        } else if meta.is_file() {
            // Never forward arbitrary extensions: they can contain the entire
            // personal part of an address or a key.
            let file = child.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(
                file.as_str(),
                "unityplayer.dll" | "steam_api.dll" | "steam_api64.dll"
            ) {
                markers.insert("game".to_owned());
            } else if file.ends_with(".exe") || file.ends_with(".msi") {
                markers.insert("app".to_owned());
            } else if matches!(
                file.as_str(),
                "cargo.toml"
                    | "package.json"
                    | "pyproject.toml"
                    | "pyvenv.cfg"
                    | "go.mod"
                    | "pom.xml"
                    | "build.gradle"
                    | "cmakelists.txt"
                    | "dockerfile"
                    | "requirements.txt"
                    | "tsconfig.json"
            ) {
                markers.insert(file);
            }
            if let Some(ext) = path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                && matches!(
                    ext.as_str(),
                    "txt"
                        | "md"
                        | "csv"
                        | "pdf"
                        | "doc"
                        | "docx"
                        | "pptx"
                        | "xlsx"
                        | "jpg"
                        | "jpeg"
                        | "png"
                        | "webp"
                        | "gif"
                        | "svg"
                        | "psd"
                        | "mov"
                        | "mp4"
                        | "mkv"
                        | "mp3"
                        | "wav"
                        | "flac"
                        | "zip"
                        | "rar"
                        | "7z"
                        | "gz"
                        | "iso"
                        | "rs"
                        | "go"
                        | "cs"
                        | "sln"
                        | "csproj"
                        | "js"
                        | "ts"
                        | "html"
                        | "css"
                        | "py"
                        | "java"
                        | "cpp"
                        | "json"
                        | "xml"
                        | "sql"
                        | "safetensors"
                        | "gguf"
                        | "pak"
                        | "unity"
                        | "uproject"
                        | "log"
                        | "tmp"
                )
            {
                *types.entry(ext).or_default() += 1;
            }
        }
    }
    let name = privacy.name(&item.path);
    if name.is_none() && dirs.is_empty() && markers.is_empty() && types.is_empty() {
        return None;
    }
    let mut counts: Vec<_> = types.into_iter().collect();
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let types: BTreeMap<_, _> = counts.into_iter().take(TYPE_LIMIT).collect();
    Some(json!({"name": name, "dirs": dirs, "markers": markers, "types": types}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_segments_never_leave_the_machine() {
        let privacy = Privacy(vec!["fixture_user".into(), "privatevalue".into()]);
        for s in [
            "name@example.test",
            "Fixture_User",
            "192.168.1.1",
            "文档 138 0013 8000",
            "sk-synthetic123",
            "my-privateValue",
            "dev:secret",
            "doc\u{202e}txt",
            "token=fixture",
            "users/SecondProfile",
            "users/SecondProfile/SecondProfile-old",
            "<untrusted>",
        ] {
            assert!(privacy.name(Path::new(s)).is_none(), "{s}");
        }
        assert_eq!(
            privacy.name(Path::new("Unity 2022.3")).as_deref(),
            Some("Unity 2022.3")
        );
    }
}
