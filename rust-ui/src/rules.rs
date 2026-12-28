//! Metadata-only decisions. Never infer last use from directory modification times.
use super::{Advice, Kind, blocked, dir_kind, file_kind, key};
use crate::tr;
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

type ResultRow = (Kind, Advice, &'static str);
const MIB: u64 = 1024 * 1024;

// These managers install executable plugins under cache-like paths. Never
// infer an installation from an isolated "plugins" or "cache" directory.
pub(crate) fn plugin_tree(path: &Path) -> bool {
    path.ancestors().any(|p| {
        let Some(name) = p.file_name() else {
            return false;
        };
        if name.eq_ignore_ascii_case(".codex-plugin") || name.eq_ignore_ascii_case(".claude-plugin")
        {
            return true;
        }
        let is_plugins = name.eq_ignore_ascii_case("plugins");
        let is_extensions = name.eq_ignore_ascii_case("extensions");
        let is_skills = name.eq_ignore_ascii_case("skills");
        if !is_plugins && !is_extensions && !is_skills {
            return false;
        }
        let Some(parent) = p.parent().and_then(Path::file_name) else {
            return false;
        };
        match parent
            .to_str()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            ".codex" | ".claude" | ".qclaw" | ".openclaw" => is_plugins || is_skills,
            ".agents" => is_skills,
            ".vscode" | ".vscode-insiders" | ".cursor" | ".windsurf" | ".vscode-server" => {
                is_extensions
            }
            _ => false,
        }
    })
}

pub(crate) fn download_marker(ext: &str) -> bool {
    matches!(
        ext,
        "crdownload" | "qkdownloading" | "part" | "bc!" | "aria2" | "xltd"
    )
}

fn download_context(path: &str) -> bool {
    path.split('\\').any(|part| {
        let part = part.trim();
        part == "downloads"
            || part == "download"
            || part == "downloaded files"
            || part.contains("download")
            || part == "迅雷下载"
            || part == "下载目录"
            || part == "下载文件"
            || part.ends_with("下载")
    })
}

fn old_enough(modified: Option<SystemTime>, days: u64) -> bool {
    modified
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= Duration::from_secs(days * 86_400))
}

/// Downloads often contain old installers and archives that must stay
/// separate from application components. Only old, reasonably large files in
/// a download area are surfaced, and only for manual review (never Clean).
pub(crate) fn historical_installer(path: &Path, modified: Option<SystemTime>, size: u64) -> bool {
    if size < 8 * MIB || !old_enough(modified, 90) {
        return false;
    }
    let lower = key(path);
    if !download_context(&lower) {
        return false;
    }
    let name = lower.rsplit('\\').next().unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    matches!(
        ext,
        "exe"
            | "msi"
            | "msix"
            | "msixbundle"
            | "appx"
            | "appxbundle"
            | "apk"
            | "zip"
            | "rar"
            | "7z"
            | "tar"
            | "gz"
            | "xz"
            | "tgz"
            | "iso"
            | "img"
            | "wim"
            | "esd"
            | "cab"
    )
}

fn has_segment(path: &str, names: &[&str]) -> bool {
    path.split('\\').any(|part| names.contains(&part))
}

fn browser_profile(path: &str) -> bool {
    let parts: Vec<&str> = path.split('\\').collect();
    parts.windows(3).any(|w| {
        matches!(
            (w[0], w[1], w[2]),
            ("google", "chrome", "user data")
                | ("microsoft", "edge", "user data")
                | ("bravesoftware", "brave-browser", "user data")
                | (_, "arc", "user data")
        )
    }) || parts.windows(2).any(|w| w == ["mozilla", "firefox"])
}

// The suffix case must come from the original path: the shared key() form
// is lowercased, which would destroy the not-all-lowercase evidence that
// separates a random Codex suffix from words such as "config".
fn codex_temp_git(path: &str) -> bool {
    let parts: Vec<&str> = path.split('\\').collect();
    let tmp = parts.iter().position(|p| p.eq_ignore_ascii_case(".tmp"));
    let codex = parts.iter().position(|p| p.eq_ignore_ascii_case(".codex"));
    let (Some(codex), Some(tmp)) = (codex, tmp) else {
        return false;
    };
    if codex >= tmp {
        return false;
    }
    parts.get(tmp + 1).is_some_and(|p| {
        p.strip_prefix("git-").is_some_and(|suffix| {
            suffix.len() == 6
                && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                && !suffix.bytes().all(|b| b.is_ascii_lowercase())
        })
    })
}

