use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dashao_huo::model::{Advice, Entry, Kind};
use dashao_huo::scan::{browse, Index, Source, Stats, Update};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

mod snapshot;
use crate::evidence::analysis::{AnalysisManager, Live};
#[cfg(test)]
pub(crate) use snapshot::override_stamp_for_test;
pub(crate) use snapshot::{stamp, ScanSnapshot, Stamp};
use snapshot::{LocalFacts, Protections};

/// Demo 五桶定义（顺序与 js/demo/data.js 的 CATS_C 一致）。
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Bucket {
    /// 缓存与残留（cache）
    Cache = 0,
    /// 应用与游戏（app）
    App = 1,
    /// 系统（sys）
    Sys = 2,
    /// 个人数据（data）
    Data = 3,
    /// 其他（other）——无把握的一律归此桶，不硬凑五桶
    Other = 4,
}

impl Bucket {
    pub const ALL: [Bucket; 5] = [
        Bucket::Cache,
        Bucket::App,
        Bucket::Sys,
        Bucket::Data,
        Bucket::Other,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn id(self) -> &'static str {
        match self {
            Bucket::Cache => "cache",
            Bucket::App => "app",
            Bucket::Sys => "sys",
            Bucket::Data => "data",
            Bucket::Other => "other",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Bucket::Cache => "缓存与残留",
            Bucket::App => "应用与游戏",
            Bucket::Sys => "系统",
            Bucket::Data => "个人数据",
            Bucket::Other => "其他",
        }
    }
}

/// 将正式版引擎 `dashao_huo::scan::Source` 枚举映射为前端展示标签（与 `Source::label()` 对齐）。
pub fn source_label(source: Source) -> &'static str {
    match source {
        Source::Mft => "NTFS 快速扫描",
        Source::Snapshot => "磁盘快照",
        Source::Cached => "目录索引",
        Source::Incremental => "USN 增量扫描",
        Source::Directory => "目录扫描",
    }
}

/// 将 `Source` 枚举映射为稳定的机器可读标识。
pub fn source_kind(source: Source) -> &'static str {
    match source {
        Source::Mft => "Mft",
        Source::Snapshot => "Snapshot",
        Source::Cached => "Cached",
        Source::Incremental => "Incremental",
        Source::Directory => "Directory",
    }
}

