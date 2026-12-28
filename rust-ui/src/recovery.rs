//! 本应用回收记录与单项还原（GPUI 二进制 crate 根模块）。
//!
//! 记录只写入本机配置目录（与白名单 `keep-list.json` 同隔离方式），从不上传
//! 路径或内容。还原只走系统回收站文件夹的受支持 Shell 接口
//! （`IFileOperation::MoveItem`），一次只处理用户明确点中的同一个回收项，
//! 并在事后验证「原位置已出现且回收站指纹项已消失」才报告成功。
use dashao_huo::tr;
use gpui_kit::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, FILETIME, PROPERTYKEY, S_OK},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            BHID_EnumItems, COPYENGINE_S_DONT_PROCESS_CHILDREN, FMTID_Displaced, FMTID_Storage,
            FOF_NO_CONNECTED_ELEMENTS, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOFX_EARLYFAILURE,
            FOLDERID_RecycleBinFolder, FileOperation, IEnumShellItems, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, IShellItem2,
            KF_FLAG_DEFAULT, PID_DISPLACED_DATE, PID_DISPLACED_FROM, SHCreateItemFromParsingName,
            SHGetKnownFolderItem, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, TSF_RENAME_EXIST,
        },
    },
    core::{HRESULT, Interface, PCWSTR, PWSTR, Ref},
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

const MAX_RECORDS: usize = 500;
const ENUM_CAP: usize = 8192;
/// 仅对“本次清理刚产生”的记录做首轮 Shell 项绑定：回收项必须新鲜地落在
/// 记录时刻前 5 分钟内，且路径/名称/类型/容量唯一吻合才写入实际承载路径
/// （$R...）与指纹。旧记录、重启后记录不靠时间窗猜测补指纹。
const FRESH_BIND_WINDOW_SECS: i64 = 300;
const CLOCK_SKEW_SECS: i64 = 5;
const FROM: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Displaced,
    pid: PID_DISPLACED_FROM,
};
const DELETED: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Displaced,
    pid: PID_DISPLACED_DATE,
};
const SIZE_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Storage,
    pid: 12,
};
/// System.FileAttributes (FMTID_Storage, 13)：含目录位 0x10 时为文件夹。
const ATTRS_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: FMTID_Storage,
    pid: 13,
};

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 本地时间到分钟；记录行需要区分同一天内同路径的多次删除。
pub(crate) fn fmt_time(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "—".into();
    }
    let time = UNIX_EPOCH + Duration::from_secs(unix_secs as u64);
    chrono::DateTime::<chrono::Local>::from(time)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("r{}-{nanos:x}-{n:x}", std::process::id())
}

// ---------------------------------------------------------------------------
// 记录
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewRecord {
    pub(crate) original_path: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
    pub(crate) size_complete: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub(crate) id: String,
    pub(crate) original_path: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
    pub(crate) size_complete: bool,
    /// 本应用执行回收并确认成功的时刻（unix 秒）。
    pub(crate) deleted_at: i64,
    /// 回收后在回收站枚举到的同项删除时刻（指纹）；无则还原匹配走时间窗规则。
    pub(crate) bin_deleted_at: Option<i64>,
    /// 指纹项的回收站容量（仅文件参与校验，文件夹仅展示）。
    pub(crate) bin_size: Option<u64>,
    /// 绑定的 Shell 实际承载路径（SIGDN_FILESYSPATH，$R...）；身份主键。
    pub(crate) bin_path: Option<String>,
    pub(crate) restored_at: Option<i64>,
}

impl Record {
    pub(crate) fn from_new(new: NewRecord) -> Self {
        let name = new
            .original_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or(new.name);
        Self {
            id: new_id(),
            original_path: new.original_path,
            name,
            is_dir: new.is_dir,
            size: new.size,
            size_complete: new.size_complete,
            deleted_at: now_unix(),
            bin_deleted_at: None,
            bin_size: None,
            bin_path: None,
            restored_at: None,
        }
    }
    pub(crate) fn restored(&self) -> bool {
        self.restored_at.is_some()
    }
    pub(crate) fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "originalPath": self.original_path.to_string_lossy(),
            "name": self.name,
            "isDir": self.is_dir,
            "size": self.size,
            "sizeComplete": self.size_complete,
            "deletedAt": self.deleted_at,
            "binDeletedAt": self.bin_deleted_at,
            "binSize": self.bin_size,
            "binPath": self.bin_path,
            "restoredAt": self.restored_at,
        })
    }
    fn from_value(row: &Value) -> Option<Self> {
        let text = row.get("originalPath")?.as_str()?;
        let path = PathBuf::from(text);
        let file_name = path.file_name()?.to_string_lossy().into_owned();
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&file_name)
            .to_owned();
        if !path.is_absolute() || path.parent().is_none() || name != file_name {
            return None;
        }
        Some(Self {
            id: row
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(new_id),
            original_path: path,
            name,
            is_dir: row.get("isDir").and_then(Value::as_bool)?,
            size: row.get("size").and_then(Value::as_u64)?,
            size_complete: row
                .get("sizeComplete")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            deleted_at: row.get("deletedAt").and_then(Value::as_i64)?,
            bin_deleted_at: row.get("binDeletedAt").and_then(Value::as_i64),
            bin_size: row.get("binSize").and_then(Value::as_u64),
            bin_path: row
                .get("binPath")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && Path::new(s).is_absolute())
                .map(str::to_owned),
            restored_at: row.get("restoredAt").and_then(Value::as_i64),
        })
    }
    /// 还原请求：记录的指纹优先，文件容量完整时参与校验。
    pub(crate) fn restore_request(&self) -> RestoreRequest {
        RestoreRequest {
            original_path: self.original_path.clone(),
            expected_payload: self.bin_path.clone(),
            expected_is_dir: Some(self.is_dir),
            record_deleted: Some(self.deleted_at),
            fingerprint_deleted: self.bin_deleted_at,
            expected_file_size: if self.size_complete && !self.is_dir {
                Some(self.size)
            } else {
                None
            },
        }
    }
}

pub(crate) fn journal_path() -> Result<PathBuf, String> {
    let dir = match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir.trim()),
        Err(env::VarError::NotUnicode(_)) => return Err(tr!("配置目录路径无效").into()),
        _ => env::var_os("APPDATA")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .ok_or(tr!("找不到本机配置目录，回收记录无法保存"))?
            .join("DashaoHuo"),
    };
    Ok(dir.join("recovery-records.json"))
}

/// 读取本机记录；文件缺失=空记录，格式损坏=错误（不覆盖原文件）。
pub(crate) fn load_journal(path: &Path) -> Result<Vec<Record>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(tr!("无法读取回收记录：{}", e)),
    };
    let invalid = tr!("回收记录格式异常，原文件已保留");
    let rows: Vec<Value> = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| invalid.to_owned())?;
    let mut records: Vec<Record> = rows.iter().filter_map(Record::from_value).collect();
    records.sort_by_key(|r| std::cmp::Reverse(r.deleted_at));
    records.truncate(MAX_RECORDS);
    Ok(records)
}

fn trim_records(records: &mut Vec<Record>) {
    records.sort_by_key(|r| std::cmp::Reverse(r.deleted_at));
    records.truncate(MAX_RECORDS);
}

/// 原子发布：唯一临时文件写满并刷盘后 rename 覆盖（与白名单同一模式）；
/// 失败清临时文件并报错，调用方保留内存中的记录等待下次保存。
pub(crate) fn save_journal(path: &Path, records: &[Record]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| tr!("无法创建回收记录目录：{}", e))?;
    }
    let text = serde_json::to_string(&records.iter().map(Record::to_value).collect::<Vec<_>>())
        .map_err(|_| tr!("回收记录内容无法生成").to_owned())?;
    let stamp = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("json.tmp{}-{stamp}", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    written.map_err(|e| {
        let _ = fs::remove_file(&temp);
        tr!("无法保存回收记录：{}", e)
    })
}

// ---------------------------------------------------------------------------
// 路径规范化与存在性（纯本地元数据，不读文件内容）
// ---------------------------------------------------------------------------

/// 文件夹相等比较键：统一斜杠、去尾分隔、忽略大小写。
pub(crate) fn folder_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    text.trim_end_matches('\\').to_lowercase()
}

pub(crate) fn name_key(name: &str) -> String {
    name.to_lowercase()
}

fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(crate) fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 原文件夹可安全落位：本身是目录且祖先链无链接（与回收侧同一口径）。
pub(crate) fn parent_is_real_dir(parent: &Path) -> bool {
    let mut ancestors = parent.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    ancestors
        .iter()
        .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !is_link(&m)))
}

/// 盘符是否为本机固定磁盘（离线/移动盘无回收站落位语义，直接停手）。
fn fixed_drive(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    let [letter, b':', b'\\' | b'/', ..] = bytes else {
        return false;
    };
    if !letter.is_ascii_alphabetic() {
        return false;
    }
    let root = [
        u16::from(letter.to_ascii_uppercase()),
        b':' as u16,
        b'\\' as u16,
        0,
    ];
    // SAFETY: root 是 NUL 结尾的盘根字符串。
    let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
    drive_type == 3
}

// ---------------------------------------------------------------------------
// 回收站现有项与匹配器
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveItem {
    pub(crate) name: String,
    /// 被删时的原文件夹；Shell 未给出时为 None（只能展示，不能应用内还原）。
    pub(crate) folder: Option<String>,
    /// Shell 给出的回收站实际承载路径（$R...），用于唯一绑定本次还原目标。
    pub(crate) payload: Option<String>,
    pub(crate) deleted_unix: Option<i64>,
    pub(crate) size: Option<u64>,
    pub(crate) is_dir: Option<bool>,
    /// 加载时计算：原位置是否已有同名项、原文件夹是否可落位。
    pub(crate) dest_exists: bool,
    pub(crate) parent_real: bool,
}

