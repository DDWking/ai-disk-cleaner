use super::*;
use dashao_huo::tr;
use dashao_huo::{
    ai::{self, Event, ObjectStamp},
    ai_config::{Account, Choice, Config, DriveUsage, Editor, Health, Protocol, RequestMeter},
    ai_wire,
};
use std::path::Path;

#[cfg(feature = "automation")]
mod trace;

fn drive_root(path: &Path) -> Option<&Path> {
    let root = path.ancestors().last()?;
    DriveUsage::disk(root).map(|_| root)
}

fn is_drive_root(path: &Path) -> bool {
    path.parent().is_none() && drive_root(path).is_some()
}

/// Outcome of resolving which scope an identification click means.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ScopeChoice {
    /// Start the run for this exact root.
    Run(PathBuf),
    /// A whole-drive run was requested without confirmation: ask first,
    /// before any index build or network call.
    ConfirmWholeDrive(PathBuf),
    /// No usable local drive scope (sample, UNC, or relative page).
    Unavailable,
}

/// Resolve an identification request to the one scope it may run on.
///
/// - `New` without an explicit scope means the *current folder*
///   (an explicit path, never a silent jump to the whole drive);
///   at a drive root it means the whole drive, which requires the
///   one-shot `armed` confirmation token.
/// - `New` with an explicit drive root likewise requires `armed`.
/// - `Continue`/`RetryFailed` lock their original scope: the
///   requested root wins, then the last run's origin, then the
///   checkpoint scope. Browsing elsewhere never retargets them.
pub(crate) fn choose_run_scope(
    mode: ai::RunMode,
    requested: Option<&Path>,
    current: &Path,
    origin: &Path,
    checkpoint: Option<&Path>,
    armed: Option<&Path>,
) -> ScopeChoice {
    match mode {
        ai::RunMode::Continue | ai::RunMode::RetryFailed => {
            let locked = requested
                .filter(|p| !p.as_os_str().is_empty())
                .or_else(|| (!origin.as_os_str().is_empty()).then_some(origin))
                .or(checkpoint);
            match locked {
                Some(p) => ScopeChoice::Run(p.to_owned()),
                None => ScopeChoice::Unavailable,
            }
        }
        ai::RunMode::New => match requested {
            Some(p) if !p.as_os_str().is_empty() => {
                if is_drive_root(p) && armed != Some(p) {
                    ScopeChoice::ConfirmWholeDrive(p.to_owned())
                } else {
                    ScopeChoice::Run(p.to_owned())
                }
            }
            _ => match drive_root(current) {
                Some(drive) if current == drive => {
                    if armed == Some(current) {
                        ScopeChoice::Run(current.to_owned())
                    } else {
                        ScopeChoice::ConfirmWholeDrive(drive.to_owned())
                    }
                }
                Some(_) => ScopeChoice::Run(current.to_owned()),
                None => ScopeChoice::Unavailable,
            },
        },
    }
}

pub struct Form {
    pub config: Config,
    pub accounts: Vec<Account>,
    pub name: Entity<InputState>,
    pub endpoint: Entity<InputState>,
    pub model: Entity<InputState>,
    pub key: Entity<InputState>,
    pub models: Vec<String>,
    pub model_page: Option<usize>,
    _model_change: Subscription,
    _address_change: Subscription,
    _key_change: Subscription,
    key_address: String,
}

impl Form {
    pub fn clear_catalog(&mut self) {
        self.models.clear();
        self.model_page = None;
        self.config.health = Health::Unknown;
    }
}

#[derive(Default)]
pub struct Recognition {
    pub form: Option<Form>,
    pub pending: Option<Editor>,
    pub account_loading: bool,
    pub account_loaded: bool,
    pub choosing: bool,
    pub removing: bool,
    pub waiting: bool,
    pub status: String,
    pub active: Option<Arc<AtomicBool>>,
    pub usage: (u64, u64),
    by_disk: HashMap<u8, Option<DriveUsage>>,
    pub origin: PathBuf,
    pub progress: Option<(usize, usize)>,
    // The history may evict the originating page during an ongoing job.
    // Keep results by absolute path, not by page number or displayed row.
    decisions: HashMap<PathBuf, ai::Decision>,
    /// Local metadata snapshots paired with session decisions. Projected
    /// rows are only allowed to reuse a decision whose snapshot still
    /// matches the current scanned entry (type, exact size, exact time).
    decision_stamps: HashMap<PathBuf, ObjectStamp>,
    /// Metadata observed for the currently running leg (from job events),
    /// used when settling so decisions carry fresh local evidence.
    incoming_stamps: HashMap<PathBuf, Option<ObjectStamp>>,
    /// Paths whose stale session decision was retracted even though the leg
    /// could not publish a replacement (e.g. the new request failed).
    retracted: std::collections::HashSet<PathBuf>,
    /// Scopes (drive roots or folder roots) whose explicit analysis run
    /// has published. Pages inside a published scope reopen analyzed;
    /// every other scope starts collapsed with no advice views.
    pub analyzed_scopes: Vec<PathBuf>,
    /// Objects of published scopes without a complete result.
    pub pending_paths: std::collections::HashSet<PathBuf>,
    /// Set by Cancel (not Pause): the finished run's buffered results
    /// are discarded instead of published.
    pub discard_on_finish: bool,
    /// Set by Pause: the finished run's buffered results are held
    /// unpublished (see `held`) until a later leg of the same scope
    /// finishes naturally and everything publishes in one step.
    pub pause_on_finish: bool,
    /// Completed results of a paused run, scoped to one analysis root.
    /// Never applied to any page and never shown; merged once when the
    /// same scope's run finally publishes.
    held: Option<HeldRun>,
    pub checkpoint: Option<(PathBuf, ai::CheckpointInfo)>,
    /// Model-settings fold state: None = automatic (open only while the
    /// account is unconfigured), Some(bool) = the user's explicit choice
    /// from the panel toggle.
    pub settings_open: Option<bool>,
    /// Scope-explanation fold state (collapsed by default).
    pub help_open: bool,
    /// Long status/log fold state (collapsed by default; the panel shows
    /// only the short first reason until expanded).
    pub status_open: bool,
    /// Whole-drive scope awaiting the user's explicit confirmation,
    /// with the run it would start. Set instead of starting any
    /// index/network work; cleared by starting a run, cancelling the
    /// request, or a protection/config stop.
    pub whole_drive_confirm: Option<(PathBuf, ai::RunMode, ai::Reuse)>,
    /// One-shot token armed by the confirmation button so the next
    /// whole-drive `identify_run` for exactly this root may proceed.
    pub whole_drive_armed: Option<PathBuf>,
    /// In-flight cache-restore jobs by page path (restart recovery).
    /// The `Arc<AtomicBool>` is the job's identity/stop signal.
    pub restoring: HashMap<PathBuf, Arc<AtomicBool>>,
    /// Pending-detail fold state in the AI panel (collapsed default).
    pub pending_detail_open: bool,
}

struct HeldRun {
    root: PathBuf,
    decisions: HashMap<PathBuf, ai::Decision>,
    pending: std::collections::HashSet<PathBuf>,
    keys: HashMap<PathBuf, (String, Option<String>)>,
    stamps: HashMap<PathBuf, ObjectStamp>,
}

/// Outcome of settling one finished analysis leg (see `settle_run`).
pub enum Settle {
    /// Publish these effective decisions/pending paths to pages now.
    Published(
        HashMap<PathBuf, ai::Decision>,
        std::collections::HashSet<PathBuf>,
        HashMap<PathBuf, (String, Option<String>)>,
    ),
    /// Paused: results are held unpublished for a later leg.
    Held,
    /// Cancelled/stopped: this leg's results are dropped, held restored
    /// results of earlier legs stay held (disk cache/checkpoint agree).
    Discarded,
    /// Natural finish without a complete result set (zero candidates,
    /// all failed, or any path still pending/incomplete): publish
    /// nothing, hold retryable results, and keep any earlier complete
    /// publication untouched.
    NoComplete,
}

impl Recognition {
    pub fn last_usage_text(&self, path: &std::path::Path) -> Option<String> {
        let disk = DriveUsage::disk(path)?;
        let u = self.by_disk.get(&disk)?.as_ref()?;
        Some(tr!(
            "{} 次 · 输入 {} / 输出 {}",
            u.requests,
            u.input,
            u.output
        ))
    }
    pub fn stop(&mut self) {
        // Protection/config changes stop a run and must not publish it.
        // Held results belong to the old account/protection state, so
        // they are dropped with the run instead of merging later. A
        // pending whole-drive confirmation belongs to the old state
        // too and must not survive it.
        self.whole_drive_confirm = None;
        self.whole_drive_armed = None;
        self.discard_on_finish = true;
        self.pause_on_finish = false;
        self.held = None;
        for (_, stop) in self.restoring.drain() {
            stop.store(true, Ordering::Release);
        }
        if let Some(stop) = &self.active {
            stop.store(true, Ordering::Relaxed);
        }
    }
    pub(crate) fn cancel_restoring(&mut self, path: &std::path::Path) {
        let keys: Vec<PathBuf> = self
            .restoring
            .keys()
            .filter(|candidate| scan::overlaps(candidate, path))
            .cloned()
            .collect();
        for key in keys {
            if let Some(stop) = self.restoring.remove(&key) {
                stop.store(true, Ordering::Release);
            }
        }
    }
    pub fn invalidate(&mut self, path: &std::path::Path) {
        if scan::overlaps(&self.origin, path)
            && let Some(stop) = &self.active
        {
            stop.store(true, Ordering::Relaxed);
        }
        self.cancel_restoring(path);
        self.discard_on_finish = true;
        self.pause_on_finish = false;
        self.decisions.retain(|key, _| !scan::overlaps(key, path));
        self.decision_stamps
            .retain(|key, _| !scan::overlaps(key, path));
        self.incoming_stamps
            .retain(|key, _| !scan::overlaps(key, path));
        self.retracted.retain(|key| !scan::overlaps(key, path));
        self.pending_paths.retain(|key| !scan::overlaps(key, path));
        self.analyzed_scopes
            .retain(|scope| !scan::overlaps(scope, path));
        if let Some(held) = &mut self.held {
            held.decisions.retain(|key, _| !scan::overlaps(key, path));
            held.pending.retain(|key| !scan::overlaps(key, path));
            held.keys.retain(|key, _| !scan::overlaps(key, path));
            held.stamps.retain(|key, _| !scan::overlaps(key, path));
            if held.decisions.is_empty() && held.pending.is_empty() {
                self.held = None;
            }
        }
    }
    pub fn protect(&mut self, keep: &KeepList) {
        self.decisions.retain(|key, _| !keep.covers(key));
        self.decision_stamps.retain(|key, _| !keep.covers(key));
        self.incoming_stamps.retain(|key, _| !keep.covers(key));
        self.retracted.retain(|key| !keep.covers(key));
        if let Some(held) = &mut self.held {
            held.decisions.retain(|key, _| !keep.covers(key));
            held.keys.retain(|key, _| !keep.covers(key));
            held.stamps.retain(|key, _| !keep.covers(key));
            if held.decisions.is_empty() && held.pending.is_empty() {
                self.held = None;
            }
        }
    }

    pub(crate) fn observe_run_stamp(&mut self, path: &Path, stamp: Option<ObjectStamp>) {
        if !path.as_os_str().is_empty() {
            self.incoming_stamps.insert(path.to_path_buf(), stamp);
        }
    }

