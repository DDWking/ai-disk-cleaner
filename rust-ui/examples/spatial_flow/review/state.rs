//! Offline interactive demo state (v7 — Proactive AI Suggestion Stage):
//! - Always strictly 2 top-level views: `空间概览` (Overview) | `列表视图` (ListView)
//! - Data-driven batch ordering: sorted by RiskTier -> Confidence -> explicit-selection requirement -> reclaimable gain.
//! - Proactive AI presentation: opens with high-confidence regenerable software caches,
//!   followed by verified uninstall residue (with personal/unknown items auto-held as safety exceptions),
//!   then version-matched old installers, group-compared duplicate files (explicit pick, >=1 copy locked),
//!   and finally AI-analyzed large folders (default untouched, user decides).
//! Never touches the real filesystem; all cleanup plans start empty (0 items, 0 B).
#![allow(dead_code)]
use std::{cmp::Reverse, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopTab {
    Overview,
    ListView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverviewStage {
    /// Before clicking AI analysis: MFT Spatial Ring + 6 top directory cards.
    MftRing,
    /// Animated 2-phase transition: directory highlight & extraction -> ring-to-stage handoff.
    Analyzing,
    /// After AI analysis: Living Mechanical Batch Dial Ring (still inside `空间概览`).
    AiBatches,
    /// Grand finale: Centered Master Energy Ring sweeps 360° to reclaim space & complete the story loop!
    MasterRelease,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListCategory {
    All,
    LargeFiles,
    Games,
    Media,
    Installers,
    Dev,
    Docs,
    Apps,
    Cache,
    Other,
}

impl ListCategory {
    pub const ALL: [Self; 10] = [
        Self::All,
        Self::LargeFiles,
        Self::Games,
        Self::Media,
        Self::Installers,
        Self::Dev,
        Self::Docs,
        Self::Apps,
        Self::Cache,
        Self::Other,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部项目",
            Self::LargeFiles => "大文件",
            Self::Games => "游戏娱乐",
            Self::Media => "影音动漫",
            Self::Installers => "下载与安装包",
            Self::Dev => "开发与工具",
            Self::Docs => "文档与资料",
            Self::Apps => "应用与系统",
            Self::Cache => "缓存与临时",
            Self::Other => "未归类",
        }
    }

    pub fn size_summary(self) -> &'static str {
        match self {
            Self::All => "386.4 GB",
            Self::LargeFiles => "29.3 GB",
            Self::Games => "58.2 GB",
            Self::Media => "54.2 GB",
            Self::Installers => "28.4 GB",
            Self::Dev => "61.8 GB",
            Self::Docs => "24.6 GB",
            Self::Apps => "114.4 GB",
            Self::Cache => "19.8 GB",
            Self::Other => "25.0 GB",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalView {
    None,
    PlanReview,
    Cleaning,
    CleanDone,
    History,
    Settings,
}

/// Risk classification that drives batch priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskTier {
    /// Low-risk regenerable caches or strictly verified regenerable uninstall residue.
    Low,
    /// Needs version or copy verification (old installers, duplicate files).
    Verify,
    /// Large folders with mixed/personal content: AI summarizes only, user decides.
    ManualOnly,
}

impl RiskTier {
    pub fn rank(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Verify => 1,
            Self::ManualOnly => 2,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "低风险 · 可再生",
            Self::Verify => "需核对版本/副本",
            Self::ManualOnly => "人工判断 · 默认不动",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    High,
    Medium,
    Manual,
}

impl Confidence {
    pub fn rank(self) -> u8 {
        match self {
            Self::High => 0,
            Self::Medium => 1,
            Self::Manual => 2,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "较高把握",
            Self::Medium => "需核实",
            Self::Manual => "由你决定",
        }
    }
}

/// Visual & interaction presentation tailored to each batch's nature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchMode {
    CacheByApp,
    VerifiedResidue,
    InstallerMatch,
    DuplicateCompare,
    LargeFolderSummary,
}

/// Role of an item within a batch. Immutable data property enforcing safety boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRole {
    /// AI actively suggests adding this item when the user adopts the batch (user can still keep individually).
    Recommended,
    /// Safety exception: stepped aside automatically, NEVER included in batch adopt or plan.
    SafetyException,
    /// Protected original copy in a duplicate group: locked kept so >= 1 copy always remains.
    DuplicateProtected,
    /// Duplicate copy in a duplicate group: NOT pre-selected; requires explicit user choice.
    DuplicateCandidate,
    /// Large folder in manual review: defaults to untouched; requires explicit user choice.
    ManualFolder,
}

impl ItemRole {
    pub fn is_protected(self) -> bool {
        matches!(self, Self::SafetyException | Self::DuplicateProtected)
    }

    pub fn is_explicit_choice(self) -> bool {
        matches!(self, Self::DuplicateCandidate | Self::ManualFolder)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchDecision {
    Pending,
    Adopted,
    Kept,
    Deferred,
    Executed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemVisual {
    AppIcon(usize), // index into crate::flow::FILES
    GenericFolder,
}

pub struct MftDir {
    pub title: &'static str,
    pub path: &'static str,
    pub size_text: &'static str,
    pub percent: f32,
    pub summary_line: Option<&'static str>,
    pub ring_color: u32,
    pub bar_color: u32,
    pub is_left: bool,
    pub list_category: ListCategory,
}

pub struct ListEntrySpec {
    pub name: &'static str,
    pub path: &'static str,
    pub category: ListCategory,
    pub is_large_file: bool,
    pub is_dir: bool,
    pub size_text: &'static str,
    pub percent_text: &'static str,
    pub ratio: f32,
    pub modified: &'static str,
    pub ai_hint: Option<&'static str>,
    pub visual: ItemVisual,
}

pub struct FolderSlice {
    pub label: &'static str,
    pub percent: u8,
    pub color: u32,
}

pub struct BatchItemSpec {
    pub name: &'static str,
    pub app_or_group: &'static str,
    pub subtitle: &'static str,
    pub dir: &'static str,
    pub size_mb: u32,
    pub size_text: &'static str,
    pub modified: &'static str,
    pub badge: &'static str,
    pub evidence_tags: &'static [&'static str],
    pub reason: &'static str,
    pub evidence_detail: &'static str,
    pub role: ItemRole,
    pub dup_group: Option<usize>,
    pub composition: &'static [FolderSlice],
    pub visual: ItemVisual,
}

pub struct BatchSpec {
    #[allow(dead_code)]
    pub id: &'static str,
    pub short_name: &'static str,
    pub headline: &'static str,
    pub basis: &'static str,
    #[allow(dead_code)]
    pub safety_note: &'static str,
    pub risk_tier: RiskTier,
    pub confidence: Confidence,
    pub mode: BatchMode,
    pub items: &'static [BatchItemSpec],
}

impl BatchSpec {
    /// True for batches where nothing may be swept into the plan without explicit per-item selection.
    pub fn requires_explicit_selection(&self) -> bool {
        matches!(
            self.mode,
            BatchMode::DuplicateCompare | BatchMode::LargeFolderSummary
        )
    }

    /// Reclaimable MB of AI-recommended items before user overrides (used for data-driven ranking).
    pub fn initial_adoptable_mb(&self) -> u32 {
        if self.requires_explicit_selection() {
            return 0;
        }
        self.items
            .iter()
            .filter(|it| it.role == ItemRole::Recommended)
            .map(|it| it.size_mb)
            .sum()
    }

    pub fn sort_key(&self) -> (u8, u8, bool, Reverse<u32>) {
        (
            self.risk_tier.rank(),
            self.confidence.rank(),
            self.requires_explicit_selection(),
            Reverse(self.initial_adoptable_mb()),
        )
    }
}

pub const DRIVE_TOTAL_GB: f32 = 512.0;
pub const DRIVE_USED_GB: f32 = 386.4;
pub const DRIVE_FREE_GB: f32 = 125.6;

pub const ANALYZE_SCAN_SECS: f32 = 1.08;
pub const ANALYZE_EXIT_SECS: f32 = 0.78;
pub const ANALYZE_TOTAL_SECS: f32 = ANALYZE_SCAN_SECS + ANALYZE_EXIT_SECS;

/// Order in which MFT directories highlight and extract candidate streams during analysis.
pub const ANALYZE_INSPECT_ORDER: [usize; 6] = [0, 3, 4, 1, 2, 5];

pub const MFT_DIRS: [MftDir; 6] = [
    MftDir {
        title: "Users（用户）",
        path: r"C:\Users",
        size_text: "168.4 GB",
        percent: 43.6,
        summary_line: Some("AppData 74.2 GB · Downloads 41.6 GB · Videos 29.8 GB"),
        ring_color: 0xff4d00,
        bar_color: 0xff4d00,
        is_left: true,
        list_category: ListCategory::All,
    },
    MftDir {
        title: "Program Files",
        path: r"C:\Program Files",
        size_text: "82.6 GB",
        percent: 21.4,
        summary_line: None,
        ring_color: 0x3f424a,
        bar_color: 0x575651,
        is_left: true,
        list_category: ListCategory::Apps,
    },
    MftDir {
        title: "Games",
        path: r"C:\Games",
        size_text: "58.2 GB",
        percent: 15.1,
        summary_line: None,
        ring_color: 0x6e6d6a,
        bar_color: 0x6e6d6a,
        is_left: true,
        list_category: ListCategory::Games,
    },
    MftDir {
        title: "ProgramData",
        path: r"C:\ProgramData",
        size_text: "39.4 GB",
        percent: 10.2,
        summary_line: None,
        ring_color: 0x8e8c86,
        bar_color: 0x8e8c86,
        is_left: false,
        list_category: ListCategory::Cache,
    },
    MftDir {
        title: "Windows",
        path: r"C:\Windows",
        size_text: "31.8 GB",
        percent: 8.2,
        summary_line: None,
        ring_color: 0xaba9a2,
        bar_color: 0xaba9a2,
        is_left: false,
        list_category: ListCategory::Apps,
    },
    MftDir {
        title: "其他目录与大文件",
        path: "含 412 个大体积文件",
        size_text: "7.6 GB",
        percent: 2.0,
        summary_line: None,
        ring_color: 0xe0dfda,
        bar_color: 0xd4d2cc,
        is_left: false,
        list_category: ListCategory::LargeFiles,
    },
];

pub const LIST_ENTRIES: [ListEntrySpec; 16] = [
    ListEntrySpec {
        name: "SteamLibrary",
        path: r"C:\Games\SteamLibrary",
        category: ListCategory::Games,
        is_large_file: false,
        is_dir: true,
        size_text: "46.8 GB",
        percent_text: "12.1%",
        ratio: 0.96,
        modified: "2026/10/19",
        ai_hint: Some("已安装游戏库 · 默认保留"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "Microsoft Visual Studio",
        path: r"C:\Program Files\Microsoft Visual Studio",
        category: ListCategory::Dev,
        is_large_file: false,
        is_dir: true,
        size_text: "34.8 GB",
        percent_text: "9.0%",
        ratio: 0.74,
        modified: "2026/11/19",
        ai_hint: Some("开发工具主程序 · 保护"),
        visual: ItemVisual::AppIcon(4),
    },
    ListEntrySpec {
        name: "Windows",
        path: r"C:\Windows",
        category: ListCategory::Apps,
        is_large_file: false,
        is_dir: true,
        size_text: "31.8 GB",
        percent_text: "8.2%",
        ratio: 0.68,
        modified: "昨天 09:12",
        ai_hint: Some("系统核心目录 · 保护"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "ext4.vhdx",
        path: r"C:\Users\User\AppData\Local\Docker\wsl\disk\ext4.vhdx",
        category: ListCategory::Dev,
        is_large_file: true,
        is_dir: false,
        size_text: "14.8 GB",
        percent_text: "3.8%",
        ratio: 0.44,
        modified: "今天 14:15",
        ai_hint: Some("WSL 虚拟磁盘 · 大文件"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "Package Cache",
        path: r"C:\ProgramData\Package Cache",
        category: ListCategory::Cache,
        is_large_file: false,
        is_dir: true,
        size_text: "16.4 GB",
        percent_text: "4.2%",
        ratio: 0.48,
        modified: "2026/11/12",
        ai_hint: Some("系统安装缓存 · 建议按需处理"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "Epic Games",
        path: r"C:\Games\Epic Games",
        category: ListCategory::Games,
        is_large_file: false,
        is_dir: true,
        size_text: "11.4 GB",
        percent_text: "3.0%",
        ratio: 0.36,
        modified: "2026/08/25",
        ai_hint: None,
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "Windows_11_24H2.iso",
        path: r"C:\Users\User\Downloads\Windows_11_24H2.iso",
        category: ListCategory::Installers,
        is_large_file: true,
        is_dir: false,
        size_text: "5.4 GB",
        percent_text: "1.4%",
        ratio: 0.25,
        modified: "2026/08/19",
        ai_hint: Some("系统镜像大文件 · 需核实"),
        visual: ItemVisual::AppIcon(5),
    },
    ListEntrySpec {
        name: "Work_Export_2025Q3",
        path: r"C:\Users\User\Documents\Work_Export_2025Q3",
        category: ListCategory::Other,
        is_large_file: false,
        is_dir: true,
        size_text: "4.8 GB",
        percent_text: "1.2%",
        ratio: 0.23,
        modified: "2025/09/29",
        ai_hint: Some("大文件夹 · 默认不动"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "Temp_Unpacked_Assets",
        path: r"C:\Users\User\Downloads\Temp_Unpacked_Assets",
        category: ListCategory::Other,
        is_large_file: false,
        is_dir: true,
        size_text: "3.6 GB",
        percent_text: "0.9%",
        ratio: 0.19,
        modified: "2026/04/11",
        ai_hint: Some("大文件夹 · 默认不动"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "2025_年度素材归档.zip",
        path: r"C:\Users\User\Downloads\2025_年度素材归档.zip",
        category: ListCategory::Docs,
        is_large_file: true,
        is_dir: false,
        size_text: "3.1 GB",
        percent_text: "0.8%",
        ratio: 0.17,
        modified: "2026/10/14",
        ai_hint: Some("大体积个人归档 · 人工判断"),
        visual: ItemVisual::AppIcon(5),
    },
    ListEntrySpec {
        name: "项目演示录屏_4K.mp4",
        path: r"C:\Users\User\Videos\项目演示录屏_4K.mp4",
        category: ListCategory::Media,
        is_large_file: true,
        is_dir: false,
        size_text: "2.4 GB",
        percent_text: "0.6%",
        ratio: 0.15,
        modified: "2026/11/03",
        ai_hint: Some("4K 视频大文件 · 人工判断"),
        visual: ItemVisual::AppIcon(15),
    },
    ListEntrySpec {
        name: "SoftwareDistribution\\Download",
        path: r"C:\Windows\SoftwareDistribution\Download",
        category: ListCategory::Cache,
        is_large_file: false,
        is_dir: true,
        size_text: "1.8 GB",
        percent_text: "0.5%",
        ratio: 0.14,
        modified: "2026/11/12",
        ai_hint: Some("可重建系统更新缓存 · 批次 1"),
        visual: ItemVisual::GenericFolder,
    },
    ListEntrySpec {
        name: "产品原型源文件_合集.fig",
        path: r"C:\Users\User\Documents\Design\产品原型源文件_合集.fig",
        category: ListCategory::Docs,
        is_large_file: true,
        is_dir: false,
        size_text: "1.2 GB",
        percent_text: "0.3%",
        ratio: 0.11,
        modified: "2026/11/28",
        ai_hint: Some("设计工程大文件 · 保留"),
        visual: ItemVisual::AppIcon(9),
    },
    ListEntrySpec {
        name: "发布会录像_副本.mp4",
        path: r"C:\Users\User\Downloads\发布会录像_副本.mp4",
        category: ListCategory::Media,
        is_large_file: true,
        is_dir: false,
        size_text: "826 MB",
        percent_text: "0.2%",
        ratio: 0.09,
        modified: "2026/05/03",
        ai_hint: Some("重复副本 · 批次 4 逐组核对"),
        visual: ItemVisual::AppIcon(15),
    },
    ListEntrySpec {
        name: "VisualStudioSetup_17.8.exe",
        path: r"C:\Users\User\Downloads\VisualStudioSetup_17.8.exe",
        category: ListCategory::Installers,
        is_large_file: true,
        is_dir: false,
        size_text: "642 MB",
        percent_text: "0.2%",
        ratio: 0.08,
        modified: "2025/11/14",
        ai_hint: Some("旧安装包 · 本机已装 17.12"),
        visual: ItemVisual::AppIcon(4),
    },
    ListEntrySpec {
        name: "Figma-124.3.0-setup.exe",
        path: r"C:\Users\User\Downloads\Figma-124.3.0-setup.exe",
        category: ListCategory::Installers,
        is_large_file: true,
        is_dir: false,
        size_text: "584 MB",
        percent_text: "0.2%",
        ratio: 0.08,
        modified: "2025/12/02",
        ai_hint: Some("旧安装包 · 本机已装 124.5"),
        visual: ItemVisual::AppIcon(20),
    },
];

/// Deliberately stored in non-display order so `ordered_batch_indices()` proves
/// presentation order is computed strictly from RiskTier -> Confidence -> explicit -> gain.
pub const BATCHES_RAW: [BatchSpec; 5] = [
    // Raw 0: Installers (Verify / Medium / explicit=false / 1394 MB) -> Ranked #3
    BatchSpec {
        id: "installers",
        short_name: "旧安装包",
        headline: "匹配到 3 个旧版安装包 · 已核对本机版本",
        basis: "对比了本机已装软件版本号，仅建议版本号低于当前已装版本的安装包；解压目录和未装版本已自动保留。",
        safety_note: "仅针对旧版安装程序，不会卸载或修改已安装软件；若需保留离线安装包，可单项点「保留此项」。",
        risk_tier: RiskTier::Verify,
        confidence: Confidence::Medium,
        mode: BatchMode::InstallerMatch,
        items: &[
            BatchItemSpec {
                name: "VisualStudioSetup_17.8.exe",
                app_or_group: "Visual Studio",
                subtitle: "旧包 17.8  →  本机已装 17.12",
                dir: r"C:\Users\User\Downloads",
                size_mb: 642,
                size_text: "642 MB",
                modified: "2025/11/14",
                badge: "已装更新版 17.12",
                evidence_tags: &["注册表版本 17.12.4", "12 个月未访问"],
                reason: "本机已安装 Visual Studio 17.12，此旧版引导程序长期未再调用。",
                evidence_detail: "在已安装程序列表检测到 Visual Studio 2022 v17.12.4，安装包位于 Downloads 目录。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(4),
            },
            BatchItemSpec {
                name: "Figma-124.3.0-setup.exe",
                app_or_group: "Figma",
                subtitle: "旧包 124.3  →  本机已装 124.5",
                dir: r"C:\Users\User\Downloads",
                size_mb: 584,
                size_text: "584 MB",
                modified: "2025/12/02",
                badge: "已装更新版 124.5",
                evidence_tags: &["LocalAppData 124.5.1", "位于 Downloads"],
                reason: "本机已运行 Figma 124.5，此旧版本安装程序通常无需重复留存。",
                evidence_detail: "检测到当前客户端目录版本号高于安装包，建议核实无需离线回滚后再清理。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(20),
            },
            BatchItemSpec {
                name: "ChromeSetup_134.0.exe",
                app_or_group: "Google Chrome",
                subtitle: "旧包 134.0  →  本机已装 135.0",
                dir: r"C:\Users\User\Downloads",
                size_mb: 168,
                size_text: "168 MB",
                modified: "2025/10/08",
                badge: "已装更新版 135.0",
                evidence_tags: &["Chrome 135.0 已就绪", "历史下载包"],
                reason: "Chrome 已自动升级至 135.0，该旧安装包已落后当前版本。",
                evidence_detail: "在 Program Files\\Google\\Chrome\\Application 检测到 135.0 版本。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(8),
            },
            BatchItemSpec {
                name: "OldSetup_Extracted_202508",
                app_or_group: "普通文件夹",
                subtitle: "仅见解压目录 · 无版本匹配",
                dir: r"C:\Users\User\Downloads",
                size_mb: 318,
                size_text: "318 MB",
                modified: "2025/08/19",
                badge: "归属未核实 · 例外",
                evidence_tags: &["无签名匹配", "可能含自存文件"],
                reason: "缺少明确软件归属与已装版本对照，不能仅凭目录名纳入建议，已自动保留。",
                evidence_detail: "目录包含 setup.exe 与 24 个零散资源文件，为避免误删自存内容已移出自动建议。",
                role: ItemRole::SafetyException,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "NotionSetup_4.9.2.msi",
                app_or_group: "Notion",
                subtitle: "本机未检测到匹配已装版本",
                dir: r"C:\Users\User\Downloads",
                size_mb: 112,
                size_text: "112 MB",
                modified: "2026/09/12",
                badge: "未装对应版 · 例外",
                evidence_tags: &["未匹配已装记录", "默认保留"],
                reason: "未查到对应已安装版本，可能是预备安装的离线包，自动保留不随批处理。",
                evidence_detail: "缺少本机同版本或更高版本安装记录，按保守原则移出本批建议。",
                role: ItemRole::SafetyException,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(2),
            },
        ],
    },
    // Raw 1: Large Folders (ManualOnly / Manual / explicit=true / 0 auto MB) -> Ranked #5
    BatchSpec {
        id: "large_folders",
        short_name: "大文件夹",
        headline: "AI 已拆解 4 个大文件夹 · 默认不动，由你决定",
        basis: "展示真实文件夹名称、路径、内容构成与长期未改依据；AI 不代做决定，默认全部保留，仅加入你明确选中的目录。",
        safety_note: "这些目录可能包含个人成果、旧机备份或工程导出；建议先确认是否已异地备份，再按需选择。",
        risk_tier: RiskTier::ManualOnly,
        confidence: Confidence::Manual,
        mode: BatchMode::LargeFolderSummary,
        items: &[
            BatchItemSpec {
                name: "Work_Export_2025Q3",
                app_or_group: "文档与导出",
                subtitle: "186 个文件 · 14 个月未修改",
                dir: r"C:\Users\User\Documents\Work_Export_2025Q3",
                size_mb: 4820,
                size_text: "4.8 GB",
                modified: "2025/09/29",
                badge: "默认不动 · 人工决定",
                evidence_tags: &["视频 54%", "压缩包 28%", "图片 18%"],
                reason: "疑为历史季度导出成品，长期未修改；若已交付归档，可按需移出 C 盘。",
                evidence_detail: "包含 .mp4 导出片与 .zip 打包素材，无程序依赖记录；默认保持不动，需你手动确认。",
                role: ItemRole::ManualFolder,
                dup_group: None,
                composition: &[
                    FolderSlice {
                        label: "视频 .mp4",
                        percent: 54,
                        color: 0xff4d00,
                    },
                    FolderSlice {
                        label: "归档 .zip",
                        percent: 28,
                        color: 0x3f424a,
                    },
                    FolderSlice {
                        label: "图片 .png",
                        percent: 18,
                        color: 0xa8a59e,
                    },
                ],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "Temp_Unpacked_Assets",
                app_or_group: "下载解压目录",
                subtitle: "642 个散件 · 位于 Downloads",
                dir: r"C:\Users\User\Downloads\Temp_Unpacked_Assets",
                size_mb: 3640,
                size_text: "3.6 GB",
                modified: "2026/04/11",
                badge: "默认不动 · 人工决定",
                evidence_tags: &["贴图 49%", "散件 35%", "日志 16%"],
                reason: "位于下载目录的扁平解压内容，未见快捷方式引用，请核实原压缩包是否仍在。",
                evidence_detail: "目录结构符合压缩包临时解压特征，但归属未经程序签名证实，默认不动。",
                role: ItemRole::ManualFolder,
                dup_group: None,
                composition: &[
                    FolderSlice {
                        label: "贴图资源",
                        percent: 49,
                        color: 0xff783c,
                    },
                    FolderSlice {
                        label: "工程散件",
                        percent: 35,
                        color: 0x575651,
                    },
                    FolderSlice {
                        label: "日志/文本",
                        percent: 16,
                        color: 0xc2bfb7,
                    },
                ],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "Backup_Old_Machine",
                app_or_group: "疑似旧机备份",
                subtitle: "1,420 个文件 · 位于桌面",
                dir: r"C:\Users\User\Desktop\Backup_Old_Machine",
                size_mb: 2680,
                size_text: "2.7 GB",
                modified: "2025/06/04",
                badge: "高价值提示 · 建议保留",
                evidence_tags: &["照片 46%", "文档 38%", "归档 16%"],
                reason: "命名含 Backup 且内含大量照片与文档，建议优先保留或先转移至外置硬盘。",
                evidence_detail: "包含照片、表格与合同类文档混合数据，AI 提醒谨慎核对，不建议直接删除。",
                role: ItemRole::ManualFolder,
                dup_group: None,
                composition: &[
                    FolderSlice {
                        label: "照片",
                        percent: 46,
                        color: 0x229674,
                    },
                    FolderSlice {
                        label: "文档表格",
                        percent: 38,
                        color: 0x3f424a,
                    },
                    FolderSlice {
                        label: "压缩包",
                        percent: 16,
                        color: 0xb8b5ad,
                    },
                ],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "Data_Dump_0918",
                app_or_group: "根目录导出数据",
                subtitle: "94 个文件 · 位于 C:\\Temp",
                dir: r"C:\Temp\Data_Dump_0918",
                size_mb: 1460,
                size_text: "1.5 GB",
                modified: "2026/09/18",
                badge: "默认不动 · 人工决定",
                evidence_tags: &["日志 62%", "CSV 31%", "其他 7%"],
                reason: "位于 C:\\Temp 的历史日志与数据导出，无运行中进程占用，请确认无留存需要。",
                evidence_detail: "主要为大体积 .log 与 .csv 文本导出文件，需人工确认是否仍用于问题排查。",
                role: ItemRole::ManualFolder,
                dup_group: None,
                composition: &[
                    FolderSlice {
                        label: "日志 .log",
                        percent: 62,
                        color: 0x6e6d6a,
                    },
                    FolderSlice {
                        label: "数据 .csv",
                        percent: 31,
                        color: 0xff783c,
                    },
                    FolderSlice {
                        label: "其他",
                        percent: 7,
                        color: 0xd4d2cc,
                    },
                ],
                visual: ItemVisual::GenericFolder,
            },
        ],
    },
    // Raw 2: Verified Uninstall Residue (Low / High / explicit=false / 1240 MB) -> Ranked #2
    BatchSpec {
        id: "residue",
        short_name: "卸载残留",
        headline: "核实到 3 处已卸载程序的可再生残留",
        basis: "同时满足「归属明确 + 已确认卸载 + 仅含可再生缓存」才纳入建议；个人配置与归属未知目录已退到一旁保留。",
        safety_note: "不会仅凭目录名、体积或程序未安装就建议清理；含个人配置/存档/未知归属的目录均锁定为例外。",
        risk_tier: RiskTier::Low,
        confidence: Confidence::High,
        mode: BatchMode::VerifiedResidue,
        items: &[
            BatchItemSpec {
                name: "Spotify 离线音频缓存",
                app_or_group: "Spotify",
                subtitle: "Storage 分片缓存 · 已核实卸载",
                dir: r"C:\Users\User\AppData\Local\Spotify\Storage",
                size_mb: 620,
                size_text: "620 MB",
                modified: "2025/11/02",
                badge: "已卸载 · 仅缓存",
                evidence_tags: &["已卸载确认", "仅可再生分片"],
                reason: "注册表与安装目录确认已卸载，此子目录仅存可重新拉取的音频分片缓存。",
                evidence_detail: "2025/11 卸载后无主程序与后台服务；仅选中 Storage 缓存目录，不含用户播放列表配置。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(16),
            },
            BatchItemSpec {
                name: "Discord 历史更新包缓存",
                app_or_group: "Discord",
                subtitle: "packages 更新归档 · 已核实卸载",
                dir: r"C:\Users\User\AppData\Local\Discord\packages",
                size_mb: 340,
                size_text: "340 MB",
                modified: "2025/10/14",
                badge: "已卸载 · 更新包",
                evidence_tags: &["已卸载确认", "仅 .nupkg 包"],
                reason: "主程序已卸载且无自启项，目录内仅为旧版本升级用的 .nupkg 缓存包。",
                evidence_detail: "核实无运行进程与启动项，仅限 packages 更新缓存目录，不含聊天缓存与设置。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(13),
            },
            BatchItemSpec {
                name: "OldDriver_ExtractCache",
                app_or_group: "旧版驱动解压目录",
                subtitle: "551.86 解压副本 · 当前已装 566.14",
                dir: r"C:\ProgramData\DisplayDriver\ExtractCache",
                size_mb: 280,
                size_text: "280 MB",
                modified: "2025/08/15",
                badge: "驱动已替换 · 临时",
                evidence_tags: &["版本已升级替换", "无驱动引用"],
                reason: "旧显卡驱动安装时的临时解压目录，系统当前已升级至更新驱动版本。",
                evidence_detail: "驱动存储区核对显示当前生效版本为 566.14，此 551.86 解压目录不再被调用。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "LegacyNote_UserProfile",
                app_or_group: "个人配置与笔记库",
                subtitle: "含配置与本地数据库 · 不可随批清理",
                dir: r"C:\Users\User\AppData\Roaming\LegacyNote\Profile",
                size_mb: 185,
                size_text: "185 MB",
                modified: "2025/09/19",
                badge: "个人配置 · 自动保留",
                evidence_tags: &["含个人资料/配置", "禁止随批采纳"],
                reason: "虽未检测到主程序，但目录内含笔记数据库与个人配置，自动保留以防重装丢失。",
                evidence_detail: "检测到 .sqlite 与 config.json 用户数据文件；按安全策略不前置推荐，已锁定保留。",
                role: ItemRole::SafetyException,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "UnknownApp_Data_2025",
                app_or_group: "普通文件夹",
                subtitle: "归属与卸载证据不足 · 自动保留",
                dir: r"C:\Users\User\AppData\Local\UnknownApp_Data_2025",
                size_mb: 460,
                size_text: "460 MB",
                modified: "2025/12/03",
                badge: "归属未知 · 自动保留",
                evidence_tags: &["缺少卸载证据", "禁止随批采纳"],
                reason: "无法核实软件归属与卸载记录，不能仅凭目录名或体积判定残留，已退到保留区。",
                evidence_detail: "缺少可核验的软件签名或卸载日志；系统拒绝将其作为卸载残留自动推荐。",
                role: ItemRole::SafetyException,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
        ],
    },
    // Raw 3: Duplicate Files (Verify / Medium / explicit=true / 0 auto MB) -> Ranked #4
    BatchSpec {
        id: "duplicates",
        short_name: "重复文件",
        headline: "比对出 3 组重复文件 · 每组锁定原件，请按需选副本",
        basis: "SHA-256 校验内容一致；每组已锁定保留至少 1 份主目录原件，副本默认不选中，须由你逐组勾选后才加入计划。",
        safety_note: "每组至少保留 1 份原件，无法同时移除同一组的全部副本；未勾选的副本不会被批量误收。",
        risk_tier: RiskTier::Verify,
        confidence: Confidence::Medium,
        mode: BatchMode::DuplicateCompare,
        items: &[
            // Group 0
            BatchItemSpec {
                name: "发布会录像.mp4",
                app_or_group: "重复组 1 · 视频原件",
                subtitle: "主目录原件 · 已锁定保留",
                dir: r"C:\Users\User\Videos",
                size_mb: 826,
                size_text: "826 MB",
                modified: "2026/05/01",
                badge: "原件 · 锁定保留",
                evidence_tags: &["SHA-256 一致", "主目录原件"],
                reason: "位于 Videos 主归档目录的原件，系统锁定保留，确保至少留存 1 份。",
                evidence_detail: "文件长度与 SHA-256 哈希与下载目录副本完全一致；本份锁定不可选入清理。",
                role: ItemRole::DuplicateProtected,
                dup_group: Some(0),
                composition: &[],
                visual: ItemVisual::AppIcon(15),
            },
            BatchItemSpec {
                name: "发布会录像_副本.mp4",
                app_or_group: "重复组 1 · 下载副本",
                subtitle: "与 Videos 原件哈希一致 · 默认未选",
                dir: r"C:\Users\User\Downloads",
                size_mb: 826,
                size_text: "826 MB",
                modified: "2026/05/03",
                badge: "重复副本 · 待选择",
                evidence_tags: &["SHA-256 一致", "位于 Downloads"],
                reason: "与 C:\\Users\\User\\Videos\\发布会录像.mp4 内容一致，确认原件可用后可选入计划。",
                evidence_detail: "下载目录中的重复保存副本，创建后未再修改；默认未选，需你显式勾选。",
                role: ItemRole::DuplicateCandidate,
                dup_group: Some(0),
                composition: &[],
                visual: ItemVisual::AppIcon(15),
            },
            // Group 1
            BatchItemSpec {
                name: "素材包.zip",
                app_or_group: "重复组 2 · 工程原件",
                subtitle: "工程目录原件 · 已锁定保留",
                dir: r"C:\Projects",
                size_mb: 680,
                size_text: "680 MB",
                modified: "2026/06/10",
                badge: "原件 · 锁定保留",
                evidence_tags: &["SHA-256 一致", "工程目录原件"],
                reason: "位于 Projects 工程目录的原始压缩包，锁定保留。",
                evidence_detail: "作为该组唯一锁定原件，不可加入清理计划。",
                role: ItemRole::DuplicateProtected,
                dup_group: Some(1),
                composition: &[],
                visual: ItemVisual::AppIcon(5),
            },
            BatchItemSpec {
                name: "素材包_下载备份.zip",
                app_or_group: "重复组 2 · 下载副本",
                subtitle: "与 Projects 原件哈希一致 · 默认未选",
                dir: r"C:\Users\User\Downloads",
                size_mb: 680,
                size_text: "680 MB",
                modified: "2026/06/18",
                badge: "重复副本 · 待选择",
                evidence_tags: &["SHA-256 一致", "位于 Downloads"],
                reason: "与 C:\\Projects\\素材包.zip 内容一致，核实后可勾选加入待确认计划。",
                evidence_detail: "ZIP 归档字节与校验值一致，默认未选，避免批量误收。",
                role: ItemRole::DuplicateCandidate,
                dup_group: Some(1),
                composition: &[],
                visual: ItemVisual::AppIcon(5),
            },
            // Group 2
            BatchItemSpec {
                name: "第2版海报.psd",
                app_or_group: "重复组 3 · 设计原件",
                subtitle: "设计目录原件 · 已锁定保留",
                dir: r"C:\Design\展会",
                size_mb: 246,
                size_text: "246 MB",
                modified: "2026/07/20",
                badge: "原件 · 锁定保留",
                evidence_tags: &["SHA-256 一致", "设计目录原件"],
                reason: "位于 Design\\展会 的主源文件，系统锁定保留。",
                evidence_detail: "作为该组锁定原件，不会进入清理计划。",
                role: ItemRole::DuplicateProtected,
                dup_group: Some(2),
                composition: &[],
                visual: ItemVisual::AppIcon(18),
            },
            BatchItemSpec {
                name: "第2版海报_副本.psd",
                app_or_group: "重复组 3 · 下载副本",
                subtitle: "与 Design 原件哈希一致 · 默认未选",
                dir: r"C:\Users\User\Downloads",
                size_mb: 246,
                size_text: "246 MB",
                modified: "2026/07/25",
                badge: "重复副本 · 待选择",
                evidence_tags: &["SHA-256 一致", "位于 Downloads"],
                reason: "与 C:\\Design\\展会\\第2版海报.psd 内容一致，可按需选择清理此副本。",
                evidence_detail: "图层数据与 SHA-256 完全一致，默认未选，由你逐组决定。",
                role: ItemRole::DuplicateCandidate,
                dup_group: Some(2),
                composition: &[],
                visual: ItemVisual::AppIcon(18),
            },
        ],
    },
    // Raw 4: Regenerable Software Caches (Low / High / explicit=false / 4780 MB) -> Ranked #1 (OPENER!)
    BatchSpec {
        id: "caches",
        short_name: "软件缓存",
        headline: "AI 先整理出 4 组可重建软件缓存",
        basis: "按应用归拢高把握可再生缓存，清理后软件按需自动重建；浏览器书签、密码与个人配置已自动分离到保留区。",
        safety_note: "缓存清理可能导致下次打开部分页面稍慢以重新生成缓存，不含个人文档；点「采纳建议」仅加入待确认计划。",
        risk_tier: RiskTier::Low,
        confidence: Confidence::High,
        mode: BatchMode::CacheByApp,
        items: &[
            BatchItemSpec {
                name: "Windows 更新下载缓存",
                app_or_group: "Windows Update",
                subtitle: "SoftwareDistribution\\Download",
                dir: r"C:\Windows\SoftwareDistribution\Download",
                size_mb: 1820,
                size_text: "1.8 GB",
                modified: "2026/11/12",
                badge: "可重建 · 系统更新",
                evidence_tags: &["补丁已生效", "30 天未调用"],
                reason: "已完成安装的系统补丁历史下载包，清理后系统需要时会重新拉取。",
                evidence_detail: "位于 Windows\\SoftwareDistribution\\Download，对应更新已生效超过 30 天。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "Chrome 网页与着色器缓存",
                app_or_group: "Google Chrome",
                subtitle: "Code Cache · GPUCache（已剥离配置）",
                dir: r"C:\Users\User\AppData\Local\Google\Chrome\User Data\Default\Code Cache",
                size_mb: 1240,
                size_text: "1.2 GB",
                modified: "今天 10:15",
                badge: "可重建 · 按应用归拢",
                evidence_tags: &["仅缓存目录", "不动书签/密码"],
                reason: "网页脚本与 GPU 着色器缓存，清理后自动重建，不影响书签与登录态。",
                evidence_detail: "仅包含 Code Cache 与 GPUCache 子目录，用户配置和 Cookie 已隔离在保留例外中。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(8),
            },
            BatchItemSpec {
                name: "pnpm 离线依赖缓存",
                app_or_group: "pnpm 开发工具",
                subtitle: "pnpm\\store（60 天未命中包）",
                dir: r"C:\Users\User\AppData\Local\pnpm\store",
                size_mb: 980,
                size_text: "980 MB",
                modified: "2026/10/02",
                badge: "可重建 · 开发缓存",
                evidence_tags: &["长期未命中", "可重新拉取"],
                reason: "历史项目拉取的离线依赖包缓存，不影响现有工程，下次安装按需拉取。",
                evidence_detail: "统计到 60 天未命中的离线包缓存；如近期需离线装包，可点「保留此项」。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::GenericFolder,
            },
            BatchItemSpec {
                name: "VS Code 历史扩展缓存",
                app_or_group: "Visual Studio Code",
                subtitle: "CachedExtensionVSIXs 旧升级包",
                dir: r"C:\Users\User\AppData\Roaming\Code\CachedExtensionVSIXs",
                size_mb: 740,
                size_text: "740 MB",
                modified: "2026/09/18",
                badge: "可重建 · 扩展包",
                evidence_tags: &["历史 VSIX 副本", "不影响已装扩展"],
                reason: "扩展升级后遗留的历史 VSIX 下载缓存，已安装扩展独立保存在 .vscode。",
                evidence_detail: "仅针对 CachedExtensionVSIXs 离线包缓存，不触碰 settings.json 与已装扩展。",
                role: ItemRole::Recommended,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(4),
            },
            BatchItemSpec {
                name: "Chrome 用户配置与登录数据",
                app_or_group: "Google Chrome",
                subtitle: "Bookmarks · Preferences · Login Data",
                dir: r"C:\Users\User\AppData\Local\Google\Chrome\User Data\Default",
                size_mb: 410,
                size_text: "410 MB",
                modified: "今天 14:20",
                badge: "个人配置 · 自动保留",
                evidence_tags: &["书签/登录态", "禁止随批采纳"],
                reason: "包含浏览器书签、扩展设置与登录数据，已自动退到保留区，绝不随缓存清理。",
                evidence_detail: "同在 Chrome Default 目录下的个人配置与数据库文件，被安全规则强制排除在清理建议之外。",
                role: ItemRole::SafetyException,
                dup_group: None,
                composition: &[],
                visual: ItemVisual::AppIcon(8),
            },
        ],
    },
];

/// Computes the deterministic display order of `BATCHES_RAW` purely from structured data:
/// 1) RiskTier (Low -> Verify -> ManualOnly)
/// 2) Confidence (High -> Medium -> Manual)
/// 3) Explicit-selection requirement (auto-recommend first, manual-selection after)
/// 4) Reclaimable gain descending (`initial_adoptable_mb`)
pub fn ordered_batch_indices() -> Vec<usize> {
    let mut indices: Vec<usize> = (0..BATCHES_RAW.len()).collect();
    indices.sort_by_key(|&idx| BATCHES_RAW[idx].sort_key());
    indices
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingUndoEntry {
    pub slot: usize,
    pub raw_batch: usize,
    pub item_idx: usize,
    pub was_clean: bool,
}

pub struct HistoryEntry {
    pub summary: String,
    pub item_names: Vec<&'static str>,
    pub total_mb: u32,
    pub action_label: &'static str,
}

pub struct PlannedItemRef {
    pub raw_batch: usize,
    pub item_idx: usize,
    pub batch_name: &'static str,
    pub item: &'static BatchItemSpec,
}

pub struct DemoState {
    pub tab: TopTab,
    pub stage: OverviewStage,
    pub selected_mft_dir: usize,
    pub list_category: ListCategory,
    pub list_checked: [bool; LIST_ENTRIES.len()],
    pub ai_ready: bool,
    pub analyze_started: Option<Instant>,
    /// Data-driven display order of raw batches (len == BATCHES_RAW.len()).
    pub batch_order: Vec<usize>,
    /// Current position `0..batch_order.len()` in display order.
    pub current_slot: usize,
    /// Focused/hovered item index per display slot.
    pub focused_item: Vec<usize>,
    /// Per raw-batch per-item flag: for Recommended items, true = user clicked「保留此项」.
    pub user_kept: Vec<Vec<bool>>,
    /// Per raw-batch per-item flag: for DuplicateCandidate / ManualFolder, true = explicitly chosen by user.
    pub explicit_selected: Vec<Vec<bool>>,
    /// Single source of truth for items currently inside the global pending cleanup plan.
    /// Indexed by `[raw_batch][item_idx]`. Starts ALL false; never double-counts.
    pub in_plan: Vec<Vec<bool>>,
    /// Per-item ring consumption state (`ring_resolved[raw_batch][item_idx] = true` once decided on the dial ring).
    pub ring_resolved: Vec<Vec<bool>>,
    /// Decision status per display slot.
    pub batch_decision: Vec<BatchDecision>,
    /// Undo history for Z-key Time-Rewind animation on the mechanical dial ring.
    pub undo_stack: Vec<RingUndoEntry>,
    pub modal: ModalView,
    pub clean_started: Option<Instant>,
    pub master_release_sizes: Vec<u32>,
    pub master_release_count: usize,
    pub master_release_total_mb: u32,
    pub master_release_done: bool,
    pub last_cleaned_count: usize,
    pub last_cleaned_mb: u32,
    pub history: Vec<HistoryEntry>,
}

impl Default for DemoState {
    fn default() -> Self {
        Self::new(OverviewStage::MftRing)
    }
}

impl DemoState {
    pub fn new(initial: OverviewStage) -> Self {
        let batch_order = ordered_batch_indices();
        let n = batch_order.len();
        let user_kept: Vec<Vec<bool>> = BATCHES_RAW
            .iter()
            .map(|b| vec![false; b.items.len()])
            .collect();
        let explicit_selected: Vec<Vec<bool>> = BATCHES_RAW
            .iter()
            .map(|b| vec![false; b.items.len()])
            .collect();
        let in_plan: Vec<Vec<bool>> = BATCHES_RAW
            .iter()
            .map(|b| vec![false; b.items.len()])
            .collect();
        let ring_resolved: Vec<Vec<bool>> = BATCHES_RAW
            .iter()
            .map(|b| vec![false; b.items.len()])
            .collect();
        let focused_item = batch_order
            .iter()
            .map(|&raw_b| {
                // Default focus on first non-protected item (or 0).
                BATCHES_RAW[raw_b]
                    .items
                    .iter()
                    .position(|it| !it.role.is_protected())
                    .unwrap_or(0)
            })
            .collect();

        Self {
            tab: TopTab::Overview,
            stage: initial,
            selected_mft_dir: 0,
            list_category: ListCategory::All,
            list_checked: [false; LIST_ENTRIES.len()],
            ai_ready: initial == OverviewStage::AiBatches,
            analyze_started: None,
            batch_order,
            current_slot: 0,
            focused_item,
            user_kept,
            explicit_selected,
            in_plan,
            ring_resolved,
            batch_decision: vec![BatchDecision::Pending; n],
            undo_stack: Vec::new(),
            modal: ModalView::None,
            clean_started: None,
            master_release_sizes: Vec::new(),
            master_release_count: 0,
            master_release_total_mb: 0,
            master_release_done: false,
            last_cleaned_count: 0,
            last_cleaned_mb: 0,
            history: Vec::new(),
        }
    }

    pub fn batch_count(&self) -> usize {
        self.batch_order.len()
    }

    pub fn raw_batch_at(&self, slot: usize) -> usize {
        self.batch_order[slot.min(self.batch_order.len() - 1)]
    }

    pub fn batch_at(&self, slot: usize) -> &'static BatchSpec {
        &BATCHES_RAW[self.raw_batch_at(slot)]
    }

    pub fn batch(&self) -> &'static BatchSpec {
        self.batch_at(self.current_slot)
    }

    pub fn filtered_list_indices(&self) -> Vec<usize> {
        LIST_ENTRIES
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let matched = match self.list_category {
                    ListCategory::All => true,
                    ListCategory::LargeFiles => e.is_large_file,
                    other => e.category == other,
                };
                matched.then_some(i)
            })
            .collect()
    }

    pub fn category_count(&self, cat: ListCategory) -> usize {
        LIST_ENTRIES
            .iter()
            .filter(|e| match cat {
                ListCategory::All => true,
                ListCategory::LargeFiles => e.is_large_file,
                other => e.category == other,
            })
            .count()
    }

    pub fn list_checked_count(&self) -> usize {
        self.list_checked.iter().filter(|&&c| c).count()
    }

    pub fn start_ai_analysis(&mut self) {
        self.tab = TopTab::Overview;
        if self.ai_ready {
            self.stage = OverviewStage::AiBatches;
            return;
        }
        self.stage = OverviewStage::Analyzing;
        self.analyze_started = Some(Instant::now());
    }

    pub fn analyze_elapsed(&self) -> f32 {
        self.analyze_started
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.)
    }

    pub fn analyze_scan_progress(&self) -> f32 {
        (self.analyze_elapsed() / ANALYZE_SCAN_SECS).clamp(0., 1.)
    }

    pub fn analyze_inspect_dir(&self) -> Option<usize> {
        if self.stage != OverviewStage::Analyzing {
            return None;
        }
        let p = self.analyze_scan_progress();
        if p >= 0.999 {
            return None;
        }
        let slot = ((p * ANALYZE_INSPECT_ORDER.len() as f32).floor() as usize)
            .min(ANALYZE_INSPECT_ORDER.len() - 1);
        Some(ANALYZE_INSPECT_ORDER[slot])
    }

    pub fn analyze_exit_progress(&self) -> f32 {
        ((self.analyze_elapsed() - ANALYZE_SCAN_SECS) / ANALYZE_EXIT_SECS).clamp(0., 1.)
    }

    pub fn analyze_done(&self) -> bool {
        self.analyze_elapsed() >= ANALYZE_TOTAL_SECS
    }

    pub fn finish_ai_analysis(&mut self) {
        self.ai_ready = true;
        self.analyze_started = None;
        self.stage = OverviewStage::AiBatches;
    }

    pub fn focus_idx(&self) -> usize {
        let max_idx = self.batch().items.len().saturating_sub(1);
        self.focused_item[self.current_slot].min(max_idx)
    }

    pub fn set_focus(&mut self, item_idx: usize) {
        if item_idx < self.batch().items.len() {
            self.focused_item[self.current_slot] = item_idx;
        }
    }

    pub fn is_user_kept(&self, slot: usize, item_idx: usize) -> bool {
        let raw_b = self.raw_batch_at(slot);
        self.user_kept
            .get(raw_b)
            .and_then(|v| v.get(item_idx))
            .copied()
            .unwrap_or(false)
    }

    pub fn is_explicit_selected(&self, slot: usize, item_idx: usize) -> bool {
        let raw_b = self.raw_batch_at(slot);
        self.explicit_selected
            .get(raw_b)
            .and_then(|v| v.get(item_idx))
            .copied()
            .unwrap_or(false)
    }

    pub fn is_in_plan(&self, slot: usize, item_idx: usize) -> bool {
        let raw_b = self.raw_batch_at(slot);
        self.in_plan
            .get(raw_b)
            .and_then(|v| v.get(item_idx))
            .copied()
            .unwrap_or(false)
    }

    /// Items currently active as suggested in an Auto/Verify batch (excludes user-kept and safety exceptions).
    pub fn active_suggested_indices(&self, slot: usize) -> Vec<usize> {
        let spec = self.batch_at(slot);
        spec.items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                (it.role == ItemRole::Recommended && !self.is_user_kept(slot, i)).then_some(i)
            })
            .collect()
    }

    /// Items the user explicitly clicked「保留此项」on in this batch.
    pub fn user_kept_indices(&self, slot: usize) -> Vec<usize> {
        let spec = self.batch_at(slot);
        spec.items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                (it.role == ItemRole::Recommended && self.is_user_kept(slot, i)).then_some(i)
            })
            .collect()
    }

    /// Safety exceptions held aside in this batch (immutable, never adoptable).
    pub fn exception_indices(&self, slot: usize) -> Vec<usize> {
        let spec = self.batch_at(slot);
        spec.items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| (it.role == ItemRole::SafetyException).then_some(i))
            .collect()
    }

    /// Actionable count and MB for the current batch's primary CTA button.
    /// - For Cache / Residue / Installers: active Recommended items not marked UserKept.
    /// - For Duplicates / LargeFolders: items explicitly selected by the user.
    pub fn actionable_in_slot(&self, slot: usize) -> (usize, u32) {
        let spec = self.batch_at(slot);
        let mut count = 0usize;
        let mut mb = 0u32;
        for (i, it) in spec.items.iter().enumerate() {
            let eligible = if spec.requires_explicit_selection() {
                it.role.is_explicit_choice() && self.is_explicit_selected(slot, i)
            } else {
                it.role == ItemRole::Recommended && !self.is_user_kept(slot, i)
            };
            if eligible {
                count += 1;
                mb += it.size_mb;
            }
        }
        (count, mb)
    }

    /// Count & MB currently inside the global pending plan from a specific display slot.
    pub fn plan_in_slot(&self, slot: usize) -> (usize, u32) {
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let mut count = 0usize;
        let mut mb = 0u32;
        for (i, it) in spec.items.iter().enumerate() {
            if self.in_plan[raw_b][i] {
                count += 1;
                mb += it.size_mb;
            }
        }
        (count, mb)
    }

    /// Global pending cleanup plan totals (single source of truth, never double-counted).
    pub fn plan_totals(&self) -> (usize, u32) {
        let mut count = 0usize;
        let mut mb = 0u32;
        for (raw_b, spec) in BATCHES_RAW.iter().enumerate() {
            for (i, it) in spec.items.iter().enumerate() {
                if self.in_plan[raw_b][i] {
                    count += 1;
                    mb += it.size_mb;
                }
            }
        }
        (count, mb)
    }

    /// All currently planned items in display batch order.
    pub fn planned_items(&self) -> Vec<PlannedItemRef> {
        let mut out = Vec::new();
        for &raw_b in &self.batch_order {
            let spec = &BATCHES_RAW[raw_b];
            for (i, item) in spec.items.iter().enumerate() {
                if self.in_plan[raw_b][i] {
                    out.push(PlannedItemRef {
                        raw_batch: raw_b,
                        item_idx: i,
                        batch_name: spec.short_name,
                        item,
                    });
                }
            }
        }
        out
    }

    /// Toggle「保留此项」/「恢复建议」on a Recommended item.
    /// Safety exceptions are strictly rejected. If batch is already Adopted, updates the plan in-place.
    pub fn toggle_item_keep(&mut self, item_idx: usize) -> bool {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let Some(item) = spec.items.get(item_idx) else {
            return false;
        };
        if item.role != ItemRole::Recommended {
            return false;
        }
        let next_kept = !self.user_kept[raw_b][item_idx];
        self.user_kept[raw_b][item_idx] = next_kept;
        self.focused_item[slot] = item_idx;

        if self.batch_decision[slot] == BatchDecision::Adopted {
            self.in_plan[raw_b][item_idx] = !next_kept;
            if self.plan_in_slot(slot).0 == 0 {
                self.batch_decision[slot] = BatchDecision::Kept;
            }
        }
        true
    }

    /// Toggle explicit user selection on a DuplicateCandidate or ManualFolder.
    /// Safety exceptions and protected duplicate originals are strictly rejected.
    pub fn toggle_explicit_select(&mut self, item_idx: usize) -> bool {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let Some(item) = spec.items.get(item_idx) else {
            return false;
        };
        if !item.role.is_explicit_choice() {
            return false;
        }
        let next_sel = !self.explicit_selected[raw_b][item_idx];

        // Enforce duplicate group safety invariant: at least 1 copy in every group MUST remain un-selected.
        if next_sel && let Some(gid) = item.dup_group {
            let remaining_after = spec
                .items
                .iter()
                .enumerate()
                .filter(|&(idx, other)| {
                    other.dup_group == Some(gid)
                        && idx != item_idx
                        && (other.role.is_protected() || !self.explicit_selected[raw_b][idx])
                })
                .count();
            if remaining_after == 0 {
                return false;
            }
        }

        self.explicit_selected[raw_b][item_idx] = next_sel;
        self.focused_item[slot] = item_idx;

        if self.batch_decision[slot] == BatchDecision::Adopted {
            self.in_plan[raw_b][item_idx] = next_sel;
            if self.plan_in_slot(slot).0 == 0 {
                self.batch_decision[slot] = BatchDecision::Pending;
            }
        }
        true
    }

    /// Adopt current batch's eligible items into the global pending cleanup plan (offline only).
    /// Returns `Some((count, mb))` if adopted; `None` if nothing eligible (e.g. explicit batch with 0 selected).
    /// Never includes SafetyException or DuplicateProtected items; never double-counts.
    pub fn adopt_current_batch(&mut self) -> Option<(usize, u32)> {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let (count, mb) = self.actionable_in_slot(slot);
        if count == 0 {
            return None;
        }
        for (i, it) in spec.items.iter().enumerate() {
            let include = if spec.requires_explicit_selection() {
                it.role.is_explicit_choice() && self.explicit_selected[raw_b][i]
            } else {
                it.role == ItemRole::Recommended && !self.user_kept[raw_b][i]
            };
            // Hard safety guardrail: protected items NEVER enter the plan.
            self.in_plan[raw_b][i] = include && !it.role.is_protected();
        }
        self.batch_decision[slot] = BatchDecision::Adopted;
        Some((count, mb))
    }

    /// Keep the entire current batch (removes any planned items from this batch and marks Kept).
    pub fn keep_current_batch(&mut self) -> Option<usize> {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        self.in_plan[raw_b].fill(false);
        self.explicit_selected[raw_b].fill(false);
        self.batch_decision[slot] = BatchDecision::Kept;
        self.advance_to_next_undecided(slot)
    }

    /// Defer the current batch ("稍后再看") without discarding already-adopted plans.
    pub fn defer_current_batch(&mut self) -> Option<usize> {
        let slot = self.current_slot;
        if self.batch_decision[slot] == BatchDecision::Pending {
            self.batch_decision[slot] = BatchDecision::Deferred;
        }
        let next = self
            .next_undecided_slot(slot)
            .unwrap_or((slot + 1) % self.batch_count());
        self.current_slot = next;
        Some(next)
    }

    /// Item indices represented as physical sectors on the AI Batch Dial Ring for `slot`.
    /// For DuplicateCompare, each duplicate group maps to 1 decision sector (the DuplicateCandidate,
    /// paired with its locked original inside the right comparison card).
    pub fn ring_item_indices(&self, slot: usize) -> Vec<usize> {
        let spec = self.batch_at(slot);
        if spec.mode == BatchMode::DuplicateCompare {
            spec.items
                .iter()
                .enumerate()
                .filter_map(|(i, it)| (it.role == ItemRole::DuplicateCandidate).then_some(i))
                .collect()
        } else {
            (0..spec.items.len()).collect()
        }
    }

    pub fn is_ring_item_resolved(&self, slot: usize, item_idx: usize) -> bool {
        let raw_b = self.raw_batch_at(slot);
        self.ring_resolved
            .get(raw_b)
            .and_then(|v| v.get(item_idx))
            .copied()
            .unwrap_or(false)
    }

    pub fn is_ring_item_in_plan(&self, slot: usize, item_idx: usize) -> bool {
        let raw_b = self.raw_batch_at(slot);
        self.in_plan
            .get(raw_b)
            .and_then(|v| v.get(item_idx))
            .copied()
            .unwrap_or(false)
    }

    /// Rotate focus clockwise (+1) or counter-clockwise (-1) among remaining unresolved sectors.
    pub fn step_ring_focus(&mut self, delta: isize) -> Option<usize> {
        let slot = self.current_slot;
        let remaining = self.ring_remaining_indices(slot);
        if remaining.len() <= 1 {
            return None;
        }
        let cur_idx = self.focus_idx();
        let cur_pos = remaining
            .iter()
            .position(|&i| i == cur_idx)
            .unwrap_or(0) as isize;
        let len = remaining.len() as isize;
        let next_pos = (cur_pos + delta).rem_euclid(len) as usize;
        let next_item = remaining[next_pos];
        if next_item != cur_idx {
            self.focused_item[slot] = next_item;
            Some(next_item)
        } else {
            None
        }
    }

    pub fn ring_remaining_indices(&self, slot: usize) -> Vec<usize> {
        self.ring_item_indices(slot)
            .into_iter()
            .filter(|&i| !self.is_ring_item_resolved(slot, i))
            .collect()
    }

    /// Count of remaining eligible (non-protected) recommended items & MB in the current ring batch.
    pub fn ring_remaining_adoptable(&self, slot: usize) -> (usize, u32) {
        let spec = self.batch_at(slot);
        if spec.requires_explicit_selection() {
            return (0, 0);
        }
        let mut count = 0usize;
        let mut mb = 0u32;
        for idx in self.ring_remaining_indices(slot) {
            let it = &spec.items[idx];
            if it.role == ItemRole::Recommended && !self.is_user_kept(slot, idx) {
                count += 1;
                mb += it.size_mb;
            }
        }
        (count, mb)
    }

    /// Find the paired locked original item for a DuplicateCandidate sector.
    pub fn duplicate_original_for(&self, slot: usize, cand_idx: usize) -> Option<&'static BatchItemSpec> {
        let spec = self.batch_at(slot);
        let gid = spec.items.get(cand_idx)?.dup_group?;
        spec.items
            .iter()
            .find(|it| it.dup_group == Some(gid) && it.role == ItemRole::DuplicateProtected)
    }

    /// Consume one sector on the dial ring by adding it to the pending cleanup plan.
    /// Hard safety guardrail: protected items (SafetyException / DuplicateProtected) are rejected.
    /// Returns `Some((size_mb, batch_now_empty))`.
    pub fn decide_ring_item_clean(&mut self, item_idx: usize) -> Option<(u32, bool)> {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let item = spec.items.get(item_idx)?;
        if item.role.is_protected() {
            return None;
        }
        if item.role == ItemRole::Recommended {
            self.user_kept[raw_b][item_idx] = false;
        } else if item.role.is_explicit_choice() {
            self.explicit_selected[raw_b][item_idx] = true;
        }
        self.in_plan[raw_b][item_idx] = true;
        self.ring_resolved[raw_b][item_idx] = true;
        self.undo_stack.push(RingUndoEntry {
            slot,
            raw_batch: raw_b,
            item_idx,
            was_clean: true,
        });

        let remaining = self.ring_remaining_indices(slot);
        if let Some(&next_idx) = remaining.first() {
            self.focused_item[slot] = next_idx;
            Some((item.size_mb, false))
        } else {
            self.batch_decision[slot] = if self.plan_in_slot(slot).0 > 0 {
                BatchDecision::Adopted
            } else {
                BatchDecision::Kept
            };
            Some((item.size_mb, true))
        }
    }

    /// Consume one sector on the dial ring by explicitly keeping it (never enters plan).
    /// Works for all roles including SafetyException (acknowledging safe protection).
    /// Returns `Some(batch_now_empty)`.
    pub fn decide_ring_item_keep(&mut self, item_idx: usize) -> Option<bool> {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let item = spec.items.get(item_idx)?;
        self.in_plan[raw_b][item_idx] = false;
        if item.role == ItemRole::Recommended {
            self.user_kept[raw_b][item_idx] = true;
        } else if item.role.is_explicit_choice() {
            self.explicit_selected[raw_b][item_idx] = false;
        }
        self.ring_resolved[raw_b][item_idx] = true;
        self.undo_stack.push(RingUndoEntry {
            slot,
            raw_batch: raw_b,
            item_idx,
            was_clean: false,
        });

        let remaining = self.ring_remaining_indices(slot);
        if let Some(&next_idx) = remaining.first() {
            self.focused_item[slot] = next_idx;
            Some(false)
        } else {
            self.batch_decision[slot] = if self.plan_in_slot(slot).0 > 0 {
                BatchDecision::Adopted
            } else {
                BatchDecision::Kept
            };
            Some(true)
        }
    }

    /// One-click adopt all remaining eligible Recommended items in the current ring batch
    /// (safety exceptions are auto-resolved as kept and NEVER enter the plan).
    pub fn adopt_remaining_ring_batch(&mut self) -> Option<(usize, u32)> {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        if spec.requires_explicit_selection() {
            return None;
        }
        let remaining = self.ring_remaining_indices(slot);
        if remaining.is_empty() {
            return None;
        }
        let mut added_count = 0usize;
        let mut added_mb = 0u32;
        for idx in remaining {
            let it = &spec.items[idx];
            if it.role == ItemRole::Recommended
                && !self.user_kept[raw_b][idx]
                && !it.role.is_protected()
            {
                if !self.in_plan[raw_b][idx] {
                    added_count += 1;
                    added_mb += it.size_mb;
                }
                self.in_plan[raw_b][idx] = true;
            }
            self.ring_resolved[raw_b][idx] = true;
        }
        self.batch_decision[slot] = if self.plan_in_slot(slot).0 > 0 {
            BatchDecision::Adopted
        } else {
            BatchDecision::Kept
        };
        (added_count > 0).then_some((added_count, added_mb))
    }

    /// One-click keep every remaining unresolved item in the current batch (ideal for quick-skipping
    /// ManualOnly / LargeFolder batches after scanning the full Card Wall in 1 second!).
    pub fn keep_all_remaining_ring_batch(&mut self) -> usize {
        let slot = self.current_slot;
        let raw_b = self.raw_batch_at(slot);
        let remaining = self.ring_remaining_indices(slot);
        let mut kept = 0usize;
        for idx in remaining {
            self.in_plan[raw_b][idx] = false;
            self.user_kept[raw_b][idx] = true;
            self.ring_resolved[raw_b][idx] = true;
            kept += 1;
        }
        if kept > 0 {
            self.batch_decision[slot] = if self.plan_in_slot(slot).0 > 0 {
                BatchDecision::Adopted
            } else {
                BatchDecision::Kept
            };
        }
        kept
    }

    /// Restore a single resolved (kept or cleaned) card right back onto the Card Wall & Radar Dial!
    pub fn restore_ring_item(&mut self, slot: usize, item_idx: usize) {
        if slot >= self.batch_count() {
            return;
        }
        let raw_b = self.raw_batch_at(slot);
        if item_idx >= BATCHES_RAW[raw_b].items.len() {
            return;
        }
        self.ring_resolved[raw_b][item_idx] = false;
        self.in_plan[raw_b][item_idx] = false;
        self.user_kept[raw_b][item_idx] = false;
        self.explicit_selected[raw_b][item_idx] = false;
        self.batch_decision[slot] = BatchDecision::Pending;
        self.focused_item[slot] = item_idx;
    }

    /// Live AI On-Stage Guarding: automatically spots & safely parks unresolved SafetyException items
    /// into the protected chamber (strictly out of `in_plan`) so the user watches AI actively protect
    /// personal data live instead of making the user dismiss it manually.
    pub fn auto_protect_batch_exceptions(&mut self, slot: usize) -> Vec<(usize, &'static str)> {
        if slot >= self.batch_count() {
            return Vec::new();
        }
        let raw_b = self.raw_batch_at(slot);
        let spec = &BATCHES_RAW[raw_b];
        let mut parked = Vec::new();
        for (idx, item) in spec.items.iter().enumerate() {
            if item.role == ItemRole::SafetyException && !self.ring_resolved[raw_b][idx] {
                self.in_plan[raw_b][idx] = false;
                self.ring_resolved[raw_b][idx] = true;
                parked.push((idx, item.name));
            }
        }
        if !parked.is_empty() {
            let remaining = self.ring_remaining_indices(slot);
            if !remaining.contains(&self.focused_item[slot]) {
                if let Some(&first) = remaining.first() {
                    self.focused_item[slot] = first;
                }
            }
        }
        parked
    }

    /// Time-Rewind Undo (Z / Ctrl+Z): restores the most recently decided ring sector back
    /// into its recessed chamber and focuses it so the UI can play a reverse-fly-in animation!
    pub fn undo_last_ring_action(&mut self) -> Option<RingUndoEntry> {
        let entry = self.undo_stack.pop()?;
        let raw_b = entry.raw_batch;
        let idx = entry.item_idx;
        self.ring_resolved[raw_b][idx] = false;
        self.in_plan[raw_b][idx] = false;
        self.user_kept[raw_b][idx] = false;
        self.explicit_selected[raw_b][idx] = false;
        self.batch_decision[entry.slot] = BatchDecision::Pending;
        self.current_slot = entry.slot;
        self.focused_item[entry.slot] = idx;
        Some(entry)
    }

    /// Refill a batch's ring so the user can re-review every item from scratch.
    pub fn reset_ring_batch(&mut self, slot: usize) {
        if slot >= self.batch_count() {
            return;
        }
        let raw_b = self.raw_batch_at(slot);
        self.ring_resolved[raw_b].fill(false);
        self.in_plan[raw_b].fill(false);
        self.user_kept[raw_b].fill(false);
        self.explicit_selected[raw_b].fill(false);
        self.batch_decision[slot] = BatchDecision::Pending;
        if let Some(&first) = self.ring_item_indices(slot).first() {
            self.focused_item[slot] = first;
        }
    }

    /// Undo an Adopted/Kept decision on a batch, returning it to Pending and clearing its plan membership.
    pub fn undo_batch_decision(&mut self, slot: usize) {
        if slot >= self.batch_count() {
            return;
        }
        let raw_b = self.raw_batch_at(slot);
        self.in_plan[raw_b].fill(false);
        self.ring_resolved[raw_b].fill(false);
        self.batch_decision[slot] = BatchDecision::Pending;
        if let Some(&first) = self.ring_item_indices(slot).first() {
            self.focused_item[slot] = first;
        }
    }

    /// Remove a single item directly from the unified Plan Review modal.
    pub fn remove_planned_item(&mut self, raw_b: usize, item_idx: usize) {
        if raw_b >= BATCHES_RAW.len() || item_idx >= BATCHES_RAW[raw_b].items.len() {
            return;
        }
        self.in_plan[raw_b][item_idx] = false;
        self.ring_resolved[raw_b][item_idx] = false;
        let item = &BATCHES_RAW[raw_b].items[item_idx];
        if item.role == ItemRole::Recommended {
            self.user_kept[raw_b][item_idx] = true;
        } else if item.role.is_explicit_choice() {
            self.explicit_selected[raw_b][item_idx] = false;
        }
        if let Some(slot) = self.batch_order.iter().position(|&b| b == raw_b)
            && self.plan_in_slot(slot).0 == 0
            && self.batch_decision[slot] == BatchDecision::Adopted
        {
            self.batch_decision[slot] = if BATCHES_RAW[raw_b].requires_explicit_selection() {
                BatchDecision::Pending
            } else {
                BatchDecision::Kept
            };
        }
    }

    pub fn select_slot(&mut self, slot: usize) {
        if slot < self.batch_count() {
            self.current_slot = slot;
            self.modal = ModalView::None;
        }
    }

    /// Find the next Pending slot (preferred), or next Deferred slot. Returns None when all batches are Adopted/Kept.
    pub fn next_undecided_slot(&self, after_slot: usize) -> Option<usize> {
        let n = self.batch_count();
        for offset in 1..=n {
            let idx = (after_slot + offset) % n;
            if self.batch_decision[idx] == BatchDecision::Pending {
                return Some(idx);
            }
        }
        for offset in 1..=n {
            let idx = (after_slot + offset) % n;
            if self.batch_decision[idx] == BatchDecision::Deferred {
                return Some(idx);
            }
        }
        None
    }

    pub fn advance_to_next_undecided(&mut self, after_slot: usize) -> Option<usize> {
        let next = self.next_undecided_slot(after_slot)?;
        self.current_slot = next;
        Some(next)
    }

    pub fn open_plan_review(&mut self) {
        self.modal = ModalView::PlanReview;
    }

    pub fn start_simulated_clean(&mut self) -> bool {
        let (count, _) = self.plan_totals();
        if count == 0 {
            return false;
        }
        self.modal = ModalView::Cleaning;
        self.clean_started = Some(Instant::now());
        true
    }

    /// Launch the Grand Finale centered Master Release Ring ceremony directly on the main stage!
    pub fn start_master_release(&mut self) -> bool {
        let items = self.planned_items();
        if items.is_empty() {
            return false;
        }
        self.master_release_sizes = items.iter().map(|p| p.item.size_mb).collect();
        self.master_release_count = items.len();
        self.master_release_total_mb = items.iter().map(|p| p.item.size_mb).sum();
        self.master_release_done = false;
        self.modal = ModalView::None;
        self.tab = TopTab::Overview;
        self.stage = OverviewStage::MasterRelease;
        self.clean_started = Some(Instant::now());
        true
    }

    pub fn master_release_progress(&self) -> f32 {
        if self.master_release_done {
            return 1.0;
        }
        self.clean_started
            .map(|t| (t.elapsed().as_secs_f32() / 2.15).clamp(0., 1.))
            .unwrap_or(0.)
    }

    pub fn finish_master_release(&mut self) {
        if self.stage != OverviewStage::MasterRelease || self.master_release_done {
            return;
        }
        let items = self.planned_items();
        let names: Vec<&'static str> = items.iter().map(|p| p.item.name).collect();
        let total_mb: u32 = items.iter().map(|p| p.item.size_mb).sum();
        self.last_cleaned_count = names.len().max(self.master_release_count);
        self.last_cleaned_mb = total_mb.max(self.master_release_total_mb);
        if !names.is_empty() {
            for (slot, &raw_b) in self.batch_order.iter().enumerate() {
                if self.in_plan[raw_b].iter().any(|&v| v) {
                    self.batch_decision[slot] = BatchDecision::Executed;
                }
            }
            self.history.push(HistoryEntry {
                summary: format!("中央能量环模拟释放 · {} 项", names.len()),
                item_names: names,
                total_mb,
                action_label: "模拟清理完成",
            });
            for row in &mut self.in_plan {
                row.fill(false);
            }
            for row in &mut self.explicit_selected {
                row.fill(false);
            }
            self.undo_stack.clear();
        }
        self.clean_started = None;
        self.master_release_done = true;
    }

    pub fn exit_master_release(&mut self) {
        self.stage = OverviewStage::AiBatches;
        self.master_release_done = false;
    }

    pub fn clean_progress(&self) -> f32 {
        self.clean_started
            .map(|t| (t.elapsed().as_secs_f32() / 1.05).clamp(0., 1.))
            .unwrap_or(0.)
    }

    pub fn finish_simulated_clean(&mut self) {
        if self.modal != ModalView::Cleaning {
            return;
        }
        let items = self.planned_items();
        let names: Vec<&'static str> = items.iter().map(|p| p.item.name).collect();
        let total_mb: u32 = items.iter().map(|p| p.item.size_mb).sum();
        self.last_cleaned_count = names.len();
        self.last_cleaned_mb = total_mb;
        if !names.is_empty() {
            for (slot, &raw_b) in self.batch_order.iter().enumerate() {
                if self.in_plan[raw_b].iter().any(|&v| v) {
                    self.batch_decision[slot] = BatchDecision::Executed;
                }
            }
            self.history.push(HistoryEntry {
                summary: format!("统一模拟清理 · {} 项", names.len()),
                item_names: names,
                total_mb,
                action_label: "模拟清理完成",
            });
            for row in &mut self.in_plan {
                row.fill(false);
            }
            for row in &mut self.explicit_selected {
                row.fill(false);
            }
        }
        self.clean_started = None;
        self.modal = ModalView::CleanDone;
    }

    pub fn format_mb(mb: u32) -> String {
        if mb == 0 {
            "0 B".into()
        } else if mb >= 1000 {
            format!("{:.1} GB", mb as f32 / 1000.)
        } else {
            format!("{mb} MB")
        }
    }

    /// Check if a list entry path corresponds to an item currently in the pending AI plan.
    pub fn is_list_entry_in_plan(&self, entry: &ListEntrySpec) -> bool {
        for (raw_b, spec) in BATCHES_RAW.iter().enumerate() {
            for (i, item) in spec.items.iter().enumerate() {
                if self.in_plan[raw_b][i]
                    && (entry.path.eq_ignore_ascii_case(item.dir)
                        || entry.name.eq_ignore_ascii_case(item.name))
                {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_order_is_computed_from_risk_confidence_and_gain() {
        let order = ordered_batch_indices();
        let ids: Vec<&str> = order.iter().map(|&i| BATCHES_RAW[i].id).collect();
        assert_eq!(
            ids,
            vec![
                "caches",
                "residue",
                "installers",
                "duplicates",
                "large_folders"
            ],
            "batches must be ordered strictly by risk -> confidence -> explicit -> gain"
        );
        // Verify Low-risk / High-confidence caches come before residue because of higher gain.
        let cache = &BATCHES_RAW[order[0]];
        let residue = &BATCHES_RAW[order[1]];
        assert_eq!(cache.risk_tier, RiskTier::Low);
        assert_eq!(residue.risk_tier, RiskTier::Low);
        assert!(cache.initial_adoptable_mb() > residue.initial_adoptable_mb());
    }

    #[test]
    fn global_plan_and_list_start_empty_with_zero_preselection() {
        let mut state = DemoState::default();
        assert_eq!(state.tab, TopTab::Overview);
        assert_eq!(state.stage, OverviewStage::MftRing);
        assert_eq!(state.plan_totals(), (0, 0));
        assert!(state.planned_items().is_empty());
        assert!(state.list_checked.iter().all(|&c| !c));
        for row in &state.explicit_selected {
            assert!(row.iter().all(|&v| !v));
        }
        assert!(!state.start_simulated_clean());
    }

    #[test]
    fn safety_exceptions_and_protected_duplicates_can_never_enter_plan() {
        let mut state = DemoState::new(OverviewStage::AiBatches);
        for slot in 0..state.batch_count() {
            state.select_slot(slot);
            let spec = state.batch();
            for (i, item) in spec.items.iter().enumerate() {
                if item.role.is_protected() {
                    assert!(!state.toggle_item_keep(i));
                    assert!(!state.toggle_explicit_select(i));
                }
            }
            let _ = state.adopt_current_batch();
            for (i, item) in spec.items.iter().enumerate() {
                if item.role.is_protected() {
                    assert!(
                        !state.is_in_plan(slot, i),
                        "protected item {} in batch {} must NEVER enter plan",
                        item.name,
                        spec.id
                    );
                }
            }
        }
    }

    #[test]
    fn individual_keep_and_restore_updates_capacity_and_reorders_cleanly() {
        let mut state = DemoState::new(OverviewStage::AiBatches);
        assert_eq!(state.batch().id, "caches");
        let (init_count, init_mb) = state.actionable_in_slot(0);
        assert_eq!(init_count, 4);
        assert_eq!(init_mb, 1820 + 1240 + 980 + 740);

        // Keep item 2 (pnpm 980 MB)
        assert!(state.toggle_item_keep(2));
        assert_eq!(state.actionable_in_slot(0), (3, init_mb - 980));
        assert_eq!(state.active_suggested_indices(0), vec![0, 1, 3]);
        assert_eq!(state.user_kept_indices(0), vec![2]);
        assert_eq!(state.exception_indices(0), vec![4]);

        // Adopt batch 0 -> only the 3 active suggested items enter the plan!
        let adopted = state.adopt_current_batch();
        assert_eq!(adopted, Some((3, init_mb - 980)));
        assert_eq!(state.plan_totals(), (3, init_mb - 980));
        assert!(!state.is_in_plan(0, 2));
        assert!(!state.is_in_plan(0, 4));

        // Restore item 2 while batch is already adopted -> plan updates in-place without double-counting
        assert!(state.toggle_item_keep(2));
        assert_eq!(state.plan_totals(), (4, init_mb));
        // Re-adopting same batch must NOT double-count
        assert_eq!(state.adopt_current_batch(), Some((4, init_mb)));
        assert_eq!(state.plan_totals(), (4, init_mb));
    }

    #[test]
    fn explicit_batches_block_blind_adoption_and_preserve_duplicate_original() {
        let mut state = DemoState::new(OverviewStage::AiBatches);

        // Slot 3: Duplicates
        state.select_slot(3);
        assert_eq!(state.batch().id, "duplicates");
        assert_eq!(state.actionable_in_slot(3), (0, 0));
        assert_eq!(state.adopt_current_batch(), None);

        // Protected original (index 0) cannot be selected
        assert!(!state.toggle_explicit_select(0));
        // Candidate copy (index 1, 826 MB) can be explicitly selected
        assert!(state.toggle_explicit_select(1));
        assert_eq!(state.actionable_in_slot(3), (1, 826));
        assert_eq!(state.adopt_current_batch(), Some((1, 826)));
        assert!(!state.is_in_plan(3, 0));
        assert!(state.is_in_plan(3, 1));

        // Slot 4: Large Folders
        state.select_slot(4);
        assert_eq!(state.batch().id, "large_folders");
        assert_eq!(state.actionable_in_slot(4), (0, 0));
        assert_eq!(state.adopt_current_batch(), None);
        assert!(state.toggle_explicit_select(3)); // Data_Dump_0918 (1460 MB)
        assert_eq!(state.adopt_current_batch(), Some((1, 1460)));
        assert_eq!(state.plan_totals(), (2, 826 + 1460));
    }

    #[test]
    fn navigation_and_tab_switches_preserve_plan_without_double_counting() {
        let mut state = DemoState::new(OverviewStage::AiBatches);
        state.adopt_current_batch(); // Cache: 4780 MB
        let after_cache = state.plan_totals();
        assert_eq!(after_cache, (4, 4780));

        // Jump to List View and back, jump to slot 4, jump back to slot 0
        state.tab = TopTab::ListView;
        state.list_checked[0] = true;
        state.tab = TopTab::Overview;
        state.select_slot(4);
        state.select_slot(0);
        assert_eq!(state.plan_totals(), after_cache);
        assert!(state.list_checked[0]);

        // Undo slot 0 returns plan to 0
        state.undo_batch_decision(0);
        assert_eq!(state.plan_totals(), (0, 0));
        assert_eq!(state.batch_decision[0], BatchDecision::Pending);
    }

    #[test]
    fn unified_plan_review_removal_and_simulated_clean_work_safely() {
        let mut state = DemoState::new(OverviewStage::AiBatches);
        state.adopt_current_batch(); // 4 items, 4780 MB
        let raw_cache = state.raw_batch_at(0);
        state.remove_planned_item(raw_cache, 3); // remove VS Code 740 MB
        assert_eq!(state.plan_totals(), (3, 4780 - 740));

        state.open_plan_review();
        assert_eq!(state.modal, ModalView::PlanReview);
        assert!(state.start_simulated_clean());
        assert_eq!(state.modal, ModalView::Cleaning);
        state.finish_simulated_clean();
        assert_eq!(state.modal, ModalView::CleanDone);
        assert_eq!(state.last_cleaned_count, 3);
        assert_eq!(state.last_cleaned_mb, 4780 - 740);
        assert_eq!(state.plan_totals(), (0, 0));
        assert_eq!(state.history.len(), 1);
    }

    #[test]
    fn no_absolute_safety_or_100_percent_delete_claims() {
        let forbidden = [
            "100% 安全",
            "100%安全",
            "绝对安全",
            "必删",
            "放心删除",
            "100% 可删",
            "完全安全",
            "无任何风险",
        ];
        for batch in &BATCHES_RAW {
            for text in [batch.headline, batch.basis, batch.safety_note] {
                for bad in forbidden {
                    assert!(
                        !text.contains(bad),
                        "forbidden absolute promise `{bad}` found in batch {}: {text}",
                        batch.id
                    );
                }
            }
            for item in batch.items {
                for text in [
                    item.name,
                    item.subtitle,
                    item.badge,
                    item.reason,
                    item.evidence_detail,
                ] {
                    for bad in forbidden {
                        assert!(
                            !text.contains(bad),
                            "forbidden absolute promise `{bad}` found in item {}: {text}",
                            item.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn large_files_category_is_preserved_in_list_view() {
        let state = DemoState::default();
        assert!(ListCategory::ALL.contains(&ListCategory::LargeFiles));
        assert!(state.category_count(ListCategory::LargeFiles) >= 6);
        assert_eq!(state.category_count(ListCategory::All), LIST_ENTRIES.len());
    }

    #[test]
    fn ring_per_item_consumption_empties_sectors_and_protects_exceptions() {
        let mut state = DemoState::new(OverviewStage::AiBatches);
        assert_eq!(state.ring_item_indices(0).len(), 5);
        assert_eq!(state.ring_remaining_indices(0).len(), 5);

        // Consume item 0 (Windows Update 1820 MB) as Clean -> ring shrinks to 4
        assert_eq!(state.decide_ring_item_clean(0), Some((1820, false)));
        assert_eq!(state.ring_remaining_indices(0), vec![1, 2, 3, 4]);
        assert_eq!(state.plan_totals(), (1, 1820));
        assert_eq!(state.focus_idx(), 1);

        // Consume item 1 (Chrome 1240 MB) as Keep -> ring shrinks to 3, plan stays 1820 MB
        assert_eq!(state.decide_ring_item_keep(1), Some(false));
        assert_eq!(state.ring_remaining_indices(0), vec![2, 3, 4]);
        assert_eq!(state.plan_totals(), (1, 1820));
        assert!(state.is_ring_item_in_plan(0, 0));
        assert!(!state.is_ring_item_in_plan(0, 1));

        // Watch-crown scroll wheel steps cleanly through remaining sectors
        assert_eq!(state.step_ring_focus(1), Some(3));
        assert_eq!(state.step_ring_focus(-1), Some(2));

        // Time-Rewind Undo (Z) restores the previous item (item 1) back into the ring
        let undone = state.undo_last_ring_action().expect("undo entry exists");
        assert_eq!(undone.item_idx, 1);
        assert!(!undone.was_clean);
        assert_eq!(state.ring_remaining_indices(0), vec![1, 2, 3, 4]);
        assert_eq!(state.focus_idx(), 1);
        // Re-keep item 1 so subsequent assertions keep exact totals
        assert_eq!(state.decide_ring_item_keep(1), Some(false));

        // Protected exception item 4 (Chrome profile) MUST reject clean, accept keep!
        assert_eq!(state.decide_ring_item_clean(4), None);
        assert!(!state.is_in_plan(0, 4));
        assert_eq!(state.decide_ring_item_keep(4), Some(false));
        assert!(!state.is_in_plan(0, 4));

        // Adopt remaining eligible items (items 2 & 3 -> 980 + 740 = 1720 MB) -> empties ring completely!
        assert_eq!(state.adopt_remaining_ring_batch(), Some((2, 1720)));
        assert!(state.ring_remaining_indices(0).is_empty());
        assert_eq!(state.batch_decision[0], BatchDecision::Adopted);
        assert_eq!(state.plan_totals(), (3, 1820 + 1720));

        // Resetting ring refills all 5 sectors and clears slot 0 plan
        state.reset_ring_batch(0);
        assert_eq!(state.ring_remaining_indices(0).len(), 5);
        assert_eq!(state.plan_totals(), (0, 0));

        // Live AI Guard auto-protects SafetyException without ever adding it to plan
        let parked = state.auto_protect_batch_exceptions(0);
        assert_eq!(parked.len(), 1);
        assert_eq!(parked[0].0, 4);
        assert!(state.is_ring_item_resolved(0, 4));
        assert!(!state.is_in_plan(0, 4));
        assert_eq!(state.ring_remaining_indices(0).len(), 4);
    }
}