impl LiveItem {
    pub(crate) fn original_path(&self) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        let path = Path::new(folder).join(&self.name);
        if path.is_absolute() && path.parent().is_some() {
            Some(path)
        } else {
            None
        }
    }
    pub(crate) fn system_key(&self) -> SystemKey {
        SystemKey {
            folder: folder_key(&PathBuf::from(self.folder.clone().unwrap_or_default())),
            name: name_key(&self.name),
            deleted: self.deleted_unix,
            size: self.size,
            is_dir: self.is_dir,
            payload: self.payload.as_deref().map(|p| folder_key(Path::new(p))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SystemKey {
    pub(crate) folder: String,
    pub(crate) name: String,
    pub(crate) deleted: Option<i64>,
    pub(crate) size: Option<u64>,
    pub(crate) is_dir: Option<bool>,
    pub(crate) payload: Option<String>,
}

/// 一次还原的识别口径。系统项还原走指纹精确匹配（deleted 即指纹时刻）；
/// 应用记录有指纹用指纹，无指纹用记录时刻时间窗。
#[derive(Clone, Debug)]
pub(crate) struct RestoreRequest {
    pub(crate) original_path: PathBuf,
    /// 必须匹配的回收站实际承载路径（$R...）；缺失时不得自动还原。
    pub(crate) expected_payload: Option<String>,
    pub(crate) expected_is_dir: Option<bool>,
    #[allow(dead_code)]
    pub(crate) record_deleted: Option<i64>,
    pub(crate) fingerprint_deleted: Option<i64>,
    /// 仅文件且容量完整时非空；文件夹不以容量校验（口径不稳定）。
    pub(crate) expected_file_size: Option<u64>,
}

impl RestoreRequest {
    pub(crate) fn for_system(item: &LiveItem) -> Option<Self> {
        let original_path = item.original_path()?;
        let expected_payload = item.payload.clone()?;
        Some(Self {
            original_path,
            expected_payload: Some(expected_payload),
            expected_is_dir: item.is_dir,
            record_deleted: item.deleted_unix,
            fingerprint_deleted: item.deleted_unix,
            expected_file_size: if item.is_dir == Some(false) {
                item.size
            } else {
                None
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Match {
    Unique(usize),
    None,
    Ambiguous,
    /// 有同名候选，但缺少可验证的 Shell 身份绑定，不能自动还原。
    Unverified,
}

fn is_dir_compatible(expected: Option<bool>, actual: Option<bool>) -> bool {
    match (expected, actual) {
        (Some(e), Some(a)) => e == a,
        (_, None) => true,
        (None, Some(_)) => true,
    }
}

fn narrow_by_exact_dir(candidates: &[usize], items: &[LiveItem], req: &RestoreRequest) -> Match {
    if candidates.len() == 1 {
        return Match::Unique(candidates[0]);
    }
    if candidates.is_empty() {
        return Match::None;
    }
    if let Some(expected) = req.expected_is_dir {
        let exact: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&i| items[i].is_dir == Some(expected))
            .collect();
        if exact.len() == 1 {
            return Match::Unique(exact[0]);
        }
    }
    Match::Ambiguous
}

fn size_matches(req: &RestoreRequest, item: &LiveItem) -> bool {
    match req.expected_file_size {
        Some(size) => item.size.is_none_or(|s| s == size),
        None => true,
    }
}

/// 纯匹配器：身份以 Shell 实际承载路径（$R...）为准，并要求指纹/容量吻合。
/// 没有绑定路径的旧记录即使时间窗±1h、同名、同大小且只剩唯一候选，也只报
/// Unverified，不猜测、不自动还原；避免同路径两次回收时把旧记录指到新对象。
pub(crate) fn select_candidate(req: &RestoreRequest, items: &[LiveItem]) -> Match {
    let Some(parent) = req.original_path.parent() else {
        return Match::None;
    };
    let Some(file_name) = req.original_path.file_name() else {
        return Match::None;
    };
    let parent_key = folder_key(parent);
    let want_name = name_key(&file_name.to_string_lossy());
    let stage1: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.folder
                .as_ref()
                .is_some_and(|f| folder_key(Path::new(f)) == parent_key)
                && name_key(&item.name) == want_name
                && is_dir_compatible(req.expected_is_dir, item.is_dir)
        })
        .map(|(i, _)| i)
        .collect();
    if stage1.is_empty() {
        return Match::None;
    }
    if let Some(expected_payload) = req.expected_payload.as_deref() {
        let want_payload = folder_key(Path::new(expected_payload));
        let exact: Vec<usize> = stage1
            .iter()
            .copied()
            .filter(|&i| {
                let item = &items[i];
                item.payload
                    .as_deref()
                    .is_some_and(|p| folder_key(Path::new(p)) == want_payload)
                    && req
                        .fingerprint_deleted
                        .is_none_or(|fp| item.deleted_unix == Some(fp))
                    && size_matches(req, item)
            })
            .collect();
        if exact.is_empty() {
            return Match::None;
        }
        return narrow_by_exact_dir(&exact, items, req);
    }
    // 无实际承载路径：只有“可能同名”的证据，不能证明是同一次删除。
    if let Some(fp) = req.fingerprint_deleted {
        let exact: Vec<usize> = stage1
            .iter()
            .copied()
            .filter(|&i| items[i].deleted_unix == Some(fp) && size_matches(req, &items[i]))
            .collect();
        if exact.is_empty() {
            return Match::None;
        }
    }
    Match::Unverified
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Restored,
    Available,
    DestinationHere,
    ParentGone,
    Ambiguous,
    Unverified,
    Gone,
}

pub(crate) fn availability(
    record: &Record,
    items: &[LiveItem],
    dest_exists: bool,
    parent_real: bool,
) -> Availability {
    if record.restored() {
        return Availability::Restored;
    }
    match select_candidate(&record.restore_request(), items) {
        Match::Unique(_) if dest_exists => Availability::DestinationHere,
        Match::Unique(_) if !parent_real => Availability::ParentGone,
        Match::Unique(_) => Availability::Available,
        Match::Ambiguous => Availability::Ambiguous,
        Match::Unverified => Availability::Unverified,
        Match::None => Availability::Gone,
    }
}

// ---------------------------------------------------------------------------
// 还原执行（专用 STA 工作线程内调用；一次一项）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) enum RestoreError {
    InvalidPath,
    DestinationExists,
    ParentMissing,
    DriveOffline,
    NotFound,
    Ambiguous,
    Unverified,
    AccessDenied,
    BinUnavailable(String),
    Rejected(String),
    Uncertain(String),
    Generic(u32),
}

impl RestoreError {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::InvalidPath => tr!("该记录的原路径无效，无法还原。").into(),
            Self::DestinationExists => {
                tr!("原位置已有同名项目，已停止还原，不会覆盖。可打开系统回收站核对。").into()
            }
            Self::ParentMissing => {
                tr!("原文件夹已不存在或不是真实目录，已停止还原。可打开系统回收站处理。").into()
            }
            Self::DriveOffline => {
                tr!("原路径所在磁盘当前不可用（离线或非固定磁盘），已停止还原。").into()
            }
            Self::NotFound => {
                tr!("回收站中没有与该记录匹配的项目（可能已清空，或为另一次删除），未做任何更改。")
                    .into()
            }
            Self::Ambiguous => {
                tr!("回收站中有多个无法安全区分的同名项目，已停止还原，请打开系统回收站选择。")
                    .into()
            }
            Self::Unverified => {
                tr!("无法安全确认回收站中的同一项（缺少可验证的绑定），未做任何更改；请在系统回收站中处理。")
                    .into()
            }
            Self::AccessDenied => {
                tr!("没有权限还原该项目，已停止，未做其他更改。可打开系统回收站以管理员身份处理。")
                    .into()
            }
            Self::BinUnavailable(msg) => msg.clone(),
            Self::Rejected(msg) => msg.clone(),
            Self::Uncertain(msg) => msg.clone(),
            Self::Generic(hr) => {
                tr!(
                    "还原未成功（0x{}），未确认有更改，请打开系统回收站核对。",
                    format!("{hr:08X}")
                )
            }
        }
    }
    /// 是否应在界面上附带「打开系统回收站」兜底入口。
    #[allow(dead_code)]
    pub(crate) fn offer_system_bin(&self) -> bool {
        true
    }
    /// 失败没有自行确定相关行状态（目的地冲突/父目录缺失/已不在回收站
    /// 会由状态同步直接反映），需让同一项的相关行也暂停操作并保留拒绝
    /// 原因，直到用户刷新重新核验。
    pub(crate) fn blocks_related_restore(&self) -> bool {
        !matches!(
            self,
            Self::DestinationExists | Self::ParentMissing | Self::NotFound
        )
    }
}

fn map_hr(hr: HRESULT) -> RestoreError {
    match hr.0 as u32 {
        0x8027_0029..=0x8027_002c => RestoreError::DestinationExists,
        0x8007_0005 | 0x8027_0021 | 0x8027_0022 => RestoreError::AccessDenied,
        0x8007_0002 | 0x8007_0003 | 0x8027_0035 => RestoreError::NotFound,
        0x8007_000f | 0x8007_0015 => RestoreError::DriveOffline,
        0x8027_0001 => RestoreError::Uncertain(
            tr!("还原被取消或未完成，请核对原位置与系统回收站，再决定是否重试。").into(),
        ),
        other => RestoreError::Generic(other),
    }
}

struct Apartment;
impl Apartment {
    fn start() -> Result<Self, String> {
        // SAFETY: 与启动守卫同线程存活到全部接口释放。
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| tr!("无法启动系统还原操作：{}", e))?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: 与成功的 CoInitializeEx 一一配对。
        unsafe { CoUninitialize() };
    }
}

fn deletion_time(raw: FILETIME) -> Option<i64> {
    let ticks = u64::from(raw.dwHighDateTime) << 32 | u64::from(raw.dwLowDateTime);
    let seconds = (ticks / 10_000_000).checked_sub(11_644_473_600)?;
    i64::try_from(seconds).ok()
}

// SAFETY: Shell 返回的字符串为调用方拥有，读取后释放一次。
unsafe fn take_text(raw: PWSTR) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let text = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

fn display_name(raw: &str) -> Option<String> {
    Path::new(raw).file_name()?.to_str().map(str::to_owned)
}

fn read_meta(item: &IShellItem) -> Option<LiveItem> {
    let item2 = item.cast::<IShellItem2>().ok()?;
    // SAFETY: 均在当前 STA 内调用；返回字符串释放一次。
    unsafe {
        let folder = item2.GetString(&FROM).ok().and_then(|raw| take_text(raw));
        let raw_name = take_text(item2.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?)?;
        let name = display_name(&raw_name)?;
        let payload = take_text(
            item2
                .GetDisplayName(SIGDN_FILESYSPATH)
                .ok()
                .unwrap_or(PWSTR::null()),
        );
        let is_dir = item2
            .GetUInt32(&ATTRS_KEY)
            .ok()
            .filter(|v| *v != 0)
            .map(|v| v & 0x10 != 0)
            .or_else(|| {
                payload
                    .as_deref()
                    .and_then(|p| fs::symlink_metadata(p).ok())
                    .map(|m| m.is_dir())
            });
        Some(LiveItem {
            name,
            folder,
            payload,
            deleted_unix: item2.GetFileTime(&DELETED).ok().and_then(deletion_time),
            size: item2.GetUInt64(&SIZE_KEY).ok().filter(|&n| n != u64::MAX),
            is_dir,
            dest_exists: false,
            parent_real: false,
        })
    }
}

fn enumerate_inner(retain: bool) -> Result<Vec<(LiveItem, Option<IShellItem>)>, String> {
    let bin: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|_| tr!("无法连接系统回收站"))?;
    let items: IEnumShellItems = unsafe { bin.BindToHandler(None, &BHID_EnumItems) }
        .map_err(|_| tr!("无法读取回收站明细"))?;
    let mut rows = Vec::new();
    for _ in 0..ENUM_CAP {
        let mut slot = [None];
        // SAFETY: 一元素请求允许 pceltFetched 为空；S_FALSE 时槽位为空。
        unsafe { items.Next(&mut slot, None) }.map_err(|_| tr!("读取回收站中断，请稍后重试"))?;
        let [Some(item)] = slot else { break };
        if let Some(meta) = read_meta(&item) {
            rows.push((meta, retain.then_some(item)));
        }
    }
    rows.sort_by_key(|(row, _)| std::cmp::Reverse(row.deleted_unix));
    Ok(rows)
}

