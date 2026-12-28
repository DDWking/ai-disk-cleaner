//! Bounded, local metadata. Direct markers describe this directory; only
//! freshness, non-component content and protection travel up the tree.
use crate::{
    model::{self, Advice, Entry, Kind},
    tr,
};
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MIB: u64 = 1024 * 1024;
const UNKNOWN_TIME: u32 = 1;
const CONTENT: u32 = 1 << 1;
const GUARDED: u32 = 1 << 2;
const PROJECT: u32 = 1 << 3;
const ASSETS: u32 = 1 << 4;
const SETTINGS: u32 = 1 << 5;
const DEPENDENCIES: u32 = 1 << 6;
const EXECUTABLE: u32 = 1 << 7;
const LIBRARY: u32 = 1 << 8;
const UNINSTALLER: u32 = 1 << 9;
const GAME: u32 = 1 << 10;
const SOURCE: u32 = 1 << 11;
const CACHE: u32 = 1 << 12;
// Identification hints only; the snapshot size and the local cleanup policy stay the same.
const MODEL_WEIGHTS: u32 = 1 << 13;
const CREATIVE_PROJECT: u32 = 1 << 14;
const VIRTUAL_DISK: u32 = 1 << 15;
const SAVE_DATA: u32 = 1 << 16;
const DATABASE: u32 = 1 << 17;
const PYTHON_ENV: u32 = 1 << 18;
const DISK_IMAGE: u32 = 1 << 19;
const DESC_EXECUTABLE: u32 = 1 << 20;
const DESC_LIBRARY: u32 = 1 << 21;
const DESC_UNINSTALLER: u32 = 1 << 22;
const APP_LAYOUT: u32 = 1 << 23;
// Set by the scan collector (never by observe/absorb): a project marker
// (Cargo.toml, package.json, .git, ...) exists on a strict ancestor of this
// directory. Bit 24 is otherwise unused in the 24-byte snapshot payload.
const PROJECT_CHILD: u32 = 1 << 24;
// Set when any descendant directory was observed as a dependency tree
// (`node_modules`/`venv`). Unlike DEPENDENCIES (direct children only) it
// travels upward through absorb_newest, so a cache root such as an
// `_npx`-bearing npm-cache can show that a descendant will be blocked.
const DESC_DEPENDENCIES: u32 = 1 << 25;
// Direct evidence of a standard Chromium HTTP cache layout: a `Cache_Data`
// child directory. Direct only; never absorbed upward, so a grandparent
// named Cache cannot borrow the evidence of a nested cache.
const CHROMIUM_CACHE: u32 = 1 << 26;
// Direct-child evidence only: this directory itself contains a database or
// virtual-disk file. Never absorbed upward, so an ancestor that merely
// contains such a folder lower down is a mixed container (browse-only),
// not a proven database/virtual-machine folder itself.
const DIRECT_DATABASE: u32 = 1 << 27;
const DIRECT_VIRTUAL_DISK: u32 = 1 << 28;
const HIGH_RISK: u32 = SAVE_DATA | DATABASE | MODEL_WEIGHTS | VIRTUAL_DISK | DISK_IMAGE;
pub(crate) const FACTS_SIZE: usize = 24;

// Chromium and Electron ship these alongside their executables. Treat them
// as application components without adding fields to the snapshot. A generic
// .pak is still game evidence; a real game marker always wins independently.
fn chromium_resource(name: &[u8]) -> bool {
    name.eq_ignore_ascii_case(b"chrome_100_percent.pak")
        || name.eq_ignore_ascii_case(b"chrome_200_percent.pak")
        || name.eq_ignore_ascii_case(b"resources.pak")
        || name.eq_ignore_ascii_case(b"icudtl.pak")
}

/// Fixed 24-byte snapshot payload. No names or per-file records survive.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct Facts {
    newest: u32,
    flags: u32,
    files: u16,
    folders: u16,
    media: u16,
    docs: u16,
    packages: u16,
    binaries: u16,
    sources: u16,
}

