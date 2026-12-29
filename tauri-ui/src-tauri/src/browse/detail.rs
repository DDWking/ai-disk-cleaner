//! Detail queries take only the containing directory ticket and an opaque row ID.
use super::*;
use crate::evidence::analysis::DetailCard;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Detail {
    scan_id: u64,
    generation: u64,
    snapshot_version: u64,
    entry_id: String,
    name: String,
    pub(super) path: PathBuf,
    is_dir: bool,
    pub(super) is_link: bool,
    ext: Option<String>,
    pub(super) size_bytes: Option<u64>,
    pub(super) mtime: Option<u64>,
    pub(super) child_count: Option<usize>,
    readonly: bool,
    pub(super) stale: bool,
    pub(super) total_bytes: Option<u64>,
    pub(super) card: Option<DetailCard>,
}

fn denominator(buckets: [u64; 5], complete: bool, size: Option<u64>) -> Option<u64> {
    let size = size.filter(|&n| complete && n > 0)?;
    buckets
        .into_iter()
        .try_fold(0u64, u64::checked_add)
        .filter(|&t| size <= t)
}

pub(super) fn read(
    manager: &ScanManager,
    cache: &BrowseCache,
    token: &str,
    id: &str,
    generation: u64,
) -> Result<Detail, BrowseError> {
    let ticket = decode_dir_token(token)?;
    let (slot, parent, key) =
        resolve_listing(manager, ticket.scan_id, Some(generation), Some(&ticket))?;
    let expired = || BrowseError::stale("列表已变化，请刷新当前目录", "retry");
    let index = cache.get_cached(&key).ok_or_else(expired)?;
    let mut matches = index.rows.iter().filter(|row| row.entry_id == id);
    let row = matches.next().ok_or_else(expired)?;
    if matches.next().is_some()
        || !is_safe_segment(&row.name)
        || row.name.contains(char::REPLACEMENT_CHARACTER)
    {
        return Err(BrowseError::invalid_argument("无法唯一确认该条目"));
    }
    // File writes need not change the parent directory timestamp. Discard just this
    // revision so a refresh cannot reuse stale rows or evict a newer listing.
    let invalidate = || {
        cache
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .retain(|e| !Arc::ptr_eq(&e.index, &index));
    };
    let path = parent.path.join(&row.name);
    let meta = fs::symlink_metadata(&path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            invalidate();
            expired()
        } else {
            map_fs_error(&err)
        }
    })?;
    let is_link = bridge::link(&meta);
    if is_link != row.is_link || meta.is_dir() != row.is_dir {
        invalidate();
        return Err(expired());
    }
    let modified = meta.modified().ok();
    let mtime = system_time_to_ms(modified);
    let mut size_bytes = if is_link {
        None
    } else if row.is_dir {
        row.size_bytes
    } else {
        Some(meta.len())
    };
    let stale = mtime != row.mtime_ms || size_bytes != row.size_bytes;
    if stale {
        invalidate();
        if row.is_dir {
            size_bytes = None;
        }
    }
    let scan = &slot.snapshot;
    let mut card = None;
    let mut child_count = None;
    if row.is_dir && !is_link && !stale {
        if let Some(identity) = stamp(&path) {
            if identity.volume != slot.root_identity.volume {
                return Err(BrowseError::volume_changed("目录所在卷已变化，请重新扫描"));
            }
            if let Some(time) = modified {
                let relative = path.strip_prefix(&slot.root_path).map_err(|_| expired())?;
                card = scan
                    .detail_cards
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .find(slot.scan_id, generation, relative, identity, time);
            }
            // Only a complete, still-current listing provides a direct child count.
            let mut child = key.clone();
            child.rel_segments.push(row.name.clone());
            child.dir_stamp = Some(identity);
            child_count = cache
                .get_cached(&child)
                .filter(|idx| {
                    idx.unreadable_entries == 0 && mtime.is_some() && idx.dir_mtime_ms == mtime
                })
                .map(|idx| idx.rows.len());
        }
    }
    let total_bytes = denominator(
        scan.bucket_totals,
        !stale
            && !is_link
            && !scan.incomplete
            && !scan.truncated
            && scan.skipped == 0
            && scan.ready()
            && index.unreadable_entries == 0
            && index.dir_mtime_ms == parent.dir_mtime_ms
            && mtime.is_some(),
        size_bytes,
    );
    if stamp(&slot.root_path) != Some(slot.root_identity) {
        return Err(BrowseError::volume_changed("磁盘卷已变化，请重新扫描"));
    }
    if manager
        .browse_slot_readonly(slot.scan_id)
        .is_none_or(|now| !Arc::ptr_eq(&now.snapshot, scan))
    {
        return Err(BrowseError::stale("扫描结果已更新", "rescan"));
    }
    Ok(Detail {
        scan_id: slot.scan_id,
        generation,
        snapshot_version: slot.snapshot_version,
        entry_id: row.entry_id.clone(),
        name: row.name.clone(),
        path,
        is_dir: row.is_dir,
        is_link,
        ext: row.ext.clone(),
        size_bytes,
        mtime,
        child_count,
        readonly: meta.permissions().readonly(),
        stale,
        total_bytes,
        card,
    })
}

#[tauri::command]
pub(crate) async fn browse_detail(
    manager: State<'_, ScanManager>,
    cache: State<'_, BrowseCache>,
    dir_token: String,
    entry_id: String,
    generation: u64,
) -> Result<Detail, BrowseError> {
    let manager = manager.inner().clone();
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        read(&manager, &cache, &dir_token, &entry_id, generation)
    })
    .await
    .map_err(|_| BrowseError::io_error("无法核对条目，请重试"))?
}

#[test]
fn detail_share_requires_a_complete_bounded_nonzero_total() {
    let buckets = [10, 20, 30, 40, 100];
    assert_eq!(denominator(buckets, true, Some(25)), Some(200));
    assert_eq!(denominator(buckets, false, Some(25)), None);
    for size in [None, Some(0), Some(201)] {
        assert_eq!(denominator(buckets, true, size), None);
    }
    assert_eq!(denominator([u64::MAX; 5], true, Some(1)), None);
}