    pub(crate) fn take_retracted(&mut self) -> std::collections::HashSet<PathBuf> {
        std::mem::take(&mut self.retracted)
    }

    pub(crate) fn stamps_for(
        &self,
        updates: &HashMap<PathBuf, ai::Decision>,
    ) -> HashMap<PathBuf, ObjectStamp> {
        updates
            .keys()
            .filter_map(|path| {
                self.decision_stamps
                    .get(path)
                    .cloned()
                    .map(|stamp| (path.clone(), stamp))
            })
            .collect()
    }

    fn retract_stale(&mut self, paths: &std::collections::HashSet<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.decisions.retain(|path, _| !paths.contains(path));
        self.decision_stamps.retain(|path, _| !paths.contains(path));
        self.pending_paths.retain(|path| !paths.contains(path));
        self.retracted.extend(paths.iter().cloned());
    }
    /// Settle one finished leg. Pause holds its results unpublished;
    /// Cancel drops this leg; a natural finish publishes held plus fresh
    /// results exactly once only when they cover a complete result set
    /// for the whole scope, replacing this scope's earlier publication.
    /// A partial or incomplete finish keeps its retryable results held
    /// and leaves any earlier complete publication untouched; zero or
    /// failed completions publish nothing.
    pub fn settle_run(
        &mut self,
        root: &Path,
        updates: HashMap<PathBuf, ai::Decision>,
        pending: std::collections::HashSet<PathBuf>,
        keys: HashMap<PathBuf, (String, Option<String>)>,
        total: usize,
    ) -> Settle {
        let discard = self.discard_on_finish;
        let paused = self.pause_on_finish && !discard;
        self.discard_on_finish = false;
        self.pause_on_finish = false;
        let observed = std::mem::take(&mut self.incoming_stamps);
        if discard {
            return Settle::Discarded;
        }
        let covered: std::collections::HashSet<&PathBuf> =
            updates.keys().chain(pending.iter()).collect();
        let covers_scope = total > 0 && covered.len() >= total;
        // Held results merge only into a run of the same scope; a run of
        // another scope drops them instead of leaking across scopes. A
        // current leg that enumerates the whole declared target set is a
        // fresh replacement, so stale held paths outside it never merge.
        let (
            mut effective_decisions,
            mut effective_pending,
            mut effective_keys,
            mut effective_stamps,
        ) = match self.held.take() {
            Some(held) if held.root == root && !covers_scope => {
                (held.decisions, held.pending, held.keys, held.stamps)
            }
            _ => (
                HashMap::new(),
                std::collections::HashSet::new(),
                HashMap::new(),
                HashMap::new(),
            ),
        };
        let mut retracted = std::collections::HashSet::new();
        // A fresh pending/failed path supersedes any older held answer:
        // historical complete results must not hide a path that is still
        // unresolved in this leg. If the observed local object changed while
        // the path is still unresolved, retract the old decision instead of
        // letting a failed retry keep masking the new object.
        for path in &pending {
            if !updates.get(path).is_some_and(ai::Decision::is_complete) {
                let changed = match (self.decision_stamps.get(path), observed.get(path)) {
                    (Some(old), Some(Some(now))) => !old.agrees(now),
                    (Some(_), Some(None)) => true,
                    _ => false,
                };
                if changed {
                    effective_decisions.remove(path);
                    effective_stamps.remove(path);
                    retracted.insert(path.clone());
                }
                effective_decisions.remove(path);
                effective_pending.insert(path.clone());
            }
        }
        for (path, decision) in updates {
            match observed.get(&path) {
                Some(Some(stamp)) => {
                    effective_stamps.insert(path.clone(), stamp.clone());
                }
                Some(None) => {
                    effective_stamps.remove(&path);
                }
                None => (),
            }
            if decision.is_complete() {
                effective_pending.remove(&path);
                effective_decisions.insert(path, decision);
            } else {
                effective_decisions.remove(&path);
                effective_stamps.remove(&path);
                effective_pending.insert(path.clone());
            }
        }
        effective_keys.extend(keys);
        if !retracted.is_empty() {
            self.retract_stale(&retracted);
        }
        // Only complete decisions are publishable; purpose-only or
        // invalid answers stay retryable pending.
        effective_pending.extend(
            effective_decisions
                .keys()
                .filter(|path| {
                    !effective_decisions
                        .get(*path)
                        .is_some_and(ai::Decision::is_complete)
                })
                .cloned(),
        );
        effective_decisions.retain(|_, decision| decision.is_complete());
        if paused {
            self.held = Some(HeldRun {
                root: root.to_owned(),
                decisions: effective_decisions,
                pending: effective_pending,
                keys: effective_keys,
                stamps: effective_stamps,
            });
            return Settle::Held;
        }
        let complete = effective_decisions.len();
        let ready = total > 0 && complete == total && effective_pending.is_empty();
        if !ready {
            if !effective_decisions.is_empty()
                || !effective_pending.is_empty()
                || !effective_keys.is_empty()
                || !effective_stamps.is_empty()
            {
                self.held = Some(HeldRun {
                    root: root.to_owned(),
                    decisions: effective_decisions,
                    pending: effective_pending,
                    keys: effective_keys,
                    stamps: effective_stamps,
                });
            }
            return Settle::NoComplete;
        }
        self.decisions
            .retain(|path, _| !effective_pending.contains(path));
        self.decisions.extend(
            effective_decisions
                .iter()
                .map(|(p, d)| (p.clone(), d.clone())),
        );
        self.decision_stamps
            .retain(|path, _| !effective_pending.contains(path));
        for (path, stamp) in effective_stamps {
            if effective_decisions.contains_key(&path) {
                self.decision_stamps.insert(path, stamp);
            }
        }
        self.pending_paths.retain(|path| !path.starts_with(root));
        self.pending_paths.extend(effective_pending.iter().cloned());
        if !self.analyzed_scopes.iter().any(|scope| scope == root) {
            self.analyzed_scopes.push(root.to_owned());
        }
        Settle::Published(effective_decisions, effective_pending, effective_keys)
    }
    /// On a live Windows drive (e.g. `C:\`), a few active directories (Temp/Browser)
    /// can mutate or rate-limit during a 300+ directory AI run. Promote all completed
    /// real AI decisions into the Mechanical Batch Dial while keeping unresolved paths
    /// strictly pending (never guessed, never pre-selected) and retryable.
    pub fn promote_partial_held(
        &mut self,
        root: &Path,
    ) -> Option<(
        HashMap<PathBuf, ai::Decision>,
        std::collections::HashSet<PathBuf>,
        HashMap<PathBuf, (String, Option<String>)>,
    )> {
        let has_complete = self
            .held
            .as_ref()
            .is_some_and(|h| h.root == root && !h.decisions.is_empty());
        if !has_complete {
            return None;
        }
        let held = self.held.take()?;
        self.decisions
            .retain(|path, _| !held.pending.contains(path));
        self.decisions.extend(
            held.decisions
                .iter()
                .map(|(p, d)| (p.clone(), d.clone())),
        );
        self.decision_stamps
            .retain(|path, _| !held.pending.contains(path));
        for (path, stamp) in held.stamps {
            if held.decisions.contains_key(&path) {
                self.decision_stamps.insert(path, stamp);
            }
        }
        self.pending_paths.retain(|path| !path.starts_with(root));
        self.pending_paths.extend(held.pending.iter().cloned());
        if !self.analyzed_scopes.iter().any(|scope| scope == root) {
            self.analyzed_scopes.push(root.to_owned());
        }
        Some((held.decisions, held.pending, held.keys))
    }
    pub fn scope_published(&self, page_path: &std::path::Path) -> bool {
        self.analyzed_scopes
            .iter()
            .any(|scope| page_path.starts_with(scope))
    }
    pub fn restore(&self, page: &mut Page, keep: &KeepList) {
        let mut valid_decisions = HashMap::new();
        let mut stale = std::collections::HashSet::new();
        for (path, decision) in &self.decisions {
            if let Some(entry) = page.entries.iter().find(|entry| &entry.path == path) {
                let keep_decision = match self.decision_stamps.get(path) {
                    Some(stamp) => stamp.still_matches_entry(entry),
                    None => {
                        // Decisions recorded without local evidence are only
                        // tolerated for synthetic/legacy timestamp-less rows;
                        // real scanned metadata is handled conservatively.
                        entry.modified.is_none()
                    }
                };
                if !keep_decision {
                    stale.insert(path.clone());
                    continue;
                }
            }
            valid_decisions.insert(path.clone(), decision.clone());
        }
        let mut valid_pending = self.pending_paths.clone();
        valid_pending.retain(|path| !stale.contains(path));
        let publish_scope = self.scope_published(&page.path);
        if !stale.is_empty() {
            page.forget_decisions(&stale);
        }
        let stale_on_page = stale
            .iter()
            .any(|path| path == &page.path || page.entries.iter().any(|entry| &entry.path == path));
        let page_decision = valid_decisions.iter().any(|(path, decision)| {
            decision.is_complete()
                && (path == &page.path || page.entries.iter().any(|entry| &entry.path == path))
        });
        let page_pending = valid_pending
            .iter()
            .any(|path| path == &page.path || page.entries.iter().any(|entry| &entry.path == path));
        let publish = publish_scope && (!stale_on_page || page_decision || page_pending);
        page.apply_recognition_scoped(&valid_decisions, keep, publish);
        if publish {
            page.set_ai_pending(valid_pending);
            page.mark_ai_analyzed();
        }
    }
    pub fn busy(&self) -> bool {
        self.waiting || self.active.is_some() || self.pending.is_some()
    }
    pub fn record(&mut self, input: u64, output: u64) {
        self.usage.0 = self.usage.0.saturating_add(input);
        self.usage.1 = self.usage.1.saturating_add(output);
    }
}

