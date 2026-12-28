//! ZIP vs extracted-directory read-only content evidence (kernel only).
//!
//! Streams ZIP members (stored/deflated) and directory files through
//! SHA-256 + CRC-32 without extracting anything to disk, then reports one
//! of four verdicts:
//! - `IdenticalContent`: full comparison, identical relative-path sets,
//!   sizes and SHA-256 for every file, and every ZIP CRC verified.
//! - `Mismatch`: a definite difference (path set, size, or hash).
//! - `SampledNoDifference`: sampled files matched; NOT a completeness claim.
//! - `InsufficientEvidence`: unreadable / unsupported / over-limit /
//!   cancelled / unsafe-or-duplicate path / reparse point / invalid input.
//!
//! This module never returns file contents (only aggregate counts and
//! capped relative-path lists) and never recommends deletion:
//! `delete_recommendation` is always `false`. Even `IdenticalContent`
//! only supports "content identical; a human confirms which copy to keep".
//!
//! Integration (not wired in this change): add
//! `pub mod archive_content_check;` to `lib.rs` and the `zip` dependency
//! (see the archive-engine integration note). Dependencies used here are
//! `sha2` and `crc32fast` (already in the product manifest) plus `zip`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

/// Hard limits for one comparison. Exceeding any after-the-fact or
/// up-front bound yields `InsufficientEvidence(LimitExceeded)`.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    /// Max ZIP entries inspected (files + directory entries).
    pub max_entries: usize,
    /// Max regular files found under the directory.
    pub max_dir_files: usize,
    /// Max declared/actual uncompressed bytes across ZIP file members.
    pub max_zip_uncompressed_bytes: u64,
    /// Max total bytes of directory files (metadata sum, then actual reads).
    pub max_dir_bytes: u64,
    /// Max bytes for any single file on either side.
    pub max_file_bytes: u64,
    /// `None` = compare every file. `Some(n)` hashes only the
    /// lexicographically-first `n` common files; a clean sample can only
    /// ever yield `SampledNoDifference`, never `IdenticalContent`.
    pub sample_limit: Option<usize>,
    /// Cap for each reported path list (missing/extra/changed).
    pub max_reported_paths: usize,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            max_entries: 100_000,
            max_dir_files: 100_000,
            max_zip_uncompressed_bytes: 4 * 1024 * 1024 * 1024,
            max_dir_bytes: 4 * 1024 * 1024 * 1024,
            max_file_bytes: 2 * 1024 * 1024 * 1024,
            sample_limit: None,
            max_reported_paths: 64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictKind {
    IdenticalContent,
    Mismatch,
    SampledNoDifference,
    InsufficientEvidence,
}

impl VerdictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VerdictKind::IdenticalContent => "identical_content",
            VerdictKind::Mismatch => "mismatch",
            VerdictKind::SampledNoDifference => "sampled_no_difference",
            VerdictKind::InsufficientEvidence => "insufficient_evidence",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsufficientKind {
    Unreadable,
    Unsupported,
    LimitExceeded,
    Cancelled,
    UnsafePath,
    DuplicatePath,
    ReparsePoint,
    InvalidInput,
    Empty,
}

impl InsufficientKind {
    pub fn as_str(self) -> &'static str {
        match self {
            InsufficientKind::Unreadable => "unreadable",
            InsufficientKind::Unsupported => "unsupported",
            InsufficientKind::LimitExceeded => "limit_exceeded",
            InsufficientKind::Cancelled => "cancelled",
            InsufficientKind::UnsafePath => "unsafe_path",
            InsufficientKind::DuplicatePath => "duplicate_path",
            InsufficientKind::ReparsePoint => "reparse_point",
            InsufficientKind::InvalidInput => "invalid_input",
            InsufficientKind::Empty => "empty",
        }
    }
}

/// One file-level comparison row for the local preview canvas. Paths are
/// relative, capped by `max_reported_paths`, and never include file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRowState {
    Matched,
    Missing,
    Changed,
    Extra,
}

#[derive(Debug, Clone)]
pub struct ArchiveRow {
    pub path: String,
    pub state: ArchiveRowState,
    pub zip_size: Option<u64>,
    pub dir_size: Option<u64>,
}

