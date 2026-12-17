//! Local hints for the browser. No hint grants permission to delete an entry.
use crate::tr;
use chrono::{DateTime, Local};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

#[path = "rules.rs"]
mod rules;
pub(crate) use rules::{download_marker, historical_installer, plugin_tree};

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub complete: bool,
    pub modified: Option<SystemTime>,
    pub kind: Kind,
    pub advice: Advice,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum Kind {
    Games,
    Media,
    Installers,
    Dev,
    Docs,
    Apps,
    Cache,
    Other,
}

impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Games,
        Self::Media,
        Self::Installers,
        Self::Dev,
        Self::Docs,
        Self::Apps,
        Self::Cache,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Games => tr!("游戏娱乐"),
            Self::Media => tr!("影音动漫"),
            Self::Installers => tr!("下载与安装包"),
            Self::Dev => tr!("开发与工具"),
            Self::Docs => tr!("文档与资料"),
            Self::Apps => tr!("应用与系统"),
            Self::Cache => tr!("缓存与临时"),
            Self::Other => tr!("未归类"),
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum Advice {
    Clean,
    Suggested,
    Review,
    Protected,
}

impl Advice {
    pub const ALL: [Self; 4] = [Self::Clean, Self::Suggested, Self::Review, Self::Protected];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => tr!("可清理"),
            Self::Suggested => tr!("建议整理"),
            Self::Review => tr!("待看"),
            Self::Protected => tr!("保护"),
        }
    }
}

fn key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    raw.trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase()
}

fn blocked(path: &str) -> bool {
    let mut segments = path.split('\\').filter(|s| !s.is_empty());
    let Some(first) = segments.next() else {
        return true;
    };
    let root = if first.ends_with(':') {
        segments.next().unwrap_or_default()
    } else {
        first
    };
    if root.is_empty() || root.starts_with('$') || root == "windows" {
        return true;
    }
    let mut rest = segments.peekable();
    if rest.peek().is_none()
        && matches!(
            root,
            "users"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "perflogs"
                | "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
                | "bootmgr"
                | "bootnxt"
                | "ntldr"
                | "ntdetect.com"
                | "dumpstack.log.tmp"
                | "bootsect.bak"
        )
    {
        return true;
    }
    std::iter::once(root).chain(rest).any(|part| {
        matches!(
            part,
            "system32"
                | "syswow64"
                | "winsxs"
                | "system volume information"
                | "$recycle.bin"
                | "recovery"
                | "boot"
                | "efi"
                | "msocache"
                | "$mft"
                | "$logfile"
                | "$volume"
                | "$attrdef"
                | "$bitmap"
                | "$boot"
                | "$badclus"
                | "$secure"
                | "$upcase"
                | "$extend"
                | "$winreagent"
                | "windows.old"
                | "windowsapps"
                | "driverstore"
        )
    })
}

/// Standalone files omitted from browsing and suggestions. Call only for
/// files: similarly named directories still need to be browsable and counted.
pub(crate) fn hidden_file(path: &Path) -> bool {
    match path.extension() {
        Some(ext) => ["dll", "exe", "sys", "tmp", "temp", "log"]
            .iter()
            .any(|suffix| ext.eq_ignore_ascii_case(suffix)),
        None => path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(".log")),
    }
}