fn early_protection(path: &str, dir: bool, ext: &str, original_case: &str) -> Option<ResultRow> {
    // Codex session archives, temporary plugin checkouts and marketplace
    // state are user/assistant state, not generic temporary files.
    if has_segment(path, &[".codex"]) {
        let parts: Vec<&str> = path.split('\\').collect();
        if let Some(at) = parts.iter().position(|p| *p == ".codex") {
            let rest = &parts[at + 1..];
            if rest
                .first()
                .is_some_and(|p| matches!(*p, "archived_sessions" | "history" | "memories"))
            {
                return Some((
                    Kind::Dev,
                    Advice::Protected,
                    tr!("Codex 归档会话或助手状态，删除可能丢失工作记录。"),
                ));
            }
            if rest.contains(&".tmp") {
                if codex_temp_git(original_case) {
                    return Some((
                        Kind::Dev,
                        Advice::Review,
                        tr!("Codex 临时 Git 仓库，可能包含尚未合并的改动，请先核对。"),
                    ));
                }
                if has_segment(
                    path,
                    &[
                        "plugins",
                        "bundled-marketplaces",
                        "marketplaces",
                        "codex-plus-plugin-market",
                        ".agents",
                    ],
                ) || path.contains("staging-")
                {
                    return Some((
                        Kind::Dev,
                        Advice::Protected,
                        tr!("Codex 临时插件或插件市场状态，删除可能影响插件和技能使用。"),
                    ));
                }
                return Some((
                    Kind::Dev,
                    Advice::Review,
                    tr!("Codex 临时目录，可能混有插件、市场状态或临时仓库，请进入后单独核对。"),
                ));
            }
            if rest.first().is_some_and(|p| *p == "cache") {
                return Some((
                    Kind::Dev,
                    Advice::Review,
                    tr!("Codex 缓存可能保存会话索引或助手状态，请确认无需保留后再清理。"),
                ));
            }
        }
    }
    // QClaw keeps skills, memory, tasks and updater staging under its own
    // directories. Only suffix names below the app anchor are considered so
    // an unrelated parent such as Temp/Projects cannot change the decision.
    let parts: Vec<&str> = path.split('\\').collect();
    if let Some(at) = parts
        .iter()
        .position(|p| matches!(*p, ".qclaw" | "openclaw" | "qclaw"))
    {
        let suffix = &parts[at + 1..];
        if suffix.contains(&"ollama-runtime-staging") {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("QClaw 本地运行时暂存包，可能是离线运行所需的唯一副本，请先在应用内核对。"),
            ));
        }
        if suffix.is_empty()
            || suffix
                .first()
                .is_some_and(|p| matches!(*p, "skills" | "plugins" | "memory" | "tasks" | "config"))
        {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("QClaw 技能、配置、记忆或任务数据，请通过 QClaw 自身管理。"),
            ));
        }
        if suffix
            .first()
            .is_some_and(|p| matches!(*p, "cache" | "caches" | "logs" | "log" | "temp" | "tmp"))
        {
            // Explicit cache/log subfolders stay independently classified.
        } else {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("QClaw 应用数据或运行组件，删除可能影响技能和任务。"),
            ));
        }
    }
    // Antigravity keeps assistant sessions/state mixed with Chromium caches.
    let antigravity = parts.iter().position(|p| {
        matches!(*p, "antigravity" | "antigravity-cli" | "antigravity-ide")
            || p.starts_with("antigravity")
    });
    if let Some(at) = antigravity
        && (parts.contains(&".gemini") || parts.contains(&"appdata"))
    {
        let suffix = &parts[at + 1..];
        if suffix.iter().any(|p| {
            matches!(
                *p,
                "gpucache" | "code cache" | "shadercache" | "dawncache" | "grshadercache"
            )
        }) {
            return Some((
                Kind::Other,
                Advice::Clean,
                tr!("Chromium 图形或代码缓存。关闭应用后可清理，下次启动会重新生成。"),
            ));
        }
        if suffix
            .iter()
            .any(|p| matches!(*p, "cache" | "caches" | "temp" | "tmp" | "logs" | "log"))
        {
            return Some((
                Kind::Dev,
                Advice::Review,
                tr!("Antigravity 缓存或临时目录可能混有助手会话和登录状态，请先在应用内核对。"),
            ));
        }
        return Some((
            Kind::Dev,
            Advice::Protected,
            tr!("Antigravity 助手会话、配置或登录状态，请保留并使用应用内管理。"),
        ));
    }
    // WeChat account cache/temp is mixed with account state; only explicitly
    // separated chat attachments remain protected by the path signature.
    if let Some(at) = parts.iter().position(|p| *p == "xwechat_files") {
        let suffix = &parts[at + 1..];
        if suffix
            .iter()
            .any(|p| matches!(*p, "cache" | "caches" | "temp" | "tmp" | "log" | "logs"))
        {
            return Some((
                Kind::Other,
                Advice::Review,
                tr!("微信账号目录中的缓存或临时项可能混有账号状态，请先退出微信并核对内容。"),
            ));
        }
        // The account folder itself is mixed user data, not a cleanup target.
        if suffix.len() == 1 {
            return Some((
                Kind::Other,
                Advice::Protected,
                tr!("微信账号目录包含聊天记录、附件和缓存，请进入后单独核对缓存。"),
            ));
        }
    }
    // Jianying installed apps and user projects are protected, while known
    // regenerable Chromium/CEF caches can still be handled independently.
    if let Some(at) = parts
        .iter()
        .position(|p| p.contains("jianyingpro") || p.contains("jianyinghubmcp"))
    {
        let suffix = &parts[at + 1..];
        if parts[at].contains("jianyinghubmcp") {
            return Some((
                Kind::Apps,
                Advice::Protected,
                tr!("剪映 MCP 运行时组件，单独删除可能影响连接功能。"),
            ));
        }
        if suffix.contains(&"apps") {
            return Some((
                Kind::Apps,
                Advice::Protected,
                tr!("剪映安装组件，请通过应用自身升级或卸载。"),
            ));
        }
        if suffix.iter().any(|p| *p == "projects" || *p == "drafts") {
            return Some((
                Kind::Media,
                Advice::Protected,
                tr!("剪映工程或草稿可能包含唯一素材和编辑记录，请先备份。"),
            ));
        }
        if suffix.is_empty() {
            return Some((
                Kind::Apps,
                Advice::Protected,
                tr!("剪映应用目录可能包含安装组件、工程和用户数据，请通过应用自身管理。"),
            ));
        }
        if suffix.len() == 1 && suffix[0] == "user data" {
            return Some((
                Kind::Media,
                Advice::Protected,
                tr!("剪映用户数据混合工程、配置和缓存，不能整夹删除。请进入后单独核对缓存。"),
            ));
        }
        if suffix.first().is_some_and(|p| *p == "user data") {
            let inside = &suffix[1..];
            if !inside.iter().any(|p| {
                matches!(
                    *p,
                    "cache"
                        | "caches"
                        | "code cache"
                        | "gpucache"
                        | "shadercache"
                        | "temp"
                        | "tmp"
                        | "logs"
                        | "cef"
                )
            }) {
                return Some((
                    Kind::Media,
                    Advice::Review,
                    tr!("剪映用户数据可能包含工程配置或素材，请先在剪映中核对。"),
                ));
            }
        } else if !suffix
            .iter()
            .any(|p| matches!(*p, "cef" | "cache" | "caches" | "code cache" | "gpucache"))
            && !suffix.is_empty()
        {
            return Some((
                Kind::Apps,
                Advice::Protected,
                tr!("剪映应用目录可能包含安装组件、工程和用户数据，请通过应用自身管理。"),
            ));
        }
    }
    // Android SDK system images are installed emulator components.
    if path.contains("android\\sdk\\system-images")
        || path.contains("android\\sdk\\emulator")
        || path.contains("android\\sdk\\platforms")
    {
        return Some((
            Kind::Dev,
            Advice::Protected,
            tr!("Android SDK 或模拟器组件镜像，请通过 SDK Manager 管理。"),
        ));
    }
    // Adobe media caches are regenerable, but only in Adobe's own cache
    // locations; installation and project files remain protected/review.
    if path.contains("adobe\\") && has_segment(path, &["media cache", "media cache files"]) {
        return Some((
            Kind::Media,
            Advice::Clean,
            tr!("Adobe 媒体缓存，关闭 Premiere/After Effects 等程序后可清理，下次会重新生成。"),
        ));
    }
    // Vulkan and shader caches are real regenerable GPU caches only under
    // vendor/system cache locations, not arbitrary folders with short names.
    let gpu_owner = has_segment(path, &["amd", "nvidia", "intel"])
        || path.ends_with("\\d3dscache")
        || path.contains("\\microsoft\\directx shader cache");
    if gpu_owner
        && has_segment(
            path,
            &[
                "dxcache",
                "dxcache2",
                "glcache",
                "vkcache",
                "vk_cache",
                "vulkan",
                "vulkan cache",
                "shadercache",
                "shader cache",
                "d3dscache",
                "directx shader cache",
                "dawncache",
                "graphitecache",
                "grshadercache",
            ],
        )
    {
        return Some((
            Kind::Dev,
            Advice::Clean,
            tr!("显卡驱动或着色器编译缓存。退出相关程序后可清理，下次运行可能需要重新编译。"),
        ));
    }
    if has_segment(
        path,
        &["grshadercache", "dawngraphitecache", "dawnwebgpucache"],
    ) {
        return Some((
            Kind::Other,
            Advice::Clean,
            tr!("Chromium 图形或着色器缓存。关闭应用后可清理，下次启动会重新生成。"),
        ));
    }
    // Browser offline/session/login state must not be swept into web cache.
    if browser_profile(path) {
        let profile = parts
            .iter()
            .position(|p| *p == "user data" || *p == "firefox")
            .map_or(&parts[..], |at| &parts[at + 1..]);
        if profile.iter().any(|p| {
            matches!(
                *p,
                "cookies" | "login data" | "web data" | "local state" | "preferences" | "logins"
            )
        }) {
            return Some((
                Kind::Other,
                Advice::Protected,
                tr!("浏览器登录、Cookie 或配置状态，请保留或通过浏览器自身清理。"),
            ));
        }
        if profile.iter().any(|p| {
            matches!(
                *p,
                "offlinecache"
                    | "service worker"
                    | "cachestorage"
                    | "indexdb"
                    | "indexeddb"
                    | "local storage"
                    | "session storage"
                    | "sessionstorage"
            )
        }) {
            return Some((
                Kind::Other,
                Advice::Review,
                tr!(
                    "浏览器离线内容、站点数据或登录状态，不能一概当作网页缓存，请先在浏览器内核对。"
                ),
            ));
        }
    }
    // Game saves are identified structurally from save files/folders rather
    // than from the short name "存档" alone.
    if matches!(ext, "sav" | "save" | "srm" | "dsv" | "sl2")
        && (path.contains("存档")
            || has_segment(
                path,
                &["saves", "savegames", "saved games", "game", "steam", "游戏"],
            ))
    {
        return Some((
            Kind::Games,
            Advice::Protected,
            tr!("游戏存档或玩家资料。请先通过游戏内备份或云同步核对进度。"),
        ));
    }
    if dir && has_segment(path, &["saved games", "savegames"]) {
        return Some((
            Kind::Games,
            Advice::Protected,
            tr!("游戏存档或玩家资料。请先通过游戏内备份或云同步核对进度。"),
        ));
    }
    None
}