impl Facts {
    pub fn to_bytes(self) -> [u8; FACTS_SIZE] {
        let mut bytes = [0; FACTS_SIZE];
        bytes[..4].copy_from_slice(&self.newest.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.flags.to_le_bytes());
        for (dst, value) in bytes[8..].as_chunks_mut::<2>().0.iter_mut().zip([
            self.files,
            self.folders,
            self.media,
            self.docs,
            self.packages,
            self.binaries,
            self.sources,
            0,
        ]) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    pub fn from_bytes(bytes: [u8; FACTS_SIZE]) -> Self {
        let read = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        Self {
            newest: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            flags: u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            files: read(8),
            folders: read(10),
            media: read(12),
            docs: read(14),
            packages: read(16),
            binaries: read(18),
            sources: read(20),
        }
    }

    pub fn absorb_newest(&mut self, child: &Self) {
        self.newest = self.newest.max(child.newest);
        // User-data/risk flags travel upward so a mixed parent cannot offer a
        // whole-folder cleanup while its protected descendant remains hidden.
        // Python environments stay local to their own directory marker.
        self.flags |= child.flags
            & (UNKNOWN_TIME
                | CONTENT
                | GUARDED
                | HIGH_RISK
                | CREATIVE_PROJECT
                | DESC_EXECUTABLE
                | DESC_LIBRARY
                | DESC_UNINSTALLER
                | APP_LAYOUT);
        if child.flags & (DEPENDENCIES | DESC_DEPENDENCIES) != 0 {
            self.flags |= DESC_DEPENDENCIES;
        }
        if child.flags & (EXECUTABLE | DESC_EXECUTABLE) != 0 {
            self.flags |= DESC_EXECUTABLE;
        }
        if child.flags & (LIBRARY | DESC_LIBRARY) != 0 {
            self.flags |= DESC_LIBRARY;
        }
        if child.flags & (UNINSTALLER | DESC_UNINSTALLER) != 0 {
            self.flags |= DESC_UNINSTALLER;
        }
    }

    pub fn observe(&mut self, name: &OsStr, is_dir: bool, modified: Option<SystemTime>) {
        match modified
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|age| u32::try_from(age.as_secs()).ok())
        {
            Some(t) => self.newest = self.newest.max(t),
            None => self.flags |= UNKNOWN_TIME,
        }
        let name = name.as_encoded_bytes();
        if is_dir {
            self.folders = self.folders.saturating_add(1);
            let mut short = [0; 32];
            let Some(lower) = short.get_mut(..name.len()) else {
                return;
            };
            lower.copy_from_slice(name);
            lower.make_ascii_lowercase();
            self.flags |= match &*lower {
                b".git" => GUARDED | PROJECT,
                b".codex-plugin" | b".claude-plugin" => GUARDED,
                b".ssh" | b".gnupg" | b".codex" | b".claude" | b".gemini" | b".qclaw"
                | b".openclaw" | b"appdata" | b"xwechat_files" | b"telegram desktop"
                | b"windowsapps" | b"saved games" | b"vmware" | b"virtualbox vms"
                | b"virtual machines" | b"wsl" | b"lxss" => GUARDED,
                b"bin" | b"lib" | b"libs" | b"jbr" | b"plugins" | b"resources" | b"locales"
                | b"apps" | b"runtime" | b"runtimes" | b"engine" | b"common7" | b"ide"
                | b"tools" | b"x64" | b"x86" | b"win64" => APP_LAYOUT,
                b"assets" => ASSETS,
                b"projectsettings" => SETTINGS,
                b"cache_data" => CHROMIUM_CACHE,
                b"node_modules" | b".venv" | b"venv" | b".npm" => DEPENDENCIES,
                b"steamapps" | b".egstore" => GAME,
                b"gpucache" | b"code cache" | b"shadercache" | b"__pycache__" | b"npm-cache"
                | b".pytest_cache" | b".mypy_cache" => CACHE,
                _ => 0,
            };
            return;
        }
        self.files = self.files.saturating_add(1);
        // ASCII suffixes only. Avoid allocating a lowercase copy per file.
        let ext = name.rsplit(|&c| c == b'.').next().unwrap_or_default();
        let mut suffix = [0; 16];
        let ext = if ext.len() < name.len() && ext.len() <= suffix.len() {
            let lower = &mut suffix[..ext.len()];
            lower.copy_from_slice(ext);
            lower.make_ascii_lowercase();
            std::str::from_utf8(lower).unwrap_or("")
        } else {
            ""
        };
        match ext {
            "dll" => {
                self.flags |= LIBRARY;
                self.binaries = self.binaries.saturating_add(1);
            }
            "exe" => {
                self.flags |= EXECUTABLE;
                self.binaries = self.binaries.saturating_add(1);
                if name
                    .get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"unins"))
                {
                    self.flags |= UNINSTALLER;
                }
            }
            "sys" | "pdb" | "ocx" => (),
            _ => self.flags |= CONTENT,
        }
        // A zero-byte file named .git is not a repository marker. Only the
        // real directory marker and Windows account hives lock ancestors.
        if name.eq_ignore_ascii_case(b"ntuser.dat") {
            self.flags |= GUARDED;
        }
        if name.eq_ignore_ascii_case(b"pyvenv.cfg") {
            self.flags |= PYTHON_ENV;
        }
        let project = match ext {
            "sln" | "csproj" | "vcxproj" | "uproject" => true,
            "toml" => {
                name.eq_ignore_ascii_case(b"Cargo.toml")
                    || name.eq_ignore_ascii_case(b"pyproject.toml")
            }
            "json" => name.eq_ignore_ascii_case(b"package.json"),
            "mod" => name.eq_ignore_ascii_case(b"go.mod"),
            "xml" => name.eq_ignore_ascii_case(b"pom.xml"),
            "txt" => name.eq_ignore_ascii_case(b"CMakeLists.txt"),
            "gradle" => name.eq_ignore_ascii_case(b"build.gradle"),
            "godot" => name.eq_ignore_ascii_case(b"project.godot"),
            _ => false,
        };
        if project {
            self.flags |= PROJECT;
        }
        self.flags |= match ext {
            "safetensors" | "gguf" | "onnx" | "pt" | "pth" | "ckpt" | "tflite" => MODEL_WEIGHTS,
            "psd" | "prproj" | "aep" | "blend" => CREATIVE_PROJECT,
            "vhdx" | "vhd" | "vdi" | "vmdk" | "qcow2" | "qcow" | "hdd" | "vpc" | "vmx" | "vmsd"
            | "vmsn" | "vbox" | "nvram" | "vmem" | "ova" | "ovf" => {
                VIRTUAL_DISK | DIRECT_VIRTUAL_DISK
            }
            "sav" | "save" | "srm" | "dsv" | "sl2" => SAVE_DATA,
            "db" | "sqlite" | "sqlite3" | "db3" | "sqlite2" | "mdb" | "accdb" => {
                DATABASE | DIRECT_DATABASE
            }
            "img" | "iso" | "wim" | "esd" => DISK_IMAGE,
            _ => 0,
        };
        // SQLite sidecars carry the base name plus -wal/-shm/-journal; the
        // extension read above ("db-wal") misses them, so check the suffix.
        if name.len() > 4
            && (name[name.len() - 4..].eq_ignore_ascii_case(b"-wal")
                || name[name.len() - 4..].eq_ignore_ascii_case(b"-shm")
                || name
                    .get(name.len() - 8..)
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(b"-journal")))
        {
            self.flags |= DATABASE | DIRECT_DATABASE;
        }
        match model::file_kind(ext) {
            Kind::Media => self.media = self.media.saturating_add(1),
            Kind::Docs => self.docs = self.docs.saturating_add(1),
            Kind::Installers => self.packages = self.packages.saturating_add(1),
            Kind::Games if ext == "pak" && chromium_resource(name) => self.flags |= LIBRARY,
            Kind::Games => self.flags |= GAME,
            Kind::Dev if matches!(ext, "rs" | "py" | "cpp" | "cs" | "go" | "java") => {
                self.flags |= SOURCE;
                self.sources = self.sources.saturating_add(1);
            }
            _ => (),
        }
    }

    /// The index contains only aggregate counts and fixed flags, no file names.
    pub(crate) fn file_mix(&self) -> [u16; 3] {
        [self.media, self.docs, self.packages]
    }

    /// Direct counts are saturated, never recursive. A maximum means at least that many.
    pub(crate) fn direct_counts(&self) -> (u16, u16) {
        (self.files, self.folders)
    }

    pub(crate) fn project_marker(self) -> bool {
        self.has(PROJECT)
    }

    pub(crate) fn project_child(self) -> bool {
        self.has(PROJECT_CHILD)
    }

    pub(crate) fn mark_project_child(&mut self) {
        self.flags |= PROJECT_CHILD;
    }

    pub(crate) fn unity(self) -> bool {
        self.has(ASSETS) && self.has(SETTINGS)
    }

    pub(crate) fn virtual_disk(self) -> bool {
        self.has(VIRTUAL_DISK)
    }

    pub(crate) fn model_weights(self) -> bool {
        self.has(MODEL_WEIGHTS)
    }

    pub(crate) fn creative_project(self) -> bool {
        self.has(CREATIVE_PROJECT)
    }

    pub(crate) fn game_save(self) -> bool {
        self.has(SAVE_DATA)
    }

    pub(crate) fn database(self) -> bool {
        self.has(DATABASE)
    }

    /// Content markers that lock a folder's tier (database, virtual disk,
    /// model weights, saves, disk images). Such folders may still receive
    /// a purpose label; the label never unlocks their tier.
    pub(crate) fn labelled_protection(self) -> bool {
        self.has(HIGH_RISK)
    }

    pub(crate) fn direct_database(self) -> bool {
        self.has(DIRECT_DATABASE)
    }

    pub(crate) fn direct_virtual_disk(self) -> bool {
        self.has(DIRECT_VIRTUAL_DISK)
    }

    pub(crate) fn disk_image(self) -> bool {
        self.has(DISK_IMAGE)
    }

    pub(crate) fn python_env(self) -> bool {
        self.has(PYTHON_ENV)
    }

    fn source_dominant(self) -> bool {
        self.sources > 0 && u32::from(self.sources) * 2 > u32::from(self.binaries)
    }

    fn install_root_context(path: &Path) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        if parent.parent().is_none() {
            return true;
        }
        let Some(name) = parent.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        matches!(
            name.to_ascii_lowercase().as_str(),
            "program files" | "program files (x86)" | "programdata" | "programs" | "apps"
        )
    }

    pub(crate) fn libraries(self) -> bool {
        self.has(LIBRARY)
    }

    pub(crate) fn dominant_files(self) -> Option<Kind> {
        [Kind::Media, Kind::Docs, Kind::Installers]
            .into_iter()
            .zip(self.file_mix())
            .find_map(|(kind, n)| self.dominant(n).then_some(kind))
    }

    pub(crate) fn executable(self) -> bool {
        self.has(EXECUTABLE)
    }
    pub(crate) fn has_sources(self) -> bool {
        self.project() || self.has(SOURCE)
    }

    pub(crate) fn identity(&self) -> bool {
        self.project() || self.has(EXECUTABLE | UNINSTALLER)
    }

    pub(crate) fn markers(self) -> impl Iterator<Item = &'static str> {
        [
            (self.project(), "project"),
            (self.has(SOURCE), "source"),
            (self.has(EXECUTABLE | UNINSTALLER), "app"),
            (self.has(GAME), "game"),
            (self.has(CACHE), "cache"),
            (self.has(ASSETS) && self.has(SETTINGS), "unity-project"),
            (self.has(DEPENDENCIES), "dependencies"),
            (self.software(), "installed-app"),
            (self.has(MODEL_WEIGHTS), "model-weights"),
            (self.has(CREATIVE_PROJECT), "creative-project"),
            (self.has(VIRTUAL_DISK), "virtual-disk"),
            (self.has(SAVE_DATA), "game-save"),
            (self.has(DATABASE), "database"),
            (self.has(PYTHON_ENV), "python-env"),
            (self.has(DISK_IMAGE), "disk-image"),
        ]
        .into_iter()
        .filter_map(|(present, tag)| present.then_some(tag))
    }

    fn has(&self, flags: u32) -> bool {
        self.flags & flags != 0
    }

    pub(crate) fn desc_dependencies(self) -> bool {
        self.has(DESC_DEPENDENCIES)
    }

    pub(crate) fn chromium_cache(self) -> bool {
        self.has(CHROMIUM_CACHE)
    }

    /// Any executable/library component at or below this folder. Preflight
    /// probes every descendant file and blocks `.exe`/`.dll` components
    /// (outside the historical-installer rule), so a folder carrying one
    /// can never pass whole-folder cleanup.
    pub(crate) fn has_component_descendant(self) -> bool {
        self.has(
            EXECUTABLE | DESC_EXECUTABLE | LIBRARY | DESC_LIBRARY | UNINSTALLER | DESC_UNINSTALLER,
        )
    }

    pub(crate) fn has_public_binaries(self) -> bool {
        (self.has(EXECUTABLE) || self.has(DESC_EXECUTABLE))
            && (self.has(LIBRARY) || self.has(DESC_LIBRARY) || self.has(UNINSTALLER))
    }

    pub(crate) fn absorb_component(&mut self) {
        self.flags |= DESC_EXECUTABLE | DESC_LIBRARY;
    }

    pub(crate) fn project(&self) -> bool {
        self.has(PROJECT | DEPENDENCIES) || self.has(ASSETS) && self.has(SETTINGS)
    }

    pub(crate) fn software(&self) -> bool {
        self.has(UNINSTALLER) || self.has(EXECUTABLE) && self.has(LIBRARY)
    }

    // A component/application root is established by direct binaries or by
    // the immediate version/bin/lib layout, never by a short folder name.
    pub(crate) fn application(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        if lower.contains("download")
            || lower.ends_with("下载")
            || [
                "downloads",
                "download",
                "下载",
                "下载文件",
                "desktop",
                "桌面",
                "documents",
                "文档",
                "temp",
                "tmp",
                "users",
                "programdata",
                "node_modules",
                "site-packages",
            ]
            .iter()
            .any(|other| lower == *other)
            || self.project()
            || self.has(DEPENDENCIES)
        {
            return false;
        }
        // A few helper scripts beside a real binary layout do not turn an
        // installed application into a developer project.
        if self.source_dominant() {
            return false;
        }
        let direct = self.has(UNINSTALLER) || self.has(EXECUTABLE) && self.has(LIBRARY);
        if direct {
            return true;
        }
        // Portable single-program folder directly under a volume root or a
        // software container. Avoid marking ordinary user download trees.
        let context = Self::install_root_context(path);
        if context && self.has(EXECUTABLE) {
            return true;
        }
        // Versioned layouts (Qt, JetBrains, Visual Studio, WeGame, ...) keep
        // executables one level down. Bound this to an install root context.
        if context
            && self.has(APP_LAYOUT)
            && self.files <= 32
            && self.folders <= 32
            && (self.has(DESC_UNINSTALLER) || self.has(DESC_EXECUTABLE) && self.has(DESC_LIBRARY))
        {
            return true;
        }
        false
    }

    fn dominant(&self, n: u16) -> bool {
        n >= 2 && self.files < u16::MAX && u32::from(n) * 3 >= u32::from(self.files) * 2
    }

    fn unchanged(&self, entry: &Entry) -> bool {
        if entry.size < 500 * MIB || !self.has(CONTENT) || self.has(UNKNOWN_TIME) {
            return false;
        }
        let Some(modified) = entry.modified else {
            return false;
        };
        let newest = UNIX_EPOCH + Duration::from_secs(u64::from(self.newest));
        modified
            .max(newest)
            .elapsed()
            .is_ok_and(|age| age >= Duration::from_secs(365 * 86_400))
    }
}

