//! F2 只读目录分页查询后端模块（`browse_directory`）。
//!
//! 约束与不变量：
//! - 严格只读：绝不触发扫描、绝不修改 `ScanManager` 前台 `scan_id`/多槽快照/索引或已发布 AI 清单。
//! - 范围可证明：入口仅从 `ScanManager` 多槽定位的扫描卷根开始；子目录只能通过后端签发的带 MAC 不透明 `dirToken`
//!   逐级进入，拒绝任意路径、`..` 逃逸、根外路径与符号链接/重解析点。
//! - 大小口径：子目录大小优先取快照索引 `dashao_huo::ai::bridge::children`（根回退 `snapshot.direct`）；
//!   直属文件通过单层 `fs::read_dir` 补条目与元数据（不递归、不读文件内容）；索引未覆盖目录 `sizeBytes = null`，
//!   禁止用 `0` 冒充；链接/重解析点标 `isLink = true`、`sizeBytes = null`、`dirToken = null` 且不跟随。
//! - 规模与上限：在 worker 线程（`spawn_blocking`）执行；目录轻量行索引建一次供翻页/排序/搜索复用；
//!   `limit` 服务端钳制 ≤ 200 且单包 JSON 序列化字节严格 ≤ 512 KiB（超限自动截断并给 `nextCursor` 与 `truncated`）。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use dashao_huo::ai::bridge;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::State;
use uuid::Uuid;

use crate::scan::{stamp, BrowseSlot, ScanManager, Stamp};

pub const DEFAULT_LIMIT: usize = 200;
pub const MAX_LIMIT: usize = 200;
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;

const MAX_CACHED_DIRS: usize = 8;
const MAX_CACHED_VIEWS_PER_DIR: usize = 8;
const MAX_CACHED_ROWS_TOTAL: usize = 250_000;

const TOKEN_PREFIX: &str = "dt1";
const CURSOR_PREFIX: &str = "bc1";
const TOKEN_MAC_DOMAIN: &[u8] = b"dashao-huo:browse:dir-token:v1";
const CURSOR_MAC_DOMAIN: &[u8] = b"dashao-huo:browse:cursor:v1";

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowseSort {
    SizeDesc,
    NameAsc,
}

