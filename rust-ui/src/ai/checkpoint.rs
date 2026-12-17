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
    pub refined_identified: usize,
    pub refined_failed: usize,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum State {
    NotStarted,
    Identified { cached: bool },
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
    if let Some(disk) = DriveUsage::disk(root) {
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

fn decode_state(row: &Value) -> State {
    match row["state"].as_str().unwrap_or("not_started") {
        "identified" => State::Identified {
            cached: row["cached"].as_bool().unwrap_or(false),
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
        for row in value["candidates"].as_array()?.iter().take(MAX_CANDIDATES) {
            let Some(entry) = decode_entry(row) else {
                continue;
            };
            let refined = row["refined"].as_bool().unwrap_or(false);
            let state = decode_state(row);
            candidates.insert(
                key(&entry.path),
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
        let mut checkpoint = if preserve {
            Self::load(root, config).unwrap_or_else(|| Self::new(root.to_owned(), config))
        } else {
            Self::new(root.to_owned(), config)
        };
        checkpoint.path = file_for(root, config);
        checkpoint.root = root.to_owned();
        checkpoint.scope = scope_hash(config);
        let old = std::mem::take(&mut checkpoint.candidates);
        for item in items {
            let k = key(&item.path);
            let (state, refined) = old.get(&k).map_or((State::NotStarted, false), |candidate| {
                (candidate.state.clone(), candidate.refined)
            });
            checkpoint.candidates.insert(
                k,
                Candidate {
                    entry: item.clone(),
                    state,
                    refined,
                },
            );
        }
        checkpoint.touch();
        checkpoint
    }

    pub(super) fn touch(&mut self) {
        self.updated = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
    }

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
        if reuse == Reuse::ForceRefresh || mode != RunMode::New {
            return HashSet::new();
        }
        self.candidates
            .values()
            .filter(|candidate| {
                matches!(
                    candidate.state,
                    State::Identified { .. } | State::Failed { .. }
                )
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
                ..
            } => {
                let k = key(path);
                if let Some(candidate) = self.candidates.get_mut(&k) {
                    candidate.entry = entry.clone();
                    candidate.state = State::Identified { cached: *cached };
                } else {
                    self.candidates.insert(
                        k,
                        Candidate {
                            entry: entry.clone(),
                            state: State::Identified { cached: *cached },
                            refined: true,
                        },
                    );
                }
            }
            Event::Failed {
                reason,
                entries,
                paths,
                paid,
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
                for entry in list {
                    let k = key(&entry.path);
                    if let Some(candidate) = self.candidates.get_mut(&k) {
                        // Preserve a useful earlier label; a failed refinement
                        // must not downgrade an already identified target.
                        if !matches!(candidate.state, State::Identified { .. }) {
                            candidate.entry = entry.clone();
                            candidate.state = State::Failed {
                                reason: reason.clone(),
                                paid: *paid,
                            };
                        }
                    } else {
                        self.candidates.insert(
                            k,
                            Candidate {
                                entry: entry.clone(),
                                state: State::Failed {
                                    reason: reason.clone(),
                                    paid: *paid,
                                },
                                refined: true,
                            },
                        );
                    }
                }
            }
            Event::NotStarted { entries, .. } => {
                for entry in entries {
                    let k = key(&entry.path);
                    if let Some(candidate) = self.candidates.get_mut(&k) {
                        if matches!(candidate.state, State::NotStarted) {
                            candidate.entry = entry.clone();
                        }
                    } else {
                        self.candidates.insert(
                            k,
                            Candidate {
                                entry: entry.clone(),
                                state: State::NotStarted,
                                refined: true,
                            },
                        );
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
                State::Identified { cached } => {
                    info.identified += 1;
                    if *cached {
                        info.cached += 1;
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
            .values()
            .take(MAX_CANDIDATES)
            .map(|candidate| {
                let mut row = encode_entry(&candidate.entry);
                row["refined"] = json!(candidate.refined);
                match &candidate.state {
                    State::NotStarted => row["state"] = json!("not_started"),
                    State::Identified { cached } => {
                        row["state"] = json!("identified");
                        row["cached"] = json!(cached);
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
