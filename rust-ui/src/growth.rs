//! 最近增长的状态核心：两次真实整盘扫描之间的文件夹逻辑体积对照。
//!
//! 只保存「盘根页直属行 + 本轮深层汇总行」的紧凑快照（路径+大小），
//! 不新增第二次扫盘、不保存逐文件历史、不上传路径。基线只由实测口径
//! （MFT / 目录扫描，含 USN 增量）的完整扫描推进；缓存/快照/投影/
//! 截断/不完整扫描都不会覆盖基线或伪造对照。路径在本机配置目录
//! `growth-baseline.json` 内原子保存（临时文件 + rename），损坏只
//! 降级为空状态。
use dashao_huo::tr;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::UNIX_EPOCH,
};

/// 进入报告的单行变化下限。更小的抖动只推进基线、不展示，避免噪声。
const DISPLAY_MIN: u64 = 1024 * 1024;
/// 每 scope 基线行数上限（超限保留最大的，宁可不全也不要膨胀文件）。
const MAX_BASELINE_ROWS: usize = 8192;
/// 同时保留的 scope 数（盘 × 口径 × 特权组合）。
const MAX_SCOPES: usize = 8;
/// 报告截断上限（按增量绝对值排序后保留）。
const MAX_GROWTH_ROWS: usize = 200;
const MAX_SHRUNK_ROWS: usize = 100;
const MAX_NOT_SEEN_ROWS: usize = 50;
const MAX_FIRST_SEEN_ROWS: usize = 50;
const MAX_MOVED_ROWS: usize = 50;
/// 单个路径字符串上限与存储文件上限。
const MAX_PATH_CHARS: usize = 1024;
const MAX_FILE_BYTES: u64 = 3 * 1024 * 1024;

static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// 可持久区分的卷身份：卷序列号 + 卷 GUID。两者任一不可用时返回 None，
/// 核心会安全退化（只建基线、不跨次比较），绝不拿同盘符当成同一卷。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VolumeId {
    pub serial: u32,
    pub guid: String,
}

impl VolumeId {
    pub fn new(serial: u32, guid: impl Into<String>) -> Self {
        Self {
            serial,
            guid: guid.into().to_ascii_lowercase(),
        }
    }
}

/// 查询磁盘根所属卷身份。只接受本地盘符的固定/可移动卷，网络盘、光盘、
/// 映射不出 GUID 的路径以及非 Windows 环境返回 None（安全退化）；不遍历目录。
#[cfg(windows)]
pub fn probe_volume_id(root: &Path) -> Option<VolumeId> {
    use std::{
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        ptr::null_mut,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        GetDriveTypeW, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, VOLUME_NAME_GUID,
    };
    let text = root.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let letter = u16::from(bytes[0].to_ascii_uppercase());
    let drive_root = [letter, u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: drive_root is a null-terminated UTF-16 drive root.
    let kind = unsafe { GetDriveTypeW(drive_root.as_ptr()) };
    // 2 = DRIVE_REMOVABLE, 3 = DRIVE_FIXED. Never touch network drives (4).
    if !matches!(kind, 2 | 3) {
        return None;
    }
    let root_path = PathBuf::from(format!("{}:\\", char::from(bytes[0].to_ascii_uppercase())));
    let dir = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&root_path)
        .ok()?;
    let mut serial = 0u32;
    let mut name = [0u16; 64];
    // SAFETY: both queries share the live handle; output buffers are valid for
    // the advertised lengths and optional outputs are null.
    let len = unsafe {
        if GetVolumeInformationByHandleW(
            dir.as_raw_handle(),
            null_mut(),
            0,
            &mut serial,
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        ) == 0
        {
            return None;
        }
        GetFinalPathNameByHandleW(
            dir.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            VOLUME_NAME_GUID,
        )
    };
    let text = String::from_utf16(name.get(..len as usize)?).ok()?;
    let guid = text.strip_prefix(r"\\?\Volume{")?.strip_suffix(r"}\")?;
    if guid.len() != 36 {
        return None;
    }
    Some(VolumeId::new(serial, guid))
}

#[cfg(not(windows))]
pub fn probe_volume_id(_root: &Path) -> Option<VolumeId> {
    None
}

/// 一次捕获的覆盖证据。`record_scan` 兼容旧调用（无卷标识/无覆盖证明，按
/// 安全退化处理）；新接线走 `record_scan_with_evidence` 填入真实覆盖事实。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScanEvidence {
    /// 卷身份；None 表示不可区分，不能拿旧基线继续对照。
    pub volume: Option<VolumeId>,
    /// 本轮跳过的项数（无权限/链接/读取失败等）。
    pub skipped: u64,
    /// 扫描阶段回退原因（如 MFT 回退目录、索引超预算）。
    pub fallback: bool,
    /// 索引/快照缓存持久化失败。
    pub cache_error: bool,
    /// 页面被判为应用内部，本次没有收集深层发现行。
    pub inside_application: bool,
    /// 深层汇总行是否完整。页面摘要来自有界发现列表，接线固定 false。
    pub deep_complete: bool,
}

impl ScanEvidence {
    /// 实测口径、未截断且无跳过/回退/缓存错误时，直属覆盖才算完整。
    pub fn coverage(&self, truncated: bool) -> Coverage {
        let clean = !truncated && self.skipped == 0 && !self.fallback && !self.cache_error;
        Coverage {
            direct_complete: clean,
            deep_complete: clean && self.deep_complete && !self.inside_application,
        }
    }
}

/// 一次基线的覆盖能力：直属行与深层行分别标记，避免把「上轮没记到」
/// 当成「本轮新出现」，同时不影响两边都已记录且完整目录的对照。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Coverage {
    pub direct_complete: bool,
    pub deep_complete: bool,
}

/// 统计口径。目录扫描与 USN 增量共用 directory：增量只是目录测量的
/// 加速路径，逻辑字节口径一致；缓存快照/投影页根本不进捕获（见调用方）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrowthCaliber {
    Mft,
    Directory,
}

impl GrowthCaliber {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mft => "mft",
            Self::Directory => "directory",
        }
    }
    fn parse(text: &str) -> Option<Self> {
        match text {
            "mft" => Some(Self::Mft),
            "directory" => Some(Self::Directory),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mft => tr!("NTFS 快速扫描"),
            Self::Directory => tr!("目录扫描"),
        }
    }
}

/// 捕获输入里的一行（调用方从已完成扫描的页面行投影而来）。
#[derive(Debug, Clone)]
pub struct GrowthRowInput {
    pub path: PathBuf,
    pub size: u64,
    pub complete: bool,
    pub is_dir: bool,
}

/// 一次扫描捕获的全部事实。调用方（ui/growth.rs）负责组装，
/// 本类型只表达事实、不做 IO 判断之外的选择。
#[derive(Debug, Clone)]
pub struct GrowthScan {
    pub root: PathBuf,
    pub caliber: GrowthCaliber,
    pub admin: bool,
    /// 扫描完成时刻（unix 秒）。0 表示不可用，只会降级存放、不展示。
    pub at: u64,
    /// stats.source 是否为实测口径（Directory/Mft/Incremental）。
    pub measured: bool,
    /// 本页是否来自 resident index 投影（直属列表+旧汇总，非本轮实测）。
    pub projected: bool,
    /// 本轮是否截断（索引/汇总不完整）。
    pub truncated: bool,
    pub rows: Vec<GrowthRowInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureOutcome {
    /// 首次（或新口径/新盘）：只建立基线，不产生任何「新增」。
    BaselineEstablished,
    /// 与旧基线完成对照并前移基线。
    ReportProduced,
    /// 与当前基线指纹相同（重复浏览/缓存回放），什么都不动。
    Duplicate,
    /// 非实测口径（缓存/快照），忽略。
    NotMeasured,
    /// 投影页，忽略。
    Projected,
    /// 截断扫描：只记录未完整时刻，基线与旧报告原样保留。
    TruncatedKept,
    /// 没有任何完整目录行：拒绝，绝不用空集清空基线。
    EmptyRejected,
    /// 扫描完成时刻早于/等于较新基线且内容不同：拒绝，不能倒退基线。
    StaleRejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Grown,
    Shrunk,
    New,
    FirstSeen,
    Moved,
    NotSeen,
}

impl ChangeKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Grown => "grown",
            Self::Shrunk => "shrunk",
            Self::New => "new",
            Self::FirstSeen => "first_seen",
            Self::Moved => "moved",
            Self::NotSeen => "not_seen",
        }
    }
    fn parse(text: &str) -> Option<Self> {
        match text {
            "grown" => Some(Self::Grown),
            "shrunk" => Some(Self::Shrunk),
            "new" => Some(Self::New),
            "first_seen" => Some(Self::FirstSeen),
            "moved" => Some(Self::Moved),
            "not_seen" => Some(Self::NotSeen),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Grown => tr!("变大"),
            Self::Shrunk => tr!("变小"),
            Self::New => tr!("基线未见（新增或改名/移入）"),
            Self::FirstSeen => tr!("首次观察（上次未记录）"),
            Self::Moved => tr!("疑似改名或移动"),
            Self::NotSeen => tr!("本次未见"),
        }
    }
}

/// 报告中的一行变化。`delta` 为带符号差（新增 = 当前大小，未见 = -旧大小，
/// 首次观察/疑似移动不参与合计故为 0）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    pub path: String,
    pub kind: ChangeKind,
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub delta: i64,
    /// 疑似改名/移动时记录原路径（旧基线中大小一致但本次未见的行）。
    pub renamed_from: Option<String>,
}

/// 一次对照的紧凑结果。`growth`/`shrunk` 已父子去重且按增量绝对值降序；
/// `not_seen` 不可断言删除，不计入任何合计。`first_seen` 与 `moved` 同样
/// 不计入合计。`growth_total`/`shrink_total` 始终等于各自展示行之和。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrowthReport {
    pub from_at: u64,
    pub to_at: u64,
    pub growth: Vec<ChangeRow>,
    pub shrunk: Vec<ChangeRow>,
    pub not_seen: Vec<String>,
    /// 证据不足证明为新增的当前行（上次未记录/基线截断/深层未纳入）。
    pub first_seen: Vec<ChangeRow>,
    /// 大小一致但路径变化的疑似改名/移动行。
    pub moved: Vec<ChangeRow>,
    /// 仅加总互不重叠的展示行（祖先/后代不同时出现）。
    pub growth_total: u64,
    pub shrink_total: u64,
    pub baseline_truncated: bool,
    pub baseline_incomplete: bool,
    pub baseline_deep_incomplete: bool,
    pub current_truncated: bool,
    pub current_incomplete: bool,
    pub growth_truncated: bool,
    pub shrunk_truncated: bool,
}