/// 适配层五桶归类：完全以 `dashao_huo::model::Entry` 的引擎分类 `(Kind, Advice)` 为依据，
/// 不再维护自研文件名规则表。
///
/// 映射规则：
/// - 完整统计且非零大小的条目调用 `dashao_huo::model::analyze(entry)` 获取含实测体积/时间的 `(Kind, Advice)`；
///   未完整或 0 字节条目沿用 `Update::Listed` 中引擎 `classify()` 给出的 `(entry.kind, entry.advice)`，
///   避免因单个跳过项触发 `rules.rs` 完整性门控而丢失 `Temp/Cache` 等目录原有分类。
/// - `Kind::Cache | Kind::Installers` → `Bucket::Cache`（缓存与残留，与 `ui/atlas.rs::bucket_of` 口径一致）。
/// - `Kind::Games | Kind::Apps | Kind::Dev` → `Bucket::App`（应用与游戏，涵盖软件安装/游戏库/开发工具）。
/// - `Kind::Docs | Kind::Media` → `Bucket::Data`（个人数据，涵盖文档资料与影音照片）。
/// - `Kind::Other`：
///   - `Advice::Clean` → `Bucket::Cache`（引擎判定为可清理缓存/临时/转储项）；
///   - `Advice::Suggested` 且为目录 → `Bucket::Cache`（引擎对 `cache/caches/temp/tmp/logs` 目录给出 `Kind::Other + Suggested`）；
///   - `Advice::Protected`：
///     - `Users` / `用户` → `Bucket::Data`（与 `ui/atlas.rs::zone_for` 的 `Zone::User` 一致）；
///     - `$Recycle.Bin` → `Bucket::Cache`；
///     - 其余引擎受保护系统项（如 `Windows`、`Recovery`、`System Volume Information`、`PerfLogs`、`ProgramData`、`System32` 等）→ `Bucket::Sys`（系统）；
///   - 其余（`Advice::Review` 或无把握的 `Kind::Other` 文件）→ `Bucket::Other`（其他）。
pub fn bucket_from_entry(entry: &Entry) -> Bucket {
    let (kind, advice) = if entry.complete && entry.size > 0 {
        let (k, a, _) = dashao_huo::model::analyze(entry);
        (k, a)
    } else {
        (entry.kind, entry.advice)
    };

    match kind {
        Kind::Cache | Kind::Installers => Bucket::Cache,
        Kind::Games | Kind::Apps | Kind::Dev => Bucket::App,
        Kind::Docs | Kind::Media => Bucket::Data,
        Kind::Other => match advice {
            Advice::Clean => Bucket::Cache,
            Advice::Suggested if entry.is_dir => Bucket::Cache,
            Advice::Protected => {
                let lower = entry.name.to_ascii_lowercase();
                if lower == "users" || entry.name == "用户" {
                    Bucket::Data
                } else if lower == "$recycle.bin" {
                    Bucket::Cache
                } else {
                    Bucket::Sys
                }
            }
            _ => Bucket::Other,
        },
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryTotal {
    pub id: &'static str,
    pub label: &'static str,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildSummary {
    pub name: String,
    pub bytes: u64,
    pub is_dir: bool,
    pub bucket: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStartAck {
    pub scan_id: u64,
    pub root: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressPayload {
    pub scan_id: u64,
    pub root: String,
    pub child_name: String,
    pub child_bucket: &'static str,
    pub done_children: usize,
    pub total_children: usize,
    pub visited: u64,
    pub bytes_so_far: u64,
    /// 口径说明：来自引擎 `Update::Progress(visited, skipped)` 的 `skipped`（包含权限不足、路径/读取失败以及跳过的符号链接/重解析点）。
    pub unreadable: u64,
    pub skipped: u64,
    pub mft_done: u64,
    pub mft_total: u64,
    pub source: &'static str,
    pub source_kind: &'static str,
    pub phase: &'static str,
    pub elapsed_ms: u64,
    pub categories: Vec<CategoryTotal>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCompletePayload {
    pub scan_id: u64,
    pub root: String,
    /// 逻辑总量 = 直接子项逻辑大小总和 + `stats.hidden_file_bytes`（与正式版 `page/scope.rs` 的 FolderSize 一致）。
    pub total_bytes: u64,
    pub visited: u64,
    pub incomplete: bool,
    /// 口径说明：对应引擎 `skipped` 累计值（权限不足/路径错误/跳过链接等）。
    pub unreadable: u64,
    pub skipped: u64,
    pub source: &'static str,
    pub source_kind: &'static str,
    pub elapsed_ms: u64,
    pub truncated: bool,
    pub hidden_file_bytes: u64,
    pub indexed_dirs: usize,
    pub fallback: Option<String>,
    pub categories: Vec<CategoryTotal>,
    pub children: Vec<ChildSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDiagnosticsPayload {
    pub source: &'static str,
    pub source_kind: &'static str,
    pub elapsed_ms: u64,
    pub mft_elapsed_ms: u64,
    pub measure_elapsed_ms: u64,
    pub insights_elapsed_ms: u64,
    pub journal_elapsed_ms: u64,
    pub snapshot_elapsed_ms: u64,
    pub truncated: bool,
    pub indexed_dirs: usize,
    pub fallback: Option<String>,
    pub reused: usize,
    pub changed_dirs: usize,
    pub journal_fallback: bool,
    pub cache_error: bool,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Pending,
    Ready,
    Failed,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceFailureReason {
    Truncated,
    MissingIndex,
    RootIdentityMismatch,
    ProtectionReadFailed,
    CancelledOrInvalidated,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanEvidenceStatusPayload {
    pub scan_id: u64,
    pub generation: u64,
    pub root: String,
    pub status: EvidenceStatus,
    pub evidence_ready: bool,
    pub reason: Option<EvidenceFailureReason>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanEnhancedPayload {
    pub scan_id: u64,
    pub generation: u64,
    pub evidence_ready: bool,
    pub root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<EvidenceFailureReason>,
    pub diagnostics: ScanDiagnosticsPayload,
    pub insight_count: usize,
    pub suggestion_count: usize,
    pub identity_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCancelledPayload {
    pub scan_id: u64,
    pub root: String,
    pub done_children: usize,
    pub total_children: usize,
    pub visited: u64,
    pub bytes_so_far: u64,
    pub unreadable: u64,
    pub skipped: u64,
    pub mft_done: u64,
    pub mft_total: u64,
    pub source: &'static str,
    pub source_kind: &'static str,
    pub elapsed_ms: u64,
    pub incomplete: bool,
    pub categories: Vec<CategoryTotal>,
    pub children: Vec<ChildSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanErrorPayload {
    pub scan_id: u64,
    pub root: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum ScanEvent {
    Progress(ScanProgressPayload),
    Complete(ScanCompletePayload),
    Enhanced(ScanEnhancedPayload),
    Cancelled(ScanCancelledPayload),
    Error(ScanErrorPayload),
}

fn build_categories(totals: &[u64; 5]) -> Vec<CategoryTotal> {
    Bucket::ALL
        .iter()
        .map(|&b| CategoryTotal {
            id: b.id(),
            label: b.label(),
            bytes: totals[b.index()],
        })
        .collect()
}

/// 按盘保留已登记证据快照的最大槽位数；超出上限时淘汰最久未使用的非前台槽。
pub const MAX_EVIDENCE_SLOTS: usize = 4;

fn slot_root_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    normalize_root_path(trimmed)
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub(crate) fn slot_root_key_from_path(path: &Path) -> String {
    slot_root_key(&path.to_string_lossy())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SlotKey {
    root_key: String,
    identity: Option<Stamp>,
}

struct ScanSlot {
    key: SlotKey,
    root_path: PathBuf,
    root_display: String,
    scan_id: u64,
    generation: u64,
    stop: Arc<AtomicBool>,
    snapshot: Option<Arc<ScanSnapshot>>,
    evidence: Option<crate::ai_analysis::ScanEvidence>,
    snapshot_error: Option<String>,
    snapshot_error_reason: Option<EvidenceFailureReason>,
    last_used: u64,
}

#[derive(Default)]
struct ScanActive {
    next_id: u64,
    generation: u64,
    snapshot_seq: u64,
    use_clock: u64,

    // 全局单活跃扫描任务（不做双盘并行；用于发送侧 is_current 过滤与未入槽前的 pending/取消回读）
    active_scan_id: u64,
    active_scan_generation: u64,
    active_scan_root: String,
    active_scan_root_key: String,
    active_scan_cancel: Option<Arc<AtomicBool>>,
    active_scan_invalidated: bool,
    active_scan_error_reason: Option<EvidenceFailureReason>,

    // 按（规范化 root + 卷身份 stamp）保留的已登记快照槽（最多 MAX_EVIDENCE_SLOTS 槽）
    slots: Vec<ScanSlot>,

    // 全局单份前台上下文（票据、分析任务、预览修订）
    foreground_scan_id: u64,
    preview_revision: u64,
    prepared: Option<crate::evidence::Prepared>,
    analyzing: bool,
    jobs: AnalysisManager,
}

impl ScanActive {
    fn next_use_tick(&mut self) -> u64 {
        self.use_clock = self.use_clock.wrapping_add(1).max(1);
        self.use_clock
    }

    fn next_snapshot_version(&mut self) -> u64 {
        self.snapshot_seq = self.snapshot_seq.wrapping_add(1).max(1);
        self.snapshot_seq
    }

    fn clear_foreground_work(&mut self) {
        self.jobs.invalidate();
        self.prepared = None;
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.analyzing = false;
        self.generation = self.generation.wrapping_add(1);
    }

    fn foreground_slot(&self) -> Option<&ScanSlot> {
        if self.foreground_scan_id == 0 {
            return None;
        }
        self.slots
            .iter()
            .find(|s| s.scan_id == self.foreground_scan_id)
    }

    fn foreground_snapshot(&self) -> Option<Arc<ScanSnapshot>> {
        self.foreground_slot()
            .filter(|s| !s.stop.load(Ordering::Acquire))
            .and_then(|s| s.snapshot.clone())
    }

    fn evict_slot_index(&mut self, idx: usize) -> ScanSlot {
        let slot = self.slots.remove(idx);
        slot.stop.store(true, Ordering::Release);
        if self.foreground_scan_id == slot.scan_id {
            self.clear_foreground_work();
            self.foreground_scan_id = 0;
        }
        slot
    }

    fn evict_slots_for_root_key(&mut self, root_key: &str) {
        if root_key.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.slots.len() {
            if self.slots[i].key.root_key == root_key {
                self.evict_slot_index(i);
            } else {
                i += 1;
            }
        }
    }

    fn evict_lru_if_needed(&mut self) {
        while self.slots.len() > MAX_EVIDENCE_SLOTS {
            let victim = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.scan_id != self.foreground_scan_id)
                .min_by_key(|(_, s)| (s.last_used, s.scan_id))
                .map(|(i, _)| i)
                .or_else(|| {
                    self.slots
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, s)| (s.last_used, s.scan_id))
                        .map(|(i, _)| i)
                });
            let Some(idx) = victim else {
                break;
            };
            self.evict_slot_index(idx);
        }
    }

    fn invalidate_scan_id(&mut self, scan_id: u64) {
        if scan_id == 0 {
            return;
        }
        let mut cleared_foreground = false;
        if let Some(idx) = self.slots.iter().position(|s| s.scan_id == scan_id) {
            let was_fg = self.foreground_scan_id == scan_id;
            self.evict_slot_index(idx);
            cleared_foreground = was_fg;
        }
        if self.active_scan_id == scan_id {
            self.active_scan_invalidated = true;
            self.active_scan_error_reason = Some(EvidenceFailureReason::CancelledOrInvalidated);
            if let Some(cancel) = &self.active_scan_cancel {
                cancel.store(true, Ordering::SeqCst);
            }
        }
        if self.foreground_scan_id == scan_id && !cleared_foreground {
            self.clear_foreground_work();
            self.foreground_scan_id = 0;
        }
    }

    fn begin_task_locked(&mut self, root: Option<&Path>) -> (u64, Arc<AtomicBool>) {
        if let Some(prev) = self.active_scan_cancel.take() {
            prev.store(true, Ordering::SeqCst);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.clear_foreground_work();
        self.active_scan_id = id;
        self.active_scan_generation = self.generation;
        self.active_scan_invalidated = false;
        self.active_scan_error_reason = None;
        self.active_scan_cancel = Some(Arc::clone(&cancel));
        self.foreground_scan_id = id;

        if let Some(root_path) = root {
            let root_str = root_path.to_string_lossy().to_string();
            let root_key = slot_root_key(&root_str);
            self.active_scan_root = root_str;
            self.active_scan_root_key = root_key.clone();
            // 同盘新一轮扫描在登记完成前即作废该盘旧槽，不得影响其他盘已登记槽。
            self.evict_slots_for_root_key(&root_key);
        } else {
            self.active_scan_root.clear();
            self.active_scan_root_key.clear();
        }
        (id, cancel)
    }
}

#[derive(Clone)]
pub(crate) struct BrowseSlot {
    pub scan_id: u64,
    pub generation: u64,
    pub snapshot_version: u64,
    pub root_key: String,
    pub root_path: PathBuf,
    pub root_display: String,
    pub root_identity: Stamp,
    pub snapshot: Arc<ScanSnapshot>,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManagerAuditState {
    pub foreground_scan_id: u64,
    pub foreground_generation: u64,
    pub preview_revision: u64,
    pub use_clock: u64,
    pub active_scan_id: u64,
    pub has_prepared: bool,
    pub analyzing: bool,
    pub slots: Vec<(u64, u64, u64, String, u64, usize, usize)>,
}

#[derive(Clone, Default)]
pub struct ScanManager {
    inner: Arc<Mutex<ScanActive>>,
}

impl ScanManager {
    /// 启动新扫描前先取消旧任务并递增 `active_scan_id`；旧任务在发送侧按 `is_current(scan_id)` 过滤，不得再发事件。
    /// 不清空其他盘已登记快照槽；待 `set_root`（或 `begin_task_for_root`）绑定目标盘后仅作废同盘旧槽。
    pub fn begin_task(&self) -> (u64, Arc<AtomicBool>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.begin_task_locked(None)
    }

    /// 原子启动目标盘扫描：取消旧运行任务、作废全局前台票据/分析并仅作废同盘旧槽（保留其他盘槽）。
    pub fn begin_task_for_root(&self, root: &Path) -> (u64, Arc<AtomicBool>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.begin_task_locked(Some(root))
    }

    pub(crate) fn set_root(&self, scan_id: u64, root: String) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active_scan_id == scan_id {
            let root_key = slot_root_key(&root);
            guard.active_scan_root = root;
            guard.active_scan_root_key = root_key.clone();
            guard.evict_slots_for_root_key(&root_key);
        }
    }

    fn abort_failed_spawn(&self, raw_path: Option<&str>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active_scan_cancel.is_some() {
            let running_id = guard.active_scan_id;
            guard.invalidate_scan_id(running_id);
        } else {
            guard.clear_foreground_work();
        }
        if let Some(p) = raw_path {
            let root_key = slot_root_key(p);
            guard.evict_slots_for_root_key(&root_key);
        }
    }

    /// 按 `scan_id` 只读回读对应盘槽或活跃扫描的证据登记状态（不触发扫描、不建索引、不发网络请求）。
    /// 查不到 / 已淘汰 / 换卷统一返回 `failed(cancelled_or_invalidated)`。
    pub fn evidence_status(&self, scan_id: u64) -> ScanEvidenceStatusPayload {
        if scan_id == 0 {
            return ScanEvidenceStatusPayload {
                scan_id,
                generation: 0,
                root: String::new(),
                status: EvidenceStatus::Failed,
                evidence_ready: false,
                reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
            };
        }

        let slot_probe = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = guard.slots.iter().find(|s| s.scan_id == scan_id) {
                if slot.stop.load(Ordering::Acquire) {
                    return ScanEvidenceStatusPayload {
                        scan_id,
                        generation: slot.generation,
                        root: slot.root_display.clone(),
                        status: EvidenceStatus::Failed,
                        evidence_ready: false,
                        reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
                    };
                }
                if let Some(snapshot) = slot.snapshot.clone() {
                    Some((
                        snapshot,
                        slot.root_path.clone(),
                        slot.root_display.clone(),
                        slot.key.identity,
                    ))
                } else {
                    let reason = slot
                        .snapshot_error_reason
                        .unwrap_or(EvidenceFailureReason::CancelledOrInvalidated);
                    return ScanEvidenceStatusPayload {
                        scan_id,
                        generation: slot.generation,
                        root: slot.root_display.clone(),
                        status: EvidenceStatus::Failed,
                        evidence_ready: false,
                        reason: Some(reason),
                    };
                }
            } else if guard.active_scan_id == scan_id {
                let root = guard.active_scan_root.clone();
                let generation = guard.active_scan_generation;
                if let Some(reason) = guard.active_scan_error_reason {
                    return ScanEvidenceStatusPayload {
                        scan_id,
                        generation,
                        root,
                        status: EvidenceStatus::Failed,
                        evidence_ready: false,
                        reason: Some(reason),
                    };
                }
                let inactive = guard.active_scan_invalidated
                    || guard
                        .active_scan_cancel
                        .as_ref()
                        .is_none_or(|flag| flag.load(Ordering::Acquire));
                if inactive {
                    return ScanEvidenceStatusPayload {
                        scan_id,
                        generation,
                        root,
                        status: EvidenceStatus::Failed,
                        evidence_ready: false,
                        reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
                    };
                }
                return ScanEvidenceStatusPayload {
                    scan_id,
                    generation,
                    root,
                    status: EvidenceStatus::Pending,
                    evidence_ready: false,
                    reason: None,
                };
            } else {
                return ScanEvidenceStatusPayload {
                    scan_id,
                    generation: 0,
                    root: String::new(),
                    status: EvidenceStatus::Failed,
                    evidence_ready: false,
                    reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
                };
            }
        };

        let (snapshot, root_path, root_display, expected_identity) = slot_probe.unwrap();
        if expected_identity.is_none() || stamp(&root_path) != expected_identity {
            self.invalidate_scan(scan_id);
            return ScanEvidenceStatusPayload {
                scan_id,
                generation: snapshot.generation,
                root: root_display,
                status: EvidenceStatus::Failed,
                evidence_ready: false,
                reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
            };
        }
        if snapshot.stop.load(Ordering::Acquire) {
            return ScanEvidenceStatusPayload {
                scan_id,
                generation: snapshot.generation,
                root: root_display,
                status: EvidenceStatus::Failed,
                evidence_ready: false,
                reason: Some(EvidenceFailureReason::CancelledOrInvalidated),
            };
        }
        if snapshot.ready() {
            return ScanEvidenceStatusPayload {
                scan_id,
                generation: snapshot.generation,
                root: root_display,
                status: EvidenceStatus::Ready,
                evidence_ready: true,
                reason: None,
            };
        }
        let reason = if snapshot.truncated {
            EvidenceFailureReason::Truncated
        } else {
            EvidenceFailureReason::MissingIndex
        };
        ScanEvidenceStatusPayload {
            scan_id,
            generation: snapshot.generation,
            root: root_display,
            status: EvidenceStatus::Failed,
            evidence_ready: false,
            reason: Some(reason),
        }
    }

    // Only called from Update::Done, never from the earlier capacity event.
    fn register(
        &self,
        state: &mut AdapterState,
        payload: &ScanCompletePayload,
    ) -> Option<(u64, bool, Option<EvidenceFailureReason>)> {
        self.register_with_protections(state, payload, Protections::read())
    }

    fn register_with_protections(
        &self,
        state: &mut AdapterState,
        payload: &ScanCompletePayload,
        protection: Result<Protections, String>,
    ) -> Option<(u64, bool, Option<EvidenceFailureReason>)> {
        let root = &state.root_path;
        let identity = state.identity.filter(|id| stamp(root) == Some(*id));
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let stop = guard.active_scan_cancel.as_ref()?.clone();
        if guard.active_scan_id != state.scan_id
            || guard.active_scan_invalidated
            || stop.load(Ordering::Acquire)
        {
            return None;
        }
        let generation = guard.generation.max(guard.active_scan_generation);
        let root_display = if !state.root_str.is_empty() {
            state.root_str.clone()
        } else {
            guard.active_scan_root.clone()
        };
        if guard.active_scan_root.is_empty() {
            guard.active_scan_root = root_display.clone();
        }
        let root_key = slot_root_key_from_path(root);
        guard.active_scan_root_key = root_key.clone();
        guard.evict_slots_for_root_key(&root_key);

        let last_used = guard.next_use_tick();
        let (slot, ready, reason) = match (identity, protection) {
            (Some(id), Ok(protections)) => {
                let mut bucket_totals = [0u64; 5];
                for cat in &payload.categories {
                    if let Some(bucket) = Bucket::ALL.iter().find(|b| b.id() == cat.id) {
                        bucket_totals[bucket.index()] = cat.bytes;
                    }
                }
                let snapshot_version = guard.next_snapshot_version();
                let snapshot = ScanSnapshot {
                    scan_id: state.scan_id,
                    generation,
                    snapshot_version,
                    root: root.clone(),
                    identity: id,
                    index: state.indexed.clone(),
                    direct: std::mem::take(&mut state.entries)
                        .into_iter()
                        .filter(|e| e.is_dir && e.path.parent() == Some(root))
                        .map(|entry| (entry.path.clone(), entry))
                        .collect(),
                    bucket_totals,
                    detail_cards: Default::default(),
                    incomplete: payload.incomplete,
                    skipped: payload.skipped,
                    truncated: payload.truncated,
                    protections,
                    stop: Arc::clone(&stop),
                    local: std::mem::take(&mut state.local),
                };
                let ready = snapshot.ready();
                let reason = if ready {
                    None
                } else if snapshot.truncated {
                    Some(EvidenceFailureReason::Truncated)
                } else {
                    Some(EvidenceFailureReason::MissingIndex)
                };
                let evidence = ready.then(|| crate::ai_analysis::ScanEvidence::from(payload));
                (
                    ScanSlot {
                        key: SlotKey {
                            root_key,
                            identity: Some(id),
                        },
                        root_path: root.clone(),
                        root_display,
                        scan_id: state.scan_id,
                        generation,
                        stop,
                        snapshot: Some(Arc::new(snapshot)),
                        evidence,
                        snapshot_error: None,
                        snapshot_error_reason: reason,
                        last_used,
                    },
                    ready,
                    reason,
                )
            }
            (id, Err(e)) => (
                ScanSlot {
                    key: SlotKey {
                        root_key,
                        identity: id,
                    },
                    root_path: root.clone(),
                    root_display,
                    scan_id: state.scan_id,
                    generation,
                    stop,
                    snapshot: None,
                    evidence: None,
                    snapshot_error: Some(e),
                    snapshot_error_reason: Some(EvidenceFailureReason::ProtectionReadFailed),
                    last_used,
                },
                false,
                Some(EvidenceFailureReason::ProtectionReadFailed),
            ),
            (None, Ok(_)) => (
                ScanSlot {
                    key: SlotKey {
                        root_key,
                        identity: None,
                    },
                    root_path: root.clone(),
                    root_display,
                    scan_id: state.scan_id,
                    generation,
                    stop,
                    snapshot: None,
                    evidence: None,
                    snapshot_error: Some("扫描根已变化或无法核对，请重新扫描".into()),
                    snapshot_error_reason: Some(EvidenceFailureReason::RootIdentityMismatch),
                    last_used,
                },
                false,
                Some(EvidenceFailureReason::RootIdentityMismatch),
            ),
        };

        guard.slots.push(slot);
        guard.foreground_scan_id = state.scan_id;
        guard.evict_lru_if_needed();
        Some((generation, ready, reason))
    }

    pub fn invalidate_preview(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.jobs.invalidate();
        guard.preview_revision = guard.preview_revision.wrapping_add(1);
        guard.prepared = None;
    }

    pub fn begin_preview(&self, scan_id: u64) -> Result<(Arc<ScanSnapshot>, u64), String> {
        if scan_id == 0 {
            return Err("本次扫描已失效".into());
        }
        let (snapshot, root_path, expected_identity) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(idx) = guard.slots.iter().position(|s| s.scan_id == scan_id) {
                if guard.slots[idx].stop.load(Ordering::Acquire) {
                    guard.evict_slot_index(idx);
                    return Err("本次扫描已失效".into());
                }
                let slot = &guard.slots[idx];
                let Some(snapshot) = slot.snapshot.clone() else {
                    return Err(slot
                        .snapshot_error
                        .clone()
                        .unwrap_or_else(|| "扫描证据尚未就绪或已取消".into()));
                };
                (snapshot, slot.root_path.clone(), slot.key.identity)
            } else if guard.active_scan_id == scan_id && !guard.active_scan_invalidated {
                return Err("扫描证据尚未就绪或已取消".into());
            } else {
                return Err("本次扫描已失效".into());
            }
        };

        if expected_identity.is_none()
            || stamp(&root_path) != expected_identity
            || snapshot.stop.load(Ordering::Acquire)
        {
            self.invalidate_scan(scan_id);
            return Err("扫描根或保护范围已变化，请重新扫描".into());
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = guard.slots.iter().position(|s| {
            s.scan_id == scan_id
                && s.snapshot
                    .as_ref()
                    .is_some_and(|cur| Arc::ptr_eq(cur, &snapshot))
        }) else {
            return Err("本次扫描已失效".into());
        };
        if guard.slots[idx].stop.load(Ordering::Acquire) {
            guard.evict_slot_index(idx);
            return Err("本次扫描已失效".into());
        }
        let tick = guard.next_use_tick();
        guard.slots[idx].last_used = tick;
        if guard.foreground_scan_id != scan_id {
            guard.jobs.invalidate();
            guard.prepared = None;
            guard.analyzing = false;
            guard.generation = guard.generation.wrapping_add(1);
            guard.foreground_scan_id = scan_id;
        }
        guard.preview_revision = guard.preview_revision.wrapping_add(1);
        guard.prepared = None;
        Ok((snapshot, guard.preview_revision))
    }

    pub fn finish_preview(
        &self,
        snapshot: &Arc<ScanSnapshot>,
        revision: u64,
        prepared: Option<crate::evidence::Prepared>,
    ) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard
            .foreground_snapshot()
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, snapshot))
            || guard.preview_revision != revision
            || snapshot.stop.load(Ordering::Acquire)
        {
            return Err("扫描或配置已变化，请重新确认".into());
        }
        guard.prepared = prepared;
        Ok(())
    }

    /// 仅失效命中 `scan_id` 的盘槽 / 前台状态，不得连带清理其他盘槽。
    pub fn invalidate_scan(&self, scan_id: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.invalidate_scan_id(scan_id);
    }

    /// 严格只读：按 `scan_id` 定位多槽快照表中已登记且未停用的盘槽，不触发扫描、不修改
    /// `foreground_scan_id` / `generation` / `last_used` / `prepared` / `jobs` / `slots` 或索引。
    pub(crate) fn browse_slot_readonly(&self, scan_id: u64) -> Option<BrowseSlot> {
        if scan_id == 0 {
            return None;
        }
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let slot = guard.slots.iter().find(|s| s.scan_id == scan_id)?;
        if slot.stop.load(Ordering::Acquire) {
            return None;
        }
        let snapshot = slot.snapshot.as_ref()?.clone();
        let root_identity = slot.key.identity?;
        if snapshot.stop.load(Ordering::Acquire) {
            return None;
        }
        Some(BrowseSlot {
            scan_id: slot.scan_id,
            generation: slot.generation,
            snapshot_version: snapshot.snapshot_version,
            root_key: slot.key.root_key.clone(),
            root_path: slot.root_path.clone(),
            root_display: slot.root_display.clone(),
            root_identity,
            snapshot,
        })
    }

    #[cfg(test)]
    pub(crate) fn audit_state(&self) -> ManagerAuditState {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let slots = guard
            .slots
            .iter()
            .map(|s| {
                let snap_ptr = s
                    .snapshot
                    .as_ref()
                    .map_or(0usize, |sn| Arc::as_ptr(sn) as usize);
                let idx_ptr = s
                    .snapshot
                    .as_ref()
                    .and_then(|sn| sn.index.as_ref())
                    .map_or(0usize, |ix| Arc::as_ptr(ix) as usize);
                (
                    s.scan_id,
                    s.generation,
                    s.snapshot.as_ref().map_or(0, |sn| sn.snapshot_version),
                    s.key.root_key.clone(),
                    s.last_used,
                    snap_ptr,
                    idx_ptr,
                )
            })
            .collect();
        ManagerAuditState {
            foreground_scan_id: guard.foreground_scan_id,
            foreground_generation: guard.generation,
            preview_revision: guard.preview_revision,
            use_clock: guard.use_clock,
            active_scan_id: guard.active_scan_id,
            has_prepared: guard.prepared.is_some(),
            analyzing: guard.analyzing,
            slots,
        }
    }

    #[cfg(test)]
    pub(crate) fn register_test_slot_without_index(&self, root: &Path) -> (u64, u64) {
        let norm_root = normalize_root_path(&root.to_string_lossy());
        let root_str = norm_root.to_string_lossy().to_string();
        let (scan_id, _cancel) = self.begin_task_for_root(&norm_root);
        let mut state = AdapterState::new(scan_id, norm_root.clone(), root_str);
        state.indexed = None;
        let payload = state.make_complete();
        let (generation, _, _) = self
            .register(&mut state, &payload)
            .expect("register test slot without index");
        self.finish_task(scan_id);
        (scan_id, generation)
    }

    #[cfg(test)]
    pub(crate) fn expire_ticket(&self) {
        self.inner.lock().unwrap().prepared.as_mut().unwrap().issued -= Duration::from_secs(301);
    }

    #[cfg(test)]
    pub(crate) fn slot_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .slots
            .len()
    }

    #[cfg(test)]
    pub(crate) fn foreground_scan_id(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .foreground_scan_id
    }

    #[cfg(test)]
    pub(crate) fn foreground_generation(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
    }

    pub(crate) fn begin_job(
        &self,
        ticket: &str,
        refresh: bool,
        create: impl FnOnce(&crate::evidence::Prepared, u64) -> Arc<Live>,
    ) -> Result<(crate::evidence::Prepared, Arc<Live>), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let p = guard
            .prepared
            .as_ref()
            .ok_or("确认票据已使用或扫描、配置已失效，请重新确认")?;
        if ticket != p.ticket {
            return Err("确认票据不匹配或已失效".into());
        }
        if p.issued.elapsed() >= Duration::from_secs(300) {
            guard.prepared = None;
            return Err("确认票据已过期，请重新确认".into());
        }
        if !guard
            .foreground_snapshot()
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &p.snapshot) && s.ready())
        {
            return Err("扫描快照已失效，请重新扫描".into());
        }
        if guard.analyzing || !guard.jobs.available(refresh) {
            return Err("已有活动分析，请先暂停或取消".into());
        }
        let prepared = guard.prepared.take().unwrap();
        let live = guard
            .jobs
            .install(|generation| create(&prepared, generation));
        Ok((prepared, live))
    }

    pub(crate) fn job_filter(&self) -> impl Fn(&str, u64, u64) -> bool + Send + 'static {
        let inner = Arc::downgrade(&self.inner);
        move |id, scan, generation| {
            inner.upgrade().is_some_and(|state| {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .jobs
                    .accepts(id, scan, generation)
            })
        }
    }
    pub(crate) fn job(&self, id: &str) -> Result<Arc<Live>, String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .get(id)
    }

    pub(crate) fn review_session(
        &self,
    ) -> Result<(Arc<ScanSnapshot>, Arc<crate::evidence::analysis::Review>), String> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.jobs.busy() {
            return Err("分析尚未发布".into());
        }
        Ok((
            guard.foreground_snapshot().ok_or("请重新扫描")?,
            guard.jobs.review.clone(),
        ))
    }

    pub(crate) fn active_snapshot(&self) -> Result<Arc<ScanSnapshot>, String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .foreground_snapshot()
            .ok_or("请重新扫描以核对发布范围".into())
    }

    pub(crate) fn clear_drafts(&self, dir: &Path) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.jobs.busy() {
            return Err("请先取消正在进行的分析".into());
        }
        guard.prepared = None;
        guard.preview_revision = guard.preview_revision.wrapping_add(1);
        crate::evidence::analysis::clear(dir)
    }

    pub fn begin_analysis(&self, scan_id: u64) -> Result<crate::ai_analysis::ScanEvidence, String> {
        if scan_id == 0 {
            return Err("本次扫描尚未完成或已失效，请等待扫描完成后再分析".to_owned());
        }
        let (evidence, root_path, expected_identity, snapshot) = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let slot = guard
                .slots
                .iter()
                .find(|s| s.scan_id == scan_id && !s.stop.load(Ordering::Acquire))
                .ok_or("本次扫描尚未完成或已失效，请等待扫描完成后再分析")?;
            let evidence = slot
                .evidence
                .clone()
                .ok_or("本次扫描尚未完成或已失效，请等待扫描完成后再分析")?;
            let snapshot = slot
                .snapshot
                .clone()
                .ok_or("本次扫描尚未完成或已失效，请等待扫描完成后再分析")?;
            (evidence, slot.root_path.clone(), slot.key.identity, snapshot)
        };
        if expected_identity.is_none() || stamp(&root_path) != expected_identity {
            self.invalidate_scan(scan_id);
            return Err("扫描根或保护范围已变化，请重新扫描".to_owned());
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = guard.slots.iter().position(|s| {
            s.scan_id == scan_id
                && !s.stop.load(Ordering::Acquire)
                && s.snapshot
                    .as_ref()
                    .is_some_and(|cur| Arc::ptr_eq(cur, &snapshot))
        }) else {
            return Err("本次扫描尚未完成或已失效，请等待扫描完成后再分析".to_owned());
        };
        if guard.analyzing || guard.jobs.busy() {
            return Err("本次扫描正在分析中，请稍候".to_owned());
        }
        let tick = guard.next_use_tick();
        guard.slots[idx].last_used = tick;
        if guard.foreground_scan_id != scan_id {
            guard.jobs.invalidate();
            guard.prepared = None;
            guard.preview_revision = guard.preview_revision.wrapping_add(1);
            guard.generation = guard.generation.wrapping_add(1);
            guard.foreground_scan_id = scan_id;
        }
        guard.analyzing = true;
        Ok(evidence)
    }

    pub fn finish_analysis(&self, scan_id: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.foreground_scan_id == scan_id {
            guard.analyzing = false;
        }
    }

    pub fn analysis_current(&self, scan_id: u64) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.foreground_scan_id == scan_id
            && guard.foreground_snapshot().is_some_and(|s| s.ready())
    }

    /// 校验 `scan_id` 是否仍为当前活跃扫描任务（用于发送侧过滤过期 Update 与被抢占任务）。
    pub fn is_current(&self, scan_id: u64) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.active_scan_id == scan_id
    }

    /// 仅作废当前活跃扫描（或空闲时的当前前台槽），不得连带清理其他盘已登记槽；保留 `active_scan_id` 使被取消线程仍可上报 `scan-cancelled`。
    pub fn stop(&self) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let has_running = guard.active_scan_cancel.is_some();
        let target_id = if has_running {
            guard.active_scan_id
        } else {
            guard.foreground_scan_id
        };
        if target_id != 0 {
            guard.invalidate_scan_id(target_id);
        } else {
            guard.clear_foreground_work();
        }
        has_running
    }

    /// 线程结束时清理当前运行任务句柄（仅当自己仍是 `active_scan_id`）。
    pub fn finish_task(&self, scan_id: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active_scan_id == scan_id {
            guard.active_scan_cancel = None;
        }
    }
}