/// 列出系统回收站现有项（全部卷）。仅元数据，不读取被删内容。
pub(crate) fn enumerate_bin() -> Result<Vec<LiveItem>, String> {
    let _sta = Apartment::start()?;
    Ok(enumerate_inner(false)?
        .into_iter()
        .map(|(meta, _)| meta)
        .collect())
}

#[derive(Default)]
struct RestoreOutcome {
    accepted: AtomicBool,
    moved: AtomicBool,
    rejection: OnceLock<String>,
    failure: OnceLock<HRESULT>,
}

impl RestoreOutcome {
    fn reject(&self, why: String) -> windows::core::Result<()> {
        let _ = self.rejection.set(why);
        Err(E_ACCESSDENIED.into())
    }
    fn record(&self, hr: HRESULT) {
        if !matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN) {
            let _ = self.failure.set(hr);
        }
    }
}

#[windows::core::implement(IFileOperationProgressSink)]
struct RestoreSink {
    expected_parent: PathBuf,
    expected_name: String,
    expected_payload: String,
    outcome: Arc<RestoreOutcome>,
}

fn item_display_path(item: &IShellItem) -> Option<String> {
    // SAFETY: 返回的是调用方拥有的字符串，读取后释放。
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
    unsafe { take_text(raw) }
}

fn item_original_folder(item: &IShellItem) -> Option<String> {
    let item2 = item.cast::<IShellItem2>().ok()?;
    // SAFETY: 返回字符串为调用方所有，读取后释放一次。
    unsafe { item2.GetString(&FROM).ok().and_then(|raw| take_text(raw)) }
}

impl IFileOperationProgressSink_Impl for RestoreSink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hr: HRESULT) -> windows::core::Result<()> {
        self.outcome.record(hr);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        let _ = self
            .outcome
            .reject(tr!("还原操作试图删除其它项目，已停止").to_string());
        Err(E_ACCESSDENIED.into())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        hr: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.outcome.record(hr);
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        let _ = self
            .outcome
            .reject(tr!("还原操作试图改名，已停止，不会还原到其它名称").to_string());
        Err(E_ACCESSDENIED.into())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.outcome.record(hr);
        Ok(())
    }
    fn PreMoveItem(
        &self,
        flags: u32,
        item: Ref<IShellItem>,
        dest_folder: Ref<IShellItem>,
        new_name: &PCWSTR,
    ) -> windows::core::Result<()> {
        // 实测 Shell 从回收站 MoveItem 时，即使目的地不存在，PreMoveItem 的
        // flags 也固定包含 TSF_OVERWRITE_EXIST（本机 0x232），不能单凭该位
        // 拒绝正常还原。覆盖防护由原路径 path_exists 双重检查与 PostMoveItem
        // 最终位置核对承担；自动改名位 TSF_RENAME_EXIST 仍拒绝。
        if flags & TSF_RENAME_EXIST.0 as u32 != 0 {
            return self
                .outcome
                .reject(tr!("系统试图覆盖原位置已有项目或自动改名，已停止还原").to_string());
        }
        let Some(item) = item.as_ref() else {
            return self
                .outcome
                .reject(tr!("系统处理的项目无法核对，已停止还原").to_string());
        };
        let Some(dest) = dest_folder.as_ref() else {
            return self
                .outcome
                .reject(tr!("系统给出的还原位置无法核对，已停止还原").to_string());
        };
        let expected = self.expected_parent.join(&self.expected_name);
        if path_exists(&expected) {
            return self.outcome.reject(
                tr!("原位置已有同名项目，已停止还原，不会覆盖。可打开系统回收站核对。").to_string(),
            );
        }
        if !parent_is_real_dir(&self.expected_parent) {
            return self.outcome.reject(
                tr!("原文件夹已不存在或不是真实目录，已停止还原。可打开系统回收站处理。")
                    .to_string(),
            );
        }
        if !fixed_drive(&expected) {
            return self.outcome.reject(
                tr!("原路径所在磁盘当前不可用（离线或非固定磁盘），已停止还原。").to_string(),
            );
        }
        let dest_ok = item_display_path(dest)
            .is_some_and(|p| folder_key(Path::new(&p)) == folder_key(&self.expected_parent));
        if !dest_ok {
            return self
                .outcome
                .reject(tr!("系统给出的还原位置与记录的原路径不一致，已停止还原").to_string());
        }
        let payload_ok = item_display_path(item).is_some_and(|p| {
            folder_key(Path::new(&p)) == folder_key(Path::new(&self.expected_payload))
        });
        let folder_ok = item_original_folder(item)
            .is_some_and(|f| folder_key(Path::new(&f)) == folder_key(&self.expected_parent));
        if !payload_ok || !folder_ok {
            return self
                .outcome
                .reject(tr!("系统处理的项目与已确认的回收项不一致，已停止还原").to_string());
        }
        // SAFETY: new_name 是 Shell 给出的以 NUL 结尾字符串（可为 null）。
        let renamed = if new_name.is_null() {
            None
        } else {
            unsafe { new_name.to_string() }.ok()
        };
        if let Some(name) = renamed.filter(|s| !s.is_empty())
            && !name.eq_ignore_ascii_case(&self.expected_name)
        {
            return self
                .outcome
                .reject(tr!("系统试图把项目还原为其它名称，已停止还原").to_string());
        }
        // SAFETY: 返回字符串读取后释放。
        let shell_name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }
            .ok()
            .and_then(|raw| unsafe { take_text(raw) })
            .and_then(|raw| display_name(&raw));
        if !shell_name.is_some_and(|n| n.eq_ignore_ascii_case(&self.expected_name)) {
            return self
                .outcome
                .reject(tr!("系统处理的项目与已确认的回收项不一致，已停止还原").to_string());
        }
        if self.outcome.accepted.swap(true, Ordering::Relaxed) {
            return self
                .outcome
                .reject(tr!("还原操作涉及多个项目，已停止").to_string());
        }
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        new_item: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.outcome.record(hr);
        if matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN) {
            let expected = self.expected_parent.join(&self.expected_name);
            let placed = new_item.as_ref().is_some_and(|item| {
                item_display_path(item)
                    .is_some_and(|p| folder_key(Path::new(&p)) == folder_key(&expected))
            });
            if placed {
                self.outcome.moved.store(true, Ordering::Relaxed);
            } else if let Some(why) = self.outcome.rejection.get() {
                let _ = why;
            } else {
                let _ = self
                    .outcome
                    .rejection
                    .set(tr!("系统报告的还原位置与原路径不一致，已停止并标记为待核对").to_string());
            }
        }
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        let _ = self
            .outcome
            .reject(tr!("还原操作试图复制项目，已停止").to_string());
        Err(E_ACCESSDENIED.into())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.outcome.record(hr);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        let _ = self
            .outcome
            .reject(tr!("还原操作试图新建项目，已停止").to_string());
        Err(E_ACCESSDENIED.into())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        hr: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.outcome.record(hr);
        Ok(())
    }
}

