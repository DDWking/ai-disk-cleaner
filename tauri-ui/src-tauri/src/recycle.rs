//! R1 系统回收站只读预览后端模块（`recycle_preview`）。
//!
//! 约束与不变量：
//! - 严格只读：仅调用冻结引擎 `dashao_huo::shell::{bin_stats, bin_entries}`；
//!   绝不读取 `$Recycle.Bin` payload 内容、绝不还原、绝不删除、绝不清空、绝不写任何磁盘日志或应用状态、
//!   绝不修改 `ScanManager` 或 `BrowseCache`。
//! - 独立 STA 工作线程：每次真实预览在独立 OS 工作线程运行，满足冻结引擎 `shell` 模块的
//!   `COINIT_APARTMENTTHREADED` STA 契约，避免复用线程池线程触发 `RPC_E_CHANGED_MODE`。
//! - 统计与明细分离：总量仅来自指定固定盘根的 `SHQueryRecycleBinW`（`bin_stats`）；
//!   明细来自当前用户跨卷 Shell 视图（`bin_entries`），按原卷归属核验本盘、跨卷/无法证明归属条目标计
//!   `excludedUnknownCount` 且不计入本盘预览；原位置缺失条目保留 `originalLocation = null` 且不推断可还原。
//! - 诚实截断与空态门禁：引擎上限口径（检查上限 2048 / 保留上限 80）原样透出，不提供 cursor 翻页重切同一批；
//!   统计与明细各自独立成败，任何失败、截断或总量非零时 `isReliablyEmpty` 严格为 `false`，禁止渲染成空回收站。
//! - 请求隔离：校验 `(driveKey, volumeIdentity, requestId)` 三元组，调用前后双次核验固定盘在线与卷身份，
//!   被新请求取代或显式取消的迟到结果直接丢弃并返回 `cancelled`。

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;