struct FinishGuard {
    manager: ScanManager,
    scan_id: u64,
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        self.manager.finish_task(self.scan_id);
    }
}

struct AdapterState {
    scan_id: u64,
    identity: Option<Stamp>,
    local: LocalFacts,
    root_path: PathBuf,
    root_str: String,
    entries: Vec<Entry>,
    measured: Vec<bool>,
    any_incomplete_child: bool,
    visited: u64,
    skipped: u64,
    mft_done: u64,
    mft_total: u64,
    stats: Stats,
    indexed: Option<Arc<Index>>,
    phase: &'static str,
    last_child_name: String,
    last_child_bucket: &'static str,
    capacity_ready: bool,
    complete_sent: bool,
    insight_count: usize,
    suggestion_count: usize,
    identity_count: usize,
    started_at: Instant,
    last_size_emit: Option<Instant>,
    terminal_sent: bool,
}

impl AdapterState {
    fn new(scan_id: u64, root_path: PathBuf, root_str: String) -> Self {
        Self {
            scan_id,
            identity: stamp(&root_path),
            local: LocalFacts::default(),
            root_path,
            root_str,
            entries: Vec::new(),
            measured: Vec::new(),
            any_incomplete_child: false,
            visited: 0,
            skipped: 0,
            mft_done: 0,
            mft_total: 0,
            stats: Stats::default(),
            indexed: None,
            phase: "listing",
            last_child_name: String::new(),
            last_child_bucket: Bucket::Other.id(),
            capacity_ready: false,
            complete_sent: false,
            insight_count: 0,
            suggestion_count: 0,
            identity_count: 0,
            started_at: Instant::now(),
            last_size_emit: None,
            terminal_sent: false,
        }
    }