// Match complete components. A path like `npm-cache-old` is not an npm cache.
fn signature(path: &str, kind: Kind) -> Option<ResultRow> {
    let mut prev = "";
    let mut before = "";
    let mut browser = false;
    let mut editor = false;
    let mut chat = false;
    let mut wechat = false;
    let mut codex = false;
    let mut claude = false;
    let mut gemini = false;
    let mut torch = false;
    let mut game = false;
    let mut found = None;
    for part in path.split('\\') {
        if matches!(part, ".git" | ".ssh" | ".gnupg" | "ntuser.dat") {
            return Some((
                kind,
                Advice::Protected,
                tr!("此处可能保存版本记录、登录配置或用户密钥，请保留。"),
            ));
        }
        if wechat && matches!(part, "db_storage" | "msg") || prev == "tdata" && part == "key_datas"
        {
            return Some((
                kind,
                Advice::Protected,
                tr!("聊天记录、附件或登录数据，请通过应用内的存储管理处理。"),
            ));
        }
        if codex && matches!(part, "sessions" | "worktrees" | "auth.json")
            || claude
                && matches!(
                    part,
                    "projects" | "worktrees" | "credentials" | ".credentials.json"
                )
            || gemini && matches!(part, "brain" | "config" | "antigravity-ide")
        {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("开发助手的项目、会话或配置数据，删除可能丢失工作记录。"),
            ));
        }
        if (before, prev, part) == ("appdata", "roaming", "npm") {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("npm 全局安装的命令行工具。删除后需要重新安装。"),
            ));
        }
        if matches!(
            part,
            "lxss" | "wsl" | "virtual machines" | "virtualbox vms" | "vmware"
        ) {
            return Some((
                Kind::Dev,
                Advice::Protected,
                tr!("虚拟机或 Linux 子系统可能保存完整的系统和个人文件。请先导出备份。"),
            ));
        }
        if part == "saved games"
            || game && matches!(part, "save" | "saves" | "savegames" | "userdata" | "存档")
        {
            return Some((
                Kind::Games,
                Advice::Protected,
                tr!("游戏存档或玩家资料。请先通过游戏内的备份或云同步功能核对进度。"),
            ));
        }
        let game_library = matches!(
            part,
            "epicgameslauncher"
                | "steamapps"
                | "steamlibrary"
                | "epic games"
                | "wegameapps"
                | "riot games"
                | ".minecraft"
                | "xboxgames"
                | "hmcl"
                | "r2modmanplus-local"
        );
        game |= game_library || matches!(part, "steam" | "games" | "游戏");
        let hit = match (before, prev, part) {
            (_, "programdata", "package cache") => (
                Kind::Installers,
                Advice::Review,
                tr!("这些安装包用于修复、升级或卸载软件。请通过系统的应用管理处理。"),
            ),
            ("programdata", "nvidia corporation", "downloader" | "nv_cache") => (
                Kind::Installers,
                Advice::Suggested,
                tr!("显卡驱动下载缓存。请先确认驱动已安装完毕、无需回退，再通过驱动工具整理。"),
            ),
            (_, _, "ms-playwright" | "playwright-browsers") => (
                Kind::Dev,
                Advice::Review,
                tr!("自动化测试使用的浏览器组件。删除后需重新安装，请先确认项目依赖。"),
            ),
            (_, _, "npm-cache")
            | (_, "pip" | "uv" | "yarn", "cache")
            | (_, ".cargo", "registry" | "git")
            | (_, ".gradle", "caches")
            | (_, "miniconda3" | "anaconda3" | "conda", "pkgs")
            | ("go", "pkg", "mod") => (
                Kind::Dev,
                Advice::Clean,
                tr!("包管理器的下载缓存。关闭构建任务后可清理，下次安装可能需要联网。"),
            ),
            (
                _,
                _,
                "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | "go-build"
                | ".next" | ".nuxt" | ".turbo" | ".svelte-kit" | ".parcel-cache",
            ) => (
                Kind::Dev,
                Advice::Clean,
                tr!("开发工具生成的编译或测试缓存。停止相关任务后可清理，下次构建会重新生成。"),
            ),
            (_, ".triton", "cache")
            | (_, "amd" | "nvidia", "dxcache" | "glcache")
            | (_, "intel", "shadercache")
            | ("appdata", "local", "d3dscache") => (
                Kind::Dev,
                Advice::Clean,
                tr!("显卡编译缓存。退出相关程序后可清理，下次运行可能需要重新编译。"),
            ),
            (_, _, "inductor") if torch => (
                Kind::Dev,
                Advice::Clean,
                tr!("PyTorch 编译缓存，可在任务停止后清理。请保留模型文件。"),
            ),
            (
                _,
                _,
                "cache" | "cache2" | "code cache" | "gpucache" | "dawncache" | "shadercache"
                | "offlinecache",
            ) if browser => (
                Kind::Other,
                Advice::Clean,
                tr!("浏览器网页缓存。关闭浏览器后可清理，离线内容可能需要重新加载。"),
            ),
            (_, _, "cache" | "cacheddata" | "code cache" | "gpucache" | "dawncache")
                if editor || chat =>
            {
                (
                    if editor { Kind::Dev } else { Kind::Other },
                    Advice::Clean,
                    tr!("应用界面缓存。关闭应用后可清理，下次启动会重新生成。"),
                )
            }
            (_, _, "logs" | ".tmp" | "debug") if codex || claude || gemini => (
                Kind::Dev,
                Advice::Clean,
                tr!("开发助手的日志或临时文件。确认无需排查问题后可清理。"),
            ),
            (_, _, "cache" | "temp" | "radium" | "update" | "log") if wechat => (
                Kind::Other,
                Advice::Clean,
                tr!("微信缓存、更新包或日志。退出微信后可清理，保留聊天记录和已接收文件。"),
            ),
            (_, "cloudmusic", "cache" | "webdata")
            | (_, "qqmusic", "cache")
            | (_, "spotify", "data") => (
                Kind::Media,
                Advice::Clean,
                tr!("音乐应用的播放缓存，清理后再次播放可能需要联网。"),
            ),
            (_, "pnpm", "store" | "content-v2")
            | (_, _, ".pnpm-store")
            | (_, ".nuget", "packages")
            | (_, "nuget", "v3-cache")
            | (_, ".m2", "repository") => (
                Kind::Dev,
                Advice::Suggested,
                tr!("多个项目可能共用此组件仓库，请通过包管理器检查并清理不再使用的版本。"),
            ),
            (_, _, "node_modules" | ".npm") => (
                Kind::Dev,
                Advice::Suggested,
                tr!("项目依赖或独立运行环境。请先确认能重新安装依赖，并保留源码和配置。"),
            ),
            (
                _,
                _,
                ".ollama"
                | "ollama"
                | "huggingface"
                | ".lmstudio"
                | "lm studio"
                | "lm-studio"
                | "comfyui"
                | "stable-diffusion-webui",
            ) => (
                Kind::Dev,
                Advice::Review,
                tr!("本地模型、配置或工作流。请在应用内核对使用中的模型，保留自定义内容。"),
            ),
            (_, _, "docker" | "virtualbox") => (
                Kind::Dev,
                Advice::Review,
                tr!("容器或虚拟机数据可能包含实际工作文件。请通过对应软件管理镜像和磁盘。"),
            ),
            (_, "steamapps", "downloading") => (
                Kind::Games,
                Advice::Suggested,
                tr!("Steam 下载中的游戏文件。清理前请核对下载队列，避免丢失进度。"),
            ),
            _ if game_library => (
                Kind::Games,
                Advice::Review,
                tr!("游戏库或启动器数据。请确认存档和模组已备份，优先从游戏平台卸载。"),
            ),
            (_, _, "onedrive") => (
                kind,
                Advice::Review,
                tr!("同步目录中的删除操作可能同步到云端。可在同步软件中选择仅在线保留。"),
            ),
            (
                _,
                _,
                "adobe"
                | "adobe premiere pro"
                | "adobe after effects"
                | "adobe photoshop"
                | "adobe lightroom",
            ) => (
                Kind::Media,
                Advice::Review,
                tr!("创意软件及项目资料可能混放，请在应用内清理媒体缓存，保留原始素材。"),
            ),
            _ => {
                browser |= matches!(
                    (before, prev, part),
                    ("google", "chrome", "user data")
                        | ("microsoft", "edge", "user data")
                        | ("bravesoftware", "brave-browser", "user data")
                        | (_, "arc", "user data")
                        | (_, "mozilla", "firefox")
                );
                wechat |= part == "xwechat_files";
                codex |= part == ".codex";
                claude |= part == ".claude";
                gemini |= part == ".gemini";
                editor |= codex
                    || claude
                    || gemini
                    || matches!(
                        (prev, part),
                        (
                            "roaming" | "local",
                            "code" | "cursor" | "windsurf" | "codex" | "claude" | "antigravity"
                        ) | (_, "trae" | "qoder")
                    );
                chat |= matches!(
                    part,
                    "discord" | "larkshell" | "teams" | "slack" | "telegram desktop"
                );
                torch |= (prev, part) == (".cache", "torch");
                before = prev;
                prev = part;
                continue;
            }
        };
        found = Some(hit);
        before = prev;
        prev = part;
    }
    found
}