/// Aggregate evidence only. Relative paths are capped; no file content,
/// hashes of content beyond comparison results, or deletion advice.
#[derive(Debug, Clone)]
pub struct ArchiveCheckReport {
    pub verdict: VerdictKind,
    pub insufficient_kind: Option<InsufficientKind>,
    /// Short human-readable reason for `InsufficientEvidence` (no content).
    pub reason: Option<String>,
    pub zip_files: usize,
    pub dir_files: usize,
    /// Files present on both sides with equal size+hash (within scope).
    pub matched: usize,
    /// In ZIP, not in directory.
    pub missing: usize,
    /// In directory, not in ZIP.
    pub extra: usize,
    /// Present on both sides, hashed, but size/hash differ.
    pub changed: usize,
    /// Number of common files actually hash-compared.
    pub compared: usize,
    /// True when every common file was hash-compared (full coverage).
    pub fully_compared: bool,
    /// True only when every in-scope ZIP member CRC verified.
    pub crc_ok: bool,
    pub total_bytes_compared: u64,
    /// Aggregate logical bytes listed on each side (before hashing).
    pub zip_bytes: u64,
    pub dir_bytes: u64,
    /// Bounded per-file rows for the local comparison canvas. Suppressed
    /// (`max_reported_paths == 0`) when building model evidence cards.
    pub rows: Vec<ArchiveRow>,
    pub missing_paths: Vec<String>,
    pub extra_paths: Vec<String>,
    pub changed_paths: Vec<String>,
    pub paths_truncated: bool,
    /// Always `false`: this report is never a deletion recommendation.
    pub delete_recommendation: bool,
}

impl ArchiveCheckReport {
    fn base() -> Self {
        Self {
            verdict: VerdictKind::InsufficientEvidence,
            insufficient_kind: None,
            reason: None,
            zip_files: 0,
            dir_files: 0,
            matched: 0,
            missing: 0,
            extra: 0,
            changed: 0,
            compared: 0,
            fully_compared: false,
            crc_ok: false,
            total_bytes_compared: 0,
            zip_bytes: 0,
            dir_bytes: 0,
            rows: Vec::new(),
            missing_paths: Vec::new(),
            extra_paths: Vec::new(),
            changed_paths: Vec::new(),
            paths_truncated: false,
            delete_recommendation: false,
        }
    }

    fn insufficient(mut self, kind: InsufficientKind, reason: &str) -> Self {
        self.verdict = VerdictKind::InsufficientEvidence;
        self.insufficient_kind = Some(kind);
        self.reason = Some(reason.to_string());
        self.delete_recommendation = false;
        self
    }
}

struct ZipEntryMeta {
    index: usize,
    rel: String,
    declared_size: u64,
    expected_crc32: u32,
}

fn is_reparse_point(md: &std::fs::Metadata) -> bool {
    if md.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Stream-hash reader, computing SHA-256 + CRC-32 + byte count.
/// Returns Err(()) on cancel/limit/read error; caller classifies via `why`.
fn hash_stream<R: Read>(
    mut reader: R,
    max_file_bytes: u64,
    cancel: &AtomicBool,
) -> Result<([u8; 32], u64, u32), ()> {
    let mut hasher = Sha256::new();
    let mut crc = crc32fast::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        if cancelled(cancel) {
            return Err(());
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let chunk = &buf[..n];
                total = total.checked_add(n as u64).ok_or(())?;
                if total > max_file_bytes {
                    return Err(());
                }
                hasher.update(chunk);
                crc.update(chunk);
            }
            Err(_) => return Err(()),
        }
    }
    let mut sum = [0u8; 32];
    sum.copy_from_slice(&hasher.finalize());
    Ok((sum, total, crc.finalize()))
}

fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        parts.push(c.as_os_str().to_str()?.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Compare ZIP members against the regular files under `dir_root`.
/// Read-only, streaming, no extraction. `cancel` is polled between chunks.
pub fn check_archive_vs_dir(
    zip_path: &Path,
    dir_root: &Path,
    opts: &CheckOptions,
    cancel: &AtomicBool,
) -> ArchiveCheckReport {
    let mut rep = ArchiveCheckReport::base();

    // ---- Input validation (never follow the inputs themselves) ----
    let zip_md = match std::fs::symlink_metadata(zip_path) {
        Ok(m) => m,
        Err(_) => return rep.insufficient(InsufficientKind::InvalidInput, "zip path not readable"),
    };
    if is_reparse_point(&zip_md) {
        return rep.insufficient(
            InsufficientKind::ReparsePoint,
            "zip path is a reparse point",
        );
    }
    if !zip_md.is_file() {
        return rep.insufficient(
            InsufficientKind::InvalidInput,
            "zip path is not a regular file",
        );
    }
    let dir_md = match std::fs::symlink_metadata(dir_root) {
        Ok(m) => m,
        Err(_) => {
            return rep.insufficient(
                InsufficientKind::InvalidInput,
                "directory path not readable",
            );
        }
    };
    if is_reparse_point(&dir_md) {
        return rep.insufficient(
            InsufficientKind::ReparsePoint,
            "directory root is a reparse point",
        );
    }
    if !dir_md.is_dir() {
        return rep.insufficient(
            InsufficientKind::InvalidInput,
            "directory path is not a directory",
        );
    }
    if cancelled(cancel) {
        return rep.insufficient(InsufficientKind::Cancelled, "cancelled before start");
    }

    // ---- Directory listing (iterative, reparse points refused) ----
    // rel -> (full path, metadata size)
    let mut dir_files: BTreeMap<String, (PathBuf, u64)> = BTreeMap::new();
    let mut dir_bytes_meta: u64 = 0;
    let mut stack: Vec<PathBuf> = vec![dir_root.to_path_buf()];
    while let Some(current) = stack.pop() {
        if cancelled(cancel) {
            rep.dir_files = dir_files.len();
            return rep.insufficient(
                InsufficientKind::Cancelled,
                "cancelled during directory walk",
            );
        }
        let read_dir = match std::fs::read_dir(&current) {
            Ok(r) => r,
            Err(_) => {
                rep.dir_files = dir_files.len();
                return rep
                    .insufficient(InsufficientKind::Unreadable, "directory cannot be listed");
            }
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in read_dir {
            match entry {
                Ok(e) => children.push(e.path()),
                Err(_) => {
                    rep.dir_files = dir_files.len();
                    return rep.insufficient(
                        InsufficientKind::Unreadable,
                        "directory entry cannot be read",
                    );
                }
            }
        }
        children.sort();
        // Push reversed so processing order is deterministic (not semantic).
        for path in children.into_iter().rev() {
            let md = match std::fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => {
                    rep.dir_files = dir_files.len();
                    return rep
                        .insufficient(InsufficientKind::Unreadable, "entry metadata unreadable");
                }
            };
            if is_reparse_point(&md) {
                rep.dir_files = dir_files.len();
                return rep.insufficient(
                    InsufficientKind::ReparsePoint,
                    "reparse point encountered, not followed",
                );
            }
            if md.is_dir() {
                stack.push(path);
            } else if md.is_file() {
                let rel = match rel_string(dir_root, &path) {
                    Some(r) => r,
                    None => {
                        rep.dir_files = dir_files.len();
                        return rep.insufficient(
                            InsufficientKind::Unsupported,
                            "non-UTF-8 relative path",
                        );
                    }
                };
                let size = md.len();
                if size > opts.max_file_bytes {
                    rep.dir_files = dir_files.len();
                    return rep.insufficient(
                        InsufficientKind::LimitExceeded,
                        "directory file exceeds per-file byte limit",
                    );
                }
                dir_bytes_meta = match dir_bytes_meta.checked_add(size) {
                    Some(v) => v,
                    None => {
                        rep.dir_files = dir_files.len();
                        return rep.insufficient(
                            InsufficientKind::LimitExceeded,
                            "directory byte overflow",
                        );
                    }
                };
                if dir_bytes_meta > opts.max_dir_bytes || dir_files.len() + 1 > opts.max_dir_files {
                    rep.dir_files = dir_files.len();
                    return rep.insufficient(
                        InsufficientKind::LimitExceeded,
                        "directory limits exceeded",
                    );
                }
                dir_files.insert(rel, (path, size));
            } else {
                rep.dir_files = dir_files.len();
                return rep.insufficient(
                    InsufficientKind::Unsupported,
                    "non-regular entry encountered",
                );
            }
        }
    }
    rep.dir_files = dir_files.len();
    rep.dir_bytes = dir_bytes_meta;

    // ---- ZIP listing ----
    let zip_file = match File::open(zip_path) {
        Ok(f) => f,
        Err(_) => return rep.insufficient(InsufficientKind::Unreadable, "zip cannot be opened"),
    };
    let mut archive = match zip::ZipArchive::new(zip_file) {
        Ok(a) => a,
        Err(_) => return rep.insufficient(InsufficientKind::Unreadable, "zip archive invalid"),
    };
    let total_entries = archive.len();
    if total_entries > opts.max_entries {
        return rep.insufficient(
            InsufficientKind::LimitExceeded,
            "zip entry count over limit",
        );
    }
    let mut zip_metas: Vec<ZipEntryMeta> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut declared_total: u64 = 0;
    for i in 0..total_entries {
        if cancelled(cancel) {
            rep.zip_files = zip_metas.len();
            return rep.insufficient(InsufficientKind::Cancelled, "cancelled during zip listing");
        }
        let entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(_) => {
                rep.zip_files = zip_metas.len();
                return rep.insufficient(InsufficientKind::Unreadable, "zip member unreadable");
            }
        };
        if entry.is_dir() {
            // Directory entries (incl. empty dirs) are not compared as
            // files; this is a documented limitation.
            continue;
        }
        let name = entry.name().to_string();
        if entry.encrypted() {
            rep.zip_files = zip_metas.len();
            return rep.insufficient(
                InsufficientKind::Unsupported,
                "encrypted zip member not supported",
            );
        }
        match entry.compression() {
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated => {}
            _ => {
                rep.zip_files = zip_metas.len();
                return rep.insufficient(
                    InsufficientKind::Unsupported,
                    "unsupported zip compression method",
                );
            }
        }
        // Raw names must be plain '/'-separated relative paths.
        if name.is_empty()
            || name.contains('\\')
            || name
                .split('/')
                .any(|c| c.is_empty() || c == ".." || c == ".")
        {
            rep.zip_files = zip_metas.len();
            return rep.insufficient(InsufficientKind::UnsafePath, "unsafe zip member path");
        }
        let enclosed = match entry.enclosed_name() {
            Some(p) => p,
            None => {
                rep.zip_files = zip_metas.len();
                return rep.insufficient(InsufficientKind::UnsafePath, "unsafe zip member path");
            }
        };
        let mut parts = Vec::new();
        for c in enclosed.components() {
            match c.as_os_str().to_str() {
                Some(s) => parts.push(s.to_string()),
                None => {
                    rep.zip_files = zip_metas.len();
                    return rep
                        .insufficient(InsufficientKind::Unsupported, "non-UTF-8 zip member path");
                }
            }
        }
        let rel = parts.join("/");
        if rel.is_empty() || !seen.insert(rel.clone()) {
            rep.zip_files = zip_metas.len();
            let kind = if rel.is_empty() {
                InsufficientKind::UnsafePath
            } else {
                InsufficientKind::DuplicatePath
            };
            return rep.insufficient(kind, "empty or duplicate zip member path");
        }
        let declared_size = entry.size();
        let expected_crc32 = entry.crc32();
        if declared_size > opts.max_file_bytes {
            rep.zip_files = zip_metas.len();
            return rep.insufficient(
                InsufficientKind::LimitExceeded,
                "zip member exceeds per-file byte limit",
            );
        }
        declared_total = match declared_total.checked_add(declared_size) {
            Some(v) => v,
            None => {
                rep.zip_files = zip_metas.len();
                return rep.insufficient(InsufficientKind::LimitExceeded, "zip byte overflow");
            }
        };
        if declared_total > opts.max_zip_uncompressed_bytes {
            rep.zip_files = zip_metas.len();
            return rep.insufficient(
                InsufficientKind::LimitExceeded,
                "zip uncompressed bytes over limit",
            );
        }
        zip_metas.push(ZipEntryMeta {
            index: i,
            rel,
            declared_size,
            expected_crc32,
        });
    }
    zip_metas.sort_by(|a, b| a.rel.cmp(&b.rel));
    rep.zip_files = zip_metas.len();
    rep.zip_bytes = declared_total;

    // Listing-level accounting (definite, no hashing needed).
    let zip_rels: HashSet<&str> = zip_metas.iter().map(|m| m.rel.as_str()).collect();
    let mut missing: Vec<String> = Vec::new();
    for m in &zip_metas {
        if !dir_files.contains_key(&m.rel) {
            missing.push(m.rel.clone());
        }
    }
    let mut extra: Vec<String> = Vec::new();
    for rel in dir_files.keys() {
        if !zip_rels.contains(rel.as_str()) {
            extra.push(rel.clone());
        }
    }
    rep.missing = missing.len();
    rep.extra = extra.len();
    let cap = opts.max_reported_paths;
    // Preserve listing-level differences even if hashing fails early
    // (CRC/read/cancel): known missing/extra paths must not disappear
    // behind a later InsufficientEvidence return.
    rep.paths_truncated = missing.len() > cap
        || extra.len() > cap
        || zip_metas.len().saturating_add(extra.len()) > cap;
    rep.missing_paths = missing.iter().take(cap).cloned().collect();
    rep.extra_paths = extra.iter().take(cap).cloned().collect();
    if cap > 0 {
        let missing_set: HashSet<&str> = missing.iter().map(String::as_str).collect();
        let mut rows: Vec<ArchiveRow> = Vec::new();
        for meta in &zip_metas {
            if rows.len() >= cap {
                break;
            }
            if missing_set.contains(meta.rel.as_str()) {
                rows.push(ArchiveRow {
                    path: meta.rel.clone(),
                    state: ArchiveRowState::Missing,
                    zip_size: Some(meta.declared_size),
                    dir_size: None,
                });
            }
        }
        for rel in &extra {
            if rows.len() >= cap {
                break;
            }
            rows.push(ArchiveRow {
                path: rel.clone(),
                state: ArchiveRowState::Extra,
                zip_size: None,
                dir_size: dir_files.get(rel).map(|(_, size)| *size),
            });
        }
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        rep.rows = rows;
    }

    // ---- Decide hash scope ----
    let common_sorted: Vec<String> = zip_metas
        .iter()
        .map(|m| m.rel.clone())
        .filter(|r| dir_files.contains_key(r))
        .collect(); // zip_metas sorted => common_sorted sorted
    let fully = match opts.sample_limit {
        None => true,
        Some(n) => n >= common_sorted.len(),
    };
    rep.fully_compared = fully;
    let scope: HashSet<String> = if fully {
        common_sorted.iter().cloned().collect()
    } else {
        common_sorted
            .iter()
            .take(opts.sample_limit.unwrap_or(0))
            .cloned()
            .collect()
    };

    // ---- Hash in-scope ZIP members (CRC verified) ----
    let mut zip_hashes: HashMap<String, (u64, [u8; 32])> = HashMap::new();
    let crc_all_ok = true;
    for meta in &zip_metas {
        if !scope.contains(&meta.rel) {
            continue;
        }
        if cancelled(cancel) {
            rep.crc_ok = false;
            return rep.insufficient(InsufficientKind::Cancelled, "cancelled during zip hashing");
        }
        let mut entry = match archive.by_index(meta.index) {
            Ok(e) => e,
            Err(_) => {
                rep.crc_ok = false;
                return rep.insufficient(InsufficientKind::Unreadable, "zip member unreadable");
            }
        };
        let per_file_cap = opts.max_file_bytes.min(opts.max_zip_uncompressed_bytes);
        match hash_stream(&mut entry, per_file_cap, cancel) {
            Ok((sum, size, crc)) => {
                if crc != meta.expected_crc32 || size != meta.declared_size {
                    rep.crc_ok = false;
                    return rep.insufficient(
                        InsufficientKind::Unreadable,
                        "zip member CRC or size check failed",
                    );
                }
                rep.total_bytes_compared += size;
                zip_hashes.insert(meta.rel.clone(), (size, sum));
            }
            Err(()) => {
                rep.crc_ok = false;
                if cancelled(cancel) {
                    return rep
                        .insufficient(InsufficientKind::Cancelled, "cancelled during zip hashing");
                }
                return rep.insufficient(
                    InsufficientKind::Unreadable,
                    "zip member read failed or over limit",
                );
            }
        }
    }
    // CRC coverage: only meaningful for the hashed scope; full coverage
    // requires every ZIP file member (scope includes extras-relative-to-dir
    // only in full mode). In sample mode we hash scope = sampled common
    // files; unsampled members stay unverified, hence crc_ok describes scope.
    rep.crc_ok = crc_all_ok
        && zip_hashes.len() == scope.len()
        && (!fully || zip_hashes.len() == common_sorted.len());
    if fully {
        // In full mode a zip-only file (missing) is not in scope above.
        // Its CRC is part of "every member verified" for IdenticalContent,
        // but IdenticalContent is impossible while missing>0 anyway.
        // Verify remaining members too so crc_ok is honest in full mode.
        for meta in &zip_metas {
            if zip_hashes.contains_key(&meta.rel) {
                continue;
            }
            if cancelled(cancel) {
                rep.crc_ok = false;
                return rep
                    .insufficient(InsufficientKind::Cancelled, "cancelled during zip hashing");
            }
            let mut entry = match archive.by_index(meta.index) {
                Ok(e) => e,
                Err(_) => {
                    rep.crc_ok = false;
                    return rep.insufficient(InsufficientKind::Unreadable, "zip member unreadable");
                }
            };
            let per_file_cap = opts.max_file_bytes.min(opts.max_zip_uncompressed_bytes);
            match hash_stream(&mut entry, per_file_cap, cancel) {
                Ok((sum, size, crc)) => {
                    if crc != meta.expected_crc32 || size != meta.declared_size {
                        rep.crc_ok = false;
                        return rep.insufficient(
                            InsufficientKind::Unreadable,
                            "zip member CRC or size check failed",
                        );
                    }
                    zip_hashes.insert(meta.rel.clone(), (size, sum));
                }
                Err(()) => {
                    rep.crc_ok = false;
                    if cancelled(cancel) {
                        return rep.insufficient(
                            InsufficientKind::Cancelled,
                            "cancelled during zip hashing",
                        );
                    }
                    return rep.insufficient(
                        InsufficientKind::Unreadable,
                        "zip member read failed or over limit",
                    );
                }
            }
        }
        rep.crc_ok = zip_hashes.len() == zip_metas.len();
    }

    // ---- Hash in-scope directory files ----
    let mut dir_hashes: HashMap<String, (u64, [u8; 32])> = HashMap::new();
    for rel in &common_sorted {
        if !scope.contains(rel) {
            continue;
        }
        if cancelled(cancel) {
            return rep.insufficient(
                InsufficientKind::Cancelled,
                "cancelled during directory hashing",
            );
        }
        let (full_path, meta_size) = &dir_files[rel];
        let file = match File::open(full_path) {
            Ok(f) => f,
            Err(_) => {
                return rep.insufficient(
                    InsufficientKind::Unreadable,
                    "directory file cannot be opened",
                );
            }
        };
        // Re-check the opened entry itself is not a reparse point.
        match file.metadata() {
            Ok(m) if is_reparse_point(&m) => {
                return rep.insufficient(
                    InsufficientKind::ReparsePoint,
                    "directory file is a reparse point",
                );
            }
            Ok(_) => {}
            Err(_) => {
                return rep.insufficient(
                    InsufficientKind::Unreadable,
                    "directory file metadata unreadable",
                );
            }
        }
        match hash_stream(file, opts.max_file_bytes, cancel) {
            Ok((sum, size, _crc)) => {
                if size != *meta_size {
                    // File changed size (or is sparse/weird) between listing
                    // and hashing: the comparison basis is unstable.
                    return rep.insufficient(
                        InsufficientKind::Unreadable,
                        "directory file size changed during check",
                    );
                }
                rep.total_bytes_compared += size;
                dir_hashes.insert(rel.clone(), (size, sum));
            }
            Err(()) => {
                if cancelled(cancel) {
                    return rep.insufficient(
                        InsufficientKind::Cancelled,
                        "cancelled during directory hashing",
                    );
                }
                return rep.insufficient(
                    InsufficientKind::Unreadable,
                    "directory file read failed or over limit",
                );
            }
        }
    }

    // ---- Compare hashed common files ----
    let mut changed: Vec<String> = Vec::new();
    let mut matched_paths: Vec<String> = Vec::new();
    let mut matched = 0usize;
    for rel in &common_sorted {
        if !scope.contains(rel) {
            continue;
        }
        match (zip_hashes.get(rel), dir_hashes.get(rel)) {
            (Some((zs, zh)), Some((ds, dh))) => {
                if zs == ds && zh == dh {
                    matched += 1;
                    matched_paths.push(rel.clone());
                } else {
                    changed.push(rel.clone());
                }
            }
            _ => {
                return rep
                    .insufficient(InsufficientKind::Unreadable, "internal scope/hash mismatch");
            }
        }
    }
    rep.compared = matched + changed.len();
    rep.matched = matched;
    rep.changed = changed.len();

    rep.paths_truncated = missing.len() > cap
        || extra.len() > cap
        || changed.len() > cap
        || zip_metas.len().saturating_add(extra.len()) > cap;
    // Build bounded per-file rows ordered by path before consuming the paths.
    // Differences are emitted before matched rows so the cap cannot hide a
    // changed/missing/extra path behind lexicographically earlier matches.
    if cap > 0 {
        let missing_set: HashSet<&str> = missing.iter().map(String::as_str).collect();
        let changed_set: HashSet<&str> = changed.iter().map(String::as_str).collect();
        let matched_set: HashSet<&str> = matched_paths.iter().map(String::as_str).collect();
        let mut rows: Vec<ArchiveRow> = Vec::new();
        for meta in &zip_metas {
            if rows.len() >= cap {
                break;
            }
            let rel = meta.rel.as_str();
            let state = if missing_set.contains(rel) {
                ArchiveRowState::Missing
            } else if changed_set.contains(rel) {
                ArchiveRowState::Changed
            } else {
                continue;
            };
            rows.push(ArchiveRow {
                path: meta.rel.clone(),
                state,
                zip_size: Some(meta.declared_size),
                dir_size: dir_files.get(rel).map(|(_, size)| *size),
            });
        }
        for rel in &extra {
            if rows.len() >= cap {
                break;
            }
            rows.push(ArchiveRow {
                path: rel.clone(),
                state: ArchiveRowState::Extra,
                zip_size: None,
                dir_size: dir_files.get(rel).map(|(_, size)| *size),
            });
        }
        for meta in &zip_metas {
            if rows.len() >= cap {
                break;
            }
            if matched_set.contains(meta.rel.as_str()) {
                rows.push(ArchiveRow {
                    path: meta.rel.clone(),
                    state: ArchiveRowState::Matched,
                    zip_size: Some(meta.declared_size),
                    dir_size: dir_files.get(meta.rel.as_str()).map(|(_, size)| *size),
                });
            }
        }
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        rep.rows = rows;
    }
    rep.missing_paths = missing.iter().take(cap).cloned().collect();
    rep.extra_paths = extra.iter().take(cap).cloned().collect();
    rep.changed_paths = changed.iter().take(cap).cloned().collect();

    // ---- Verdict ----
    if rep.zip_files == 0 && rep.dir_files == 0 {
        return rep.insufficient(InsufficientKind::Empty, "no files on either side");
    }
    if rep.missing > 0 || rep.extra > 0 || rep.changed > 0 {
        rep.verdict = VerdictKind::Mismatch;
        rep.insufficient_kind = None;
        rep.reason = None;
        return rep;
    }
    if rep.fully_compared && rep.crc_ok {
        rep.verdict = VerdictKind::IdenticalContent;
        return rep;
    }
    if !rep.fully_compared {
        // Listing equal + sampled hashes equal: explicitly NOT identical.
        rep.verdict = VerdictKind::SampledNoDifference;
        return rep;
    }
    // Full coverage attempted but CRC not fully verified: uncertain.
    rep.insufficient(InsufficientKind::Unreadable, "zip CRC not fully verified")
}