    fn elapsed_ms(&self) -> u64 {
        let stats_ms = u64::try_from(self.stats.elapsed.as_millis()).unwrap_or(u64::MAX);
        if stats_ms > 0 {
            stats_ms
        } else {
            u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
        }
    }

    /// 参照 `rust-ui/src/ui/overview.rs::direct_indices` 按父路径筛选直接子项索引；
    /// 正常 `Update::Listed` 全为直接子项，若因路径前缀差异未命中则回退为全部 `Listed` 行。
    fn direct_indices(&self) -> Vec<usize> {
        let direct: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.path.parent() == Some(self.root_path.as_path()))
            .map(|(i, _)| i)
            .collect();
        if direct.is_empty() && !self.entries.is_empty() {
            (0..self.entries.len()).collect()
        } else {
            direct
        }
    }

    /// 汇总已完成直接子项（或全部直接子项）的五桶字节与子项列表，并把 `stats.hidden_file_bytes`
    /// （引擎省略的顶层 `.dll/.exe/.sys/.tmp/.temp/.log` 独立文件字节和，无单文件明细）按保守原则并入 `other`（其他）与总量，
    /// 保证 `sum(categories) == totalBytes == sum(direct) + hidden_file_bytes`（与引擎 FolderSize 一致）。
    fn aggregate(&self, only_measured: bool) -> (u64, [u64; 5], Vec<ChildSummary>, usize, usize) {
        let direct = self.direct_indices();
        let total_children = direct.len();
        let mut done_children = 0usize;
        let mut bucket_bytes = [0u64; 5];
        let mut total_bytes = 0u64;
        let mut children = Vec::with_capacity(total_children);

        for idx in direct {
            let is_done = self.measured.get(idx).copied().unwrap_or(false);
            if is_done {
                done_children += 1;
            }
            if only_measured && !is_done {
                continue;
            }
            let entry = &self.entries[idx];
            let bucket = bucket_from_entry(entry);
            bucket_bytes[bucket.index()] = bucket_bytes[bucket.index()].saturating_add(entry.size);
            total_bytes = total_bytes.saturating_add(entry.size);
            children.push(ChildSummary {
                name: entry.name.clone(),
                bytes: entry.size,
                is_dir: entry.is_dir,
                bucket: bucket.id(),
            });
        }

        if self.stats.hidden_file_bytes > 0 {
            bucket_bytes[Bucket::Other.index()] =
                bucket_bytes[Bucket::Other.index()].saturating_add(self.stats.hidden_file_bytes);
            total_bytes = total_bytes.saturating_add(self.stats.hidden_file_bytes);
        }

        children.sort_by(|a, b| {
            b.bytes.cmp(&a.bytes).then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
        });

        (
            total_bytes,
            bucket_bytes,
            children,
            done_children,
            total_children,
        )
    }

    fn make_progress(&self) -> ScanProgressPayload {
        let (bytes_so_far, bucket_bytes, _, done_children, total_children) = self.aggregate(true);
        ScanProgressPayload {
            scan_id: self.scan_id,
            root: self.root_str.clone(),
            child_name: self.last_child_name.clone(),
            child_bucket: self.last_child_bucket,
            done_children,
            total_children,
            visited: self.visited,
            bytes_so_far,
            unreadable: self.skipped,
            skipped: self.skipped,
            mft_done: self.mft_done,
            mft_total: self.mft_total,
            source: source_label(self.stats.source),
            source_kind: source_kind(self.stats.source),
            phase: self.phase,
            elapsed_ms: self.elapsed_ms(),
            categories: build_categories(&bucket_bytes),
        }
    }

    fn make_complete(&self) -> ScanCompletePayload {
        let (total_bytes, bucket_bytes, children, _, _) = self.aggregate(false);
        let indexed_dirs = self
            .indexed
            .as_ref()
            .map_or(self.stats.indexed_dirs, |idx| idx.directories());
        ScanCompletePayload {
            scan_id: self.scan_id,
            root: self.root_str.clone(),
            total_bytes,
            visited: self.visited,
            incomplete: self.any_incomplete_child || self.skipped > 0 || self.stats.truncated,
            unreadable: self.skipped,
            skipped: self.skipped,
            source: source_label(self.stats.source),
            source_kind: source_kind(self.stats.source),
            elapsed_ms: self.elapsed_ms(),
            truncated: self.stats.truncated,
            hidden_file_bytes: self.stats.hidden_file_bytes,
            indexed_dirs,
            fallback: self.stats.fallback.map(str::to_owned),
            categories: build_categories(&bucket_bytes),
            children,
        }
    }

    fn make_diagnostics(&self) -> ScanDiagnosticsPayload {
        let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        ScanDiagnosticsPayload {
            source: source_label(self.stats.source),
            source_kind: source_kind(self.stats.source),
            elapsed_ms: self.elapsed_ms(),
            mft_elapsed_ms: millis(self.stats.mft_elapsed),
            measure_elapsed_ms: millis(self.stats.measure_elapsed),
            insights_elapsed_ms: millis(self.stats.insights_elapsed),
            journal_elapsed_ms: millis(self.stats.journal_elapsed),
            snapshot_elapsed_ms: millis(self.stats.snapshot_elapsed),
            truncated: self.stats.truncated,
            indexed_dirs: self
                .indexed
                .as_ref()
                .map_or(self.stats.indexed_dirs, |index| index.directories()),
            fallback: self.stats.fallback.map(str::to_owned),
            reused: self.stats.reused,
            changed_dirs: self.stats.changed_dirs,
            journal_fallback: self.stats.journal_fallback,
            cache_error: self.stats.cache_error,
        }
    }

    fn make_enhanced(
        &self,
        generation: u64,
        evidence_ready: bool,
        reason: Option<EvidenceFailureReason>,
    ) -> ScanEnhancedPayload {
        ScanEnhancedPayload {
            scan_id: self.scan_id,
            generation,
            evidence_ready,
            root: self.root_str.clone(),
            reason,
            diagnostics: self.make_diagnostics(),
            insight_count: self.insight_count,
            suggestion_count: self.suggestion_count,
            identity_count: self.identity_count,
        }
    }

    fn make_cancelled(&self) -> ScanCancelledPayload {
        let (bytes_so_far, bucket_bytes, children, done_children, total_children) =
            self.aggregate(true);
        ScanCancelledPayload {
            scan_id: self.scan_id,
            root: self.root_str.clone(),
            done_children,
            total_children,
            visited: self.visited,
            bytes_so_far,
            unreadable: self.skipped,
            skipped: self.skipped,
            mft_done: self.mft_done,
            mft_total: self.mft_total,
            source: source_label(self.stats.source),
            source_kind: source_kind(self.stats.source),
            elapsed_ms: self.elapsed_ms(),
            incomplete: true,
            categories: build_categories(&bucket_bytes),
            children,
        }
    }
}

