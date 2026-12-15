//! Metadata-only decisions. Never infer last use from directory modification times.
use super::{Advice, Kind, blocked, dir_kind, file_kind, key};
use crate::tr;
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

type ResultRow = (Kind, Advice, &'static str);
const MIB: u64 = 1024 * 1024;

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
            (_, _, "node_modules" | ".venv" | "venv" | ".npm") => (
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

pub(super) fn evaluate(
    path: &Path,
    dir: bool,
    modified: Option<SystemTime>,
    measured: Option<(u64, bool)>,
) -> ResultRow {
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
    let hit = signature(&path, kind);
    if let Some(guard @ (_, Advice::Protected, _)) = hit {
        return guard;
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
    let age = modified.and_then(|t| t.elapsed().ok());
    let old = |days: u64| age.is_some_and(|age| age >= Duration::from_secs(days * 86_400));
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
        "crdownload" | "qkdownloading" | "part" | "bc!" | "aria2" | "xltd"
            if old(30) && large(8) =>
        {
            (
                Advice::Suggested,
                tr!("疑似未完成下载，至少 30 天未修改。请在下载器中确认是否还要续传。"),
            )
        }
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
        "log" | "bak" | "old" if old(30) => (
            Advice::Suggested,
            tr!("日志或备份已超过 30 天未修改，请核对是否仍用于恢复或排查问题。"),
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