/// UI 排序偏好（会话内有效，不持久化）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GrowthSort {
    #[default]
    Delta,
    Size,
    Name,
}

#[derive(Debug, Clone)]
struct StoredRow {
    display: String,
    size: u64,
}

/// 一个（盘根 × 口径 × 特权）scope 的基线与最近一次报告。
#[derive(Debug, Clone)]
pub struct ScopeRecord {
    /// 展示用盘根，如 `C:\`。
    pub root: String,
    pub caliber: GrowthCaliber,
    pub admin: bool,
    /// 建立该基线时的卷身份；旧格式/不可用时为 None（安全退化，不跨次比较）。
    pub volume: Option<VolumeId>,
    pub baseline_at: u64,
    pub baseline_truncated: bool,
    /// 该基线对直属文件夹的覆盖是否完整（未跳过/回退/缓存失败/截断）。
    pub baseline_direct_complete: bool,
    /// 该基线对深层汇总行的覆盖是否完整（页面摘要默认 false）。
    pub baseline_deep_complete: bool,
    /// 最近一次未完整（截断）扫描时刻；只作提示，不参与对照。
    pub partial_at: Option<u64>,
    pub report: Option<GrowthReport>,
    baseline: BTreeMap<String, StoredRow>,
    /// 已排序 (key,size) 的指纹；用于同轮重复捕获去重。
    fingerprint: u64,
}

impl ScopeRecord {
    pub fn baseline_count(&self) -> usize {
        self.baseline.len()
    }
    fn scope_key(root: &str, caliber: GrowthCaliber, admin: bool) -> String {
        format!("{}|{}|{}", root, caliber.as_str(), u8::from(admin))
    }
}

/// 路径归一化键：去掉 `\\?\` 前缀、统一斜杠、去尾分隔符（盘根保留）、小写。
/// Windows 路径大小写不敏感，故一切恒等比较都走本键。
fn normalize_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let unified = raw.replace('/', "\\");
    let trimmed = unified.trim_end_matches('\\');
    let trimmed = if trimmed.len() == 2 && unified.len() > 2 {
        // `C:\` 去尾后剩 `C:`，补回根分隔符以免与相对名混淆。
        unified.as_str()
    } else {
        trimmed
    };
    trimmed.to_lowercase()
}

/// 展示用字符串：保留原大小写与分隔符，只去掉 `\\?\` 前缀。
fn display_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).replace('/', "\\")
}

/// scope 的展示盘根：`C:\` 一类末尾带分隔符；非盘根则去尾分隔符。
fn display_root(root: &Path) -> String {
    let text = display_string(root);
    let trimmed = text.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        text
    } else {
        trimmed.to_owned()
    }
}

fn is_ancestor_key(ancestor: &str, key: &str) -> bool {
    key.len() > ancestor.len()
        && key.starts_with(ancestor)
        && key.as_bytes()[ancestor.len()] == b'\\'
}

/// 该键是否是盘根的直接子目录（相对盘根只有一段路径）。
fn is_direct_child_key(root_key: &str, key: &str) -> bool {
    let Some(rest) = key.strip_prefix(root_key) else {
        return false;
    };
    let rest = rest.trim_start_matches('\\');
    !rest.is_empty() && !rest.contains('\\')
}

/// 同一盘根下先按路径深度（浅→深）再按字典序排序，用于外层优先去重。
fn sort_outer_first(rows: &mut [(String, String, u64)]) {
    rows.sort_by(|a, b| {
        let depth = |s: &str| s.bytes().filter(|b| *b == b'\\').count();
        depth(&a.0).cmp(&depth(&b.0)).then_with(|| a.0.cmp(&b.0))
    });
}

/// FNV-1a(64)：只用于去重指纹，不做安全用途。
fn fingerprint(
    root_key: &str,
    caliber: GrowthCaliber,
    admin: bool,
    rows: &BTreeMap<String, StoredRow>,
) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(root_key.as_bytes());
    feed(caliber.as_str().as_bytes());
    feed(&[u8::from(admin)]);
    for (key, row) in rows {
        feed(key.as_bytes());
        feed(&row.size.to_le_bytes());
    }
    hash
}

/// 从本轮输入行建紧凑基线表：只收完整目录；同路径重复出现取较大值
/// （直属行与汇总行同路径同值时结果一致）。超上限保留最大的并标记截断。
fn build_baseline(rows: &[GrowthRowInput]) -> (BTreeMap<String, StoredRow>, bool) {
    let mut map: BTreeMap<String, StoredRow> = BTreeMap::new();
    for row in rows {
        if !row.is_dir || !row.complete || row.path.as_os_str().is_empty() {
            continue;
        }
        let display = display_string(&row.path);
        if display.chars().count() > MAX_PATH_CHARS {
            continue;
        }
        let key = normalize_key(&row.path);
        map.entry(key)
            .and_modify(|old| {
                if row.size > old.size {
                    old.size = row.size;
                }
            })
            .or_insert(StoredRow {
                display,
                size: row.size,
            });
    }
    if map.len() <= MAX_BASELINE_ROWS {
        return (map, false);
    }
    let mut kept: Vec<(String, StoredRow)> = map.into_iter().collect();
    kept.sort_by(|a, b| b.1.size.cmp(&a.1.size).then_with(|| a.0.cmp(&b.0)));
    kept.truncate(MAX_BASELINE_ROWS);
    (kept.into_iter().collect(), true)
}

#[derive(Debug, Clone)]
struct Candidate {
    key: String,
    display: String,
    kind: ChangeKind,
    before: Option<u64>,
    after: Option<u64>,
    delta: i128,
    renamed_from: Option<String>,
}

impl Candidate {
    fn magnitude(&self) -> u128 {
        self.delta.unsigned_abs()
    }
}

/// 父子去叠（全局含正负号）：从最外层候选向下决定展示哪一层。
/// - 若只有一个同号后代解释了本行 ≥80% 且残差小于展示下限（< 1 MiB），
///   本行让位给该后代（保留「只显示真正变化的深层夹」）；残差不可忽略时
///   保留父行，避免三级链逐级让位把 +100 低估成 +85。
/// - 否则保留本行并压掉全部后代（含反号后代），因此父 +5 = 子 +6 / 子 -1
///   只展示父行净 +5，不会父子重叠，也不会正负重复计入合计。
/// - New 行始终保留父行（新增目录的大小已含其深层行）。
fn select_changes(cands: Vec<Candidate>) -> Vec<Candidate> {
    let by_key: BTreeMap<String, Candidate> = cands
        .into_iter()
        .filter(|c| c.delta != 0)
        .map(|c| (c.key.clone(), c))
        .collect();
    fn resolve(cand: &Candidate, all: &BTreeMap<String, Candidate>, out: &mut Vec<Candidate>) {
        if cand.kind == ChangeKind::New {
            out.push(cand.clone());
            return;
        }
        if matches!(cand.kind, ChangeKind::Grown | ChangeKind::Shrunk) {
            let sign = cand.delta.signum();
            let threshold = (cand.magnitude() * 4 / 5).max(1);
            let best = all
                .values()
                .filter(|d| is_ancestor_key(&cand.key, &d.key))
                .filter(|d| matches!(d.kind, ChangeKind::Grown | ChangeKind::Shrunk))
                .filter(|d| d.delta.signum() == sign)
                .filter(|d| d.magnitude() >= threshold)
                .filter(|d| (cand.delta - d.delta).unsigned_abs() < u128::from(DISPLAY_MIN))
                .max_by(|a, b| {
                    a.magnitude()
                        .cmp(&b.magnitude())
                        .then_with(|| b.key.len().cmp(&a.key.len()))
                        .then_with(|| b.key.cmp(&a.key))
                });
            if let Some(desc) = best {
                resolve(desc, all, out);
                return;
            }
        }
        out.push(cand.clone());
    }
    let mut kept = Vec::new();
    for cand in by_key.values() {
        if by_key
            .keys()
            .any(|ancestor| is_ancestor_key(ancestor, &cand.key))
        {
            continue;
        }
        resolve(cand, &by_key, &mut kept);
    }
    kept
}

