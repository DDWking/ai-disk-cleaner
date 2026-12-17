//! Local display identities survive a cleanup lock. Never export file names,
//! change protection, or infer permission to delete from a product match.
mod context;
mod layout;
#[cfg(windows)]
pub(crate) mod product;

use crate::{
    index::Index,
    insight::Facts,
    model::{Entry, Kind},
    tr,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Context(context::Cue),
    Product(Box<str>),
    QClaw,
    Dsh,
    DshBoth,
    Natpierce,
    Qt,
    Android,
    Inno,
    GithubChinese,
    Application,
    Project,
    FullStack,
    Node,
    NodeDependencies,
    Plugins,
    Unity,
    Projects,
    Programs,
    Components,
    AppData,
    Media,
    Creative,
    Documents,
    Packages,
    VirtualDisk,
    Models,
    InstallerRollback,
    WechatFiles,
    WechatMedia,
    WechatData,
    Recycle,
    Gpu,
    Code,
    Shader,
    Cache,
    Wechat,
    Temporary,
    Logs,
}

impl Role {
    pub(crate) fn python_env(&self) -> bool {
        matches!(self, Self::Context(context::Cue::PythonEnv))
    }
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Context(cue) => cue.label(),
            Self::Product(name) => name,
            Self::QClaw => tr!("QClaw 桌面助手"),
            Self::Dsh => tr!("DSH Desktop 桌面客户端"),
            Self::DshBoth => tr!("DSH Desktop 正式版与 Beta 版"),
            Self::Natpierce => tr!("皎月连网络连接工具"),
            Self::Qt => tr!("Qt C++ 开发工程"),
            Self::Android => tr!("Android 调试与 Fastboot 工具"),
            Self::Inno => tr!("Inno Setup 安装包制作工具"),
            Self::GithubChinese => tr!("GitHub 中文化用户脚本"),
            Self::Application => tr!("桌面应用安装目录"),
            Self::Project => tr!("开发工程与源码"),
            Self::FullStack => tr!("前后端开发工程"),
            Self::Node => tr!("Node.js 工程与依赖"),
            Self::NodeDependencies => tr!("Node.js 运行依赖"),
            Self::Plugins => tr!("已安装的插件与技能"),
            Self::Unity => tr!("Unity 游戏开发工程"),
            Self::Projects => tr!("多个开发工程与源码"),
            Self::Programs => tr!("可执行程序与相关文件"),
            Self::Components => tr!("程序运行组件"),
            Self::AppData => tr!("应用数据与运行资源"),
            Self::Media => tr!("图片与音视频素材"),
            Self::Creative => tr!("设计与影音工程文件"),
            Self::Documents => tr!("文档与阅读资料"),
            Self::Packages => tr!("安装包与压缩文件"),
            Self::VirtualDisk => tr!("虚拟磁盘文件"),
            Self::Models => tr!("本地模型权重"),
            Self::InstallerRollback => tr!("Windows 安装回滚数据"),
            Self::WechatFiles => tr!("微信聊天文件"),
            Self::WechatMedia => tr!("微信聊天图片与视频"),
            Self::WechatData => tr!("微信本地数据"),
            Self::Recycle => tr!("系统回收站"),
            Self::Gpu => tr!("GPU 图形渲染缓存"),
            Self::Code => tr!("应用代码缓存"),
            Self::Shader => tr!("着色器编译缓存"),
            Self::Cache => tr!("应用缓存"),
            Self::Wechat => tr!("微信缓存"),
            Self::Temporary => tr!("临时文件目录"),
            Self::Logs => tr!("程序运行日志"),
        }
    }
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Context(cue) => cue.kind(),
            Self::Gpu
            | Self::Code
            | Self::Shader
            | Self::Cache
            | Self::Wechat
            | Self::Temporary
            | Self::Logs => Kind::Cache,
            Self::Qt
            | Self::Android
            | Self::Inno
            | Self::GithubChinese
            | Self::Project
            | Self::FullStack
            | Self::Node
            | Self::NodeDependencies
            | Self::Plugins
            | Self::Unity
            | Self::Projects
            | Self::Models => Kind::Dev,
            Self::WechatMedia | Self::Media | Self::Creative => Kind::Media,
            Self::WechatFiles | Self::Documents => Kind::Docs,
            Self::Packages => Kind::Installers,
            _ => Kind::Apps,
        }
    }
    // Only exact identities skip further AI refinement. Layouts describe
    // contents, not product names, and should yield to more specific labels.
    pub(crate) fn specific(&self) -> bool {
        if let Self::Context(cue) = self {
            return cue.specific();
        }
        matches!(
            self,
            Self::Product(_)
                | Self::NodeDependencies
                | Self::Plugins
                | Self::QClaw
                | Self::Dsh
                | Self::DshBoth
                | Self::Natpierce
                | Self::Qt
                | Self::Android
                | Self::Inno
                | Self::GithubChinese
                | Self::Recycle
                | Self::Gpu
                | Self::Code
                | Self::Shader
                | Self::Wechat
                | Self::WechatFiles
                | Self::WechatMedia
                | Self::WechatData
                | Self::InstallerRollback
        )
    }
}