impl Browser {
    // A page can finish before the whitelist has loaded or while the user
    // browses another drive. Resolve the page again when the background read
    // completes and never let an older read replace fresh session decisions.
    /// Load the per-disk request-usage summary in the background. This
    /// never restores analysis results: reopening is collapsed by
    /// default, and only an explicit AI analysis click may reuse still
    /// valid cached decisions (inside `identify_run`).
    pub fn load_drive_usage(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if let Some(disk) = DriveUsage::disk(&root)
            && let std::collections::hash_map::Entry::Vacant(slot) = self.ai.by_disk.entry(disk)
        {
            slot.insert(None);
            let job = cx
                .background_executor()
                .spawn(async move { DriveUsage::load(disk) });
            cx.spawn(async move |this, cx| {
                if let Some(usage) = job.await {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(slot @ None) = this.ai.by_disk.get_mut(&disk) {
                            *slot = Some(usage);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
    }

    /// Restart recovery hook (the shell calls this when a page becomes
    /// Ready and no session publication covers it). Only decisions from
    /// the bounded *published* ledger are re-verified in the background
    /// against the current config fingerprint, this folder/drive scope
    /// and live evidence (`restore_indexed` never creates a request
    /// client, so recovery costs no network). Response-cache entries
    /// from paused, cancelled or partial runs stay unpublished and are
    /// never revived. Cache misses, expired entries and fingerprint
    /// mismatches simply stay local — a stale result is never revived,
    /// and another scope's summary is never substituted. Hits publish
    /// only this page's own scope.
    pub fn restore_ai_cache(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.ai.scope_published(&root)
            || self.ai.restoring.contains_key(&root)
            || !self.keep_loaded
            || self.keep_busy
            || self.cleanup.executing()
            || self.ai.waiting
            || (self.ai.active.is_some() && scan::overlaps(&self.ai.origin, &root))
        {
            return;
        }
        // An overlapping restore for another page is superseded by this
        // one; same-root duplicates were already rejected above.
        self.ai.cancel_restoring(&root);
        let Some(page) = std::iter::once(&self.page)
            .chain(&self.cache)
            .find(|p| p.path == root && p.status == Status::Ready && !p.sample())
        else {
            return;
        };
        let items: Vec<_> = page
            .entries
            .iter()
            .filter(|e| {
                (e.is_dir || ai::is_file_candidate(e, &self.keep))
                    && e.complete
                    && !self.ai.decisions.contains_key(&e.path)
                    && !self.keep.covers(&e.path)
            })
            .cloned()
            .collect();
        if items.is_empty() {
            return;
        }
        let scope = ai::Scope {
            // This page's own folder/drive is the restore scope: a
            // decision cached under a wider run only verifies here
            // when its fingerprint also matches evidence sampled
            // under this scope. A resident containing index (e.g. the
            // whole-drive scan snapshot) is enough to sample the same
            // indexed evidence; `get` on a dirty/missing path falls
            // back without inventing a match.
            root: root.clone(),
            index: self.indexes.find(&root),
            excluded: page.manual_paths().cloned().collect(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(old) = self.ai.restoring.insert(root.clone(), stop.clone()) {
            old.store(true, Ordering::Release);
        }
        let keep = self.keep.clone();
        let signal = stop.clone();
        let job = cx
            .background_executor()
            .spawn(async move { ai::restore_indexed(&items, &keep, &signal, scope) });
        cx.spawn(async move |this, cx| {
            let mut hits = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .ai
                    .restoring
                    .get(&root)
                    .is_some_and(|current| Arc::ptr_eq(current, &stop))
                {
                    return;
                }
                this.ai.restoring.remove(&root);
                // Fresh session decisions and newly protected paths
                // always win over a slower cache read; a run that started
                // while this read was in flight also wins.
                hits.retain(|path, _| {
                    !this.ai.decisions.contains_key(path) && !this.keep.covers(path)
                });
                if hits.is_empty()
                    || stop.load(Ordering::Acquire)
                    || !this.keep_loaded
                    || this.keep_busy
                    || (this.ai.active.is_some()
                        && scan::overlaps(&this.ai.origin, &root))
                {
                    return;
                }
                let complete = hits.values().filter(|d| d.is_complete()).count();
                if complete == 0 {
                    return;
                }
                let mut hit_stamps = HashMap::new();
                for page in std::iter::once(&this.page).chain(&this.cache) {
                    if page.path == root {
                        for entry in &page.entries {
                            if hits.contains_key(&entry.path) {
                                hit_stamps
                                    .insert(entry.path.clone(), ObjectStamp::from_entry(entry));
                            }
                        }
                    }
                }
                this.ai.decision_stamps.extend(hit_stamps);
                this.ai
                    .decisions
                    .extend(hits.iter().map(|(p, d)| (p.clone(), d.clone())));
                if !this.ai.analyzed_scopes.iter().any(|s| s == &root) {
                    this.ai.analyzed_scopes.push(root.clone());
                }
                for page in std::iter::once(&mut this.page).chain(&mut this.cache) {
                    if page.path == root {
                        page.apply_recognition_scoped(&hits, &this.keep, true);
                    }
                }
                // Remember the restored scope as the checkpoint scope so
                // reopening keeps the original range; when the user has
                // navigated elsewhere `checkpoint_scope()` still follows the
                // new page, and the status line only updates on the page
                // that actually received the restored publication.
                if this.ai.active.is_none() {
                    this.ai.origin = root.clone();
                    if this.page.path.starts_with(&root) {
                        this.refresh_ai_checkpoint(cx);
                        if this.page.path == root {
                            this.ai.status = tr!(
                                "已恢复 {} 项缓存分析（指纹与当前证据复核通过），其余项目按本地规则显示",
                                complete
                            );
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_ai_checkpoint(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.checkpoint_scope() else {
            return;
        };
        let Some(config) = self.ai.form.as_ref().map(|form| form.config.clone()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let job_root = root.clone();
            let job = cx
                .background_executor()
                .spawn(async move { ai::checkpoint_info(&job_root, &config) });
            let info = job.await;
            let _ = this.update(cx, |this, cx| {
                // A slow read from a scope we already left must not replace
                // the checkpoint summary for the current scope.
                if this.checkpoint_scope().as_deref() == Some(root.as_path()) {
                    this.ai.checkpoint = Some((root.clone(), info));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_ai(&mut self, provider: Option<&'static str>, cx: &mut Context<Self>) {
        self.show(Some(Panel::Ai), cx);
        self.ai.removing = false;
        if provider.is_none() && self.ai.form.is_some() {
            self.refresh_ai_checkpoint(cx);
            return;
        }
        self.choose_account(provider.map_or(Choice::Active, Choice::Preset), cx);
    }

    pub fn choose_account(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if self.ai.busy() {
            return;
        }
        self.ai.removing = false;
        self.ai.choosing = false;
        self.ai.waiting = true;
        self.ai.status = tr!("读取设置…").into();
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { Editor::load(choice) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.ai.waiting = false;
                match result {
                    Ok(c) => {
                        this.ai.pending = Some(c);
                        this.ai.status.clear();
                    }
                    Err(e) => this.ai.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_ai_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Editor { config, accounts }) = self.ai.pending.take() else {
            return;
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(config.editable_name())
                .placeholder(tr!("账号名称"))
        });
        let endpoint = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(config.endpoint.clone())
                .placeholder("https://…")
        });
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(config.model.clone())
                .placeholder(tr!("模型名称"))
        });
        // A stored key never enters the input buffer or its undo history.
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr!("输入密钥"))
        });
        let subscription = cx.subscribe(&endpoint, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = &mut this.ai.form
                && input.read(cx).value().trim() != form.key_address
            {
                form.clear_catalog();
                form.config.api_key.clear();
                form.key_address.clear();
                this.ai.status = tr!("地址已修改，请核对新接口的密钥").into();
                cx.notify();
            }
        });
        let key_change = cx.subscribe(&key, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = &mut this.ai.form
            {
                form.clear_catalog();
                form.key_address = form.endpoint.read(cx).value().trim().to_owned();
                this.ai.status.clear();
                cx.notify();
            }
        });
        let model_change = cx.subscribe(&model, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = &mut this.ai.form
            {
                form.config.health = Health::Unknown;
                this.ai.status.clear();
                cx.notify();
            }
        });
        // Fold state is per-account-view: a newly installed form starts
        // from the automatic defaults again (settings, explanations,
        // long status and the pending detail all collapsed).
        self.ai.settings_open = None;
        self.ai.help_open = false;
        self.ai.status_open = false;
        self.ai.pending_detail_open = false;
        self.ai.form = Some(Form {
            models: Vec::new(),
            model_page: None,
            _model_change: model_change,
            name,
            accounts,
            key_address: config.endpoint.clone(),
            _key_change: key_change,
            config,
            endpoint,
            model,
            key,
            _address_change: subscription,
        });
        self.refresh_ai_checkpoint(cx);
    }

    pub fn select_protocol(&mut self, protocol: Protocol, cx: &mut Context<Self>) {
        if !self.ai.busy()
            && let Some(form) = &mut self.ai.form
        {
            if form.config.protocol != protocol {
                form.clear_catalog();
            }
            form.config.protocol = protocol;
            self.ai.status.clear();
            cx.notify();
        }
    }

    fn draft(&self, cx: &App) -> Result<Config, String> {
        let form = self.ai.form.as_ref().ok_or(tr!("请先读取设置"))?;
        let mut config = form.config.clone();
        config.meter = RequestMeter::default();
        config.name = form.name.read(cx).value().trim().to_owned();
        config.endpoint = form.endpoint.read(cx).value().trim().to_owned();
        config.model = form.model.read(cx).value().trim().to_owned();
        let key = form.key.read(cx).value();
        if !key.is_empty() && config.endpoint != form.key_address {
            return Err(tr!("服务地址已更改，请重新输入密钥").into());
        }
        if !key.is_empty() || config.endpoint != form.config.endpoint {
            config.api_key = key.trim().to_owned();
        }
        Ok(config)
    }

    pub fn remove_account(&mut self, cx: &mut Context<Self>) {
        if self.ai.busy() || !self.ai.removing {
            return;
        }
        let Some(form) = &self.ai.form else {
            return;
        };
        self.save_account(form.config.clone(), true, cx);
    }

    fn save_account(&mut self, config: Config, remove: bool, cx: &mut Context<Self>) {
        self.ai.stop();
        self.ai.waiting = true;
        self.ai.removing = false;
        self.ai.choosing = false;
        self.ai.status = if remove {
            tr!("正在移除账号…")
        } else {
            tr!("正在保存…")
        }
        .into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            if remove {
                config.remove_account()?;
            } else {
                ai_wire::validate(&config)?;
                config.save()?;
            }
            Ok::<_, String>(Editor::load(Choice::Active))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.ai.waiting = false;
                match result {
                    Ok(Ok(editor)) => {
                        this.ai.pending = Some(editor);
                        this.ai.status = if remove {
                            tr!("账号已移除")
                        } else {
                            tr!("设置已保存，已设为默认账号")
                        }
                        .into();
                    }
                    Ok(Err(e)) => {
                        this.ai.form = None;
                        this.ai.status = tr!("更改已保存，重新读取失败：{}", e);
                    }
                    Err(e) => this.ai.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn fetch_models(&mut self, cx: &mut Context<Self>) {
        if self.ai.busy() {
            return;
        }
        let config = match self.draft(cx) {
            Ok(c) if !c.api_key.is_empty() || c.provider == "custom" => c,
            Ok(_) => {
                self.ai.status = tr!("请先输入密钥").into();
                cx.notify();
                return;
            }
            Err(e) => {
                self.ai.status = e;
                cx.notify();
                return;
            }
        };
        self.ai.waiting = true;
        self.ai.status = tr!("正在获取模型列表…").into();
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { ai_wire::models(&config) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.ai.waiting = false;
                if let Some(form) = &mut this.ai.form {
                    match result {
                        Ok(models) => {
                            form.models = models;
                            form.model_page = Some(0);
                            this.ai.status.clear();
                        }
                        Err(reason) => {
                            this.ai.status = reason;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn settings_action(&mut self, probe: bool, cx: &mut Context<Self>) {
        if self.ai.busy() {
            return;
        }
        let config = match self.draft(cx) {
            Ok(c) => c,
            Err(e) => {
                self.ai.status = e;
                cx.notify();
                return;
            }
        };
        if !probe {
            self.save_account(config, false, cx);
            return;
        }
        self.ai.waiting = true;
        self.ai.status = tr!("正在测试连接…").into();
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { ai_wire::probe(&config) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.ai.waiting = false;
                if let Some(form) = &mut this.ai.form {
                    form.config.health = if result.is_ok() {
                        Health::Ok
                    } else {
                        Health::Failed
                    };
                }
                this.ai.status = match result {
                    Ok(reply) => {
                        tr!(
                            "连接成功 · {} Token",
                            reply.input.saturating_add(reply.output)
                        )
                    }
                    Err(e) => e,
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn recognition_root(&self) -> Option<&Path> {
        drive_root(&self.page.path)
    }
    /// Scope whose checkpoint the AI panel summarizes: the folder scope
    /// of the current/last run while the user is inside it, otherwise
    /// the whole drive. A folder run's summary must never be replaced
    /// by (or confused with) the drive summary on panel reopen.
    pub fn checkpoint_scope(&self) -> Option<PathBuf> {
        let drive = self.recognition_root()?;
        let origin = self.ai.origin.as_path();
        if !origin.as_os_str().is_empty() && origin != drive && self.page.path.starts_with(origin) {
            Some(origin.to_owned())
        } else {
            Some(drive.to_owned())
        }
    }

    pub fn recognition_scan_pending(&self, root: &Path) -> bool {
        self.scans.running.contains_key(root) || (self.page.path == root && self.page.busy())
    }

    fn can_identify(&self, root: &Path) -> bool {
        !self.recognition_scan_pending(root)
            && !self.saving_purpose
            && self.keep_loaded
            && !self.keep_busy
            && !self.cleanup.busy()
            && !self.ai.busy()
    }

    pub fn can_identify_current_drive(&self) -> bool {
        self.recognition_root()
            .is_some_and(|root| self.can_identify(root))
    }
    /// Whether a model is actually configured and valid for automatic
    /// analysis. A saved key alone is never scan-scope consent; this only
    /// answers the configuration half of the question.
    pub(crate) fn ai_configured_for_auto(&self, cx: &App) -> bool {
        let config = if self.ai.form.is_some() {
            match self.draft(cx) {
                Ok(config) => config,
                Err(_) => return false,
            }
        } else if let Some(editor) = &self.ai.pending {
            editor.config.clone()
        } else {
            return false;
        };
        if config.api_key.is_empty() && config.provider != "custom" {
            return false;
        }
        ai_wire::validate(&config).is_ok()
    }

    /// True once the startup active-account read has finished or a form is
    /// already installed. A completed parse waiting for Render to install the
    /// form is still reported as not ready so auto-analysis never races the
    /// form and opens the AI panel by mistake.
    pub(crate) fn auto_account_ready(&self) -> bool {
        self.ai.form.is_some()
            || (self.ai.account_loaded && self.ai.pending.is_none() && !self.ai.account_loading)
    }

    /// Asynchronously read/decrypt the persisted active account once at
    /// startup. No network probe, no focus change, no panel open and no secret
    /// is written to status/log strings. Rendering later installs the editor
    /// through the ordinary install_ai_form path.
    pub(crate) fn ai_preload_account(&mut self, cx: &mut Context<Self>) {
        if self.ai.form.is_some()
            || self.ai.pending.is_some()
            || self.ai.account_loading
            || self.ai.account_loaded
            || self.ai.waiting
            || self.ai.choosing
        {
            return;
        }
        self.ai.account_loading = true;
        let job = cx
            .background_executor()
            .spawn(async move { Editor::load(Choice::Active) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.ai.account_loading = false;
                this.ai.account_loaded = true;
                // A panel load/save that started meanwhile always wins.
                if this.ai.form.is_none()
                    && this.ai.pending.is_none()
                    && !this.ai.waiting
                    && !this.ai.choosing
                    && let Ok(editor) = result
                {
                    this.ai.pending = Some(editor);
                }
                // Unreadable/missing config stays unconfigured local; never
                // write raw config errors or keys into visible status.
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Called from Render after install_ai_form, once the window is
    /// available, to resolve a scan that completed while the startup account
    /// parse was still in flight.
    pub(crate) fn process_deferred_scan_ready(&mut self, cx: &mut Context<Self>) {
        if !self.auto_account_ready() {
            return;
        }
        if let Some(scope) = self.deferred_direct_analyze.take() {
            self.start_direct_whole_drive_analysis(scope, cx);
            return;
        }
        if let Some(scope) = self.deferred_scan_ready.take() {
            self.flow_after_scan_ready(scope, cx);
        }
    }

    /// Pause holds every completed batch unpublished: settle_run keeps
    /// them in the held buffer (the checkpoint/cache keep them on disk)
    /// and no page, filter or basket changes. Continue resumes the same
    /// analysis and only its natural finish publishes, once.
    pub fn pause_ai(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = &self.ai.active {
            self.ai.pause_on_finish = true;
            stop.store(true, Ordering::Relaxed);
            self.ai.status =
                tr!("正在暂停：已完成部分只存入缓存、不发布，等待当前请求结束…").into();
            cx.notify();
        }
    }
    /// Cancel additionally discards this run's unpublished results, so a
    /// first cancelled run never opens the advice views and an earlier
    /// complete publication stays exactly as it was.
    pub fn cancel_ai(&mut self, cx: &mut Context<Self>) {
        // Cancelling analysis also pauses the tour: no stale walk may
        // resume over the user's cancellation.
        self.pause_tours_manual();
        self.ai.pause_on_finish = false;
        self.ai.discard_on_finish = true;
        if let Some(stop) = &self.ai.active {
            stop.store(true, Ordering::Relaxed);
            self.ai.status =
                tr!("正在取消：本次结果不发布，已写入缓存的部分下次分析仍可复用…").into();
            cx.notify();
        }
    }

    /// Title-bar / per-item "Ask AI": one real model call through the
    /// already-configured account, sharing the current-drive context.
    /// Only directory-clue metadata is sent (paths, purpose, published
    /// basis) — never file contents — and the reply can only explain;
    /// it cannot check, delete or re-tier anything.
    pub fn ask_ai(&mut self, cx: &mut Context<Self>) {
        if self.ask_busy {
            return;
        }
        let question = self.ask_input.read(cx).value().trim().to_owned();
        if question.is_empty() {
            self.ask_answer = Some(tr!("先输入一个问题，例如：这份内容能清理吗？").into());
            cx.notify();
            return;
        }
        if self.ai.form.is_none() {
            self.open_ai(None, cx);
            return;
        }
        let config = match self.draft(cx) {
            Ok(c) => c,
            Err(e) => {
                self.ask_answer = Some(e);
                cx.notify();
                return;
            }
        };
        if config.api_key.is_empty() && config.provider != "custom" {
            self.ask_answer =
                Some(tr!("请先在 AI 面板填写密钥；本地扫描、分类和手动处理不需要 AI。").into());
            cx.notify();
            return;
        }
        let revision = self.ask_revision;
        let mut prompt = String::new();
        if let Some(path) = &self.ask_context {
            if let Some(group) = self.current_tour().and_then(|t| {
                t.groups
                    .iter()
                    .find(|g| g.items.iter().any(|e| &e.path == path))
            }) {
                prompt = tr!(
                    "用途：{}；依据：{}；影响：{}",
                    group.title,
                    group.reasons[path].0,
                    group.reasons[path].1
                );
            } else if let Some(e) = self.page.entries.iter().find(|e| &e.path == path) {
                prompt = tr!("类别：{} · {}", e.kind.label(), bytes(e.size));
            }
        }
        prompt.push_str(&tr!("问题：{}", question));
        let system = tr!(
            "你是本机磁盘清理助手。只能依据给出的目录线索与本地证据回答；证据不足时明确保留或待看，不得猜测软件已安装或文件已完整解压，不得要求用户上传文件正文，也不得声称能执行删除。回答简短易懂。"
        );
        self.ask_busy = true;
        self.ask_answer = None;
        let job = cx
            .background_executor()
            .spawn(async move { dashao_huo::ai_wire::complete(&config, system, &prompt) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.ask_revision != revision {
                    return;
                }
                this.ask_busy = false;
                match result {
                    Ok(reply) => {
                        this.ai.record(reply.input, reply.output);
                        this.ask_answer = Some(reply.text);
                    }
                    Err(e) => {
                        this.ask_answer = Some(format!("{}：{}", tr!("问 AI 失败"), e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Commit a natural publication's proactive walk without letting a stale
    /// A callback overwrite the user's newer B tour, explicit plan or open
    /// preview on the same drive. A result that cannot take focus is saved
    /// paused only when the drive has no existing tour, and that paused save
    /// is non-destructive to plan/preview state.
    pub(crate) fn publish_tour_result(
        &mut self,
        root: &Path,
        extra: &Page,
        run_generation: u64,
        cx: &mut Context<Self>,
    ) {
        let drive = self.tour_drive_root(root);
        let has_existing = self.tours.contains_key(&drive);
        let generation_ok = self.tour_generation == run_generation;
        let flow_ok = self.flow.publication_may_focus(root);
        let focus = generation_ok
            && flow_ok
            && self.page.path.starts_with(root)
            && matches!(self.panel, None | Some(Panel::Ai));
        if focus {
            self.start_tour_for(root, Some(extra), true, cx);
        } else if !has_existing {
            self.save_tour_paused(root, Some(extra), cx);
        }
        self.flow.publication_settled(root, focus);
        cx.notify();
    }

    pub fn identify_run(
        &mut self,
        mode: ai::RunMode,
        reuse: ai::Reuse,
        scope_root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.ai.active.is_some() {
            self.pause_ai(cx);
            return;
        }
        if mode == ai::RunMode::New {
            self.flow.cancel_pending();
        }
        // New uses the explicitly requested scope or the current page
        // (folder stays folder; only a drive root is whole-drive). Every
        // whole-drive request must be confirmed first, and Continue/Retry
        // stay locked to their original scope. No index build or network
        // call happens on the confirmation path.
        if mode == ai::RunMode::New && self.recognition_root().is_none() {
            return;
        }
        let checkpoint = self.checkpoint_scope();
        let root = match choose_run_scope(
            mode,
            scope_root.as_deref(),
            &self.page.path,
            &self.ai.origin,
            checkpoint.as_deref(),
            self.ai.whole_drive_armed.as_deref(),
        ) {
            ScopeChoice::Run(root) => root,
            ScopeChoice::ConfirmWholeDrive(root) => {
                if self.can_identify(&root) {
                    self.ai.whole_drive_confirm = Some((root, mode, reuse));
                    cx.notify();
                }
                return;
            }
            ScopeChoice::Unavailable => return,
        };
        // The confirmation token is one-shot: consume it even if the
        // checks below turn this start away, so it can never silently
        // authorize a later, separate whole-drive request.
        self.ai.whole_drive_armed = None;
        if !self.can_identify(&root) {
            return;
        }
        // An explicit run supersedes any slower published-cache restore
        // overlapping its scope, so the restore can never overwrite or
        // mix into the user's new result.
        self.ai.cancel_restoring(&root);
        let config = match self.draft(cx) {
            Ok(c) => c,
            Err(e) => {
                self.ai.status = e;
                cx.notify();
                return;
            }
        };
        if config.api_key.is_empty() && config.provider != "custom" {
            self.ai.status = tr!("请先输入密钥").into();
            cx.notify();
            return;
        }
        if let Err(e) = ai_wire::validate(&config) {
            self.ai.status = e;
            cx.notify();
            return;
        }
        let index = self.indexes.find_whole(&root);
        let needs_index = mode == ai::RunMode::New && index.is_none();
        let excluded = std::iter::once(&self.page)
            .chain(&self.cache)
            .flat_map(Page::manual_paths)
            .filter(|path| path.starts_with(&root))
            .cloned()
            .collect();
        let mut scope = ai::Scope {
            root: root.clone(),
            index,
            excluded,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        self.ai.discard_on_finish = false;
        self.ai.pause_on_finish = false;
        self.ai.status_open = false;
        self.ai.pending_detail_open = false;
        self.ai.whole_drive_confirm = None;
        self.ai.whole_drive_armed = None;
        self.ai.active = Some(stop.clone());
        self.ai.origin = root.clone();
        self.flow.analysis_started(root.clone());
        self.ai.progress = None;
        self.ai.status = if needs_index {
            tr!("正在准备全盘目录索引…")
        } else if mode == ai::RunMode::Continue {
            tr!("正在恢复缓存并继续未开始项…")
        } else if mode == ai::RunMode::RetryFailed {
            tr!("正在重试失败项…")
        } else {
            tr!("正在整理目录线索…")
        }
        .into();
        let keep = self.keep.clone();
        let meter = config.meter.clone();
        let disk = DriveUsage::disk(&root);
        enum JobMessage {
            Event(Event),
            Key {
                path: PathBuf,
                key: String,
                deep: Option<String>,
            },
            Indexed(Arc<scan::Index>),
            Finished {
                usage: Option<DriveUsage>,
                info: ai::CheckpointInfo,
            },
        }
        let (tx, rx) = mpsc::sync_channel(2048);
        std::thread::spawn(move || {
            match dashao_huo::legacy::correction_paths() {
                Ok(paths) => scope.excluded.extend(paths),
                Err(reason) => {
                    let _ = tx.send(JobMessage::Event(Event::Failed {
                        count: 0,
                        reason,
                        paths: Vec::new(),
                        entries: Vec::new(),
                        paid: false,
                        stamps: Vec::new(),
                    }));
                    let _ = tx.send(JobMessage::Finished {
                        usage: None,
                        info: ai::CheckpointInfo::default(),
                    });
                    return;
                }
            }
            if mode == ai::RunMode::New {
                match scan::recognition_index(&scope.root, scope.index.take(), &signal) {
                    Ok(Some(index)) if !signal.load(Ordering::Acquire) => {
                        if needs_index && tx.send(JobMessage::Indexed(index.clone())).is_err() {
                            return;
                        }
                        scope.index = Some(index);
                    }
                    Ok(_) => {
                        let _ = tx.send(JobMessage::Finished {
                            usage: None,
                            info: ai::CheckpointInfo::default(),
                        });
                        return;
                    }
                    Err(reason) => {
                        let _ = tx.send(JobMessage::Event(Event::Failed {
                            count: 0,
                            reason,
                            paths: Vec::new(),
                            entries: Vec::new(),
                            paid: false,
                            stamps: Vec::new(),
                        }));
                        let _ = tx.send(JobMessage::Finished {
                            usage: None,
                            info: ai::CheckpointInfo::default(),
                        });
                        return;
                    }
                }
            }
            let mut usage = DriveUsage::default();
            #[cfg(feature = "automation")]
            let mut trace = trace::Session::default();
            let info = ai::run_drive(
                &config,
                &keep,
                &signal,
                scope,
                mode,
                reuse,
                |event| {
                    #[cfg(feature = "automation")]
                    trace.observe(&event);
                    if let Event::Usage { input, output } = &event {
                        usage.input = usage.input.saturating_add(*input);
                        usage.output = usage.output.saturating_add(*output);
                    }
                    if tx.send(JobMessage::Event(event)).is_err() {
                        signal.store(true, Ordering::Relaxed);
                    }
                },
                |path, key, deep| {
                    let _ = tx.send(JobMessage::Key {
                        path: path.to_path_buf(),
                        key: key.to_owned(),
                        deep: deep.map(str::to_owned),
                    });
                },
            );
            usage.requests = config.meter.counts().0;
            #[cfg(feature = "automation")]
            if !signal.load(Ordering::Acquire) {
                let _ = trace.publish();
            }
            if usage.requests > 0
                && let Some(disk) = disk
            {
                let _ = usage.save(disk);
            }
            let _ = tx.send(JobMessage::Finished {
                usage: (usage.requests > 0).then_some(usage),
                info,
            });
        });
        let generation = self.tour_generation;
        cx.spawn(async move |this, cx| {
            let mut guide_entries=Vec::new();
            let mut pending_count = 0;
            // Results are buffered for the whole run and published once at
            // the end: browsing during analysis never reshuffles, and a
            // cancelled first run never opens the advice views.
            let mut run_updates: HashMap<PathBuf, ai::Decision> = HashMap::new();
            let mut run_pending: std::collections::HashSet<PathBuf> =
                std::collections::HashSet::new();
            let mut run_keys: HashMap<PathBuf, (String, Option<String>)> = HashMap::new();
            let mut tokens = 0u64;
            let mut refining = false;
            let mut error = String::new();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut events = Vec::new();
                let mut key_events = Vec::new();
                let mut indexed = None;
                let mut finished = false;
                let mut completed_usage = None;
                let mut completed_info = None;
                while events.len() < 2048 {
                    match rx.try_recv() {
                        Ok(JobMessage::Event(e)) => events.push(e),
                        Ok(JobMessage::Key { path, key, deep }) => {
                            key_events.push((path, key, deep));
                        }
                        Ok(JobMessage::Indexed(index)) => indexed = Some(index),
                        Ok(JobMessage::Finished { usage, info }) => {
                            completed_usage = usage;
                            completed_info = Some(info);
                            finished = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            error = tr!("识别任务意外中止").into();
                            finished = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                let had_key_events = !key_events.is_empty();
                if events.is_empty() && !had_key_events && indexed.is_none() && !finished {
                    continue;
                }
                if this
                    .update(cx, |this, cx| {
                        let cancelled = stop.load(Ordering::Acquire);
                        if !cancelled && let Some(index) = indexed {
                            if !this.recognition_scan_pending(&root)
                                && this.indexes.find_whole(&root).is_none()
                            {
                                this.indexes.remember(index);
                                this.findings.remove(&root);
                            }
                            this.ai.status = tr!("正在整理目录线索…").into();
                        }
                        for (path, key, deep) in key_events {
                            if !cancelled
                                && path.starts_with(&root)
                                && !this.keep.covers(&path)
                            {
                                run_keys.insert(path, (key, deep));
                            }
                        }
                        for e in events {
                            match e {
                                Event::Usage { input, output } => {
                                    this.ai.record(input, output);
                                    tokens = tokens.saturating_add(input).saturating_add(output);
                                }
                                Event::Identified {
                                    path,
                                    decision,
                                    entry,
                                    stamp,
                                    ..
                                } if !cancelled
                                    && path.starts_with(&root)
                                    && !this.keep.covers(&path) =>
                                {
                                    this.ai.observe_run_stamp(&path, stamp);
                                    if !decision.is_complete() {
                                        run_pending.insert(path.clone());
                                    }
                                    guide_entries.push(entry);
                                    run_updates.insert(path, decision);
                                }
                                Event::NotStarted {
                                    count,
                                    paths,
                                    entries,
                                    stamps,
                                    ..
                                } => {
                                    if !cancelled {
                                        for (index, entry) in entries.iter().enumerate() {
                                            if entry.path.starts_with(&root)
                                                && !this.keep.covers(&entry.path)
                                            {
                                                let stamp = match stamps.get(index) {
                                                    Some(stamp) => stamp.clone(),
                                                    None => Some(ObjectStamp::from_entry(entry)),
                                                };
                                                this.ai
                                                    .observe_run_stamp(&entry.path, stamp);
                                            }
                                        }
                                    }
                                    pending_count = count;
                                    run_pending.extend(paths);
                                }
                                Event::Failed {
                                    reason,
                                    paths,
                                    entries,
                                    stamps,
                                    ..
                                } => {
                                    if !cancelled {
                                        for (index, entry) in entries.iter().enumerate() {
                                            if entry.path.starts_with(&root)
                                                && !this.keep.covers(&entry.path)
                                            {
                                                let stamp = match stamps.get(index) {
                                                    Some(stamp) => stamp.clone(),
                                                    None => Some(ObjectStamp::from_entry(entry)),
                                                };
                                                this.ai
                                                    .observe_run_stamp(&entry.path, stamp);
                                            }
                                        }
                                    }
                                    run_pending.extend(paths);
                                    if error.is_empty() {
                                        error = reason;
                                    } else if !error.contains(&reason) && !error.contains('；') {
                                        error.push('；');
                                        error.push_str(&reason);
                                    }
                                }
                                Event::Refining { total } if !cancelled => {
                                    refining = true;
                                    this.ai.progress = Some((0, total));
                                    this.ai.status = tr!("深入识别  {} / {}", 0, total);
                                }
                                Event::Progress { done, total } if !cancelled => {
                                    this.ai.progress = Some((done, total));
                                    this.ai.status = if refining {
                                        tr!("深入识别  {} / {}", done, total)
                                    } else {
                                        tr!("识别进度  {} / {}", done, total)
                                    };
                                    this.ai.status.push_str(&tr!(
                                        " · 剩余 {} · {} Token",
                                        total.saturating_sub(done),
                                        tokens
                                    ));
                                }
                                _ => (),
                            }
                        }
                        if finished {
                            let (sent, received) = meter.counts();
                            if let (Some(disk), Some(usage)) = (disk, completed_usage) {
                                this.ai.by_disk.insert(disk, Some(usage));
                            }
                            if sent > 0
                                && let Some(form) = &mut this.ai.form
                            {
                                form.config.health = if received == sent {
                                    Health::Ok
                                } else {
                                    Health::Failed
                                };
                            }
                            this.ai.active = None;
                            this.ai.progress = None;
                            let info = completed_info.unwrap_or_default();
                            this.ai.checkpoint = Some((root.clone(), info.clone()));
                            // Unified publication only when a run finishes
                            // naturally. Pause holds this leg unpublished
                            // (settle_run keeps it buffered; browsing,
                            // filters and the basket are untouched);
                            // Cancel drops it; a partial or incomplete run
                            // stays held retryable and keeps any earlier
                            // complete publication untouched.
                            let mut settle = this.ai.settle_run(
                                &root,
                                std::mem::take(&mut run_updates),
                                std::mem::take(&mut run_pending),
                                std::mem::take(&mut run_keys),
                                info.total,
                            );
                            let partial_promoted = if matches!(&settle, Settle::NoComplete) {
                                if let Some((updates, pending, keys)) =
                                    this.ai.promote_partial_held(&root)
                                {
                                    settle = Settle::Published(updates, pending, keys);
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            let discard = matches!(&settle, Settle::Discarded);
                            let held = matches!(&settle, Settle::Held);
                            let retracted = this.ai.take_retracted();
                            if !retracted.is_empty() {
                                for page in
                                    std::iter::once(&mut this.page).chain(&mut this.cache)
                                {
                                    if scan::overlaps(&root, &page.path) {
                                        page.forget_decisions(&retracted);
                                    }
                                }
                            }
                            let mut published = false;
                            if let Settle::Published(updates, pending, keys) = &settle {
                                published = true;
                                // Persist the actual publication (complete
                                // decisions only, bounded) before pages show
                                // it; paused/cancelled/partial runs never
                                // reach this branch.
                                let publish_stamps = this.ai.stamps_for(updates);
                                ai::record_published_with_stamps(
                                    &root,
                                    updates,
                                    pending,
                                    keys,
                                    &publish_stamps,
                                );
                                for page in
                                    std::iter::once(&mut this.page).chain(&mut this.cache)
                                {
                                    if scan::overlaps(&root, &page.path) {
                                        // Paths this run left pending lose
                                        // any stale earlier decision before
                                        // the fresh results apply, so an
                                        // expired analysis never revives.
                                        page.forget_decisions(pending);
                                        let publish_page = page.path.starts_with(&root);
                                        page.apply_recognition_scoped(
                                            updates,
                                            &this.keep,
                                            publish_page,
                                        );
                                        if publish_page {
                                            page.set_ai_pending(pending.clone());
                                            page.mark_ai_analyzed();
                                        }
                                    }
                                }
                            }
                            if published {
                                // Proactive walk: a natural publication is
                                // the only trigger. Paused/cancelled/failed
                                // runs never start (or restart) a tour.
                                let mut extra=Page::new(root.clone());
                                extra.apply(scan::Update::Listed(std::mem::take(&mut guide_entries)));
                                extra.apply(scan::Update::Done);
                                extra.apply_recognition(&this.ai.decisions,&this.keep);
                                extra.set_ai_pending(this.ai.pending_paths.clone());
                                this.publish_tour_result(&root, &extra, generation, cx);
                            }
                            if !published {
                                match &settle {
                                    Settle::Held => this.flow.analysis_paused(&root),
                                    Settle::Discarded => this.flow.analysis_discarded(&root),
                                    Settle::NoComplete => this.flow.analysis_incomplete(
                                        &root,
                                        info.pending(),
                                        info.failed,
                                    ),
                                    Settle::Published(..) => {}
                                }
                            }
                            let unpublished = !discard && !held && !published;
                            let new_requests = info.identified.saturating_sub(info.cached);
                            let mut note = if discard {
                                tr!(
                                    "已取消 · 本次结果未发布（已识别 {} 项仅存入缓存，重新分析即可复用）",
                                    info.identified
                                )
                            } else if info.total == 0 && error.is_empty() {
                                tr!("没有需要识别的文件夹").to_owned()
                            } else if unpublished {
                                tr!(
                                    "无有效分析结果 · 未发布建议（已识别 {} 项，缓存复用 {}）",
                                    info.identified,
                                    info.cached
                                )
                            } else if held {
                                tr!(
                                    "已暂停 · 本次已完成 {} 项未发布（缓存复用 {} · 新请求 {}），继续未开始项后统一发布",
                                    info.identified,
                                    info.cached,
                                    new_requests
                                )
                            } else if partial_promoted {
                                tr!(
                                    "已识别 {} 项进入整理转盘（缓存复用 {} · 新请求 {}）",
                                    info.identified,
                                    info.cached,
                                    new_requests
                                )
                            } else {
                                tr!(
                                    "已识别 {} 项（缓存复用 {} · 新请求 {}）",
                                    info.identified,
                                    info.cached,
                                    new_requests
                                )
                            };
                            if !discard && info.failed > 0 {
                                note.push_str(&tr!(" · 失败 {} 项", info.failed));
                            }
                            if !discard && info.not_started > 0 {
                                note.push_str(&tr!(" · {} 项未开始", info.not_started));
                            }
                            if info.refined_identified > 0 || info.refined_failed > 0 {
                                note.push_str(&tr!(
                                    " · 补查子项 成功 {} · 失败 {}",
                                    info.refined_identified,
                                    info.refined_failed
                                ));
                            }
                            note.push_str(&tr!(" · {} 次请求 · {} Token", sent, tokens));
                            if !discard && (!error.is_empty() || info.last_error.is_some()) {
                                crate::diagnostics::record(crate::diagnostics::Fault::Recognition);
                                let reason = if error.is_empty() {
                                    info.last_error.clone().unwrap_or_default()
                                } else {
                                    error.clone()
                                };
                                if !reason.is_empty() && !note.contains(&reason) {
                                    note.push_str(&tr!("。{}", reason));
                                }
                            }
                            let _ = pending_count;
                            this.ai.discard_on_finish = false;
                            this.ai.status = format!("{} · {note}", root.display());
                            this.notify_briefly(
                                format!(
                                    "{} · {}",
                                    launch::name(&root),
                                    tr!("本次识别 · {} Token", tokens)
                                ),
                                cx,
                            );
                        }
                        cx.notify();
                    })
                    .is_err()
                    || finished
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod natural_test;

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn browsing_a_nested_folder_keeps_the_drive_as_the_recognition_root() {
        let root = Path::new(r"Q:\");
        let folder = Path::new(r"Q:\Work\Project");
        assert_eq!(drive_root(root), Some(root));
        assert_eq!(drive_root(folder), Some(root));
        assert_eq!(drive_root(Path::new(r"R:\Work")), Some(Path::new(r"R:\")));
        for path in ["", r"Q:relative", r"\\server\share\Work"] {
            assert_eq!(drive_root(Path::new(path)), None);
        }
    }

    #[::core::prelude::v1::test]
    fn refreshing_a_child_cancels_the_job_and_unpublishes_only_its_scope() {
        let mut state = Recognition::default();
        let root = PathBuf::from(r"Q:\");
        let other = PathBuf::from(r"R:\");
        let child = root.join("project");
        let signal = Arc::new(AtomicBool::new(false));
        state.active = Some(signal.clone());
        state.origin = root.clone();
        state
            .decisions
            .insert(child.clone(), ai::Decision::default());
        state.pending_paths.insert(child.clone());
        state.analyzed_scopes.push(root.clone());
        state.analyzed_scopes.push(other.clone());
        state.invalidate(&other.join("x"));
        assert!(!signal.load(Ordering::Acquire));
        assert_eq!(state.analyzed_scopes, vec![root.clone()]);
        state.invalidate(&root.join("project"));
        assert!(signal.load(Ordering::Acquire));
        assert!(!state.decisions.contains_key(&child));
        assert!(state.analyzed_scopes.is_empty());
    }
    #[::core::prelude::v1::test]
    fn unrelated_refresh_preserves_job_and_reopening_a_page_restores_its_own_results() {
        let origin = PathBuf::from(r"Q:\");
        let nested = origin.join("Examples");
        let path = nested.join("Workbench");
        let signal = Arc::new(AtomicBool::new(false));
        let mut job = Recognition {
            active: Some(signal.clone()),
            origin: origin.clone(),
            ..Default::default()
        };
        job.decisions.insert(
            path.clone(),
            ai::Decision {
                purpose: "工作文件".into(),
                advice: Some(Advice::Review),
                reason: "包含工程文件".into(),
                impact: "删除可能丢失源码".into(),
                ..Default::default()
            },
        );
        job.analyzed_scopes.push(origin.clone());
        let other = PathBuf::from(r"R:\");
        job.invalidate(&other);
        assert!(!signal.load(Ordering::Relaxed));
        let listed = |root: PathBuf| {
            let mut view = Page::new(root.clone());
            view.apply(Update::Listed(vec![model::Entry {
                name: "Workbench".into(),
                path: root.join("Workbench"),
                is_dir: true,
                size: 20,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            }]));
            view.apply(Update::Done);
            job.restore(&mut view, &KeepList::default());
            view
        };
        assert!(listed(other.clone()).purpose(0).is_none());
        let reopened = listed(nested.clone());
        assert!(reopened.ai_analyzed());
        assert_eq!(reopened.purpose(0).unwrap().0, "工作文件");
        assert!(!listed(other).ai_analyzed());
        job.invalidate(&nested);
        assert!(signal.load(Ordering::Relaxed));
        assert!(!job.decisions.contains_key(&path));
    }
    fn complete(purpose: &str) -> ai::Decision {
        ai::Decision {
            purpose: purpose.into(),
            advice: Some(Advice::Review),
            reason: "依据".into(),
            impact: "影响".into(),
            ..Default::default()
        }
    }
    fn listed_page(root: &Path, name: &str) -> Page {
        let mut view = Page::new(root.to_owned());
        view.apply(Update::Listed(vec![model::Entry {
            name: name.into(),
            path: root.join(name),
            is_dir: true,
            size: 20,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }]));
        view.apply(Update::Done);
        view
    }
    #[::core::prelude::v1::test]
    fn paused_leg_never_publishes_and_continue_publishes_once() {
        let root = PathBuf::from(r"Q:\");
        let a = root.join("甲");
        let b = root.join("乙");
        // First leg completes 甲, then the user pauses.
        let mut state = Recognition {
            pause_on_finish: true,
            ..Default::default()
        };
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("甲类"))]),
            std::collections::HashSet::from([b.clone()]),
            HashMap::new(),
            2,
        );
        assert!(matches!(settled, Settle::Held));
        assert!(!state.scope_published(&root));
        assert!(state.decisions.is_empty());
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert!(!view.ai_analyzed());
        // The held leg is invisible, but the local tier and its total
        // are already usable before any publication.
        assert_eq!(view.totals[&Filter::All], 20);
        assert!(view.purpose(0).is_none());
        assert!(view.decision(0).is_none());
        // Continue leg finishes 乙 naturally: one unified publication
        // carrying both legs, with nothing left pending.
        let settled = state.settle_run(
            &root,
            HashMap::from([(b.clone(), complete("乙类"))]),
            std::collections::HashSet::new(),
            HashMap::new(),
            2,
        );
        let Settle::Published(updates, pending, _) = settled else {
            panic!("natural finish must publish");
        };
        assert_eq!(updates.len(), 2);
        assert!(pending.is_empty());
        assert!(state.scope_published(&root));
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert!(view.ai_analyzed());
        assert_eq!(view.purpose(0).unwrap().0, "甲类");
        assert_eq!(view.decision(0).unwrap().purpose, "甲类");
    }
    #[::core::prelude::v1::test]
    fn cancel_and_all_fail_keep_the_prior_complete_view() {
        let root = PathBuf::from(r"Q:\");
        let a = root.join("甲");
        let b = root.join("乙");
        let mut state = Recognition::default();
        // Initial successful publication.
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), complete("旧甲"))]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Published(..)
        ));
        // Re-run paused with a different result: old view stays.
        state.pause_on_finish = true;
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), complete("新甲"))]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Held
        ));
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert_eq!(view.purpose(0).unwrap().0, "旧甲");
        // Cancel the continuation leg: still the old view.
        state.discard_on_finish = true;
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), complete("新甲"))]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Discarded
        ));
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert_eq!(view.purpose(0).unwrap().0, "旧甲");
        // All-fail re-run (no complete decision): still the old view.
        // The held pause result would merge here, so stop it first the way
        // a protection/config change does.
        state.stop();
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), ai::Decision::default())]),
                std::collections::HashSet::from([a.clone()]),
                HashMap::new(),
                1
            ),
            Settle::Discarded
        ));
        state.discard_on_finish = false;
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::new(),
                std::collections::HashSet::from([a.clone()]),
                HashMap::new(),
                1
            ),
            Settle::NoComplete
        ));
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert!(view.ai_analyzed());
        assert_eq!(view.purpose(0).unwrap().0, "旧甲");
        // A partial re-run (乙 fresh, 甲 pending) must not replace or
        // mix into the prior complete report; old publication stays intact
        // and the fresh results stay held retryable.
        let settled = state.settle_run(
            &root,
            HashMap::from([(b.clone(), complete("新乙"))]),
            std::collections::HashSet::from([a.clone()]),
            HashMap::new(),
            2,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert_eq!(state.decisions[&a].purpose, "旧甲");
        assert!(!state.decisions.contains_key(&b));
        assert!(state.pending_paths.is_empty());
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert!(view.ai_analyzed());
        assert_eq!(view.purpose(0).unwrap().0, "旧甲");
        assert!(!view.ai_pending(0));
        // Completing the same scope retry (甲 fresh, 乙 held from the
        // partial leg) publishes both once and clears pending.
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("新甲"))]),
            std::collections::HashSet::new(),
            HashMap::new(),
            2,
        );
        let Settle::Published(updates, pending, _) = settled else {
            panic!("completed retry must publish both");
        };
        assert_eq!(updates.len(), 2);
        assert!(pending.is_empty());
        assert_eq!(state.decisions[&a].purpose, "新甲");
        assert_eq!(state.decisions[&b].purpose, "新乙");
        assert!(state.pending_paths.is_empty());
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert_eq!(view.purpose(0).unwrap().0, "新甲");
    }
    fn listed_page_with(root: &Path, names: &[&str]) -> Page {
        let mut view = Page::new(root.to_owned());
        view.apply(Update::Listed(
            names
                .iter()
                .map(|name| model::Entry {
                    name: (*name).into(),
                    path: root.join(name),
                    is_dir: true,
                    size: 20,
                    complete: true,
                    modified: None,
                    kind: Kind::Other,
                    advice: Advice::Review,
                })
                .collect(),
        ));
        view.apply(Update::Done);
        view
    }
    #[::core::prelude::v1::test]
    fn first_partial_run_holds_thirteen_and_publishes_once_when_completed() {
        let root = PathBuf::from(r"Q:\");
        let names: Vec<String> = (1..=13).map(|i| format!("目录{i:02}")).collect();
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let paths: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
        let first_twelve: HashMap<PathBuf, ai::Decision> = paths[..12]
            .iter()
            .map(|path| (path.clone(), complete("可清理缓存")))
            .collect();
        let first_keys: HashMap<PathBuf, (String, Option<String>)> = paths[..12]
            .iter()
            .enumerate()
            .map(|(i, path)| (path.clone(), (format!("key-{i}"), None)))
            .collect();
        let last = paths[12].clone();
        let mut state = Recognition::default();
        // 12 complete + 1 failed (BATCH=12, PARALLEL=4 wave split) must
        // publish nothing, open nothing, and keep the failed path retryable.
        let settled = state.settle_run(
            &root,
            first_twelve.clone(),
            std::collections::HashSet::from([last.clone()]),
            first_keys.clone(),
            13,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert!(!state.scope_published(&root));
        assert!(state.decisions.is_empty());
        assert!(state.pending_paths.is_empty());
        assert!(state.analyzed_scopes.is_empty());
        let mut view = listed_page_with(&root, &name_refs);
        state.restore(&mut view, &KeepList::default());
        assert!(!view.ai_analyzed());
        for i in 0..paths.len() {
            assert!(view.decision(i).is_none());
            assert!(view.published_tier(i).is_none());
            assert!(!view.ai_pending(i));
        }
        // Retrying only the remaining item completes the same scope; the
        // held twelve merge with it and publish once, not just the last row.
        let settled = state.settle_run(
            &root,
            HashMap::from([(last.clone(), complete("可清理缓存"))]),
            std::collections::HashSet::new(),
            HashMap::from([(last.clone(), ("key-12".to_owned(), None))]),
            13,
        );
        let Settle::Published(updates, pending, published_keys) = settled else {
            panic!("full retry must publish all thirteen");
        };
        assert_eq!(updates.len(), 13);
        assert!(updates.contains_key(&last));
        assert!(pending.is_empty());
        assert_eq!(published_keys.len(), 13);
        assert_eq!(state.decisions.len(), 13);
        assert!(state.pending_paths.is_empty());
        assert!(state.scope_published(&root));
        let mut view = listed_page_with(&root, &name_refs);
        state.restore(&mut view, &KeepList::default());
        assert!(view.ai_analyzed());
        for i in 0..paths.len() {
            assert!(view.decision(i).is_some());
            assert!(view.published_tier(i).is_some());
            assert!(!view.ai_pending(i));
        }
    }
    #[::core::prelude::v1::test]
    fn partial_rerun_keeps_old_report_and_single_retry_never_mixes_it() {
        let root = PathBuf::from(r"Q:\");
        let a = root.join("甲");
        let b = root.join("乙");
        let mut state = Recognition::default();
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("旧甲")), (b.clone(), complete("旧乙"))]),
            std::collections::HashSet::new(),
            HashMap::from([
                (a.clone(), ("key-a".to_owned(), None)),
                (b.clone(), ("key-b".to_owned(), None)),
            ]),
            2,
        );
        assert!(matches!(settled, Settle::Published(..)));
        // Cancelled re-run: old complete report stays unchanged.
        state.discard_on_finish = true;
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), complete("新甲"))]),
                std::collections::HashSet::from([b.clone()]),
                HashMap::new(),
                2
            ),
            Settle::Discarded
        ));
        assert_eq!(state.decisions[&a].purpose, "旧甲");
        assert_eq!(state.decisions[&b].purpose, "旧乙");
        // A retry that reports only 乙 as complete cannot publish just that
        // one item or pass the old 甲 result off as the new complete report.
        let settled = state.settle_run(
            &root,
            HashMap::from([(b.clone(), complete("新乙"))]),
            std::collections::HashSet::new(),
            HashMap::from([(b.clone(), ("key-b2".to_owned(), None))]),
            2,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert_eq!(state.decisions[&a].purpose, "旧甲");
        assert_eq!(state.decisions[&b].purpose, "旧乙");
        assert!(state.pending_paths.is_empty());
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert_eq!(view.purpose(0).unwrap().0, "旧甲");
        // Once 甲 also arrives, held 乙 + fresh 甲 publish together as the
        // complete replacement (never just the last item).
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("新甲"))]),
            std::collections::HashSet::new(),
            HashMap::from([(a.clone(), ("key-a2".to_owned(), None))]),
            2,
        );
        let Settle::Published(updates, pending, keys) = settled else {
            panic!("completed replacement must publish both");
        };
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[&a].purpose, "新甲");
        assert_eq!(updates[&b].purpose, "新乙");
        assert!(pending.is_empty());
        assert_eq!(keys.len(), 2);
        assert_eq!(state.decisions[&a].purpose, "新甲");
        assert_eq!(state.decisions[&b].purpose, "新乙");
    }
    #[::core::prelude::v1::test]
    fn current_pending_overrides_older_held_complete_result() {
        let root = PathBuf::from(r"Q:\");
        let a = root.join("甲");
        let b = root.join("乙");
        let c = root.join("丙");
        let mut state = Recognition::default();
        // First leg: 甲 complete, 乙 pending, 丙 not started (total 3).
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("旧甲"))]),
            std::collections::HashSet::from([b.clone()]),
            HashMap::new(),
            3,
        );
        assert!(matches!(settled, Settle::NoComplete));
        // Next leg: 丙 completes, 甲 fails/pending again. The current
        // pending 甲 must override the older held complete 甲 instead of
        // letting that historical result look resolved.
        let settled = state.settle_run(
            &root,
            HashMap::from([(c.clone(), complete("新丙"))]),
            std::collections::HashSet::from([a.clone()]),
            HashMap::new(),
            3,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert!(!state.scope_published(&root));
        let held = state.held.as_ref().expect("partial results stay held");
        assert!(!held.decisions.contains_key(&a));
        assert!(held.decisions.contains_key(&c));
        assert!(held.pending.contains(&a));
        assert!(held.pending.contains(&b));
        // Retrying both outstanding paths completes the scope and publishes
        // all three together, clearing historical pending.
        let settled = state.settle_run(
            &root,
            HashMap::from([(a.clone(), complete("新甲")), (b.clone(), complete("新乙"))]),
            std::collections::HashSet::new(),
            HashMap::new(),
            3,
        );
        let Settle::Published(updates, pending, _) = settled else {
            panic!("completed scope must publish all three");
        };
        assert_eq!(updates.len(), 3);
        assert_eq!(
            updates
                .keys()
                .cloned()
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([a, b, c])
        );
        assert!(pending.is_empty());
        assert!(state.pending_paths.is_empty());
        assert_eq!(state.decisions.len(), 3);
    }
    #[::core::prelude::v1::test]
    fn zero_candidates_and_first_all_failure_publish_nothing() {
        let root = PathBuf::from(r"Q:\");
        let a = root.join("甲");
        let mut state = Recognition::default();
        // First all-failed run stays retryable with no publication.
        let settled = state.settle_run(
            &root,
            HashMap::new(),
            std::collections::HashSet::from([a.clone()]),
            HashMap::new(),
            1,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert!(!state.scope_published(&root));
        assert!(state.decisions.is_empty());
        assert!(state.pending_paths.is_empty());
        // A later complete run publishes once.
        assert!(matches!(
            state.settle_run(
                &root,
                HashMap::from([(a.clone(), complete("甲类"))]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Published(..)
        ));
        // Zero candidates must neither publish nor clear the prior report.
        let settled = state.settle_run(
            &root,
            HashMap::new(),
            std::collections::HashSet::new(),
            HashMap::new(),
            0,
        );
        assert!(matches!(settled, Settle::NoComplete));
        assert_eq!(state.decisions.len(), 1);
        assert_eq!(state.decisions[&a].purpose, "甲类");
        assert!(state.scope_published(&root));
        assert!(state.pending_paths.is_empty());
        let mut view = listed_page(&root, "甲");
        state.restore(&mut view, &KeepList::default());
        assert!(view.ai_analyzed());
        assert_eq!(view.purpose(0).unwrap().0, "甲类");
    }
    #[::core::prelude::v1::test]
    fn held_results_never_cross_scope_boundaries() {
        let drive = PathBuf::from(r"Q:\");
        let folder = drive.join("Work");
        let item = folder.join("甲");
        let mut state = Recognition {
            pause_on_finish: true,
            ..Default::default()
        };
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::from([(item.clone(), complete("夹内"))]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Held
        ));
        // A drive-scope finish must not absorb the folder's held result.
        let settled = state.settle_run(
            &drive,
            HashMap::from([(drive.join("乙"), complete("盘内"))]),
            std::collections::HashSet::new(),
            HashMap::new(),
            1,
        );
        let Settle::Published(updates, _, _) = settled else {
            panic!("drive run publishes");
        };
        assert!(!updates.contains_key(&item));
        assert!(state.scope_published(&folder));
        assert!(!state.scope_published(Path::new(r"R:\")));
        let mut parent = listed_page(&drive, "Work");
        state.restore(&mut parent, &KeepList::default());
        // The drive publication analyzes the parent page, but the
        // folder's held decision never leaks into it.
        assert!(parent.ai_analyzed());
        assert!(parent.decision(0).is_none());
    }
    #[::core::prelude::v1::test]
    fn run_scope_defaults_to_current_folder_and_locks_continue_scope() {
        let drive = Path::new(r"Q:\");
        let folder = Path::new(r"Q:\Work\Project");
        let origin = Path::new(r"Q:\Work");
        // Bare New inside a folder means that folder — never the drive.
        assert_eq!(
            choose_run_scope(ai::RunMode::New, None, folder, Path::new(""), None, None),
            ScopeChoice::Run(folder.to_owned())
        );
        // Bare New at the drive root asks for confirmation first.
        assert_eq!(
            choose_run_scope(ai::RunMode::New, None, drive, Path::new(""), None, None),
            ScopeChoice::ConfirmWholeDrive(drive.to_owned())
        );
        // The armed confirmation token lets exactly that request run.
        assert_eq!(
            choose_run_scope(
                ai::RunMode::New,
                Some(drive),
                drive,
                Path::new(""),
                None,
                Some(drive)
            ),
            ScopeChoice::Run(drive.to_owned())
        );
        // An explicit folder is never downgraded to a confirmation.
        assert_eq!(
            choose_run_scope(
                ai::RunMode::New,
                Some(folder),
                drive,
                Path::new(""),
                None,
                None
            ),
            ScopeChoice::Run(folder.to_owned())
        );
        // Continue/Retry lock the original scope even when the user
        // has browsed back to the drive root (the S26 failure mode):
        // the origin wins over the current page, and an explicitly
        // requested scope wins over the origin.
        assert_eq!(
            choose_run_scope(
                ai::RunMode::Continue,
                None,
                drive,
                origin,
                Some(drive),
                None
            ),
            ScopeChoice::Run(origin.to_owned())
        );
        assert_eq!(
            choose_run_scope(
                ai::RunMode::RetryFailed,
                Some(folder),
                drive,
                origin,
                Some(drive),
                None
            ),
            ScopeChoice::Run(folder.to_owned())
        );
        // No usable local scope: sample (empty) and UNC pages cannot
        // start a run, and a locked continuation without any recorded
        // scope stays unavailable instead of guessing the drive.
        assert_eq!(
            choose_run_scope(
                ai::RunMode::New,
                None,
                Path::new(""),
                Path::new(""),
                None,
                None
            ),
            ScopeChoice::Unavailable
        );
        assert_eq!(
            choose_run_scope(
                ai::RunMode::Continue,
                None,
                Path::new(r"\\server\share\Work"),
                Path::new(""),
                None,
                None
            ),
            ScopeChoice::Unavailable
        );
    }
    #[::core::prelude::v1::test]
    fn restored_scope_never_opens_its_parent_or_other_drives() {
        // Restart-recovery isolation at the Recognition layer: a
        // published folder scope reopens pages inside it, while the
        // parent page keeps the stored label gated (not analyzed)
        // and another drive sees nothing at all.
        let drive = PathBuf::from(r"Q:\");
        let folder = drive.join("Examples");
        let item = folder.join("Workbench");
        let mut state = Recognition::default();
        state.decisions.insert(item.clone(), complete("工作台"));
        state.decisions.insert(folder.clone(), complete("示例集"));
        state.analyzed_scopes.push(folder.clone());
        let mut inside = listed_page(&folder, "Workbench");
        state.restore(&mut inside, &KeepList::default());
        assert!(inside.ai_analyzed());
        assert_eq!(inside.purpose(0).unwrap().0, "工作台");
        let mut parent = listed_page(&drive, "Examples");
        state.restore(&mut parent, &KeepList::default());
        assert!(!parent.ai_analyzed());
        assert!(parent.purpose(0).is_none());
        let other = PathBuf::from(r"R:\");
        let mut foreign = listed_page(&other, "Examples");
        state.restore(&mut foreign, &KeepList::default());
        assert!(!foreign.ai_analyzed());
        assert!(foreign.purpose(0).is_none());
    }

    #[::core::prelude::v1::test]
    fn restore_filters_stale_file_stamps_and_keeps_unchanged_rows() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};
        let folder = PathBuf::from(r"Q:\Downloads");
        let old_time = UNIX_EPOCH + Duration::from_secs(1000);
        let new_time = old_time + Duration::from_secs(60);
        let unchanged = folder.join("same.zip");
        let replaced = folder.join("replaced.zip");
        let resized = folder.join("resized.msi");
        let retyped = folder.join("became_dir.exe");
        let decision = complete("下载文件");
        let file_entry =
            |path: &PathBuf, name: &str, is_dir: bool, size: u64, modified: Option<SystemTime>| {
                model::Entry {
                    name: name.into(),
                    path: path.clone(),
                    is_dir,
                    size,
                    complete: true,
                    modified,
                    kind: Kind::Other,
                    advice: Advice::Review,
                }
            };
        let mut state = Recognition::default();
        for path in [&unchanged, &replaced, &resized, &retyped] {
            let entry = file_entry(path, "old", false, 100, Some(old_time));
            state.decisions.insert(path.clone(), decision.clone());
            state
                .decision_stamps
                .insert(path.clone(), ObjectStamp::from_entry(&entry));
        }
        state.analyzed_scopes.push(folder.clone());
        let mut page = Page::new(folder.clone());
        page.apply(Update::Listed(vec![
            file_entry(&unchanged, "same.zip", false, 100, Some(old_time)),
            file_entry(&replaced, "replaced.zip", false, 100, Some(new_time)),
            file_entry(&resized, "resized.msi", false, 101, Some(old_time)),
            file_entry(&retyped, "became_dir.exe", true, 100, Some(old_time)),
        ]));
        page.apply(Update::Done);
        state.restore(&mut page, &KeepList::default());
        assert!(page.ai_analyzed());
        for (index, entry) in page.entries.iter().enumerate() {
            if entry.path == unchanged {
                assert_eq!(page.purpose(index).unwrap().0, "下载文件");
                assert!(page.published_tier(index).is_some());
            } else {
                assert!(page.decision(index).is_none(), "{:?}", entry.path);
                assert!(page.published_tier(index).is_none());
            }
        }
        // A page containing only a stale file must not open the analyzed view.
        let mut only = Page::new(folder.clone());
        only.apply(Update::Listed(vec![file_entry(
            &replaced,
            "replaced.zip",
            false,
            100,
            Some(new_time),
        )]));
        only.apply(Update::Done);
        state.restore(&mut only, &KeepList::default());
        assert!(!only.ai_analyzed());
        assert!(only.decision(0).is_none());
        assert!(only.published_tier(0).is_none());

        // Legacy decisions without local stamps: real scanned metadata is
        // rejected conservatively; synthetic timestamp-less rows keep legacy
        // behavior.
        let legacy = folder.join("legacy.zip");
        let mut legacy_state = Recognition::default();
        legacy_state
            .decisions
            .insert(legacy.clone(), decision.clone());
        legacy_state.analyzed_scopes.push(folder.clone());
        let mut scanned = Page::new(folder.clone());
        scanned.apply(Update::Listed(vec![file_entry(
            &legacy,
            "legacy.zip",
            false,
            100,
            Some(old_time),
        )]));
        scanned.apply(Update::Done);
        legacy_state.restore(&mut scanned, &KeepList::default());
        assert!(scanned.decision(0).is_none());
        let mut synthetic = Page::new(folder.clone());
        synthetic.apply(Update::Listed(vec![file_entry(
            &legacy,
            "legacy.zip",
            false,
            100,
            None,
        )]));
        synthetic.apply(Update::Done);
        legacy_state.restore(&mut synthetic, &KeepList::default());
        assert_eq!(synthetic.purpose(0).unwrap().0, "下载文件");
    }

    #[::core::prelude::v1::test]
    fn settle_retracts_changed_pending_decision_but_keeps_unchanged_partial_report() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};
        let folder = PathBuf::from(r"Q:\Downloads");
        let old_time = UNIX_EPOCH + Duration::from_secs(2000);
        let new_time = old_time + Duration::from_secs(60);
        let file = folder.join("setup.exe");
        let unchanged = folder.join("same.zip");
        let entry = |path: &PathBuf, modified: SystemTime| model::Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: path.clone(),
            is_dir: false,
            size: 100,
            complete: true,
            modified: Some(modified),
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let old_entry = entry(&file, old_time);
        let new_entry = entry(&file, new_time);
        let old_stamp = ObjectStamp::from_entry(&old_entry);
        let new_stamp = ObjectStamp::from_entry(&new_entry);
        let old = complete("旧判定");
        let mut state = Recognition::default();
        state.observe_run_stamp(&file, Some(old_stamp.clone()));
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::from([(file.clone(), old.clone())]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Published(..)
        ));
        assert!(state.decision_stamps.contains_key(&file));
        let mut page = Page::new(folder.clone());
        page.apply(Update::Listed(vec![old_entry]));
        page.apply(Update::Done);
        state.restore(&mut page, &KeepList::default());
        assert_eq!(page.purpose(0).unwrap().0, "旧判定");

        // Changed object still pending after a failed retry: the old decision
        // is retracted instead of masking the invalidated file.
        state.observe_run_stamp(&file, Some(new_stamp));
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::new(),
                std::collections::HashSet::from([file.clone()]),
                HashMap::new(),
                1
            ),
            Settle::NoComplete
        ));
        assert!(!state.decisions.contains_key(&file));
        assert!(state.take_retracted().contains(&file));
        let mut page = Page::new(folder.clone());
        page.apply(Update::Listed(vec![new_entry]));
        page.apply(Update::Done);
        state.restore(&mut page, &KeepList::default());
        assert!(page.decision(0).is_none());

        // Unchanged pending path keeps the prior complete report intact per
        // the partial-failure no-new-publication rule.
        let keep_entry = entry(&unchanged, old_time);
        let keep_stamp = ObjectStamp::from_entry(&keep_entry);
        let mut state = Recognition::default();
        state.observe_run_stamp(&unchanged, Some(keep_stamp.clone()));
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::from([(unchanged.clone(), old.clone())]),
                std::collections::HashSet::new(),
                HashMap::new(),
                1
            ),
            Settle::Published(..)
        ));
        state.observe_run_stamp(&unchanged, Some(keep_stamp));
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::new(),
                std::collections::HashSet::from([unchanged.clone()]),
                HashMap::new(),
                1
            ),
            Settle::NoComplete
        ));
        assert_eq!(state.decisions[&unchanged].purpose, "旧判定");
        assert!(state.take_retracted().is_empty());
        let mut page = Page::new(folder.clone());
        page.apply(Update::Listed(vec![keep_entry]));
        page.apply(Update::Done);
        state.restore(&mut page, &KeepList::default());
        assert_eq!(page.purpose(0).unwrap().0, "旧判定");
    }

    #[::core::prelude::v1::test]
    fn published_key_metadata_follows_held_legs_and_stays_in_scope() {
        let drive = PathBuf::from(r"Q:\");
        let folder = drive.join("Work");
        let a = folder.join("甲");
        let b = folder.join("乙");
        let keys =
            |path: &PathBuf, key: &str| HashMap::from([(path.clone(), (key.to_owned(), None))]);
        let mut state = Recognition {
            pause_on_finish: true,
            ..Default::default()
        };
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::from([(a.clone(), complete("甲类"))]),
                std::collections::HashSet::new(),
                keys(&a, "key-a"),
                2
            ),
            Settle::Held
        ));
        let settled = state.settle_run(
            &folder,
            HashMap::from([(b.clone(), complete("乙类"))]),
            std::collections::HashSet::new(),
            keys(&b, "key-b"),
            2,
        );
        let Settle::Published(_, _, published_keys) = settled else {
            panic!("natural finish publishes both legs");
        };
        assert_eq!(published_keys.len(), 2);
        assert_eq!(published_keys[&a].0, "key-a");
        assert_eq!(published_keys[&b].0, "key-b");

        // A held leg of another scope must not carry its keys (or its
        // decisions) into a drive publication.
        state.pause_on_finish = true;
        assert!(matches!(
            state.settle_run(
                &folder,
                HashMap::from([(a.clone(), complete("夹内"))]),
                std::collections::HashSet::new(),
                keys(&a, "key-folder"),
                1
            ),
            Settle::Held
        ));
        let settled = state.settle_run(
            &drive,
            HashMap::from([(drive.join("丙"), complete("盘内"))]),
            std::collections::HashSet::new(),
            keys(&drive.join("丙"), "key-drive"),
            1,
        );
        let Settle::Published(updates, _, published_keys) = settled else {
            panic!("drive publication must publish");
        };
        assert!(!updates.contains_key(&a));
        assert!(!published_keys.contains_key(&a));
        assert!(published_keys.contains_key(&drive.join("丙")));
    }
}