fn clamp_i64(value: i128) -> i64 {
    value.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// 陈旧/未记录路径按最外层去重、按大小降序封顶，输出展示行。
fn outer_bounded(
    mut cands: Vec<(String, String, u64)>,
    cap: usize,
    kind: ChangeKind,
) -> Vec<ChangeRow> {
    sort_outer_first(&mut cands);
    let mut chosen: Vec<(String, String, u64)> = Vec::new();
    for row in cands {
        if chosen.iter().any(|c| is_ancestor_key(&c.0, &row.0)) {
            continue;
        }
        chosen.push(row);
    }
    chosen.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    chosen.truncate(cap);
    chosen
        .into_iter()
        .map(|(_, display, size)| ChangeRow {
            path: display,
            kind,
            before: None,
            after: Some(size),
            delta: 0,
            renamed_from: None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_report(
    root_key: &str,
    from_at: u64,
    to_at: u64,
    baseline: &BTreeMap<String, StoredRow>,
    baseline_truncated: bool,
    baseline_direct_complete: bool,
    baseline_deep_complete: bool,
    current: &BTreeMap<String, StoredRow>,
    current_truncated: bool,
    current_direct_complete: bool,
) -> GrowthReport {
    let mut changes: Vec<Candidate> = Vec::new();
    let mut first_seen_raw: Vec<(String, String, u64)> = Vec::new();
    let mut missing: Vec<(String, String, u64)> = Vec::new();

    for (key, now) in current {
        match baseline.get(key) {
            Some(old) => {
                let delta = i128::from(now.size) - i128::from(old.size);
                if delta == 0 || delta.unsigned_abs() < u128::from(DISPLAY_MIN) {
                    continue;
                }
                changes.push(Candidate {
                    key: key.clone(),
                    display: now.display.clone(),
                    kind: if delta > 0 {
                        ChangeKind::Grown
                    } else {
                        ChangeKind::Shrunk
                    },
                    before: Some(old.size),
                    after: Some(now.size),
                    delta,
                    renamed_from: None,
                });
            }
            None => {
                if now.size < DISPLAY_MIN {
                    continue;
                }
                let provable = if is_direct_child_key(root_key, key) {
                    baseline_direct_complete
                } else {
                    baseline_deep_complete
                };
                if provable && !baseline_truncated {
                    changes.push(Candidate {
                        key: key.clone(),
                        display: now.display.clone(),
                        kind: ChangeKind::New,
                        before: None,
                        after: Some(now.size),
                        delta: i128::from(now.size),
                        renamed_from: None,
                    });
                } else {
                    first_seen_raw.push((key.clone(), now.display.clone(), now.size));
                }
            }
        }
    }
    for (key, old) in baseline {
        if !current.contains_key(key) {
            missing.push((key.clone(), old.display.clone(), old.size));
        }
    }
    missing.sort_by(|a, b| a.0.cmp(&b.0));

    // 同大小旧路径消失 + 新路径出现：优先标为疑似改名/移动，不计新增合计。
    let mut paired_missing: std::collections::BTreeSet<String> = Default::default();
    let mut moved_cands: Vec<(String, String, u64, String)> = Vec::new();
    let mut new_indices: Vec<usize> = changes
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == ChangeKind::New)
        .map(|(i, _)| i)
        .collect();
    new_indices.sort_by(|&a, &b| changes[a].key.cmp(&changes[b].key));
    let mut paired_new: std::collections::BTreeSet<String> = Default::default();
    for idx in new_indices {
        let size = changes[idx].after.unwrap_or(0);
        if let Some((old_key, old_display, _)) = missing
            .iter()
            .find(|(k, _, s)| *s == size && !paired_missing.contains(k))
        {
            paired_missing.insert(old_key.clone());
            paired_new.insert(changes[idx].key.clone());
            moved_cands.push((
                changes[idx].key.clone(),
                changes[idx].display.clone(),
                size,
                old_display.clone(),
            ));
        }
    }
    changes.retain(|c| !paired_new.contains(&c.key));

    let kept = select_changes(changes);
    let mut growth_kept: Vec<Candidate> = kept.iter().filter(|c| c.delta > 0).cloned().collect();
    let mut shrunk_kept: Vec<Candidate> = kept.iter().filter(|c| c.delta < 0).cloned().collect();
    let by_magnitude = |a: &Candidate, b: &Candidate| {
        b.magnitude()
            .cmp(&a.magnitude())
            .then_with(|| a.key.cmp(&b.key))
    };
    growth_kept.sort_by(by_magnitude);
    shrunk_kept.sort_by(by_magnitude);

    // 首次观察/疑似移动不计合计，仅去重封顶展示；已被保留行覆盖的后代省略。
    first_seen_raw.retain(|(k, _, _)| {
        !kept
            .iter()
            .any(|c| k == &c.key || is_ancestor_key(&c.key, k))
    });
    let first_seen = outer_bounded(first_seen_raw, MAX_FIRST_SEEN_ROWS, ChangeKind::FirstSeen);
    moved_cands.retain(|(k, _, _, _)| {
        !kept
            .iter()
            .any(|c| k == &c.key || is_ancestor_key(&c.key, k))
    });
    let depth = |s: &str| s.bytes().filter(|b| *b == b'\\').count();
    moved_cands.sort_by(|a, b| depth(&a.0).cmp(&depth(&b.0)).then_with(|| a.0.cmp(&b.0)));
    let mut outer_moved: Vec<(String, String, u64, String)> = Vec::new();
    for row in moved_cands {
        if outer_moved.iter().any(|c| is_ancestor_key(&c.0, &row.0)) {
            continue;
        }
        outer_moved.push(row);
    }
    outer_moved.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    outer_moved.truncate(MAX_MOVED_ROWS);
    let moved: Vec<ChangeRow> = outer_moved
        .into_iter()
        .map(|(_, display, size, old_display)| ChangeRow {
            path: display,
            kind: ChangeKind::Moved,
            before: Some(size),
            after: Some(size),
            delta: 0,
            renamed_from: Some(old_display),
        })
        .collect();

    // 未见只留最外层（祖先已不在，子行不必再列），按旧大小降序封顶。
    let mut not_seen_cands: Vec<(String, String, u64)> = missing
        .into_iter()
        .filter(|(k, _, _)| !paired_missing.contains(k))
        .collect();
    sort_outer_first(&mut not_seen_cands);
    let mut seen_keys: Vec<String> = Vec::new();
    let mut outer_missing: Vec<(String, String, u64)> = Vec::new();
    for row in not_seen_cands {
        if seen_keys.iter().any(|k| is_ancestor_key(k, &row.0)) {
            continue;
        }
        seen_keys.push(row.0.clone());
        outer_missing.push(row);
    }
    outer_missing.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    outer_missing.truncate(MAX_NOT_SEEN_ROWS);
    let not_seen = outer_missing
        .into_iter()
        .map(|(_, display, _)| display)
        .collect();

    let to_rows = |cands: &[Candidate], cap: usize| -> Vec<ChangeRow> {
        cands
            .iter()
            .take(cap)
            .map(|c| ChangeRow {
                path: c.display.clone(),
                kind: c.kind,
                before: c.before,
                after: c.after,
                delta: clamp_i64(c.delta),
                renamed_from: c.renamed_from.clone(),
            })
            .collect()
    };
    let growth_truncated = growth_kept.len() > MAX_GROWTH_ROWS;
    let shrunk_truncated = shrunk_kept.len() > MAX_SHRUNK_ROWS;
    // 合计只加「实际展示」的行（截断上限内），与界面所见逐行对账。
    let growth = to_rows(&growth_kept, MAX_GROWTH_ROWS);
    let shrunk = to_rows(&shrunk_kept, MAX_SHRUNK_ROWS);
    let growth_total = growth
        .iter()
        .fold(0u64, |acc, r| acc.saturating_add(r.delta.max(0) as u64));
    let shrink_total = shrunk.iter().fold(0u64, |acc, r| {
        acc.saturating_add(r.delta.min(0).unsigned_abs())
    });

    GrowthReport {
        from_at,
        to_at,
        growth,
        shrunk,
        not_seen,
        first_seen,
        moved,
        growth_total,
        shrink_total,
        baseline_truncated,
        baseline_incomplete: !baseline_direct_complete,
        baseline_deep_incomplete: !baseline_deep_complete,
        current_truncated,
        current_incomplete: !current_direct_complete,
        growth_truncated,
        shrunk_truncated,
    }
}

/// 写入新基线到既有/新建 scope，并按上限淘汰最旧 scope。
#[allow(clippy::too_many_arguments)]
fn install_baseline(
    scopes: &mut BTreeMap<String, ScopeRecord>,
    scope_key: String,
    root_display: String,
    caliber: GrowthCaliber,
    admin: bool,
    volume: Option<VolumeId>,
    at: u64,
    baseline: BTreeMap<String, StoredRow>,
    truncated: bool,
    coverage: Coverage,
    fingerprint: u64,
    report: Option<GrowthReport>,
) {
    if !scopes.contains_key(&scope_key)
        && scopes.len() >= MAX_SCOPES
        && let Some(oldest) = scopes
            .iter()
            .min_by_key(|(_, s)| s.baseline_at)
            .map(|(k, _)| k.clone())
    {
        scopes.remove(&oldest);
    }
    let partial_at = scopes
        .get(&scope_key)
        .filter(|s| s.volume.as_ref() == volume.as_ref() && volume.is_some())
        .and_then(|s| s.partial_at);
    scopes.insert(
        scope_key,
        ScopeRecord {
            root: root_display,
            caliber,
            admin,
            volume,
            baseline_at: at,
            baseline_truncated: truncated,
            baseline_direct_complete: coverage.direct_complete,
            baseline_deep_complete: coverage.deep_complete,
            partial_at,
            report,
            baseline,
            fingerprint,
        },
    );
}

#[derive(Default)]
pub struct GrowthState {
    loaded: bool,
    /// 测试/嵌入显式指定文件；None 时走本机配置目录解析。
    file: Option<PathBuf>,
    scopes: BTreeMap<String, ScopeRecord>,
    pub load_error: Option<String>,
    pub persist_error: Option<String>,
    /// 惰性捕获 token（UI 层按页面代次生成），防同页逐帧重复哈希整表。
    lazy_token: Option<String>,
    sort: GrowthSort,
}

impl GrowthState {
    pub fn sort(&self) -> GrowthSort {
        self.sort
    }
    pub fn set_sort(&mut self, sort: GrowthSort) {
        self.sort = sort;
    }

    /// 惰性捕获去重：首次见到 token 返回 true 并记住。
    pub fn claim_lazy(&mut self, token: &str) -> bool {
        if self.lazy_token.as_deref() == Some(token) {
            return false;
        }
        self.lazy_token = Some(token.to_owned());
        true
    }

    /// 仅供测试：指定存储文件（不走环境解析）。
    #[cfg(test)]
    fn with_file(file: PathBuf) -> Self {
        Self {
            file: Some(file),
            ..Self::default()
        }
    }

    fn resolved_file(&self) -> Option<PathBuf> {
        if let Some(file) = &self.file {
            return Some(file.clone());
        }
        config_file()
    }

    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(path) = self.resolved_file() else {
            self.load_error = Some(tr!("找不到本机配置目录，基线无法保存在本机。").into());
            return;
        };
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return,
            Err(_) => {
                self.load_error =
                    Some(tr!("基线读取失败，已从空白开始，不影响本次扫描结果。").into());
                return;
            }
        };
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            self.load_error = Some(tr!("基线文件异常，已从空白开始，不影响本次扫描结果。").into());
            return;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                self.load_error =
                    Some(tr!("基线读取失败，已从空白开始，不影响本次扫描结果。").into());
                return;
            }
        };
        match decode(&bytes) {
            Some(scopes) => self.scopes = scopes,
            None => {
                self.load_error =
                    Some(tr!("基线文件损坏，已从空白开始，不影响本次扫描结果。").into());
            }
        }
    }

    /// 记录一次扫描捕获（兼容入口，无卷标识/无覆盖证明时按安全退化处理）。
    #[allow(dead_code)]
    pub fn record_scan(&mut self, scan: GrowthScan) -> CaptureOutcome {
        self.record_scan_with_evidence(scan, ScanEvidence::default())
    }

    /// 记录一次扫描捕获，并带上卷身份与覆盖证据。
    /// 门禁顺序：未实测/投影 → 截断 → 空行 → 换卷/无卷安全重建 → 重复/乱序拒绝 → 建基线/对照。
    pub fn record_scan_with_evidence(
        &mut self,
        scan: GrowthScan,
        evidence: ScanEvidence,
    ) -> CaptureOutcome {
        self.ensure_loaded();
        if !scan.measured {
            return CaptureOutcome::NotMeasured;
        }
        if scan.projected {
            return CaptureOutcome::Projected;
        }
        let root_display = display_root(&scan.root);
        let root_key = normalize_key(&scan.root);
        let scope_key = ScopeRecord::scope_key(&root_key, scan.caliber, scan.admin);
        let volume = evidence.volume.clone();

        if scan.truncated {
            let mut touched = false;
            if let Some(scope) = self.scopes.get_mut(&scope_key) {
                let same_volume = match (&scope.volume, &volume) {
                    (Some(old), Some(new)) => old == new,
                    _ => false,
                };
                // `at` 为 0（时钟不可用）时不写提示；乱序旧扫描不得倒退较新时刻。
                if same_volume
                    && scan.at > 0
                    && scan.at >= scope.baseline_at
                    && scope.partial_at.is_none_or(|old| scan.at >= old)
                {
                    scope.partial_at = Some(scan.at);
                    touched = true;
                }
            }
            if touched {
                self.persist();
            }
            return CaptureOutcome::TruncatedKept;
        }

        let (baseline, truncated) = build_baseline(&scan.rows);
        if baseline.is_empty() {
            return CaptureOutcome::EmptyRejected;
        }
        let coverage = evidence.coverage(truncated);
        let fp = fingerprint(&root_key, scan.caliber, scan.admin, &baseline);

        if let Some(existing) = self.scopes.get(&scope_key) {
            let same_volume = match (&existing.volume, &volume) {
                (Some(old), Some(new)) => old == new,
                _ => false,
            };
            if !same_volume {
                // 换卷、旧格式无卷标识或本轮不可区分：不沿用旧基线，安全重建。
                install_baseline(
                    &mut self.scopes,
                    scope_key,
                    root_display,
                    scan.caliber,
                    scan.admin,
                    volume,
                    scan.at,
                    baseline,
                    truncated,
                    coverage,
                    fp,
                    None,
                );
                self.persist();
                return CaptureOutcome::BaselineEstablished;
            }
            if existing.fingerprint == fp {
                return CaptureOutcome::Duplicate;
            }
            if scan.at == 0 || scan.at <= existing.baseline_at {
                return CaptureOutcome::StaleRejected;
            }
            let report = build_report(
                &root_key,
                existing.baseline_at,
                scan.at,
                &existing.baseline,
                existing.baseline_truncated,
                existing.baseline_direct_complete,
                existing.baseline_deep_complete,
                &baseline,
                truncated,
                coverage.direct_complete,
            );
            install_baseline(
                &mut self.scopes,
                scope_key,
                root_display,
                scan.caliber,
                scan.admin,
                volume,
                scan.at,
                baseline,
                truncated,
                coverage,
                fp,
                Some(report),
            );
            self.persist();
            return CaptureOutcome::ReportProduced;
        }

        install_baseline(
            &mut self.scopes,
            scope_key,
            root_display,
            scan.caliber,
            scan.admin,
            volume,
            scan.at,
            baseline,
            truncated,
            coverage,
            fp,
            None,
        );
        self.persist();
        CaptureOutcome::BaselineEstablished
    }

    /// 取展示用 scope 克隆：精确匹配（根、口径、特权）优先，其次同根最近基线，
    /// 再其次全局最近基线。root=None 时只按最近基线（界面无盘语境时用）。
    /// Borrow only the small summary needed by the animated overview, never clone the baseline.
    pub fn overview_report(&mut self, root: &Path, admin: bool) -> Option<&GrowthReport> {
        self.ensure_loaded();
        let key = normalize_key(root);
        self.scopes
            .values()
            .filter(|s| s.admin == admin && normalize_key(Path::new(&s.root)) == key)
            .max_by_key(|s| s.baseline_at)?
            .report
            .as_ref()
    }
    pub fn scope_for(
        &mut self,
        root: Option<&Path>,
        caliber: Option<GrowthCaliber>,
        admin: bool,
    ) -> Option<ScopeRecord> {
        self.ensure_loaded();
        if self.scopes.is_empty() {
            return None;
        }
        let exact = root.zip(caliber).and_then(|(root, caliber)| {
            let key = ScopeRecord::scope_key(&normalize_key(root), caliber, admin);
            self.scopes.get(&key)
        });
        if let Some(scope) = exact {
            return Some(scope.clone());
        }
        if let Some(root) = root {
            let root_key = normalize_key(root);
            let same_root = self
                .scopes
                .values()
                .filter(|s| normalize_key(Path::new(&s.root)) == root_key)
                .max_by_key(|s| s.baseline_at);
            if let Some(scope) = same_root {
                return Some(scope.clone());
            }
        }
        self.scopes.values().max_by_key(|s| s.baseline_at).cloned()
    }

    /// 全部 scope 的摘要（根、口径、特权、基线时刻、报告时刻），按基线时刻降序。
    pub fn scope_summaries(&mut self) -> Vec<(String, GrowthCaliber, bool, u64, Option<u64>)> {
        self.ensure_loaded();
        let mut out: Vec<_> = self
            .scopes
            .values()
            .map(|s| {
                (
                    s.root.clone(),
                    s.caliber,
                    s.admin,
                    s.baseline_at,
                    s.report.as_ref().map(|r| r.to_at),
                )
            })
            .collect();
        out.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        out
    }

    fn persist(&mut self) {
        self.loaded = true;
        let Some(path) = self.resolved_file() else {
            self.persist_error = Some(tr!("基线无法保存在本机，本次结果仅在当前窗口有效。").into());
            return;
        };
        match write_atomic(&path, &encode(&self.scopes)) {
            Ok(()) => self.persist_error = None,
            Err(_) => {
                self.persist_error = Some(tr!("基线保存失败，本次结果仅在当前窗口有效。").into());
            }
        }
    }
}