#[cfg(test)]
mod tests {
    use super::{ArchiveRowState, CheckOptions, VerdictKind, check_archive_vs_dir};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempPair {
        root: PathBuf,
        dir: PathBuf,
        zip: PathBuf,
    }
    impl Drop for TempPair {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn temp_pair(label: &str) -> TempPair {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "dashao-huo-archive-check-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("Pair")).expect("fixture directory");
        TempPair {
            zip: root.join("Pair.zip"),
            dir: root.join("Pair"),
            root,
        }
    }

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn stored_zip(entries: &[(String, Vec<u8>)], corrupt: Option<(&str, usize)>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central: Vec<(String, u32, u32, u32)> = Vec::new();
        for (name, data) in entries {
            let mut crc = crc32fast::Hasher::new();
            crc.update(data);
            let crc = crc.finalize();
            let offset = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            push_u16(&mut out, 20);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u32(&mut out, crc);
            push_u32(&mut out, data.len() as u32);
            push_u32(&mut out, data.len() as u32);
            push_u16(&mut out, name.len() as u16);
            push_u16(&mut out, 0);
            out.extend_from_slice(name.as_bytes());
            let mut payload = data.clone();
            if let Some((corrupt_name, index)) = corrupt
                && corrupt_name == name.as_str()
                && index < payload.len()
            {
                payload[index] ^= 0x01;
            }
            out.extend_from_slice(&payload);
            central.push((name.clone(), crc, data.len() as u32, offset));
        }
        let cd_offset = out.len() as u32;
        for (name, crc, size, offset) in &central {
            out.extend_from_slice(b"PK\x01\x02");
            push_u16(&mut out, 20);
            push_u16(&mut out, 20);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u32(&mut out, *crc);
            push_u32(&mut out, *size);
            push_u32(&mut out, *size);
            push_u16(&mut out, name.len() as u16);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
            push_u32(&mut out, 0);
            push_u32(&mut out, *offset);
            out.extend_from_slice(name.as_bytes());
        }
        let cd_size = out.len() as u32 - cd_offset;
        out.extend_from_slice(b"PK\x05\x06");
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, entries.len() as u16);
        push_u16(&mut out, entries.len() as u16);
        push_u32(&mut out, cd_size);
        push_u32(&mut out, cd_offset);
        push_u16(&mut out, 0);
        out
    }

