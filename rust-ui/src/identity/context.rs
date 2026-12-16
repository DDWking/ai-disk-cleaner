// Per-directory context from the existing index. Never infer cleanup permission.
use super::{Entry, Facts, Index, Kind, versioned};
use crate::tr;
use std::path::Path;

// Keep translation lookup at display time so switching languages still works.
macro_rules! cues {
    ($($id:ident: $category:ident, $exact:literal, $label:expr;)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Cue { $($id,)* }
        impl Cue {
            pub(super) fn label(self) -> &'static str { match self { $(Self::$id => $label,)* } }
            pub(super) fn kind(self) -> Kind { match self { $(Self::$id => Kind::$category,)* } }
            #[allow(clippy::match_like_matches_macro)] // The table also generates the labels and kinds.
            pub(super) fn specific(self) -> bool { match self { $(Self::$id => $exact,)* } }
        }
    };
}
cues! {
    PythonEnv: Dev, true, tr!("Python 虚拟环境");
    NugetCache: Dev, true, tr!("NuGet 软件包下载缓存");
    Msys: Dev, true, tr!("MSYS2 编译与命令行工具");
    Sdk: Dev, true, tr!("Windows SDK 与开发工具");
    VisualStudio: Dev, true, tr!("Visual Studio 开发环境");
    Vscode: Dev, true, tr!("VS Code 代码编辑器");
    Pycharm: Dev, true, tr!("PyCharm Python 开发环境");
    Datagrip: Dev, true, tr!("DataGrip 数据库工具");
    Jetbrains: Dev, false, tr!("JetBrains 开发工具与运行环境");
    Pnpm: Dev, true, tr!("pnpm 依赖包存储");
    Godot: Dev, true, tr!("Godot 游戏开发引擎");
    UnityEditor: Dev, true, tr!("Unity 编辑器与开发工具");
    Drivers: Installers, false, tr!("驱动备份与更新包");
    DriverDownloads: Installers, false, tr!("驱动备份与软件下载");
    Downloads: Installers, false, tr!("下载的软件与安装包");
    MixedDocs: Docs, false, tr!("文档与压缩包");
    Images: Media, false, tr!("图片与音视频等混合素材");
    MediaLibrary: Media, false, tr!("本地素材与浏览器采集库");
    Training: Dev, false, tr!("模型训练与推理输出");
    MusicData: Cache, true, tr!("QQ 音乐歌词、封面与缓存");
    VmTools: Apps, false, tr!("虚拟磁盘与配套程序");
    Steam: Games, true, tr!("Steam 游戏库");
    WeGame: Games, true, tr!("WeGame 游戏库");
    Minecraft: Games, true, tr!("Minecraft 游戏与启动器");
    UserData: Apps, true, tr!("用户应用数据与配置");
    SharedData: Apps, true, tr!("应用共享数据与配置");
    Installed: Apps, true, tr!("Windows 软件安装位置");
    Recovery: Other, true, tr!("Windows 恢复环境");
    Volume: Other, true, tr!("Windows 卷与还原数据");
    Runtime: Apps, false, tr!("应用语言包与资源");
    ApiTool: Dev, true, tr!("Apifox 接口开发与测试工具");
    MindMap: Apps, true, tr!("Xmind 思维导图软件");
    Arduino: Dev, true, tr!("Arduino 开发环境");
    VmRuntime: Apps, false, tr!("虚拟磁盘镜像与运行环境");

}

fn children(index: &Index, path: &Path, names: &[&str]) -> bool {
    // One bounded pass; ignore children that the scan couldn't verify.
    let mut found = 0usize;
    for (name, total) in index.children_of(path).take(48) {
        if total.skipped != 0 {
            continue;
        }
        if let Some(i) = names.iter().position(|key| name.eq_ignore_ascii_case(key)) {
            found |= 1 << i;
            if found == (1 << names.len()) - 1 {
                return true;
            }
        }
    }
    false
}

// The snapshot keeps directory names and executable flags, but no per-file
// names. Look only at the small, indexed runtime layout, never on disk.
pub(super) fn python_layout(index: &Index, path: &Path) -> bool {
    let (mut scripts, mut packages) = (false, false);
    for (part, total) in index.children_of(path).take(48) {
        if total.skipped != 0 {
            continue;
        }
        if part.eq_ignore_ascii_case("Scripts") {
            scripts = total.facts.executable();
        } else if part.eq_ignore_ascii_case("Lib") {
            packages = children(index, &path.join(part), &["site-packages"]);
        }
    }
    scripts && packages
}

