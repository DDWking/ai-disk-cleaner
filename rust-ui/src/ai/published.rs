//! Bounded on-disk index of *published* analysis decisions, separate from
//! the response cache. Responses are written to the cache as soon as a
//! batch arrives so pause/continue can reuse them, but only a natural
//! finish that settles as `Published` writes here. Restart recovery reads
//! this ledger exclusively: paused, cancelled or partial responses can
//! never revive as an earlier publication, while cancelling a re-run
//! leaves the last complete publication intact. Only hashed keys, scope
//! and path identifiers plus the already-sanitized decision text are
//! stored; no configuration, endpoint or key is written.
use super::{
    Decision, ObjectStamp, Scope, cache,
    evidence::{self, Privacy},
    stale_decision,
};
use crate::{ai_config::Config, keep::KeepList, model::Entry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const VERSION: u64 = 1;
const TTL: u64 = 30 * 86_400;
const MAX_ROWS: usize = 16_384;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn file() -> Option<PathBuf> {
    Some(cache::directory()?.join("rust-published-v1.json"))
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn valid_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let clean = text.strip_prefix(r"\\?\").unwrap_or(&text);
    clean.trim_end_matches('\\').to_ascii_lowercase()
}

fn path_hash(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path_key(path).as_bytes()))
}

fn scope_covers(scope_hash: &str, page_root: &Path) -> bool {
    page_root
        .ancestors()
        .any(|ancestor| path_hash(ancestor) == scope_hash)
}

#[derive(Clone)]
struct Record {
    key: String,
    deep: Option<String>,
    scope: String,
    path: String,
    ts: u64,
    decision: Decision,
    /// Optional local metadata snapshot from the publication. Legacy rows
    /// have none and keep the historical fingerprint/path validation.
    stamp: Option<ObjectStamp>,
}

#[derive(Default)]
pub(super) struct Published {
    rows: BTreeMap<String, Record>,
}

impl Published {
    pub(super) fn open(path: Option<&Path>, privacy: &Privacy, now: u64) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        let Some(meta) = fs::symlink_metadata(path).ok() else {
            return Self::default();
        };
        if !meta.is_file() || crate::scan::is_link(&meta) || meta.len() > MAX_BYTES {
            return Self::default();
        }
        let Ok(input) = fs::File::open(path).map(|f| f.take(MAX_BYTES + 1)) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_reader::<_, Value>(input) else {
            return Self::default();
        };
        if value["version"].as_u64() != Some(VERSION) {
            return Self::default();
        }
        let Some(records) = value["records"].as_array() else {
            return Self::default();
        };
        let mut rows = BTreeMap::new();
        for row in records {
            let Some(key) = row["key"].as_str().filter(|k| valid_hash(k)) else {
                continue;
            };
            let Some(scope) = row["scope"].as_str().filter(|s| valid_hash(s)) else {
                continue;
            };
            let Some(item_path) = row["path"].as_str().filter(|s| valid_hash(s)) else {
                continue;
            };
            let Some(ts) = row["ts"].as_u64() else {
                continue;
            };
            if !now.checked_sub(ts).is_some_and(|age| age < TTL) {
                continue;
            }
            let deep = match row.get("deep") {
                None | Some(Value::Null) => None,
                Some(value) => match value.as_str().filter(|d| valid_hash(d)) {
                    Some(text) => Some(text.to_owned()),
                    None => continue,
                },
            };
            let Some(decision) = Decision::read(&row["decision"], privacy) else {
                continue;
            };
            let stamp = match row.get("stamp") {
                None | Some(Value::Null) => None,
                Some(value) => match ObjectStamp::from_json(value) {
                    Some(stamp) => Some(stamp),
                    None => continue,
                },
            };
            rows.insert(
                key.to_owned(),
                Record {
                    key: key.to_owned(),
                    deep,
                    scope: scope.to_owned(),
                    path: item_path.to_owned(),
                    ts,
                    decision,
                    stamp,
                },
            );
        }
        Self { rows }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Cheap pre-check before rebuilding a missing folder index in the
    /// background: only if a fresh published record could possibly cover
    /// one of this page's rows.
    pub(super) fn has_candidates(&self, root: &Path, items: &[Entry]) -> bool {
        let wanted: HashSet<String> = items
            .iter()
            .filter(|item| item.complete)
            .map(|item| path_hash(&item.path))
            .collect();
        if wanted.is_empty() {
            return false;
        }
        let root_hash = path_hash(root);
        self.rows.values().any(|record| {
            record.decision.is_complete()
                && wanted.contains(&record.path)
                && record.scope == root_hash
        })
    }