    #[test]
    fn capped_rows_keep_changed_path_visible_before_matched_files() {
        let pair = temp_pair("changed-cap");
        let mut entries = Vec::new();
        for i in 0..20 {
            let name = format!("f{i:02}.txt");
            let zip_data = format!("zip-{i:02}").into_bytes();
            let dir_data = if i == 19 {
                format!("dir-{i:02}").into_bytes()
            } else {
                zip_data.clone()
            };
            fs::write(pair.dir.join(&name), dir_data).unwrap();
            entries.push((name, zip_data));
        }
        fs::write(&pair.zip, stored_zip(&entries, None)).unwrap();
        let opts = CheckOptions {
            max_reported_paths: 12,
            ..CheckOptions::default()
        };
        let report = check_archive_vs_dir(&pair.zip, &pair.dir, &opts, &AtomicBool::new(false));
        assert_eq!(report.verdict, VerdictKind::Mismatch);
        assert_eq!(report.changed, 1);
        assert_eq!(report.matched, 19);
        assert_eq!(report.compared, 20);
        assert_eq!(report.changed_paths, vec!["f19.txt".to_string()]);
        assert!(report.paths_truncated);
        assert!(!report.delete_recommendation);
        assert!(report.rows.len() <= 12);
        assert!(
            report
                .rows
                .iter()
                .any(|row| { row.path == "f19.txt" && row.state == ArchiveRowState::Changed })
        );
    }