/// 同步执行正式版 `dashao_huo::scan::browse` 并通过 `emit` 回调输出前端契约事件（独立于 Tauri AppHandle，便于单测）。
pub fn run_engine_scan<F>(
    scan_id: u64,
    root_path: &Path,
    manager: &ScanManager,
    cancel: &AtomicBool,
    mut emit: F,
) where
    F: FnMut(ScanEvent),
{
    let root_str = root_path.to_string_lossy().to_string();
    manager.set_root(scan_id, root_str.clone());
    let mut state = AdapterState::new(scan_id, root_path.to_path_buf(), root_str);

    browse(root_path, cancel, None, false, |update| {
        if !manager.is_current(scan_id) {
            return;
        }
        match update {
            Update::Listed(listed) => {
                state.measured = listed.iter().map(|e| !e.is_dir).collect();
                state.entries = listed;
                state.phase = "measuring";
                emit(ScanEvent::Progress(state.make_progress()));
            }
            Update::Progress(visited, skipped) => {
                state.visited = visited;
                state.skipped = skipped;
                emit(ScanEvent::Progress(state.make_progress()));
                if state.capacity_ready && !state.complete_sent {
                    state.complete_sent = true;
                    emit(ScanEvent::Complete(state.make_complete()));
                }
            }
            Update::Size(idx, bytes, complete) => {
                if let Some(entry) = state.entries.get_mut(idx) {
                    entry.size = bytes;
                    entry.complete = complete;
                    if !complete {
                        state.any_incomplete_child = true;
                    }
                    if let Some(flag) = state.measured.get_mut(idx) {
                        *flag = true;
                    }
                    let bucket = bucket_from_entry(entry);
                    state.last_child_name = entry.name.clone();
                    state.last_child_bucket = bucket.id();
                    state.phase = "measuring";

                    let all_measured = state.measured.iter().all(|&m| m);
                    let small_root = state.entries.len() <= 32;
                    let interval_ok = state
                        .last_size_emit
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(40));
                    if small_root || all_measured || interval_ok {
                        state.last_size_emit = Some(Instant::now());
                        emit(ScanEvent::Progress(state.make_progress()));
                    }
                }
            }
            Update::Stats(stats) => {
                state.stats = *stats;
                if state.stats.source == Source::Mft {
                    if let Some((done, total)) = state.stats.mft_records {
                        state.mft_done = done;
                        state.mft_total = total;
                        if !state.capacity_ready {
                            state.phase = "mft";
                        }
                    }
                } else {
                    state.mft_done = 0;
                    state.mft_total = 0;
                    if state.phase == "mft" {
                        state.phase = "measuring";
                    }
                }
            }
            Update::Indexed(index) => {
                // `Index::get` / `children_of` 在 `dashao_huo` crate 内为 `pub(crate)`；
                // 引擎在发出 `Update::Indexed` 前已通过 `Update::Size` 将该索引中全部直接子目录逻辑大小回填到 `entries`。
                // 此处保留索引引用，在 `Done` 时读取 `index.directories()` 并按 `direct_indices` 汇总输出。
                state.indexed = Some(index);
            }
            Update::CapacityReady => {
                state.capacity_ready = true;
                state.phase = "analyzing";
                emit(ScanEvent::Progress(state.make_progress()));
            }
            Update::Insights(rows) => {
                state.insight_count = rows.len();
                state.local.protected.extend(
                    rows.into_iter().filter_map(|(row, _)| {
                        (row.advice == Advice::Protected).then_some(row.path)
                    }),
                );
            }
            Update::Suggestions(rows) => {
                state.suggestion_count = rows.len();
                state.local.hints.extend(rows);
            }
            Update::Identities(rows) => {
                state.identity_count = rows.len();
                state
                    .local
                    .known
                    .extend(rows.into_iter().filter_map(|(path, role)| {
                        dashao_huo::ai::bridge::specific(&role).then_some(path)
                    }));
            }
            Update::Previous(_) | Update::Legacy(_) => (),
            Update::Done => {
                let payload = state.make_complete();
                if !state.complete_sent {
                    state.complete_sent = true;
                    emit(ScanEvent::Complete(payload.clone()));
                }
                let Some((generation, ready, reason)) = manager.register(&mut state, &payload) else {
                    return;
                };
                state.terminal_sent = true;
                emit(ScanEvent::Enhanced(
                    state.make_enhanced(generation, ready, reason),
                ));
            }
            Update::Error(message) => {
                manager.invalidate_scan(scan_id);
                state.terminal_sent = true;
                emit(ScanEvent::Error(ScanErrorPayload {
                    scan_id: state.scan_id,
                    root: state.root_str.clone(),
                    message,
                }));
            }
        }
    });

    // scan_indexed 被取消时不会发 Done；线程结束后若本 scanId 仍为当前任务且未发终态事件，由适配层补发 scan-cancelled。
    if !state.terminal_sent && manager.is_current(scan_id) && cancel.load(Ordering::SeqCst) {
        manager.invalidate_scan(scan_id);
        emit(ScanEvent::Cancelled(state.make_cancelled()));
    }
}

/// 归一化扫描根路径：
/// - 裸盘符如 `C:` 补全为 `C:\`，确保 `path.parent().is_none()` 与 NTFS MFT 卷校验命中；
/// - 转为绝对路径，与 `dashao_huo::scan::open_root` 内部 `std::path::absolute` 口径一致；
/// - 普通目录去掉多余尾部斜杠，便于直接子项父路径比对与界面展示。
pub fn normalize_root_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    let normalized = if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        format!("{}:\\", (bytes[0] as char).to_ascii_uppercase())
    } else if bytes.len() == 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        format!("{}:\\", (bytes[0] as char).to_ascii_uppercase())
    } else {
        let s = trimmed.replace('/', "\\");
        let s = s.trim_end_matches('\\');
        if s.len() == 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
            format!("{s}\\")
        } else {
            s.to_owned()
        }
    };
    let candidate = PathBuf::from(&normalized);
    std::path::absolute(&candidate).unwrap_or(candidate)
}

pub fn resolve_scan_root(path: Option<String>) -> Result<PathBuf, String> {
    if let Some(raw) = path {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = normalize_root_path(trimmed);
            let meta =
                fs::metadata(&p).map_err(|e| format!("无法访问扫描路径「{trimmed}」: {e}"))?;
            if !meta.is_dir() {
                return Err(format!("扫描路径不是目录：「{trimmed}」"));
            }
            return Ok(p);
        }
    }
    let drives = crate::drives::list_fixed_drives();
    if let Some(c) = drives.iter().find(|d| d.key.eq_ignore_ascii_case("C")) {
        return Ok(normalize_root_path(&c.root));
    }
    if let Some(first) = drives.first() {
        return Ok(normalize_root_path(&first.root));
    }
    Ok(PathBuf::from("C:\\"))
}

pub fn spawn_scan(
    app: AppHandle,
    manager: ScanManager,
    path: Option<String>,
) -> Result<ScanStartAck, String> {
    let raw_path_hint = path.clone();
    let root_path = resolve_scan_root(path).inspect_err(|_| {
        manager.abort_failed_spawn(raw_path_hint.as_deref());
    })?;
    let root_str = root_path.to_string_lossy().to_string();
    let (scan_id, cancel) = manager.begin_task_for_root(&root_path);
    let mgr_for_thread = manager.clone();

    std::thread::Builder::new()
        .name(format!("dashaohuo-mft-scan-{scan_id}"))
        .spawn(move || {
            let _guard = FinishGuard {
                manager: mgr_for_thread.clone(),
                scan_id,
            };
            run_engine_scan(scan_id, &root_path, &mgr_for_thread, &cancel, |event| {
                if !mgr_for_thread.is_current(scan_id) {
                    return;
                }
                match event {
                    ScanEvent::Progress(payload) => {
                        let _ = app.emit("scan-progress", &payload);
                    }
                    ScanEvent::Complete(payload) => {
                        let _ = app.emit("scan-complete", &payload);
                    }
                    ScanEvent::Enhanced(payload) => {
                        let _ = app.emit("scan-enhanced", &payload);
                    }
                    ScanEvent::Cancelled(payload) => {
                        let _ = app.emit("scan-cancelled", &payload);
                    }
                    ScanEvent::Error(payload) => {
                        let _ = app.emit("scan-error", &payload);
                    }
                }
            });
        })
        .map_err(|e| {
            manager.invalidate_scan(scan_id);
            manager.finish_task(scan_id);
            format!("无法启动扫描线程: {e}")
        })?;

    Ok(ScanStartAck {
        scan_id,
        root: root_str,
    })
}