impl BrowseSort {
    pub fn as_str(self) -> &'static str {
        match self {
            BrowseSort::SizeDesc => "size_desc",
            BrowseSort::NameAsc => "name_asc",
        }
    }

    fn parse(raw: Option<&str>) -> Result<Self, BrowseError> {
        let trimmed = raw.unwrap_or("").trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("size_desc") {
            return Ok(BrowseSort::SizeDesc);
        }
        if trimmed.eq_ignore_ascii_case("name_asc") {
            return Ok(BrowseSort::NameAsc);
        }
        Err(BrowseError::invalid_argument(format!(
            "不支持的排序方式：{trimmed}"
        )))
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowseErrorCode {
    Stale,
    NotFound,
    VolumeChanged,
    PermissionDenied,
    LinkBlocked,
    PathOutsideRoot,
    InvalidToken,
    InvalidCursor,
    InvalidArgument,
    IoError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowseError {
    pub code: BrowseErrorCode,
    pub message: String,
    pub stale: bool,
    pub action: String,
}

impl BrowseError {
    fn new(
        code: BrowseErrorCode,
        message: impl Into<String>,
        stale: bool,
        action: &'static str,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            stale,
            action: action.to_owned(),
        }
    }

    pub(crate) fn stale(message: impl Into<String>, action: &'static str) -> Self {
        Self::new(BrowseErrorCode::Stale, message, true, action)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::NotFound, message, true, "parent")
    }

    pub(crate) fn volume_changed(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::VolumeChanged, message, true, "rescan")
    }

    pub(crate) fn permission_denied(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::PermissionDenied, message, false, "parent")
    }

    pub(crate) fn link_blocked(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::LinkBlocked, message, false, "parent")
    }

    pub(crate) fn path_outside_root(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::PathOutsideRoot, message, false, "root")
    }

    pub(crate) fn invalid_token(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::InvalidToken, message, true, "root")
    }

    pub(crate) fn invalid_cursor(message: impl Into<String>) -> Self {
        Self::new(
            BrowseErrorCode::InvalidCursor,
            message,
            false,
            "reset_cursor",
        )
    }

    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::InvalidArgument, message, false, "retry")
    }

    pub(crate) fn io_error(message: impl Into<String>) -> Self {
        Self::new(BrowseErrorCode::IoError, message, false, "retry")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowseBreadcrumb {
    pub name: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowseEntry {
    pub entry_id: String,
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtime: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowseDirectoryResponse {
    pub scan_id: u64,
    pub generation: u64,
    pub snapshot_version: u64,
    pub token: String,
    pub parent_token: Option<String>,
    pub breadcrumbs: Vec<BrowseBreadcrumb>,
    pub root_label: String,
    pub sort: String,
    pub query: String,
    pub limit: usize,
    pub total_entries: usize,
    pub matched_entries: usize,
    pub unreadable_entries: u64,
    pub items: Vec<BrowseEntry>,
    pub next_cursor: Option<String>,
    pub truncated: bool,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DirTokenPayload {
    v: u8,
    root_key: String,
    rel_segments: Vec<String>,
    root_stamp: Stamp,
    dir_stamp: Option<Stamp>,
    scan_id: u64,
    generation: u64,
    snapshot_version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct BrowseCursorPayload {
    v: u8,
    binding: String,
    index_revision: u64,
    offset: usize,
    anchor_entry_id: String,
    page_index: u32,
}

fn process_secret() -> &'static [u8; 32] {
    static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
    SECRET.get_or_init(|| {
        let mut key = [0u8; 32];
        key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        key
    })
}

/// 标准 RFC 2104 HMAC-SHA256，使用进程内随机 256-bit 密钥签发和校验不透明 token/游标。
fn hmac_sha256(key: &[u8; 32], domain: &[u8], data: &[u8]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..32 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(domain);
    inner.update(b"\0");
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn ct_eq_32(a: &[u8], b: &[u8; 32]) -> bool {
    if a.len() != 32 {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn encode_signed<T: Serialize>(prefix: &str, domain: &[u8], value: &T) -> Result<String, BrowseError> {
    let payload = serde_json::to_vec(value)
        .map_err(|_| BrowseError::io_error("序列化目录票据失败"))?;
    let mac = hmac_sha256(process_secret(), domain, &payload);
    Ok(format!(
        "{prefix}.{}.{}",
        URL_SAFE_NO_PAD.encode(&payload),
        URL_SAFE_NO_PAD.encode(mac)
    ))
}

fn decode_signed<T: for<'de> Deserialize<'de>>(
    raw: &str,
    expected_prefix: &str,
    domain: &[u8],
    on_err: impl Fn(&'static str) -> BrowseError,
) -> Result<T, BrowseError> {
    let mut parts = raw.split('.');
    let prefix = parts.next().unwrap_or("");
    let b64_payload = parts.next().unwrap_or("");
    let b64_mac = parts.next().unwrap_or("");
    if prefix != expected_prefix
        || b64_payload.is_empty()
        || b64_mac.is_empty()
        || parts.next().is_some()
    {
        return Err(on_err("票据格式无效"));
    }
    let payload = URL_SAFE_NO_PAD
        .decode(b64_payload)
        .map_err(|_| on_err("票据解码失败"))?;
    let provided_mac = URL_SAFE_NO_PAD
        .decode(b64_mac)
        .map_err(|_| on_err("票据签名解码失败"))?;
    let expected_mac = hmac_sha256(process_secret(), domain, &payload);
    if !ct_eq_32(&provided_mac, &expected_mac) {
        return Err(on_err("票据签名校验失败"));
    }
    serde_json::from_slice(&payload).map_err(|_| on_err("票据内容解析失败"))
}

fn encode_dir_token(payload: &DirTokenPayload) -> Result<String, BrowseError> {
    encode_signed(TOKEN_PREFIX, TOKEN_MAC_DOMAIN, payload)
}

fn decode_dir_token(raw: &str) -> Result<DirTokenPayload, BrowseError> {
    let payload: DirTokenPayload = decode_signed(raw, TOKEN_PREFIX, TOKEN_MAC_DOMAIN, |m| {
        BrowseError::invalid_token(m)
    })?;
    if payload.v != 1 {
        return Err(BrowseError::invalid_token("不支持的目录票据版本"));
    }
    Ok(payload)
}

fn encode_cursor(payload: &BrowseCursorPayload) -> Result<String, BrowseError> {
    encode_signed(CURSOR_PREFIX, CURSOR_MAC_DOMAIN, payload)
}

fn decode_cursor(raw: &str) -> Result<BrowseCursorPayload, BrowseError> {
    let payload: BrowseCursorPayload = decode_signed(raw, CURSOR_PREFIX, CURSOR_MAC_DOMAIN, |m| {
        BrowseError::invalid_cursor(m)
    })?;
    if payload.v != 1 {
        return Err(BrowseError::invalid_cursor("不支持的分页游标版本"));
    }
    Ok(payload)
}

fn compute_cursor_binding(
    dir_token: &str,
    query_lower: &str,
    sort: BrowseSort,
    scan_id: u64,
    generation: u64,
    snapshot_version: u64,
) -> String {
    let mut h = Sha256::new();
    h.update(b"cursor-binding-v1\0");
    h.update(dir_token.as_bytes());
    h.update(b"\0");
    h.update(query_lower.as_bytes());
    h.update(b"\0");
    h.update(sort.as_str().as_bytes());
    h.update(b"\0");
    h.update(scan_id.to_le_bytes());
    h.update(generation.to_le_bytes());
    h.update(snapshot_version.to_le_bytes());
    hex_lower(&h.finalize()[..16])
}

/// 同代内由规范化相对路径确定性生成稳定 `entryId`，排序、过滤与翻页全程不变。
pub(crate) fn compute_entry_id(
    scan_id: u64,
    generation: u64,
    snapshot_version: u64,
    root_key: &str,
    rel_segments: &[String],
    name: &str,
) -> String {
    let mut h = Sha256::new();
    h.update(b"entry-id-v1\0");
    h.update(scan_id.to_le_bytes());
    h.update(generation.to_le_bytes());
    h.update(snapshot_version.to_le_bytes());
    h.update(root_key.as_bytes());
    h.update(b"\0");
    for seg in rel_segments {
        #[cfg(windows)]
        h.update(seg.to_lowercase().as_bytes());
        #[cfg(not(windows))]
        h.update(seg.as_bytes());
        h.update(b"/");
    }
    #[cfg(windows)]
    h.update(name.to_lowercase().as_bytes());
    #[cfg(not(windows))]
    h.update(name.as_bytes());
    format!("e_{}", hex_lower(&h.finalize()[..16]))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn is_safe_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." {
        return false;
    }
    if seg.bytes().any(|b| matches!(b, b'/' | b'\\' | b':' | 0)) {
        return false;
    }
    let mut comps = Path::new(seg).components();
    matches!(comps.next(), Some(Component::Normal(os)) if os == seg) && comps.next().is_none()
}

fn validate_rel_segments(segments: &[String]) -> Result<(), BrowseError> {
    for seg in segments {
        if !is_safe_segment(seg) {
            return Err(BrowseError::path_outside_root(
                "目录路径包含越界或非法片段，已拒绝",
            ));
        }
    }
    Ok(())
}

fn system_time_to_ms(time: Option<SystemTime>) -> Option<u64> {
    let t = time?;
    let dur = t.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(dur.as_millis()).ok()
}

fn extract_ext(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

fn map_fs_error(err: &std::io::Error) -> BrowseError {
    match err.kind() {
        ErrorKind::NotFound => BrowseError::not_found("目录不存在或已改名，请返回上级"),
        ErrorKind::PermissionDenied => {
            BrowseError::permission_denied("无权限访问该目录，请返回上级或重试")
        }
        _ => BrowseError::io_error("读取目录信息失败，请重试"),
    }
}

struct ConfinedTarget {
    path: PathBuf,
    dir_stamp: Option<Stamp>,
    dir_mtime_ms: Option<u64>,
    ancestor_stamps: Vec<(String, Option<Stamp>)>,
}

fn resolve_confined_dir(
    root: &Path,
    root_stamp: Stamp,
    rel_segments: &[String],
    expected_dir_stamp: Option<Stamp>,
) -> Result<ConfinedTarget, BrowseError> {
    validate_rel_segments(rel_segments)?;

    // 先核对扫描根的实时卷与根身份：换卷/离线必须优先报 volume_changed，而非子目录 not_found。
    match stamp(root) {
        Some(live_root) if live_root == root_stamp => {}
        Some(live_root) if live_root.volume != root_stamp.volume => {
            return Err(BrowseError::volume_changed("磁盘卷身份已变化，请重新扫描"));
        }
        Some(_) => {
            return Err(BrowseError::stale(
                "扫描根目录身份已变化，请重新扫描",
                "rescan",
            ));
        }
        None => {
            return Err(BrowseError::volume_changed(
                "扫描根卷不可用或已更换，请重新扫描",
            ));
        }
    }

    let mut current = root.to_path_buf();
    let mut ancestor_stamps = Vec::with_capacity(rel_segments.len());

    for seg in rel_segments {
        current.push(seg);
        if !current.starts_with(root) {
            return Err(BrowseError::path_outside_root("目录路径超出本次扫描范围"));
        }
        let meta = fs::symlink_metadata(&current).map_err(|e| map_fs_error(&e))?;
        if bridge::link(&meta) {
            return Err(BrowseError::link_blocked(
                "已跳过链接或重解析点，不支持跟随进入",
            ));
        }
        if !meta.is_dir() {
            return Err(BrowseError::stale("目标已不再是目录，请返回上级", "parent"));
        }
        let seg_stamp = stamp(&current);
        if let Some(s) = seg_stamp {
            if s.volume != root_stamp.volume {
                return Err(BrowseError::volume_changed(
                    "目标目录位于不同卷，已拒绝跨卷访问",
                ));
            }
        }
        ancestor_stamps.push((seg.clone(), seg_stamp));
    }

    let target_stamp = if rel_segments.is_empty() {
        Some(root_stamp)
    } else {
        ancestor_stamps.last().and_then(|(_, s)| *s)
    };

    if let Some(exp) = expected_dir_stamp {
        match target_stamp {
            Some(actual) if actual == exp => {}
            Some(actual) if actual.volume != exp.volume => {
                return Err(BrowseError::volume_changed("磁盘卷身份已变化，请重新扫描"));
            }
            Some(_) => {
                return Err(BrowseError::stale(
                    "目录身份已变化（已改名或重建），请返回上级",
                    "parent",
                ));
            }
            None => {
                // 无法获取目录句柄属性时先核查权限/存在性/链接，避免把无权限目录误判为 stale。
                let meta = fs::symlink_metadata(&current).map_err(|e| map_fs_error(&e))?;
                if bridge::link(&meta) {
                    return Err(BrowseError::link_blocked(
                        "已跳过链接或重解析点，不支持跟随进入",
                    ));
                }
                if !meta.is_dir() {
                    return Err(BrowseError::stale("目标已不再是目录，请返回上级", "parent"));
                }
                if let Err(err) = fs::read_dir(&current) {
                    return Err(map_fs_error(&err));
                }
                return Err(BrowseError::stale(
                    "目录身份无法复核，请返回上级刷新",
                    "parent",
                ));
            }
        }
    }

    let dir_mtime_ms = fs::symlink_metadata(&current)
        .ok()
        .and_then(|m| system_time_to_ms(m.modified().ok()));

    Ok(ConfinedTarget {
        path: current,
        dir_stamp: target_stamp,
        dir_mtime_ms,
        ancestor_stamps,
    })
}

struct IndexedDirSizes {
    exact: HashMap<OsString, u64>,
    #[cfg(windows)]
    lower: HashMap<String, u64>,
}

impl IndexedDirSizes {
    fn from_snapshot(slot: &BrowseSlot, current: &Path, is_root: bool) -> Self {
        let mut exact = HashMap::new();
        #[cfg(windows)]
        let mut lower = HashMap::new();

        if let Some(index) = slot.snapshot.index.as_deref() {
            for node in bridge::children(index, current) {
                let bytes = node.bytes();
                let os = node.name.to_os_string();
                #[cfg(windows)]
                lower.insert(os.to_string_lossy().to_lowercase(), bytes);
                exact.insert(os, bytes);
            }
        }

        if is_root {
            for (path, entry) in &slot.snapshot.direct {
                if !entry.is_dir {
                    continue;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                let os = name.to_os_string();
                exact.entry(os.clone()).or_insert(entry.size);
                #[cfg(windows)]
                lower
                    .entry(os.to_string_lossy().to_lowercase())
                    .or_insert(entry.size);
            }
        }

        Self {
            exact,
            #[cfg(windows)]
            lower,
        }
    }

    fn get(&self, name: &std::ffi::OsStr) -> Option<u64> {
        if let Some(&v) = self.exact.get(name) {
            return Some(v);
        }
        #[cfg(windows)]
        {
            return self.lower.get(&name.to_string_lossy().to_lowercase()).copied();
        }
        #[cfg(not(windows))]
        None
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RawDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size_bytes: Option<u64>,
    pub mtime_ms: Option<u64>,
    pub ext: Option<String>,
}

pub(crate) struct RawDirListing {
    pub entries: Vec<RawDirEntry>,
    pub unreadable_entries: u64,
}

fn enumerate_real_dir(
    slot: &BrowseSlot,
    current: &Path,
    is_root: bool,
) -> Result<RawDirListing, BrowseError> {
    let read_dir = fs::read_dir(current).map_err(|e| map_fs_error(&e))?;
    let indexed_sizes = IndexedDirSizes::from_snapshot(slot, current, is_root);
    let mut entries = Vec::new();
    let mut unreadable_entries = 0u64;

    for item in read_dir {
        let Ok(de) = item else {
            unreadable_entries = unreadable_entries.saturating_add(1);
            continue;
        };
        let raw_name = de.file_name();
        let name = raw_name.to_string_lossy().into_owned();
        // Rust stdlib 契约：DirEntry::metadata() 在全平台均不跟随符号链接；
        // Windows 下直接读取 FindNextFileW 缓存的 WIN32_FIND_DATAW，零额外句柄开销。
        let meta_res = de.metadata().or_else(|_| fs::symlink_metadata(de.path()));
        match meta_res {
            Ok(meta) => {
                let is_link = bridge::link(&meta);
                let is_dir = meta.is_dir();
                let size_bytes = if is_link {
                    None
                } else if is_dir {
                    indexed_sizes.get(&raw_name)
                } else {
                    Some(meta.len())
                };
                let mtime_ms = system_time_to_ms(meta.modified().ok());
                let ext = if !is_dir && !is_link {
                    extract_ext(&name)
                } else {
                    None
                };
                entries.push(RawDirEntry {
                    name,
                    is_dir,
                    is_link,
                    size_bytes,
                    mtime_ms,
                    ext,
                });
            }
            Err(_) => {
                unreadable_entries = unreadable_entries.saturating_add(1);
                if let Ok(ft) = de.file_type() {
                    let is_link = ft.is_symlink();
                    let is_dir = ft.is_dir();
                    let ext = if !is_dir && !is_link {
                        extract_ext(&name)
                    } else {
                        None
                    };
                    entries.push(RawDirEntry {
                        name,
                        is_dir,
                        is_link,
                        size_bytes: None,
                        mtime_ms: None,
                        ext,
                    });
                }
            }
        }
    }

    Ok(RawDirListing {
        entries,
        unreadable_entries,
    })
}

#[derive(Debug, Clone)]
struct IndexedRow {
    entry_id: String,
    name: String,
    name_lower: String,
    is_dir: bool,
    is_link: bool,
    size_bytes: Option<u64>,
    mtime_ms: Option<u64>,
    ext: Option<String>,
}

fn cmp_size_desc(a: &IndexedRow, b: &IndexedRow) -> Ordering {
    match (a.size_bytes, b.size_bytes) {
        (Some(sa), Some(sb)) => sb.cmp(&sa).then_with(|| a.entry_id.cmp(&b.entry_id)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.entry_id.cmp(&b.entry_id),
    }
}

fn cmp_name_asc(a: &IndexedRow, b: &IndexedRow) -> Ordering {
    a.name_lower
        .cmp(&b.name_lower)
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.entry_id.cmp(&b.entry_id))
}

struct CachedView {
    sort: BrowseSort,
    query_lower: String,
    indices: Arc<Vec<u32>>,
    last_used: u64,
}

struct DirIndex {
    revision: u64,
    dir_mtime_ms: Option<u64>,
    rows: Vec<IndexedRow>,
    unreadable_entries: u64,
    order_size_desc: OnceLock<Arc<Vec<u32>>>,
    order_name_asc: OnceLock<Arc<Vec<u32>>>,
    views: Mutex<(u64, Vec<CachedView>)>,
}

impl DirIndex {
    fn from_raw(
        revision: u64,
        dir_mtime_ms: Option<u64>,
        slot: &BrowseSlot,
        rel_segments: &[String],
        listing: RawDirListing,
    ) -> Self {
        let mut rows = Vec::with_capacity(listing.entries.len());
        for raw in listing.entries {
            let entry_id = compute_entry_id(
                slot.scan_id,
                slot.generation,
                slot.snapshot_version,
                &slot.root_key,
                rel_segments,
                &raw.name,
            );
            let name_lower = raw.name.to_lowercase();
            // 防御性保证：链接永不携带目录/目标大小。
            let size_bytes = if raw.is_link { None } else { raw.size_bytes };
            rows.push(IndexedRow {
                entry_id,
                name: raw.name,
                name_lower,
                is_dir: raw.is_dir,
                is_link: raw.is_link,
                size_bytes,
                mtime_ms: raw.mtime_ms,
                ext: raw.ext,
            });
        }
        Self {
            revision,
            dir_mtime_ms,
            rows,
            unreadable_entries: listing.unreadable_entries,
            order_size_desc: OnceLock::new(),
            order_name_asc: OnceLock::new(),
            views: Mutex::new((0, Vec::new())),
        }
    }

    fn base_order(&self, sort: BrowseSort, cache: &BrowseCache) -> Arc<Vec<u32>> {
        let cell = match sort {
            BrowseSort::SizeDesc => &self.order_size_desc,
            BrowseSort::NameAsc => &self.order_name_asc,
        };
        if let Some(existing) = cell.get() {
            cache.view_hits.fetch_add(1, AtomicOrdering::Relaxed);
            return Arc::clone(existing);
        }
        let arc = cell.get_or_init(|| {
            cache.sort_builds.fetch_add(1, AtomicOrdering::Relaxed);
            let mut order: Vec<u32> = (0..self.rows.len() as u32).collect();
            match sort {
                BrowseSort::SizeDesc => {
                    order.sort_unstable_by(|&a, &b| {
                        cmp_size_desc(&self.rows[a as usize], &self.rows[b as usize])
                    });
                }
                BrowseSort::NameAsc => {
                    order.sort_unstable_by(|&a, &b| {
                        cmp_name_asc(&self.rows[a as usize], &self.rows[b as usize])
                    });
                }
            }
            Arc::new(order)
        });
        Arc::clone(arc)
    }

    fn ordered_view(
        &self,
        sort: BrowseSort,
        query_lower: &str,
        cache: &BrowseCache,
    ) -> Arc<Vec<u32>> {
        if query_lower.is_empty() {
            return self.base_order(sort, cache);
        }

        {
            let mut guard = self.views.lock().unwrap_or_else(|e| e.into_inner());
            let (clock, list) = &mut *guard;
            if let Some(v) = list
                .iter_mut()
                .find(|v| v.sort == sort && v.query_lower == query_lower)
            {
                *clock = clock.wrapping_add(1).max(1);
                v.last_used = *clock;
                cache.view_hits.fetch_add(1, AtomicOrdering::Relaxed);
                return Arc::clone(&v.indices);
            }
        }

        // 复用已排序基础索引做单趟过滤，保留排序稳定性，无需再次全量排序。
        let base = self.base_order(sort, cache);
        let filtered: Vec<u32> = base
            .iter()
            .copied()
            .filter(|&idx| self.rows[idx as usize].name_lower.contains(query_lower))
            .collect();
        let arc = Arc::new(filtered);

        let mut guard = self.views.lock().unwrap_or_else(|e| e.into_inner());
        let (clock, list) = &mut *guard;
        *clock = clock.wrapping_add(1).max(1);
        let tick = *clock;
        if let Some(existing) = list
            .iter_mut()
            .find(|v| v.sort == sort && v.query_lower == query_lower)
        {
            existing.indices = Arc::clone(&arc);
            existing.last_used = tick;
        } else {
            if list.len() >= MAX_CACHED_VIEWS_PER_DIR {
                if let Some((victim_idx, _)) =
                    list.iter().enumerate().min_by_key(|(_, v)| v.last_used)
                {
                    list.remove(victim_idx);
                }
            }
            list.push(CachedView {
                sort,
                query_lower: query_lower.to_owned(),
                indices: Arc::clone(&arc),
                last_used: tick,
            });
        }
        arc
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DirCacheKey {
    scan_id: u64,
    generation: u64,
    snapshot_version: u64,
    root_key: String,
    rel_segments: Vec<String>,
    root_stamp: Stamp,
    dir_stamp: Option<Stamp>,
}

struct CachedDirEntry {
    key: DirCacheKey,
    index: Arc<DirIndex>,
    last_used: u64,
}

#[derive(Default)]
struct BrowseCacheInner {
    next_revision: u64,
    use_clock: u64,
    entries: Vec<CachedDirEntry>,
}

impl BrowseCacheInner {
    fn next_tick(&mut self) -> u64 {
        self.use_clock = self.use_clock.wrapping_add(1).max(1);
        self.use_clock
    }

    fn next_revision(&mut self) -> u64 {
        self.next_revision = self.next_revision.wrapping_add(1).max(1);
        self.next_revision
    }

    fn total_rows(&self) -> usize {
        self.entries.iter().map(|e| e.index.rows.len()).sum()
    }

    fn evict_if_needed(&mut self, keep_key: &DirCacheKey) {
        while self.entries.len() > MAX_CACHED_DIRS
            || (self.entries.len() > 1 && self.total_rows() > MAX_CACHED_ROWS_TOTAL)
        {
            let victim = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| &e.key != keep_key)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(i, _)| i);
            let Some(idx) = victim else {
                break;
            };
            self.entries.remove(idx);
        }
    }
}

/// 独立的目录浏览轻量行索引缓存（与 `ScanManager` 完全隔离，不写扫描/AI 状态）。
#[derive(Clone, Default)]
pub struct BrowseCache {
    inner: Arc<Mutex<BrowseCacheInner>>,
    index_builds: Arc<AtomicU64>,
    index_hits: Arc<AtomicU64>,
    sort_builds: Arc<AtomicU64>,
    view_hits: Arc<AtomicU64>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BrowseCacheStats {
    pub index_builds: u64,
    pub index_hits: u64,
    pub sort_builds: u64,
    pub view_hits: u64,
    pub cached_dirs: usize,
}

impl BrowseCache {
    fn get_cached(&self, key: &DirCacheKey) -> Option<Arc<DirIndex>> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let pos = guard.entries.iter().position(|e| &e.key == key)?;
        let tick = guard.next_tick();
        guard.entries[pos].last_used = tick;
        Some(Arc::clone(&guard.entries[pos].index))
    }

    fn next_revision(&self) -> u64 {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.next_revision()
    }

    fn insert(&self, key: DirCacheKey, index: Arc<DirIndex>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let tick = guard.next_tick();
        if let Some(existing) = guard.entries.iter_mut().find(|e| e.key == key) {
            existing.index = index;
            existing.last_used = tick;
        } else {
            guard.entries.push(CachedDirEntry {
                key: key.clone(),
                index,
                last_used: tick,
            });
        }
        guard.evict_if_needed(&key);
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> BrowseCacheStats {
        let cached_dirs = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len();
        BrowseCacheStats {
            index_builds: self.index_builds.load(AtomicOrdering::Relaxed),
            index_hits: self.index_hits.load(AtomicOrdering::Relaxed),
            sort_builds: self.sort_builds.load(AtomicOrdering::Relaxed),
            view_hits: self.view_hits.load(AtomicOrdering::Relaxed),
            cached_dirs,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowseRequest {
    pub scan_id: u64,
    pub generation: Option<u64>,
    pub dir_token: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
    pub query: Option<String>,
    pub sort: Option<String>,
}

fn build_breadcrumbs_and_parent(
    slot: &BrowseSlot,
    target: &ConfinedTarget,
) -> Result<(String, Option<String>, Vec<BrowseBreadcrumb>), BrowseError> {
    let root_payload = DirTokenPayload {
        v: 1,
        root_key: slot.root_key.clone(),
        rel_segments: Vec::new(),
        root_stamp: slot.root_identity,
        dir_stamp: Some(slot.root_identity),
        scan_id: slot.scan_id,
        generation: slot.generation,
        snapshot_version: slot.snapshot_version,
    };
    let root_token = encode_dir_token(&root_payload)?;

    let mut breadcrumbs = Vec::with_capacity(target.ancestor_stamps.len() + 1);
    breadcrumbs.push(BrowseBreadcrumb {
        name: slot.root_display.clone(),
        token: root_token.clone(),
    });

    if target.ancestor_stamps.is_empty() {
        return Ok((root_token, None, breadcrumbs));
    }

    let mut prefix = Vec::with_capacity(target.ancestor_stamps.len());
    let mut prev_token = root_token;
    let mut current_token = String::new();

    for (idx, (seg, seg_stamp)) in target.ancestor_stamps.iter().enumerate() {
        prefix.push(seg.clone());
        let payload = DirTokenPayload {
            v: 1,
            root_key: slot.root_key.clone(),
            rel_segments: prefix.clone(),
            root_stamp: slot.root_identity,
            dir_stamp: *seg_stamp,
            scan_id: slot.scan_id,
            generation: slot.generation,
            snapshot_version: slot.snapshot_version,
        };
        let tok = encode_dir_token(&payload)?;
        breadcrumbs.push(BrowseBreadcrumb {
            name: seg.clone(),
            token: tok.clone(),
        });
        if idx + 1 == target.ancestor_stamps.len() {
            current_token = tok;
        } else {
            prev_token = tok;
        }
    }

    Ok((current_token, Some(prev_token), breadcrumbs))
}

fn build_page_items<F>(
    slot: &BrowseSlot,
    rel_segments: &[String],
    dir_path: &Path,
    rows: &[IndexedRow],
    slice: &[u32],
    mut child_stamp_fn: F,
) -> Result<Vec<BrowseEntry>, BrowseError>
where
    F: FnMut(&Path) -> Option<Stamp>,
{
    let mut items = Vec::with_capacity(slice.len());
    let mut child_rel = Vec::with_capacity(rel_segments.len() + 1);
    child_rel.extend(rel_segments.iter().cloned());

    for &idx in slice {
        let row = &rows[idx as usize];
        let dir_token = if row.is_dir && !row.is_link && is_safe_segment(&row.name) {
            child_rel.push(row.name.clone());
            let child_path = dir_path.join(&row.name);
            let child_stamp = child_stamp_fn(&child_path);
            let payload = DirTokenPayload {
                v: 1,
                root_key: slot.root_key.clone(),
                rel_segments: child_rel.clone(),
                root_stamp: slot.root_identity,
                dir_stamp: child_stamp,
                scan_id: slot.scan_id,
                generation: slot.generation,
                snapshot_version: slot.snapshot_version,
            };
            let tok = encode_dir_token(&payload)?;
            child_rel.pop();
            Some(tok)
        } else {
            None
        };

        items.push(BrowseEntry {
            entry_id: row.entry_id.clone(),
            name: row.name.clone(),
            is_dir: row.is_dir,
            is_link: row.is_link,
            size_bytes: if row.is_link { None } else { row.size_bytes },
            mtime: row.mtime_ms,
            ext: row.ext.clone(),
            dir_token,
        });
    }
    Ok(items)
}

pub(crate) mod detail;

fn resolve_listing(
    manager: &ScanManager,
    scan_id: u64,
    generation: Option<u64>,
    decoded_token: Option<&DirTokenPayload>,
) -> Result<(BrowseSlot, ConfinedTarget, DirCacheKey), BrowseError> {
    let slot = manager
        .browse_slot_readonly(scan_id)
        .ok_or_else(|| BrowseError::stale("扫描快照不存在或已失效，请重新扫描", "rescan"))?;

    if let Some(gen) = generation {
        if gen == 0 || gen != slot.generation {
            return Err(BrowseError::stale(
                "当前目录视图代际已过期，请刷新或重新扫描",
                "rescan",
            ));
        }
    }

    let (rel_segments, expected_dir_stamp) = if let Some(tok) = decoded_token {
        if tok.root_key != slot.root_key {
            return Err(BrowseError::stale("目录票据与当前扫描根目录不匹配", "rescan"));
        }
        if tok.generation != slot.generation || tok.snapshot_version != slot.snapshot_version {
            return Err(BrowseError::stale("扫描快照已更新，请重新打开根目录", "rescan"));
        }
        if tok.root_stamp != slot.root_identity {
            if tok.root_stamp.volume != slot.root_identity.volume {
                return Err(BrowseError::volume_changed("磁盘卷身份已变化，请重新扫描"));
            }
            return Err(BrowseError::stale("扫描根目录身份已变化，请重新扫描", "rescan"));
        }
        (tok.rel_segments.clone(), tok.dir_stamp)
    } else {
        (Vec::new(), Some(slot.root_identity))
    };

    // 3. 锁外实时复核卷身份、路径约束、无链接/重解析点逃逸、目录身份未变
    let confined = resolve_confined_dir(
        &slot.root_path,
        slot.root_identity,
        &rel_segments,
        expected_dir_stamp,
    )?;

    let cache_key = DirCacheKey {
        scan_id: slot.scan_id,
        generation: slot.generation,
        snapshot_version: slot.snapshot_version,
        root_key: slot.root_key.clone(),
        rel_segments,
        root_stamp: slot.root_identity,
        dir_stamp: confined.dir_stamp,
    };

    Ok((slot, confined, cache_key))
}

pub fn browse_directory_blocking(
    manager: &ScanManager,
    cache: &BrowseCache,
    req: BrowseRequest,
) -> Result<BrowseDirectoryResponse, BrowseError> {
    browse_directory_with_hooks(
        manager,
        cache,
        req,
        |slot, path, is_root| enumerate_real_dir(slot, path, is_root),
        |child_path| stamp(child_path),
    )
}

pub(crate) fn browse_directory_with_hooks<E, S>(
    manager: &ScanManager,
    cache: &BrowseCache,
    req: BrowseRequest,
    enumerator: E,
    child_stamp_fn: S,
) -> Result<BrowseDirectoryResponse, BrowseError>
where
    E: FnOnce(&BrowseSlot, &Path, bool) -> Result<RawDirListing, BrowseError>,
    S: FnMut(&Path) -> Option<Stamp>,
{
    let sort = BrowseSort::parse(req.sort.as_deref())?;
    let query_trimmed = req.query.as_deref().unwrap_or("").trim().to_owned();
    let query_lower = query_trimmed.to_lowercase();
    let requested_limit = req.limit.map(|l| l as usize).unwrap_or(DEFAULT_LIMIT);
    let effective_limit = requested_limit.clamp(1, MAX_LIMIT);

    // 1. 解析并校验 dirToken（若有）
    let decoded_token = match req.dir_token.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            let tok = decode_dir_token(raw)?;
            validate_rel_segments(&tok.rel_segments)?;
            if tok.scan_id != req.scan_id {
                return Err(BrowseError::stale("目录票据与当前扫描轮次不匹配", "rescan"));
            }
            if let Some(gen) = req.generation {
                if gen == 0 || tok.generation != gen {
                    return Err(BrowseError::stale("目录票据已过期（代际变化）", "rescan"));
                }
            }
            Some(tok)
        }
    };

    // 2. 严格只读：按 scan_id 在多槽快照表定位槽（绝不写 ScanManager 状态）
    let (slot, confined, cache_key) = resolve_listing(manager, req.scan_id, req.generation, decoded_token.as_ref())?;
    let rel_segments = cache_key.rel_segments.clone();

    let (current_token, parent_token, breadcrumbs) = build_breadcrumbs_and_parent(&slot, &confined)?;

    // 4. 校验游标（若传入）：严格绑定 (token, query, sort, scan_id, generation, snapshot_version)
    let cursor_binding = compute_cursor_binding(
        &current_token,
        &query_lower,
        sort,
        slot.scan_id,
        slot.generation,
        slot.snapshot_version,
    );
    let decoded_cursor = match req.cursor.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            let cur = decode_cursor(raw)?;
            if cur.binding != cursor_binding || cur.offset == 0 {
                return Err(BrowseError::invalid_cursor(
                    "分页游标与当前目录、搜索条件或排序不匹配，已拒绝防止串页",
                ));
            }
            Some(cur)
        }
    };

    // 5. 获取或构建目录轻量行索引（同目录同 mtime 复用，翻页不重排）
    let dir_index = if let Some(cur) = &decoded_cursor {
        match cache.get_cached(&cache_key) {
            Some(existing) if existing.dir_mtime_ms != confined.dir_mtime_ms => {
                return Err(BrowseError::stale(
                    "目录内容已发生变化，请刷新后重新翻页",
                    "retry",
                ));
            }
            Some(existing) if existing.revision == cur.index_revision => {
                cache.index_hits.fetch_add(1, AtomicOrdering::Relaxed);
                existing
            }
            Some(_) => {
                return Err(BrowseError::invalid_cursor(
                    "分页游标已失效或乱序，请从首页重新加载",
                ));
            }
            None => {
                return Err(BrowseError::invalid_cursor(
                    "分页游标缓存已过期，请从首页重新加载",
                ));
            }
        }
    } else if let Some(existing) = cache
        .get_cached(&cache_key)
        .filter(|idx| idx.dir_mtime_ms == confined.dir_mtime_ms)
    {
        cache.index_hits.fetch_add(1, AtomicOrdering::Relaxed);
        existing
    } else {
        let listing = enumerator(&slot, &confined.path, rel_segments.is_empty())?;
        let rev = cache.next_revision();
        let built = Arc::new(DirIndex::from_raw(
            rev,
            confined.dir_mtime_ms,
            &slot,
            &rel_segments,
            listing,
        ));
        cache.index_builds.fetch_add(1, AtomicOrdering::Relaxed);
        cache.insert(cache_key, Arc::clone(&built));
        built
    };

    // 6. 复用排序/过滤视图
    let view = dir_index.ordered_view(sort, &query_lower, cache);
    let total_entries = dir_index.rows.len();
    let matched_entries = view.len();

    let (offset, next_page_index) = if let Some(cur) = &decoded_cursor {
        if cur.offset > matched_entries {
            return Err(BrowseError::invalid_cursor("分页游标偏移越界"));
        }
        let anchor_row = &dir_index.rows[view[cur.offset - 1] as usize];
        if anchor_row.entry_id != cur.anchor_entry_id {
            return Err(BrowseError::invalid_cursor("分页游标锚点不匹配，已拒绝防止串页"));
        }
        (cur.offset, cur.page_index.saturating_add(1))
    } else {
        (0usize, 1u32)
    };

    let end = offset.saturating_add(effective_limit).min(matched_entries);
    let page_slice = &view[offset..end];
    let all_items = build_page_items(
        &slot,
        &rel_segments,
        &confined.path,
        &dir_index.rows,
        page_slice,
        child_stamp_fn,
    )?;

    let make_response = |count: usize, force_truncated: bool| -> Result<BrowseDirectoryResponse, BrowseError> {
        let next_offset = offset + count;
        let has_more = next_offset < matched_entries;
        let next_cursor = if has_more && count > 0 {
            let anchor_entry_id = dir_index.rows[view[next_offset - 1] as usize]
                .entry_id
                .clone();
            Some(encode_cursor(&BrowseCursorPayload {
                v: 1,
                binding: cursor_binding.clone(),
                index_revision: dir_index.revision,
                offset: next_offset,
                anchor_entry_id,
                page_index: next_page_index,
            })?)
        } else {
            None
        };
        let truncated = force_truncated || (requested_limit > MAX_LIMIT && has_more);
        Ok(BrowseDirectoryResponse {
            scan_id: slot.scan_id,
            generation: slot.generation,
            snapshot_version: slot.snapshot_version,
            token: current_token.clone(),
            parent_token: parent_token.clone(),
            breadcrumbs: breadcrumbs.clone(),
            root_label: slot.root_display.clone(),
            sort: sort.as_str().to_owned(),
            query: query_trimmed.clone(),
            limit: effective_limit,
            total_entries,
            matched_entries,
            unreadable_entries: dir_index.unreadable_entries,
            items: all_items[..count].to_vec(),
            next_cursor,
            truncated,
            has_more,
        })
    };

    // 7. 严格校验单包序列化 ≤ 512 KiB；超限时自动二分截断并签发衔接 nextCursor 与 truncated = true
    let initial = make_response(all_items.len(), false)?;
    let initial_bytes = serde_json::to_vec(&initial)
        .map_err(|_| BrowseError::io_error("序列化目录响应失败"))?
        .len();
    if initial_bytes <= MAX_RESPONSE_BYTES {
        return Ok(initial);
    }

    if all_items.is_empty() {
        return Err(BrowseError::io_error("目录响应头超出单包上限"));
    }

    let mut lo = 1usize;
    let mut hi = all_items.len().saturating_sub(1);
    let mut best: Option<BrowseDirectoryResponse> = None;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = make_response(mid, true)?;
        let len = serde_json::to_vec(&candidate)
            .map_err(|_| BrowseError::io_error("序列化目录响应失败"))?
            .len();
        if len <= MAX_RESPONSE_BYTES {
            best = Some(candidate);
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }

    best.ok_or_else(|| BrowseError::io_error("单条目录项元数据超出 512 KiB 包体上限"))
}

/// 只读目录分页查询命令：在 worker 线程执行，绝不阻塞主线程，不触发扫描，不写任何状态。
#[tauri::command]
pub(crate) async fn browse_directory(
    manager: State<'_, ScanManager>,
    cache: State<'_, BrowseCache>,
    scan_id: u64,
    generation: Option<u64>,
    dir_token: Option<String>,
    cursor: Option<String>,
    limit: Option<u32>,
    query: Option<String>,
    sort: Option<String>,
) -> Result<BrowseDirectoryResponse, BrowseError> {
    let manager = manager.inner().clone();
    let cache = cache.inner().clone();
    let req = BrowseRequest {
        scan_id,
        generation,
        dir_token,
        cursor,
        limit,
        query,
        sort,
    };
    tauri::async_runtime::spawn_blocking(move || browse_directory_blocking(&manager, &cache, req))
        .await
        .map_err(|_| BrowseError::io_error("目录查询工作线程异常中止，请重试"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{normalize_root_path, override_stamp_for_test, run_engine_scan};
    use std::collections::HashSet;
    use std::time::Instant;

    #[test]
    fn detail_stat_changes_and_rename_invalidate_cached_rows() {
        let fx = TempBrowseFixture::new("detail-change");
        let path = fx.root.join("one.bin");
        fs::write(&path, [1; 4]).unwrap();
        let manager = ScanManager::default();
        let (scan, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();
        let list = || browse_directory_blocking(&manager, &cache, req_root(scan, Some(generation))).unwrap();
        let page = list();
        let read = || detail::read(&manager, &cache, &page.token, &page.items[0].entry_id, generation);
        let before = read().unwrap();
        assert!(!before.stale);
        fs::write(&path, [1; 9]).unwrap();
        let after = read().unwrap();
        assert!(after.stale);
        assert_eq!(after.size_bytes, Some(9));
        assert_eq!(list().items[0].size_bytes, Some(9));
        fs::File::options().write(true).open(&path).unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_740_000_000)).unwrap();
        let time = read().unwrap();
        assert!(time.stale);
        assert_eq!(time.mtime, Some(1_740_000_000_000));
        list();
        fs::rename(&path, fx.root.join("two.bin")).unwrap();
        assert!(read().unwrap_err().stale);
        list();
        fs::remove_file(fx.root.join("two.bin")).unwrap();
        fs::create_dir(fx.root.join("two.bin")).unwrap();
        let id = compute_entry_id(scan, generation, page.snapshot_version, &decode_dir_token(&page.token).unwrap().root_key, &[], "two.bin");
        assert!(detail::read(&manager, &cache, &page.token, &id, generation).unwrap_err().stale);
    }

    #[test]
    fn detail_rejects_foreign_entries_wrong_generation_and_changed_volume() {
        let fx = TempBrowseFixture::new("detail-safe");
        fs::write(fx.root.join("here"), [1]).unwrap();
        fs::write(fx.external.join("elsewhere"), [2]).unwrap();
        let manager = ScanManager::default();
        let (scan, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();
        let page = browse_directory_blocking(&manager, &cache, req_root(scan, Some(generation))).unwrap();
        let read = |id: &str, g| detail::read(&manager, &cache, &page.token, id, g);
        let id = &page.items[0].entry_id;
        assert!(read(id, generation+1).unwrap_err().stale);
        assert!(read("../external_outside/elsewhere", generation).is_err());
        let forged = compute_entry_id(scan, generation, page.snapshot_version, &decode_dir_token(&page.token).unwrap().root_key, &["..".into(), "external_outside".into()], "elsewhere");
        assert!(read(&forged, generation).is_err());
        let original = stamp(&fx.root).unwrap();
        let _guard = override_stamp_for_test(&fx.root, Some(original.with_volume(original.volume ^ 0xAA)));
        assert_eq!(read(id, generation).unwrap_err().code, BrowseErrorCode::VolumeChanged);
    }

    #[test]
    fn detail_skips_link_target_and_preserves_unknown_directory_size() {
        let mut fx = TempBrowseFixture::new("detail-link");
        let manager = ScanManager::default();
        fs::create_dir(fx.root.join("existing")).unwrap();
        let (scan, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();
        fs::write(fx.external.join("outside.bin"), [7; 100]).unwrap();
        fs::create_dir(fx.root.join("later")).unwrap();
        let link = fx.root.join("link");
        #[cfg(windows)]
        fx.create_junction(link.clone(), &fx.external.clone());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&fx.external, &link).unwrap();
        let page = browse_directory_blocking(&manager, &cache, req_root(scan, Some(generation))).unwrap();
        let read = |name| {
            let row = page.items.iter().find(|e| e.name == name).unwrap();
            detail::read(&manager, &cache, &page.token, &row.entry_id, generation).unwrap()
        };
        let entry = read("link");
        assert!(entry.is_link);
        assert_eq!(entry.path, link);
        assert_eq!(entry.child_count, None);
        assert_eq!(entry.size_bytes, None);
        assert!(entry.total_bytes.is_none() && entry.card.is_none());
        let later = read("later");
        assert_eq!(later.size_bytes, None);
        assert_eq!(later.total_bytes, None);
    }

    struct TempBrowseFixture {
        base: PathBuf,
        root: PathBuf,
        external: PathBuf,
        locked_dirs: Vec<PathBuf>,
        junctions: Vec<PathBuf>,
    }

    impl TempBrowseFixture {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "dashaohuo-browse-f2-{tag}-{}",
                Uuid::new_v4()
            ));
            let root = base.join("root");
            let external = base.join("external_outside");
            fs::create_dir_all(&root).unwrap();
            fs::create_dir_all(&external).unwrap();
            Self {
                base,
                root: normalize_root_path(&root.to_string_lossy()),
                external: normalize_root_path(&external.to_string_lossy()),
                locked_dirs: Vec::new(),
                junctions: Vec::new(),
            }
        }

        fn scan(&self, manager: &ScanManager) -> (u64, u64) {
            let (id, cancel) = manager.begin_task_for_root(&self.root);
            run_engine_scan(id, &self.root, manager, &cancel, |_| {});
            manager.finish_task(id);
            let slot = manager
                .browse_slot_readonly(id)
                .expect("registered browse slot");
            (id, slot.generation)
        }

        #[cfg(windows)]
        fn create_junction(&mut self, link_path: PathBuf, target: &Path) {
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link_path.to_string_lossy(),
                    &target.to_string_lossy(),
                ])
                .output()
                .expect("run mklink /J");
            assert!(
                status.status.success(),
                "mklink /J failed: stdout={} stderr={}",
                String::from_utf8_lossy(&status.stdout),
                String::from_utf8_lossy(&status.stderr)
            );
            self.junctions.push(link_path);
        }

        #[cfg(windows)]
        fn deny_list_dir(&mut self, dir: &Path) {
            let out = std::process::Command::new("icacls")
                .args([dir.to_string_lossy().as_ref(), "/deny", "*S-1-1-0:(RD)"])
                .output()
                .expect("run icacls /deny");
            assert!(
                out.status.success(),
                "icacls /deny failed: stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            self.locked_dirs.push(dir.to_path_buf());
        }
    }

    impl Drop for TempBrowseFixture {
        fn drop(&mut self) {
            #[cfg(windows)]
            for dir in &self.locked_dirs {
                let _ = std::process::Command::new("icacls")
                    .args([dir.to_string_lossy().as_ref(), "/remove:d", "*S-1-1-0"])
                    .output();
            }
            for j in &self.junctions {
                let _ = fs::remove_dir(j);
            }
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn req_root(scan_id: u64, generation: Option<u64>) -> BrowseRequest {
        BrowseRequest {
            scan_id,
            generation,
            dir_token: None,
            cursor: None,
            limit: None,
            query: None,
            sort: None,
        }
    }

    fn make_synthetic_100k_rows() -> Vec<RawDirEntry> {
        let mut rows = Vec::with_capacity(100_000);
        for i in 0u32..100_000 {
            let (name, is_dir, is_link, size_bytes, ext) = if i % 500 == 0 {
                // 200 个链接条目
                (format!("link_entry_{i:06}"), true, true, None, None)
            } else if i % 250 == 1 {
                // 400 个索引未覆盖目录（大小未知 -> None，绝不为 0）
                (format!("uncovered_dir_{i:06}"), true, false, None, None)
            } else if i % 50 == 2 {
                // 2,000 个已索引目录（含若干 0 字节空目录与同大小并列项）
                let sz = if i < 200 {
                    0
                } else {
                    u64::from((i % 700) + 1) * 4096
                };
                (format!("indexed_dir_{i:06}"), true, false, Some(sz), None)
            } else {
                // 97,400 个直属文件（含大小并列项、混合大小写名称、多种扩展名）
                let sz = u64::from(i % 2000) * 1024 + u64::from(i % 13);
                let (prefix, ext_str) = match i % 5 {
                    0 => ("Mirror_Image", "iso"),
                    1 => ("Cache_Blob", "dat"),
                    2 => ("Log_Chunk", "log"),
                    3 => ("Archive_Pack", "zip"),
                    _ => ("Doc_Note", "txt"),
                };
                (
                    format!("{prefix}_{i:06}.{ext_str}"),
                    false,
                    false,
                    Some(sz),
                    Some(ext_str.to_owned()),
                )
            };
            rows.push(RawDirEntry {
                name,
                is_dir,
                is_link,
                size_bytes,
                mtime_ms: Some(1_735_500_000_000 + u64::from(i)),
                ext,
            });
        }
        rows
    }

    #[test]
    fn synthetic_100k_rows_paginates_without_dups_or_gaps_within_limits_and_reuses_index() {
        let fx = TempBrowseFixture::new("100k");
        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();
        let synthetic = Arc::new(make_synthetic_100k_rows());
        let enum_calls = Arc::new(AtomicU64::new(0));

        let call_page = |req: BrowseRequest| {
            let synth = Arc::clone(&synthetic);
            let calls = Arc::clone(&enum_calls);
            browse_directory_with_hooks(
                &manager,
                &cache,
                req,
                move |_slot, _path, _is_root| {
                    calls.fetch_add(1, AtomicOrdering::Relaxed);
                    Ok(RawDirListing {
                        entries: (*synth).clone(),
                        unreadable_entries: 0,
                    })
                },
                |_child| None,
            )
        };

        // 1) 全量 10 万行 size_desc 翻页（故意请求 limit=500 验证服务端钳制 ≤ 200 且包体 ≤ 512 KiB）
        let started = Instant::now();
        let mut seen = HashSet::with_capacity(100_000);
        let mut ordered_size_desc = Vec::with_capacity(100_000);
        let mut cursor: Option<String> = None;
        let mut root_token: Option<String> = None;
        let mut pages = 0usize;
        let mut max_packet_bytes = 0usize;
        let mut total_packet_bytes = 0usize;
        let mut first_page_ms = 0.0f64;

        loop {
            let p_start = Instant::now();
            let resp = call_page(BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: root_token.clone(),
                cursor: cursor.clone(),
                limit: Some(500),
                query: None,
                sort: Some("size_desc".into()),
            })
            .expect("100k page must succeed");
            if pages == 0 {
                first_page_ms = p_start.elapsed().as_secs_f64() * 1000.0;
                assert!(resp.truncated, "limit=500 with remaining rows must mark truncated");
                root_token = Some(resp.token.clone());
            }

            let serialized = serde_json::to_vec(&resp).expect("serialize page");
            assert!(
                serialized.len() <= MAX_RESPONSE_BYTES,
                "page {pages} serialized {} bytes > 512 KiB",
                serialized.len()
            );
            assert!(
                resp.items.len() <= MAX_LIMIT,
                "page {pages} returned {} items > {MAX_LIMIT}",
                resp.items.len()
            );
            max_packet_bytes = max_packet_bytes.max(serialized.len());
            total_packet_bytes += serialized.len();
            assert_eq!(resp.total_entries, 100_000);
            assert_eq!(resp.matched_entries, 100_000);

            for item in &resp.items {
                assert!(
                    seen.insert(item.entry_id.clone()),
                    "duplicate entryId on page {pages}: {}",
                    item.entry_id
                );
                if item.is_link {
                    assert_eq!(item.size_bytes, None);
                    assert_eq!(item.dir_token, None);
                }
                ordered_size_desc.push((item.size_bytes, item.entry_id.clone(), item.name.clone()));
            }
            pages += 1;
            if let Some(next) = resp.next_cursor {
                cursor = Some(next);
            } else {
                assert!(!resp.has_more);
                break;
            }
        }
        let elapsed_all_ms = started.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(seen.len(), 100_000, "must visit all 100,000 rows without missing any");
        assert_eq!(pages, 500, "100,000 / 200 = exactly 500 pages");
        assert_eq!(enum_calls.load(AtomicOrdering::Relaxed), 1, "must enumerate 100k dir only once");
        let st_after_size = cache.stats();
        assert_eq!(st_after_size.index_builds, 1, "lightweight index built once");
        assert_eq!(st_after_size.sort_builds, 1, "size_desc sorted exactly once across 500 pages");
        assert_eq!(st_after_size.index_hits, 499);
        assert_eq!(st_after_size.view_hits, 499);

        // 全局跨页排序严格校验：已知大小降序（并列按 entryId 升序），未知大小（None）排末尾且按 entryId 升序
        for pair in ordered_size_desc.windows(2) {
            let (sz_a, id_a, _) = &pair[0];
            let (sz_b, id_b, _) = &pair[1];
            let ord = match (sz_a, sz_b) {
                (Some(a), Some(b)) => b.cmp(a).then_with(|| id_a.cmp(id_b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => id_a.cmp(id_b),
            };
            assert_eq!(ord, Ordering::Less, "size_desc order violated between {pair:?}");
        }
        // 末尾 600 项必须是 200 个链接 + 400 个未知大小目录（size_bytes == None）
        let unknown_count = ordered_size_desc.iter().filter(|(s, _, _)| s.is_none()).count();
        assert_eq!(unknown_count, 600);
        assert!(ordered_size_desc[100_000 - 600..].iter().all(|(s, _, _)| s.is_none()));

        // 2) 同目录下 query + sort 跨页一致，且不重复构建轻量行索引
        let mut q_seen = HashSet::new();
        let mut q_cursor: Option<String> = None;
        let mut q_size_items = Vec::new();
        loop {
            let resp = call_page(BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: root_token.clone(),
                cursor: q_cursor.clone(),
                limit: Some(200),
                query: Some("mIrRoR_iMaGe_00".into()),
                sort: Some("size_desc".into()),
            })
            .expect("query+size_desc page");
            let bytes = serde_json::to_vec(&resp).unwrap().len();
            assert!(bytes <= MAX_RESPONSE_BYTES);
            for item in &resp.items {
                assert!(item.name.to_lowercase().contains("mirror_image_00"));
                assert!(seen.contains(&item.entry_id), "entryId must stay stable under query");
                assert!(q_seen.insert(item.entry_id.clone()));
                q_size_items.push((item.size_bytes, item.entry_id.clone()));
            }
            if let Some(next) = resp.next_cursor {
                q_cursor = Some(next);
            } else {
                break;
            }
        }
        let expected_q_count = synthetic
            .iter()
            .filter(|r| r.name.to_lowercase().contains("mirror_image_00"))
            .count();
        assert_eq!(expected_q_count, 1980);
        assert_eq!(
            q_seen.len(),
            expected_q_count,
            "000000..009999 step 5 minus 20 link_entry multiples of 500 = 1980 mirror_image_00* rows"
        );
        assert_eq!(cache.stats().index_builds, 1, "query reuses DirIndex");
        assert_eq!(cache.stats().sort_builds, 1, "query under size_desc reuses existing sort");

        // 同 query 切换 name_asc 跨页一致，且 entryId 集合完全相同
        let mut q_name_seen = HashSet::new();
        let mut q_name_list = Vec::new();
        let mut qn_cursor: Option<String> = None;
        loop {
            let resp = call_page(BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: root_token.clone(),
                cursor: qn_cursor.clone(),
                limit: Some(150),
                query: Some("mirror_image_00".into()),
                sort: Some("name_asc".into()),
            })
            .expect("query+name_asc page");
            for item in &resp.items {
                assert!(q_name_seen.insert(item.entry_id.clone()));
                q_name_list.push((item.name.to_lowercase(), item.name.clone(), item.entry_id.clone()));
            }
            if let Some(next) = resp.next_cursor {
                qn_cursor = Some(next);
            } else {
                break;
            }
        }
        assert_eq!(q_name_seen, q_seen, "entryId set must be identical across sorts");
        for pair in q_name_list.windows(2) {
            assert!(pair[0] < pair[1], "name_asc order violated across pages");
        }
        assert_eq!(cache.stats().index_builds, 1);
        assert_eq!(cache.stats().sort_builds, 2, "only 1 size_desc + 1 name_asc full sort");

        eprintln!(
            "[F2_BENCH_100K] pages={} first_page_ms={:.2} total_500_pages_ms={:.2} avg_page_ms={:.3} max_packet_bytes={} avg_packet_bytes={} index_builds={} sort_builds={}",
            pages,
            first_page_ms,
            elapsed_all_ms,
            elapsed_all_ms / pages as f64,
            max_packet_bytes,
            total_packet_bytes / pages,
            cache.stats().index_builds,
            cache.stats().sort_builds,
        );
    }

    #[test]
    fn payload_exceeding_512kib_auto_truncates_with_next_cursor_and_no_lost_rows() {
        let fx = TempBrowseFixture::new("512kib-cap");
        // 构造较深目录链使每个子目录 token 较长，再叠加 200 个长 UTF-8 目录名，触发 512 KiB 自动截断
        let mut deep = fx.root.clone();
        let mut segs = Vec::new();
        for i in 0..8 {
            let seg = format!("nested_segment_{i:02}_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
            deep.push(&seg);
            segs.push(seg);
        }
        fs::create_dir_all(&deep).unwrap();
        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        // 逐级走到深层目录（先拿根 token，再用测试同进程签名定位已存在的深层目录，走真实约束校验）
        let slot = manager.browse_slot_readonly(scan_id).unwrap();
        let deep_stamp = stamp(&deep);
        let deep_token = encode_dir_token(&DirTokenPayload {
            v: 1,
            root_key: slot.root_key.clone(),
            rel_segments: segs,
            root_stamp: slot.root_identity,
            dir_stamp: deep_stamp,
            scan_id,
            generation,
            snapshot_version: slot.snapshot_version,
        })
        .unwrap();

        // 200 个长 UTF-8 目录条目：单条约 3 KiB（含长 name 与深层 dirToken），200 条 > 600 KiB > 512 KiB
        let big_rows: Vec<RawDirEntry> = (0u32..200)
            .map(|i| RawDirEntry {
                name: format!("超长目录名夹具_{i:04}_{}", "测".repeat(220)),
                is_dir: true,
                is_link: false,
                size_bytes: Some(u64::from(200 - i) * 1024),
                mtime_ms: Some(1_735_500_000_000),
                ext: None,
            })
            .collect();

        let mut cursor: Option<String> = None;
        let mut collected = HashSet::new();
        let mut page_lens = Vec::new();
        let mut page_bytes = Vec::new();
        let mut saw_truncated = false;

        loop {
            let rows_clone = big_rows.clone();
            let resp = browse_directory_with_hooks(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(deep_token.clone()),
                    cursor: cursor.clone(),
                    limit: Some(200),
                    query: None,
                    sort: Some("size_desc".into()),
                },
                move |_, _, _| {
                    Ok(RawDirListing {
                        entries: rows_clone,
                        unreadable_entries: 0,
                    })
                },
                |_| None,
            )
            .expect("512KiB capped page must succeed");

            let serialized_len = serde_json::to_vec(&resp).unwrap().len();
            assert!(
                serialized_len <= MAX_RESPONSE_BYTES,
                "serialized {} > 512 KiB",
                serialized_len
            );
            page_lens.push(resp.items.len());
            page_bytes.push(serialized_len);
            if resp.truncated {
                saw_truncated = true;
                assert!(resp.items.len() < 200);
                assert!(resp.next_cursor.is_some());
            }
            for item in &resp.items {
                assert!(collected.insert(item.entry_id.clone()), "no duplicate on truncated split");
            }
            if let Some(next) = resp.next_cursor {
                cursor = Some(next);
            } else {
                break;
            }
        }

        assert!(saw_truncated, "expected >512KiB payload to trigger automatic truncation");
        assert!(page_lens.len() >= 2, "must split into >= 2 pages, got {page_lens:?}");
        assert_eq!(collected.len(), 200, "all 200 rows preserved across payload-truncated pages");
        eprintln!(
            "[F2_BENCH_512K_CAP] pages={} items_per_page={:?} bytes_per_page={:?}",
            page_lens.len(),
            page_lens,
            page_bytes
        );
    }

    #[test]
    fn real_dir_uses_snapshot_index_totals_direct_files_and_marks_uncovered_dir_size_null() {
        let fx = TempBrowseFixture::new("real-tree");
        fs::create_dir_all(fx.root.join("Photos").join("2026")).unwrap();
        fs::create_dir_all(fx.root.join("EmptyIndexed")).unwrap();
        fs::write(fx.root.join("Photos").join("2026").join("a.jpg"), vec![1u8; 4096]).unwrap();
        fs::write(fx.root.join("Photos").join("notes.TXT"), vec![2u8; 256]).unwrap();
        fs::write(fx.root.join("readme.MD"), vec![3u8; 128]).unwrap();
        fs::write(fx.root.join("noext"), vec![4u8; 64]).unwrap();

        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        // 扫描完成后新建目录：快照索引未覆盖，sizeBytes 必须为 None（绝不能用 0 冒充）
        fs::create_dir_all(fx.root.join("CreatedAfterScan").join("Nested")).unwrap();
        fs::write(
            fx.root.join("CreatedAfterScan").join("Nested").join("payload.bin"),
            vec![5u8; 8192],
        )
        .unwrap();

        let root_page =
            browse_directory_blocking(&manager, &cache, req_root(scan_id, Some(generation)))
                .expect("root browse");
        assert_eq!(root_page.parent_token, None);
        assert_eq!(root_page.breadcrumbs.len(), 1);
        assert_eq!(root_page.total_entries, 5);

        let by_name = |page: &BrowseDirectoryResponse, name: &str| -> BrowseEntry {
            page.items
                .iter()
                .find(|e| e.name == name)
                .cloned()
                .unwrap_or_else(|| panic!("missing entry {name}"))
        };

        let photos = by_name(&root_page, "Photos");
        assert!(photos.is_dir && !photos.is_link);
        assert_eq!(photos.size_bytes, Some(4096 + 256));
        assert!(photos.dir_token.is_some());
        assert_eq!(photos.ext, None);

        let empty_idx = by_name(&root_page, "EmptyIndexed");
        assert!(empty_idx.is_dir && !empty_idx.is_link);
        assert_eq!(empty_idx.size_bytes, Some(0), "indexed empty dir truly has 0 bytes");

        let uncovered = by_name(&root_page, "CreatedAfterScan");
        assert!(uncovered.is_dir && !uncovered.is_link);
        assert_eq!(
            uncovered.size_bytes, None,
            "uncovered directory must report sizeBytes=null, never 0"
        );
        // 序列化 JSON 显式含 "sizeBytes": null
        let uncovered_json = serde_json::to_value(&uncovered).unwrap();
        assert!(uncovered_json.get("sizeBytes").is_some_and(|v| v.is_null()));

        // size_desc 下，未知大小目录必须排在 0 字节已知大小目录之后
        let pos_empty = root_page
            .items
            .iter()
            .position(|e| e.name == "EmptyIndexed")
            .unwrap();
        let pos_uncovered = root_page
            .items
            .iter()
            .position(|e| e.name == "CreatedAfterScan")
            .unwrap();
        assert!(pos_uncovered > pos_empty);

        let readme = by_name(&root_page, "readme.MD");
        assert!(!readme.is_dir && !readme.is_link);
        assert_eq!(readme.size_bytes, Some(128));
        assert_eq!(readme.ext.as_deref(), Some("md"));
        assert!(readme.mtime.is_some());
        assert_eq!(readme.dir_token, None);

        let noext = by_name(&root_page, "noext");
        assert_eq!(noext.ext, None);
        assert_eq!(noext.size_bytes, Some(64));

        // 逐级进入 Photos：子目录 2026 取快照 bridge::children 总量，直属文件 notes.TXT 取直接枚举元数据
        let photos_page = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: photos.dir_token.clone(),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect("drill into Photos");
        assert_eq!(photos_page.parent_token.as_deref(), Some(root_page.token.as_str()));
        assert_eq!(photos_page.breadcrumbs.len(), 2);
        assert_eq!(photos_page.breadcrumbs[1].name, "Photos");
        let y2026 = by_name(&photos_page, "2026");
        assert_eq!(y2026.size_bytes, Some(4096));
        let notes = by_name(&photos_page, "notes.TXT");
        assert_eq!(notes.size_bytes, Some(256));
        assert_eq!(notes.ext.as_deref(), Some("txt"));

        // 逐级进入 CreatedAfterScan：不递归测量 Nested，Nested 也必须是 sizeBytes=null
        let after_page = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: uncovered.dir_token.clone(),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect("drill into uncovered dir");
        let nested = by_name(&after_page, "Nested");
        assert_eq!(nested.size_bytes, None, "must not recursively measure uncovered subtree");

        // 无索引槽（index = None）时，子目录大小一律为 null
        let (no_idx_id, no_idx_gen) = manager.register_test_slot_without_index(&fx.root);
        let no_idx_page =
            browse_directory_blocking(&manager, &cache, req_root(no_idx_id, Some(no_idx_gen)))
                .expect("browse without index");
        assert_eq!(by_name(&no_idx_page, "Photos").size_bytes, None);
        assert_eq!(by_name(&no_idx_page, "readme.MD").size_bytes, Some(128));
    }

    #[cfg(windows)]
    #[test]
    fn junction_reparse_point_is_flagged_is_link_not_followed_and_has_null_size() {
        let mut fx = TempBrowseFixture::new("junction");
        fs::create_dir_all(fx.external.join("secret_sub")).unwrap();
        fs::write(fx.external.join("secret.bin"), vec![9u8; 1024 * 1024]).unwrap();
        let junction_path = fx.root.join("LinkOut");
        let external = fx.external.clone();
        fx.create_junction(junction_path.clone(), &external);
        fs::create_dir_all(fx.root.join("NormalDir")).unwrap();
        fs::write(fx.root.join("NormalDir").join("ok.txt"), b"ok").unwrap();

        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        let page = browse_directory_blocking(&manager, &cache, req_root(scan_id, Some(generation)))
            .expect("root browse with junction");
        let link = page
            .items
            .iter()
            .find(|e| e.name == "LinkOut")
            .expect("LinkOut listed");
        assert!(link.is_link, "junction must be flagged isLink=true");
        assert_eq!(link.size_bytes, None, "link must not expand target size or fake 0");
        assert_eq!(link.dir_token, None, "link must never mint enterable dirToken");

        // 即使内部伪造指向 LinkOut 或 LinkOut/secret_sub 的已签名 token，也必须被 link_blocked 拦截
        let slot = manager.browse_slot_readonly(scan_id).unwrap();
        for segs in [vec!["LinkOut".into()], vec!["LinkOut".into(), "secret_sub".into()]] {
            let forged = encode_dir_token(&DirTokenPayload {
                v: 1,
                root_key: slot.root_key.clone(),
                rel_segments: segs,
                root_stamp: slot.root_identity,
                dir_stamp: None,
                scan_id,
                generation,
                snapshot_version: slot.snapshot_version,
            })
            .unwrap();
            let err = browse_directory_blocking(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(forged),
                    cursor: None,
                    limit: None,
                    query: None,
                    sort: None,
                },
            )
            .expect_err("following junction must fail");
            assert_eq!(err.code, BrowseErrorCode::LinkBlocked);
        }
    }

    #[cfg(windows)]
    #[test]
    fn permission_denied_directory_returns_structured_error_without_breaking_parent() {
        let mut fx = TempBrowseFixture::new("acl-deny");
        let locked = fx.root.join("LockedDir");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("hidden.txt"), b"secret").unwrap();
        fs::write(fx.root.join("visible.txt"), b"hello").unwrap();

        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        let root_page =
            browse_directory_blocking(&manager, &cache, req_root(scan_id, Some(generation)))
                .expect("root browse before deny");
        let locked_entry = root_page
            .items
            .iter()
            .find(|e| e.name == "LockedDir")
            .expect("LockedDir present");
        let locked_token = locked_entry.dir_token.clone().expect("LockedDir token");

        fx.deny_list_dir(&locked);

        let err = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(locked_token),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect_err("denied directory must return permission_denied");
        assert_eq!(err.code, BrowseErrorCode::PermissionDenied);
        assert!(!err.stale);
        assert_eq!(err.action, "parent");

        // 父目录仍正常可读
        let root_again =
            browse_directory_blocking(&manager, &cache, req_root(scan_id, Some(generation)))
                .expect("parent still readable");
        assert!(root_again.items.iter().any(|e| e.name == "visible.txt"));
    }

    #[test]
    fn path_escape_traversal_and_raw_paths_are_rejected() {
        let fx = TempBrowseFixture::new("escape");
        fs::create_dir_all(fx.root.join("Sub")).unwrap();
        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();
        let slot = manager.browse_slot_readonly(scan_id).unwrap();

        // 1) 前端直传任意路径或伪造/篡改 token -> invalid_token
        for bad_raw in [
            r"C:\Windows",
            r"..\external_outside",
            "../../etc/passwd",
            "dt1.not-valid-base64.badmac",
            &format!("{}.tampered", encode_dir_token(&DirTokenPayload {
                v: 1,
                root_key: slot.root_key.clone(),
                rel_segments: vec![],
                root_stamp: slot.root_identity,
                dir_stamp: Some(slot.root_identity),
                scan_id,
                generation,
                snapshot_version: slot.snapshot_version,
            }).unwrap()),
        ] {
            let err = browse_directory_blocking(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(bad_raw.to_owned()),
                    cursor: None,
                    limit: None,
                    query: None,
                    sort: None,
                },
            )
            .expect_err("raw path or tampered token must fail");
            assert_eq!(err.code, BrowseErrorCode::InvalidToken, "for input {bad_raw}");
        }

        // 2) 即使构造已签名 token 注入 .. / 绝对路径 / 盘符 / 分隔符 / NUL -> path_outside_root
        for bad_segs in [
            vec!["..".to_owned()],
            vec!["Sub".to_owned(), "..".to_owned(), "..".to_owned()],
            vec![".".to_owned()],
            vec!["".to_owned()],
            vec![r"C:\Windows".to_owned()],
            vec![r"Sub\..\external_outside".to_owned()],
            vec!["Sub/Nested".to_owned()],
            vec!["bad\0seg".to_owned()],
        ] {
            let signed = encode_dir_token(&DirTokenPayload {
                v: 1,
                root_key: slot.root_key.clone(),
                rel_segments: bad_segs.clone(),
                root_stamp: slot.root_identity,
                dir_stamp: None,
                scan_id,
                generation,
                snapshot_version: slot.snapshot_version,
            })
            .unwrap();
            let err = browse_directory_blocking(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(signed),
                    cursor: None,
                    limit: None,
                    query: None,
                    sort: None,
                },
            )
            .expect_err("escaped segments must fail");
            assert_eq!(
                err.code,
                BrowseErrorCode::PathOutsideRoot,
                "for segments {bad_segs:?}"
            );
        }
    }

    #[test]
    fn volume_stamp_change_and_dir_rename_delete_recreate_return_explicit_errors() {
        let fx = TempBrowseFixture::new("stale-and-volume");
        fs::create_dir_all(fx.root.join("ToRename")).unwrap();
        fs::create_dir_all(fx.root.join("ToDelete")).unwrap();
        fs::create_dir_all(fx.root.join("ToRecreate")).unwrap();
        fs::create_dir_all(fx.root.join("ToFile")).unwrap();

        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        let root_page =
            browse_directory_blocking(&manager, &cache, req_root(scan_id, Some(generation)))
                .expect("root browse");
        let tok_of = |name: &str| {
            root_page
                .items
                .iter()
                .find(|e| e.name == name)
                .and_then(|e| e.dir_token.clone())
                .unwrap()
        };
        let tok_rename = tok_of("ToRename");
        let tok_delete = tok_of("ToDelete");
        let tok_recreate = tok_of("ToRecreate");
        let tok_file = tok_of("ToFile");

        // 1) 换卷（root stamp 卷序列号变化）-> volume_changed，且不修改 ScanManager 状态
        let orig_root_stamp = stamp(&fx.root).unwrap();
        let audit_before_vol = manager.audit_state();
        {
            let _guard = override_stamp_for_test(
                &fx.root,
                Some(orig_root_stamp.with_volume(orig_root_stamp.volume ^ 0x5A5A)),
            );
            let err_root = browse_directory_blocking(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(root_page.token.clone()),
                    cursor: None,
                    limit: None,
                    query: None,
                    sort: None,
                },
            )
            .expect_err("volume change must fail root token");
            assert_eq!(err_root.code, BrowseErrorCode::VolumeChanged);
            assert!(err_root.stale);

            let err_child = browse_directory_blocking(
                &manager,
                &cache,
                BrowseRequest {
                    scan_id,
                    generation: Some(generation),
                    dir_token: Some(tok_rename.clone()),
                    cursor: None,
                    limit: None,
                    query: None,
                    sort: None,
                },
            )
            .expect_err("volume change must fail child token");
            assert_eq!(err_child.code, BrowseErrorCode::VolumeChanged);
            assert!(err_child.stale);
        }
        assert_eq!(
            manager.audit_state(),
            audit_before_vol,
            "volume_changed during read-only browse must not mutate ScanManager"
        );

        // 2) 目录改名 -> not_found (stale = true, action = parent)
        fs::rename(fx.root.join("ToRename"), fx.root.join("Renamed")).unwrap();
        let err_rename = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(tok_rename),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect_err("renamed dir must fail");
        assert_eq!(err_rename.code, BrowseErrorCode::NotFound);
        assert!(err_rename.stale);
        assert_eq!(err_rename.action, "parent");

        // 3) 目录删除 -> not_found (stale = true, action = parent)
        fs::remove_dir(fx.root.join("ToDelete")).unwrap();
        let err_del = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(tok_delete),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect_err("deleted dir must fail");
        assert_eq!(err_del.code, BrowseErrorCode::NotFound);
        assert!(err_del.stale);

        // 4) 目录删除后以同名重建 -> 身份 stamp 变化 -> stale
        fs::remove_dir(fx.root.join("ToRecreate")).unwrap();
        fs::create_dir(fx.root.join("ToRecreate")).unwrap();
        let err_recreate = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(tok_recreate),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect_err("recreated dir must fail with stale");
        assert_eq!(err_recreate.code, BrowseErrorCode::Stale);
        assert!(err_recreate.stale);

        // 5) 目录被替换为同名文件 -> stale
        fs::remove_dir(fx.root.join("ToFile")).unwrap();
        fs::write(fx.root.join("ToFile"), b"now a file").unwrap();
        let err_file = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(tok_file),
                cursor: None,
                limit: None,
                query: None,
                sort: None,
            },
        )
        .expect_err("dir replaced by file must fail with stale");
        assert_eq!(err_file.code, BrowseErrorCode::Stale);
        assert!(err_file.stale);

        // 6) 错误代际 / 旧 scanId -> stale
        let err_gen = browse_directory_blocking(
            &manager,
            &cache,
            req_root(scan_id, Some(generation + 99)),
        )
        .expect_err("mismatched generation must fail");
        assert_eq!(err_gen.code, BrowseErrorCode::Stale);
        assert!(err_gen.stale);
    }

    #[test]
    fn cursor_rejects_cross_query_cross_sort_cross_dir_tampered_and_stale_dir_changes() {
        let fx = TempBrowseFixture::new("cursor-binding");
        fs::create_dir_all(fx.root.join("Sub")).unwrap();
        for i in 0..25 {
            fs::write(fx.root.join(format!("alpha_{i:02}.txt")), vec![0u8; (i + 1) * 10]).unwrap();
            fs::write(
                fx.root.join("Sub").join(format!("sub_{i:02}.txt")),
                vec![0u8; (i + 1) * 10],
            )
            .unwrap();
        }
        let manager = ScanManager::default();
        let (scan_id, generation) = fx.scan(&manager);
        let cache = BrowseCache::default();

        let p1 = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: None,
                cursor: None,
                limit: Some(10),
                query: None,
                sort: Some("size_desc".into()),
            },
        )
        .expect("page 1");
        let c1 = p1.next_cursor.clone().expect("c1");
        let sub_tok = p1
            .items
            .iter()
            .find(|e| e.name == "Sub")
            .and_then(|e| e.dir_token.clone())
            .expect("Sub token");

        // 1) 换 query 复用旧游标 -> invalid_cursor
        let err_q = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(p1.token.clone()),
                cursor: Some(c1.clone()),
                limit: Some(10),
                query: Some("alpha".into()),
                sort: Some("size_desc".into()),
            },
        )
        .expect_err("cursor across query must fail");
        assert_eq!(err_q.code, BrowseErrorCode::InvalidCursor);

        // 2) 换 sort 复用旧游标 -> invalid_cursor
        let err_s = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(p1.token.clone()),
                cursor: Some(c1.clone()),
                limit: Some(10),
                query: None,
                sort: Some("name_asc".into()),
            },
        )
        .expect_err("cursor across sort must fail");
        assert_eq!(err_s.code, BrowseErrorCode::InvalidCursor);

        // 3) 换子目录 token 复用父目录游标 -> invalid_cursor
        let err_d = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(sub_tok.clone()),
                cursor: Some(c1.clone()),
                limit: Some(10),
                query: None,
                sort: Some("size_desc".into()),
            },
        )
        .expect_err("cursor across dir must fail");
        assert_eq!(err_d.code, BrowseErrorCode::InvalidCursor);

        // 4) 篡改游标字符串 -> invalid_cursor
        let err_bad = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(p1.token.clone()),
                cursor: Some("bc1.forged.cursor".into()),
                limit: Some(10),
                query: None,
                sort: Some("size_desc".into()),
            },
        )
        .expect_err("tampered cursor must fail");
        assert_eq!(err_bad.code, BrowseErrorCode::InvalidCursor);

        // 5) 目录增删文件导致 mtime 变化 -> 旧游标被拒（stale）
        let sub_p1 = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(sub_tok.clone()),
                cursor: None,
                limit: Some(5),
                query: None,
                sort: Some("name_asc".into()),
            },
        )
        .expect("sub page 1");
        let sub_c1 = sub_p1.next_cursor.clone().expect("sub c1");
        std::thread::sleep(std::time::Duration::from_millis(25));
        fs::write(fx.root.join("Sub").join("new_arrived.txt"), b"x").unwrap();
        let err_mut = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id,
                generation: Some(generation),
                dir_token: Some(sub_tok.clone()),
                cursor: Some(sub_c1),
                limit: Some(5),
                query: None,
                sort: Some("name_asc".into()),
            },
        )
        .expect_err("stale cursor after dir mutation must fail");
        assert_eq!(err_mut.code, BrowseErrorCode::Stale);
        assert!(err_mut.stale);
    }

    #[test]
    fn browse_is_strictly_readonly_across_multi_slot_foreground_and_published_manifest_and_runs_on_worker() {
        let base = std::env::temp_dir().join(format!(
            "dashaohuo-browse-readonly-{}",
            Uuid::new_v4()
        ));
        let root_c = normalize_root_path(&base.join("drive_c").to_string_lossy());
        let root_d = normalize_root_path(&base.join("drive_d").to_string_lossy());
        let cfg_dir = base.join("_cfg");
        fs::create_dir_all(root_c.join("FolderC")).unwrap();
        fs::create_dir_all(root_d.join("FolderD")).unwrap();
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::File::create_new(root_c.join("FolderC").join("c.bin"))
            .unwrap()
            .set_len(12 * 1024 * 1024)
            .unwrap();
        fs::File::create_new(root_d.join("FolderD").join("d.bin"))
            .unwrap()
            .set_len(12 * 1024 * 1024)
            .unwrap();
        crate::ai_config::save_to_dir(
            &cfg_dir,
            &crate::ai_config::AiConfig {
                provider: "custom".into(),
                model: "offline-model".into(),
                base_url: "http://127.0.0.1:19999/v1".into(),
                api_key: "MockReadonlyKey".into(),
                saved: true,
                ..Default::default()
            },
        )
        .unwrap();

        // 写一份哨兵已发布清单目录内容，断言 browse_directory 绝不触碰
        let sentinel_dir = cfg_dir.join("ai-analysis");
        fs::create_dir_all(&sentinel_dir).unwrap();
        let sentinel_manifest = sentinel_dir.join("published-sentinel.json");
        let sentinel_bytes = br#"{"publicationId":"pub-1","items":["FolderD"]}"#;
        fs::write(&sentinel_manifest, sentinel_bytes).unwrap();

        let manager = ScanManager::default();
        let (id_c, cancel_c) = manager.begin_task_for_root(&root_c);
        run_engine_scan(id_c, &root_c, &manager, &cancel_c, |_| {});
        manager.finish_task(id_c);

        let (id_d, cancel_d) = manager.begin_task_for_root(&root_d);
        run_engine_scan(id_d, &root_d, &manager, &cancel_d, |_| {});
        manager.finish_task(id_d);

        // 在前台盘 D 上生成预览票据（检验 browse 非前台盘 C 绝不作废前台票据或切前台 scanId）
        let preview_d = crate::evidence::prepare(&manager, id_d, &cfg_dir).unwrap();
        assert!(preview_d.ticket.is_some());

        let audit_before = manager.audit_state();
        let st_c_before = manager.evidence_status(id_c);
        let st_d_before = manager.evidence_status(id_d);
        let (rev_snap_before, rev_before) = manager.review_session().expect("review session before");
        assert_eq!(audit_before.foreground_scan_id, id_d);
        assert_eq!(audit_before.slots.len(), 2);
        assert!(audit_before.has_prepared);

        let cache = BrowseCache::default();

        // 1) 在 worker 线程（spawn_blocking）浏览非前台缓存盘 C 的根目录和子目录
        let caller_tid = std::thread::current().id();
        let (c_root_page, worker_tid) = tauri::async_runtime::block_on(async {
            let m = manager.clone();
            let c = cache.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let tid = std::thread::current().id();
                let res = browse_directory_blocking(
                    &m,
                    &c,
                    req_root(id_c, Some(st_c_before.generation)),
                );
                (res, tid)
            })
            .await
            .unwrap()
        });
        assert_ne!(worker_tid, caller_tid, "browse_directory must run on blocking worker thread");
        let c_root_page = c_root_page.expect("browse cached non-foreground slot C");
        let folder_c_tok = c_root_page
            .items
            .iter()
            .find(|e| e.name == "FolderC")
            .and_then(|e| e.dir_token.clone())
            .expect("FolderC token");
        let c_sub_page = browse_directory_blocking(
            &manager,
            &cache,
            BrowseRequest {
                scan_id: id_c,
                generation: Some(st_c_before.generation),
                dir_token: Some(folder_c_tok),
                cursor: None,
                limit: Some(50),
                query: Some("c.b".into()),
                sort: Some("name_asc".into()),
            },
        )
        .expect("browse FolderC");
        assert_eq!(c_sub_page.items.len(), 1);
        assert_eq!(c_sub_page.items[0].name, "c.bin");

        // 2) 再浏览前台盘 D
        let d_root_page = browse_directory_blocking(
            &manager,
            &cache,
            req_root(id_d, Some(st_d_before.generation)),
        )
        .expect("browse foreground slot D");
        assert!(d_root_page.items.iter().any(|e| e.name == "FolderD"));

        // 3) 严格断言：前台 scanId、generation、所有槽、Arc<ScanSnapshot>/Arc<Index>/Arc<Review> 指针、last_used、票据与已发布清单完全未变
        assert_eq!(manager.audit_state(), audit_before);
        let (rev_snap_after, rev_after) = manager.review_session().expect("review session after");
        assert!(Arc::ptr_eq(&rev_snap_before, &rev_snap_after));
        assert!(Arc::ptr_eq(&rev_before, &rev_after));
        assert_eq!(manager.evidence_status(id_c).status, st_c_before.status);
        assert_eq!(manager.evidence_status(id_d).status, st_d_before.status);
        assert_eq!(fs::read(&sentinel_manifest).unwrap(), sentinel_bytes);

        let _ = fs::remove_dir_all(&base);
    }
}
