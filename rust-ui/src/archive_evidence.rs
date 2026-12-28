//! Narrow wiring from the ZIP-vs-directory kernel
//! (`crate::archive_content_check`) to the AI evidence card.
//!
//! Contract (enforced here, not by the model):
//! - Paths are derived locally by product code from an already-authorized
//!   analysis candidate (a directory `Entry` inside the current AI scope).
//!   Nothing in this module accepts a path from model output, and the only
//!   pair discovered automatically is the explicit same-parent / same-stem
//!   basis already used by the name-level hints: directory `Pair` next to
//!   file `Pair.zip`.
//! - Only counts and status reach the evidence card (`archive_pair`
//!   object). No file contents, no member paths, no local paths: the
//!   caller-visible JSON never contains `*_paths` lists (kernel report
//!   paths are capped at 0 in `wiring_options` and never copied here).
//! - The comparison never yields a cleanup decision:
//!   `delete_recommendation` is always `false`, and no verdict here may
//!   be turned into a checked/cleaned state by callers. At most the model
//!   may describe the evidence strength; humans still confirm which copy
//!   to keep.
//! - Verdicts stay distinct: `identical_content` (full, CRC-verified),
//!   `mismatch` (definite difference), `sampled_no_difference` (sample
//!   only, never upgraded), `insufficient_evidence` (unreadable /
//!   unsupported / over-limit / cancelled, with `insufficient_kind`).
//!
//! Callers must invoke this only from the background AI-analysis path
//! (after the user enabled AI analysis), never from rendering, regular
//! scanning, or unconditional card construction for every row. The
//! same-stem lookup is one `stat`; hashing runs only when such a pair
//! actually exists and is bounded by `wiring_options` + the stop flag.

use crate::archive_content_check::{CheckOptions, VerdictKind, check_archive_vs_dir};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Conservative bounds for on-demand background use inside AI card
/// building. Anything beyond these degrades to `insufficient_evidence`
/// in the kernel rather than reading unbounded data.
pub fn wiring_options() -> CheckOptions {
    CheckOptions {
        max_entries: 20_000,
        max_dir_files: 20_000,
        max_zip_uncompressed_bytes: 1024 * 1024 * 1024,
        max_dir_bytes: 1024 * 1024 * 1024,
        max_file_bytes: 512 * 1024 * 1024,
        sample_limit: None,
        // Path lists are never evidence-card material; suppress at source.
        max_reported_paths: 0,
    }
}

/// The same-stem `.zip` sibling of `dir`, if it exists as a plain file.
///
/// This mirrors the existing name-level hint basis (same parent, same
/// stem) and nothing more: no parent-directory listing, no recursive
/// search, and no path supplied by any model. Returns `None` when the
/// sibling is absent, is not a regular file, or is a symlink/reparse
/// point (the kernel re-checks the latter before reading).
pub fn same_stem_zip_for_dir(dir: &Path) -> Option<PathBuf> {
    let name = dir.file_name()?.to_str()?;
    if name.is_empty() {
        return None;
    }
    let candidate = dir.parent()?.join(format!("{name}.zip"));
    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    Some(candidate)
}

/// Run the kernel for one locally-derived pair and reduce the report to
/// the sanitized `archive_pair` object: status + counts only.
pub fn evidence_for_pair(
    zip_path: &Path,
    dir_root: &Path,
    opts: &CheckOptions,
    stop: &AtomicBool,
) -> Value {
    let report = check_archive_vs_dir(zip_path, dir_root, opts, stop);
    let mut pair = json!({
        "comparison": report.verdict.as_str(),
        "zip_files": report.zip_files,
        "dir_files": report.dir_files,
        "matched": report.matched,
        "missing": report.missing,
        "extra": report.extra,
        "changed": report.changed,
        "compared": report.compared,
        "fully_compared": report.fully_compared && report.verdict != VerdictKind::InsufficientEvidence,
        "crc_ok": report.crc_ok,
        "sampled_only": report.verdict == VerdictKind::SampledNoDifference,
        "delete_recommendation": false,
    });
    if let Some(kind) = report.insufficient_kind {
        pair["insufficient_kind"] = kind.as_str().into();
    }
    debug_assert!(!report.delete_recommendation);
    pair
}

/// Attach `archive_pair` evidence to a card about to be sent for AI
/// analysis. Returns whether evidence was attached. The caller supplies
/// `zip_path`/`dir_root` derived locally (see module contract); this
/// function performs no path discovery of its own.
pub fn attach_pair(card: &mut Value, zip_path: &Path, dir_root: &Path, stop: &AtomicBool) -> bool {
    let Some(object) = card.as_object_mut() else {
        return false;
    };
    let pair = evidence_for_pair(zip_path, dir_root, &wiring_options(), stop);
    object.insert("archive_pair".to_owned(), pair);
    true
}
