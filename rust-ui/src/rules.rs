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
            ".codex" | ".claude" => is_plugins || is_skills,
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

pub(super) fn evaluate(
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
    if let Some(hit) = hit {
        return hit;
    }
    let size = measured.map(|m| m.0);
    if dir {
        let result = match name {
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
    let (advice, reason) = match ext {
        "prproj" | "aep" | "psd" | "cr2" | "nef" | "raw" => (
            Advice::Review,
            tr!("创作工程或原始素材可能是唯一副本。请确认项目依赖与备份后再整理。"),
        ),
        _ if kind == Kind::Games => (
            Advice::Review,
            tr!("游戏资源文件可能与其他组件一起使用，请通过游戏平台管理。"),
        ),
        "gguf" | "safetensors" | "onnx" => (
            Advice::Review,
            tr!("本地模型权重，删除后可能需要重新下载或训练。"),
        ),
        "vhdx" | "vmdk" | "vdi" => (
            Advice::Review,
            tr!("虚拟磁盘可能包含完整系统和个人文件，请先核对备份。"),
        ),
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

    #[test]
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

    #[test]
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

    #[test]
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

    #[test]
    fn signatures_require_whole_components_and_separate_work_from_cache() {
        for (path, expected) in [
            (r"D:\npm-cache", Advice::Clean),
            (r"D:\npm-cache-old", Advice::Review),
            (r"D:\Projects\go\pkg\models", Advice::Review),
            (r"D:\Documents\traefik\cache", Advice::Suggested),
            (r"D:\AppData\Roaming\npm\go-build", Advice::Protected),
            (r"D:\XWECHAT_files\profile\cache", Advice::Clean),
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

    #[test]
    fn incomplete_or_zero_byte_cache_cannot_be_recommended() {
        for measurement in [(0, true), (MIB, false)] {
            let source = Some(measurement);
            assert_eq!(
                evaluate(Path::new(r"D:\uv\cache"), true, None, source).1,
                Advice::Review
            );
            assert_eq!(
                evaluate(Path::new(r"D:\Windows\uv\cache"), true, None, source).1,
                Advice::Protected
            );
        }
    }

    #[test]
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

    #[test]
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
        for name in [
            r"D:\.codex\plugins-old\cache",
            r"D:\.codex\cache",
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

    #[test]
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

    #[test]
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
            // 低于专项大小阈值时，若仍满足通用旧文件规则（≥180 天且 ≥100 MB）则归建议整理。
            let fallback = if days >= 180 && mb * MIB > 100 * MIB {
                Advice::Suggested
            } else {
                Advice::Review
            };
            assert_eq!(review(days, mb * MIB - 1), fallback, "{name}");
        }
    }
}