    pub(super) fn restore(
        &self,
        config: &Config,
        items: &[Entry],
        keep: &KeepList,
        stop: &AtomicBool,
        scope: &Scope,
        privacy: &Privacy,
    ) -> HashMap<PathBuf, Decision> {
        let mut hits = HashMap::new();
        if stop.load(Ordering::Acquire) || items.is_empty() || !scope.root.is_absolute() {
            return hits;
        }
        for item in items {
            if stop.load(Ordering::Acquire) {
                return HashMap::new();
            }
            let Some(card) =
                evidence::indexed_sample_display(scope, item, keep, privacy, stop, false)
            else {
                continue;
            };
            let key = cache::fingerprint(config, item, &card);
            let Some(record) = self.rows.get(&key) else {
                continue;
            };
            if !record.decision.is_complete()
                || record.path != path_hash(&item.path)
                || !scope_covers(&record.scope, &scope.root)
            {
                continue;
            }
            if let Some(expected) = &record.deep {
                let Some(deep_card) =
                    evidence::indexed_sample(scope, item, keep, privacy, stop, true)
                else {
                    continue;
                };
                let matches = cache::fingerprint(config, item, &deep_card) == expected.as_str()
                    || evidence::legacy_card(scope, item, privacy, &deep_card).is_some_and(
                        |legacy| cache::fingerprint(config, item, &legacy) == expected.as_str(),
                    );
                if !matches {
                    continue;
                }
            }
            if stale_decision(item, &record.decision) {
                continue;
            }
            if let Some(saved) = &record.stamp
                && !saved.matches_live(item)
            {
                continue;
            }
            hits.insert(item.path.clone(), record.decision.clone());
        }
        hits
    }