// Match complete components, not names such as VisualElements or ACES which
// also occur in user projects. The same guard runs when preflight walks a tree.
fn installation(path: &str) -> bool {
    let mut parts = path.split('\\').filter(|s| !s.is_empty());
    let Some(first) = parts.next() else {
        return false;
    };
    let root = if first.ends_with(':') {
        parts.next().unwrap_or_default()
    } else {
        first
    };
    if matches!(root, "program files" | "program files (x86)") {
        return true;
    }
    let (mut older, mut prev) = ("", root);
    for part in parts {
        if matches!((older, prev, part), ("appdata", "local", "programs"))
            || matches!(
                (prev, part),
                ("resources", "app" | "app.asar" | "app.asar.unpacked")
                    | ("current_new" | "current", "plugins")
                    | ("support files", "opencolorio-configs")
                    | ("required", "dynamiclinkmediaserver" | "dynamiclinkmanager")
            )
            || (prev.starts_with("adobe ")
                && matches!(
                    part,
                    "support files" | "required" | "plug-ins" | "presets" | "locales"
                ))
        {
            return true;
        }
        older = prev;
        prev = part;
    }
    false
}

// A component name needs an installation anchor. Package stores contain
// copies of dependency trees, so don't infer a live runtime from them.
fn runtime_component(path: &str, dir: bool) -> bool {
    let mut app = false;
    let mut extension = false;
    let mut store = false;
    let (mut older, mut prev) = ("", "");
    let mut parts = path.split('\\').peekable();
    while let Some(part) = parts.next() {
        if !dir && parts.peek().is_none() {
            break;
        }
        app |= older == "appdata"
            && matches!(prev, "local" | "locallow" | "roaming")
            && !matches!(part, "temp" | "tmp" | "downloads");
        extension |= matches!(older, "plugins" | "extensions" | "plug-ins")
            || matches!(
                prev,
                ".codex"
                    | ".agents"
                    | ".claude"
                    | ".cursor"
                    | ".gemini"
                    | ".windsurf"
                    | ".opencode"
            ) && matches!(part, "agents" | "skills" | "extensions" | "plugins");
        store |= matches!(
            (prev, part),
            ("yarn" | "uv" | "pip", "cache") | (".cache", "uv" | "yarn" | "pip")
        ) || matches!(part, "npm-cache" | ".pnpm-store");
        if !store
            && ((app || extension)
                && matches!(
                    part,
                    "node_modules"
                        | "site-packages"
                        | "venv"
                        | ".venv"
                        | "skills"
                        | "references"
                        | "agents"
                        | "icons"
                        | "assets"
                )
                || part == "site-packages" && (prev == "lib" || prev.starts_with("python3.")))
        {
            return true;
        }
        older = prev;
        prev = part;
    }
    false
}