    #[test]
    fn capped_rows_keep_extra_path_visible_when_all_zip_files_match() {
        let pair = temp_pair("extra-cap");
        let mut entries = Vec::new();
        for i in 0..12 {
            let name = format!("f{i:02}.txt");
            let payload = format!("same-{i:02}").into_bytes();
            fs::write(pair.dir.join(&name), &payload).unwrap();
            entries.push((name, payload));
        }
        fs::write(pair.dir.join("z_extra.txt"), b"extra").unwrap();
        fs::write(&pair.zip, stored_zip(&entries, None)).unwrap();
        let opts = CheckOptions {
            max_reported_paths: 12,
            ..CheckOptions::default()
        };
        let report = check_archive_vs_dir(&pair.zip, &pair.dir, &opts, &AtomicBool::new(false));
        assert_eq!(report.verdict, VerdictKind::Mismatch);
        assert_eq!(report.extra, 1);
        assert_eq!(report.extra_paths, vec!["z_extra.txt".to_string()]);
        assert!(report.paths_truncated);
        assert!(!report.delete_recommendation);
        assert!(report.rows.len() <= 12);
        assert!(
            report
                .rows
                .iter()
                .any(|row| { row.path == "z_extra.txt" && row.state == ArchiveRowState::Extra })
        );
    }