/// 现有本地配置目录（与 preferences/keep 同源）：环境覆盖优先，其次 %APPDATA%\DashaoHuo。
fn config_file() -> Option<PathBuf> {
    let dir = env::var("DASHAOHUO_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| PathBuf::from(s.trim()))
        .or_else(|| {
            env::var_os("APPDATA")
                .filter(|s| !s.is_empty())
                .map(|p| PathBuf::from(p).join("DashaoHuo"))
        })?;
    Some(dir.join("growth-baseline.json"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("growth-baseline.json");
    let temp = dir.join(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        WRITE_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| -> io::Result<()> {
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
        return written;
    }
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&temp);
            Err(err)
        }
    }
}

fn encode(scopes: &BTreeMap<String, ScopeRecord>) -> Vec<u8> {
    let mut scope_values = Vec::with_capacity(scopes.len());
    for (key, scope) in scopes {
        let baseline: Vec<serde_json::Value> = scope
            .baseline
            .iter()
            .map(|(k, row)| serde_json::json!([k, row.display, row.size]))
            .collect();
        let to_change = |row: &ChangeRow| {
            serde_json::json!([
                row.path,
                row.kind.as_str(),
                row.before,
                row.after,
                row.delta,
                row.renamed_from
            ])
        };
        let report = scope.report.as_ref().map(|r| {
            serde_json::json!({
                "from_at": r.from_at,
                "to_at": r.to_at,
                "growth_total": r.growth_total,
                "shrink_total": r.shrink_total,
                "growth": r.growth.iter().map(to_change).collect::<Vec<_>>(),
                "shrunk": r.shrunk.iter().map(to_change).collect::<Vec<_>>(),
                "not_seen": r.not_seen,
                "first_seen": r.first_seen.iter().map(to_change).collect::<Vec<_>>(),
                "moved": r.moved.iter().map(to_change).collect::<Vec<_>>(),
                "baseline_truncated": r.baseline_truncated,
                "baseline_incomplete": r.baseline_incomplete,
                "baseline_deep_incomplete": r.baseline_deep_incomplete,
                "current_truncated": r.current_truncated,
                "current_incomplete": r.current_incomplete,
                "growth_truncated": r.growth_truncated,
                "shrunk_truncated": r.shrunk_truncated,
            })
        });
        let volume = scope.volume.as_ref().map(|v| {
            serde_json::json!({
                "serial": v.serial,
                "guid": v.guid,
            })
        });
        scope_values.push(serde_json::json!({
            "key": key,
            "root": scope.root,
            "caliber": scope.caliber.as_str(),
            "admin": scope.admin,
            "volume": volume,
            "baseline_at": scope.baseline_at,
            "baseline_truncated": scope.baseline_truncated,
            "baseline_direct_complete": scope.baseline_direct_complete,
            "baseline_deep_complete": scope.baseline_deep_complete,
            "partial_at": scope.partial_at,
            "baseline": baseline,
            "report": report,
        }));
    }
    serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "scopes": scope_values,
    }))
    .unwrap_or_default()
}

fn decode(bytes: &[u8]) -> Option<BTreeMap<String, ScopeRecord>> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if value.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return None;
    }
    let items = value.get("scopes").and_then(|v| v.as_array())?;
    let mut scopes = BTreeMap::new();
    for item in items.iter().take(MAX_SCOPES) {
        let Some(scope) = decode_scope(item) else {
            continue;
        };
        scopes.insert(
            ScopeRecord::scope_key(
                &normalize_key(Path::new(&scope.root)),
                scope.caliber,
                scope.admin,
            ),
            scope,
        );
    }
    Some(scopes)
}