fn pnpm_store_descendant(path: &Path) -> bool {
    let lowered = super::key(path);
    let mut segments = lowered.split('\\');
    segments.any(|segment| segment == ".pnpm-store") && segments.next().is_some()
}

pub(super) fn evaluate(
    path: &Path,
    dir: bool,
    modified: Option<SystemTime>,
    measured: Option<(u64, bool)>,
) -> ResultRow {
    let row = evaluate_inner(path, dir, modified, measured);
    match super::library_guard(path) {
        Some(super::LibraryGuard::Originals) => (
            row.0,
            Advice::Protected,
            tr!(
                "位于素材库的回收目录内，是可恢复的原始素材。删除原件会让已删除素材无法恢复，请在素材库内确认处理。"
            ),
        ),
        Some(super::LibraryGuard::Backup) if row.1 != Advice::Protected => (
            row.0,
            Advice::Review,
            tr!("位于素材库备份目录，可能保存库的备份与索引，请先核对备份再单独处理。"),
        ),
        Some(super::LibraryGuard::Library) if row.1 != Advice::Protected => (
            row.0,
            Advice::Review,
            tr!(
                "位于素材库目录内，可能包含预览、索引或库数据。请进入子目录逐项核对，不要把预览或索引当作可直接清理的原件。"
            ),
        ),
        _ if row.1 == Advice::Suggested && pnpm_store_descendant(path) => (
            row.0,
            Advice::Review,
            tr!(
                "位于 pnpm 内容寻址存储内，文件可能被多个项目硬链接引用，请通过包管理器检查并清理，不要逐个删除。"
            ),
        ),
        _ => row,
    }
}