    #[test]
    fn early_crc_failure_keeps_listing_missing_and_extra_evidence() {
        let pair = temp_pair("bad-crc");
        fs::write(pair.dir.join("a.txt"), b"AAAA-0000").unwrap();
        fs::write(pair.dir.join("b.txt"), b"BBBB-0000").unwrap();
        let entries = vec![
            ("a.txt".to_string(), b"AAAA-0000".to_vec()),
            ("sub/c.txt".to_string(), b"CCCC-0000".to_vec()),
        ];
        fs::write(&pair.zip, stored_zip(&entries, Some(("a.txt", 0)))).unwrap();
        let report = check_archive_vs_dir(
            &pair.zip,
            &pair.dir,
            &CheckOptions::default(),
            &AtomicBool::new(false),
        );
        assert_eq!(report.verdict, VerdictKind::InsufficientEvidence);
        assert_eq!(report.missing, 1);
        assert_eq!(report.extra, 1);
        assert_eq!(report.missing_paths, vec!["sub/c.txt".to_string()]);
        assert_eq!(report.extra_paths, vec!["b.txt".to_string()]);
        assert!(!report.delete_recommendation);
        assert!(
            report
                .rows
                .iter()
                .any(|row| { row.path == "sub/c.txt" && row.state == ArchiveRowState::Missing })
        );
        assert!(
            report
                .rows
                .iter()
                .any(|row| { row.path == "b.txt" && row.state == ArchiveRowState::Extra })
        );
    }