/// 冻结引擎 `rust-ui/src/shell/bin.rs` 的跨卷 Shell 检查上限（`MAX_INSPECTED`）。
pub const ENGINE_MAX_CHECKED: usize = 2048;
/// 冻结引擎 `rust-ui/src/shell/bin.rs` 的单盘保留预览上限（`MAX_PREVIEW`）。
pub const ENGINE_MAX_RETAINED: usize = 80;
/// 固定数据源标识：明确声明此为「系统回收站 · 此盘只读预览」，与应用回收历史分离。
pub const RECYCLE_PREVIEW_SOURCE: &str = "system_recycle_bin_preview";

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleErrorCode {
    InvalidArgument,
    DriveOffline,
    UnsupportedDrive,
    VolumeChanged,
    Cancelled,
    PermissionDenied,
    ShellUnavailable,
    StatsUnavailable,
    EntriesUnavailable,
    Unsupported,
    Stale,
    IoError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleError {
    pub code: RecycleErrorCode,
    pub message: String,
    pub stale: bool,
    pub retryable: bool,
    pub action: String,
}

impl RecycleError {
    fn new(
        code: RecycleErrorCode,
        message: impl Into<String>,
        stale: bool,
        retryable: bool,
        action: &'static str,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            stale,
            retryable,
            action: action.to_owned(),
        }
    }

    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::InvalidArgument,
            message,
            false,
            false,
            "none",
        )
    }

    pub(crate) fn drive_offline(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::DriveOffline,
            message,
            true,
            true,
            "refresh_drives",
        )
    }

    pub(crate) fn unsupported_drive(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::UnsupportedDrive,
            message,
            false,
            false,
            "none",
        )
    }

    pub(crate) fn volume_changed(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::VolumeChanged,
            message,
            true,
            true,
            "refresh_drives",
        )
    }

    pub(crate) fn cancelled(message: impl Into<String>) -> Self {
        Self::new(RecycleErrorCode::Cancelled, message, true, false, "none")
    }

    pub(crate) fn permission_denied(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::PermissionDenied,
            message,
            false,
            true,
            "retry",
        )
    }

    pub(crate) fn shell_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::ShellUnavailable,
            message,
            false,
            true,
            "retry",
        )
    }

    pub(crate) fn stats_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::StatsUnavailable,
            message,
            false,
            true,
            "retry",
        )
    }

    pub(crate) fn entries_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            RecycleErrorCode::EntriesUnavailable,
            message,
            false,
            true,
            "retry",
        )
    }

    #[cfg(not(windows))]
    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        Self::new(RecycleErrorCode::Unsupported, message, false, false, "none")
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleSectionStatus {
    Ok,
    Error,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleEntryAttribution {
    /// 原位置路径（`PID_DISPLACED_FROM`）显式归属本固定盘。
    OriginalVolume,
    /// 原位置缺失（`originalLocation = null`），仅由本盘回收站路径证明归属本盘，不推断可还原。
    OriginalLocationUnknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecyclePreviewEntry {
    pub name: String,
    pub original_location: Option<String>,
    pub size_bytes: Option<u64>,
    pub deleted_at: Option<u64>,
    pub attribution: RecycleEntryAttribution,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleStatsSection {
    pub status: RecycleSectionStatus,
    pub total_bytes: Option<u64>,
    pub item_count: Option<u64>,
    pub error: Option<RecycleError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleEntriesSection {
    pub status: RecycleSectionStatus,
    pub entries: Option<Vec<RecyclePreviewEntry>>,
    pub checked_count: Option<usize>,
    pub checked_limit: usize,
    pub retained_count: Option<usize>,
    pub retained_limit: usize,
    pub excluded_unknown_count: Option<usize>,
    pub unknown_origin_count: Option<usize>,
    pub truncated: bool,
    pub may_be_truncated: bool,
    pub hit_checked_limit: bool,
    pub hit_retained_limit: bool,
    pub is_preview_only: bool,
    pub error: Option<RecycleError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecyclePreviewResponse {
    pub request_id: String,
    pub drive_key: String,
    pub volume_identity: String,
    pub root: String,
    pub source: String,
    pub read_only: bool,
    pub statistics: RecycleStatsSection,
    pub preview: RecycleEntriesSection,
    pub is_reliably_empty: bool,
}

#[derive(Debug)]
struct ActivePreviewSlot {
    seq: u64,
    request_id: String,
    stop: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct CoordinatorInner {
    next_seq: u64,
    active: Option<ActivePreviewSlot>,
}

/// 进程内只读预览并发协调器（纯内存，不落盘、不写日志）：
/// 仅维护当前活动请求序号与 `AtomicBool` 停止信号，用于取消被取代的旧请求并丢弃其迟到结果。
#[derive(Debug, Default, Clone)]
pub struct RecyclePreviewCoordinator {
    inner: Arc<Mutex<CoordinatorInner>>,
}

struct RequestTicket {
    seq: u64,
    request_id: String,
    stop: Arc<AtomicBool>,
}

impl RecyclePreviewCoordinator {
    fn begin(&self, request_id: &str) -> RequestTicket {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = guard.active.take() {
            prev.stop.store(true, Ordering::Release);
        }
        guard.next_seq = guard.next_seq.saturating_add(1);
        let seq = guard.next_seq;
        let stop = Arc::new(AtomicBool::new(false));
        guard.active = Some(ActivePreviewSlot {
            seq,
            request_id: request_id.to_owned(),
            stop: Arc::clone(&stop),
        });
        RequestTicket {
            seq,
            request_id: request_id.to_owned(),
            stop,
        }
    }

    fn is_active(&self, ticket: &RequestTicket) -> bool {
        if ticket.stop.load(Ordering::Acquire) {
            return false;
        }
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            &guard.active,
            Some(slot) if slot.seq == ticket.seq && slot.request_id == ticket.request_id
        )
    }

    fn finish(&self, ticket: &RequestTicket) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(&guard.active, Some(slot) if slot.seq == ticket.seq) {
            guard.active = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn cancel_request(&self, request_id: &str) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(&guard.active, Some(slot) if slot.request_id == request_id) {
            if let Some(slot) = guard.active.take() {
                slot.stop.store(true, Ordering::Release);
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DriveProbe {
    Fixed {
        root: PathBuf,
        volume_identity: String,
    },
    Offline,
    NotFixed(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawBinStats {
    pub count: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawBinEntry {
    pub name: String,
    pub folder: Option<String>,
    pub deleted: Option<SystemTime>,
    pub size: Option<u64>,
    /// 仅当冻结引擎 `shell::bin_entries` 在原位置缺失时已通过 `SIGDN_FILESYSPATH` 验证该条目位于
    /// 目标盘 `$Recycle.Bin` 下时为 `true`；否则为 `false`（无法证明归属本盘，须计入 `excludedUnknownCount`）。
    pub volume_proven_by_bin_path: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawEntriesOutcome {
    pub entries: Vec<RawBinEntry>,
    /// 引擎实际已检查的跨卷 Shell 条目数；冻结引擎 `shell::bin_entries` 未返回精确值时为 `None`。
    pub checked_count: Option<usize>,
    /// 引擎枚举层已知无法证明归属或跨卷跳过的条目数。
    pub excluded_unknown_count: usize,
}

pub(crate) trait RecycleBackend: Send + Sync {
    fn probe_drive(&self, letter: char) -> DriveProbe;
    fn query_stats(&self, root: &Path) -> Result<RawBinStats, String>;
    fn query_entries(&self, root: &Path, stop: &AtomicBool) -> Result<RawEntriesOutcome, String>;
}

#[cfg(windows)]
struct SystemRecycleBackend;

#[cfg(windows)]
impl RecycleBackend for SystemRecycleBackend {
    fn probe_drive(&self, letter: char) -> DriveProbe {
        probe_windows_fixed_drive(letter)
    }

    fn query_stats(&self, root: &Path) -> Result<RawBinStats, String> {
        let stats = dashao_huo::shell::bin_stats(root)?;
        Ok(RawBinStats {
            count: stats.count,
            bytes: stats.bytes,
        })
    }

    fn query_entries(&self, root: &Path, stop: &AtomicBool) -> Result<RawEntriesOutcome, String> {
        let raw = dashao_huo::shell::bin_entries(root, stop)?;
        let entries = raw
            .into_iter()
            .map(|item| RawBinEntry {
                name: item.name,
                folder: item.folder,
                deleted: item.deleted,
                size: item.size,
                volume_proven_by_bin_path: true,
            })
            .collect();
        Ok(RawEntriesOutcome {
            entries,
            checked_count: None,
            excluded_unknown_count: 0,
        })
    }
}

#[cfg(windows)]
fn probe_windows_fixed_drive(letter: char) -> DriveProbe {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
    };

    const DRIVE_UNKNOWN: u32 = 0;
    const DRIVE_NO_ROOT_DIR: u32 = 1;
    const DRIVE_FIXED: u32 = 3;

    let upper = letter.to_ascii_uppercase();
    let root_w = [upper as u16, b':' as u16, b'\\' as u16, 0u16];

    // SAFETY: root_w 是以 NUL 结尾的固定盘根路径。
    let drive_type = unsafe { GetDriveTypeW(root_w.as_ptr()) };
    if drive_type == DRIVE_UNKNOWN || drive_type == DRIVE_NO_ROOT_DIR {
        return DriveProbe::Offline;
    }
    if drive_type != DRIVE_FIXED {
        return DriveProbe::NotFixed(drive_type);
    }

    let mut label_buf = [0u16; 261];
    let mut raw_serial: u32 = 0;
    // SAFETY: root_w、label_buf 与 raw_serial 在本次调用期间均有效。
    let vol_ok = unsafe {
        GetVolumeInformationW(
            root_w.as_ptr(),
            label_buf.as_mut_ptr(),
            label_buf.len() as u32,
            &mut raw_serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if vol_ok == 0 {
        return DriveProbe::Offline;
    }

    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: root_w 与三个栈上 u64 输出指针均有效。
    let space_ok =
        unsafe { GetDiskFreeSpaceExW(root_w.as_ptr(), &mut available, &mut total, &mut free) };
    if space_ok == 0 || total == 0 {
        return DriveProbe::Offline;
    }

    let volume_identity = if let Some(serial) = crate::drives::format_volume_serial(raw_serial) {
        format!("serial:{serial}")
    } else {
        let len = label_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(label_buf.len());
        let label = String::from_utf16_lossy(&label_buf[..len])
            .trim()
            .to_owned();
        format!("fallback:{total}:{label}")
    };

    DriveProbe::Fixed {
        root: PathBuf::from(format!("{upper}:\\")),
        volume_identity,
    }
}

fn parse_drive_key(raw: &str) -> Result<(char, String, String), RecycleError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(RecycleError::invalid_argument("缺少有效的盘符 driveKey"));
    }
    let bytes = trimmed.as_bytes();
    let letter = match bytes {
        [ch] if ch.is_ascii_alphabetic() => *ch as char,
        [ch, b':'] if ch.is_ascii_alphabetic() => *ch as char,
        [ch, b':', b'\\' | b'/'] if ch.is_ascii_alphabetic() => *ch as char,
        _ => {
            return Err(RecycleError::invalid_argument(format!(
                "盘符 driveKey 格式无效（仅接受单盘符，如 C 或 C:）：{trimmed}"
            )));
        }
    };
    let upper = letter.to_ascii_uppercase();
    Ok((upper, upper.to_string(), format!("{upper}:\\")))
}

fn canonicalize_volume_identity(raw: Option<&str>) -> Result<String, RecycleError> {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() || trimmed.len() > 160 || trimmed.chars().any(char::is_control) {
        return Err(RecycleError::invalid_argument(
            "缺少有效的卷身份标识 volumeIdentity",
        ));
    }
    if trimmed.eq_ignore_ascii_case("unknown") {
        return Err(RecycleError::invalid_argument(
            "卷身份标识为 unknown，无法安全校验盘卷归属",
        ));
    }
    if let Some((prefix, rest)) = trimmed.split_once(':') {
        let p = prefix.trim();
        let r = rest.trim();
        if p.is_empty() || r.is_empty() {
            return Err(RecycleError::invalid_argument(
                "卷身份标识 volumeIdentity 格式不完整",
            ));
        }
        if p.eq_ignore_ascii_case("serial") {
            return Ok(format!("serial:{}", r.to_ascii_uppercase()));
        }
        if p.eq_ignore_ascii_case("fallback") {
            return Ok(format!("fallback:{r}"));
        }
        return Ok(format!("{}:{r}", p.to_ascii_lowercase()));
    }
    if trimmed
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '-')
        && trimmed.chars().any(|c| c.is_ascii_hexdigit())
    {
        return Ok(format!("serial:{}", trimmed.to_ascii_uppercase()));
    }
    Err(RecycleError::invalid_argument(format!(
        "不支持的卷身份标识格式：{trimmed}"
    )))
}

fn parse_request_id(raw: &str) -> Result<String, RecycleError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
        return Err(RecycleError::invalid_argument(
            "缺少有效的请求标识 requestId",
        ));
    }
    Ok(trimmed.to_owned())
}

fn drive_letter_from_path(path: &str) -> Option<char> {
    let bytes = path.as_bytes();
    match bytes {
        [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic() => {
            Some((*letter as char).to_ascii_uppercase())
        }
        _ => None,
    }
}

fn clean_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn clean_entry_name(raw: &str) -> Option<String> {
    let text = clean_text(raw)?;
    let leaf = Path::new(&text).file_name()?.to_str()?;
    let trimmed = leaf.trim();
    if trimmed.is_empty() || trimmed.contains(['/', '\\']) || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn system_time_to_ms(time: Option<SystemTime>) -> Option<u64> {
    let dur = time?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(dur.as_millis()).ok()
}

fn classify_section_error(msg: &str, is_stats: bool) -> RecycleError {
    let clean = clean_text(msg).unwrap_or_else(|| {
        if is_stats {
            "无法查询此盘回收站统计".to_owned()
        } else {
            "无法读取回收站预览明细".to_owned()
        }
    });
    let upper = clean.to_ascii_uppercase();
    if upper.contains("0X80070005")
        || clean.contains("无权限")
        || clean.contains("拒绝访问")
        || upper.contains("ACCESS DENIED")
        || upper.contains("PERMISSION")
    {
        return RecycleError::permission_denied(clean);
    }
    if upper.contains("0X80070003")
        || upper.contains("0X8007000F")
        || upper.contains("0X80070015")
        || clean.contains("离线")
        || upper.contains("OFFLINE")
        || upper.contains("NOT READY")
    {
        return RecycleError::drive_offline(clean);
    }
    if clean.contains("仅支持本机固定磁盘") {
        return RecycleError::unsupported_drive(clean);
    }
    if clean.contains("无法初始化 Windows 资源管理器") || clean.contains("无法连接系统回收站") {
        return RecycleError::shell_unavailable(clean);
    }
    if is_stats {
        RecycleError::stats_unavailable(clean)
    } else {
        RecycleError::entries_unavailable(clean)
    }
}

fn verify_probe(
    probe: DriveProbe,
    letter: char,
    expected_volume_identity: &str,
) -> Result<PathBuf, RecycleError> {
    match probe {
        DriveProbe::Offline => Err(RecycleError::drive_offline(format!(
            "磁盘 {letter}: 已离线或当前不可访问"
        ))),
        DriveProbe::NotFixed(_) => Err(RecycleError::unsupported_drive(format!(
            "磁盘 {letter}: 不是本机固定磁盘，暂不支持系统回收站预览"
        ))),
        DriveProbe::Fixed {
            root,
            volume_identity,
        } => {
            if volume_identity != expected_volume_identity {
                return Err(RecycleError::volume_changed(format!(
                    "磁盘 {letter}: 卷身份已变化，请刷新盘符列表后重试"
                )));
            }
            Ok(root)
        }
    }
}

pub(crate) fn execute_preview_with_backend(
    coordinator: &RecyclePreviewCoordinator,
    backend: &dyn RecycleBackend,
    drive_key: &str,
    volume_identity: Option<&str>,
    request_id: &str,
) -> Result<RecyclePreviewResponse, RecycleError> {
    let (letter, norm_drive_key, norm_root_str) = parse_drive_key(drive_key)?;
    let norm_volume_identity = canonicalize_volume_identity(volume_identity)?;
    let norm_request_id = parse_request_id(request_id)?;

    let ticket = coordinator.begin(&norm_request_id);
    let result = execute_preview_inner(
        coordinator,
        &ticket,
        backend,
        letter,
        norm_drive_key,
        norm_volume_identity,
        norm_root_str,
        norm_request_id,
    );
    coordinator.finish(&ticket);
    result
}

#[allow(clippy::too_many_arguments)]
fn execute_preview_inner(
    coordinator: &RecyclePreviewCoordinator,
    ticket: &RequestTicket,
    backend: &dyn RecycleBackend,
    letter: char,
    norm_drive_key: String,
    norm_volume_identity: String,
    norm_root_str: String,
    norm_request_id: String,
) -> Result<RecyclePreviewResponse, RecycleError> {
    if !coordinator.is_active(ticket) {
        return Err(RecycleError::cancelled("回收站预览请求已取消"));
    }

    // 1) 调用前核验固定盘在线与卷身份
    let root_path = verify_probe(
        backend.probe_drive(letter),
        letter,
        &norm_volume_identity,
    )?;

    if !coordinator.is_active(ticket) {
        return Err(RecycleError::cancelled("回收站预览请求已取消"));
    }

    // 2) 独立调用统计接口（SHQueryRecycleBinW 指定卷根口径）
    let stats_raw = backend.query_stats(&root_path);

    if !coordinator.is_active(ticket) {
        return Err(RecycleError::cancelled("回收站预览请求已取消"));
    }

    // 3) 独立调用明细接口（跨卷 Shell 视图，上限 2048 检查 / 80 保留）
    let entries_raw = backend.query_entries(&root_path, &ticket.stop);

    // 4) 取消/取代门禁：若在枚举期间被取消或取代，立刻丢弃任何部分/迟到结果
    if !coordinator.is_active(ticket) {
        return Err(RecycleError::cancelled(
            "回收站预览请求已取消或被新请求取代，迟到结果已丢弃",
        ));
    }

    // 5) 调用后二次核验固定盘在线与卷身份（防换卷/掉盘 TOCTOU）
    let _ = verify_probe(
        backend.probe_drive(letter),
        letter,
        &norm_volume_identity,
    )?;

    // 6) 独立归一化统计段
    let statistics = match stats_raw {
        Ok(stats) => RecycleStatsSection {
            status: RecycleSectionStatus::Ok,
            total_bytes: Some(stats.bytes),
            item_count: Some(stats.count),
            error: None,
        },
        Err(msg) => RecycleStatsSection {
            status: RecycleSectionStatus::Error,
            total_bytes: None,
            item_count: None,
            error: Some(classify_section_error(&msg, true)),
        },
    };

    // 7) 独立归一化明细段（严格按原卷归属过滤 + 截断口径诚实透出）
    let preview = match entries_raw {
        Ok(outcome) => {
            let raw_len = outcome.entries.len();
            let mut retained: Vec<RecyclePreviewEntry> =
                Vec::with_capacity(raw_len.min(ENGINE_MAX_RETAINED));
            let mut excluded_unknown = outcome.excluded_unknown_count;
            let mut unknown_origin = 0usize;
            let mut hit_retained_limit = false;

            let hit_checked_limit = outcome
                .checked_count
                .is_some_and(|c| c >= ENGINE_MAX_CHECKED)
                || raw_len >= ENGINE_MAX_CHECKED;
            let checked_count = outcome
                .checked_count
                .map(|c| c.min(ENGINE_MAX_CHECKED))
                .or_else(|| (raw_len >= ENGINE_MAX_CHECKED).then_some(ENGINE_MAX_CHECKED));

            for raw in outcome.entries.into_iter().take(ENGINE_MAX_CHECKED) {
                let Some(name) = clean_entry_name(&raw.name) else {
                    excluded_unknown = excluded_unknown.saturating_add(1);
                    continue;
                };

                let clean_folder = raw.folder.as_deref().and_then(clean_text);
                let (original_location, attribution) = match clean_folder {
                    Some(folder_path) => {
                        if drive_letter_from_path(&folder_path) != Some(letter) {
                            excluded_unknown = excluded_unknown.saturating_add(1);
                            continue;
                        }
                        (Some(folder_path), RecycleEntryAttribution::OriginalVolume)
                    }
                    None => {
                        if !raw.volume_proven_by_bin_path {
                            excluded_unknown = excluded_unknown.saturating_add(1);
                            continue;
                        }
                        (None, RecycleEntryAttribution::OriginalLocationUnknown)
                    }
                };

                if retained.len() >= ENGINE_MAX_RETAINED {
                    hit_retained_limit = true;
                    continue;
                }

                if original_location.is_none() {
                    unknown_origin = unknown_origin.saturating_add(1);
                }

                retained.push(RecyclePreviewEntry {
                    name,
                    original_location,
                    size_bytes: raw.size.filter(|&n| n != u64::MAX),
                    deleted_at: system_time_to_ms(raw.deleted),
                    attribution,
                });
            }

            if retained.len() >= ENGINE_MAX_RETAINED {
                hit_retained_limit = true;
            }

            retained.sort_by(|a, b| {
                Reverse(a.deleted_at)
                    .cmp(&Reverse(b.deleted_at))
                    .then_with(|| {
                        a.name
                            .to_ascii_lowercase()
                            .cmp(&b.name.to_ascii_lowercase())
                    })
                    .then_with(|| a.name.cmp(&b.name))
                    .then_with(|| a.original_location.cmp(&b.original_location))
                    .then_with(|| a.size_bytes.cmp(&b.size_bytes))
            });

            let retained_len = retained.len();
            let stats_exceeds_retained = statistics.status == RecycleSectionStatus::Ok
                && (statistics
                    .item_count
                    .is_some_and(|cnt| cnt > retained_len as u64)
                    || (retained_len == 0
                        && statistics.total_bytes.is_some_and(|bytes| bytes > 0)));
            let truncated = hit_checked_limit || hit_retained_limit || stats_exceeds_retained;

            let stats_reliably_zero = statistics.status == RecycleSectionStatus::Ok
                && statistics.total_bytes == Some(0)
                && statistics.item_count == Some(0);
            let reliably_empty_here =
                stats_reliably_zero && retained_len == 0 && !hit_checked_limit && !hit_retained_limit;

            let may_be_truncated = if reliably_empty_here {
                false
            } else if truncated || checked_count.is_none() || statistics.status != RecycleSectionStatus::Ok {
                true
            } else {
                false
            };

            RecycleEntriesSection {
                status: RecycleSectionStatus::Ok,
                entries: Some(retained),
                checked_count,
                checked_limit: ENGINE_MAX_CHECKED,
                retained_count: Some(retained_len),
                retained_limit: ENGINE_MAX_RETAINED,
                excluded_unknown_count: Some(excluded_unknown),
                unknown_origin_count: Some(unknown_origin),
                truncated,
                may_be_truncated,
                hit_checked_limit,
                hit_retained_limit,
                is_preview_only: true,
                error: None,
            }
        }
        Err(msg) => RecycleEntriesSection {
            status: RecycleSectionStatus::Error,
            entries: None,
            checked_count: None,
            checked_limit: ENGINE_MAX_CHECKED,
            retained_count: None,
            retained_limit: ENGINE_MAX_RETAINED,
            excluded_unknown_count: None,
            unknown_origin_count: None,
            truncated: false,
            may_be_truncated: true,
            hit_checked_limit: false,
            hit_retained_limit: false,
            is_preview_only: true,
            error: Some(classify_section_error(&msg, false)),
        },
    };

    // 8) 仅当统计可靠为零（totalBytes=0 且 itemCount=0）且明细成功为空且未触达上限时，才允许空态语义
    let is_reliably_empty = statistics.status == RecycleSectionStatus::Ok
        && statistics.total_bytes == Some(0)
        && statistics.item_count == Some(0)
        && preview.status == RecycleSectionStatus::Ok
        && preview.entries.as_ref().is_some_and(Vec::is_empty)
        && !preview.hit_checked_limit
        && !preview.hit_retained_limit;

    if !coordinator.is_active(ticket) {
        return Err(RecycleError::cancelled(
            "回收站预览请求已取消或被新请求取代，迟到结果已丢弃",
        ));
    }

    Ok(RecyclePreviewResponse {
        request_id: norm_request_id,
        drive_key: norm_drive_key,
        volume_identity: norm_volume_identity,
        root: norm_root_str,
        source: RECYCLE_PREVIEW_SOURCE.to_owned(),
        read_only: true,
        statistics,
        preview,
        is_reliably_empty,
    })
}

/// 系统回收站按盘只读预览命令：
/// - 在独立 STA 工作线程调用冻结引擎 `shell::bin_stats` 与 `shell::bin_entries`；
/// - 校验 `(driveKey, volumeIdentity, requestId)` 三元组，只读不写任何状态、不读 payload、无还原/删除/清空操作。
#[tauri::command]
pub async fn recycle_preview(
    coordinator: State<'_, RecyclePreviewCoordinator>,
    drive_key: String,
    volume_identity: Option<String>,
    request_id: String,
) -> Result<RecyclePreviewResponse, RecycleError> {
    #[cfg(not(windows))]
    {
        let _ = (coordinator, drive_key, volume_identity, request_id);
        return Err(RecycleError::unsupported(
            "仅 Windows 平台支持系统回收站只读预览",
        ));
    }

    #[cfg(windows)]
    {
        let coord = coordinator.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let handle = std::thread::Builder::new()
                .name("recycle-preview-sta".to_owned())
                .spawn(move || {
                    let backend = SystemRecycleBackend;
                    execute_preview_with_backend(
                        &coord,
                        &backend,
                        &drive_key,
                        volume_identity.as_deref(),
                        &request_id,
                    )
                })
                .map_err(|_| RecycleError::shell_unavailable("无法创建回收站只读预览工作线程"))?;
            handle
                .join()
                .map_err(|_| RecycleError::shell_unavailable("回收站只读预览工作线程异常中止"))?
        })
        .await
        .map_err(|_| RecycleError::shell_unavailable("回收站只读预览异步任务异常中止"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Barrier, Condvar};
    use std::time::Duration;

    struct MockBackend {
        probes: Mutex<VecDeque<DriveProbe>>,
        stats_res: Mutex<Option<Result<RawBinStats, String>>>,
        entries_res: Mutex<Option<Result<RawEntriesOutcome, String>>>,
    }

    impl MockBackend {
        fn fixed(
            letter: char,
            volume_identity: &str,
            stats: Result<RawBinStats, String>,
            entries: Result<RawEntriesOutcome, String>,
        ) -> Self {
            let probe = DriveProbe::Fixed {
                root: PathBuf::from(format!("{}:\\", letter.to_ascii_uppercase())),
                volume_identity: volume_identity.to_owned(),
            };
            Self {
                probes: Mutex::new(VecDeque::from([probe.clone(), probe])),
                stats_res: Mutex::new(Some(stats)),
                entries_res: Mutex::new(Some(entries)),
            }
        }

        fn with_probes(
            probes: Vec<DriveProbe>,
            stats: Result<RawBinStats, String>,
            entries: Result<RawEntriesOutcome, String>,
        ) -> Self {
            Self {
                probes: Mutex::new(VecDeque::from(probes)),
                stats_res: Mutex::new(Some(stats)),
                entries_res: Mutex::new(Some(entries)),
            }
        }
    }

    impl RecycleBackend for MockBackend {
        fn probe_drive(&self, _letter: char) -> DriveProbe {
            let mut q = self.probes.lock().unwrap();
            if q.len() > 1 {
                q.pop_front().unwrap()
            } else {
                q.front().cloned().unwrap_or(DriveProbe::Offline)
            }
        }

        fn query_stats(&self, _root: &Path) -> Result<RawBinStats, String> {
            self.stats_res
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| Err("no mock stats".to_owned()))
        }

        fn query_entries(
            &self,
            _root: &Path,
            _stop: &AtomicBool,
        ) -> Result<RawEntriesOutcome, String> {
            self.entries_res
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| Err("no mock entries".to_owned()))
        }
    }

    fn make_entry(
        name: &str,
        folder: Option<&str>,
        size: Option<u64>,
        secs: Option<u64>,
        proven_by_bin_path: bool,
    ) -> RawBinEntry {
        RawBinEntry {
            name: name.to_owned(),
            folder: folder.map(str::to_owned),
            deleted: secs.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
            size,
            volume_proven_by_bin_path: proven_by_bin_path,
        }
    }

    #[test]
    fn truncation_2048_checked_and_80_retained_exposed_honestly() {
        let coord = RecyclePreviewCoordinator::default();
        // 1) 模拟已检查 2048 条、传入 95 条本盘条目 -> 严格钳制保留 ≤80 且透出截断
        let raw_entries: Vec<RawBinEntry> = (0..95)
            .map(|i| {
                make_entry(
                    &format!("item-{i:03}.log"),
                    Some(r"C:\Temp"),
                    Some(1024 * (i as u64 + 1)),
                    Some(1_735_600_000 + i as u64),
                    true,
                )
            })
            .collect();
        let backend = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats {
                count: 350,
                bytes: 512_000_000,
            }),
            Ok(RawEntriesOutcome {
                entries: raw_entries,
                checked_count: Some(2048),
                excluded_unknown_count: 120,
            }),
        );

        let resp = execute_preview_with_backend(
            &coord,
            &backend,
            "c:",
            Some("AAAA1111"),
            "req-trunc-1",
        )
        .expect("preview should succeed");

        assert_eq!(resp.request_id, "req-trunc-1");
        assert_eq!(resp.drive_key, "C");
        assert_eq!(resp.volume_identity, "serial:AAAA1111");
        assert_eq!(resp.root, "C:\\");
        assert_eq!(resp.source, RECYCLE_PREVIEW_SOURCE);
        assert!(resp.read_only);
        assert!(!resp.is_reliably_empty);
        assert_eq!(resp.statistics.status, RecycleSectionStatus::Ok);
        assert_eq!(resp.statistics.total_bytes, Some(512_000_000));
        assert_eq!(resp.statistics.item_count, Some(350));

        assert_eq!(resp.preview.status, RecycleSectionStatus::Ok);
        assert_eq!(resp.preview.checked_count, Some(2048));
        assert_eq!(resp.preview.checked_limit, 2048);
        assert_eq!(resp.preview.retained_count, Some(80));
        assert_eq!(resp.preview.retained_limit, 80);
        assert_eq!(resp.preview.excluded_unknown_count, Some(120));
        assert!(resp.preview.hit_checked_limit);
        assert!(resp.preview.hit_retained_limit);
        assert!(resp.preview.truncated);
        assert!(resp.preview.may_be_truncated);
        assert!(resp.preview.is_preview_only);
        let list = resp.preview.entries.as_ref().expect("entries vec");
        assert_eq!(list.len(), 80);
        // 按删除时间倒序排列
        assert!(list[0].deleted_at > list[79].deleted_at);

        // JSON 契约不得出现 cursor 字段
        let json = serde_json::to_value(&resp).expect("serialize response");
        assert!(json.get("cursor").is_none());
        assert!(json["preview"].get("cursor").is_none());
        assert!(json["preview"].get("nextCursor").is_none());

        // 2) 仅保留 3 条 (<80) 但已检查满 2048 -> 仍必须标 hitCheckedLimit=true & truncated=true
        let backend_few = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats {
                count: 3,
                bytes: 3072,
            }),
            Ok(RawEntriesOutcome {
                entries: (0..3)
                    .map(|i| make_entry(&format!("f{i}.txt"), Some(r"C:\Docs"), Some(1024), Some(100 + i), true))
                    .collect(),
                checked_count: Some(2048),
                excluded_unknown_count: 2045,
            }),
        );
        let resp_few = execute_preview_with_backend(
            &coord,
            &backend_few,
            "C",
            Some("serial:AAAA1111"),
            "req-trunc-2",
        )
        .expect("few entries with 2048 checked");
        assert_eq!(resp_few.preview.checked_count, Some(2048));
        assert_eq!(resp_few.preview.retained_count, Some(3));
        assert!(resp_few.preview.hit_checked_limit);
        assert!(!resp_few.preview.hit_retained_limit);
        assert!(resp_few.preview.truncated);
        assert!(!resp_few.is_reliably_empty);

        // 3) 即使统计为 0 且 0 条，只要触达 2048 检查上限也不能断言可靠空站
        let backend_cap_zero = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(2048),
                excluded_unknown_count: 2048,
            }),
        );
        let resp_cap_zero = execute_preview_with_backend(
            &coord,
            &backend_cap_zero,
            "C",
            Some("serial:AAAA1111"),
            "req-trunc-3",
        )
        .expect("cap zero");
        assert!(resp_cap_zero.preview.hit_checked_limit);
        assert!(!resp_cap_zero.is_reliably_empty);
    }

    #[test]
    fn zero_entries_with_nonzero_stats_never_renders_empty_and_reliable_zero_allows_empty() {
        let coord = RecyclePreviewCoordinator::default();

        // 场景 A：明细 0 条但统计总量非零（例如其他 SID 条目或跨卷淹没 2048）
        let backend_nonzero = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats {
                count: 9,
                bytes: 42_000_000,
            }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: None, // 模拟冻结引擎未返回精确 checked_count
                excluded_unknown_count: 0,
            }),
        );
        let resp = execute_preview_with_backend(
            &coord,
            &backend_nonzero,
            "D",
            Some("serial:DDDD2222"),
            "req-nonzero-1",
        )
        .expect("0 entries nonzero stats");
        assert_eq!(resp.statistics.total_bytes, Some(42_000_000));
        assert_eq!(resp.statistics.item_count, Some(9));
        assert_eq!(resp.preview.retained_count, Some(0));
        assert_eq!(resp.preview.checked_count, None);
        assert!(resp.preview.entries.as_ref().unwrap().is_empty());
        assert!(resp.preview.truncated);
        assert!(resp.preview.may_be_truncated);
        assert!(!resp.is_reliably_empty);

        // 场景 B：itemCount = 0 但 totalBytes > 0 -> 绝非可靠空站
        let backend_bytes_only = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats {
                count: 0,
                bytes: 4096,
            }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: None,
                excluded_unknown_count: 0,
            }),
        );
        let resp_b = execute_preview_with_backend(
            &coord,
            &backend_bytes_only,
            "D",
            Some("serial:DDDD2222"),
            "req-nonzero-2",
        )
        .unwrap();
        assert!(!resp_b.is_reliably_empty);
        assert!(resp_b.preview.truncated);

        // 场景 C：itemCount > 0 但 totalBytes == 0（空文件夹）-> 绝非可靠空站
        let backend_count_only = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats { count: 2, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: None,
                excluded_unknown_count: 0,
            }),
        );
        let resp_c = execute_preview_with_backend(
            &coord,
            &backend_count_only,
            "D",
            Some("serial:DDDD2222"),
            "req-nonzero-3",
        )
        .unwrap();
        assert!(!resp_c.is_reliably_empty);

        // 场景 D：仅可靠零统计（totalBytes=0 && itemCount=0）且明细成功为空且未触达上限 -> 允许空态
        let backend_empty = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: None,
                excluded_unknown_count: 0,
            }),
        );
        let resp_empty = execute_preview_with_backend(
            &coord,
            &backend_empty,
            "D",
            Some("serial:DDDD2222"),
            "req-empty-ok",
        )
        .unwrap();
        assert!(resp_empty.is_reliably_empty);
        assert!(!resp_empty.preview.truncated);
        assert!(!resp_empty.preview.may_be_truncated);
    }

    #[test]
    fn cross_drive_same_name_attribution_filters_out_non_matching_and_counts_excluded_unknown() {
        let coord = RecyclePreviewCoordinator::default();
        let backend = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats {
                count: 3,
                bytes: 9000,
            }),
            Ok(RawEntriesOutcome {
                entries: vec![
                    // 同名文件，原卷为 D: -> 保留
                    make_entry("report.xlsx", Some(r"D:\Work\Q4"), Some(3000), Some(1_735_600_100), true),
                    // 小写盘符 + 正斜杠 D: -> 保留
                    make_entry("report.xlsx", Some("d:/archive"), Some(2000), Some(1_735_600_050), true),
                    // 跨盘同名（原卷为 C:）-> 排除并计 excludedUnknownCount
                    make_entry("report.xlsx", Some(r"C:\Work\Q4"), Some(4000), Some(1_735_600_200), true),
                    // 网络 UNC 路径 -> 排除并计 excludedUnknownCount
                    make_entry("report.xlsx", Some(r"\\nas\share\Q4"), Some(4000), Some(1_735_600_210), true),
                    // 非法相对盘符路径 -> 排除并计 excludedUnknownCount
                    make_entry("report.xlsx", Some("D:relative"), Some(4000), Some(1_735_600_220), true),
                    // 原位置缺失且无本盘回收站路径证明（无法证明归属）-> 排除并计 excludedUnknownCount
                    make_entry("orphan.bin", None, Some(1000), Some(1_735_600_030), false),
                    // 原位置缺失但由本盘回收站路径证明归属本盘 -> 保留，originalLocation=null，单列未知不推断可还原
                    make_entry("no-origin.dat", None, Some(4000), Some(1_735_600_010), true),
                ],
                checked_count: Some(7),
                excluded_unknown_count: 0,
            }),
        );

        let resp = execute_preview_with_backend(
            &coord,
            &backend,
            "D:\\",
            Some("serial:dddd2222"),
            "req-attr-1",
        )
        .expect("attribution filter");

        let list = resp.preview.entries.as_ref().expect("entries");
        assert_eq!(resp.preview.retained_count, Some(3));
        assert_eq!(list.len(), 3);
        assert_eq!(resp.preview.excluded_unknown_count, Some(4));
        assert_eq!(resp.preview.unknown_origin_count, Some(1));

        assert_eq!(list[0].name, "report.xlsx");
        assert_eq!(list[0].original_location.as_deref(), Some(r"D:\Work\Q4"));
        assert_eq!(list[0].attribution, RecycleEntryAttribution::OriginalVolume);

        assert_eq!(list[1].name, "report.xlsx");
        assert_eq!(list[1].original_location.as_deref(), Some("d:/archive"));
        assert_eq!(list[1].attribution, RecycleEntryAttribution::OriginalVolume);

        assert_eq!(list[2].name, "no-origin.dat");
        assert_eq!(list[2].original_location, None);
        assert_eq!(
            list[2].attribution,
            RecycleEntryAttribution::OriginalLocationUnknown
        );

        let json = serde_json::to_value(&resp).expect("serialize");
        assert!(json["preview"]["entries"][2]["originalLocation"].is_null());
        assert_eq!(
            json["preview"]["entries"][2]["attribution"].as_str(),
            Some("original_location_unknown")
        );
    }

    #[test]
    fn offline_unsupported_and_volume_changed_errors_including_midflight_swap() {
        let coord = RecyclePreviewCoordinator::default();

        // 1) 磁盘离线
        let offline = MockBackend::with_probes(
            vec![DriveProbe::Offline],
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(0),
                excluded_unknown_count: 0,
            }),
        );
        let err = execute_preview_with_backend(
            &coord,
            &offline,
            "E",
            Some("serial:EEEE1111"),
            "req-off-1",
        )
        .unwrap_err();
        assert_eq!(err.code, RecycleErrorCode::DriveOffline);
        assert!(err.stale);

        // 2) 非固定盘（可移动盘 DRIVE_REMOVABLE = 2）
        let removable = MockBackend::with_probes(
            vec![DriveProbe::NotFixed(2)],
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(0),
                excluded_unknown_count: 0,
            }),
        );
        let err = execute_preview_with_backend(
            &coord,
            &removable,
            "F",
            Some("serial:FFFF1111"),
            "req-rem-1",
        )
        .unwrap_err();
        assert_eq!(err.code, RecycleErrorCode::UnsupportedDrive);
        assert!(!err.stale);

        // 3) 调用前卷身份不匹配（换卷）
        let swapped = MockBackend::fixed(
            'D',
            "serial:NEW99999",
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(0),
                excluded_unknown_count: 0,
            }),
        );
        let err = execute_preview_with_backend(
            &coord,
            &swapped,
            "D",
            Some("serial:OLD11111"),
            "req-swap-1",
        )
        .unwrap_err();
        assert_eq!(err.code, RecycleErrorCode::VolumeChanged);
        assert!(err.stale);

        // 4) 调用中发生换卷（调用前匹配，调用后二次核验发现卷变化）
        let midflight_swap = MockBackend::with_probes(
            vec![
                DriveProbe::Fixed {
                    root: PathBuf::from("D:\\"),
                    volume_identity: "serial:OLD11111".to_owned(),
                },
                DriveProbe::Fixed {
                    root: PathBuf::from("D:\\"),
                    volume_identity: "serial:NEW22222".to_owned(),
                },
            ],
            Ok(RawBinStats { count: 1, bytes: 100 }),
            Ok(RawEntriesOutcome {
                entries: vec![make_entry("a.txt", Some(r"D:\a"), Some(100), Some(10), true)],
                checked_count: Some(1),
                excluded_unknown_count: 0,
            }),
        );
        let err = execute_preview_with_backend(
            &coord,
            &midflight_swap,
            "D",
            Some("serial:OLD11111"),
            "req-swap-2",
        )
        .unwrap_err();
        assert_eq!(err.code, RecycleErrorCode::VolumeChanged);
        assert!(err.stale);

        // 5) 非法入参（空 requestId / unknown volumeIdentity / 含子路径 driveKey）
        let ok_backend = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(0),
                excluded_unknown_count: 0,
            }),
        );
        assert_eq!(
            execute_preview_with_backend(&coord, &ok_backend, "C:\\Users", Some("serial:AAAA1111"), "r1")
                .unwrap_err()
                .code,
            RecycleErrorCode::InvalidArgument
        );
        assert_eq!(
            execute_preview_with_backend(&coord, &ok_backend, "C", Some("unknown"), "r2")
                .unwrap_err()
                .code,
            RecycleErrorCode::InvalidArgument
        );
        assert_eq!(
            execute_preview_with_backend(&coord, &ok_backend, "C", Some("serial:AAAA1111"), "   ")
                .unwrap_err()
                .code,
            RecycleErrorCode::InvalidArgument
        );
    }

    #[test]
    fn cancelled_and_superseded_requests_drop_late_results() {
        struct BlockingBackend {
            entered: Arc<Barrier>,
            release: Arc<(Mutex<bool>, Condvar)>,
            saw_stop: Arc<AtomicBool>,
        }

        impl RecycleBackend for BlockingBackend {
            fn probe_drive(&self, letter: char) -> DriveProbe {
                DriveProbe::Fixed {
                    root: PathBuf::from(format!("{letter}:\\")),
                    volume_identity: "serial:CCCC1111".to_owned(),
                }
            }

            fn query_stats(&self, _root: &Path) -> Result<RawBinStats, String> {
                Ok(RawBinStats {
                    count: 5,
                    bytes: 5000,
                })
            }

            fn query_entries(
                &self,
                _root: &Path,
                stop: &AtomicBool,
            ) -> Result<RawEntriesOutcome, String> {
                self.entered.wait();
                let (lock, cvar) = &*self.release;
                let mut ready = lock.lock().unwrap();
                while !*ready {
                    ready = cvar.wait(ready).unwrap();
                }
                self.saw_stop.store(stop.load(Ordering::Acquire), Ordering::Release);
                Ok(RawEntriesOutcome {
                    entries: vec![make_entry(
                        "late.txt",
                        Some(r"C:\Late"),
                        Some(5000),
                        Some(1_735_600_999),
                        true,
                    )],
                    checked_count: Some(1),
                    excluded_unknown_count: 0,
                })
            }
        }

        // 场景 1：切盘新请求取代旧请求，旧请求收到 stop 信号且迟到结果被丢弃
        let coord = RecyclePreviewCoordinator::default();
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let saw_stop = Arc::new(AtomicBool::new(false));

        let coord_c = coord.clone();
        let entered_c = Arc::clone(&entered);
        let release_c = Arc::clone(&release);
        let saw_stop_c = Arc::clone(&saw_stop);
        let handle = std::thread::spawn(move || {
            let backend = BlockingBackend {
                entered: entered_c,
                release: release_c,
                saw_stop: saw_stop_c,
            };
            execute_preview_with_backend(
                &coord_c,
                &backend,
                "C",
                Some("serial:CCCC1111"),
                "req-old-c",
            )
        });

        // 等旧请求进入 query_entries 后，发起切盘 D: 的新请求
        entered.wait();
        let backend_d = MockBackend::fixed(
            'D',
            "serial:DDDD2222",
            Ok(RawBinStats {
                count: 1,
                bytes: 128,
            }),
            Ok(RawEntriesOutcome {
                entries: vec![make_entry("fresh.txt", Some(r"D:\New"), Some(128), Some(99), true)],
                checked_count: Some(1),
                excluded_unknown_count: 0,
            }),
        );
        let resp_d = execute_preview_with_backend(
            &coord,
            &backend_d,
            "D",
            Some("serial:DDDD2222"),
            "req-new-d",
        )
        .expect("newer request on D should succeed");
        assert_eq!(resp_d.request_id, "req-new-d");
        assert_eq!(resp_d.drive_key, "D");

        // 放行旧请求：即使底层返回 Ok，也必须被判定为 cancelled 丢弃
        {
            let (lock, cvar) = &*release;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        let late_err = handle.join().unwrap().unwrap_err();
        assert_eq!(late_err.code, RecycleErrorCode::Cancelled);
        assert!(late_err.stale);
        assert!(saw_stop.load(Ordering::Acquire));

        // 场景 2：显式 cancel_request 取消正在运行的请求
        let entered2 = Arc::new(Barrier::new(2));
        let release2 = Arc::new((Mutex::new(false), Condvar::new()));
        let saw_stop2 = Arc::new(AtomicBool::new(false));
        let coord2 = coord.clone();
        let entered2_c = Arc::clone(&entered2);
        let release2_c = Arc::clone(&release2);
        let saw_stop2_c = Arc::clone(&saw_stop2);
        let handle2 = std::thread::spawn(move || {
            let backend = BlockingBackend {
                entered: entered2_c,
                release: release2_c,
                saw_stop: saw_stop2_c,
            };
            execute_preview_with_backend(
                &coord2,
                &backend,
                "C",
                Some("serial:CCCC1111"),
                "req-explicit-cancel",
            )
        });
        entered2.wait();
        assert!(coord.cancel_request("req-explicit-cancel"));
        {
            let (lock, cvar) = &*release2;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        let cancelled_err = handle2.join().unwrap().unwrap_err();
        assert_eq!(cancelled_err.code, RecycleErrorCode::Cancelled);
        assert!(saw_stop2.load(Ordering::Acquire));
    }

    #[test]
    fn missing_attributes_stay_null_and_never_fabricated() {
        let coord = RecyclePreviewCoordinator::default();
        let backend = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats {
                count: 3,
                bytes: 0,
            }),
            Ok(RawEntriesOutcome {
                entries: vec![
                    // size=None, deleted=None, folder=None(本盘路径已证)
                    make_entry("mystery.bin", None, None, None, true),
                    // size=u64::MAX（Shell 哨兵值）-> 归一化为 null
                    make_entry("sentinel-size.tmp", Some(r"C:\Temp"), Some(u64::MAX), None, true),
                    // 真实 0 字节文件 + 有效删除时间 -> 保留 0 与毫秒时间戳，并排在 None 时间之前
                    make_entry("empty-file.txt", Some(r"C:\Temp"), Some(0), Some(1_735_600_000), true),
                ],
                checked_count: Some(3),
                excluded_unknown_count: 0,
            }),
        );

        let resp = execute_preview_with_backend(
            &coord,
            &backend,
            "C",
            Some("serial:AAAA1111"),
            "req-null-1",
        )
        .expect("missing attrs preview");
        let list = resp.preview.entries.as_ref().unwrap();
        assert_eq!(list.len(), 3);

        // 有时间戳的排最前
        assert_eq!(list[0].name, "empty-file.txt");
        assert_eq!(list[0].size_bytes, Some(0));
        assert_eq!(list[0].deleted_at, Some(1_735_600_000_000));
        assert_eq!(list[0].original_location.as_deref(), Some(r"C:\Temp"));

        // 缺失时间/大小/原位置均严格保持 None（序列化为 JSON null）
        let mystery = list.iter().find(|e| e.name == "mystery.bin").unwrap();
        assert_eq!(mystery.size_bytes, None);
        assert_eq!(mystery.deleted_at, None);
        assert_eq!(mystery.original_location, None);
        assert_eq!(
            mystery.attribution,
            RecycleEntryAttribution::OriginalLocationUnknown
        );

        let sentinel = list.iter().find(|e| e.name == "sentinel-size.tmp").unwrap();
        assert_eq!(sentinel.size_bytes, None);
        assert_eq!(sentinel.deleted_at, None);

        let json = serde_json::to_value(&resp).unwrap();
        let entries_json = json["preview"]["entries"].as_array().unwrap();
        let m_json = entries_json
            .iter()
            .find(|v| v["name"].as_str() == Some("mystery.bin"))
            .unwrap();
        assert!(m_json["sizeBytes"].is_null());
        assert!(m_json["deletedAt"].is_null());
        assert!(m_json["originalLocation"].is_null());
        assert_eq!(entries_json[0]["sizeBytes"].as_u64(), Some(0));
    }

    #[test]
    fn statistics_and_entries_fail_independently_and_never_render_empty() {
        let coord = RecyclePreviewCoordinator::default();

        // 1) 统计失败 + 明细成功（非空）-> totalBytes/itemCount 为 null，明细保留，isReliablyEmpty=false
        let stats_fail = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Err("无法查询此盘回收站（0x80070005）".to_owned()),
            Ok(RawEntriesOutcome {
                entries: vec![make_entry("doc.pdf", Some(r"C:\Docs"), Some(2048), Some(100), true)],
                checked_count: Some(1),
                excluded_unknown_count: 0,
            }),
        );
        let r1 = execute_preview_with_backend(
            &coord,
            &stats_fail,
            "C",
            Some("serial:AAAA1111"),
            "req-fail-1",
        )
        .expect("stats failure should not hide valid entries");
        assert_eq!(r1.statistics.status, RecycleSectionStatus::Error);
        assert_eq!(r1.statistics.total_bytes, None);
        assert_eq!(r1.statistics.item_count, None);
        assert_eq!(
            r1.statistics.error.as_ref().unwrap().code,
            RecycleErrorCode::PermissionDenied
        );
        assert_eq!(r1.preview.status, RecycleSectionStatus::Ok);
        assert_eq!(r1.preview.retained_count, Some(1));
        assert!(r1.preview.error.is_none());
        assert!(!r1.is_reliably_empty);
        let j1 = serde_json::to_value(&r1).unwrap();
        assert!(j1["statistics"]["totalBytes"].is_null());
        assert!(j1["statistics"]["itemCount"].is_null());

        // 2) 统计失败 + 明细返回 0 条 -> 严禁渲染空回收站！
        let stats_fail_zero_entries = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Err("无法查询此盘回收站（0x80004005）".to_owned()),
            Ok(RawEntriesOutcome {
                entries: vec![],
                checked_count: Some(0),
                excluded_unknown_count: 0,
            }),
        );
        let r2 = execute_preview_with_backend(
            &coord,
            &stats_fail_zero_entries,
            "C",
            Some("serial:AAAA1111"),
            "req-fail-2",
        )
        .unwrap();
        assert_eq!(r2.statistics.status, RecycleSectionStatus::Error);
        assert_eq!(
            r2.statistics.error.as_ref().unwrap().code,
            RecycleErrorCode::StatsUnavailable
        );
        assert_eq!(r2.preview.status, RecycleSectionStatus::Ok);
        assert!(r2.preview.entries.as_ref().unwrap().is_empty());
        assert!(!r2.is_reliably_empty);
        assert!(r2.preview.may_be_truncated);

        // 3) 统计成功（哪怕是 0 项 0 字节）+ 明细失败 -> entries 严格为 null 且带独立错误码，isReliablyEmpty=false
        let entries_fail = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Ok(RawBinStats { count: 0, bytes: 0 }),
            Err("无法读取回收站明细".to_owned()),
        );
        let r3 = execute_preview_with_backend(
            &coord,
            &entries_fail,
            "C",
            Some("serial:AAAA1111"),
            "req-fail-3",
        )
        .expect("entries failure should preserve statistics");
        assert_eq!(r3.statistics.status, RecycleSectionStatus::Ok);
        assert_eq!(r3.statistics.total_bytes, Some(0));
        assert_eq!(r3.statistics.item_count, Some(0));
        assert!(r3.statistics.error.is_none());
        assert_eq!(r3.preview.status, RecycleSectionStatus::Error);
        assert!(r3.preview.entries.is_none());
        assert_eq!(r3.preview.retained_count, None);
        assert_eq!(r3.preview.checked_count, None);
        assert_eq!(r3.preview.excluded_unknown_count, None);
        assert_eq!(
            r3.preview.error.as_ref().unwrap().code,
            RecycleErrorCode::EntriesUnavailable
        );
        assert!(!r3.is_reliably_empty);
        let j3 = serde_json::to_value(&r3).unwrap();
        assert!(j3["preview"]["entries"].is_null());

        // 4) 统计与明细同时失败 -> 两者分别报错，isReliablyEmpty=false
        let both_fail = MockBackend::fixed(
            'C',
            "serial:AAAA1111",
            Err("无法初始化 Windows 资源管理器".to_owned()),
            Err("无法连接系统回收站".to_owned()),
        );
        let r4 = execute_preview_with_backend(
            &coord,
            &both_fail,
            "C",
            Some("serial:AAAA1111"),
            "req-fail-4",
        )
        .unwrap();
        assert_eq!(
            r4.statistics.error.as_ref().unwrap().code,
            RecycleErrorCode::ShellUnavailable
        );
        assert_eq!(
            r4.preview.error.as_ref().unwrap().code,
            RecycleErrorCode::ShellUnavailable
        );
        assert!(!r4.is_reliably_empty);
    }

    #[test]
    fn recycle_module_contains_no_write_or_payload_apis() {
        let src = include_str!("recycle.rs");
        // 拆分关键字以免在单测字面量本身触发自检
        for forbidden in [
            ["dashao_huo", "::recycle"].concat(),
            ["SHEmpty", "RecycleBin"].concat(),
            ["SHFile", "Operation"].concat(),
            ["IFile", "Operation"].concat(),
            ["shell::", "open_bin"].concat(),
            ["shell::", "reveal"].concat(),
            ["fs::", "remove_"].concat(),
            ["fs::", "write("].concat(),
        ] {
            assert!(
                !src.contains(&forbidden),
                "read-only recycle preview module must not reference {forbidden}"
            );
        }
    }
}