/// Directory names that only mean something inside a host project or
/// application: build output roots and their immediate profile folders.
pub(crate) fn build_like(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "target" | "build" | "dist" | "obj" | "out" | "bin" | "debug" | "release"
    )
}

/// Generic internal names that must not be lifted out of a complete
/// project as standalone findings (project `assets`, `music`, `data`, ...).
pub(crate) fn internal_like(name: &str) -> bool {
    build_like(name)
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "assets" | "music" | "resources" | "res" | "static" | "public" | "content" | "data"
        )
}

pub fn classify(entry: &Entry, facts: &Facts) -> (Kind, Advice, &'static str) {
    let row = classify_inner(entry, facts);
    // Scan/preflight alignment for build output. Preflight probes every
    // descendant and hard-blocks on any .exe/.dll (component files), so a
    // target/build folder full of binaries can never pass whole-folder
    // cleanup. Surface that at scan time instead of offering it as
    // Suggested/Clean and failing only in the preview. This check also
    // runs inside preflight's own per-folder classify, where the live
    // facts carry the same descendant-binary evidence.
    let row = if entry.is_dir
        && matches!(row.1, Advice::Clean | Advice::Suggested)
        && build_like(&entry.name)
        && facts.has_public_binaries()
    {
        (
            row.0,
            Advice::Review,
            tr!(
                "这是工程的构建输出，包含可执行程序或运行组件。整夹清理会被预检拦截；请确认能重新构建后通过工程工具处理，不要逐个删除其中的程序文件。"
            ),
        )
    } else {
        row
    };
    // A generic internal folder of a complete project (its assets, music,
    // data, build roots) is part of that project, not a loose cleanup
    // candidate. Real caches inside projects keep their Clean advice;
    // only the Suggested tier is capped to Review.
    // A cache root holding a dependency tree below it (the `_npx` tree
    // inside some npm caches) cannot pass whole-folder preflight: every
    // folder inside `node_modules` is reclassified Protected there. Say
    // so at scan time instead of presenting a green row that is
    // guaranteed to be skipped in the preview.
    let row = if entry.is_dir
        && matches!(row.1, Advice::Clean | Advice::Suggested)
        && facts.desc_dependencies()
    {
        (
            row.0,
            Advice::Review,
            tr!(
                "包含依赖包目录（如 _npx 的 node_modules）。整夹清理会被预检拦截，请通过包管理器处理，或进入后只核对纯缓存子目录。"
            ),
        )
    } else {
        row
    };
    // Same alignment for descendant program files: an update-download
    // folder whose only payload is a protected `.exe` (or any cache
    // carrying `.exe`/`.dll` components) fails preflight on that very
    // file. Surface the block here; drilling in still shows each file's
    // own tier (a historical installer keeps its Suggested tier).
    let row = if entry.is_dir
        && matches!(row.1, Advice::Clean | Advice::Suggested)
        && facts.has_component_descendant()
    {
        (
            row.0,
            Advice::Review,
            tr!(
                "包含程序文件或运行组件。整夹清理会被预检拦截；请关闭相关程序后进入核对，或通过应用自身管理，不要逐个删除其中的程序文件。"
            ),
        )
    } else {
        row
    };
    let row = if entry.is_dir
        && row.1 == Advice::Suggested
        && facts.project_child()
        && internal_like(&entry.name)
    {
        (
            row.0,
            Advice::Review,
            tr!(
                "位于完整工程内部，是工程结构的一部分，不是散落的可清理文件。请在所属工程中核对；构建产物确认可重新生成后再处理。"
            ),
        )
    } else {
        row
    };
    // Facts-driven upgrades (stale trees, dominant media) must not re-open
    // a media-library path that the path rules already capped.
    match model::library_guard(&entry.path) {
        Some(model::LibraryGuard::Originals) => (row.0, Advice::Protected, row.2),
        Some(_) if row.1 != Advice::Protected => (row.0, Advice::Review, row.2),
        _ => row,
    }
}