fn decode_scope(item: &serde_json::Value) -> Option<ScopeRecord> {
    let root = item.get("root")?.as_str()?.to_owned();
    if root.is_empty() || root.chars().count() > MAX_PATH_CHARS {
        return None;
    }
    let caliber = GrowthCaliber::parse(item.get("caliber")?.as_str()?)?;
    let admin = item.get("admin").and_then(|v| v.as_bool()).unwrap_or(false);
    let baseline_at = item
        .get("baseline_at")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let baseline_truncated = item
        .get("baseline_truncated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let volume = item.get("volume").and_then(|v| {
        let serial = v.get("serial")?.as_u64()? as u32;
        let guid = v.get("guid")?.as_str()?;
        (!guid.is_empty() && guid.len() <= 128).then(|| VolumeId::new(serial, guid))
    });
    // 旧格式基线无覆盖字段：按「未证明」处理（false），不拿未知旧基线判新增。
    let baseline_direct_complete = !baseline_truncated
        && item
            .get("baseline_direct_complete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let baseline_deep_complete = !baseline_truncated
        && item
            .get("baseline_deep_complete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let partial_at = item.get("partial_at").and_then(|v| v.as_u64());
    let rows = item.get("baseline").and_then(|v| v.as_array())?;
    if rows.is_empty() || rows.len() > MAX_BASELINE_ROWS * 2 {
        return None;
    }
    let mut baseline = BTreeMap::new();
    for row in rows {
        let cells = row.as_array()?;
        let (key, display, size) = (
            cells.first()?.as_str()?,
            cells.get(1)?.as_str()?,
            cells.get(2)?.as_u64()?,
        );
        if key.is_empty() || display.is_empty() || display.chars().count() > MAX_PATH_CHARS {
            continue;
        }
        // 不信任存盘键：由展示路径重算，保证恒等语义与内存构建一致。
        let recomputed = normalize_key(Path::new(display));
        baseline.insert(
            recomputed,
            StoredRow {
                display: display.to_owned(),
                size,
            },
        );
    }
    if baseline.is_empty() {
        return None;
    }
    if baseline.len() > MAX_BASELINE_ROWS {
        let mut kept: Vec<(String, StoredRow)> = baseline.into_iter().collect();
        kept.sort_by(|a, b| b.1.size.cmp(&a.1.size).then_with(|| a.0.cmp(&b.0)));
        kept.truncate(MAX_BASELINE_ROWS);
        baseline = kept.into_iter().collect();
    }
    let root_key = normalize_key(Path::new(&root));
    let fp = fingerprint(&root_key, caliber, admin, &baseline);
    let report = item.get("report").and_then(decode_report);
    Some(ScopeRecord {
        root,
        caliber,
        admin,
        volume,
        baseline_at,
        baseline_truncated,
        baseline_direct_complete,
        baseline_deep_complete,
        partial_at,
        report,
        baseline,
        fingerprint: fp,
    })
}

fn decode_report(item: &serde_json::Value) -> Option<GrowthReport> {
    if item.is_null() {
        return None;
    }
    let flag = |name: &str| item.get(name).and_then(|v| v.as_bool()).unwrap_or(false);
    let from_at = item.get("from_at").and_then(|v| v.as_u64()).unwrap_or(0);
    let to_at = item.get("to_at").and_then(|v| v.as_u64()).unwrap_or(0);
    let growth = decode_changes(item.get("growth")?, MAX_GROWTH_ROWS)?;
    let shrunk = decode_changes(item.get("shrunk")?, MAX_SHRUNK_ROWS)?;
    let first_seen = item
        .get("first_seen")
        .and_then(|v| decode_changes(v, MAX_FIRST_SEEN_ROWS))
        .unwrap_or_default();
    let moved = item
        .get("moved")
        .and_then(|v| decode_changes(v, MAX_MOVED_ROWS))
        .unwrap_or_default();
    let not_seen = item
        .get("not_seen")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str())
        .filter(|s| !s.is_empty() && s.chars().count() <= MAX_PATH_CHARS)
        .take(MAX_NOT_SEEN_ROWS)
        .map(str::to_owned)
        .collect();
    let growth_total = item
        .get("growth_total")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| {
            growth
                .iter()
                .fold(0u64, |acc, r| acc.saturating_add(r.delta.max(0) as u64))
        });
    let shrink_total = item
        .get("shrink_total")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| {
            shrunk.iter().fold(0u64, |acc, r| {
                acc.saturating_add(r.delta.min(0).unsigned_abs())
            })
        });
    Some(GrowthReport {
        from_at,
        to_at,
        growth,
        shrunk,
        not_seen,
        first_seen,
        moved,
        growth_total,
        shrink_total,
        baseline_truncated: flag("baseline_truncated"),
        baseline_incomplete: flag("baseline_incomplete"),
        baseline_deep_incomplete: flag("baseline_deep_incomplete"),
        current_truncated: flag("current_truncated"),
        current_incomplete: flag("current_incomplete"),
        growth_truncated: flag("growth_truncated"),
        shrunk_truncated: flag("shrunk_truncated"),
    })
}

fn decode_changes(value: &serde_json::Value, cap: usize) -> Option<Vec<ChangeRow>> {
    let items = value.as_array()?;
    let mut out = Vec::new();
    for item in items.iter().take(cap) {
        let cells = item.as_array()?;
        let path = cells.first()?.as_str()?;
        if path.is_empty() || path.chars().count() > MAX_PATH_CHARS {
            continue;
        }
        let kind = ChangeKind::parse(cells.get(1)?.as_str()?)?;
        let before = cells.get(2).and_then(|v| v.as_u64());
        let after = cells.get(3).and_then(|v| v.as_u64());
        let delta = cells.get(4).and_then(|v| v.as_i64()).unwrap_or(0);
        let renamed_from = cells
            .get(5)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_PATH_CHARS)
            .map(str::to_owned);
        out.push(ChangeRow {
            path: path.to_owned(),
            kind,
            before,
            after,
            delta,
            renamed_from,
        });
    }
    Some(out)
}