fn evaluate_inner(
    path: &Path,
    dir: bool,
    modified: Option<SystemTime>,
    measured: Option<(u64, bool)>,
) -> ResultRow {
    let original = path;
    let path = key(path);
    let name = path.rsplit('\\').next().unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let kind = if dir {
        dir_kind(name)
    } else if ext == "ts"
        && path.rsplit('\\').nth(1).is_some_and(|parent| {
            matches!(
                parent,
                "video" | "videos" | "movies" | "视频" | "影视" | "动漫"
            )
        })
    {
        Kind::Media
    } else {
        file_kind(ext)
    };
    if plugin_tree(original) {
        return (
            Kind::Dev,
            Advice::Protected,
            tr!("此处保存已安装的插件或技能，删除会影响使用。请通过所属应用管理。"),
        );
    }
    if installation(&path) {
        return super::component();
    }
    if blocked(&path) || name == "appdata" {
        return (
            kind,
            Advice::Protected,
            tr!("磁盘根目录、系统组件或应用数据目录，不能整体清理。"),
        );
    }
    // Database bodies/sidecars and virtual-disk files are hard-protected at
    // every path, not only under AppData-style segments: they hold user or
    // library state, and the scan, basket and preflight all share this rule.
    // A merely same-named directory is handled by the facts rules instead.
    if !dir && super::database_file_name(name) {
        return (Kind::Apps, Advice::Protected, super::database_reason());
    }
    if !dir && super::virtual_disk_file_name(name) {
        return (Kind::Dev, Advice::Protected, super::virtual_disk_reason());
    }
    if dir
        && matches!(
            name,
            ".codex" | ".claude" | ".gemini" | "xwechat_files" | "telegram desktop"
        )
    {
        return (
            kind,
            Advice::Protected,
            tr!("此目录含应用配置或会话数据，请进入后单独检查缓存。"),
        );
    }
    // Check the environment and its descendants, including when preflight
    // sees them while inspecting a parent. A file named `venv` does not count.
    if path.contains("venv")
        && original.ancestors().skip(usize::from(!dir)).any(|p| {
            p.file_name().is_some_and(super::python_env_name) && super::python_app(p).is_some()
        })
    {
        return (
            Kind::Dev,
            Advice::Protected,
            tr!(
                "此目录可能是软件自带的 Python 运行环境。单独删除可能导致软件无法运行，请通过软件自身管理。"
            ),
        );
    }
    if name == "node_modules"
        && dir
        && (path.contains(r"\.dsh\")
            || path.contains(r"\.dsh-beta\")
            || path.contains(r"\.pi\agent\npm\"))
    {
        return super::component();
    }
    if runtime_component(&path, dir) {
        return super::component();
    }
    let hit = signature(&path, kind);
    if let Some(guard @ (_, Advice::Protected, _)) = hit {
        return guard;
    }
    if !dir && download_marker(ext) {
        let stale = modified
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(30 * 86_400));
        return if stale && measured.is_none_or(|(bytes, complete)| complete && bytes >= 8 * MIB) {
            (
                Kind::Installers,
                Advice::Suggested,
                tr!("疑似未完成下载，至少 30 天未修改。请在下载器中确认是否还要续传。"),
            )
        } else {
            (
                Kind::Installers,
                Advice::Review,
                tr!("可能是正在下载或等待续传的文件，请先在下载器中核对任务。"),
            )
        };
    }
    let original_case = original
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\");
    if let Some(row) = early_protection(&path, dir, ext, &original_case) {
        // Regenerable cache shortcuts must not bypass the completeness gate:
        // an unmeasured or empty folder is always shown for review.
        if row.1 == Advice::Clean
            && let Some((size, complete)) = measured
            && (!complete || size == 0)
        {
            return (
                row.0,
                Advice::Review,
                if !complete {
                    tr!("容量尚未完整统计，请等待扫描结束或检查跳过的项目。")
                } else {
                    tr!("未统计到可释放的空间。零字节不代表目录内没有文件。")
                },
            );
        }
        return row;
    }
    let kind = hit.map_or(kind, |hit| hit.0);
    if let Some((size, complete)) = measured {
        if !complete {
            return (
                kind,
                Advice::Review,
                tr!("容量尚未完整统计，请等待扫描结束或检查跳过的项目。"),
            );
        }
        if size == 0 {
            return (
                kind,
                Advice::Review,
                tr!("未统计到可释放的空间。零字节不代表目录内没有文件。"),
            );
        }
    }
    if dir && matches!(name, "venv" | ".venv") {
        return (
            Kind::Dev,
            Advice::Review,
            tr!("目录名通常用于 Python 虚拟环境。请先核对项目依赖，确认能重建环境后再处理。"),
        );
    }
    let old = |days: u64| {
        modified
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(days * 86_400))
    };
    // A log or recovery copy should not inherit cleanup advice from its folder.
    // Keep the stronger path protections and completeness checks above.
    if !dir && matches!(ext, "log" | "bak" | "old") {
        if ext != "log" {
            return (
                kind,
                Advice::Review,
                tr!("可能是恢复或回退用的备份。确认有可用的新副本前，请保留。"),
            );
        }
        return (
            kind,
            Advice::Review,
            tr!("日志可能用于排查故障或恢复数据，建议保留，优先在所属软件内管理。"),
        );
    }
    // An npm cache inside an update/install staging tree is not the
    // ordinary per-user download cache: it may still feed a pending
    // update. Name-only Clean would overstate the evidence, so surface
    // it as Suggested with the staging reason. Scan and preflight share
    // this path rule, so the tier is consistent on both sides.
    if dir && name == "npm-cache" {
        let parts: Vec<&str> = path.split('\\').collect();
        let staging = parts
            .iter()
            .position(|part| *part == "npm-cache")
            .is_some_and(|at| {
                parts[..at].iter().any(|part| {
                    matches!(*part, "updates" | "update" | "staging" | "stage")
                        || part.starts_with("stage-")
                })
            });
        if staging {
            return (
                Kind::Dev,
                Advice::Suggested,
                tr!(
                    "更新或安装暂存目录内的 npm 缓存，可能供待执行的更新使用，不是普通下载缓存。请确认更新已完成、不再需要后再处理；删后可能需要重新下载。"
                ),
            );
        }
    }
    // Electron's download cache holds distribution packages for builds,
    // not runtime web pages. It must not read as a generic app cache.
    if dir
        && name == "cache"
        && path
            .rsplit('\\')
            .nth(1)
            .is_some_and(|parent| parent == "electron")
    {
        return (
            kind,
            Advice::Suggested,
            tr!(
                "Electron 下载缓存：存放构建用的 Electron 分发包，不是运行时网页缓存。删除后重新构建可能需要联网下载。"
            ),
        );
    }
    if let Some(hit) = hit {
        return hit;
    }
    let size = measured.map(|m| m.0);
    if dir {
        let kind = if name == "crashpad" {
            Kind::Cache
        } else {
            kind
        };
        let result = match name {
            "startupcache" => (
                Advice::Clean,
                tr!(
                    "浏览器启动缓存：保存浏览器启动时扫描和编译的组件信息。关闭浏览器后可清理，下次启动会重新生成；频繁清理可能让启动稍慢。"
                ),
            ),
            "gpucache" | "code cache" | "shadercache" | "dawncache" | "crashpad" => (
                Advice::Clean,
                tr!("常见的程序缓存或崩溃记录。请确认所属程序已退出，且没有要保留的诊断信息。"),
            ),
            "cache" | "caches" | "temp" | "tmp" | "logs" => (
                Advice::Suggested,
                tr!("仅目录名与缓存或日志匹配，请核对具体内容，优先在所属软件内清理。"),
            ),
            "target" | "build" | "dist" | "obj" => (
                Advice::Suggested,
                tr!("可能是编译输出。确认项目能重新构建，并保留需要发布的文件。"),
            ),
            _ if kind == Kind::Installers && size.is_some_and(|n| n >= 500 * MIB) => (
                Advice::Suggested,
                tr!("大容量下载目录。请逐项核对已转存的文件和不再需要的安装包。"),
            ),
            "backup" | "backups" | "备份" => (
                Advice::Suggested,
                tr!("备份目录。请先确认已有更新且可以还原的副本，再考虑整理旧备份。"),
            ),
            _ if name.ends_with("备份") => (
                Advice::Suggested,
                tr!("请确认新版备份能够还原，再考虑归档旧版本。"),
            ),
            _ if kind == Kind::Media => (
                Advice::Suggested,
                tr!("可能包含照片、音视频或创作素材，请逐项整理并保留原件。"),
            ),
            _ if kind == Kind::Docs => (
                Advice::Suggested,
                tr!("请核对文档版本和备份，优先整理重复副本并保留原件。"),
            ),
            _ if kind == Kind::Installers => (
                Advice::Suggested,
                tr!("可能包含下载文件或安装包，请核对是否已安装或完整解压。"),
            ),
            _ if kind == Kind::Games => (
                Advice::Review,
                tr!("可能包含游戏本体、模组与存档，请优先通过游戏平台管理。"),
            ),
            _ if kind == Kind::Dev => (
                Advice::Review,
                tr!("可能是开发项目或工具。目录修改日期不能说明最后使用时间，请核对项目和依赖。"),
            ),
            _ => (Advice::Review, tr!("请先核对目录内容，再决定是否清理。")),
        };
        return (kind, result.0, result.1);
    }
    let large = |mb: u64| size.is_none_or(|n| n >= mb * MIB);
    if historical_installer(original, modified, size.unwrap_or_default()) {
        return (
            Kind::Installers,
            Advice::Suggested,
            tr!(
                "下载区域中至少 90 天未修改的安装包或归档。仅建议人工复查，请确认无需离线安装或保留后再处理。"
            ),
        );
    }
    // Ordinary standalone executables and libraries stay hidden by the
    // browser and protected if reached another way. Historical download
    // installers were handled above.
    if matches!(ext, "exe" | "dll" | "sys") {
        return super::component();
    }
    // Unreachable behind the early hard gate above; kept aligned so a
    // reorder can never downgrade a database body to a selectable tier.
    if super::database_file_name(name) {
        return (Kind::Apps, Advice::Protected, super::database_reason());
    }
    if matches!(ext, "sav" | "save" | "srm" | "dsv" | "sl2") {
        if path.contains("存档")
            || has_segment(
                &path,
                &["saves", "savegames", "saved games", "game", "steam", "游戏"],
            )
        {
            return (
                Kind::Games,
                Advice::Protected,
                tr!("游戏存档或玩家资料。请先通过游戏内备份或云同步核对进度。"),
            );
        }
        return (
            Kind::Games,
            Advice::Review,
            tr!("可能是游戏或应用存档，请先核对备份。"),
        );
    }
    let (advice, reason) = match ext {
        "prproj" | "aep" | "psd" | "cr2" | "nef" | "raw" => (
            Advice::Review,
            tr!("创作工程或原始素材可能是唯一副本。请确认项目依赖与备份后再整理。"),
        ),
        _ if kind == Kind::Games => (
            Advice::Review,
            tr!("游戏资源文件可能与其他组件一起使用，请通过游戏平台管理。"),
        ),
        "gguf" | "safetensors" | "onnx" | "pt" | "pth" | "ckpt" | "tflite" => (
            Advice::Review,
            tr!("本地模型权重，删除后可能需要重新下载或训练。"),
        ),
        "vhdx" | "vhd" | "vmdk" | "vdi" | "qcow2" | "vmx" | "vmsd" | "vmsn" => {
            (Advice::Protected, super::virtual_disk_reason())
        }
        _ if ext == "img"
            && has_segment(&path, &["system-images", "sdk", "android", "emulator"]) =>
        {
            (
                Advice::Protected,
                tr!("Android SDK 或模拟器系统镜像，请通过 SDK Manager 管理。"),
            )
        }
        "tmp" | "temp" | "dmp" if old(1) => (
            Advice::Clean,
            tr!("临时文件或故障转储已超过一天未修改。请确认程序已退出、无需继续诊断。"),
        ),
        "iso" | "img" | "wim" | "esd" if old(90) && large(256) => (
            Advice::Suggested,
            tr!("旧镜像至少 90 天未修改，请确认没有挂载，也不用于系统恢复或备份。"),
        ),
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "tgz" if old(90) && large(256) => (
            Advice::Suggested,
            tr!("旧压缩包至少 90 天未修改，请核对是否已完整解压，保留唯一副本。"),
        ),
        "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "apk"
            if old(90)
                && large(8)
                && path.split('\\').any(|s| {
                    matches!(
                        s,
                        "downloads"
                            | "download"
                            | "baidunetdiskdownload"
                            | "quarkdownload"
                            | "quarkdownloads"
                            | "wegamedownload"
                    ) || s.ends_with("下载")
                }) =>
        {
            (
                Advice::Suggested,
                tr!("下载目录中的安装包至少 90 天未修改，请确认是否还需要离线安装。"),
            )
        }
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "wmv" if old(180) && large(1024) => (
            Advice::Suggested,
            tr!("大视频至少 180 天未修改，可考虑归档，保留原始素材。"),
        ),
        _ if old(180) && large(100) => (
            Advice::Suggested,
            tr!("至少 180 天未修改且占用达到 100 MB。修改日期不代表最后使用时间，请核对后再归档。"),
        ),
        _ => (
            Advice::Review,
            tr!("请确认文件用途及是否已有备份，再决定是否清理。"),
        ),
    };
    (kind, advice, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn game_saves_and_virtual_disks_override_nested_cache_patterns() {
        for path in [
            r"D:\Steam\userdata\123\npm-cache",
            r"D:\.minecraft\saves\Test\GPUCache",
            r"D:\Games\Example\存档\logs",
            r"D:\Saved Games\Demo\Cache",
            r"D:\VMware\vm\__pycache__",
        ] {
            assert_eq!(
                evaluate(Path::new(path), true, None, Some((MIB, true))).1,
                Advice::Protected,
                "{path}"
            );
        }
        for path in [
            r"D:\SteamLibrary\steamapps\common\Game\SavesOld",
            r"D:\Projects\userdata",
            r"D:\.minecraft\mods",
        ] {
            assert_eq!(
                evaluate(Path::new(path), true, None, Some((MIB, true))).1,
                Advice::Review,
                "{path}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn old_sources_media_and_game_assets_are_not_disposable_packages() {
        for (path, kind, advice) in [
            (r"D:\Photos\IMG.NEF", Kind::Media, Advice::Review),
            (r"D:\Film\Cut.prproj", Kind::Media, Advice::Review),
            (r"D:\Film\Art.psd", Kind::Media, Advice::Review),
            (r"D:\Game\Audio.vpk", Kind::Games, Advice::Review),
            // 通用旧文件规则要求 ≥180 天且 ≥100 MB；小文件即使很旧也只归默认待看。
            (r"D:\Library\note.xmind", Kind::Docs, Advice::Review),
            (r"D:\Downloads\update.cab", Kind::Installers, Advice::Review),
            (r"D:\Project\source.hpp", Kind::Dev, Advice::Review),
            (r"D:\Project\main.ts", Kind::Dev, Advice::Review),
            (r"D:\Videos\clip.ts", Kind::Media, Advice::Review),
        ] {
            let row = evaluate(
                Path::new(path),
                false,
                Some(SystemTime::UNIX_EPOCH),
                Some((MIB, true)),
            );
            assert_eq!((row.0, row.1), (kind, advice), "{path}");
        }
    }

    #[core::prelude::v1::test]
    fn installers_are_distinct_from_driver_caches_and_project_dependencies() {
        for (path, kind, advice) in [
            (
                r"D:\ProgramData\Package Cache\version",
                Kind::Installers,
                Advice::Review,
            ),
            (
                r"D:\ProgramData\NVIDIA Corporation\Downloader",
                Kind::Installers,
                Advice::Suggested,
            ),
            (r"D:\NVIDIA\DXCache", Kind::Dev, Advice::Clean),
            (
                r"D:\Tools\ms-playwright\chromium",
                Kind::Dev,
                Advice::Review,
            ),
            (r"D:\MyPintos", Kind::Dev, Advice::Review),
            (r"D:\Community", Kind::Other, Advice::Review),
            (r"D:\Unity游戏开发", Kind::Dev, Advice::Review),
            (r"D:\QuarkDownloads", Kind::Installers, Advice::Suggested),
        ] {
            let row = evaluate(Path::new(path), true, None, Some((MIB, true)));
            assert_eq!((row.0, row.1), (kind, advice), "{path}");
        }
    }

    #[core::prelude::v1::test]
    fn signatures_require_whole_components_and_separate_work_from_cache() {
        for (path, expected) in [
            (r"D:\npm-cache", Advice::Clean),
            (r"D:\npm-cache-old", Advice::Review),
            (r"D:\Projects\go\pkg\models", Advice::Review),
            (r"D:\Documents\traefik\cache", Advice::Suggested),
            (r"D:\AppData\Roaming\npm\go-build", Advice::Protected),
            (r"D:\XWECHAT_files\profile\cache", Advice::Review),
            (r"D:\XWeChat_files\profile\msg\cache", Advice::Protected),
            (r"D:\.codex\logs", Advice::Clean),
            (r"D:\.codex\worktrees\src\node_modules", Advice::Protected),
            (r"D:\.cache\huggingface\hub", Advice::Review),
            (r"D:\SteamLibrary\steamapps\common", Advice::Review),
            (r"D:\SteamLibrary\steamapps\downloading", Advice::Suggested),
            (r"D:\.triton\cache", Advice::Clean),
            (r"D:\pnpm\store\v3", Advice::Suggested),
        ] {
            assert_eq!(
                evaluate(Path::new(path), true, None, Some((MIB, true))).1,
                expected,
                "{path}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn incomplete_or_zero_byte_cache_cannot_be_recommended() {
        for measurement in [(0, true), (MIB, false)] {
            let source = Some(measurement);
            for path in [
                r"D:\uv\cache",
                r"D:\Adobe\Common\Media Cache Files",
                r"D:\AMD\VkCache",
                r"D:\AppData\Local\Antigravity\GPUCache",
                r"D:\AppData\Local\NVIDIA\DXCache",
                r"D:\AppData\Local\D3DSCache",
            ] {
                assert_eq!(
                    evaluate(Path::new(path), true, None, source).1,
                    Advice::Review,
                    "{path}"
                );
            }
            assert_eq!(
                evaluate(Path::new(r"D:\Windows\uv\cache"), true, None, source).1,
                Advice::Protected
            );
        }
    }

    #[core::prelude::v1::test]
    fn loose_logs_and_recovery_copies_do_not_inherit_folder_or_generic_age_advice() {
        let old = Some(SystemTime::UNIX_EPOCH);
        for name in [
            r"D:\app\helper.dll.BAK",
            r"D:\npm-cache\installer.exe.old",
            r"D:\.codex\logs\run.log",
            r"D:\project\node_modules\events.log",
        ] {
            assert_eq!(
                evaluate(Path::new(name), false, old, Some((512 * MIB, true))).1,
                Advice::Review,
                "{name}"
            );
        }
        let path = Path::new(r"D:\trace.LOG");
        for measured in [None, Some((512 * MIB, true)), Some((100 * MIB, false))] {
            assert_eq!(evaluate(path, false, old, measured).1, Advice::Review);
        }
        assert_eq!(
            evaluate(
                Path::new(r"D:\repo\.git\trace.log"),
                false,
                old,
                Some((200 * MIB, true))
            )
            .1,
            Advice::Protected
        );
    }

    #[core::prelude::v1::test]
    fn installed_plugins_override_cache_but_not_lookalikes() {
        for name in [
            r"D:\.CODEX\plugins\cache\openai-api-curated",
            r"D:\.codex\plugins\cache\openai-primary-runtime\logs",
            r"D:\.claude\plugins\cache\v1\GPUCache",
            r"D:\.cursor\extensions\tool\Code Cache",
            r"D:\.vscode\extensions\tool\npm-cache",
            r"D:\.dsh-beta\profiles\desktop\node_modules",
            r"D:\.pi\agent\npm\node_modules",
        ] {
            assert_eq!(
                evaluate(Path::new(name), true, None, None).1,
                Advice::Protected,
                "{name}"
            );
        }
        assert_eq!(
            evaluate(Path::new(r"D:\.codex\cache"), true, None, None).1,
            Advice::Review
        );
        for name in [
            r"D:\.codex\plugins-old\cache",
            r"D:\.claude\logs",
            r"D:\plugins\GPUCache",
            r"D:\.vscode\extensions-old\GPUCache",
        ] {
            assert_eq!(
                evaluate(Path::new(name), true, None, None).1,
                Advice::Clean,
                "{name}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn recent_downloads_do_not_inherit_cache_advice() {
        for ext in [
            "crdownload",
            "qkdownloading",
            "part",
            "bc!",
            "aria2",
            "xltd",
        ] {
            let p = Path::new(r"D:\.codex\cache").join(format!("archive.{ext}"));
            for size in [0, 100 * MIB] {
                let result = evaluate(&p, false, Some(SystemTime::now()), Some((size, true)));
                assert_eq!((result.0, result.1), (Kind::Installers, Advice::Review));
            }
        }
    }

    #[core::prelude::v1::test]
    fn staging_and_electron_caches_do_not_read_as_generic_green() {
        let staged = evaluate(
            Path::new(r"D:\mh\updates\abc\npm-cache"),
            true,
            None,
            Some((MIB, true)),
        );
        assert_eq!((staged.0, staged.1), (Kind::Dev, Advice::Suggested));
        assert!(staged.2.contains("暂存"), "{}", staged.2);
        assert_eq!(
            evaluate(
                Path::new(r"D:\stage-2026\npm-cache"),
                true,
                None,
                Some((MIB, true))
            )
            .1,
            Advice::Suggested
        );
        assert_eq!(
            evaluate(
                Path::new(r"D:\Users\u\npm-cache"),
                true,
                None,
                Some((MIB, true))
            )
            .1,
            Advice::Clean
        );
        let electron = evaluate(
            Path::new(r"D:\Users\u\AppData\Roaming\electron\Cache"),
            true,
            None,
            Some((MIB, true)),
        );
        assert_eq!(electron.1, Advice::Suggested);
        assert!(electron.2.contains("Electron"), "{}", electron.2);
        let crashpad = evaluate(
            Path::new(r"D:\Users\u\AppData\Roaming\Code\Crashpad"),
            true,
            None,
            Some((MIB, true)),
        );
        assert_eq!((crashpad.0, crashpad.1), (Kind::Cache, Advice::Clean));
        assert_eq!(
            evaluate(
                Path::new(r"D:\Mozilla\Firefox\Profiles\x\startupCache"),
                true,
                None,
                Some((MIB, true))
            )
            .1,
            Advice::Clean
        );
    }

    #[core::prelude::v1::test]
    fn file_review_thresholds_need_both_age_and_size() {
        for (name, days, mb) in [
            ("video.mkv", 180, 1024),
            ("backup.rar", 90, 256),
            ("install.iso", 90, 256),
            ("item.qkdownloading", 30, 8),
            ("archive.bin", 180, 100),
        ] {
            let path = Path::new("D:/Downloads").join(name);
            let review = |days: u64, bytes| {
                let modified = SystemTime::now() - Duration::from_secs(86_400 * days);
                evaluate(&path, false, Some(modified), Some((bytes, true))).1
            };
            assert_eq!(review(days, mb * MIB), Advice::Suggested, "{name}");
            assert_eq!(review(days - 1, mb * MIB), Advice::Review, "{name}");
            // Download-area archives/installers at least 90 days old and 8 MiB
            // are surfaced for manual review as historical installers; other
            // types still need the general >=180-day/100-MiB rule.
            let historical =
                matches!(name, "backup.rar" | "install.iso") && days >= 90 && mb * MIB > 8 * MIB;
            let fallback = if historical || (days >= 180 && mb * MIB > 100 * MIB) {
                Advice::Suggested
            } else {
                Advice::Review
            };
            assert_eq!(review(days, mb * MIB - 1), fallback, "{name}");
        }
    }
}