/// A month alone has no meaning. Require the actual WeChat
/// storage layout and distinguish the account cache from chat attachments.
fn wechat(path: &std::path::Path) -> Option<Role> {
    let mut parts = path
        .iter()
        .skip_while(|p| !p.eq_ignore_ascii_case("xwechat_files"));
    parts.next()?;
    let Some(_account) = parts.next() else {
        return Some(Role::WechatData);
    };
    let Some(area) = parts.next() else {
        return Some(Role::WechatData);
    };
    if area.eq_ignore_ascii_case("cache") {
        return Some(Role::Wechat);
    }
    if !area.eq_ignore_ascii_case("msg") {
        return None;
    }
    match parts.next()?.to_str()?.to_ascii_lowercase().as_str() {
        "file" | "attach" => Some(Role::WechatFiles),
        "image" | "video" | "thumb" => Some(Role::WechatMedia),
        "cache" => Some(Role::Wechat),
        _ => None,
    }
}

fn versioned(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|suffix| {
        suffix.is_empty() || {
            let v = suffix.trim_start_matches([' ', '-', '_', 'v']);
            !v.is_empty()
                && v.split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        }
    })
}

pub(crate) fn python_runtime(path: &std::path::Path, index: &Index) -> Option<Role> {
    let total = index.get(path)?;
    (total.bytes > 0 && total.skipped == 0 && context::python_layout(index, path))
        .then_some(Role::Context(context::Cue::PythonEnv))
}

pub(crate) fn detect(entry: &Entry, facts: Facts, index: &Index) -> Option<Role> {
    primary(entry, facts, index)
        .or_else(|| context::legacy_app(entry, facts, index).then_some(Role::Application))
        .or_else(|| layout::infer(entry, facts, index))
        .or_else(|| context::contents(entry, facts, index).map(Role::Context))
}