/// 按 scanId 只读回读当前证据登记状态（不触发扫描、不建索引、不发网络请求）。
#[tauri::command]
pub fn get_scan_evidence_status(
    manager: tauri::State<'_, ScanManager>,
    scan_id: u64,
) -> ScanEvidenceStatusPayload {
    manager.evidence_status(scan_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_entry(path: &str, name: &str, is_dir: bool, size: u64, complete: bool) -> Entry {
        let p = PathBuf::from(path);
        let (kind, advice) = dashao_huo::model::classify(&p, is_dir, None);
        Entry {
            path: p,
            name: name.to_owned(),
            is_dir,
            size,
            complete,
            modified: None,
            kind,
            advice,
        }
    }

    #[test]
    fn normalize_root_path_handles_drive_letters_for_mft() {
        assert_eq!(normalize_root_path("c:"), PathBuf::from("C:\\"));
        assert_eq!(normalize_root_path("C:\\"), PathBuf::from("C:\\"));
        assert_eq!(normalize_root_path("d:/"), PathBuf::from("D:\\"));
        assert!(normalize_root_path("C:").parent().is_none());
    }

    #[test]
    fn bucket_from_entry_follows_engine_model_classification() {
        // 驱动器根目录经典系统与用户项
        assert_eq!(
            bucket_from_entry(&make_entry(r"C:\Users", "Users", true, 1024, true)),
            Bucket::Data
        );
        assert_eq!(
            bucket_from_entry(&make_entry(
                r"C:\Program Files",
                "Program Files",
                true,
                1024,
                true
            )),
            Bucket::App
        );
        assert_eq!(
            bucket_from_entry(&make_entry(r"C:\Windows", "Windows", true, 1024, true)),
            Bucket::Sys
        );
        assert_eq!(
            bucket_from_entry(&make_entry(
                r"C:\$Recycle.Bin",
                "$Recycle.Bin",
                true,
                1024,
                true
            )),
            Bucket::Cache
        );
        assert_eq!(
            bucket_from_entry(&make_entry(r"C:\Recovery", "Recovery", true, 1024, true)),
            Bucket::Sys
        );

        // 普通目录下的媒体/游戏/缓存/未归类项
        assert_eq!(
            bucket_from_entry(&make_entry(r"D:\Test\Photos", "Photos", true, 4096, true)),
            Bucket::Data
        );
        assert_eq!(
            bucket_from_entry(&make_entry(r"D:\Test\Steam", "Steam", true, 4096, true)),
            Bucket::App
        );
        assert_eq!(
            bucket_from_entry(&make_entry(r"D:\Test\Temp", "Temp", true, 4096, true)),
            Bucket::Cache
        );
        assert_eq!(
            bucket_from_entry(&make_entry(
                r"D:\Test\Temp",
                "Temp",
                true,
                4096,
                false // 部分未读目录仍保留 Listed 分类，不丢失 Cache
            )),
            Bucket::Cache
        );
        assert_eq!(
            bucket_from_entry(&make_entry(
                r"D:\Test\Workspace",
                "Workspace",
                true,
                4096,
                true
            )),
            Bucket::Other
        );
    }

    #[test]
    fn engine_scan_temp_tree_sums_bytes_hidden_files_and_five_buckets_exactly() {
        let base =
            std::env::temp_dir().join(format!("dashaohuo-mft-adapter-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("Photos").join("2026")).unwrap();
        fs::create_dir_all(base.join("Steam").join("game")).unwrap();
        fs::create_dir_all(base.join("Temp")).unwrap();
        fs::create_dir_all(base.join("Recovery")).unwrap();
        fs::create_dir_all(base.join("Mystery")).unwrap();

        let write_bytes = |p: PathBuf, n: usize| {
            let mut f = fs::File::create(p).unwrap();
            f.write_all(&vec![0xABu8; n]).unwrap();
        };
        write_bytes(base.join("Photos").join("2026").join("a.jpg"), 4096);
        write_bytes(base.join("Steam").join("game").join("big.pak"), 16384);
        write_bytes(base.join("Temp").join("a.tmp"), 2048);
        write_bytes(base.join("Recovery").join("winre.wim"), 8192);
        write_bytes(base.join("Mystery").join("x.bin"), 1024);
        // 顶层 .sys 独立文件会被引擎计入 stats.hidden_file_bytes（省略于 Listed），适配层应并入 totalBytes 与 other 桶
        write_bytes(base.join("root_hidden.sys"), 3072);

        let manager = ScanManager::default();
        let (scan_id, cancel) = manager.begin_task();
        let root = normalize_root_path(&base.to_string_lossy());
        let mut events = Vec::new();
        run_engine_scan(scan_id, &root, &manager, &cancel, |ev| events.push(ev));
        manager.finish_task(scan_id);

        let _ = fs::remove_dir_all(&base);

        let complete = events
            .iter()
            .find_map(|ev| match ev {
                ScanEvent::Complete(c) => Some(c),
                _ => None,
            })
            .expect("expected ScanEvent::Complete");
        let complete_position = events
            .iter()
            .position(|event| matches!(event, ScanEvent::Complete(_)))
            .unwrap();
        let enhanced_position = events
            .iter()
            .position(|event| matches!(event, ScanEvent::Enhanced(_)))
            .expect("expected post-capacity ScanEvent::Enhanced");
        assert!(complete_position < enhanced_position);
        let enhanced = match &events[enhanced_position] {
            ScanEvent::Enhanced(payload) => payload,
            _ => unreachable!(),
        };
        assert_eq!(enhanced.diagnostics.source_kind, "Directory");
        assert!(enhanced.diagnostics.indexed_dirs > 0);

        let expected_total = 4096 + 16384 + 2048 + 8192 + 1024 + 3072;
        assert_eq!(complete.total_bytes, expected_total);
        assert_eq!(complete.hidden_file_bytes, 3072);
        assert_eq!(complete.unreadable, 0);
        assert_eq!(complete.skipped, 0);
        assert!(!complete.incomplete);
        assert_eq!(complete.source, "目录扫描");
        assert_eq!(complete.source_kind, "Directory");
        // visited = 5 direct dirs + 1 direct hidden file + 2 nested dirs (2026, game) + 5 nested files = 13
        assert_eq!(complete.visited, 13);
        assert_eq!(complete.children.len(), 5);

        let sum_cats: u64 = complete.categories.iter().map(|cat| cat.bytes).sum();
        assert_eq!(sum_cats, expected_total);
        let by_id = |id: &str| {
            complete
                .categories
                .iter()
                .find(|x| x.id == id)
                .unwrap()
                .bytes
        };
        assert_eq!(by_id("data"), 4096);
        assert_eq!(by_id("app"), 16384);
        assert_eq!(by_id("cache"), 2048);
        assert_eq!(by_id("sys"), 8192);
        assert_eq!(by_id("other"), 1024 + 3072);
    }

    #[test]
    fn cancel_flag_emits_cancelled_not_complete_and_superseded_emits_nothing() {
        let base = std::env::temp_dir().join(format!(
            "dashaohuo-mft-adapter-cancel-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("A")).unwrap();
        fs::write(base.join("A").join("f.bin"), b"1234").unwrap();
        let root = normalize_root_path(&base.to_string_lossy());

        // 1) 主动 stop：发出 Cancelled，绝不发 Complete
        let manager = ScanManager::default();
        let (scan_id, cancel) = manager.begin_task();
        assert!(manager.stop());
        assert!(manager.stop()); // 重复 stop 幂等
        let mut events = Vec::new();
        run_engine_scan(scan_id, &root, &manager, &cancel, |ev| events.push(ev));
        manager.finish_task(scan_id);
        assert!(!manager.stop()); // 结束后再 stop 返回 false

        assert!(
            events
                .iter()
                .any(|ev| matches!(ev, ScanEvent::Cancelled(c) if c.incomplete)),
            "expected ScanEvent::Cancelled with incomplete=true"
        );
        assert!(
            !events.iter().any(|ev| matches!(ev, ScanEvent::Complete(_))),
            "cancelled scan must never emit Complete"
        );

        // 2) 被新 start_scan 抢占：旧任务完全静默，不发任何事件
        let (old_id, old_cancel) = manager.begin_task();
        let (_new_id, _new_cancel) = manager.begin_task();
        assert!(old_cancel.load(Ordering::SeqCst));
        let mut stale_events = Vec::new();
        run_engine_scan(old_id, &root, &manager, &old_cancel, |ev| {
            stale_events.push(ev)
        });
        assert!(
            stale_events.is_empty(),
            "superseded scan must emit zero events"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn only_done_registers_shared_evidence_and_switch_or_stop_revokes_it() {
        let root = std::env::temp_dir().join(format!("scan-ready-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("One")).unwrap();
        fs::write(root.join("One/file.bin"), b"bytes").unwrap();
        let manager = ScanManager::default();
        let (id, cancel) = manager.begin_task();
        let mut order = Vec::new();
        run_engine_scan(id, &root, &manager, &cancel, |event| match event {
            ScanEvent::Complete(_) => {
                assert!(manager.begin_preview(id).is_err());
                assert!(manager.begin_analysis(id).is_err());
                order.push("capacity");
            }
            ScanEvent::Enhanced(payload) => {
                assert!(payload.evidence_ready);
                assert_eq!(
                    manager.begin_preview(id).unwrap().0.generation,
                    payload.generation
                );
                order.push("ready");
            }
            _ => (),
        });
        manager.finish_task(id);
        assert_eq!(order, ["capacity", "ready"]);
        let (old, rev) = manager.begin_preview(id).unwrap();
        let (same, _) = manager.begin_preview(id).unwrap();
        assert!(Arc::ptr_eq(
            old.index.as_ref().unwrap(),
            same.index.as_ref().unwrap()
        ));
        assert!(manager.finish_preview(&old, rev, None).is_err());
        let (next, cancel) = manager.begin_task_for_root(&root);
        assert!(!old.ready() && manager.begin_preview(id).is_err());
        run_engine_scan(next, &root, &manager, &cancel, |_| {});
        let current = manager.begin_preview(next).unwrap().0;
        assert!(current.generation > old.generation);
        assert!(manager.stop());
        assert!(!current.ready() && manager.begin_preview(next).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nonexistent_dir_emits_error_event_from_engine() {
        let missing = std::env::temp_dir().join(format!(
            "dashaohuo-definitely-missing-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&missing);

        let manager = ScanManager::default();
        let (scan_id, cancel) = manager.begin_task();
        let mut events = Vec::new();
        run_engine_scan(scan_id, &missing, &manager, &cancel, |ev| events.push(ev));
        manager.finish_task(scan_id);

        assert!(manager.begin_preview(scan_id).is_err());

        assert!(
            events
                .iter()
                .any(|ev| matches!(ev, ScanEvent::Error(e) if !e.message.is_empty())),
            "expected ScanEvent::Error for missing root"
        );
        assert!(
            !events.iter().any(|ev| matches!(ev, ScanEvent::Complete(_))),
            "error scan must not emit Complete"
        );
    }

    #[test]
    fn engine_scan_640mb_fixture_matches_exact_bytes_visited_and_five_buckets() {
        const MIB: u64 = 1024 * 1024;
        let base = std::env::temp_dir().join(format!(
            "dashaohuo-fixture-640mb-unit-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("Photos").join("2026")).unwrap();
        fs::create_dir_all(base.join("Steam").join("game_a")).unwrap();
        fs::create_dir_all(base.join("Temp").join("sub")).unwrap();
        fs::create_dir_all(base.join("Windows")).unwrap();
        fs::create_dir_all(base.join("Workspace")).unwrap();

        let make_sized = |rel: PathBuf, len: u64| {
            let f = fs::File::create(base.join(rel)).unwrap();
            f.set_len(len).unwrap();
        };
        // 与 verify/verify-mft-engine.mjs 完全一致的 5 直接目录 + 3 嵌套目录 + 7 文件 = 15 项，640,684,032 B 夹具
        make_sized(
            PathBuf::from("Photos").join("2026").join("holiday_4k.mp4"),
            160 * MIB,
        );
        make_sized(PathBuf::from("Photos").join("notes.txt"), 4096);
        make_sized(
            PathBuf::from("Steam").join("game_a").join("assets.pak"),
            220 * MIB,
        );
        make_sized(PathBuf::from("Temp").join("shader_dump.tmp"), 80 * MIB);
        make_sized(PathBuf::from("Temp").join("sub").join("old.log"), 1 * MIB);
        make_sized(PathBuf::from("Windows").join("kernel_img.sys"), 90 * MIB);
        make_sized(PathBuf::from("Workspace").join("blob.bin"), 60 * MIB);

        let manager = ScanManager::default();
        let (scan_id, cancel) = manager.begin_task();
        let root = normalize_root_path(&base.to_string_lossy());
        let mut events = Vec::new();
        run_engine_scan(scan_id, &root, &manager, &cancel, |ev| events.push(ev));
        manager.finish_task(scan_id);

        let _ = fs::remove_dir_all(&base);

        let complete = events
            .iter()
            .find_map(|ev| match ev {
                ScanEvent::Complete(c) => Some(c),
                _ => None,
            })
            .expect("expected ScanEvent::Complete");

        assert_eq!(complete.total_bytes, 640_684_032);
        assert_eq!(complete.visited, 15);
        assert_eq!(complete.unreadable, 0);
        assert_eq!(complete.skipped, 0);
        assert!(!complete.incomplete);
        assert_eq!(complete.source, "目录扫描");
        assert_eq!(complete.source_kind, "Directory");

        let sum_cats: u64 = complete.categories.iter().map(|c| c.bytes).sum();
        assert_eq!(sum_cats, 640_684_032);
        let by_id = |id: &str| {
            complete
                .categories
                .iter()
                .find(|x| x.id == id)
                .unwrap()
                .bytes
        };
        assert_eq!(by_id("cache"), 84_934_656);
        assert_eq!(by_id("app"), 230_686_720);
        assert_eq!(by_id("sys"), 0);
        assert_eq!(by_id("data"), 167_776_256);
        assert_eq!(by_id("other"), 157_286_400);
    }

    #[test]
    fn scan_complete_payload_serializes_skipped_and_visited_fields() {
        let mut state = AdapterState::new(7, PathBuf::from("C:\\"), "C:\\".to_string());
        state.visited = 1234;
        state.skipped = 19;
        let payload = state.make_complete();
        assert_eq!(payload.visited, 1234);
        assert_eq!(payload.skipped, 19);
        assert_eq!(payload.unreadable, 19);
        assert!(payload.incomplete);
        let json = serde_json::to_value(&payload).expect("serialize ScanCompletePayload");
        assert_eq!(json["visited"].as_u64(), Some(1234));
        assert_eq!(json["skipped"].as_u64(), Some(19));
        assert_eq!(json["unreadable"].as_u64(), Some(19));
        assert_eq!(json["incomplete"].as_bool(), Some(true));
    }

    #[test]
    fn evidence_status_readback_covers_pending_ready_failed_and_stale_rounds() {
        let root = std::env::temp_dir().join(format!(
            "dashaohuo-evidence-status-unit-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(root.join("AppData")).unwrap();
        fs::write(root.join("AppData").join("blob.bin"), b"0123456789").unwrap();
        let norm_root = normalize_root_path(&root.to_string_lossy());
        let norm_root_str = norm_root.to_string_lossy().to_string();

        let manager = ScanManager::default();
        // 1) 未开始/无效 scan_id 一律返回 failed + cancelled_or_invalidated，且不泄露 root/generation
        let zero = manager.evidence_status(0);
        assert_eq!(zero.status, EvidenceStatus::Failed);
        assert!(!zero.evidence_ready);
        assert_eq!(zero.reason, Some(EvidenceFailureReason::CancelledOrInvalidated));
        assert_eq!(zero.generation, 0);
        assert!(zero.root.is_empty());

        // 2) 扫描启动后、容量完成前与容量完成瞬间均为 pending；Done 登记后变为 ready
        let (scan_id, cancel) = manager.begin_task();
        manager.set_root(scan_id, norm_root_str.clone());
        let initial_pending = manager.evidence_status(scan_id);
        assert_eq!(initial_pending.status, EvidenceStatus::Pending);
        assert!(!initial_pending.evidence_ready);
        assert_eq!(initial_pending.reason, None);
        assert_eq!(initial_pending.root, norm_root_str);
        assert!(initial_pending.generation > 0);

        let mut saw_pending_at_complete = false;
        let mut saw_ready_at_enhanced = false;
        let mut enhanced_gen = 0;
        run_engine_scan(scan_id, &norm_root, &manager, &cancel, |event| match event {
            ScanEvent::Complete(_) => {
                let st = manager.evidence_status(scan_id);
                assert_eq!(st.status, EvidenceStatus::Pending);
                assert!(!st.evidence_ready);
                assert_eq!(st.reason, None);
                assert_eq!(st.root, norm_root_str);
                saw_pending_at_complete = true;
            }
            ScanEvent::Enhanced(payload) => {
                assert!(payload.evidence_ready);
                assert_eq!(payload.reason, None);
                let st = manager.evidence_status(scan_id);
                assert_eq!(st.status, EvidenceStatus::Ready);
                assert!(st.evidence_ready);
                assert_eq!(st.reason, None);
                assert_eq!(st.generation, payload.generation);
                assert_eq!(st.root, payload.root);
                enhanced_gen = payload.generation;
                saw_ready_at_enhanced = true;
            }
            _ => (),
        });
        manager.finish_task(scan_id);
        assert!(saw_pending_at_complete);
        assert!(saw_ready_at_enhanced);

        // finish_task 之后回读仍为 ready，且 JSON 字段名与枚举值契约稳定
        let after_finish = manager.evidence_status(scan_id);
        assert_eq!(after_finish.status, EvidenceStatus::Ready);
        assert!(after_finish.evidence_ready);
        assert_eq!(after_finish.generation, enhanced_gen);
        let json = serde_json::to_value(&after_finish).expect("serialize ScanEvidenceStatusPayload");
        assert_eq!(json["scanId"].as_u64(), Some(scan_id));
        assert_eq!(json["generation"].as_u64(), Some(enhanced_gen));
        assert_eq!(json["root"].as_str(), Some(norm_root_str.as_str()));
        assert_eq!(json["status"].as_str(), Some("ready"));
        assert_eq!(json["evidenceReady"].as_bool(), Some(true));
        assert!(json["reason"].is_null());

        // 3) 错轮 scanId（非当前轮次）回读为 failed + cancelled_or_invalidated，且不泄露当前 root
        let wrong_round = manager.evidence_status(scan_id + 1);
        assert_eq!(wrong_round.status, EvidenceStatus::Failed);
        assert!(!wrong_round.evidence_ready);
        assert_eq!(
            wrong_round.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );
        assert_eq!(wrong_round.generation, 0);
        assert!(wrong_round.root.is_empty());

        // 4) 失败原因分类：truncated 与 missing_index
        let (trunc_id, _trunc_cancel) = manager.begin_task();
        manager.set_root(trunc_id, norm_root_str.clone());
        let mut trunc_state = AdapterState::new(trunc_id, norm_root.clone(), norm_root_str.clone());
        trunc_state.stats.truncated = true;
        let trunc_payload = trunc_state.make_complete();
        let (_, trunc_ready, trunc_reason) = manager
            .register(&mut trunc_state, &trunc_payload)
            .expect("register truncated");
        assert!(!trunc_ready);
        assert_eq!(trunc_reason, Some(EvidenceFailureReason::Truncated));
        let trunc_status = manager.evidence_status(trunc_id);
        assert_eq!(trunc_status.status, EvidenceStatus::Failed);
        assert!(!trunc_status.evidence_ready);
        assert_eq!(trunc_status.reason, Some(EvidenceFailureReason::Truncated));

        // 旧轮 scan_id 被新任务抢占后变为 cancelled_or_invalidated
        let superseded = manager.evidence_status(scan_id);
        assert_eq!(superseded.status, EvidenceStatus::Failed);
        assert_eq!(
            superseded.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );

        let (missing_idx_id, _missing_idx_cancel) = manager.begin_task();
        manager.set_root(missing_idx_id, norm_root_str.clone());
        let mut missing_idx_state =
            AdapterState::new(missing_idx_id, norm_root.clone(), norm_root_str.clone());
        missing_idx_state.indexed = None;
        let missing_idx_payload = missing_idx_state.make_complete();
        let (_, mi_ready, mi_reason) = manager
            .register(&mut missing_idx_state, &missing_idx_payload)
            .expect("register missing index");
        assert!(!mi_ready);
        assert_eq!(mi_reason, Some(EvidenceFailureReason::MissingIndex));
        let mi_status = manager.evidence_status(missing_idx_id);
        assert_eq!(mi_status.status, EvidenceStatus::Failed);
        assert_eq!(mi_status.reason, Some(EvidenceFailureReason::MissingIndex));

        // 5) 失败原因分类：根身份不符（root_identity_mismatch）
        let (mismatch_id, _mismatch_cancel) = manager.begin_task();
        manager.set_root(mismatch_id, norm_root_str.clone());
        let mut mismatch_state =
            AdapterState::new(mismatch_id, norm_root.clone(), norm_root_str.clone());
        mismatch_state.identity = None;
        let mismatch_payload = mismatch_state.make_complete();
        let (_, mm_ready, mm_reason) = manager
            .register(&mut mismatch_state, &mismatch_payload)
            .expect("register identity mismatch");
        assert!(!mm_ready);
        assert_eq!(mm_reason, Some(EvidenceFailureReason::RootIdentityMismatch));
        let mm_status = manager.evidence_status(mismatch_id);
        assert_eq!(mm_status.status, EvidenceStatus::Failed);
        assert_eq!(
            mm_status.reason,
            Some(EvidenceFailureReason::RootIdentityMismatch)
        );

        // 6) 失败原因分类：保护数据读取失败（protection_read_failed）
        let (prot_id, _prot_cancel) = manager.begin_task();
        manager.set_root(prot_id, norm_root_str.clone());
        let mut prot_state = AdapterState::new(prot_id, norm_root.clone(), norm_root_str.clone());
        let prot_payload = prot_state.make_complete();
        let (_, pr_ready, pr_reason) = manager
            .register_with_protections(
                &mut prot_state,
                &prot_payload,
                Err("无法核对白名单，请检查后重新扫描".into()),
            )
            .expect("register protection failure");
        assert!(!pr_ready);
        assert_eq!(pr_reason, Some(EvidenceFailureReason::ProtectionReadFailed));
        let pr_status = manager.evidence_status(prot_id);
        assert_eq!(pr_status.status, EvidenceStatus::Failed);
        assert_eq!(
            pr_status.reason,
            Some(EvidenceFailureReason::ProtectionReadFailed)
        );

        // 7) 主动 stop 后变为 cancelled_or_invalidated
        let (stop_id, _stop_cancel) = manager.begin_task();
        manager.set_root(stop_id, norm_root_str.clone());
        assert_eq!(
            manager.evidence_status(stop_id).status,
            EvidenceStatus::Pending
        );
        assert!(manager.stop());
        let stopped = manager.evidence_status(stop_id);
        assert_eq!(stopped.status, EvidenceStatus::Failed);
        assert_eq!(
            stopped.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );

        let _ = fs::remove_dir_all(&root);
    }

    struct SlotTestFixture {
        base: PathBuf,
        config_dir: PathBuf,
    }

    impl SlotTestFixture {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "dashaohuo-slot-{tag}-{}",
                uuid::Uuid::new_v4()
            ));
            let config_dir = base.join("_cfg");
            fs::create_dir_all(&config_dir).unwrap();
            crate::ai_config::save_to_dir(
                &config_dir,
                &crate::ai_config::AiConfig {
                    provider: "custom".into(),
                    model: "offline-slot-model".into(),
                    base_url: "http://127.0.0.1:19999/v1".into(),
                    api_key: "MockSlotCredential".into(),
                    saved: true,
                    ..Default::default()
                },
            )
            .unwrap();
            Self { base, config_dir }
        }

        fn make_drive(&self, name: &str) -> PathBuf {
            let root = self.base.join(name);
            let folder = root.join(format!("松塔_{name}"));
            fs::create_dir_all(&folder).unwrap();
            fs::File::create_new(folder.join("payload.bin"))
                .unwrap()
                .set_len(12 * 1024 * 1024)
                .unwrap();
            normalize_root_path(&root.to_string_lossy())
        }

        fn scan_drive(&self, manager: &ScanManager, root: &Path) -> u64 {
            let (id, cancel) = manager.begin_task_for_root(root);
            run_engine_scan(id, root, manager, &cancel, |_| {});
            manager.finish_task(id);
            id
        }
    }

    impl Drop for SlotTestFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn multi_drive_slot_keeps_c_ready_after_d_and_prepares_c_with_ticket() {
        let fx = SlotTestFixture::new("c-then-d");
        let root_c = fx.make_drive("drive_c");
        let root_d = fx.make_drive("drive_d");
        let manager = ScanManager::default();

        // 1) C 槽登记后 D 槽登记，C 仍保留在槽内且回读 ready
        let id_c = fx.scan_drive(&manager, &root_c);
        let id_d = fx.scan_drive(&manager, &root_d);
        assert_eq!(manager.slot_count(), 2);
        assert_eq!(manager.foreground_scan_id(), id_d);

        let st_c = manager.evidence_status(id_c);
        assert_eq!(st_c.status, EvidenceStatus::Ready);
        assert!(st_c.evidence_ready);
        assert_eq!(st_c.root, root_c.to_string_lossy());
        assert_eq!(st_c.reason, None);

        let st_d = manager.evidence_status(id_d);
        assert_eq!(st_d.status, EvidenceStatus::Ready);
        assert!(st_d.evidence_ready);

        // 先对 D 发券，再切回 C 调用 ai_prepare(id_c)
        let preview_d = crate::evidence::prepare(&manager, id_d, &fx.config_dir).unwrap();
        let ticket_d = preview_d.ticket.expect("D ticket");
        let gen_before_switch = manager.foreground_generation();

        let preview_c = crate::evidence::prepare(&manager, id_c, &fx.config_dir).unwrap();
        let preview_c_json = serde_json::to_value(&preview_c).unwrap();
        assert_eq!(preview_c_json["scope"]["scanId"].as_u64(), Some(id_c));
        assert_eq!(preview_c_json["evidenceReady"].as_bool(), Some(true));
        let ticket_c = preview_c.ticket.expect("C ticket after cache switch");
        assert_eq!(manager.foreground_scan_id(), id_c);
        assert!(manager.foreground_generation() > gen_before_switch);
        assert_eq!(manager.active_snapshot().unwrap().scan_id, id_c);

        // 旧盘 D 票据必须作废，C 票据有效且 D 槽仍可再次切回发券
        assert!(manager
            .begin_job(&ticket_d, false, |_, _| unreachable!("stale D ticket"))
            .is_err());
        assert!(!ticket_c.is_empty());

        let preview_d_again = crate::evidence::prepare(&manager, id_d, &fx.config_dir).unwrap();
        assert!(preview_d_again.ticket.is_some());
        assert_eq!(manager.foreground_scan_id(), id_d);
        // C 的旧票据随之作废
        assert!(manager
            .begin_job(&ticket_c, false, |_, _| unreachable!("stale C ticket"))
            .is_err());
    }

    #[test]
    fn rescanning_same_drive_invalidates_old_slot_before_and_after_completion() {
        let fx = SlotTestFixture::new("same-drive-rescan");
        let root_c = fx.make_drive("drive_c");
        let root_d = fx.make_drive("drive_d");
        let manager = ScanManager::default();

        let id_c1 = fx.scan_drive(&manager, &root_c);
        let id_d = fx.scan_drive(&manager, &root_d);
        assert_eq!(manager.slot_count(), 2);

        // 同盘 C 开始新一轮扫描：在新登记完成前，C 旧槽必须立即作废，D 槽不受影响
        let (id_c2, cancel_c2) = manager.begin_task_for_root(&root_c);
        let old_c_status_during = manager.evidence_status(id_c1);
        assert_eq!(old_c_status_during.status, EvidenceStatus::Failed);
        assert_eq!(
            old_c_status_during.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );
        assert!(crate::evidence::prepare(&manager, id_c1, &fx.config_dir).is_err());
        assert_eq!(manager.evidence_status(id_d).status, EvidenceStatus::Ready);

        // 新一轮 C 扫描完成替换槽后，旧 scanId 仍被拒，新 scanId ready 且可发券
        run_engine_scan(id_c2, &root_c, &manager, &cancel_c2, |_| {});
        manager.finish_task(id_c2);
        assert_eq!(manager.slot_count(), 2);

        let old_c_status_after = manager.evidence_status(id_c1);
        assert_eq!(old_c_status_after.status, EvidenceStatus::Failed);
        assert_eq!(
            old_c_status_after.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );
        assert!(crate::evidence::prepare(&manager, id_c1, &fx.config_dir).is_err());

        let new_c_status = manager.evidence_status(id_c2);
        assert_eq!(new_c_status.status, EvidenceStatus::Ready);
        let preview_c2 = crate::evidence::prepare(&manager, id_c2, &fx.config_dir).unwrap();
        assert!(preview_c2.ticket.is_some());
        assert_eq!(manager.evidence_status(id_d).status, EvidenceStatus::Ready);
    }

    #[test]
    fn volume_stamp_mismatch_rejects_prepare_and_evicts_only_that_slot() {
        let fx = SlotTestFixture::new("stamp-mismatch");
        let root_c = fx.make_drive("drive_c");
        let root_d = fx.make_drive("drive_d");
        let manager = ScanManager::default();

        let id_c = fx.scan_drive(&manager, &root_c);
        let id_d = fx.scan_drive(&manager, &root_d);
        let snap_c = manager.begin_preview(id_c).unwrap().0;
        let orig_c_stamp = stamp(&root_c).expect("stamp C");
        let orig_d_stamp = stamp(&root_d).expect("stamp D");

        // 切回 D 为前台，再 mock C 卷身份变化
        let _ = manager.begin_preview(id_d).unwrap();
        {
            let _guard = snapshot::override_stamp_for_test(
                &root_c,
                Some(orig_c_stamp.with_volume(orig_c_stamp.volume ^ 0x5A5A)),
            );
            let err = crate::evidence::prepare(&manager, id_c, &fx.config_dir)
                .err()
                .expect("prepare must fail on volume stamp mismatch");
            assert!(err.contains("变化"), "unexpected error: {err}");
        }

        // C 槽已被彻底淘汰（即便恢复 stamp 仍不可回读/不可 prepare），且 D 槽不受影响
        assert!(snap_c.stop.load(Ordering::Acquire));
        assert_eq!(manager.slot_count(), 1);
        assert_eq!(manager.foreground_scan_id(), id_d);
        let evicted_c = manager.evidence_status(id_c);
        assert_eq!(evicted_c.status, EvidenceStatus::Failed);
        assert_eq!(
            evicted_c.reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );
        assert_eq!(evicted_c.generation, 0);
        assert!(evicted_c.root.is_empty());
        assert!(crate::evidence::prepare(&manager, id_c, &fx.config_dir).is_err());

        // D 槽仍 ready 且可发券
        assert_eq!(manager.evidence_status(id_d).status, EvidenceStatus::Ready);
        assert!(crate::evidence::prepare(&manager, id_d, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());

        // 回读路径检测换卷同样返回 cancelled_or_invalidated 并淘汰槽
        {
            let _guard = snapshot::override_stamp_for_test(
                &root_d,
                Some(orig_d_stamp.with_volume(orig_d_stamp.volume ^ 0xA5A5)),
            );
            let st_d = manager.evidence_status(id_d);
            assert_eq!(st_d.status, EvidenceStatus::Failed);
            assert_eq!(
                st_d.reason,
                Some(EvidenceFailureReason::CancelledOrInvalidated)
            );
        }
        assert_eq!(manager.slot_count(), 0);
        assert!(crate::evidence::prepare(&manager, id_d, &fx.config_dir).is_err());
    }

    #[test]
    fn stop_and_invalidate_only_affect_target_slot_without_clearing_other_drives() {
        let fx = SlotTestFixture::new("stop-isolated");
        let root_c = fx.make_drive("drive_c");
        let root_d = fx.make_drive("drive_d");
        let manager = ScanManager::default();

        // 1) C 登记完成；D 扫描中调用 stop() -> 仅取消 D，C 槽完好且可发券
        let id_c = fx.scan_drive(&manager, &root_c);
        let (id_d1, cancel_d1) = manager.begin_task_for_root(&root_d);
        assert!(manager.stop());
        let mut d1_events = Vec::new();
        run_engine_scan(id_d1, &root_d, &manager, &cancel_d1, |ev| d1_events.push(ev));
        manager.finish_task(id_d1);
        assert!(d1_events
            .iter()
            .any(|ev| matches!(ev, ScanEvent::Cancelled(_))));
        assert_eq!(manager.evidence_status(id_d1).status, EvidenceStatus::Failed);
        assert_eq!(
            manager.evidence_status(id_d1).reason,
            Some(EvidenceFailureReason::CancelledOrInvalidated)
        );
        assert_eq!(manager.evidence_status(id_c).status, EvidenceStatus::Ready);
        assert!(crate::evidence::prepare(&manager, id_c, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());

        // 2) D 完成登记后，在空闲态调用 stop() 仅作废当前前台槽 D，C 槽不受影响
        let id_d2 = fx.scan_drive(&manager, &root_d);
        assert_eq!(manager.slot_count(), 2);
        assert_eq!(manager.foreground_scan_id(), id_d2);
        assert!(!manager.stop());
        assert_eq!(manager.slot_count(), 1);
        assert_eq!(manager.evidence_status(id_d2).status, EvidenceStatus::Failed);
        assert_eq!(manager.evidence_status(id_c).status, EvidenceStatus::Ready);
        assert!(crate::evidence::prepare(&manager, id_c, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());

        // 3) invalidate_scan(id_c) 仅作废 C，新扫的 D 不受影响
        let id_d3 = fx.scan_drive(&manager, &root_d);
        assert_eq!(manager.slot_count(), 2);
        manager.invalidate_scan(id_c);
        assert_eq!(manager.slot_count(), 1);
        assert_eq!(manager.evidence_status(id_c).status, EvidenceStatus::Failed);
        assert_eq!(manager.evidence_status(id_d3).status, EvidenceStatus::Ready);
        assert!(crate::evidence::prepare(&manager, id_d3, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());

        // 4) 新盘启动路径校验失败（abort_failed_spawn）不得清掉已登记的 D 槽
        manager.abort_failed_spawn(Some("Z:\\missing-drive"));
        assert_eq!(manager.slot_count(), 1);
        assert_eq!(manager.evidence_status(id_d3).status, EvidenceStatus::Ready);
        assert!(crate::evidence::prepare(&manager, id_d3, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());
    }

    #[test]
    fn slot_cap_evicts_least_recently_used_non_foreground_slot() {
        let fx = SlotTestFixture::new("lru-cap");
        let r1 = fx.make_drive("d1");
        let r2 = fx.make_drive("d2");
        let r3 = fx.make_drive("d3");
        let r4 = fx.make_drive("d4");
        let r5 = fx.make_drive("d5");
        let manager = ScanManager::default();

        let id1 = fx.scan_drive(&manager, &r1);
        let id2 = fx.scan_drive(&manager, &r2);
        let id3 = fx.scan_drive(&manager, &r3);
        let id4 = fx.scan_drive(&manager, &r4);
        assert_eq!(manager.slot_count(), MAX_EVIDENCE_SLOTS);

        // 访问 d1 使其成为最近使用且当前前台，此时最久未用非前台槽为 d2
        assert!(crate::evidence::prepare(&manager, id1, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());
        assert_eq!(manager.foreground_scan_id(), id1);

        // 登记第 5 盘 d5：超出上限 4，应淘汰 d2，保留 d1/d3/d4/d5
        let id5 = fx.scan_drive(&manager, &r5);
        assert_eq!(manager.slot_count(), MAX_EVIDENCE_SLOTS);
        assert_eq!(manager.foreground_scan_id(), id5);

        let st2 = manager.evidence_status(id2);
        assert_eq!(st2.status, EvidenceStatus::Failed);
        assert_eq!(st2.reason, Some(EvidenceFailureReason::CancelledOrInvalidated));
        assert_eq!(st2.generation, 0);
        assert!(st2.root.is_empty());
        assert!(crate::evidence::prepare(&manager, id2, &fx.config_dir).is_err());

        for kept in [id1, id3, id4, id5] {
            let st = manager.evidence_status(kept);
            assert_eq!(st.status, EvidenceStatus::Ready, "slot {kept} must stay ready");
        }
        assert!(crate::evidence::prepare(&manager, id1, &fx.config_dir)
            .unwrap()
            .ticket
            .is_some());
    }
}