/// 便捷：当前 unix 秒（时钟不可用时 0）。
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;

    fn rows(pairs: &[(&str, u64)]) -> Vec<GrowthRowInput> {
        pairs
            .iter()
            .map(|(path, size)| GrowthRowInput {
                path: PathBuf::from(path),
                size: *size,
                complete: true,
                is_dir: true,
            })
            .collect()
    }

    fn scan(
        root: &str,
        caliber: GrowthCaliber,
        admin: bool,
        at: u64,
        pairs: &[(&str, u64)],
    ) -> GrowthScan {
        GrowthScan {
            root: PathBuf::from(root),
            caliber,
            admin,
            at,
            measured: true,
            projected: false,
            truncated: false,
            rows: rows(pairs),
        }
    }

    fn volume(id: u32) -> Option<VolumeId> {
        Some(VolumeId::new(
            id,
            format!("00000000-0000-0000-0000-{id:012x}"),
        ))
    }

    fn full_evidence() -> ScanEvidence {
        ScanEvidence {
            volume: volume(1),
            skipped: 0,
            fallback: false,
            cache_error: false,
            inside_application: false,
            deep_complete: true,
        }
    }

    fn rec(state: &mut GrowthState, scan: GrowthScan) -> CaptureOutcome {
        state.record_scan_with_evidence(scan, full_evidence())
    }

    fn temp_state(name: &str) -> (GrowthState, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("dsh-growth-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("growth-baseline.json");
        (GrowthState::with_file(file.clone()), file)
    }

    fn cleanup(file: &Path) {
        if let Some(dir) = file.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[core::prelude::v1::test]
    fn first_scan_only_establishes_baseline_even_with_large_folders() {
        let (mut state, file) = temp_state("first");
        let outcome = rec(
            &mut state,
            scan(
                r"C:\",
                GrowthCaliber::Directory,
                false,
                100,
                &[
                    (r"C:\Users\me\Videos\.bf\.preview-v2", 8 * GIB),
                    (r"C:\Users\me\AppData\Local\Temp", 4 * GIB),
                ],
            ),
        );
        assert_eq!(outcome, CaptureOutcome::BaselineEstablished);
        let scope = state
            .scope_for(
                Some(Path::new(r"C:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        assert!(scope.report.is_none());
        assert_eq!(scope.baseline_at, 100);
        assert_eq!(scope.baseline_count(), 2);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn second_scan_diffs_deep_growth_new_shrink_and_not_seen_without_double_counting() {
        let (mut state, file) = temp_state("diff");
        let c = r"C:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                100,
                &[
                    (r"C:\Users", 10 * GIB),
                    (r"C:\Users\me\AppData\Local\Temp", GIB),
                    (r"C:\Media", GIB),
                    (r"C:\Media\.bf\.preview-v2", 512 * MIB),
                    (r"C:\Cache", 2 * GIB),
                    (r"C:\Gone", 3 * GIB),
                    (r"C:\Stable", GIB),
                ],
            ),
        );
        // Users +4 GiB 中深层 Temp 只解释 +2 GiB（50%）：父行是恰当入口，
        // 深层 Temp 行被抑制，不双列、不双计。
        // Media +2 GiB 全部来自 .preview-v2：只显示深层具体夹。
        let outcome = rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                200,
                &[
                    (r"C:\Users", 14 * GIB),
                    (r"C:\Users\me\AppData\Local\Temp", 3 * GIB),
                    (r"C:\Media", 3 * GIB),
                    (r"C:\Media\.bf\.preview-v2", 512 * MIB + 2 * GIB),
                    (r"C:\Cache", GIB),
                    (r"C:\NewFolder", 1536 * MIB),
                    (r"C:\Stable", GIB),
                    // Gone 本轮缺席：只能记「本次未见」，不能当作减少 3 GiB。
                ],
            ),
        );
        assert_eq!(outcome, CaptureOutcome::ReportProduced);
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(scope.baseline_at, 200);
        let report = scope.report.unwrap();
        assert_eq!((report.from_at, report.to_at), (100, 200));

        let grown_paths: Vec<&str> = report.growth.iter().map(|r| r.path.as_str()).collect();
        assert!(
            grown_paths.contains(&r"C:\Media\.bf\.preview-v2"),
            "deep .preview-v2 must be shown: {grown_paths:?}"
        );
        assert!(
            !grown_paths.contains(&r"C:\Media"),
            "explained parent must yield to the deep folder: {grown_paths:?}"
        );
        assert!(
            grown_paths.contains(&r"C:\Users"),
            "50%-explained parent stays as the entry point: {grown_paths:?}"
        );
        assert!(
            !grown_paths.contains(&r"C:\Users\me\AppData\Local\Temp"),
            "stacked child under a kept parent must be suppressed: {grown_paths:?}"
        );
        let new_row = report
            .growth
            .iter()
            .find(|r| r.path == r"C:\NewFolder")
            .expect("new folder row");
        assert_eq!(new_row.kind, ChangeKind::New);
        assert_eq!(new_row.before, None);
        assert_eq!(new_row.after, Some(1536 * MIB));
        // 合计 = 展示行之和：Users 4 GiB + preview-v2 2 GiB + New 1.5 GiB，无重复计入。
        assert_eq!(report.growth_total, 4 * GIB + 2 * GIB + 1536 * MIB);
        // 减少段只有 Cache；Gone 的 3 GiB 绝不在减少合计里。
        assert_eq!(report.shrunk.len(), 1);
        assert_eq!(report.shrunk[0].path, r"C:\Cache");
        assert_eq!(report.shrink_total, GIB);
        assert_eq!(report.not_seen, vec![r"C:\Gone".to_owned()]);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn third_scan_compares_against_immediately_previous_baseline() {
        let (mut state, file) = temp_state("chain");
        let c = r"C:\";
        rec(
            &mut state,
            scan(c, GrowthCaliber::Mft, false, 10, &[(r"C:\A", 2 * GIB)]),
        );
        rec(
            &mut state,
            scan(c, GrowthCaliber::Mft, false, 20, &[(r"C:\A", 4 * GIB)]),
        );
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Mft,
                false,
                30,
                &[(r"C:\A", 4 * GIB + 2 * GIB)],
            ),
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Mft), false)
            .unwrap();
        let report = scope.report.unwrap();
        assert_eq!((report.from_at, report.to_at), (20, 30));
        assert_eq!(report.growth[0].before, Some(4 * GIB));
        assert_eq!(report.growth_total, 2 * GIB);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn duplicate_truncated_unmeasured_and_empty_scans_never_move_the_baseline() {
        let (mut state, file) = temp_state("guards");
        let c = r"C:\";
        let base = [(r"C:\A", 2 * GIB), (r"C:\B", GIB)];
        assert_eq!(
            rec(
                &mut state,
                scan(c, GrowthCaliber::Directory, false, 100, &base)
            ),
            CaptureOutcome::BaselineEstablished
        );
        // 同一轮重复浏览/同指纹回放：忽略，时刻与报告都不动。
        assert_eq!(
            rec(
                &mut state,
                scan(c, GrowthCaliber::Directory, false, 150, &base)
            ),
            CaptureOutcome::Duplicate
        );
        // 截断：记录未完整时刻，但基线与（不存在的）报告不变。
        let mut truncated = scan(
            c,
            GrowthCaliber::Directory,
            false,
            200,
            &[(r"C:\A", 99 * GIB)],
        );
        truncated.truncated = true;
        assert_eq!(rec(&mut state, truncated), CaptureOutcome::TruncatedKept);
        // 非实测口径与投影页：忽略。
        let mut cached = scan(
            c,
            GrowthCaliber::Directory,
            false,
            300,
            &[(r"C:\A", 99 * GIB)],
        );
        cached.measured = false;
        assert_eq!(rec(&mut state, cached), CaptureOutcome::NotMeasured);
        let mut projected = scan(
            c,
            GrowthCaliber::Directory,
            false,
            300,
            &[(r"C:\A", 99 * GIB)],
        );
        projected.projected = true;
        assert_eq!(rec(&mut state, projected), CaptureOutcome::Projected);
        // 空行集：拒绝（不能用空集抹掉基线）。
        assert_eq!(
            rec(
                &mut state,
                scan(c, GrowthCaliber::Directory, false, 400, &[])
            ),
            CaptureOutcome::EmptyRejected
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(
            scope.baseline_at, 100,
            "no rejected scan advanced the baseline"
        );
        assert!(scope.report.is_none());
        assert_eq!(scope.partial_at, Some(200));
        // 下一次真实完整扫描仍与最初基线对照（from_at=100）。
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                500,
                &[(r"C:\A", 4 * GIB), (r"C:\B", GIB)],
            ),
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        let report = scope.report.unwrap();
        assert_eq!(report.from_at, 100);
        assert_eq!(report.growth_total, 2 * GIB);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn incomplete_rows_become_not_seen_instead_of_deleted() {
        let (mut state, file) = temp_state("incomplete");
        let c = r"D:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                10,
                &[(r"D:\Locked", 2 * GIB), (r"D:\Open", GIB)],
            ),
        );
        let mut next = scan(c, GrowthCaliber::Directory, false, 20, &[(r"D:\Open", GIB)]);
        next.rows.push(GrowthRowInput {
            path: PathBuf::from(r"D:\Locked"),
            size: 5 * GIB,
            complete: false,
            is_dir: true,
        });
        assert_eq!(rec(&mut state, next), CaptureOutcome::ReportProduced);
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        let report = scope.report.unwrap();
        assert_eq!(report.not_seen, vec![r"D:\Locked".to_owned()]);
        assert!(
            report.shrunk.is_empty(),
            "incomplete must not read as shrink"
        );
        assert_eq!(report.shrink_total, 0);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn volumes_calibers_and_privilege_are_isolated() {
        let (mut state, file) = temp_state("isolate");
        rec(
            &mut state,
            scan(
                r"C:\",
                GrowthCaliber::Directory,
                false,
                100,
                &[(r"C:\A", GIB)],
            ),
        );
        // 同盘另一个口径：独立基线，不与目录口径互比。
        assert_eq!(
            rec(
                &mut state,
                scan(
                    r"C:\",
                    GrowthCaliber::Mft,
                    false,
                    200,
                    &[(r"C:\A", 9 * GIB)]
                )
            ),
            CaptureOutcome::BaselineEstablished
        );
        // 同盘同口径、管理员：又是独立口径分库。
        assert_eq!(
            rec(
                &mut state,
                scan(
                    r"C:\",
                    GrowthCaliber::Directory,
                    true,
                    300,
                    &[(r"C:\A", 8 * GIB)]
                )
            ),
            CaptureOutcome::BaselineEstablished
        );
        // 另一盘：独立基线。
        assert_eq!(
            rec(
                &mut state,
                scan(
                    r"D:\",
                    GrowthCaliber::Directory,
                    false,
                    400,
                    &[(r"D:\A", 7 * GIB)]
                )
            ),
            CaptureOutcome::BaselineEstablished
        );
        let dir_scope = state
            .scope_for(
                Some(Path::new(r"C:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        assert_eq!(dir_scope.baseline_at, 100);
        assert!(
            dir_scope.report.is_none(),
            "foreign caliber/volume must not create a diff"
        );
        // 原口径的第二次实测与本口径基线对照，分库不串。
        rec(
            &mut state,
            scan(
                r"C:\",
                GrowthCaliber::Directory,
                false,
                500,
                &[(r"C:\A", 3 * GIB)],
            ),
        );
        let dir_scope = state
            .scope_for(
                Some(Path::new(r"C:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        let report = dir_scope.report.unwrap();
        assert_eq!((report.from_at, report.growth_total), (100, 2 * GIB));
        // 仅按盘根查找时返回同根最近的一条，不跨盘。
        let any = state
            .scope_for(Some(Path::new(r"D:\")), None, false)
            .unwrap();
        assert_eq!(any.root, r"D:\");
        assert_eq!(state.scope_summaries().len(), 4);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn sub_threshold_changes_advance_baseline_silently() {
        let (mut state, file) = temp_state("threshold");
        let c = r"C:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                10,
                &[(r"C:\A", 10 * MIB)],
            ),
        );
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    20,
                    &[(r"C:\A", 10 * MIB + 512 * 1024)]
                )
            ),
            CaptureOutcome::ReportProduced
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(scope.baseline_at, 20);
        let report = scope.report.unwrap();
        assert!(report.growth.is_empty());
        assert_eq!(report.growth_total, 0);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn persistence_roundtrip_survives_restart_and_corruption_degrades() {
        let (mut state, file) = temp_state("persist");
        let c = r"C:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                100,
                &[(r"C:\Media\.preview-v2", GIB), (r"C:\Stable", MIB)],
            ),
        );
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                200,
                &[(r"C:\Media\.preview-v2", 3 * GIB), (r"C:\Stable", MIB)],
            ),
        );
        assert!(file.exists(), "baseline must be persisted atomically");

        let mut reopened = GrowthState::with_file(file.clone());
        let scope = reopened
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(scope.baseline_at, 200);
        let report = scope.report.unwrap();
        assert_eq!(report.growth_total, 2 * GIB);
        assert_eq!(report.growth[0].path, r"C:\Media\.preview-v2");
        assert_eq!(report.growth[0].kind, ChangeKind::Grown);
        // 重启后同指纹扫描仍识别为重复（基线/报告不被冷启动浏览覆盖）。
        assert_eq!(
            rec(
                &mut reopened,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    999,
                    &[(r"C:\Media\.preview-v2", 3 * GIB), (r"C:\Stable", MIB)]
                )
            ),
            CaptureOutcome::Duplicate
        );

        // 损坏文件：降级为空 + 提示，不 panic、不崩溃。
        fs::write(&file, b"this is not json").unwrap();
        let mut corrupt = GrowthState::with_file(file.clone());
        assert!(corrupt.scope_for(Some(Path::new(c)), None, false).is_none());
        assert!(corrupt.load_error.is_some());
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn oversized_and_wrong_version_files_are_rejected() {
        let (state, file) = temp_state("oversize");
        drop(state);
        fs::write(&file, vec![b'x'; (MAX_FILE_BYTES + 1) as usize]).unwrap();
        let mut big = GrowthState::with_file(file.clone());
        assert!(big.scope_for(None, None, false).is_none());
        assert!(big.load_error.is_some());

        fs::write(&file, br#"{"version":99,"scopes":[]}"#).unwrap();
        let mut wrong = GrowthState::with_file(file.clone());
        assert!(wrong.scope_for(None, None, false).is_none());
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn path_keys_ignore_case_slashes_and_long_prefix() {
        let (mut state, file) = temp_state("keys");
        rec(
            &mut state,
            scan(
                r"C:\",
                GrowthCaliber::Directory,
                false,
                10,
                &[("C:/Users/ME/Temp", GIB)],
            ),
        );
        let outcome = rec(
            &mut state,
            scan(
                r"c:\",
                GrowthCaliber::Directory,
                false,
                20,
                &[(r"\\?\C:\users\me\temp", 3 * GIB)],
            ),
        );
        assert_eq!(outcome, CaptureOutcome::ReportProduced);
        assert_eq!(
            state.scope_summaries().len(),
            1,
            "case/slash variants share one scope"
        );
        let scope = state
            .scope_for(
                Some(Path::new("C:/")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        assert_eq!(scope.report.unwrap().growth_total, 2 * GIB);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn incomplete_baseline_marks_missed_as_first_seen_but_keeps_known_changes() {
        let (mut state, file) = temp_state("missed");
        let c = r"Q:\";
        let mut first_ev = full_evidence();
        first_ev.skipped = 3;
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    100,
                    &[
                        (r"Q:\Open", 2 * GIB),
                        (r"Q:\Known", GIB),
                        (r"Q:\Deep\Existing", GIB),
                    ],
                ),
                first_ev
            ),
            CaptureOutcome::BaselineEstablished
        );
        let mut second_ev = full_evidence();
        second_ev.deep_complete = false;
        let outcome = state.record_scan_with_evidence(
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                200,
                &[
                    (r"Q:\Open", 3 * GIB),
                    (r"Q:\Known", GIB),
                    (r"Q:\Deep\Existing", 2 * GIB),
                    (r"Q:\Locked", 3 * GIB),
                    (r"Q:\Deep\NewDeep", 2 * GIB),
                ],
            ),
            second_ev,
        );
        assert_eq!(outcome, CaptureOutcome::ReportProduced);
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        let report = scope.report.unwrap();
        let grown: Vec<&str> = report.growth.iter().map(|r| r.path.as_str()).collect();
        assert!(grown.contains(&r"Q:\Open"));
        assert!(grown.contains(&r"Q:\Deep\Existing"));
        assert!(
            !report.growth.iter().any(|r| r.kind == ChangeKind::New),
            "unproven rows must not be New: {grown:?}"
        );
        let first: Vec<&str> = report.first_seen.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(first, vec![r"Q:\Locked", r"Q:\Deep\NewDeep"]);
        assert!(
            report
                .first_seen
                .iter()
                .all(|r| r.kind == ChangeKind::FirstSeen && r.delta == 0 && r.before.is_none())
        );
        assert_eq!(report.growth_total, 2 * GIB);
        assert_eq!(
            report.growth_total,
            report
                .growth
                .iter()
                .map(|r| r.delta.max(0) as u64)
                .sum::<u64>()
        );
        assert!(report.baseline_incomplete);
        assert!(!report.baseline_truncated);
        assert!(report.baseline_deep_incomplete);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn fallback_and_cache_error_baselines_do_not_turn_missed_into_new() {
        for (name, fallback, cache_error) in [("fallback", true, false), ("cacheerr", false, true)]
        {
            let (mut state, file) = temp_state(name);
            let c = r"Q:\";
            let mut first_ev = full_evidence();
            first_ev.fallback = fallback;
            first_ev.cache_error = cache_error;
            assert_eq!(
                state.record_scan_with_evidence(
                    scan(
                        c,
                        GrowthCaliber::Directory,
                        false,
                        100,
                        &[(r"Q:\Open", GIB)],
                    ),
                    first_ev
                ),
                CaptureOutcome::BaselineEstablished
            );
            assert_eq!(
                state.record_scan_with_evidence(
                    scan(
                        c,
                        GrowthCaliber::Directory,
                        false,
                        200,
                        &[(r"Q:\Open", 2 * GIB), (r"Q:\Missed", 3 * GIB)],
                    ),
                    full_evidence()
                ),
                CaptureOutcome::ReportProduced
            );
            let scope = state
                .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
                .unwrap();
            let report = scope.report.unwrap();
            assert_eq!(report.growth.len(), 1);
            assert_eq!(report.growth[0].path, r"Q:\Open");
            assert_eq!(report.growth_total, GIB);
            assert_eq!(report.first_seen.len(), 1);
            assert_eq!(report.first_seen[0].path, r"Q:\Missed");
            assert!(report.baseline_incomplete);
            cleanup(&file);
        }
    }

    #[core::prelude::v1::test]
    fn complete_baseline_still_reports_direct_new_but_not_unproven_deep_new() {
        let (mut state, file) = temp_state("complete-new");
        let c = r"Q:\";
        let mut ev = full_evidence();
        ev.deep_complete = false;
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    100,
                    &[(r"Q:\Deep\Old", GIB)],
                ),
                ev.clone()
            ),
            CaptureOutcome::BaselineEstablished
        );
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[
                        (r"Q:\Deep\Old", 2 * GIB),
                        (r"Q:\DirectNew", GIB),
                        (r"Q:\Deep\Fresh", 2 * GIB),
                    ],
                ),
                ev
            ),
            CaptureOutcome::ReportProduced
        );
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        let new_row = report
            .growth
            .iter()
            .find(|r| r.path == r"Q:\DirectNew")
            .expect("complete direct baseline proves a new direct folder");
        assert_eq!(new_row.kind, ChangeKind::New);
        assert_eq!(report.growth_total, 2 * GIB);
        assert_eq!(report.first_seen.len(), 1);
        assert_eq!(report.first_seen[0].path, r"Q:\Deep\Fresh");
        cleanup(&file);
    }

    fn dir_row(path: impl Into<PathBuf>, size: u64) -> GrowthRowInput {
        GrowthRowInput {
            path: path.into(),
            size,
            complete: true,
            is_dir: true,
        }
    }

    fn cap_rows(target: u64) -> Vec<GrowthRowInput> {
        let mut rows: Vec<GrowthRowInput> = (0..8192u64)
            .map(|i| dir_row(format!(r"Q:\d{i}"), (10000 - i) * MIB))
            .collect();
        rows.push(dir_row(r"Q:\Target", target));
        rows
    }

    #[core::prelude::v1::test]
    fn capped_baseline_keeps_first_seen_and_note_until_untruncated_rebuilt() {
        let (mut state, file) = temp_state("cap");
        let c = r"Q:\";
        let mut first = scan(c, GrowthCaliber::Directory, false, 100, &[]);
        first.rows = cap_rows(5 * MIB);
        assert_eq!(rec(&mut state, first), CaptureOutcome::BaselineEstablished);
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert!(scope.baseline_truncated);
        assert_eq!(scope.baseline_count(), 8192);
        assert!(!scope.baseline_direct_complete);

        let mut second = scan(c, GrowthCaliber::Directory, false, 200, &[]);
        second.rows = cap_rows(5000 * MIB);
        assert_eq!(rec(&mut state, second), CaptureOutcome::ReportProduced);
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert!(!report.growth.iter().any(|r| r.path == r"Q:\Target"));
        assert!(
            report
                .first_seen
                .iter()
                .any(|r| r.path == r"Q:\Target" && r.kind == ChangeKind::FirstSeen)
        );
        assert!(report.baseline_truncated);
        // 8193 rows again: the new baseline is also capped, so the report
        // continues to disclose the 8192-row limit until an untruncated scan.
        assert!(report.current_truncated);
        assert_eq!(
            report.growth_total,
            report
                .growth
                .iter()
                .map(|r| r.delta.max(0) as u64)
                .sum::<u64>()
        );

        let mut third = scan(c, GrowthCaliber::Directory, false, 300, &[]);
        third.rows = (0..16u64)
            .map(|i| dir_row(format!(r"Q:\d{i}"), (10000 - i) * MIB))
            .chain(std::iter::once(dir_row(r"Q:\Target", 6000 * MIB)))
            .collect();
        assert_eq!(rec(&mut state, third), CaptureOutcome::ReportProduced);
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        let report3 = scope.report.clone().unwrap();
        assert!(report3.baseline_truncated, "old baseline was still capped");
        assert!(!report3.current_truncated);
        assert!(!scope.baseline_truncated, "new baseline is untruncated");
        let target = report3
            .growth
            .iter()
            .find(|r| r.path == r"Q:\Target")
            .expect("recorded row still compares across truncated baseline");
        assert_eq!(target.kind, ChangeKind::Grown);
        assert_eq!(target.delta, (1000 * MIB) as i64);
        assert_eq!(report3.growth_total, target.delta as u64);

        let mut fourth = scan(c, GrowthCaliber::Directory, false, 400, &[]);
        fourth.rows = (0..16u64)
            .map(|i| dir_row(format!(r"Q:\d{i}"), (10000 - i) * MIB))
            .chain(std::iter::once(dir_row(r"Q:\Target", 6500 * MIB)))
            .collect();
        assert_eq!(rec(&mut state, fourth), CaptureOutcome::ReportProduced);
        let report4 = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert!(!report4.baseline_truncated);
        assert_eq!(report4.growth_total, 500 * MIB);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn volume_swap_and_missing_identity_safe_degrade() {
        let (mut state, file) = temp_state("volume");
        let c = r"Q:\";
        let with_volume = |id: u32| {
            let mut ev = full_evidence();
            ev.volume = Some(VolumeId::new(
                id,
                format!("11111111-2222-3333-4444-{id:012x}"),
            ));
            ev
        };
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    100,
                    &[(r"Q:\A", 2 * GIB)]
                ),
                with_volume(1)
            ),
            CaptureOutcome::BaselineEstablished
        );
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[(r"Q:\A", 3 * GIB)]
                ),
                with_volume(2)
            ),
            CaptureOutcome::BaselineEstablished,
            "same drive letter on another volume must rebuild baseline"
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert!(scope.report.is_none());
        assert_eq!(scope.volume, with_volume(2).volume);
        assert_eq!(scope.baseline_at, 200);
        assert_eq!(
            state.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    300,
                    &[(r"Q:\A", 4 * GIB)]
                ),
                with_volume(2)
            ),
            CaptureOutcome::ReportProduced
        );
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert_eq!((report.from_at, report.to_at), (200, 300));
        assert_eq!(report.growth_total, GIB);

        // Persisted volume identity survives restart; a different volume rebuilds.
        let mut reopened = GrowthState::with_file(file.clone());
        assert_eq!(
            reopened.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    400,
                    &[(r"Q:\A", 5 * GIB)]
                ),
                with_volume(3)
            ),
            CaptureOutcome::BaselineEstablished
        );
        let scope = reopened
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert!(scope.report.is_none());
        assert_eq!(scope.volume, with_volume(3).volume);

        // Missing identity (network/unknown volume) never compares across scans.
        let (mut unknown, other) = temp_state("volume-none");
        let no_volume = ScanEvidence {
            deep_complete: true,
            ..Default::default()
        };
        assert_eq!(
            unknown.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    100,
                    &[(r"Q:\A", 2 * GIB)]
                ),
                no_volume.clone()
            ),
            CaptureOutcome::BaselineEstablished
        );
        assert_eq!(
            unknown.record_scan_with_evidence(
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[(r"Q:\A", 3 * GIB)]
                ),
                no_volume
            ),
            CaptureOutcome::BaselineEstablished
        );
        assert!(
            unknown
                .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
                .unwrap()
                .report
                .is_none()
        );
        cleanup(&file);
        cleanup(&other);
    }

    #[core::prelude::v1::test]
    fn stale_out_of_order_scan_cannot_rewind_newer_baseline_or_partial_time() {
        let (mut state, file) = temp_state("stale");
        let c = r"Q:\";
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    100,
                    &[(r"Q:\A", 2 * GIB)]
                )
            ),
            CaptureOutcome::BaselineEstablished
        );
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    300,
                    &[(r"Q:\A", 4 * GIB)]
                )
            ),
            CaptureOutcome::ReportProduced
        );
        let newer_report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .clone();
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[(r"Q:\A", 8 * GIB)]
                )
            ),
            CaptureOutcome::StaleRejected
        );
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    300,
                    &[(r"Q:\A", 9 * GIB)]
                )
            ),
            CaptureOutcome::StaleRejected
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(scope.baseline_at, 300);
        assert_eq!(scope.report, newer_report);
        assert_eq!(scope.report.as_ref().unwrap().growth_total, 2 * GIB);
        // Duplicate fingerprint at an older timestamp is a harmless duplicate.
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    250,
                    &[(r"Q:\A", 4 * GIB)]
                )
            ),
            CaptureOutcome::Duplicate
        );
        // A newer truncated scan only records partial_at; an older one can't overwrite it.
        let mut partial = scan(
            c,
            GrowthCaliber::Directory,
            false,
            400,
            &[(r"Q:\A", 99 * GIB)],
        );
        partial.truncated = true;
        assert_eq!(rec(&mut state, partial), CaptureOutcome::TruncatedKept);
        let mut older_partial = scan(
            c,
            GrowthCaliber::Directory,
            false,
            350,
            &[(r"Q:\A", 98 * GIB)],
        );
        older_partial.truncated = true;
        assert_eq!(
            rec(&mut state, older_partial),
            CaptureOutcome::TruncatedKept
        );
        let scope = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap();
        assert_eq!(scope.baseline_at, 300);
        assert_eq!(scope.partial_at, Some(400));
        assert_eq!(scope.report, newer_report);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn rename_is_moved_not_growth_and_parent_offsets_child_without_overlap() {
        let (mut state, file) = temp_state("moves");
        let c = r"Q:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                100,
                &[
                    (r"Q:\Old", 2 * GIB),
                    (r"Q:\Keep", GIB),
                    (r"Q:\A", 10 * GIB),
                    (r"Q:\A\X", GIB),
                    (r"Q:\A\Y", 2 * GIB),
                    (r"Q:\A\Other", 7 * GIB),
                ],
            ),
        );
        assert_eq!(
            rec(
                &mut state,
                scan(
                    c,
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[
                        (r"Q:\Renamed", 2 * GIB),
                        (r"Q:\Keep", GIB),
                        (r"Q:\A", 15 * GIB),
                        (r"Q:\A\X", 7 * GIB),
                        (r"Q:\A\Y", GIB),
                        (r"Q:\A\Other", 7 * GIB),
                    ],
                )
            ),
            CaptureOutcome::ReportProduced
        );
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert!(report.growth.iter().all(|r| r.path != r"Q:\Renamed"));
        assert_eq!(report.moved.len(), 1);
        assert_eq!(report.moved[0].path, r"Q:\Renamed");
        assert_eq!(report.moved[0].renamed_from.as_deref(), Some(r"Q:\Old"));
        assert!(
            report.not_seen.is_empty(),
            "paired old path is not 'not seen'"
        );
        let grown: Vec<(String, i64)> = report
            .growth
            .iter()
            .map(|r| (r.path.clone(), r.delta))
            .collect();
        assert_eq!(grown, vec![(r"Q:\A".to_owned(), 5 * GIB as i64)]);
        assert!(
            report.shrunk.is_empty(),
            "child shrink is netted into kept parent A, not shown separately"
        );
        assert_eq!(report.growth_total, 5 * GIB);
        assert_eq!(report.shrink_total, 0);
        let lower: Vec<String> = report
            .growth
            .iter()
            .map(|r| r.path.to_lowercase())
            .collect();
        assert!(!lower.iter().any(|a| lower.iter().any(|b| {
            b.len() > a.len() && b.starts_with(a.as_str()) && b.as_bytes()[a.len()] == b'\\'
        })));
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn chain_keeps_top_delta_exact_instead_of_underreporting_deepest() {
        let (mut state, file) = temp_state("chain-exact");
        let c = r"Q:\";
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                100,
                &[
                    (r"Q:\A", 100 * MIB),
                    (r"Q:\A\B", 50 * MIB),
                    (r"Q:\A\B\C", 10 * MIB),
                ],
            ),
        );
        rec(
            &mut state,
            scan(
                c,
                GrowthCaliber::Directory,
                false,
                200,
                &[
                    (r"Q:\A", 200 * MIB),
                    (r"Q:\A\B", 140 * MIB),
                    (r"Q:\A\B\C", 95 * MIB),
                ],
            ),
        );
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert_eq!(report.growth.len(), 1);
        assert_eq!(report.growth[0].path, r"Q:\A");
        assert_eq!(report.growth[0].delta, 100 * MIB as i64);
        assert_eq!(report.growth_total, 100 * MIB);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn report_caps_bound_rows_and_totals_match_displayed_and_roundtrip() {
        let (mut state, file) = temp_state("caps");
        let c = r"Q:\";
        let mut first_ev = full_evidence();
        first_ev.skipped = 1;
        let mut baseline_rows: Vec<GrowthRowInput> = Vec::new();
        for i in 0..300u64 {
            baseline_rows.push(dir_row(format!(r"Q:\G{i}"), 10 * MIB));
        }
        for i in 0..150u64 {
            baseline_rows.push(dir_row(format!(r"Q:\S{i}"), 10 * MIB));
        }
        let mut first = scan(c, GrowthCaliber::Directory, false, 100, &[]);
        first.rows = baseline_rows;
        assert_eq!(
            state.record_scan_with_evidence(first, first_ev),
            CaptureOutcome::BaselineEstablished
        );
        let mut current_rows: Vec<GrowthRowInput> = Vec::new();
        for i in 0..300u64 {
            current_rows.push(dir_row(format!(r"Q:\G{i}"), 20 * MIB));
        }
        for i in 0..150u64 {
            current_rows.push(dir_row(format!(r"Q:\S{i}"), 4 * MIB));
        }
        for i in 0..60u64 {
            current_rows.push(dir_row(format!(r"Q:\N{i}"), 5 * MIB));
        }
        let mut second = scan(c, GrowthCaliber::Directory, false, 200, &[]);
        second.rows = current_rows;
        assert_eq!(rec(&mut state, second), CaptureOutcome::ReportProduced);
        let report = state
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert_eq!(report.growth.len(), MAX_GROWTH_ROWS);
        assert_eq!(report.shrunk.len(), MAX_SHRUNK_ROWS);
        assert_eq!(report.first_seen.len(), MAX_FIRST_SEEN_ROWS);
        assert!(report.growth_truncated);
        assert!(report.shrunk_truncated);
        assert_eq!(
            report.growth_total,
            report
                .growth
                .iter()
                .map(|r| r.delta.max(0) as u64)
                .sum::<u64>()
        );
        assert_eq!(
            report.shrink_total,
            report
                .shrunk
                .iter()
                .map(|r| r.delta.min(0).unsigned_abs())
                .sum::<u64>()
        );
        assert!(report.first_seen.iter().all(|r| r.delta == 0));
        let mut reopened = GrowthState::with_file(file.clone());
        let persisted = reopened
            .scope_for(Some(Path::new(c)), Some(GrowthCaliber::Directory), false)
            .unwrap()
            .report
            .unwrap();
        assert_eq!(persisted, report);
        cleanup(&file);
    }

    #[core::prelude::v1::test]
    fn legacy_v1_baseline_without_volume_or_coverage_rebuilds_safely() {
        let (state, file) = temp_state("legacy");
        drop(state);
        let legacy = serde_json::json!({
            "version": 1,
            "scopes": [{
                "key": r"q:\|directory|0",
                "root": r"Q:\",
                "caliber": "directory",
                "admin": false,
                "baseline_at": 100,
                "baseline_truncated": false,
                "partial_at": null,
                "baseline": [[r"q:\old", r"Q:\Old", 2 * GIB]],
                "report": {
                    "from_at": 50,
                    "to_at": 100,
                    "growth_total": 0,
                    "shrink_total": 0,
                    "growth": [],
                    "shrunk": [],
                    "not_seen": []
                }
            }]
        });
        fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let mut opened = GrowthState::with_file(file.clone());
        let scope = opened
            .scope_for(
                Some(Path::new(r"Q:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        assert!(opened.load_error.is_none());
        assert_eq!(scope.baseline_at, 100);
        assert!(scope.volume.is_none());
        assert!(!scope.baseline_direct_complete);
        assert!(!scope.baseline_deep_complete);
        let old_report = scope.report.clone().unwrap();
        assert!(old_report.first_seen.is_empty() && old_report.moved.is_empty());

        // Old baseline has no volume identity: first new scan safely rebuilds, no report.
        assert_eq!(
            rec(
                &mut opened,
                scan(
                    r"Q:\",
                    GrowthCaliber::Directory,
                    false,
                    200,
                    &[(r"Q:\Old", 2 * GIB)]
                )
            ),
            CaptureOutcome::BaselineEstablished
        );
        let scope = opened
            .scope_for(
                Some(Path::new(r"Q:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap();
        assert!(scope.report.is_none());
        assert_eq!(scope.baseline_at, 200);
        assert_eq!(scope.volume, full_evidence().volume);
        assert_eq!(
            rec(
                &mut opened,
                scan(
                    r"Q:\",
                    GrowthCaliber::Directory,
                    false,
                    300,
                    &[(r"Q:\Old", 3 * GIB)]
                )
            ),
            CaptureOutcome::ReportProduced
        );
        let report = opened
            .scope_for(
                Some(Path::new(r"Q:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .unwrap()
            .report
            .unwrap();
        assert_eq!(report.growth_total, GIB);
        cleanup(&file);
    }
}