pub(crate) fn file_kind(ext: &str) -> Kind {
    match ext {
        "log" => Kind::Apps,
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "bmp" | "gif" | "svg" | "raw" | "mp4"
        | "mov" | "mkv" | "webm" | "avi" | "wmv" | "flv" | "mp3" | "flac" | "m4a" | "wav"
        | "aac" | "ncm" | "m4v" | "rmvb" | "ogg" | "ape" | "cr2" | "nef" | "ass" | "srt"
        | "ssa" | "vtt" | "psd" | "prproj" | "aep" => Kind::Media,
        "pdf" | "doc" | "docx" | "txt" | "md" | "xls" | "xlsx" | "ppt" | "pptx" | "csv"
        | "epub" | "odt" | "rtf" | "mobi" | "azw3" | "xmind" | "one" => Kind::Docs,
        "msi" | "msix" | "msixbundle" | "apk" | "appx" | "zip" | "7z" | "rar" | "iso" | "img"
        | "tar" | "gz" | "tgz" | "xz" | "crdownload" | "part" | "bc!" | "aria2" | "xltd"
        | "qkdownloading" | "wim" | "esd" | "appxbundle" | "bz2" | "zst" | "cab" | "torrent" => {
            Kind::Installers
        }
        "rs" | "go" | "js" | "ts" | "tsx" | "jsx" | "java" | "cs" | "csproj" | "sln" | "c"
        | "h" | "py" | "cpp" | "toml" | "html" | "css" | "sql" | "ps1" | "vue" | "swift" | "rb"
        | "kt" | "ipynb" | "gguf" | "safetensors" | "onnx" | "vhdx" | "vdi" | "vmdk" | "hpp"
        | "json" | "yaml" | "yml" => Kind::Dev,
        "pak" | "vpk" | "ucas" | "utoc" | "upk" | "assets" | "unity3d" | "rpf" => Kind::Games,
        _ => Kind::Other,
    }
}

fn dir_kind(name: &str) -> Kind {
    let mentions = |words: &[&str]| words.iter().any(|s| name.contains(s));
    match name {
        "documents" | "documents_archive" | "docs" | "archive" | "backup" | "backups" | "备份"
        | "文档" | "资料" | "我的文档" | "文档与资料" => Kind::Docs,
        "media" | "videos" | "video" | "movies" | "anime" | "pictures" | "photos" | "music"
        | "影音" | "视频" | "图片" | "照片" | "音乐" | "动漫" | "影视" | "影音动漫" => {
            Kind::Media
        }
        "download"
        | "downloads"
        | "downloads_archive"
        | "installers"
        | "packages"
        | "archives"
        | "安装包"
        | "压缩包"
        | "下载归档"
        | "下载与安装包"
        | "baidunetdiskdownload"
        | "quarkdownload"
        | "quarkdownloads"
        | "百度网盘"
        | "wegamedownload" => Kind::Installers,
        "dev" | "projects" | "code" | "tools" | "开发" | "项目" | "代码" | "工具"
        | "开发与工具" | "msys64" | "mingw" | ".git" | ".venv" | "venv" | "obj" | "target"
        | "dist" | "build" | "__pycache__" | ".npm" | "trae" | "qoder" | "wsl" | "lxss"
        | "android-sdk" | "unity" | "unityhub" | "unityprojects" => Kind::Dev,
        "mc" | "pcl" | "hmcl" | "epic" | "riot" => Kind::Games,
        "obs" | "obs-studio" => Kind::Media,
        _ if name.ends_with("备份") => Kind::Docs,
        _ if name.ends_with("下载") => Kind::Installers,
        _ if name.starts_with("unity ")
            || name.starts_with("unity_")
            || name.starts_with("unity开发") =>
        {
            Kind::Dev
        }
        _ if mentions(&[
            "pintos",
            "unreal",
            "godot",
            "blender",
            "visual studio",
            "jetbrains",
            "android studio",
            "vscode",
            "vmware",
            "virtualbox",
            "docker",
            "ollama",
            "huggingface",
            "lm studio",
            "lmstudio",
            "lm-studio",
            "stable-diffusion-webui",
            "comfyui",
            "cursor",
            "windsurf",
            "claude",
            "playwright",
            "codex",
            "antigravity",
            "pnpm",
            "conda",
            "cargo",
            "gradle",
            "maven",
            "node_modules",
            "游戏开发",
        ]) =>
        {
            Kind::Dev
        }
        _ if mentions(&[
            "steam",
            "epic games",
            "game",
            "gog",
            "ubisoft",
            "battle.net",
            "minecraft",
            "riot games",
            "tlauncher",
            "r2modman",
            "curseforge",
            "游戏",
        ]) =>
        {
            Kind::Games
        }
        _ if mentions(&[
            "adobe",
            "lightroom",
            "photoshop",
            "premiere",
            "after effects",
            "jianying",
            "davinci",
            "capcut",
            "剪映",
            "obs studio",
        ]) =>
        {
            Kind::Media
        }
        _ => Kind::Other,
    }
}

