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
        | "aac" | "ncm" | "m4v" | "rmvb" | "ogg" | "ape" | "cr2" | "nef" | "cr3" | "arw"
        | "dng" | "rw2" | "ass" | "srt" | "ssa" | "vtt" | "psd" | "prproj" | "aep" => Kind::Media,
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

/// Structural signature of a Billfish-style media library: a `.bf` segment
/// with a `.recycle`/`.backup` child (or any other content). The recycle
/// subtree holds the only copies of deleted originals, the backup subtree
/// holds library backups, and everything else is previews/index data.
/// A same-named folder outside a `.bf` library (including the Windows
/// `$Recycle.Bin`, already blocked separately) is not affected.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum LibraryGuard {
    Originals,
    Backup,
    Library,
}

pub(crate) fn library_guard(path: &Path) -> Option<LibraryGuard> {
    let mut library = false;
    for segment in key(path).split('\\') {
        if segment == ".bf" {
            library = true;
            continue;
        }
        if library {
            let recycled = segment == ".recycle"
                || segment.strip_prefix(".recycle").is_some_and(|rest| {
                    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                });
            if recycled {
                return Some(LibraryGuard::Originals);
            }
            if segment == ".backup" {
                return Some(LibraryGuard::Backup);
            }
            return Some(LibraryGuard::Library);
        }
    }
    library.then_some(LibraryGuard::Library)
}

pub fn classify(path: &Path, is_dir: bool, modified: Option<SystemTime>) -> (Kind, Advice) {
    let (kind, advice, _) = rules::evaluate(path, is_dir, modified, None);
    (kind, advice)
}

/// Same path rules as `classify`, plus the localized reason for the UI/preflight.
pub(crate) fn classify_detail(path: &Path, is_dir: bool) -> (Kind, Advice, &'static str) {
    rules::evaluate(path, is_dir, None, None)
}

/// Measured classification for preflight: the same entry-based rules the
/// scan used (`analyze`), driven by fresh/wired size and modification time
/// instead of `(None, None)`. Without real size/mtime the historical-
/// installer rule can never fire and an old download-area `.exe` is
/// misread as a running component. Directories pass size 0, which only
/// demotes unmeasured Clean signatures to Review and never invents a
/// Protected verdict; structural protections run before that gate.
pub(crate) fn classify_detail_measured(
    path: &Path,
    is_dir: bool,
    modified: Option<SystemTime>,
    size: u64,
    complete: bool,
) -> (Kind, Advice, &'static str) {
    analyze(&Entry {
        path: path.to_owned(),
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_dir,
        size,
        complete,
        modified,
        kind: Kind::Other,
        advice: Advice::Review,
    })
}

/// Database bodies and their SQLite sidecars, by lower-cased file name.
/// A directory carrying one of these names is not a database file; callers
/// must only apply this to files. Sidecars (``-wal``/``-shm``/``-journal``)
/// belong to a database even when the base extension is unusual.
pub(crate) fn database_file_name(lower_name: &str) -> bool {
    let ext = lower_name.rsplit_once('.').map_or("", |(_, ext)| ext);
    matches!(
        ext,
        "db" | "sqlite" | "sqlite3" | "db3" | "sqlite2" | "mdb" | "accdb"
    ) || ["-wal", "-shm", "-journal"]
        .iter()
        .any(|suffix| lower_name.ends_with(suffix))
}

/// Virtual-disk bodies, shards/extents and their descriptors/configuration,
/// by lower-cased file name. Files only, never directories.
pub(crate) fn virtual_disk_file_name(lower_name: &str) -> bool {
    let ext = lower_name.rsplit_once('.').map_or("", |(_, ext)| ext);
    matches!(
        ext,
        "vmdk"
            | "vhd"
            | "vhdx"
            | "vdi"
            | "qcow2"
            | "qcow"
            | "hdd"
            | "vpc"
            | "vmx"
            | "vmsd"
            | "vmsn"
            | "vbox"
            | "nvram"
            | "vmem"
            | "ova"
            | "ovf"
    )
}

pub(crate) fn database_reason() -> &'static str {
    tr!(
        "数据库文件（包含其日志或边车文件），删除可能丢失程序或用户数据。请通过所属软件备份或管理，不要当作普通缓存清理。"
    )
}

pub(crate) fn virtual_disk_reason() -> &'static str {
    tr!(
        "虚拟磁盘或虚拟机文件，可能保存完整系统和个人文件。请通过对应虚拟机软件导出备份或管理，不要当作普通文件清理。"
    )
}

pub(crate) fn dependency_reason() -> &'static str {
    tr!("这是依赖包的一部分，单独删除可能导致程序或项目无法运行。请使用包管理器处理。")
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
        return (Kind::Dev, Advice::Protected, dependency_reason());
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

    #[test]
    fn billfish_recycle_originals_stay_protected_but_ordinary_recycle_folders_do_not() {
        let old = Some(SystemTime::UNIX_EPOCH);
        // Originals inside a media library recycle subtree: neither a
        // single huge CR3 nor a stale MP4 may become Suggested/Clean.
        for path in [
            r"D:\素材库\.bf\.recycle\IMG_0001.CR3",
            r"D:\素材库\.bf\.recycle\clip.mp4",
            r"D:\素材库\.bf\.recycle2\sub\a.mp4",
        ] {
            assert_eq!(
                classify(Path::new(path), false, old).1,
                Advice::Protected,
                "{path}"
            );
            assert_eq!(classify_detail(Path::new(path), false).1, Advice::Protected);
        }
        assert_eq!(
            classify(Path::new(r"D:\素材库\.bf\.recycle"), true, old).1,
            Advice::Protected
        );
        // Previews stay capped at Review, but database bodies are
        // hard-protected at every library depth (never a selectable tier).
        assert_eq!(
            classify(Path::new(r"D:\素材库\.bf\.preview\thumb.webp"), false, old).1,
            Advice::Review
        );
        for path in [
            r"D:\素材库\.bf\.backup\billfish.db",
            r"D:\素材库\.bf\summary_v2.db",
        ] {
            assert_eq!(
                classify(Path::new(path), false, old).1,
                Advice::Protected,
                "{path}"
            );
        }
        // A same-named folder outside a `.bf` library keeps ordinary rules:
        // a stale large movie is still Suggested, not Protected.
        assert_eq!(
            classify(Path::new(r"D:\Videos\.recycle\电影.mp4"), false, old).1,
            Advice::Suggested
        );
        assert_eq!(
            classify(Path::new(r"D:\.bfx\.recycle\a.mp4"), false, old).1,
            Advice::Suggested
        );
    }

    #[test]
    fn codex_temp_git_suffix_case_survives_the_lowercased_key() {
        let git = classify_detail(Path::new(r"D:\ws\.codex\.tmp\git-aB3dE5"), true);
        assert_eq!(git.1, Advice::Review);
        assert_eq!(
            git.2,
            "Codex 临时 Git 仓库，可能包含尚未合并的改动，请先核对。"
        );
        // Segment case varies on disk; eq_ignore_ascii_case still applies.
        assert_eq!(
            classify_detail(Path::new(r"D:\ws\.CODEX\.TMP\git-9ZxQ2w"), true).2,
            git.2
        );
        // Words and all-lowercase letter suffixes are not temp repositories.
        for name in ["git-config", "git-abcdef", "git-remote"] {
            let row = classify_detail(Path::new(&format!(r"D:\ws\.codex\.tmp\{name}")), true);
            assert_ne!(row.2, git.2, "{name}");
        }
    }
}