pub(super) fn named(entry: &Entry, name: &str, facts: Facts, index: &Index) -> Option<Cue> {
    use Cue::*;
    // These names have a defined meaning at a protected volume root only.
    if entry
        .path
        .parent()
        .is_some_and(|p| p.has_root() && p.parent().is_none())
        && matches!(
            name,
            "system volume information"
                | "recovery"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "appdata"
        )
        && crate::model::analyze(entry).1 == crate::model::Advice::Protected
    {
        let system = match name {
            "system volume information" => Some(Volume),
            "recovery" => Some(Recovery),
            "program files" | "program files (x86)" => Some(Installed),
            "programdata" => Some(SharedData),
            "appdata" => Some(UserData),
            _ => None,
        };
        if system.is_some() {
            return system;
        }
    }
    if !entry.complete || entry.size == 0 {
        return None;
    }
    let has = |names: &[&str]| children(index, &entry.path, names);
    let jetbrains = || has(&["bin", "jbr", "lib", "plugins"]);
    match name {
        "v3-cache"
            if entry
                .path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|p| p.eq_ignore_ascii_case("NuGet")) =>
        {
            Some(NugetCache)
        }
        "msys64" | "msys32"
            if has(&["usr", "etc", "var"])
                && (has(&["mingw64"]) || has(&["ucrt64"]) || has(&["mingw32"])) =>
        {
            Some(Msys)
        }
        "apifox" if facts.software() && has(&["locales", "resources"]) => Some(ApiTool),
        "xmind" if facts.software() && has(&["locales", "resources"]) => Some(MindMap),
        "arduino" | "arduino ide" if facts.software() && has(&["locales", "resources"]) => {
            Some(Arduino)
        }
        "windows kits"
            if index.children_of(&entry.path).take(8).any(|(child, t)| {
                t.skipped == 0
                    && versioned(&child.to_string_lossy(), "")
                    && children(index, &entry.path.join(child), &["bin", "include", "lib"])
            }) =>
        {
            Some(Sdk)
        }
        "visual studio" if has(&["ide", "shared"]) => Some(VisualStudio),
        "microsoft vs code" | "microsoft vs code insiders"
            if facts.software() && has(&["bin", "resources", "locales"]) =>
        {
            Some(Vscode)
        }
        _ if versioned(name, "pycharm") && jetbrains() => Some(Pycharm),
        _ if versioned(name, "datagrip") && jetbrains() => Some(Datagrip),
        ".pnpm-store" | "pnpm-store"
            if index.children_of(&entry.path).take(8).any(|(part, t)| {
                t.bytes > 0
                    && t.skipped == 0
                    && part
                        .to_str()
                        .is_some_and(|s| s.starts_with('v') && versioned(s, ""))
            }) =>
        {
            Some(Pnpm)
        }
        "godot" if facts.executable() && entry.kind == Kind::Dev => Some(Godot),
        "unity cn" | "unity" if has(&["editor"]) => Some(UnityEditor),
        "mydrivers" | "drivers" if has(&["backup", "update"]) => Some(Drivers),
        "qqmusiccache" if has(&["qqmusiclyricnew", "qqmusicpicture"]) => Some(MusicData),
        "steamlibrary" | "steam" | "steam library" if has(&["steamapps"]) => Some(Steam),
        "wegameapps" if has(&["rail_apps", "common_apps"]) => Some(WeGame),
        "mc" | "minecraft" if facts.executable() && has(&[".minecraft"]) => Some(Minecraft),
        _ => None,
    }
}

/// Descriptive fallbacks are deliberately refinable by AI or the user. Don't
/// call these on the broad AI candidate walk, only on displayed scan rows.
pub(super) fn contents(entry: &Entry, facts: Facts, index: &Index) -> Option<Cue> {
    use Cue::*;
    if !entry.is_dir
        || !entry.complete
        || entry.size == 0
        || entry.kind != Kind::Other
        || facts.has_sources()
        || facts.executable()
    {
        return None;
    }
    let (files, dirs) = facts.direct_counts();
    let [media, docs, packages] = facts.file_mix().map(u32::from);
    let count = u32::from(files);
    if files < u16::MAX && dirs <= 1 {
        if docs >= 2
            && packages >= 2
            && (docs + packages) * 5 >= 4 * count
            && (dirs == 0
                || index
                    .children_of(&entry.path)
                    .next()
                    .is_some_and(|(_, t)| t.skipped == 0 && t.bytes <= entry.size / 3))
        {
            return Some(MixedDocs);
        }
        if dirs == 0 && media >= 10 && media * 2 >= count && docs + packages == 0 {
            return Some(Images);
        }
    }
    if !(2..=48).contains(&dirs) {
        return None;
    }
    let mut names = Vec::with_capacity(usize::from(dirs));
    let mut vm = 0u64;
    let mut apps = 0u64;
    // One pass regardless of how many signatures we compare. Retain only
    // borrowed references to children already in this index.
    for (part, total) in index.children_of(&entry.path).take(48) {
        if total.skipped != 0 {
            continue;
        }
        names.push(part);
        if total.facts.virtual_disk() {
            vm = vm.saturating_add(total.bytes);
        } else if total.facts.executable() {
            apps = apps.saturating_add(total.bytes);
        }
    }
    let has = |keys: &[&str]| {
        keys.iter()
            .all(|key| names.iter().any(|n| n.eq_ignore_ascii_case(key)))
    };
    if dirs >= 4 && has(&["bin", "jbr", "lib", "plugins"]) {
        return Some(Jetbrains);
    }
    if has(&["driversbackup", "driversdownload", "softwaredownload"]) {
        return Some(DriverDownloads);
    }
    if has(&["train_output", "infer_project"]) {
        return Some(Training);
    }
    if has(&["云端-本地素材", "浏览器采集"]) {
        return Some(MediaLibrary);
    }
    if dirs == 2 && files == 0 && has(&["locales", "resources"]) {
        return Some(Runtime);
    }
    if dirs <= 6 && files <= 2 {
        if vm > 0 && has(&["image", "application", "wmpfruntime"]) {
            return Some(VmRuntime);
        }
        if vm > 0 && apps > 0 && vm.saturating_add(apps) >= entry.size - entry.size / 5 {
            return Some(VmTools);
        }
        if entry.name.to_ascii_lowercase().ends_with("downloads") && has(&["software"]) && apps > 0
        {
            return Some(Downloads);
        }
    }
    None
}