/// 还原单个已确认回收项到其原路径；成功仅在双重验证通过后返回。
/// 必须在非 UI 工作线程调用（内部初始化独立 STA）。
pub(crate) fn restore_blocking(req: &RestoreRequest) -> Result<(), RestoreError> {
    let catch = catch_unwind(AssertUnwindSafe(|| restore_inner(req)));
    match catch {
        Ok(result) => result,
        Err(_) => Err(RestoreError::Uncertain(
            tr!("还原过程异常中断，是否已还原无法确认，请核对原位置与系统回收站，不要重复还原。")
                .into(),
        )),
    }
}

fn restore_inner(req: &RestoreRequest) -> Result<(), RestoreError> {
    let Some(parent) = req.original_path.parent().map(Path::to_path_buf) else {
        return Err(RestoreError::InvalidPath);
    };
    let Some(file_name) = req.original_path.file_name() else {
        return Err(RestoreError::InvalidPath);
    };
    let expected_name = file_name.to_string_lossy().into_owned();
    let Some(expected_payload) = req.expected_payload.clone() else {
        return Err(RestoreError::Unverified);
    };
    if !fixed_drive(&req.original_path) {
        return Err(RestoreError::DriveOffline);
    }
    // 先本地核对：已存在同名项立刻停手（sink 内还有竞态兜底）。
    if path_exists(&req.original_path) {
        return Err(RestoreError::DestinationExists);
    }
    if !parent_is_real_dir(&parent) {
        return Err(RestoreError::ParentMissing);
    }
    let _sta = Apartment::start().map_err(RestoreError::BinUnavailable)?;
    let mut held = enumerate_inner(true).map_err(RestoreError::BinUnavailable)?;
    let metas: Vec<LiveItem> = held.iter().map(|(m, _)| m.clone()).collect();
    let index = match select_candidate(req, &metas) {
        Match::Unique(i) => i,
        Match::None => return Err(RestoreError::NotFound),
        Match::Ambiguous => return Err(RestoreError::Ambiguous),
        Match::Unverified => return Err(RestoreError::Unverified),
    };
    let (selected_meta, selected_item) = held
        .get_mut(index)
        .and_then(|(m, item)| item.as_ref().map(|it| (m.clone(), it.clone())))
        .ok_or(RestoreError::NotFound)?;
    let selected_payload_ok = selected_meta
        .payload
        .as_deref()
        .is_some_and(|p| folder_key(Path::new(p)) == folder_key(Path::new(&expected_payload)));
    if !selected_payload_ok {
        return Err(RestoreError::NotFound);
    }
    let outcome = Arc::new(RestoreOutcome::default());
    let sink: IFileOperationProgressSink = RestoreSink {
        expected_parent: parent.clone(),
        expected_name: expected_name.clone(),
        expected_payload: expected_payload.clone(),
        outcome: outcome.clone(),
    }
    .into();
    let move_result = (|| -> Result<(), RestoreError> {
        // SAFETY: 路径均为 NUL 结尾宽字符串缓冲，接口与 sink 存活至操作结束。
        unsafe {
            let parent_wide: Vec<u16> = parent
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let dest: IShellItem = SHCreateItemFromParsingName(PCWSTR(parent_wide.as_ptr()), None)
                .map_err(|_| RestoreError::ParentMissing)?;
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| {
                RestoreError::BinUnavailable(tr!("无法启动系统还原操作：{}", e))
            })?;
            let flags =
                FOF_NOERRORUI | FOF_NOCONFIRMATION | FOF_NO_CONNECTED_ELEMENTS | FOFX_EARLYFAILURE;
            op.SetOperationFlags(flags)
                .map_err(|e| RestoreError::BinUnavailable(tr!("无法启动系统还原操作：{}", e)))?;
            let cookie = op
                .Advise(&sink)
                .map_err(|e| RestoreError::BinUnavailable(tr!("无法启动系统还原操作：{}", e)))?;
            let result = (|| {
                // 再次核对目的不存在/父目录真实且为固定盘后才提交（窗口期由 sink 的拒绝覆盖兜底）。
                if path_exists(&req.original_path) {
                    return Err(RestoreError::DestinationExists);
                }
                if !parent_is_real_dir(&parent) {
                    return Err(RestoreError::ParentMissing);
                }
                if !fixed_drive(&req.original_path) {
                    return Err(RestoreError::DriveOffline);
                }
                op.MoveItem(&selected_item, &dest, PCWSTR::null(), None)
                    .map_err(|e| map_hr(e.code()))?;
                // 保留原始 HRESULT：Shell 的正状态码不等于还原确认。
                let hr = (op.vtable().PerformOperations)(op.as_raw());
                outcome.record(hr);
                let aborted = op
                    .GetAnyOperationsAborted()
                    .map_err(|_| {
                        RestoreError::Uncertain(
                            tr!("系统未确认还原结果，请打开系统回收站核对。").into(),
                        )
                    })?
                    .as_bool();
                if let Some(why) = outcome.rejection.get() {
                    // 已接受过的项若被 sink 中途拒绝，Shell 可能已部分执行；
                    // 若原位置已出现按不确定处理，否则按拒绝计。
                    if path_exists(&req.original_path) {
                        return Err(RestoreError::Uncertain(tr!("还原被中途停止，但原位置已出现项目，请先核对内容再决定处理，不要重复还原。").into()));
                    }
                    return Err(RestoreError::Rejected(why.clone()));
                }
                if let Some(&hr) = outcome.failure.get() {
                    if path_exists(&req.original_path) {
                        return Err(RestoreError::Uncertain(tr!("系统报错，但原位置已出现项目，请先核对原位置与系统回收站，不要重复还原。").into()));
                    }
                    return Err(map_hr(hr));
                }
                if aborted || !outcome.accepted.load(Ordering::Relaxed) {
                    return Err(RestoreError::Uncertain(
                        tr!("系统未确认还原完成，请打开系统回收站核对该项目是否仍在其中。").into(),
                    ));
                }
                if !outcome.moved.load(Ordering::Relaxed) {
                    return Err(RestoreError::Uncertain(
                        tr!("系统未确认项目已回到原位置，请打开系统回收站核对，不要重复还原。")
                            .into(),
                    ));
                }
                Ok(())
            })();
            let _ = op.Unadvise(cookie);
            result
        }
    })();
    // 先释放全部 Shell 接口，再离开操作上下文做文件系统验证。
    drop(held);
    drop(sink);
    move_result?;
    if !path_exists(&req.original_path) {
        return Err(RestoreError::Uncertain(
            tr!("系统报告完成，但原位置没有该项目，未标记为成功，请打开系统回收站核对。").into(),
        ));
    }
    let restored_meta = fs::symlink_metadata(&req.original_path).map_err(|_| {
        RestoreError::Uncertain(
            tr!("系统报告完成，但原位置没有该项目，未标记为成功，请打开系统回收站核对。").into(),
        )
    })?;
    if is_link(&restored_meta)
        || req
            .expected_is_dir
            .is_some_and(|expected| restored_meta.is_dir() != expected)
    {
        return Err(RestoreError::Uncertain(
            tr!("还原后原位置项目类型或链接状态与记录不符，未标记为成功，请打开系统回收站核对。")
                .into(),
        ));
    }
    // 验证被绑定的实际承载项已离开回收站（同秒/同名的其它项不影响）。
    let remaining = enumerate_inner(false).map_err(RestoreError::BinUnavailable)?;
    let want_payload = folder_key(Path::new(&expected_payload));
    let still_there = remaining.iter().any(|(item, _)| {
        item.payload
            .as_deref()
            .is_some_and(|p| folder_key(Path::new(p)) == want_payload)
    });
    if still_there {
        return Err(RestoreError::Uncertain(
            tr!("还原后该项目仍显示在系统回收站中，未标记为成功，请核对原位置项目与回收站，不要重复还原。")
                .into(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 界面状态（Browser.recovery）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum RecoveryFilter {
    #[default]
    All,
    AppOnly,
    SystemOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmTarget {
    Record(String),
    System(SystemKey),
}

impl ConfirmTarget {
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Record(id) => format!("record:{id}"),
            Self::System(key) => format!(
                "system:{}|{}|{:?}|{:?}|{:?}|{:?}",
                key.folder, key.name, key.deleted, key.size, key.is_dir, key.payload
            ),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) enum LiveLoad {
    #[default]
    NotLoaded,
    Loading,
    Ready(Vec<LiveItem>),
    Failed(String),
}

/// 本批清理开始前回收站现有承载路径（$R...）的快照句柄。
/// 清理工作线程在第一次系统回收前调用 wait()，保证基线在删除前枚举完成；
/// 吸收记录时用 take() 取走基线集合做“操作前后差集”，仅绑定本批新增项。
/// 枚举失败或没有基线时返回 None，记录安全降级为不自动绑定。
type BaselineInner = Arc<(Mutex<Option<Option<HashSet<String>>>>, Condvar)>;

#[derive(Clone)]
pub(crate) struct BaselineSnapshot {
    inner: BaselineInner,
}

impl BaselineSnapshot {
    pub(crate) fn start() -> Self {
        let snapshot = Self {
            inner: Arc::new((Mutex::new(None), Condvar::new())),
        };
        let slot = snapshot.clone();
        std::thread::spawn(move || {
            let items = catch_unwind(AssertUnwindSafe(|| enumerate_bin().ok())).unwrap_or(None);
            let keys = items.map(|items| {
                items
                    .into_iter()
                    .filter_map(|item| item.payload)
                    .map(|payload| folder_key(Path::new(&payload)))
                    .collect::<HashSet<String>>()
            });
            let (lock, ready) = &*slot.inner;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(keys);
            ready.notify_all();
        });
        snapshot
    }

    pub(crate) fn wait(&self) {
        let (lock, ready) = &*self.inner;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while guard.is_none() {
            guard = ready.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn take(&self) -> Option<HashSet<String>> {
        self.wait();
        let (lock, _) = &*self.inner;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.take().flatten()
    }
}

struct PendingBind {
    id: String,
    /// 本批回收开始前的回收站承载路径集合；None=未捕获/失败（不猜测）。
    baseline: Option<HashSet<String>>,
}

pub(crate) struct RecoveryState {
    pub(crate) scroll: ScrollHandle,
    pub(crate) journal_loaded: bool,
    pub(crate) load_error: Option<String>,
    pub(crate) save_error: Option<String>,
    pub(crate) records: Vec<Record>,
    pub(crate) statuses: HashMap<String, Availability>,
    pub(crate) live: LiveLoad,
    pub(crate) filter: RecoveryFilter,
    /// 已点「还原」等待二次确认的目标；无默认选择。
    pub(crate) confirming: Option<ConfirmTarget>,
    pub(crate) busy: bool,
    /// 按目标 key 的还原失败信息（行内展示），下次加载/操作时清除。
    pub(crate) errors: HashMap<String, String>,
    pub(crate) notice: Option<String>,
    /// 刚写入、等待首轮枚举绑定的记录 id 与本批开始前基线（不持久化，只绑定一次）。
    pending_bind: Vec<PendingBind>,
    /// 本批清理开始前启动的回收站基线快照（不持久化）。
    cleanup_baseline: Option<BaselineSnapshot>,
    generation: u64,
}

impl Default for RecoveryState {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            journal_loaded: false,
            load_error: None,
            save_error: None,
            records: Vec::new(),
            statuses: HashMap::new(),
            live: LiveLoad::NotLoaded,
            filter: RecoveryFilter::All,
            confirming: None,
            busy: false,
            errors: HashMap::new(),
            notice: None,
            pending_bind: Vec::new(),
            cleanup_baseline: None,
            generation: 0,
        }
    }
}

impl RecoveryState {
    pub(crate) fn next_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
    pub(crate) fn live_items(&self) -> &[LiveItem] {
        match &self.live {
            LiveLoad::Ready(items) => items,
            _ => &[],
        }
    }
    /// 根据当前 `live` 快照与本地元数据探测重算所有应用记录的状态。
    /// 快照不是 Ready 时状态为空（界面显示读取中/未能核对），不猜测。
    pub(crate) fn recompute_statuses(&mut self) {
        let mut statuses = HashMap::new();
        if let LiveLoad::Ready(items) = &self.live {
            for record in &self.records {
                let dest_exists = path_exists(&record.original_path);
                let parent_real = record
                    .original_path
                    .parent()
                    .is_some_and(parent_is_real_dir);
                statuses.insert(
                    record.id.clone(),
                    availability(record, items, dest_exists, parent_real),
                );
            }
        }
        self.statuses = statuses;
    }
    /// 还原被拒绝或核验失败后，立刻把当前快照与状态调整到与实际核验结果
    /// 一致：目的地冲突、父目录缺失时同步对应系统行与所有记录的路径标记；
    /// 确认回收项已不在回收站时从快照移除该绑定项；其余无法仅凭本地
    /// 判定的失败保留原有项，由界面按逐行错误隐藏旧「可恢复」与操作入口，
    /// 等用户刷新后再恢复。返回 true 表示快照当时不是 Ready，调用方需要
    /// 重读一次回收站（保留错误提示，不额外枚举）。
    pub(crate) fn reconcile_restore_failure(
        &mut self,
        target: &ConfirmTarget,
        original_path: &Path,
        error: &RestoreError,
    ) -> bool {
        self.confirming = None;
        let ready = matches!(self.live, LiveLoad::Ready(_));
        let path_key = folder_key(original_path);
        let dest_exists = path_exists(original_path);
        let parent_real = original_path.parent().is_some_and(parent_is_real_dir);
        let record_payload = match target {
            ConfirmTarget::Record(id) => self
                .records
                .iter()
                .find(|r| &r.id == id)
                .and_then(|r| r.bin_path.as_deref())
                .map(|p| folder_key(Path::new(p))),
            ConfirmTarget::System(_) => None,
        };
        if let LiveLoad::Ready(items) = &mut self.live {
            if matches!(error, RestoreError::NotFound) {
                match target {
                    ConfirmTarget::Record(_) => {
                        if let Some(want) = record_payload.as_deref() {
                            items.retain(|item| {
                                !item
                                    .payload
                                    .as_deref()
                                    .is_some_and(|p| folder_key(Path::new(p)) == want)
                            });
                        }
                    }
                    ConfirmTarget::System(key) => {
                        items.retain(|item| &item.system_key() != key);
                    }
                }
            }
            for item in items.iter_mut() {
                let matches_path = item
                    .original_path()
                    .is_some_and(|p| folder_key(&p) == path_key);
                if matches_path {
                    item.dest_exists = dest_exists;
                    item.parent_real = parent_real;
                }
            }
        }
        self.recompute_statuses();
        if let ConfirmTarget::Record(id) = target
            && self.records.iter().any(|r| &r.id == id)
        {
            match error {
                RestoreError::Ambiguous => {
                    self.statuses.insert(id.clone(), Availability::Ambiguous);
                }
                RestoreError::Unverified => {
                    self.statuses.insert(id.clone(), Availability::Unverified);
                }
                _ => {}
            }
        }
        !ready
    }
    /// 开始一批新的系统回收（清理钩子在工作线程动手前调用）：保存本批
    /// 开始前的回收站基线句柄，并丢弃上一批尚未绑定的 pending——旧 pending
    /// 不能用之后出现的新对象继续猜身份。
    pub(crate) fn begin_cleanup_batch(&mut self, snapshot: BaselineSnapshot) {
        self.pending_bind.clear();
        self.cleanup_baseline = Some(snapshot);
    }
    /// 本批没有写入任何回收记录时释放基线句柄。
    pub(crate) fn discard_cleanup_baseline(&mut self) {
        if let Some(snapshot) = self.cleanup_baseline.take() {
            let _ = snapshot.take();
        }
    }
    /// 并入新回收的项（清理钩子调用）：去重在途、落盘、保持时间倒序上限。
    pub(crate) fn absorb(&mut self, new_records: Vec<NewRecord>) -> Vec<String> {
        let baseline = self
            .cleanup_baseline
            .take()
            .map(|snapshot| snapshot.take())
            .unwrap_or(None);
        let mut ids = Vec::new();
        for item in new_records {
            let record = Record::from_new(item);
            ids.push(record.id.clone());
            self.pending_bind.push(PendingBind {
                id: record.id.clone(),
                baseline: baseline.clone(),
            });
            self.records.push(record);
        }
        trim_records(&mut self.records);
        self.persist();
        ids
    }
    pub(crate) fn persist(&mut self) {
        match journal_path().and_then(|path| save_journal(&path, &self.records)) {
            Ok(()) => self.save_error = None,
            Err(message) => self.save_error = Some(message),
        }
    }
    /// 兼容入口：仅处理本次新写入且待绑定的记录一次；不会对旧记录重扫补指纹。
    pub(crate) fn apply_fingerprints(&mut self, items: &[LiveItem]) {
        self.bind_pending_fingerprints(items);
    }
    /// 只把“本次清理刚产生”的记录绑定到回收站 Shell 项一次，并保存
    /// 实际承载路径（$R...）与指纹作为身份主键。旧记录、重启后的记录
    /// 不靠时间窗/同名/容量猜测补指纹；候选不唯一时不绑定，由系统
    /// 回收站列表兜底。
    pub(crate) fn bind_pending_fingerprints(&mut self, items: &[LiveItem]) {
        let pending = std::mem::take(&mut self.pending_bind);
        let assignments = plan_pending_bindings(&self.records, &pending, items);
        if assignments.is_empty() {
            return;
        }
        let mut changed = false;
        for (id, deleted, size, payload) in assignments {
            if let Some(record) = self.records.iter_mut().find(|r| r.id == id) {
                record.bin_deleted_at = Some(deleted);
                record.bin_size = size;
                record.bin_path = Some(payload);
                changed = true;
            }
        }
        if changed {
            self.persist();
        }
    }
}

fn plan_pending_bindings(
    records: &[Record],
    pending: &[PendingBind],
    items: &[LiveItem],
) -> Vec<(String, i64, Option<u64>, String)> {
    if pending.is_empty() {
        return Vec::new();
    }
    let used: HashSet<String> = records
        .iter()
        .filter_map(|r| r.bin_path.as_deref())
        .map(|p| folder_key(Path::new(p)))
        .collect();
    // 每个待绑定记录只在“本批开始前不存在（前后差集）+ 尚未被其它记录
    // 占用 + 新鲜且元数据唯一”的回收项里找候选。基线缺失时不猜。
    let mut unique: Vec<(&Record, usize)> = Vec::new();
    for pending in pending {
        let Some(record) = records.iter().find(|r| r.id == pending.id) else {
            continue;
        };
        if record.bin_path.is_some() || record.restored() {
            continue;
        }
        let Some(baseline) = pending.baseline.as_ref() else {
            continue;
        };
        let parent_key = record
            .original_path
            .parent()
            .map(folder_key)
            .unwrap_or_default();
        let mut candidates = items.iter().enumerate().filter_map(|(index, item)| {
            let payload = item.payload.as_deref()?;
            let key = folder_key(Path::new(payload));
            if baseline.contains(&key) || used.contains(&key) {
                return None;
            }
            let fresh = item.deleted_unix.is_some_and(|t| {
                t >= record.deleted_at.saturating_sub(FRESH_BIND_WINDOW_SECS)
                    && t <= record.deleted_at.saturating_add(CLOCK_SKEW_SECS)
            });
            if !fresh || item.is_dir != Some(record.is_dir) {
                return None;
            }
            if !item
                .folder
                .as_ref()
                .is_some_and(|f| folder_key(Path::new(f)) == parent_key)
                || name_key(&item.name) != name_key(&record.name)
            {
                return None;
            }
            if record.size_complete && !record.is_dir && item.size != Some(record.size) {
                return None;
            }
            Some(index)
        });
        let Some(first) = candidates.next() else {
            continue;
        };
        if candidates.next().is_some() {
            continue;
        }
        unique.push((record, first));
    }
    // 同一新回收项同时是多个待绑定记录的唯一候选时不能分配。
    let mut match_counts: HashMap<String, usize> = HashMap::new();
    for (_, index) in &unique {
        if let Some(payload) = items[*index].payload.as_deref() {
            *match_counts
                .entry(folder_key(Path::new(payload)))
                .or_default() += 1;
        }
    }
    let mut assignments: Vec<(String, i64, Option<u64>, String)> = Vec::new();
    let mut assigned: HashSet<String> = HashSet::new();
    for (record, index) in unique {
        let item = &items[index];
        let Some(payload) = item.payload.as_deref() else {
            continue;
        };
        let Some(deleted) = item.deleted_unix else {
            continue;
        };
        let key = folder_key(Path::new(payload));
        if match_counts.get(&key).copied().unwrap_or(0) != 1 || !assigned.insert(key) {
            continue;
        }
        assignments.push((record.id.clone(), deleted, item.size, payload.to_owned()));
    }
    assignments
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    fn payload(tag: &str) -> String {
        format!(r"E:\$Recycle.Bin\S-1-5-21\$R{tag}")
    }

    fn item_with_payload(
        folder: &str,
        name: &str,
        deleted: i64,
        size: u64,
        is_dir: bool,
        payload: &str,
    ) -> LiveItem {
        LiveItem {
            name: name.into(),
            folder: Some(folder.into()),
            payload: Some(payload.into()),
            deleted_unix: Some(deleted),
            size: Some(size),
            is_dir: Some(is_dir),
            dest_exists: false,
            parent_real: true,
        }
    }

    fn item(folder: &str, name: &str, deleted: i64, size: u64, is_dir: bool) -> LiveItem {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let n = NEXT.fetch_add(1, AtomicOrdering::Relaxed);
        item_with_payload(
            folder,
            name,
            deleted,
            size,
            is_dir,
            &payload(&format!("{n:x}")),
        )
    }

    fn record_at(path: &str, deleted: i64, is_dir: bool, size: u64) -> Record {
        Record {
            id: new_id(),
            original_path: PathBuf::from(path),
            name: Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            is_dir,
            size,
            size_complete: true,
            deleted_at: deleted,
            bin_deleted_at: None,
            bin_size: None,
            bin_path: None,
            restored_at: None,
        }
    }

    fn record_with_id(id: &str, path: &str, deleted: i64, is_dir: bool, size: u64) -> Record {
        let mut record = record_at(path, deleted, is_dir, size);
        record.id = id.into();
        record
    }

    fn bound_record(
        path: &str,
        deleted_at: i64,
        is_dir: bool,
        size: u64,
        item: &LiveItem,
    ) -> Record {
        let mut record = record_at(path, deleted_at, is_dir, size);
        record.bin_deleted_at = item.deleted_unix;
        record.bin_size = item.size;
        record.bin_path = item.payload.clone();
        record
    }

    fn pending_for(id: &str, baseline: &[&str]) -> PendingBind {
        PendingBind {
            id: id.into(),
            baseline: Some(
                baseline
                    .iter()
                    .map(|payload| folder_key(Path::new(payload)))
                    .collect(),
            ),
        }
    }

    fn no_baseline_pending(id: &str) -> PendingBind {
        PendingBind {
            id: id.into(),
            baseline: None,
        }
    }

    #[core::prelude::v1::test]
    fn same_path_twice_older_record_never_claims_newer_deletion() {
        // 同路径先后回收同名同大小的不同对象：较早对象已从回收站外部移除，
        // 现存只有较晚的同一项且在旧记录的 ±1h 时间窗内。
        let old_item = item_with_payload(r"D:\资料", "报告.txt", 1000, 10, false, &payload("old"));
        let new_item = item(r"D:\资料", "报告.txt", 2000, 10, false);
        let items = vec![new_item.clone()];

        // 旧记录绑定的是旧承载路径：旧项不在，绝不能改绑到新项。
        let old_bound = bound_record(r"D:\资料\报告.txt", 1000, false, 10, &old_item);
        assert_eq!(
            select_candidate(&old_bound.restore_request(), &items),
            Match::None
        );
        assert_eq!(
            availability(&old_bound, &items, false, true),
            Availability::Gone
        );

        // 旧记录仅凭 ±1h + 同名同大小 + 唯一候选，也不能自动还原。
        let old_weak = record_at(r"D:\资料\报告.txt", 1000, false, 10);
        assert_eq!(
            select_candidate(&old_weak.restore_request(), &items),
            Match::Unverified
        );
        assert_eq!(
            availability(&old_weak, &items, false, true),
            Availability::Unverified
        );

        // 新记录用自己绑定的实际承载路径可正常匹配现存项。
        let new_bound = bound_record(r"D:\资料\报告.txt", 2000, false, 10, &new_item);
        assert_eq!(
            select_candidate(&new_bound.restore_request(), &items),
            Match::Unique(0)
        );
        assert_eq!(
            availability(&new_bound, &items, false, true),
            Availability::Available
        );
    }

    #[core::prelude::v1::test]
    fn time_window_is_never_enough_without_payload_binding() {
        let rec = record_at(r"D:\资料\报告.txt", 10_000, false, 42);
        let near = vec![item(r"d:\资料\", "报告.txt", 10_030, 42, false)];
        assert_eq!(
            select_candidate(&rec.restore_request(), &near),
            Match::Unverified
        );
        let stale = vec![item(r"D:\资料", "报告.txt", 17_200, 42, false)];
        assert_eq!(
            select_candidate(&rec.restore_request(), &stale),
            Match::Unverified
        );
        // 即使有指纹但缺少实际承载路径，也不能在同秒/替代场景下猜测。
        let mut legacy = record_at(r"D:\资料\报告.txt", 10_000, false, 42);
        legacy.bin_deleted_at = Some(10_030);
        assert_eq!(
            select_candidate(&legacy.restore_request(), &near),
            Match::Unverified
        );
        let dup = vec![
            item(r"D:\资料", "报告.txt", 10_010, 42, false),
            item(r"D:\资料", "报告.txt", 10_010, 42, false),
        ];
        assert_eq!(
            select_candidate(&rec.restore_request(), &dup),
            Match::Unverified
        );
    }

    #[core::prelude::v1::test]
    fn same_second_conflicts_require_exact_shell_payload() {
        let first = item_with_payload(
            r"D:\资料",
            "报告.txt",
            5000,
            42,
            false,
            &payload("same-second-a"),
        );
        let second = item_with_payload(
            r"D:\资料",
            "报告.txt",
            5000,
            42,
            false,
            &payload("same-second-b"),
        );
        let items = vec![first.clone(), second.clone()];
        let rec_first = bound_record(r"D:\资料\报告.txt", 5000, false, 42, &first);
        let rec_second = bound_record(r"D:\资料\报告.txt", 5000, false, 42, &second);
        assert_eq!(
            select_candidate(&rec_first.restore_request(), &items),
            Match::Unique(0)
        );
        assert_eq!(
            select_candidate(&rec_second.restore_request(), &items),
            Match::Unique(1)
        );
        // 第一项被外部移除后，旧记录不能因为秒级时间戳相同而命中第二项。
        let only_second = vec![second.clone()];
        assert_eq!(
            select_candidate(&rec_first.restore_request(), &only_second),
            Match::None
        );
        assert_eq!(
            select_candidate(&rec_second.restore_request(), &only_second),
            Match::Unique(0)
        );
        // 缺少承载路径的旧式指纹在同秒冲突下只报无法核对。
        let mut legacy = record_at(r"D:\资料\报告.txt", 5000, false, 42);
        legacy.bin_deleted_at = Some(5000);
        assert_eq!(
            select_candidate(&legacy.restore_request(), &only_second),
            Match::Unverified
        );
        assert_ne!(first.system_key(), second.system_key());
    }

    #[core::prelude::v1::test]
    fn selection_requires_folder_type_fingerprint_and_size() {
        let base = item_with_payload(r"D:\资料", "报告.txt", 5000, 7, false, &payload("base"));
        let rec = bound_record(r"D:\资料\报告.txt", 5000, false, 7, &base);
        let wrong_folder = vec![item_with_payload(
            r"D:\其它",
            "报告.txt",
            5000,
            7,
            false,
            base.payload.as_deref().unwrap(),
        )];
        assert_eq!(
            select_candidate(&rec.restore_request(), &wrong_folder),
            Match::None
        );
        let wrong_type = vec![item_with_payload(
            r"D:\资料",
            "报告.txt",
            5000,
            7,
            true,
            base.payload.as_deref().unwrap(),
        )];
        assert_eq!(
            select_candidate(&rec.restore_request(), &wrong_type),
            Match::None
        );
        let mut wrong_size = base.clone();
        wrong_size.size = Some(8);
        assert_eq!(
            select_candidate(&rec.restore_request(), &[wrong_size]),
            Match::None
        );
        let mut wrong_fp = rec.clone();
        wrong_fp.bin_deleted_at = Some(5001);
        assert_eq!(
            select_candidate(&wrong_fp.restore_request(), &[base]),
            Match::None
        );
    }

    #[core::prelude::v1::test]
    fn folder_records_do_not_filter_by_size() {
        let dir = item_with_payload(r"D:\缓存", "GPUCache", 5005, 999, true, &payload("cache"));
        let rec = bound_record(r"D:\缓存\GPUCache", 5000, true, 12_000_000, &dir);
        let items = vec![dir];
        assert_eq!(
            select_candidate(&rec.restore_request(), &items),
            Match::Unique(0)
        );
    }

    #[core::prelude::v1::test]
    fn confirmation_to_execution_replacement_is_not_followed() {
        let original = item_with_payload(
            r"D:\资料",
            "报告.txt",
            5000,
            10,
            false,
            &payload("original"),
        );
        let rec = bound_record(r"D:\资料\报告.txt", 5000, false, 10, &original);
        let replacement = item_with_payload(
            r"D:\资料",
            "报告.txt",
            5000,
            10,
            false,
            &payload("replacement"),
        );
        // 确认后旧项消失、同目录同名同大小新项出现：不追着新项走。
        assert_eq!(
            select_candidate(&rec.restore_request(), std::slice::from_ref(&replacement)),
            Match::None
        );
        assert_eq!(
            availability(&rec, std::slice::from_ref(&replacement), false, true),
            Availability::Gone
        );
        // 两项同时存在时，请求只命中自己绑定的承载路径。
        let both = vec![original, replacement];
        assert_eq!(
            select_candidate(&rec.restore_request(), &both),
            Match::Unique(0)
        );
    }

    #[core::prelude::v1::test]
    fn availability_distinguishes_conflict_parent_and_restored() {
        let bound = item_with_payload(r"D:\资料", "a.txt", 5000, 1, false, &payload("avail"));
        let rec = bound_record(r"D:\资料\a.txt", 5000, false, 1, &bound);
        let items = vec![bound];
        assert_eq!(
            availability(&rec, &items, false, true),
            Availability::Available
        );
        assert_eq!(
            availability(&rec, &items, true, true),
            Availability::DestinationHere
        );
        assert_eq!(
            availability(&rec, &items, false, false),
            Availability::ParentGone
        );
        let weak = record_at(r"D:\资料\a.txt", 5000, false, 1);
        assert_eq!(
            availability(&weak, &items, false, true),
            Availability::Unverified
        );
        let mut restored = rec.clone();
        restored.restored_at = Some(6000);
        assert_eq!(
            availability(&restored, &items, false, true),
            Availability::Restored
        );
    }

    #[core::prelude::v1::test]
    fn journal_roundtrip_persists_shell_binding_and_skips_broken_rows() {
        let dir = std::env::temp_dir().join(format!(
            "dashao-huo-recovery-test-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("recovery-records.json");
        let bound_item = item_with_payload(r"D:\资料", "旧.txt", 99, 3, false, &payload("journal"));
        let mut older = bound_record(r"D:\资料\旧.txt", 100, false, 3, &bound_item);
        older.bin_deleted_at = Some(99);
        older.bin_size = Some(3);
        let newer = record_at(r"D:\资料\新.txt", 200, false, 4);
        save_journal(&file, &[older.clone(), newer.clone()]).unwrap();
        // 人为注入损坏行与相对路径行，读取应跳过而不是整体失败。
        let mut text = fs::read_to_string(&file).unwrap();
        text.insert_str(1, "{\"id\":\"bad\",\"originalPath\":\"相对.txt\",\"name\":\"相对.txt\",\"isDir\":false,\"size\":1,\"deletedAt\":1},");
        fs::write(&file, &text).unwrap();
        let loaded = load_journal(&file).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].original_path, newer.original_path);
        assert_eq!(loaded[0].bin_path, None);
        assert_eq!(loaded[1].bin_deleted_at, Some(99));
        assert_eq!(loaded[1].bin_size, Some(3));
        assert_eq!(loaded[1].bin_path, bound_item.payload.clone());
        // 重启后读取的记录仍能用持久化的 Shell 承载路径绑定到同一项。
        assert_eq!(
            select_candidate(&loaded[1].restore_request(), &[bound_item]),
            Match::Unique(0)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn pending_bind_only_uses_fresh_unique_new_records() {
        let old = record_with_id("old", r"D:\资料\报告.txt", 1000, false, 10);
        let new = record_with_id("new", r"D:\资料\报告.txt", 2000, false, 10);
        let later = item(r"D:\资料", "报告.txt", 2000, 10, false);
        let records = vec![old.clone(), new.clone()];
        let pending = vec![pending_for("new", &[])];
        let plan = plan_pending_bindings(&records, &pending, std::slice::from_ref(&later));
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].0, "new");
        assert_eq!(plan[0].1, 2000);
        assert_eq!(plan[0].2, Some(10));
        assert_eq!(plan[0].3, later.payload.clone().unwrap());

        // 不在本次 pending 的旧记录即使时间窗内也不得补指纹。
        assert!(plan_pending_bindings(&records, &[], std::slice::from_ref(&later)).is_empty());
        // 同一新记录出现两个新鲜候选：不猜。
        let dup_a = item(r"D:\资料", "报告.txt", 2000, 10, false);
        let dup_b = item(r"D:\资料", "报告.txt", 2001, 10, false);
        assert!(plan_pending_bindings(&records, &pending, &[dup_a, dup_b]).is_empty());
        // 超出新鲜绑定窗（记录前 300 秒之外）：不绑定。
        let stale = item(r"D:\资料", "报告.txt", 1699, 10, false);
        assert!(plan_pending_bindings(&records, &pending, &[stale]).is_empty());
        // 容量不一致：不绑定。
        let wrong_size = item(r"D:\资料", "报告.txt", 2000, 11, false);
        assert!(plan_pending_bindings(&records, &pending, &[wrong_size]).is_empty());
        // 已绑定到其它记录的承载路径不能重复占用。
        let mut used = new.clone();
        used.bin_path = later.payload.clone();
        used.bin_deleted_at = Some(2000);
        let recs_used = vec![old, used];
        assert!(plan_pending_bindings(&recs_used, &pending, &[later]).is_empty());
    }

    #[core::prelude::v1::test]
    fn pending_bind_ignores_old_legacy_records_and_directory_size() {
        let old = record_with_id("old", r"D:\资料\报告.txt", 1000, false, 10);
        let later = item(r"D:\资料", "报告.txt", 1100, 10, false);
        // 旧记录不在 pending：不得仅靠 ±1h+大小+唯一候选补指纹。
        assert!(plan_pending_bindings(&[old], &[], &[later]).is_empty());
        let dir_record = record_with_id("dir", r"D:\缓存\GPUCache", 2000, true, 12_000_000);
        let dir_item = item(r"D:\缓存", "GPUCache", 2001, 999, true);
        let plan = plan_pending_bindings(
            &[dir_record],
            &[pending_for("dir", &[])],
            std::slice::from_ref(&dir_item),
        );
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].3, dir_item.payload.clone().unwrap());
    }

    #[core::prelude::v1::test]
    fn binding_excludes_preexisting_item_in_baseline_even_if_only_fresh_candidate() {
        let rec = record_with_id("new", r"D:\资料\报告.txt", 2000, false, 10);
        let old_item = item(r"D:\资料", "报告.txt", 1990, 10, false);
        let old_payload = old_item.payload.clone().unwrap();
        // The only candidate is a different same-path/name/size object that was
        // already in the Recycle Bin when this cleanup batch began.
        let pending = vec![pending_for("new", &[&old_payload])];
        assert!(
            plan_pending_bindings(std::slice::from_ref(&rec), &pending, &[old_item]).is_empty()
        );
        // Missing baseline (enumeration failed/not captured) also never guesses.
        let pending_no_baseline = vec![no_baseline_pending("new")];
        let fresh = item(r"D:\资料", "报告.txt", 2000, 10, false);
        assert!(plan_pending_bindings(&[rec], &pending_no_baseline, &[fresh]).is_empty());
    }

    #[core::prelude::v1::test]
    fn binding_skips_preexisting_bound_item_and_binds_new_same_name_item() {
        let first = item_with_payload(r"D:\资料", "报告.txt", 1900, 10, false, &payload("first"));
        let mut first_rec = record_with_id("first", r"D:\资料\报告.txt", 1900, false, 10);
        first_rec.bin_deleted_at = first.deleted_unix;
        first_rec.bin_size = first.size;
        first_rec.bin_path = first.payload.clone();
        let second = item_with_payload(r"D:\资料", "报告.txt", 2000, 10, false, &payload("second"));
        let second_rec = record_with_id("second", r"D:\资料\报告.txt", 2000, false, 10);
        let first_payload = first.payload.clone().unwrap();
        let pending = vec![pending_for("second", &[&first_payload])];
        let items = vec![first, second.clone()];
        let plan = plan_pending_bindings(&[first_rec, second_rec], &pending, &items);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].0, "second");
        assert_eq!(plan[0].3, second.payload.unwrap());
    }

    #[core::prelude::v1::test]
    fn binding_does_not_share_one_new_item_between_two_pending_records() {
        let first = record_with_id("a", r"D:\资料\报告.txt", 2000, false, 10);
        let second = record_with_id("b", r"D:\资料\报告.txt", 2000, false, 10);
        let item = item(r"D:\资料", "报告.txt", 2000, 10, false);
        let pending = vec![pending_for("a", &[]), pending_for("b", &[])];
        assert!(plan_pending_bindings(&[first, second], &pending, &[item]).is_empty());
    }

    #[core::prelude::v1::test]
    fn destination_probe_sees_file_parent_and_missing_path() {
        let dir = std::env::temp_dir().join(format!(
            "dashao-huo-recovery-dest-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        fs::write(&file, b"x").unwrap();
        assert!(path_exists(&file));
        assert!(parent_is_real_dir(&dir));
        assert!(!path_exists(&dir.join("missing.txt")));
        assert!(!parent_is_real_dir(&dir.join("missing")));
        let meta = fs::symlink_metadata(&file).unwrap();
        assert!(!is_link(&meta));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn ids_are_unique_and_folders_normalize() {
        assert_ne!(new_id(), new_id());
        assert_eq!(
            folder_key(Path::new(r"D:\资料\")),
            folder_key(Path::new("d:/资料"))
        );
        assert_ne!(
            folder_key(Path::new(r"D:\资料")),
            folder_key(Path::new(r"D:\资料二"))
        );
    }

    #[core::prelude::v1::test]
    fn system_request_requires_folder_and_exact_payload() {
        let mut orphan = item("x", "a.txt", 1, 1, false);
        orphan.folder = None;
        assert!(RestoreRequest::for_system(&orphan).is_none());
        let mut no_payload = item(r"D:\资料", "a.txt", 1, 1, false);
        no_payload.payload = None;
        assert!(RestoreRequest::for_system(&no_payload).is_none());
        let with_folder = item(r"D:\资料", "a.txt", 1, 1, false);
        let req = RestoreRequest::for_system(&with_folder).unwrap();
        assert_eq!(req.original_path, PathBuf::from(r"D:\资料\a.txt"));
        assert_eq!(req.fingerprint_deleted, Some(1));
        assert_eq!(req.expected_payload, with_folder.payload.clone());
        assert_eq!(select_candidate(&req, &[with_folder]), Match::Unique(0));
    }

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dashao-huo-recovery-{tag}-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[core::prelude::v1::test]
    fn restore_conflict_reconciles_record_and_related_row_until_refreshed() {
        let dir = unique_temp_dir("conflict");
        let original = dir.join("a.txt");
        let folder = dir.to_string_lossy().into_owned();
        let bound = item_with_payload(&folder, "a.txt", 5000, 1, false, &payload("conflict"));
        let mut record = bound_record(&original.to_string_lossy(), 5000, false, 1, &bound);
        record.id = "rec-conflict".into();
        let mut state = RecoveryState {
            records: vec![record],
            live: LiveLoad::Ready(vec![bound.clone()]),
            ..Default::default()
        };
        state.confirming = Some(ConfirmTarget::Record("rec-conflict".into()));
        state.recompute_statuses();
        assert_eq!(state.statuses["rec-conflict"], Availability::Available);
        assert!(!state.live_items()[0].dest_exists);

        // Destination appears after the row was loaded: same-session conflict.
        fs::write(&original, b"sentinel").unwrap();
        let needs_reload = state.reconcile_restore_failure(
            &ConfirmTarget::Record("rec-conflict".into()),
            &original,
            &RestoreError::DestinationExists,
        );
        assert!(!needs_reload);
        assert_eq!(
            state.statuses["rec-conflict"],
            Availability::DestinationHere
        );
        assert!(state.live_items()[0].dest_exists);
        assert!(state.confirming.is_none());

        // User removes the conflict and refreshes: the fresh snapshot probes
        // the path again and the same bound record is operable in this session.
        fs::remove_file(&original).unwrap();
        let mut refreshed = bound;
        refreshed.dest_exists = path_exists(&original);
        refreshed.parent_real = original.parent().is_some_and(parent_is_real_dir);
        state.live = LiveLoad::Ready(vec![refreshed]);
        state.errors.clear();
        state.confirming = None;
        state.recompute_statuses();
        assert_eq!(state.statuses["rec-conflict"], Availability::Available);
        assert!(state.confirming.is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn restore_parent_missing_marks_record_and_related_row() {
        let root = unique_temp_dir("parent-missing");
        let parent = root.join("sub");
        fs::create_dir(&parent).unwrap();
        let original = parent.join("a.txt");
        let folder = parent.to_string_lossy().into_owned();
        let bound = item_with_payload(&folder, "a.txt", 5000, 1, false, &payload("parent"));
        let mut record = bound_record(&original.to_string_lossy(), 5000, false, 1, &bound);
        record.id = "rec-parent".into();
        let mut state = RecoveryState {
            records: vec![record],
            live: LiveLoad::Ready(vec![bound]),
            ..Default::default()
        };
        state.recompute_statuses();
        assert_eq!(state.statuses["rec-parent"], Availability::Available);
        fs::remove_dir(&parent).unwrap();
        let needs_reload = state.reconcile_restore_failure(
            &ConfirmTarget::Record("rec-parent".into()),
            &original,
            &RestoreError::ParentMissing,
        );
        assert!(!needs_reload);
        assert_eq!(state.statuses["rec-parent"], Availability::ParentGone);
        assert!(!state.live_items()[0].parent_real);
        fs::remove_dir_all(&root).unwrap();
    }

    #[core::prelude::v1::test]
    fn restore_not_found_removes_missing_bound_item_for_record_and_system_targets() {
        let dir = unique_temp_dir("not-found");
        let original = dir.join("a.txt");
        let folder = dir.to_string_lossy().into_owned();
        let bound = item_with_payload(&folder, "a.txt", 5000, 1, false, &payload("gone"));
        let mut record = bound_record(&original.to_string_lossy(), 5000, false, 1, &bound);
        record.id = "rec-gone".into();
        let mut state = RecoveryState {
            records: vec![record],
            live: LiveLoad::Ready(vec![bound.clone()]),
            ..Default::default()
        };
        state.recompute_statuses();
        assert_eq!(state.statuses["rec-gone"], Availability::Available);
        let needs_reload = state.reconcile_restore_failure(
            &ConfirmTarget::Record("rec-gone".into()),
            &original,
            &RestoreError::NotFound,
        );
        assert!(!needs_reload);
        assert!(state.live_items().is_empty());
        assert_eq!(state.statuses["rec-gone"], Availability::Gone);

        let mut record = bound_record(&original.to_string_lossy(), 5000, false, 1, &bound);
        record.id = "rec-sys".into();
        let system_target = ConfirmTarget::System(bound.system_key());
        let mut state = RecoveryState {
            records: vec![record],
            live: LiveLoad::Ready(vec![bound]),
            ..Default::default()
        };
        state.recompute_statuses();
        let needs_reload =
            state.reconcile_restore_failure(&system_target, &original, &RestoreError::NotFound);
        assert!(!needs_reload);
        assert!(state.live_items().is_empty());
        assert_eq!(state.statuses["rec-sys"], Availability::Gone);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn uncertain_failure_with_visible_destination_marks_conflict_and_blocks_related() {
        let dir = unique_temp_dir("uncertain");
        let original = dir.join("a.txt");
        let folder = dir.to_string_lossy().into_owned();
        let bound = item_with_payload(&folder, "a.txt", 5000, 1, false, &payload("uncertain"));
        let mut record = bound_record(&original.to_string_lossy(), 5000, false, 1, &bound);
        record.id = "rec-uncertain".into();
        let mut state = RecoveryState {
            records: vec![record],
            live: LiveLoad::Ready(vec![bound]),
            ..Default::default()
        };
        fs::write(&original, b"appeared").unwrap();
        let error = RestoreError::Uncertain("check first".into());
        assert!(error.blocks_related_restore());
        assert!(!RestoreError::DestinationExists.blocks_related_restore());
        assert!(!RestoreError::ParentMissing.blocks_related_restore());
        assert!(!RestoreError::NotFound.blocks_related_restore());
        let needs_reload = state.reconcile_restore_failure(
            &ConfirmTarget::Record("rec-uncertain".into()),
            &original,
            &error,
        );
        assert!(!needs_reload);
        assert_eq!(
            state.statuses["rec-uncertain"],
            Availability::DestinationHere
        );
        assert!(state.live_items()[0].dest_exists);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn restore_failure_requests_single_reload_when_snapshot_not_ready() {
        let dir = unique_temp_dir("reload");
        let original = dir.join("a.txt");
        let mut state = RecoveryState {
            live: LiveLoad::Loading,
            ..Default::default()
        };
        assert!(state.reconcile_restore_failure(
            &ConfirmTarget::Record("rec-loading".into()),
            &original,
            &RestoreError::DestinationExists,
        ));
        state.live = LiveLoad::Failed("boom".into());
        assert!(state.reconcile_restore_failure(
            &ConfirmTarget::System(SystemKey {
                folder: folder_key(&dir),
                name: "a.txt".into(),
                deleted: Some(5000),
                size: Some(1),
                is_dir: Some(false),
                payload: Some(payload("reload")),
            }),
            &original,
            &RestoreError::NotFound,
        ));
        fs::remove_dir_all(&dir).unwrap();
    }
}