    #[test]
    fn sample_limit_never_claims_identical_and_stays_not_fully_compared() {
        let pair = temp_pair("sampled");
        let mut entries = Vec::new();
        for i in 0..3 {
            let name = format!("s{i}.txt");
            let payload = format!("same-{i}").into_bytes();
            fs::write(pair.dir.join(&name), &payload).unwrap();
            entries.push((name, payload));
        }
        fs::write(&pair.zip, stored_zip(&entries, None)).unwrap();
        let opts = CheckOptions {
            sample_limit: Some(1),
            ..CheckOptions::default()
        };
        let report = check_archive_vs_dir(&pair.zip, &pair.dir, &opts, &AtomicBool::new(false));
        assert_eq!(report.verdict, VerdictKind::SampledNoDifference);
        assert_ne!(report.verdict, VerdictKind::IdenticalContent);
        assert!(!report.fully_compared);
        assert_eq!(report.compared, 1);
        assert_eq!(report.matched, 1);
        assert!(!report.delete_recommendation);
    }

    #[test]
    fn early_crc_truncation_counts_listing_rows_beyond_cap() {
        let pair = temp_pair("bad-crc-cap");
        fs::write(pair.dir.join("a.txt"), b"AAAA-0000").unwrap();
        fs::write(pair.dir.join("b.txt"), b"BBBB-0000").unwrap();
        let entries = vec![
            ("a.txt".to_string(), b"AAAA-0000".to_vec()),
            ("sub/c.txt".to_string(), b"CCCC-0000".to_vec()),
            ("sub/d.txt".to_string(), b"DDDD-0000".to_vec()),
        ];
        fs::write(&pair.zip, stored_zip(&entries, Some(("a.txt", 0)))).unwrap();
        let opts = CheckOptions {
            max_reported_paths: 2,
            ..CheckOptions::default()
        };
        let report = check_archive_vs_dir(&pair.zip, &pair.dir, &opts, &AtomicBool::new(false));
        assert_eq!(report.verdict, VerdictKind::InsufficientEvidence);
        assert_eq!(report.missing, 2);
        assert_eq!(report.extra, 1);
        assert_eq!(
            report.missing_paths,
            vec!["sub/c.txt".to_string(), "sub/d.txt".to_string()]
        );
        assert_eq!(report.extra_paths, vec!["b.txt".to_string()]);
        assert!(report.paths_truncated);
        assert_eq!(report.rows.len(), 2);
        assert!(!report.delete_recommendation);
    }
}
