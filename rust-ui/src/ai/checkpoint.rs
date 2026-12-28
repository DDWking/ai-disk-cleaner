//! Per-drive, per-account recognition checkpoint. It stores only local
//! metadata/paths for resuming a user-initiated run; it is never sent to the
//! provider and never changes the hashed decision cache.
use super::*;
use crate::ai_config::DriveUsage;
use crate::model::{Advice, Entry, Kind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const VERSION: u64 = 1;
const MAX_CANDIDATES: usize = 20_000;
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunMode {
    #[default]
    New,
    Continue,
    RetryFailed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckpointInfo {
    pub total: usize,
    pub identified: usize,
    pub cached: usize,
    pub failed: usize,
    pub paid_failed: usize,
    pub not_started: usize,
    /// Identified but incomplete (purpose-only answers): counted in
    /// `identified` yet still pending/retryable, which is why the scope
    /// pending total can exceed failed + not_started.
    pub incomplete: usize,
    pub refined_identified: usize,
    pub refined_failed: usize,
    pub last_error: Option<String>,
}

impl CheckpointInfo {
    /// Scope-wide unfinished candidates: failed + not started +
    /// identified-but-incomplete. This is the denominator the AI panel
    /// reconciles against the per-page pending count.
    pub fn pending(&self) -> usize {
        self.failed + self.not_started + self.incomplete
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum State {
    NotStarted,
    Identified { cached: bool, complete: bool },
    Failed { reason: String, paid: bool },
}

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub entry: Entry,
    pub state: State,
    pub refined: bool,
}

#[derive(Debug)]
pub(super) struct Checkpoint {
    pub path: Option<PathBuf>,
    pub root: PathBuf,
    pub scope: String,
    pub candidates: BTreeMap<String, Candidate>,
    /// Local metadata snapshots keyed like candidates. New checkpoints store
    /// type/size/exact time plus (for files) local handle identity; legacy
    /// checkpoints have no snapshot and files are treated conservatively.
    pub stamps: BTreeMap<String, ObjectStamp>,
    pub updated: u64,
    pub last_error: Option<String>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub(super) fn scope_hash(config: &Config) -> String {
    let mut hash = Sha256::new();
    for text in [
        config.provider.as_str(),
        config.protocol.key(),
        config.endpoint.as_str(),
        config.model.as_str(),
    ] {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn path_root_tag(root: &Path) -> String {
    // Only a whole-drive root keeps the historic per-disk filename, so
    // existing drive checkpoints stay loadable. A folder scope on the
    // same disk hashes its full path instead: folder and drive runs
    // must never share (and overwrite) one checkpoint file.
    if root.parent().is_none()
        && let Some(disk) = DriveUsage::disk(root)
    {
        return char::from(disk).to_string();
    }
    let mut hash = Sha256::new();
    hash.update(key(root).as_bytes());
    format!("{:x}", hash.finalize())[..8].to_owned()
}

pub(super) fn file_for(root: &Path, config: &Config) -> Option<PathBuf> {
    let dir = cache::directory()?;
    let scope = scope_hash(config);
    Some(dir.join(format!(
        "rust-ai-checkpoint-{}-{}.json",
        path_root_tag(root),
        &scope[..8]
    )))
}

fn kind_tag(kind: Kind) -> &'static str {
    match kind {
        Kind::Games => "games",
        Kind::Media => "media",
        Kind::Installers => "installers",
        Kind::Dev => "dev",
        Kind::Docs => "docs",
        Kind::Apps => "apps",
        Kind::Cache => "cache",
        Kind::Other => "other",
    }
}
fn kind_from(tag: &str) -> Kind {
    match tag {
        "games" => Kind::Games,
        "media" => Kind::Media,
        "installers" => Kind::Installers,
        "dev" => Kind::Dev,
        "docs" => Kind::Docs,
        "apps" => Kind::Apps,
        "cache" => Kind::Cache,
        _ => Kind::Other,
    }
}
fn advice_tag(advice: Advice) -> &'static str {
    match advice {
        Advice::Clean => "clean",
        Advice::Suggested => "suggested",
        Advice::Review => "review",
        Advice::Protected => "protected",
    }
}
fn advice_from(tag: &str) -> Advice {
    match tag {
        "clean" => Advice::Clean,
        "suggested" => Advice::Suggested,
        "protected" => Advice::Protected,
        _ => Advice::Review,
    }
}

fn encode_entry(entry: &Entry) -> Value {
    let modified = entry
        .modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64);
    json!({
        "path": entry.path.to_string_lossy(),
        "name": entry.name,
        "is_dir": entry.is_dir,
        "size": entry.size,
        "complete": entry.complete,
        "modified_ns": modified,
        "kind": kind_tag(entry.kind),
        "advice": advice_tag(entry.advice),
    })
}

fn decode_entry(row: &Value) -> Option<Entry> {
    let path = PathBuf::from(row["path"].as_str()?);
    if !path.is_absolute() || path.file_name().is_none() {
        return None;
    }
    let name = row["name"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let modified = row["modified_ns"]
        .as_u64()
        .map(|ns| UNIX_EPOCH + Duration::new(ns / 1_000_000_000, (ns % 1_000_000_000) as u32));
    Some(Entry {
        path,
        name,
        is_dir: row["is_dir"].as_bool().unwrap_or(true),
        size: row["size"].as_u64().unwrap_or_default(),
        complete: row["complete"].as_bool().unwrap_or(false),
        modified,
        kind: kind_from(row["kind"].as_str().unwrap_or("other")),
        advice: advice_from(row["advice"].as_str().unwrap_or("review")),
    })
}

fn refresh_entry_meta(entry: &mut Entry, stamp: &ObjectStamp) {
    if stamp.is_dir {
        if !entry.is_dir {
            entry.is_dir = true;
            entry.size = 0;
            entry.complete = false;
        }
        // Synthetic/legacy directory rows can lack a timestamp; probe
        // timestamps are only used to refresh rows that already carried one,
        // so cache fingerprints for unmodified directory entries stay stable.
        if entry.modified.is_some() {
            entry.modified = stamp.modified;
        }
    } else {
        entry.is_dir = false;
        entry.size = stamp.size;
        entry.modified = stamp.modified;
        entry.complete = true;
    }
    let (kind, advice, _) = crate::model::analyze(entry);
    entry.kind = kind;
    entry.advice = advice;
}

fn decode_state(row: &Value) -> State {
    match row["state"].as_str().unwrap_or("not_started") {
        // Older checkpoint files predate the completeness flag; their
        // identified rows are treated as complete until a resumed run
        // re-observes them (restore re-emits Identified) and rewrites it.
        "identified" => State::Identified {
            cached: row["cached"].as_bool().unwrap_or(false),
            // "complete" fallback only for files written by the brief
            // key-collision build; current files use decision_complete.
            complete: row["decision_complete"]
                .as_bool()
                .or_else(|| row["complete"].as_bool())
                .unwrap_or(true),
        },
        "failed" => State::Failed {
            reason: row["reason"].as_str().unwrap_or_default().to_owned(),
            paid: row["paid"].as_bool().unwrap_or(false),
        },
        _ => State::NotStarted,
    }
}

impl Checkpoint {
    pub(super) fn new(root: PathBuf, config: &Config) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self {
            path: file_for(&root, config),
            root,
            scope: scope_hash(config),
            candidates: BTreeMap::new(),
            stamps: BTreeMap::new(),
            updated: now,
            last_error: None,
        }
    }

    pub(super) fn load(root: &Path, config: &Config) -> Option<Self> {
        let path = file_for(root, config)?;
        Self::load_at(&path, root, config)
    }

    pub(super) fn load_at(path: &Path, root: &Path, config: &Config) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || crate::scan::is_link(&meta) || meta.len() > MAX_BYTES {
            return None;
        }
        let mut input = fs::File::open(path).ok()?.take(MAX_BYTES + 1);
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes).ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        if value["version"].as_u64()? != VERSION {
            return None;
        }
        let scope = scope_hash(config);
        if value["scope"].as_str()? != scope {
            return None;
        }
        let stored_root = PathBuf::from(value["root"].as_str()?);
        if key(&stored_root) != key(root) {
            return None;
        }
        let mut candidates = BTreeMap::new();
        let mut stamps = BTreeMap::new();
        for row in value["candidates"].as_array()?.iter().take(MAX_CANDIDATES) {
            let Some(entry) = decode_entry(row) else {
                continue;
            };
            let k = key(&entry.path);
            let refined = row["refined"].as_bool().unwrap_or(false);
            let state = decode_state(row);
            if let Some(value) = row.get("stamp")
                && !value.is_null()
            {
                let Some(stamp) = ObjectStamp::from_json(value) else {
                    continue;
                };
                stamps.insert(k.clone(), stamp);
            }
            candidates.insert(
                k,
                Candidate {
                    entry,
                    state,
                    refined,
                },
            );
        }
        Some(Self {
            path: Some(path.to_owned()),
            root: stored_root,
            scope,
            candidates,
            stamps,
            updated: value["updated"].as_u64().unwrap_or_default(),
            last_error: value["last_error"].as_str().map(str::to_owned),
        })
    }

    pub(super) fn prepare_new(
        root: &Path,
        config: &Config,
        items: &[Entry],
        preserve: bool,
    ) -> Self {
        Self::prepare_new_at(file_for(root, config), root, config, items, preserve)
    }

    pub(super) fn prepare_new_at(
        path: Option<PathBuf>,
        root: &Path,
        config: &Config,
        items: &[Entry],
        preserve: bool,
    ) -> Self {
        let mut checkpoint = if preserve {
            path.as_deref()
                .and_then(|path| Self::load_at(path, root, config))
                .unwrap_or_else(|| Self::new(root.to_owned(), config))
        } else {
            Self::new(root.to_owned(), config)
        };
        checkpoint.path = path;
        checkpoint.root = root.to_owned();
        checkpoint.scope = scope_hash(config);
        let old = std::mem::take(&mut checkpoint.candidates);
        let old_stamps = std::mem::take(&mut checkpoint.stamps);
        for item in items {
            let k = key(&item.path);
            let mut entry = item.clone();
            let live = if item.is_dir {
                None
            } else {
                ObjectStamp::probe(&entry.path)
            };
            if let Some(stamp) = &live {
                refresh_entry_meta(&mut entry, stamp);
            } else if !item.is_dir {
                // File metadata could not be read now: keep the candidate
                // retryable and do not bless stale evidence.
                entry.complete = false;
                entry.modified = None;
            }
            let previous = if preserve {
                old.get(&k).and_then(|candidate| {
                    let same = if item.is_dir {
                        candidate.entry.is_dir
                            && entry.is_dir
                            && candidate.entry.size == entry.size
                            && candidate.entry.modified == entry.modified
                    } else if !candidate.entry.is_dir {
                        match (old_stamps.get(&k), live.as_ref()) {
                            (Some(saved), Some(now)) => {
                                saved.agrees(now) && now.still_matches_entry(&entry)
                            }
                            _ => false,
                        }
                    } else {
                        false
                    };
                    same.then(|| (candidate.state.clone(), candidate.refined))
                })
            } else {
                None
            };
            let (state, refined) = previous.unwrap_or((State::NotStarted, false));
            let stamp = if item.is_dir {
                Some(ObjectStamp::from_entry(&entry))
            } else {
                live.filter(|stamp| stamp.is_file())
            };
            if let Some(stamp) = stamp {
                checkpoint.stamps.insert(k.clone(), stamp);
            }
            checkpoint.candidates.insert(
                k,
                Candidate {
                    entry,
                    state,
                    refined,
                },
            );
        }
        checkpoint.touch();
        checkpoint
    }

    /// Revalidate every candidate against the latest local disk metadata
    /// before Continue/Retry reuse. Changed objects lose their old
    /// Identified/Failed state and metadata snapshot; unchanged objects keep
    /// their state so cache hits still reuse without new requests. Runs on
    /// the background recognition thread, never on the UI thread.
    pub(super) fn refresh_live(&mut self) {
        for (k, candidate) in self.candidates.iter_mut() {
            let live = ObjectStamp::probe(&candidate.entry.path);
            match live {
                Some(live) if candidate.entry.is_dir => {
                    if live.is_dir {
                        let changed = candidate.entry.modified.is_some()
                            && candidate.entry.modified != live.modified;
                        if changed {
                            candidate.state = State::NotStarted;
                            candidate.refined = false;
                            candidate.entry.modified = live.modified;
                            let (kind, advice, _) = crate::model::analyze(&candidate.entry);
                            candidate.entry.kind = kind;
                            candidate.entry.advice = advice;
                        }
                        self.stamps
                            .insert(k.clone(), ObjectStamp::from_entry(&candidate.entry));
                    } else {
                        candidate.state = State::NotStarted;
                        candidate.refined = false;
                        refresh_entry_meta(&mut candidate.entry, &live);
                        if live.is_file() {
                            self.stamps.insert(k.clone(), live);
                        } else {
                            self.stamps
                                .insert(k.clone(), ObjectStamp::from_entry(&candidate.entry));
                        }
                    }
                }
                Some(live) => {
                    let stamped = self.stamps.get(k).cloned();
                    let unchanged = live.is_file()
                        && stamped.as_ref().is_some_and(|saved| {
                            saved.agrees(&live) && live.still_matches_entry(&candidate.entry)
                        });
                    if !unchanged {
                        candidate.state = State::NotStarted;
                        candidate.refined = false;
                        refresh_entry_meta(&mut candidate.entry, &live);
                    }
                    if live.is_file() {
                        self.stamps.insert(k.clone(), live);
                    } else {
                        self.stamps
                            .insert(k.clone(), ObjectStamp::from_entry(&candidate.entry));
                    }
                }
                None => {
                    candidate.state = State::NotStarted;
                    candidate.refined = false;
                    candidate.entry.complete = false;
                    candidate.entry.modified = None;
                    self.stamps.remove(k);
                }
            }
        }
    }

    pub(super) fn touch(&mut self) {
        self.updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
    }

    // Retained for the resume tests; run_drive now passes every
    // candidate and lets skip_requests suppress the requests.
    #[allow(dead_code)]
    pub(super) fn targets(&self, mode: RunMode) -> Vec<Entry> {
        self.candidates
            .values()
            .filter(|candidate| match mode {
                RunMode::New => true,
                RunMode::Continue => matches!(candidate.state, State::NotStarted),
                RunMode::RetryFailed => matches!(candidate.state, State::Failed { .. }),
            })
            .map(|candidate| candidate.entry.clone())
            .collect()
    }

    pub(super) fn skip_requests(&self, reuse: Reuse, mode: RunMode) -> HashSet<PathBuf> {
        if reuse == Reuse::ForceRefresh {
            return HashSet::new();
        }
        // Continue/Retry runs receive every candidate (see run_drive) so
        // already-identified items restore their cached decision instead
        // of vanishing from the unified publication; these sets only
        // suppress new requests. Continue never retries failures and
        // RetryFailed never re-requests identified items.
        self.candidates
            .values()
            .filter(|candidate| match mode {
                RunMode::RetryFailed => matches!(candidate.state, State::Identified { .. }),
                RunMode::New | RunMode::Continue => matches!(
                    candidate.state,
                    State::Identified { .. } | State::Failed { .. }
                ),
            })
            .map(|candidate| candidate.entry.path.clone())
            .collect()
    }

    pub(super) fn observe(&mut self, event: &Event) {
        match event {
            Event::Identified {
                entry,
                cached,
                path,
                decision,
                stamp,
                ..
            } => {
                let complete = decision.is_complete();
                let k = key(path);
                if let Some(candidate) = self.candidates.get_mut(&k) {
                    candidate.entry = entry.clone();
                    candidate.state = State::Identified {
                        cached: *cached,
                        complete,
                    };
                } else {
                    self.candidates.insert(
                        k.clone(),
                        Candidate {
                            entry: entry.clone(),
                            state: State::Identified {
                                cached: *cached,
                                complete,
                            },
                            refined: true,
                        },
                    );
                }
                if let Some(stamp) = stamp {
                    self.stamps.insert(k, stamp.clone());
                } else {
                    self.stamps.insert(k, ObjectStamp::from_entry(entry));
                }
            }
            Event::Failed {
                reason,
                entries,
                paths,
                paid,
                stamps,
                ..
            } => {
                if self.last_error.is_none() {
                    self.last_error = Some(reason.clone());
                }
                let fallback: Vec<Entry> = paths
                    .iter()
                    .map(|path| {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        Entry {
                            name,
                            path: path.clone(),
                            is_dir: true,
                            size: 0,
                            complete: false,
                            modified: None,
                            kind: Kind::Other,
                            advice: Advice::Review,
                        }
                    })
                    .collect();
                let list = if entries.is_empty() {
                    &fallback
                } else {
                    entries
                };
                for (index, entry) in list.iter().enumerate() {
                    let k = key(&entry.path);
                    let event_stamp = stamps.get(index).cloned().flatten();
                    let old_stamp = self.stamps.get(&k).cloned();
                    if let Some(candidate) = self.candidates.get_mut(&k) {
                        // Preserve a useful earlier label across a failed
                        // refinement only while the object is unchanged; a
                        // changed object must become an honest retryable
                        // failure instead of keeping the old Identified state.
                        let conflict = matches!(candidate.state, State::Identified { .. })
                            && matches!(
                                (&old_stamp, &event_stamp),
                                (Some(old), Some(new)) if !old.agrees(new)
                            );
                        if !matches!(candidate.state, State::Identified { .. }) || conflict {
                            candidate.entry = entry.clone();
                            if let Some(stamp) = &event_stamp {
                                refresh_entry_meta(&mut candidate.entry, stamp);
                            }
                            candidate.state = State::Failed {
                                reason: reason.clone(),
                                paid: *paid,
                            };
                        }
                    } else {
                        let mut entry = entry.clone();
                        if let Some(stamp) = &event_stamp {
                            refresh_entry_meta(&mut entry, stamp);
                        }
                        self.candidates.insert(
                            k.clone(),
                            Candidate {
                                entry,
                                state: State::Failed {
                                    reason: reason.clone(),
                                    paid: *paid,
                                },
                                refined: true,
                            },
                        );
                    }
                    if let Some(stamp) = event_stamp {
                        self.stamps.insert(k, stamp);
                    } else {
                        self.stamps
                            .entry(k)
                            .or_insert_with(|| ObjectStamp::from_entry(entry));
                    }
                }
            }
            Event::NotStarted {
                entries, stamps, ..
            } => {
                for (index, entry) in entries.iter().enumerate() {
                    let k = key(&entry.path);
                    let event_stamp = stamps.get(index).cloned().flatten();
                    if let Some(candidate) = self.candidates.get_mut(&k) {
                        if matches!(candidate.state, State::NotStarted) {
                            candidate.entry = entry.clone();
                            if let Some(stamp) = &event_stamp {
                                refresh_entry_meta(&mut candidate.entry, stamp);
                            }
                        }
                    } else {
                        let mut entry = entry.clone();
                        if let Some(stamp) = &event_stamp {
                            refresh_entry_meta(&mut entry, stamp);
                        }
                        self.candidates.insert(
                            k.clone(),
                            Candidate {
                                entry,
                                state: State::NotStarted,
                                refined: true,
                            },
                        );
                    }
                    if let Some(stamp) = event_stamp {
                        self.stamps.insert(k, stamp);
                    } else {
                        self.stamps
                            .entry(k)
                            .or_insert_with(|| ObjectStamp::from_entry(entry));
                    }
                }
            }
            _ => (),
        }
    }

    pub(super) fn info(&self) -> CheckpointInfo {
        let mut info = CheckpointInfo {
            total: self.candidates.len(),
            last_error: self.last_error.clone(),
            ..Default::default()
        };
        for candidate in self.candidates.values() {
            match &candidate.state {
                State::Identified { cached, complete } => {
                    info.identified += 1;
                    if *cached {
                        info.cached += 1;
                    }
                    if !*complete {
                        info.incomplete += 1;
                    }
                    if candidate.refined {
                        info.refined_identified += 1;
                    }
                }
                State::Failed { paid, .. } => {
                    info.failed += 1;
                    if *paid {
                        info.paid_failed += 1;
                    }
                    if candidate.refined {
                        info.refined_failed += 1;
                    }
                }
                State::NotStarted => info.not_started += 1,
            }
        }
        info
    }

    pub(super) fn save(&mut self) {
        self.touch();
        let Some(path) = &self.path else { return };
        let rows: Vec<Value> = self
            .candidates
            .iter()
            .take(MAX_CANDIDATES)
            .map(|(k, candidate)| {
                let mut row = encode_entry(&candidate.entry);
                if let Some(stamp) = self.stamps.get(k) {
                    row["stamp"] = stamp.to_json();
                }
                row["refined"] = json!(candidate.refined);
                match &candidate.state {
                    State::NotStarted => row["state"] = json!("not_started"),
                    State::Identified { cached, complete } => {
                        row["state"] = json!("identified");
                        row["cached"] = json!(cached);
                        // Distinct from encode_entry's "complete" (the
                        // entry's own scan completeness): writing the
                        // decision completeness under the same key used
                        // to overwrite it, so purpose-only rows reload
                        // as incomplete entries and vanish from resumes.
                        row["decision_complete"] = json!(complete);
                    }
                    State::Failed { reason, paid } => {
                        row["state"] = json!("failed");
                        row["reason"] = json!(reason);
                        row["paid"] = json!(paid);
                    }
                }
                row
            })
            .collect();
        let body = json!({
            "version": VERSION,
            "root": self.root.to_string_lossy(),
            "scope": self.scope,
            "updated": self.updated,
            "last_error": self.last_error,
            "candidates": rows,
        });
        let Ok(mut bytes) = serde_json::to_vec(&body) else {
            return;
        };
        if bytes.len() as u64 > MAX_BYTES {
            return;
        }
        let Some(dir) = path.parent() else { return };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let Ok(mut out) = fs::File::create(&tmp) else {
            return;
        };
        let ok = out.write_all(&bytes).is_ok();
        drop(out);
        bytes.clear();
        if !ok || fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Read-only summary for the AI panel; never creates or modifies the file.
pub fn info(root: &Path, config: &Config) -> CheckpointInfo {
    Checkpoint::load(root, config)
        .map(|checkpoint| checkpoint.info())
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_and_drive_scopes_never_share_a_checkpoint_file() {
        let config = Config::default();
        let drive = Path::new(r"Q:\");
        let folder = Path::new(r"Q:\Work");
        let sibling = Path::new(r"Q:\Play");
        let drive_file = file_for(drive, &config).unwrap();
        assert_ne!(drive_file, file_for(folder, &config).unwrap());
        assert_ne!(
            file_for(folder, &config).unwrap(),
            file_for(sibling, &config).unwrap()
        );
        // The whole-drive root keeps its historic per-disk filename
        // regardless of slash direction, so old checkpoints still load.
        assert_eq!(drive_file, file_for(Path::new("Q:/"), &config).unwrap());
        assert!(
            drive_file
                .to_string_lossy()
                .contains("rust-ai-checkpoint-Q-")
        );
    }
    #[test]
    fn purpose_only_identified_counts_as_incomplete_pending() {
        // The panel denominator reconciliation: a purpose-only answer is
        // Identified in the checkpoint (it is not Failed) yet must count
        // toward scope pending, so pending = failed + not_started +
        // incomplete can exceed failed + not_started.
        let config = Config::default();
        let root = PathBuf::from(r"Q:\");
        let mut checkpoint = Checkpoint::new(root.clone(), &config);
        let verdict = |name: &str, advice: Option<Advice>, reason: &str, impact: &str| {
            let path = root.join(name);
            (
                path.clone(),
                Entry {
                    name: name.into(),
                    path,
                    is_dir: true,
                    size: 1,
                    complete: true,
                    modified: None,
                    kind: Kind::Other,
                    advice: Advice::Review,
                },
                crate::ai::Decision {
                    purpose: "测试用途".into(),
                    advice,
                    reason: reason.into(),
                    impact: impact.into(),
                    ..Default::default()
                },
            )
        };
        for (path, entry, decision) in [
            verdict("full", Some(Advice::Review), "依据", "影响"),
            verdict("purposeonly", None, "", ""),
            verdict("unexplained", Some(Advice::Clean), "依据", ""),
        ] {
            checkpoint.observe(&Event::Identified {
                path,
                decision,
                cached: false,
                entry,
                stamp: None,
            });
        }
        let todo = root.join("todo");
        checkpoint.candidates.insert(
            key(&todo),
            Candidate {
                entry: Entry {
                    name: "todo".into(),
                    path: todo,
                    is_dir: true,
                    size: 1,
                    complete: true,
                    modified: None,
                    kind: Kind::Other,
                    advice: Advice::Review,
                },
                state: State::NotStarted,
                refined: false,
            },
        );
        let info = checkpoint.info();
        assert_eq!(info.total, 4);
        assert_eq!(info.identified, 3);
        assert_eq!(info.incomplete, 2);
        assert_eq!(info.not_started, 1);
        assert_eq!(info.pending(), 3);
        // The completeness flag survives a save/load round trip.
        let dir = std::env::temp_dir().join(format!("dashao-clarity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("checkpoint.json");
        checkpoint.path = Some(file.clone());
        checkpoint.save();
        let loaded = Checkpoint::load_at(&file, &root, &config).unwrap();
        assert_eq!(loaded.info().incomplete, 2);
        // Decision completeness must not overwrite the entry's own scan
        // completeness: resumed runs filter on entry.complete.
        assert!(loaded.candidates.values().all(|c| c.entry.complete));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn skip_requests_match_the_resume_mode() {
        use crate::ai::Reuse;
        let config = Config::default();
        let root = PathBuf::from(r"Q:\");
        let mut checkpoint = Checkpoint::new(root.clone(), &config);
        for (name, state) in [
            (
                "done",
                State::Identified {
                    cached: false,
                    complete: true,
                },
            ),
            (
                "bad",
                State::Failed {
                    reason: "x".into(),
                    paid: false,
                },
            ),
            ("todo", State::NotStarted),
        ] {
            let path = root.join(name);
            checkpoint.candidates.insert(
                key(&path),
                Candidate {
                    entry: Entry {
                        name: name.into(),
                        path: path.clone(),
                        is_dir: true,
                        size: 1,
                        complete: true,
                        modified: None,
                        kind: Kind::Other,
                        advice: Advice::Review,
                    },
                    state,
                    refined: false,
                },
            );
        }
        let paths = |set: &HashSet<PathBuf>| {
            let mut names: Vec<_> = set
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            paths(&checkpoint.skip_requests(Reuse::Allowed, RunMode::Continue)),
            vec!["bad", "done"]
        );
        assert_eq!(
            paths(&checkpoint.skip_requests(Reuse::Allowed, RunMode::RetryFailed)),
            vec!["done"]
        );
        assert!(
            checkpoint
                .skip_requests(Reuse::ForceRefresh, RunMode::Continue)
                .is_empty()
        );
    }

    fn object_root(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("ai-object-{tag}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn file_entry(path: &Path) -> Entry {
        let meta = fs::symlink_metadata(path).unwrap();
        let mut entry = Entry {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            is_dir: false,
            size: meta.len(),
            complete: true,
            modified: meta.modified().ok(),
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let (kind, advice, _) = crate::model::analyze(&entry);
        entry.kind = kind;
        entry.advice = advice;
        entry
    }

    fn identified() -> State {
        State::Identified {
            cached: false,
            complete: true,
        }
    }

    fn write_modified(path: &Path, bytes: &[u8], modified: SystemTime) {
        fs::write(path, bytes).unwrap();
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(modified).unwrap();
    }

    fn seed(cp: &mut Checkpoint, path: &Path) {
        let entry = file_entry(path);
        let stamp = ObjectStamp::probe(path).unwrap();
        let k = key(path);
        cp.candidates.insert(
            k.clone(),
            Candidate {
                entry,
                state: identified(),
                refined: false,
            },
        );
        cp.stamps.insert(k, stamp);
    }

    #[test]
    fn live_refresh_resets_changed_files_and_preserves_unchanged_cache_reuse() {
        let root = object_root("refresh");
        let unchanged = root.join("same.zip");
        let replaced = root.join("replaced.zip");
        let resized = root.join("resized.msi");
        fs::write(&unchanged, vec![1u8; 8192]).unwrap();
        fs::write(&replaced, vec![2u8; 8192]).unwrap();
        fs::write(&resized, vec![3u8; 8192]).unwrap();
        let old_modified = fs::symlink_metadata(&replaced).unwrap().modified().unwrap();
        let config = Config::default();
        let path = root.join("checkpoint.json");
        let mut cp = Checkpoint::new(root.clone(), &config);
        cp.path = Some(path.clone());
        for file in [&unchanged, &replaced, &resized] {
            seed(&mut cp, file);
        }
        cp.save();
        write_modified(
            &replaced,
            &vec![4u8; 8192],
            old_modified + Duration::from_secs(60),
        );
        fs::write(&resized, vec![5u8; 8193]).unwrap();

        let mut loaded = Checkpoint::load_at(&path, &root, &config).unwrap();
        loaded.refresh_live();
        let k_replaced = key(&replaced);
        let k_resized = key(&resized);
        let k_unchanged = key(&unchanged);
        assert!(matches!(
            loaded.candidates[&k_replaced].state,
            State::NotStarted
        ));
        assert!(!loaded.candidates[&k_replaced].refined);
        assert!(matches!(
            loaded.candidates[&k_resized].state,
            State::NotStarted
        ));
        assert!(matches!(
            loaded.candidates[&k_unchanged].state,
            State::Identified { .. }
        ));
        assert_eq!(loaded.candidates[&k_resized].entry.size, 8193);
        let live_modified = fs::symlink_metadata(&replaced).unwrap().modified().ok();
        assert_eq!(loaded.candidates[&k_replaced].entry.modified, live_modified);

        let continue_skip = loaded.skip_requests(Reuse::Allowed, RunMode::Continue);
        assert!(continue_skip.contains(&unchanged));
        assert!(!continue_skip.contains(&replaced));
        assert!(!continue_skip.contains(&resized));
        let new_skip = loaded.skip_requests(Reuse::Allowed, RunMode::New);
        assert!(new_skip.contains(&unchanged));
        assert!(!new_skip.contains(&replaced));
        assert!(!new_skip.contains(&resized));
        let retry_targets = loaded.targets(RunMode::Continue);
        assert!(
            retry_targets
                .iter()
                .any(|entry| entry.path == replaced || entry.path == resized)
        );
        assert!(retry_targets.iter().all(|entry| entry.path != unchanged));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_new_allowed_resets_replaced_files_and_rejects_legacy_file_without_stamp() {
        let root = object_root("new");
        let unchanged = root.join("same.zip");
        let replaced = root.join("replaced.zip");
        let resized = root.join("resized.msi");
        fs::write(&unchanged, vec![1u8; 8192]).unwrap();
        fs::write(&replaced, vec![2u8; 8192]).unwrap();
        fs::write(&resized, vec![3u8; 8192]).unwrap();
        let old_modified = fs::symlink_metadata(&replaced).unwrap().modified().unwrap();
        let config = Config::default();
        let path = root.join("checkpoint.json");
        let mut cp = Checkpoint::new(root.clone(), &config);
        cp.path = Some(path.clone());
        for file in [&unchanged, &replaced, &resized] {
            seed(&mut cp, file);
        }
        cp.save();
        write_modified(
            &replaced,
            &vec![6u8; 8192],
            old_modified + Duration::from_secs(60),
        );
        fs::write(&resized, vec![7u8; 8194]).unwrap();
        let items = vec![
            file_entry(&unchanged),
            file_entry(&replaced),
            file_entry(&resized),
        ];
        let fresh = Checkpoint::prepare_new_at(Some(path.clone()), &root, &config, &items, true);
        assert!(matches!(
            fresh.candidates[&key(&unchanged)].state,
            State::Identified { .. }
        ));
        assert!(matches!(
            fresh.candidates[&key(&replaced)].state,
            State::NotStarted
        ));
        assert!(matches!(
            fresh.candidates[&key(&resized)].state,
            State::NotStarted
        ));
        let skip = fresh.skip_requests(Reuse::Allowed, RunMode::New);
        assert!(skip.contains(&unchanged));
        assert!(!skip.contains(&replaced));
        assert!(!skip.contains(&resized));

        // A legacy file checkpoint without a local snapshot cannot prove the
        // object is unchanged, so it is conservatively reset even when the
        // basic metadata still matches.
        let legacy_path = root.join("legacy.json");
        let mut legacy = Checkpoint::new(root.clone(), &config);
        legacy.path = Some(legacy_path.clone());
        let keep_entry = file_entry(&unchanged);
        legacy.candidates.insert(
            key(&unchanged),
            Candidate {
                entry: keep_entry,
                state: identified(),
                refined: false,
            },
        );
        legacy.save();
        let migrated = Checkpoint::prepare_new_at(
            Some(legacy_path),
            &root,
            &config,
            &[file_entry(&unchanged)],
            true,
        );
        assert!(matches!(
            migrated.candidates[&key(&unchanged)].state,
            State::NotStarted
        ));
        assert!(
            !migrated
                .skip_requests(Reuse::Allowed, RunMode::New)
                .contains(&unchanged)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn same_size_same_time_replacement_is_detected_by_local_identity() {
        let root = object_root("identity");
        let file = root.join("setup.exe");
        fs::write(&file, vec![1u8; 8192]).unwrap();
        let old_modified = fs::symlink_metadata(&file).unwrap().modified().unwrap();
        let old_stamp = ObjectStamp::probe(&file).unwrap();
        assert!(old_stamp.identity().is_some());
        let config = Config::default();
        let path = root.join("checkpoint.json");
        let mut cp = Checkpoint::new(root.clone(), &config);
        cp.path = Some(path.clone());
        seed(&mut cp, &file);
        cp.save();

        fs::remove_file(&file).unwrap();
        write_modified(&file, &vec![9u8; 8192], old_modified);
        let new_entry = file_entry(&file);
        assert_eq!(new_entry.size, 8192);
        assert_eq!(new_entry.modified, Some(old_modified));
        let new_stamp = ObjectStamp::probe(&file).unwrap();
        assert_ne!(old_stamp, new_stamp);

        let mut loaded = Checkpoint::load_at(&path, &root, &config).unwrap();
        loaded.refresh_live();
        assert!(matches!(
            loaded.candidates[&key(&file)].state,
            State::NotStarted
        ));
        assert!(
            !loaded
                .skip_requests(Reuse::Allowed, RunMode::Continue)
                .contains(&file)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_changed_file_becomes_retryable_not_stale_identified() {
        let root = object_root("failed");
        let file = root.join("setup.exe");
        fs::write(&file, vec![1u8; 8192]).unwrap();
        let old_modified = fs::symlink_metadata(&file).unwrap().modified().unwrap();
        let config = Config::default();
        let path = root.join("checkpoint.json");
        let mut cp = Checkpoint::new(root.clone(), &config);
        cp.path = Some(path.clone());
        seed(&mut cp, &file);
        cp.save();
        write_modified(
            &file,
            &vec![2u8; 8192],
            old_modified + Duration::from_secs(60),
        );
        let mut loaded = Checkpoint::load_at(&path, &root, &config).unwrap();
        loaded.refresh_live();
        assert!(matches!(
            loaded.candidates[&key(&file)].state,
            State::NotStarted
        ));
        let entry = file_entry(&file);
        let live = ObjectStamp::probe(&file);
        loaded.observe(&Event::Failed {
            count: 1,
            reason: "offline".into(),
            paths: vec![file.clone()],
            entries: vec![entry],
            paid: false,
            stamps: vec![live],
        });
        let k = key(&file);
        assert!(matches!(loaded.candidates[&k].state, State::Failed { .. }));
        assert!(
            !loaded
                .skip_requests(Reuse::Allowed, RunMode::RetryFailed)
                .contains(&file)
        );
        assert!(
            loaded
                .targets(RunMode::RetryFailed)
                .iter()
                .any(|entry| entry.path == file)
        );
        let _ = fs::remove_dir_all(&root);
    }
}