pub(crate) fn python_env_name(name: &std::ffi::OsStr) -> bool {
    name.eq_ignore_ascii_case("venv") || name.eq_ignore_ascii_case(".venv")
}

// A private runtime immediately under a per-app data directory is not a
// developer's disposable project environment. Also protect its descendants
// when preflight recursively checks a parent via classify().
pub(crate) fn python_app(path: &Path) -> Option<&str> {
    let app = path.parent()?;
    let area = app.parent()?;
    let name = area.file_name()?;
    if ["Local", "Roaming", "LocalLow"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        && area.parent()?.file_name()?.eq_ignore_ascii_case("AppData")
    {
        return app.file_name()?.to_str();
    }
    None
}

pub fn classify(path: &Path, is_dir: bool, modified: Option<SystemTime>) -> (Kind, Advice) {
    let (kind, advice, _) = rules::evaluate(path, is_dir, modified, None);
    (kind, advice)
}

/// Same path rules as `classify`, plus the localized reason for the UI/preflight.
pub(crate) fn classify_detail(path: &Path, is_dir: bool) -> (Kind, Advice, &'static str) {
    rules::evaluate(path, is_dir, None, None)
}

pub(crate) fn component() -> (Kind, Advice, &'static str) {
    (
        Kind::Apps,
        Advice::Protected,
        tr!(
            "软件安装文件或运行组件，单独删除可能导致软件无法使用。请通过软件自身或系统的应用管理卸载。"
        ),
    )
}

/// Local evidence only. The caller overlays the current keep list after this pass.
pub fn analyze(e: &Entry) -> (Kind, Advice, &'static str) {
    // A developer can reinstall a whole dependency tree. Never offer one
    // package or its assets as an independent cleanup target. The recursive
    // preflight still checks every descendant for intrinsic protection.
    if e.path.ancestors().skip(1).any(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("node_modules") || python_env_name(n))
    }) {
        return (
            Kind::Dev,
            Advice::Protected,
            tr!("这是依赖包的一部分，单独删除可能导致程序或项目无法运行。请使用包管理器处理。"),
        );
    }
    rules::evaluate(&e.path, e.is_dir, e.modified, Some((e.size, e.complete)))
}

pub fn date(t: Option<SystemTime>) -> String {
    t.map(|time| DateTime::<Local>::from(time).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "—".into())
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut unit = 0;
    let mut amount = n as f64;
    while amount >= 1024.0 {
        unit += 1;
        amount /= 1024.0;
    }
    let decimals = usize::from(unit > 0 && amount < 100.0 && amount.fract() != 0.0);
    format!("{amount:.decimals$} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_guard_precedes_cache_rules() {
        for path in [
            r"C:\",
            r"C:\Users",
            r"D:\Program Files",
            r"D:\$Recycle.Bin\GPUCache",
            r"C:\Windows\Installer\Crashpad",
            "D:/WindowsApps/Code Cache",
        ] {
            assert_eq!(
                classify(Path::new(path), true, None).1,
                Advice::Protected,
                "{path}"
            );
        }
        assert_eq!(
            classify(Path::new(r"D:\Browser\GPUCache"), true, None).1,
            Advice::Clean
        );
        assert_eq!(
            classify(Path::new(r"D:\WindowsBackup\资料"), true, None),
            (Kind::Docs, Advice::Suggested)
        );
    }

    #[test]
    fn modification_is_not_evidence_of_last_use() {
        let old = Some(SystemTime::UNIX_EPOCH);
        assert_eq!(
            classify(Path::new(r"D:\Unity游戏开发"), true, old),
            (Kind::Dev, Advice::Review)
        );
        let movie = Path::new(r"D:\Downloads\电影.MP4");
        assert_eq!(
            classify(movie, false, old),
            (Kind::Media, Advice::Suggested)
        );
        assert_eq!(classify(movie, false, None).1, Advice::Review);
        assert_eq!(
            classify(Path::new(r"D:\备份.bak"), false, old).1,
            Advice::Review
        );
    }
}