    fn save(&self, path: &Path) {
        let mut order: Vec<&Record> = self.rows.values().collect();
        order.sort_unstable_by_key(|record| std::cmp::Reverse(record.ts));
        let mut kept = Vec::new();
        let mut size = 32u64;
        for record in order.into_iter().take(MAX_ROWS) {
            let mut row = json!({
                "key": record.key,
                "scope": record.scope,
                "path": record.path,
                "ts": record.ts,
                "decision": record.decision.record(),
            });
            if let Some(deep) = &record.deep {
                row["deep"] = json!(deep);
            }
            if let Some(stamp) = &record.stamp {
                row["stamp"] = stamp.to_json();
            }
            let Ok(encoded) = serde_json::to_vec(&row) else {
                continue;
            };
            let add = encoded.len() as u64 + 1;
            if size.saturating_add(add) > MAX_BYTES {
                break;
            }
            size += add;
            kept.push(row);
        }
        let body = json!({"version": VERSION, "records": kept});
        let Ok(bytes) = serde_json::to_vec(&body) else {
            return;
        };
        if bytes.len() as u64 > MAX_BYTES {
            return;
        }
        let Some(dir) = path.parent() else {
            return;
        };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let Ok(mut out) = fs::File::create_new(&tmp) else {
            return;
        };
        let ok = out.write_all(&bytes).is_ok();
        drop(out);
        if !ok || fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Record one natural publication. Complete decisions present in
/// `updates` replace earlier records for the same key; every path in
/// `updates` or `pending` drops stale earlier records first, so a newer
/// publication that leaves an object unfinished never revives the old
/// complete result.
#[cfg(test)]
pub(super) fn record_at(
    path: Option<&Path>,
    root: &Path,
    updates: &HashMap<PathBuf, Decision>,
    pending: &HashSet<PathBuf>,
    keys: &HashMap<PathBuf, (String, Option<String>)>,
    now: u64,
) {
    record_at_stamped(path, root, updates, pending, keys, None, now);
}

pub(super) fn record_at_stamped(
    path: Option<&Path>,
    root: &Path,
    updates: &HashMap<PathBuf, Decision>,
    pending: &HashSet<PathBuf>,
    keys: &HashMap<PathBuf, (String, Option<String>)>,
    stamps: Option<&HashMap<PathBuf, ObjectStamp>>,
    now: u64,
) {
    let Some(path) = path else {
        return;
    };
    let privacy = Privacy::new("");
    let mut ledger = Published::open(Some(path), &privacy, now);
    let mut touched: HashSet<String> = pending.iter().map(|path| path_hash(path)).collect();
    for path in updates.keys() {
        touched.insert(path_hash(path));
    }
    ledger
        .rows
        .retain(|_, record| !touched.contains(&record.path));
    let scope = path_hash(root);
    for (path, decision) in updates {
        if !decision.is_complete() {
            continue;
        }
        let Some((key, deep)) = keys.get(path) else {
            continue;
        };
        if !valid_hash(key) || deep.as_deref().is_some_and(|deep| !valid_hash(deep)) {
            continue;
        }
        ledger.rows.insert(
            key.clone(),
            Record {
                key: key.clone(),
                deep: deep.clone(),
                scope: scope.clone(),
                path: path_hash(path),
                ts: now,
                decision: decision.clone(),
                stamp: stamps.and_then(|map| map.get(path)).cloned(),
            },
        );
    }
    ledger.save(path);
}

pub(super) fn record_stamped(
    root: &Path,
    updates: &HashMap<PathBuf, Decision>,
    pending: &HashSet<PathBuf>,
    keys: &HashMap<PathBuf, (String, Option<String>)>,
    stamps: Option<&HashMap<PathBuf, ObjectStamp>>,
) {
    if let Some(path) = file() {
        record_at_stamped(
            Some(&path),
            root,
            updates,
            pending,
            keys,
            stamps,
            now_secs(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Advice, Kind};

    fn complete(purpose: &str) -> Decision {
        Decision {
            purpose: purpose.into(),
            kind: Some(Kind::Cache),
            advice: Some(Advice::Clean),
            reason: "可重新生成的缓存".into(),
            impact: "删除后可自动重建".into(),
            ..Default::default()
        }
    }

    #[test]
    fn published_records_are_bounded_scoped_and_drop_unpublished_pending() {
        let dir = std::env::temp_dir().join(format!("published-unit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("published.json");
        let root = PathBuf::from(r"Q:\Work");
        let item = root.join("Cache");
        let key = "1".repeat(64);
        let deep = "2".repeat(64);
        let mut updates = HashMap::from([(item.clone(), complete("浏览器缓存"))]);
        let mut pending = HashSet::new();
        let mut keys = HashMap::from([(item.clone(), (key.clone(), Some(deep.clone())))]);
        record_at(Some(&path), &root, &updates, &pending, &keys, 100);
        let privacy = Privacy::new("");
        let loaded = Published::open(Some(&path), &privacy, 101);
        assert_eq!(loaded.rows.len(), 1);
        let record = &loaded.rows[&key];
        assert_eq!(record.scope, path_hash(&root));
        assert_eq!(record.path, path_hash(&item));
        assert_eq!(record.deep.as_deref(), Some(deep.as_str()));
        // A newer publication leaving the item pending removes the stale
        // complete entry instead of reviving it later.
        updates.clear();
        pending.insert(item.clone());
        keys.clear();
        record_at(Some(&path), &root, &updates, &pending, &keys, 101);
        assert!(Published::open(Some(&path), &privacy, 102).is_empty());
        // Expired records are dropped on open.
        record_at(Some(&path), &root, &updates, &pending, &keys, 102);
        let _ = fs::remove_dir_all(&dir);
    }
}