// Old snapshot flags treated Chromium's resources.pak as a game. Recover only
// when there is an app footprint and no independent game path or store marker.
pub(super) fn legacy_app(entry: &Entry, facts: Facts, index: &Index) -> bool {
    entry.kind == Kind::Games
        && entry.is_dir
        && entry.complete
        && facts.software()
        && !facts.has_sources()
        && crate::model::analyze(entry).0 == Kind::Other
        && children(index, &entry.path, &["locales", "resources"])
        && !index.children_of(&entry.path).take(48).any(|(name, _)| {
            ["steamapps", ".egstore", ".minecraft", "content", "paks"]
                .iter()
                .any(|key| name.eq_ignore_ascii_case(key))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        identity::{Role, detect},
        index::Total,
        model::Advice,
    };
    fn fixture(name: &str, dirs: &[&str], files: &[&str]) -> (Entry, Facts, Index) {
        let root = std::env::temp_dir().join("context-fixture");
        let mut index = Index::new(&root);
        let outer = index.insert(0, name.into()).unwrap();
        let mut facts = Facts::default();
        for dir in dirs {
            let id = index.insert(outer, (*dir).into()).unwrap();
            index.set(
                id,
                Total {
                    bytes: 20,
                    ..Default::default()
                },
            );
            facts.observe(dir.as_ref(), true, None);
        }
        for file in files {
            facts.observe(file.as_ref(), false, None);
        }
        let entry = Entry {
            path: root.join(name),
            name: name.into(),
            is_dir: true,
            size: 512,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        (entry, facts, index)
    }
    #[test]
    fn a_name_alone_is_not_evidence_of_a_runtime() {
        for (name, dirs) in [
            ("venv", vec![]),
            (".venv", vec!["Scripts", "Lib"]),
            ("msys64", vec!["usr"]),
            ("v3-cache", vec![]),
        ] {
            let (e, facts, index) = fixture(name, &dirs, &[]);
            assert!(!detect(&e, facts, &index).is_some_and(|r| r.specific()));
        }
        let (e, facts, index) = fixture("msys64", &["usr", "etc", "var", "ucrt64"], &[]);
        assert_eq!(detect(&e, facts, &index), Some(Role::Context(Cue::Msys)));
    }

    #[test]
    fn old_game_flag_needs_independent_runtime_layout_and_respects_real_games() {
        for (dirs, app) in [
            (&["resources", "locales"][..], true),
            (&["resources", "locales", "steamapps"][..], false),
            (&["resources"][..], false),
        ] {
            let (mut e, f, i) = fixture(
                "PlainEditor",
                dirs,
                &["editor.exe", "engine.dll", "game.pak"],
            );
            e.kind = Kind::Games;
            assert_eq!(detect(&e, f, &i) == Some(Role::Application), app);
        }
    }
    #[test]
    fn name_alone_cannot_turn_a_folder_into_an_ide() {
        let (e, f, i) = fixture("PyCharm 2025.1", &["bin", "lib"], &[]);
        assert!(detect(&e, f, &i).is_none());
        let (mut e, f, i) = fixture("PyCharm 2025.1", &["BIN", "jbr", "lib", "Plugins"], &[]);
        let role = detect(&e, f, &i).unwrap();
        assert!(role.specific());
        assert_eq!(role.kind(), Kind::Dev);
        e.complete = false;
        assert!(detect(&e, f, &i).is_none());
    }
    #[test]
    fn document_archive_mix_is_descriptive_and_can_be_refined() {
        let (e, f, i) = fixture(
            "sample",
            &[],
            &["one.docx", "two.pdf", "three.rar", "four.zip"],
        );
        let role = detect(&e, f, &i).unwrap();
        assert_eq!(role.kind(), Kind::Docs);
        assert!(!role.specific());
        assert_eq!(crate::insight::classify(&e, &f).1, Advice::Review);
    }
}