fn classify_inner(entry: &Entry, facts: &Facts) -> (Kind, Advice, &'static str) {
    let base @ (kind, advice, _) = model::analyze(entry);
    if !entry.is_dir || advice == Advice::Protected {
        return base;
    }
    if facts.virtual_disk() {
        // A folder holding virtual-disk files itself is locked whole; a
        // higher ancestor is only a mixed container — locked as a whole,
        // but its ordinary children stay independently handleable.
        return (
            Kind::Dev,
            Advice::Protected,
            if facts.direct_virtual_disk() {
                tr!(
                    "此文件夹直接包含虚拟磁盘或虚拟机文件，不能整夹删除，可能保存完整系统和个人文件。请通过对应虚拟机软件导出备份或管理。"
                )
            } else {
                tr!(
                    "子目录中包含虚拟机磁盘或镜像，不能整夹删除。请进入后单独核对，缓存等正常子项仍可独立处理。"
                )
            },
        );
    }
    if facts.model_weights() {
        return (
            Kind::Dev,
            Advice::Review,
            tr!("包含本地模型权重，删除后可能需要重新训练或下载。请先在所属项目中核对。"),
        );
    }
    if facts.database() {
        // Same split as virtual disks: the direct container is locked as a
        // database folder; higher ancestors are mixed containers whose
        // other children (a neighbouring Crashpad or Cache) stay usable.
        return (
            Kind::Apps,
            Advice::Protected,
            if facts.direct_database() {
                tr!(
                    "此文件夹直接包含数据库文件（含日志或边车文件），不能整夹删除，删除可能丢失用户数据。请进入后单独核对其他子项。"
                )
            } else {
                tr!(
                    "子目录中包含数据库文件，不能整夹删除。请进入后单独核对，缓存等正常子项仍可独立处理。"
                )
            },
        );
    }
    if facts.game_save() {
        return (
            Kind::Games,
            Advice::Protected,
            tr!("包含游戏存档或玩家资料。请先通过游戏内备份或云同步核对进度。"),
        );
    }
    if facts.disk_image()
        && ["android", "sdk", "system-images", "emulator"]
            .iter()
            .any(|part| {
                entry
                    .path
                    .ancestors()
                    .filter_map(Path::file_name)
                    .any(|s| s.eq_ignore_ascii_case(part))
            })
    {
        return (
            Kind::Dev,
            Advice::Protected,
            tr!("Android SDK 或模拟器系统镜像，请通过 SDK Manager 管理。"),
        );
    }
    if facts.python_env() {
        return (
            Kind::Dev,
            Advice::Review,
            tr!("发现 pyvenv.cfg，可能是 Python 虚拟环境。请先确认项目依赖，能重建环境后再处理。"),
        );
    }
    let kind = if facts.project() || facts.has(SOURCE) {
        Kind::Dev
    } else if facts.has(GAME) {
        Kind::Games
    } else if kind == Kind::Other && facts.software() {
        Kind::Apps
    } else if (kind == Kind::Other || advice == Advice::Clean) && facts.dominant(facts.media) {
        Kind::Media
    } else if (kind == Kind::Other || advice == Advice::Clean) && facts.dominant(facts.docs) {
        Kind::Docs
    } else if kind == Kind::Other && facts.dominant(facts.packages) {
        Kind::Installers
    } else {
        kind
    };
    if facts.application(&entry.path) {
        return (kind, Advice::Protected, model::component().2);
    }
    if facts.has(GUARDED) {
        return (
            kind,
            Advice::Protected,
            tr!("内含受保护的项目、配置或个人数据。请进入目录单独查看其他内容。"),
        );
    }
    if !entry.complete || entry.size == 0 {
        return base;
    }
    if facts.software() && !facts.project() {
        return (
            kind,
            Advice::Review,
            tr!("发现应用入口和组件或卸载程序，可能是软件安装目录。请优先通过应用管理卸载。"),
        );
    }
    // A resource package under a cache-like name must not become eligible
    // for cleanup just because it no longer sets the game bit.
    if advice == Advice::Clean && facts.libraries() && !facts.has_sources() && !facts.has(GAME) {
        return (Kind::Apps, Advice::Review, tr!("程序运行组件"));
    }
    if facts.has(CREATIVE_PROJECT) {
        return (
            kind,
            Advice::Review,
            tr!("包含创作工程、用户数据或模型文件，请先在所属软件中核对并保留原件。"),
        );
    }
    if advice == Advice::Clean
        && !facts.project()
        && !facts.has(SOURCE | GAME)
        && !facts.dominant(facts.docs)
        && !facts.dominant(facts.media)
    {
        return base;
    }
    if advice != Advice::Clean && facts.has(SAVE_DATA | DATABASE | MODEL_WEIGHTS | VIRTUAL_DISK) {
        return (
            kind,
            Advice::Review,
            tr!("包含创作工程、用户数据或模型文件，请先在所属软件中核对并保留原件。"),
        );
    }
    if facts.unchanged(entry) && advice != Advice::Clean {
        return (
            kind,
            Advice::Suggested,
            tr!("至少一年未修改且占用达到 500 MB。修改时间不代表最后使用时间，请先核对再归档。"),
        );
    }
    if facts.has(DEPENDENCIES) {
        return (
            Kind::Dev,
            Advice::Review,
            tr!("目录内有开发依赖。请保留项目源码和配置，确认可以重新安装后再单独整理依赖。"),
        );
    }
    if facts.project() || facts.has(SOURCE) {
        return (
            Kind::Dev,
            Advice::Review,
            tr!("发现工程配置或源码，请保留项目，单独核对构建输出和缓存。"),
        );
    }
    if facts.has(GAME) {
        return (
            Kind::Games,
            Advice::Review,
            tr!("可能包含游戏本体、模组与存档，请优先通过游戏平台管理。"),
        );
    }
    // Structural Chromium evidence upgrades a generic-named Cache: a
    // direct `Cache_Data` child is the standard regenerable HTTP cache
    // layout (Riot Client, r2modman and other Electron apps), unlike a
    // same-named folder of opaque files (which stays Suggested) or a
    // project/app/media mixture (guarded out here and above).
    if advice == Advice::Suggested
        && matches!(entry.name.to_ascii_lowercase().as_str(), "cache" | "caches")
        && facts.chromium_cache()
        && !facts.project()
        && !facts.has(
            SOURCE
                | GAME
                | DEPENDENCIES
                | DESC_DEPENDENCIES
                | EXECUTABLE
                | LIBRARY
                | DESC_EXECUTABLE
                | DESC_LIBRARY
                | CREATIVE_PROJECT
                | GUARDED,
        )
        && !facts.software()
        && !facts.dominant(facts.docs)
        && !facts.dominant(facts.media)
    {
        return (
            Kind::Cache,
            Advice::Clean,
            tr!(
                "标准 Chromium 网页缓存（含 Cache_Data），可再生。关闭应用后可清理，下次启动会重新生成；离线内容可能需要重新加载。"
            ),
        );
    }
    if advice == Advice::Review && facts.has(CACHE) {
        return (
            kind,
            Advice::Review,
            tr!("发现缓存子目录，请进入后单独核对缓存，保留其他内容。"),
        );
    }
    if base.0 == Kind::Other || advice == Advice::Clean {
        match kind {
            Kind::Media if facts.dominant(facts.media) => {
                return (
                    kind,
                    Advice::Suggested,
                    tr!("可能包含照片、音视频或创作素材，请逐项整理并保留原件。"),
                );
            }
            Kind::Docs if facts.dominant(facts.docs) => {
                return (
                    kind,
                    Advice::Suggested,
                    tr!("请核对文档版本和备份，优先整理重复副本并保留原件。"),
                );
            }
            Kind::Installers if facts.dominant(facts.packages) => {
                return (
                    kind,
                    Advice::Suggested,
                    tr!("可能包含下载文件或安装包，请核对是否已安装或完整解压。"),
                );
            }
            _ => (),
        }
    }
    base
}