/// AI selection only needs the cheap exact matches, not the descendant survey.
pub(crate) fn primary(entry: &Entry, facts: Facts, index: &Index) -> Option<Role> {
    if !entry.is_dir {
        return None;
    }
    // A real pyvenv.cfg/Scripts/Lib layout identifies a virtual environment
    // even when its folder is not literally named venv/.venv.
    if facts.python_env() || context::python_layout(index, &entry.path) {
        return Some(Role::Context(context::Cue::PythonEnv));
    }
    let name = entry.name.to_ascii_lowercase();
    if name == "node_modules" {
        return Some(Role::NodeDependencies);
    }
    if crate::model::plugin_tree(&entry.path) {
        return Some(Role::Plugins);
    }
    if let Some(role) = wechat(&entry.path) {
        return Some(role);
    }
    let exact = match name.as_str() {
        "venv" | ".venv" => python_runtime(&entry.path, index),
        "config.msi"
            if entry
                .path
                .parent()
                .is_some_and(|p| p.has_root() && p.parent().is_none()) =>
        {
            Some(Role::InstallerRollback)
        }
        "$recycle.bin" => Some(Role::Recycle),
        "gpucache" | "dawncache" => Some(Role::Gpu),
        "code cache" => Some(Role::Code),
        "shadercache" | "dxcache" | "glcache" | "d3dscache" => Some(Role::Shader),
        "cache"
            if entry
                .path
                .ancestors()
                .filter_map(std::path::Path::file_name)
                .any(|s| s.eq_ignore_ascii_case("xwechat_files")) =>
        {
            Some(Role::Wechat)
        }
        "cache" | "caches" | "cacheddata" | "cache2" => Some(Role::Cache),
        "temp" | "tmp" => Some(Role::Temporary),
        "logs" | "log" => Some(Role::Logs),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    if let Some(cue) = context::named(entry, &name, facts, index) {
        return Some(Role::Context(cue));
    }
    if entry.size == 0 {
        return None;
    }
    let qt = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "qt");
    let claw = matches!(name.as_str(), "qclaw" | "qclaw desktop");
    let dsh = matches!(
        name.as_str(),
        "deepseek desktop" | "dsh desktop" | "dsh desktop beta"
    );
    let mut exe = facts.executable();
    let mut project = facts.has_sources();
    let (mut stable, mut beta) = (false, false);
    // Only inspect direct children in the in-memory index. A version directory
    // may own the program even when its parent is locked or has no files.
    if claw || dsh || qt {
        for (part, total) in index.children_of(&entry.path).take(32) {
            if qt {
                project |= total.facts.has_sources();
            }
            if !total.facts.executable() {
                continue;
            }
            let child = part.to_string_lossy().to_ascii_lowercase();
            if dsh {
                stable |= child == "dsh desktop";
                beta |= child == "dsh desktop beta";
            }
            let version = child.trim_start_matches('v');
            if child == name || (version.contains('.') && versioned(version, "")) {
                exe = true;
            }
        }
    }
    match name.as_str() {
        _ if claw && exe => Some(Role::QClaw),
        _ if dsh && stable && beta => Some(Role::DshBoth),
        _ if dsh && (stable || beta || exe) => Some(Role::Dsh),
        "jiaoyuelian" | "natpierce" | "皎月连" if exe => Some(Role::Natpierce),
        _ if qt && project => Some(Role::Qt),
        "adb-fastboot" | "adb_fastboot" | "adb fastboot" if exe => Some(Role::Android),
        _ if versioned(&name, "inno setup") && exe => Some(Role::Inno),
        _ if versioned(&name, "github-chinese") => Some(Role::GithubChinese),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        index::Total,
        model::Advice,
        page::{Filter, Page},
        scan::Update,
    };
    #[test]
    fn monthly_storage_depends_on_the_actual_account_tree() {
        for (path, expected) in [
            ("gallery/2025-02", None),
            (
                "XWeChat_Files/account/cache/image/2025-02",
                Some(Role::Wechat),
            ),
            (
                "xwechat_files/account/msg/file/2025-02",
                Some(Role::WechatFiles),
            ),
            (
                "xwechat_files/account/msg/video/2025-02",
                Some(Role::WechatMedia),
            ),
            ("archive/msg/file/2025-02", None),
        ] {
            assert_eq!(wechat(std::path::Path::new(path)), expected);
        }
    }

    #[test]
    fn nested_project_is_local_even_when_locked_and_mixed_parent_stays_neutral() {
        let root = std::env::temp_dir().join("nested-project-fixture");
        let mut index = Index::new(&root);
        let outer = index.insert(0, "Studio".into()).unwrap();
        let inner = index.insert(outer, "edition".into()).unwrap();
        let mut workspace = Total {
            bytes: 100,
            ..Default::default()
        };
        for name in [".git", "frontend", "backend", "node_modules"] {
            workspace.facts.observe(name.as_ref(), true, None);
            index.insert(inner, name.into()).unwrap();
        }
        index.set(inner, workspace);
        let mut facts = Facts::default();
        facts.observe("edition".as_ref(), true, None);
        facts.absorb_newest(&workspace.facts);
        let mut entry = Entry {
            path: root.join("Studio"),
            name: "Studio".into(),
            is_dir: true,
            size: 100,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let role = detect(&entry, facts, &index).unwrap();
        assert_eq!(role, Role::FullStack);
        assert!(!role.specific());
        let mut page = Page::new(root);
        page.apply(Update::Listed(vec![entry.clone()]));
        page.apply(Update::Identities(vec![(entry.path.clone(), role.clone())]));
        page.apply(Update::Insights(vec![(entry.clone(), facts)]));
        page.apply(Update::Done);
        assert_eq!(page.entries[0].advice, Advice::Protected);
        assert_eq!(page.purpose(0).unwrap().0, role.label());
        page.apply_recognition(
            &[(entry.path.clone(), crate::ai::Decision::default())].into(),
            &Default::default(),
        );
        assert_eq!(page.purpose_counts().0, 0);
        let mut media = Total {
            bytes: 100,
            ..Default::default()
        };
        for file in ["image.png", "photo.jpg"] {
            media.facts.observe(file.as_ref(), false, None);
        }
        let peer = index.insert(outer, "collection".into()).unwrap();
        index.set(peer, media);
        facts.observe("collection".as_ref(), true, None);
        entry.size += media.bytes;
        assert_eq!(detect(&entry, facts, &index), None);
        media.bytes = 2;
        index.set(peer, media);
        entry.size = workspace.bytes + media.bytes;
        assert_eq!(detect(&entry, facts, &index), Some(Role::FullStack));
    }

    #[test]
    fn project_with_large_build_outputs_needs_independent_source_evidence() {
        let root = std::env::temp_dir().join("workspace-layout-fixture");
        let mut index = Index::new(&root);
        let outer = index.insert(0, "workspace".into()).unwrap();
        let mut facts = Facts::default();
        let mut entry = Entry {
            path: root.join("workspace"),
            name: "workspace".into(),
            is_dir: true,
            size: 0,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        for (name, file, bytes) in [
            ("output", "app.exe", 850),
            ("code", "project.sln", 50),
            ("notes", "other.dat", 1),
            ("docs", "readme.txt", 1),
            ("scripts", "build.py", 2),
        ] {
            let mut total = Total {
                bytes,
                ..Default::default()
            };
            total.facts.observe(file.as_ref(), false, None);
            let id = index.insert(outer, name.into()).unwrap();
            index.set(id, total);
            facts.observe(name.as_ref(), true, None);
            entry.size += bytes;
            if name == "docs" {
                assert_eq!(detect(&entry, facts, &index), None);
            }
        }
        assert_eq!(detect(&entry, facts, &index), Some(Role::Project));
    }

    #[test]
    fn protected_versioned_installations_keep_their_identity_and_cache_is_a_separate_facet() {
        let root = std::env::temp_dir().join("identity-fixture");
        let mut index = Index::new(&root);
        let mut page = Page::new(root.clone());
        let mut roles = Vec::new();
        let mut rows = Vec::new();
        for (name, branches, expected) in [
            ("QClaw", vec![("v1.2.3", "QClaw.exe")], Role::QClaw),
            (
                "DeepSeek Desktop",
                vec![
                    ("DSH Desktop", "DSH Desktop.exe"),
                    ("dsh desktop beta", "DSH Desktop Beta.exe"),
                ],
                Role::DshBoth,
            ),
            ("qt CODE", vec![("Editor", "CMakeLists.txt")], Role::Qt),
            ("GPUCache", vec![], Role::Gpu),
        ] {
            let id = index.insert(0, name.into()).unwrap();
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
            let mut facts = Facts::default();
            if matches!(expected, Role::DshBoth | Role::QClaw) {
                facts.observe(".git".as_ref(), true, None);
            }
            if expected == Role::QClaw {
                assert_eq!(detect(&entry, facts, &index), Some(Role::Project));
            }
            for (branch, file) in branches {
                let child = index.insert(id, branch.into()).unwrap();
                let mut total = Total {
                    bytes: 256,
                    ..Default::default()
                };
                total.facts.observe(file.as_ref(), false, None);
                index.set(child, total);
            }
            assert_eq!(detect(&entry, facts, &index), Some(expected.clone()));
            roles.push((entry.path.clone(), expected));
            rows.push((entry, facts));
        }
        page.apply(Update::Listed(
            rows.iter().map(|row| row.0.clone()).collect(),
        ));
        page.apply(Update::Identities(roles));
        page.apply(Update::Insights(rows));
        page.apply(Update::Done);
        for i in [0, 1] {
            assert_eq!(page.entries[i].advice, Advice::Protected);
            assert_eq!(page.entries[i].kind, Kind::Apps);
            assert!(page.purpose(i).is_some());
        }
        let updates = page.entries[..2]
            .iter()
            .map(|e| (e.path.clone(), crate::ai::Decision::default()))
            .collect();
        page.apply_recognition(&updates, &Default::default());
        assert_eq!(page.purpose_counts().0, 0);
        page.filter = Filter::Kind(Kind::Other);
        page.rebuild();
        assert!(page.visible.is_empty());
        page.filter = Filter::Kind(Kind::Cache);
        page.rebuild();
        assert_eq!(page.visible, vec![3]);
        assert_eq!(page.totals[&Filter::All], 2048);
    }
}