/// Rank by actionability first; the scan resolves ties by size. Keep broad
/// directory names out of the candidate budget unless backed by evidence.
pub fn priority(entry: &Entry, facts: &Facts) -> u8 {
    if !entry.is_dir || !entry.complete || entry.size == 0 || facts.has(GUARDED) {
        return 0;
    }
    let (kind, advice, _) = classify(entry, facts);
    classified_priority(entry, facts, kind, advice)
}

pub(crate) fn classified_priority(entry: &Entry, facts: &Facts, kind: Kind, advice: Advice) -> u8 {
    match advice {
        Advice::Protected => 0,
        Advice::Clean => 4,
        Advice::Suggested if matches!(kind, Kind::Dev | Kind::Other) => 3,
        Advice::Suggested if entry.size >= 8 * MIB => 2,
        Advice::Review if facts.project() || facts.software() || facts.has(GAME) => 1,
        _ if entry.size >= 8 * MIB && version(&entry.name).is_some() => 1,
        _ => 0,
    }
}

pub(crate) fn version(name: &str) -> Option<[u16; 4]> {
    let plain = name.strip_prefix(['v', 'V']).unwrap_or(name);
    let mut parts = plain.split('.');
    let mut out = [0; 4];
    for (i, n) in out.iter_mut().enumerate() {
        match parts.next() {
            Some(part) if part.bytes().all(|b| b.is_ascii_digit()) => *n = part.parse().ok()?,
            None if i == 3 => break,
            _ => return None,
        }
    }
    // Numeric photo and backup directories can also look like versions.
    if parts.next().is_some() || (1900..=2200).contains(&out[0]) {
        return None;
    }
    Some(out)
}

pub fn version_hints(entries: &[Entry]) -> Vec<(usize, String)> {
    let mut latest = HashMap::<&Path, ([u16; 4], &str)>::new();
    let mut candidates = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if !e.is_dir
            || !e.complete
            || e.size == 0
            || !matches!(e.advice, Advice::Review | Advice::Suggested)
        {
            continue;
        }
        let (Some(parent), Some(v)) = (e.path.parent(), version(&e.name)) else {
            continue;
        };
        let newest = latest.entry(parent).or_insert((v, &e.name));
        if v > newest.0 {
            *newest = (v, &e.name);
        }
        candidates.push((i, parent, v));
    }
    candidates
        .into_iter()
        .filter_map(|(i, parent, v)| {
            let (newest, name) = latest[parent];
            (v < newest).then(|| {
                (
                    i,
                    tr!(
                        "同一位置有更高版本「{}」。请在应用或包管理器中核对旧版本是否仍被使用。",
                        name
                    ),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(path: &str) -> Entry {
        let path = Path::new(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: path.to_owned(),
            is_dir: true,
            size: 500 * MIB,
            complete: true,
            modified: Some(SystemTime::now()),
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }
    fn observed(files: &[&str], dirs: &[&str]) -> Facts {
        let mut facts = Facts::default();
        for &file in files {
            facts.observe(OsStr::new(file), false, Some(UNIX_EPOCH));
        }
        for &dir in dirs {
            facts.observe(OsStr::new(dir), true, Some(UNIX_EPOCH));
        }
        facts
    }

    #[test]
    fn dominant_types_and_project_markers_survive_snapshot_roundtrip() {
        let entry = directory("D:/Mix");
        assert_eq!(std::mem::size_of::<Facts>(), FACTS_SIZE);
        for (facts, kind, advice) in [
            (
                observed(&["1.MKV", "图.jpg", "note.txt"], &[]),
                Kind::Media,
                Advice::Suggested,
            ),
            (
                observed(&["a.DOCX", "b.pdf"], &[]),
                Kind::Docs,
                Advice::Suggested,
            ),
            (
                observed(&["a.zip", "b.7z"], &[]),
                Kind::Installers,
                Advice::Suggested,
            ),
            (
                observed(&["a.zip", "b.pdf"], &[]),
                Kind::Other,
                Advice::Review,
            ),
            (observed(&["cargo.TOML"], &[]), Kind::Dev, Advice::Review),
            (
                observed(&[], &["ASSETS", "ProjectSettings"]),
                Kind::Dev,
                Advice::Review,
            ),
            (observed(&[], &["node_modules"]), Kind::Dev, Advice::Review),
            (observed(&["x.pak"], &[]), Kind::Games, Advice::Review),
        ] {
            assert_eq!(Facts::from_bytes(facts.to_bytes()), facts);
            let found = classify(&entry, &facts);
            assert_eq!((found.0, found.1), (kind, advice));
        }
    }

    #[test]
    fn installation_layout_beats_media_document_age_and_cache_rules() {
        let photos = observed(&["banner.png", "icon.png"], &[]);
        let docs = observed(&["a.txt", "b.pdf"], &[]);
        for path in [
            "C:/Program Files (x86)/Microsoft/Edge/Application/159/VisualElements",
            "C:/PROGRAM FILES/Vendor/App/GPUCache",
            "Q:/Users/Example/AppData/Local/Programs/Editor/docs",
            "Q:/ae/Adobe After Effects 2026/Support Files/OpenColorIO-Configs/ACES 1.2",
            "Q:/ps/Adobe Photoshop 2026/Required/DynamicLink/ACES 1.2",
            "Q:/DingDing/main/current_new/plugins/tblive",
            "Q:/Portable/DSH Desktop/resources/app/node_modules/@deepseek-ai",
            "Q:/Dev/Project/node_modules/@scope",
        ] {
            let e = directory(path);
            for facts in [photos, docs] {
                assert_eq!(classify(&e, &facts).1, Advice::Protected, "{path}");
            }
            let mut basket = crate::basket::Basket::default();
            basket.toggle(&e, &Default::default());
            assert!(basket.is_empty());
        }
        for path in [
            "Q:/Art/VisualElements",
            "Q:/Study/ACES 1.2",
            "Q:/Program Files old/Photos",
        ] {
            assert_eq!(
                classify(&directory(path), &photos).1,
                Advice::Suggested,
                "{path}"
            );
        }
        assert_eq!(
            classify(&directory("Q:/project/node_modules"), &Facts::default()).1,
            Advice::Suggested
        );
    }

    #[test]
    fn chromium_programs_are_not_games_and_components_do_not_unlock_cleanup() {
        let app = observed(
            &[
                "Editor.exe",
                "libEGL.dll",
                "CHROME_100_PERCENT.PAK",
                "chrome_200_percent.pak",
                "resources.PAK",
            ],
            &["locales", "resources"],
        );
        let restored = Facts::from_bytes(app.to_bytes());
        assert!(!restored.markers().any(|m| m == "game"));
        let found = classify(&directory("D:/Editor"), &restored);
        assert_eq!((found.0, found.1), (Kind::Apps, Advice::Protected));
        assert_eq!(
            classify(&directory("D:/SteamLibrary/Editor"), &restored).0,
            Kind::Games
        );
        assert_eq!(
            classify(&directory("D:/Games/Editor/Saves"), &restored).1,
            Advice::Protected
        );
        let component = observed(&["resources.pak"], &[]);
        assert_eq!(
            classify(&directory("D:/Editor/GPUCache"), &component).1,
            Advice::Review
        );
    }

    #[test]
    fn chromium_resources_do_not_override_game_assets_or_distribution_markers() {
        for facts in [
            observed(&["editor.exe", "maps.pak", "resources.pak"], &[]),
            observed(&["chrome_200_percent.pak", "editor.exe", "audio.vpk"], &[]),
            observed(&["resources.pak", "editor.exe"], &["steamapps"]),
        ] {
            assert!(facts.markers().any(|m| m == "game"));
            let result = classify(&directory("D:/Client"), &facts);
            assert_eq!((result.0, result.1), (Kind::Games, Advice::Protected));
        }
    }

    #[test]
    fn stale_hint_requires_old_complete_tree_with_non_component_files() {
        let mut entry = directory("D:/Mix");
        entry.modified = Some(UNIX_EPOCH);
        let mut facts = observed(&[], &["sub"]);
        let binaries = observed(&["main.exe", "app.dll"], &[]);
        facts.absorb_newest(&binaries);
        assert_eq!(classify(&entry, &facts).1, Advice::Review);
        let child = observed(&["old.dat"], &[]);
        facts.absorb_newest(&child);
        // Even a stale tree with regular content cannot pass whole-folder
        // preflight while descendant `.exe`/`.dll` components remain:
        // the probe blocks those files individually, so the scan tier
        // is capped to Review with the preflight reason up front.
        let capped = classify(&entry, &facts);
        assert_eq!(capped.1, Advice::Review);
        assert!(capped.2.contains("预检"), "{}", capped.2);
        for when in [None, Some(SystemTime::now())] {
            let mut edited = child;
            edited.observe(OsStr::new("recent.bin"), false, when);
            let mut parent = facts;
            parent.absorb_newest(&edited);
            assert_eq!(classify(&entry, &parent).1, Advice::Review);
        }
        entry.complete = false;
        assert_eq!(classify(&entry, &facts).1, Advice::Review);
        entry.complete = true;
        entry.size -= 1;
        assert_eq!(classify(&entry, &facts).1, Advice::Review);
    }

    #[test]
    fn protected_contents_and_source_override_a_cache_name() {
        let entry = directory("D:/Client/GPUCache");
        assert!(priority(&entry, &Facts::default()) > 0);
        let typed = directory("D:/Client/npm-cache");
        let media = observed(&["001.jpg", "002.png"], &[]);
        assert_eq!(classify(&typed, &media).1, Advice::Suggested);
        for facts in [
            observed(&["app.exe", "app.dll"], &[]),
            observed(&["main.rs"], &[]),
            observed(&["a.pdf", "b.txt"], &[]),
            observed(&["Art.psd"], &[]),
            observed(&["Cut.prproj"], &[]),
        ] {
            assert_ne!(classify(&entry, &facts).1, Advice::Clean);
        }
        assert_eq!(
            classify(&entry, &observed(&["Art.psd"], &[])).1,
            Advice::Review
        );
        let mut parent = observed(&[], &["sub"]);
        parent.absorb_newest(&observed(&[], &[".git"]));
        assert_eq!(classify(&entry, &parent).1, Advice::Protected);
        let mut creative = observed(&[], &["sub"]);
        creative.absorb_newest(&observed(&["Art.psd"], &[]));
        assert_eq!(classify(&entry, &creative).1, Advice::Review);
        assert_eq!(priority(&entry, &parent), 0);
        let system = directory("C:/Windows/GPUCache");
        assert_eq!(priority(&system, &Facts::default()), 0);
    }

    #[test]
    fn project_internal_build_output_aligns_with_preflight() {
        // Descendant-only binaries (target/debug/*.exe + *.dll): preflight
        // probes and blocks every component file, so the scan tier must not
        // be Suggested either.
        let mut with_binaries = observed(&[], &["debug"]);
        with_binaries.absorb_newest(&observed(&["app.exe", "lib.dll"], &[]));
        assert!(with_binaries.has_public_binaries());
        let target = directory("D:/work/app/target");
        let found = classify(&target, &with_binaries);
        assert_eq!(found.1, Advice::Review);
        assert!(found.2.contains("预检"), "{}", found.2);
        // The same folder without binaries keeps its Suggested tier.
        let mut pure = observed(&[], &["debug"]);
        pure.absorb_newest(&observed(&["app.d", "lib.rlib"], &[]));
        assert!(!pure.has_public_binaries());
        assert_eq!(classify(&target, &pure).1, Advice::Suggested);
        // Once scan marks it as project-internal, even the pure output is
        // capped to Review: it belongs to the project, not the loose list.
        pure.mark_project_child();
        assert_eq!(Facts::from_bytes(pure.to_bytes()), pure);
        let capped = classify(&target, &pure);
        assert_eq!(capped.1, Advice::Review);
        assert!(capped.2.contains("完整工程"), "{}", capped.2);
        // A non-build folder with descendant binaries is unaffected (the
        // stale-tree upgrade in the existing test still applies).
        assert!(!build_like("Mix"));
        // Generic internal names inside a project: dominant media would
        // normally upgrade assets to Suggested; the cap holds it at Review.
        let mut assets = observed(&["a.mp4", "b.jpg"], &[]);
        let assets_entry = directory("D:/work/app/assets");
        assert_eq!(classify(&assets_entry, &assets).1, Advice::Suggested);
        assets.mark_project_child();
        assert_eq!(classify(&assets_entry, &assets).1, Advice::Review);
        // Project-child marking absent downwards: absorb must not invent it.
        let mut parent = observed(&[], &["sub"]);
        parent.absorb_newest(&assets);
        assert!(!parent.project_child());
    }

    #[test]
    fn chromium_structure_promotes_only_clean_generic_caches() {
        let riot = directory("D:/Users/u/AppData/Roaming/Riot Client/Cache");
        let standard = observed(&["index"], &["Cache_Data", "No_Vary_Search"]);
        let promoted = classify(&riot, &standard);
        assert_eq!((promoted.0, promoted.1), (Kind::Cache, Advice::Clean));
        assert!(promoted.2.contains("Cache_Data"), "{}", promoted.2);
        // Project mixture: sources beside Cache_Data keep it out of green.
        let mut mixed = standard;
        mixed.observe(OsStr::new("main.rs"), false, Some(UNIX_EPOCH));
        assert_eq!(classify(&riot, &mixed).1, Advice::Review);
        // Opaque files without the Chromium layout stay Suggested.
        let opaque = observed(&["a", "b"], &[]);
        assert_eq!(classify(&riot, &opaque).1, Advice::Suggested);
        // Media-dominant contents are not a web cache.
        let mut media = standard;
        media.observe(OsStr::new("a.mp4"), false, Some(UNIX_EPOCH));
        media.observe(OsStr::new("b.jpg"), false, Some(UNIX_EPOCH));
        media.observe(OsStr::new("c.mp4"), false, Some(UNIX_EPOCH));
        assert_ne!(classify(&riot, &media).1, Advice::Clean);
    }

    #[test]
    fn descendant_dependencies_and_components_surface_before_preflight() {
        // npm-cache holding an `_npx` dependency tree.
        let npm = directory("D:/Users/u/.lody/npm-cache");
        let mut inner = observed(&[], &["node_modules"]);
        inner.absorb_newest(&observed(&["index.js"], &[]));
        let mut facts = observed(&["blob"], &["_cacache", "_npx", "_logs"]);
        facts.absorb_newest(&inner);
        assert!(facts.desc_dependencies());
        let blocked = classify(&npm, &facts);
        assert_eq!(blocked.1, Advice::Review);
        assert!(blocked.2.contains("预检"), "{}", blocked.2);
        // Update-download folder whose payload is one protected exe.
        let download = directory("D:/ProgramData/Thunder/XLLiveUD/Download");
        let mut payload = observed(&[], &["hash"]);
        payload.absorb_newest(&observed(&["payload.exe"], &[]));
        assert!(payload.has_component_descendant());
        let found = classify(&download, &payload);
        assert_eq!(found.1, Advice::Review);
        assert!(found.2.contains("预检"), "{}", found.2);
    }

    #[test]
    fn version_hints_compare_numeric_peers_only() {
        let mut rows = [
            directory("D:/Sdk/v3.9.4"),
            directory("D:/Sdk/3.10.0"),
            directory("D:/Other/3.8.0"),
            directory("D:/Sdk/2024.10.12"),
            directory("D:/Sdk/2025.10.12"),
            directory("D:/Sdk/4.0.0"),
        ];
        rows[5].advice = Advice::Protected;
        let hints = version_hints(&rows);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].0, 0);
        assert!(hints[0].1.contains("3.10.0"));
    }
}
