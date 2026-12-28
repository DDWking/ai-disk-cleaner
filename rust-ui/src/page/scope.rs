//! One row per path. The first `direct` rows are the actual directory listing;
//! the rest are bounded, searchable findings, never additional disk usage.
use super::*;
use crate::basket::Basket;
use std::path::Path;

/// Volume-root identity for the batch scope guard (F3): the drive letter
/// for DOS paths, `server\share` for UNC paths, and the first segment for
/// sample roots. Visible rows of a `Page` normally all live under the
/// page's own root; anything outside that root is never batch-added.
fn batch_root(path: &Path) -> String {
    let mut raw = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(rest) = raw.strip_prefix(r"\\?\unc\") {
        raw = format!(r"\\{rest}");
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        raw = rest.to_string();
    }
    if let Some(rest) = raw.strip_prefix(r"\\") {
        rest.split('\\').take(2).collect::<Vec<_>>().join("\\")
    } else if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        raw[..2].to_string()
    } else {
        raw.split('\\').next().unwrap_or_default().to_string()
    }
}

#[derive(Default)]
pub(super) struct Inside {
    clean: u64,
    suggested: u64,
    /// Outermost Review branches below this folder (no Review ancestor
    /// between them and this row), with their summed folder sizes.
    review_items: usize,
    review_bytes: u64,
    mixed: bool,
}

impl Page {
    pub fn direct_count(&self) -> usize {
        self.direct
    }
    pub fn clean_inside(&self, i: usize) -> u64 {
        self.inside.get(&i).map_or(0, |s| s.clean)
    }
    pub fn suggested_inside(&self, i: usize) -> u64 {
        self.inside.get(&i).map_or(0, |s| s.suggested)
    }
    /// Tallest Clean/Suggested/Review hint stack among visible rows
    /// (0..=3), recorded by `project` for the uniform row height.
    pub fn max_hints(&self) -> u8 {
        self.max_hints
    }
    /// `(outermost Review branches, summed bytes)` below this folder.
    /// Counted separately from the Clean/Suggested capacities: a Review
    /// branch inside an actionable folder is still a distinct branch the
    /// user can enter, never folded into that folder's capacity hint.
    pub fn review_inside(&self, i: usize) -> (usize, u64) {
        self.inside
            .get(&i)
            .map_or((0, 0), |s| (s.review_items, s.review_bytes))
    }
    pub fn mixed_folder(&self, i: usize) -> bool {
        self.inside.get(&i).is_some_and(|s| s.mixed)
    }
    /// A row shown at this level only because descendants match the active
    /// Clean/Suggested filter. It can be entered but never selected or
    /// cleaned as a whole from this view.
    pub fn browse_only(&self, i: usize) -> bool {
        self.scope_only.contains(&i)
    }
    /// Toggle through the current view so a browse-only parent or a row
    /// already covered by a selected ancestor cannot be added from another
    /// level. Rows already in the basket can still be removed. Shares the
    /// same path identity and outermost-only accounting as the basket.
    pub fn toggle_entry(&self, i: usize, basket: &mut Basket, keep: &KeepList) {
        let Some(entry) = self.entries.get(i) else {
            return;
        };
        if !basket.contains(&entry.path) && (self.browse_only(i) || basket.covered(&entry.path)) {
            return;
        }
        basket.toggle(entry, keep);
    }
    /// Bytes this row contributes to its own displayed advice tier
    /// (residual after deeper rows claim their share). A folder's whole
    /// size may be larger when it contains subitems of other categories.
    pub fn category_bytes(&self, i: usize) -> u64 {
        self.residuals
            .get(i)
            .copied()
            .unwrap_or_else(|| self.entries.get(i).map_or(0, |e| e.size))
    }
    /// Scope-wide residual bytes for one advice tier, independent of the
    /// active kind facet and search query. Overview uses this so its
    /// cleanup entry always agrees with the cleanup list it opens.
    pub fn scope_advice_bytes(&self, advice: Advice) -> u64 {
        self.scope_advice.get(&advice).copied().unwrap_or(0)
    }
    // The folder remains locked for selection, recognition and cleanup. Only
    // its individual findings have an advice facet; the folder is for browsing.
    fn display_advice(&self, i: usize) -> Option<Advice> {
        let advice = self.entries[i].advice;
        (advice != Advice::Protected || !self.mixed_folder(i)).then_some(advice)
    }
    pub fn advice_label(&self, i: usize) -> &'static str {
        if self.browse_only(i) {
            return tr!("仅处理子项");
        }
        self.display_advice(i)
            .map_or_else(|| tr!("仅处理子项"), Advice::label)
    }
    fn summarize_inside(&mut self) {
        self.inside.clear();
        // Aggregate before filtering or sorting: hiding a sibling must not turn
        // a mixed folder back into a protected result. Each advice counts only
        // the outermost complete finding on a branch, never the folder total.
        for (&i, &parent) in &self.parents {
            let e = &self.entries[i];
            if !e.complete || e.size == 0 || !matches!(e.advice, Advice::Clean | Advice::Suggested)
            {
                continue;
            }
            let mut ancestor = Some(parent);
            while let Some(p) = ancestor {
                let folder = &self.entries[p];
                // Count the finding on the nearest folder row, then stop at
                // an actionable parent (Clean/Suggested): it owns its whole
                // subtree for this path scope, so ancestors above must not
                // count the same bytes again. The actionable row itself still
                // keeps the "contains cleanable/suggested" hint for its own
                // visible row.
                let actionable = folder.complete
                    && folder.size > 0
                    && matches!(folder.advice, Advice::Clean | Advice::Suggested);
                let summary = self.inside.entry(p).or_default();
                let bytes = if e.advice == Advice::Clean {
                    &mut summary.clean
                } else {
                    &mut summary.suggested
                };
                *bytes = bytes.saturating_add(e.size);
                if actionable {
                    break;
                }
                ancestor = self.parents.get(&p).copied();
            }
        }
        // Review branches: count each outermost Review finding once per
        // ancestor row. Unlike Clean/Suggested above, an actionable
        // ancestor does not own a Review descendant for this hint — the
        // branch stays reachable by entering the folder, so every
        // ancestor carries the count. A Review ancestor does stop the
        // count: the branch is that ancestor's own finding, already
        // counted there, and counting it again above would double it.
        let review_branches: Vec<usize> = self
            .parents
            .iter()
            .filter_map(|(&i, _)| {
                let e = &self.entries[i];
                (e.complete && e.size > 0 && e.advice == Advice::Review).then_some(i)
            })
            .collect();
        for i in review_branches {
            let nested = self
                .ancestors(i)
                .any(|p| p >= self.direct && self.entries[p].advice == Advice::Review);
            if nested {
                continue;
            }
            let bytes = self.entries[i].size;
            let chain: Vec<usize> = self.ancestors(i).collect();
            for p in chain {
                let summary = self.inside.entry(p).or_default();
                summary.review_items += 1;
                summary.review_bytes = summary.review_bytes.saturating_add(bytes);
            }
        }
        // An explicitly kept subtree has no eligible children. A kept sibling
        // can still lock its parent; preserve intrinsically protected paths.
        for (&i, summary) in &mut self.inside {
            let e = &self.entries[i];
            summary.mixed =
                e.advice == Advice::Protected && model::analyze(e).1 != Advice::Protected;
        }
    }
    pub fn decision(&self, i: usize) -> Option<&Decision> {
        let e = self.entries.get(i)?;
        if !self.ai_analyzed || !e.complete || self.imported.contains_key(&e.path) {
            return None;
        }
        self.purposes.get(&e.path)
    }
    /// In-place evidence detail for a file row whose containing directory
    /// has a complete published decision. This is intentionally not
    /// `decision(i)`/`published_tier(i)`: the model analyzed the directory,
    /// not this file, so the detail keeps its source identity and the file
    /// never inherits a cleanup tier from its parent.
    pub fn published_directory_evidence(&self, i: usize) -> Option<(&Path, &Decision)> {
        let e = self.entries.get(i)?;
        if e.is_dir
            || !e.complete
            || !self.ai_analyzed
            || self.ai_pending(i)
            || e.advice == Advice::Protected
            || self.imported.contains_key(&e.path)
            || self.purposes.contains_key(&e.path)
        {
            return None;
        }
        let mut parent = self.parents.get(&i).copied();
        while let Some(p) = parent {
            let Some(row) = self.entries.get(p) else {
                break;
            };
            if row.is_dir {
                if row.advice == Advice::Protected
                    || !row.complete
                    || self.ai_pending(p)
                    || self.imported.contains_key(&row.path)
                {
                    return None;
                }
                if self.published_tier(p).is_some()
                    && let Some(decision) = self.decision(p)
                    && decision.is_complete()
                    && !decision.purpose.trim().is_empty()
                {
                    return Some((&row.path, decision));
                }
            }
            parent = self.parents.get(&p).copied();
        }
        let root = self.root_evidence.as_ref().filter(|d| {
            d.is_complete()
                && !d.purpose.trim().is_empty()
                && !self.pending_ai.contains(&self.path)
                && !self.imported.contains_key(&self.path)
        })?;
        e.path
            .starts_with(&self.path)
            .then_some((self.path.as_path(), root))
    }
    pub(super) fn local(&self, i: usize) -> (Kind, Advice, &'static str) {
        let e = &self.entries[i];
        if self.stats.inside_application {
            return model::component();
        }
        let (kind, advice, reason) = match self.facts.get(&i) {
            Some(facts) => insight::classify(e, facts),
            None => model::analyze(e),
        };
        let kind = self
            .identities
            .get(&e.path)
            .map_or(kind, |role| role.kind());
        (kind, advice, reason)
    }
    pub(super) fn refresh_decisions(&mut self) {
        self.changed_decisions = false;
        // A prior AI projection is never local evidence. Preserve a newly
        // applied protection, but restore the original signature otherwise.
        for (i, (kind, advice)) in self.before_ai.drain() {
            let row = &mut self.entries[i];
            if row.advice != Advice::Protected
                || self.advice_sources.get(&i) == Some(&AdviceSource::AiReclassified)
            {
                row.kind = kind;
                row.advice = advice;
            }
        }
        self.advice_sources.clear();
        if self.sort == Sort::Kind {
            self.ordered_by = None;
        }
        if self.sample() {
            return;
        }
        // Publication gate: local rules supply ownership evidence, token-
        // saving merges and hard protection only. An ordinary row earns a
        // Clean/Suggested tier exclusively from a complete *published*
        // decision on itself or on a decided ancestor folder; anything
        // else (unanalyzed, failed, expired-and-restored-away, purpose-
        // only) displays as Review and contributes no cleanable capacity.
        // Manual checking stays available for every non-protected row.
        let decided: HashMap<PathBuf, Advice> = self
            .purposes
            .iter()
            .filter(|(_, d)| d.is_complete())
            .filter_map(|(p, d)| d.advice.map(|a| (p.clone(), a)))
            .collect();
        // A complete AI decision really reclassifies its object within the
        // allowed range (kind and tier, up or down), including parent
        // folders: flattened advice views, coverage masks, residual totals
        // and the basket's outermost-only accounting already keep a
        // flipped ancestor from double-counting or releasing descendants.
        // Hard local protections are never lowered: a row the local rules,
        // the merge (keep list / protected descendants) or the library
        // guard already lock stays Protected whatever the model returns.
        // Granting the green Clean tier additionally requires the local
        // regenerable signature; an AI `clean` without one is capped at
        // Suggested, mirroring the preflight re-check that would block it.
        // Manual (user) labels keep priority and are skipped entirely.
        for (i, e) in self.entries.iter_mut().enumerate() {
            if !e.complete || self.identities.get(&e.path).is_some_and(|r| r.python_env()) {
                continue;
            }
            // Manual (user) labels keep their local tier untouched.
            if self
                .imported
                .get(&e.path)
                .is_some_and(|label| label.source == Source::User)
            {
                continue;
            }
            let pending = self.pending_ai.contains(&e.path);
            let decision = self.purposes.get(&e.path);
            // A file can carry its own incomplete answer (for example a
            // purpose-only reply) without a pending-set echo. It was sent
            // to the model and is still unfinished, so it must not fall
            // back to a local suggestion or local-rule origin.
            let unfinished_file = !e.is_dir && decision.is_some_and(|d| !d.is_complete());
            // Own complete decision first, then the nearest decided
            // ancestor folder. Only directories may inherit a folder's
            // verdict; a model decision about a directory is never a
            // per-file verdict (files keep local advice and may show the
            // directory's evidence detail separately).
            let decided_advice = decision
                .filter(|d| d.is_complete())
                .and_then(|d| d.advice)
                .or_else(|| {
                    e.is_dir
                        .then(|| {
                            e.path
                                .ancestors()
                                .skip(1)
                                .find_map(|ancestor| decided.get(ancestor).copied())
                        })
                        .flatten()
                });
            if decision.is_some() || pending || decided_advice.is_some() {
                self.before_ai.insert(i, (e.kind, e.advice));
            }
            let local = e.advice;
            // Locked tiers keep their exact local value: Protected rows
            // (local rules, keep list, protected descendants) and
            // library-guarded rows (originals/backup/preview, whose local
            // facts-based tier is deliberately stricter/looser than the
            // path-only `analyze`) never take AI advice.
            let locked = local == Advice::Protected || model::library_guard(&e.path).is_some();
            // Record where the displayed tier comes from, mirroring the
            // merge branches below exactly: hard protection first, then
            // unfinished (pending), then a complete model decision
            // (confirmed / reclassified / locally capped at Suggested),
            // otherwise the untouched local tier. A purpose-only answer
            // reaches the last case: its label may be AI's, its tier is
            // still local.
            let source = if locked {
                AdviceSource::Protected
            } else if pending || unfinished_file {
                AdviceSource::Pending
            } else {
                match decided_advice {
                    Some(Advice::Clean) if local != Advice::Clean => AdviceSource::AiCapped,
                    Some(advice) if advice == local => AdviceSource::AiConfirmed,
                    Some(_) => AdviceSource::AiReclassified,
                    None if self.ai_analyzed && e.is_dir => AdviceSource::Pending,
                    None => AdviceSource::Local,
                }
            };
            self.advice_sources.insert(i, source);
            if locked {
                // Tier unchanged; kind/purpose labeling may still update.
            } else if pending || unfinished_file {
                // Failed, invalid, not-started or purpose-only in a
                // published run: failure is never presented as
                // cleanable. The row stays manually selectable.
                e.advice = Advice::Review;
            } else if let Some(decided_tier) = decided_advice {
                e.advice = match decided_tier {
                    Advice::Clean if local != Advice::Clean => Advice::Suggested,
                    tier => tier,
                };
            }
            if local != Advice::Protected
                && let Some(kind) = decision.and_then(|d| d.kind).filter(|k| *k != Kind::Other)
                && !self
                    .identities
                    .get(&e.path)
                    .is_some_and(|r| r.specific() || r.kind() == Kind::Cache)
            {
                e.kind = kind;
            }
        }
    }
    pub(super) fn index_parents(&mut self) {
        self.parents.clear();
        if self.entries.len() == self.direct {
            return;
        }
        let dirs: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_dir)
            .map(|(i, e)| (e.path.as_path(), i))
            .collect();
        for (i, e) in self.entries.iter().enumerate().skip(self.direct) {
            if let Some(parent) = e.path.ancestors().skip(1).find_map(|p| dirs.get(p)) {
                self.parents.insert(i, *parent);
            }
        }
    }
    pub(super) fn protect_parents(&mut self) {
        for &i in self.parents.keys() {
            if self.entries[i].advice != Advice::Protected {
                continue;
            }
            let mut child = i;
            while let Some(&parent) = self.parents.get(&child) {
                self.entries[parent].advice = Advice::Protected;
                child = parent;
            }
        }
    }
    pub(super) fn register(
        &mut self,
        lookup: &mut HashMap<PathBuf, usize>,
        e: Entry,
    ) -> Option<usize> {
        if let Some(&i) = lookup.get(&e.path) {
            return (self.entries[i].is_dir == e.is_dir).then_some(i);
        }
        if self.stats.inside_application {
            return None;
        }
        let mut relative = e.path.strip_prefix(&self.path).ok()?.iter();
        let top = self.path.join(relative.next()?);
        let top_index = *lookup.get(&top)?;
        if self
            .facts
            .get(&top_index)
            .is_some_and(|f| f.application(&top))
        {
            return None;
        }
        let parent = &self.entries[top_index];
        if !parent.is_dir || relative.next().is_none() || e.size > parent.size {
            return None;
        }
        let i = self.entries.len();
        lookup.insert(e.path.clone(), i);
        if e.is_dir {
            self.measured.insert(i);
        }
        self.entries.push(e);
        Some(i)
    }
    pub(super) fn merge_insights(&mut self, rows: Vec<(Entry, Facts)>, keep: &KeepList) {
        if self.sample() || rows.is_empty() {
            return;
        }
        let mut lookup: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.path.clone(), i))
            .collect();
        for (e, facts) in rows {
            if let Some(i) = self.register(&mut lookup, e) {
                self.facts.insert(i, facts);
                let (kind, advice, _) = self.local(i);
                let entry = &mut self.entries[i];
                entry.kind = kind;
                entry.advice = if keep.covers(&entry.path) {
                    Advice::Protected
                } else {
                    advice
                };
            }
        }
        self.indexed_len = self.entries.len();
        self.index_parents();
        self.protect_parents();
        self.ordered_by = None;
        self.needs_rebuild = true;
    }
    pub fn duplicates_checked(&self) -> bool {
        self.duplicates.is_some()
    }
    pub fn is_duplicate(&self, i: usize) -> bool {
        self.duplicate(i).is_some()
    }
    pub(super) fn clear_duplicates(&mut self) {
        let Some(hits) = self.duplicates.take() else {
            return;
        };
        // Only files were appended; existing rows and their indices stay stable.
        for (i, hit) in hits {
            self.entries[i].advice = hit.previous;
        }
        self.entries.truncate(self.indexed_len);
        self.parents.retain(|&i, _| i < self.indexed_len);
        self.ordered_by = None;
    }
    /// Only groups verified by the content checker belong here; sibling name
    /// hints alone never create a duplicate. Reuse current-level file rows.
    pub fn apply_duplicates(&mut self, groups: &[Vec<Entry>], keep: &KeepList) {
        if self.status != Status::Ready || self.sample() {
            return;
        }
        self.clear_shared();
        self.clear_duplicates();
        let mut hits = HashMap::new();
        if !self.stats.inside_application && !groups.is_empty() {
            let mut lookup: HashMap<_, _> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.path.clone(), i))
                .collect();
            for (number, group) in groups.iter().enumerate() {
                let group: Vec<_> = group
                    .iter()
                    .filter(|e| crate::duplicates::eligible_path(&e.path))
                    .collect();
                if group.len() < 2 {
                    continue;
                }
                // A stale or protected sibling must not turn the remaining
                // file into an apparent duplicate without a second copy.
                let mut paths = BTreeSet::new();
                let eligible = group.iter().all(|file| {
                    if file.is_dir
                        || !file.complete
                        || file.advice == Advice::Protected
                        || file.size != group[0].size
                        || !paths.insert(&file.path)
                        || keep.covers(&file.path)
                        || model::analyze(file).1 == Advice::Protected
                    {
                        return false;
                    }
                    if let Some(&i) = lookup.get(&file.path) {
                        let current = &self.entries[i];
                        return !current.is_dir
                            && current.complete
                            && current.advice != Advice::Protected
                            && current.size == file.size
                            && current.modified == file.modified
                            && !hits.contains_key(&i);
                    }
                    let Ok(relative) = file.path.strip_prefix(&self.path) else {
                        return false;
                    };
                    let mut components = relative.iter();
                    let Some(top) = components.next() else {
                        return false;
                    };
                    components.next().is_some()
                        && lookup.get(&self.path.join(top)).is_some_and(|&i| {
                            let parent = &self.entries[i];
                            parent.is_dir
                                && file.size <= parent.size
                                && !self
                                    .facts
                                    .get(&i)
                                    .is_some_and(|f| f.application(&parent.path))
                        })
                });
                if !eligible {
                    continue;
                }
                let reason = tr!("第 {} 组 · 内容相同，共 {} 份", number + 1, group.len());
                for &file in &group {
                    let Some(i) = self.register(&mut lookup, file.clone()) else {
                        continue;
                    };
                    let entry = &mut self.entries[i];
                    hits.insert(
                        i,
                        Duplicate {
                            group: number + 1,
                            copies: group.len(),
                            previous: entry.advice,
                            reason: reason.clone(),
                        },
                    );
                    entry.advice = Advice::Suggested;
                }
            }
            self.index_parents();
            self.ordered_by = None;
        }
        self.duplicates = Some(hits);
        self.rebuild();
    }
    fn matches_text(&self, i: usize, q: &str) -> bool {
        let e = &self.entries[i];
        let hit = |s: &str| s.contains(q) || s.to_lowercase().contains(q);
        hit(&e.name)
            || hit(&e.path.to_string_lossy())
            || hit(e.kind.label())
            // The displayed tier label is searchable at every scope state:
            // before analysis it is the local rule tier, after analysis it
            // may carry an AI decision. AI basis/impact text stays gated
            // by `decision()` (only a published scope exposes it).
            || (self.published_tier(i).is_some() && hit(self.advice_label(i)))
            || self.purpose(i).is_some_and(|(text, _)| hit(text))
            || self
                .decision(i)
                .is_some_and(|d| hit(&d.reason) || hit(d.impact_text()))
            || (self.published_tier(i).is_some() && hit(self.explanation(i)))
    }
    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parents.get(&i).copied(), |p| {
            self.parents.get(p).copied()
        })
    }
    pub(super) fn project(&mut self) {
        // Local-first: an advice filter is honored before any AI analysis
        // too. The tiers it shows are the local rule tiers (their source
        // is labelled per row); AI only reclassifies rows its published
        // run actually decided. Nothing here is preselected.
        self.totals.clear();
        self.summarize_inside();
        self.visible.clear();
        self.scope_only.clear();
        let query = self.query.trim().to_lowercase();
        let search = !query.is_empty();
        let matches: Vec<_> = if search {
            (0..self.entries.len())
                .map(|i| self.matches_text(i, &query))
                .collect()
        } else {
            vec![]
        };
        let (advice, kind) = match self.filter {
            Filter::All => (None, None),
            Filter::Advice(a) => (Some(a), None),
            Filter::Kind(k) => (None, Some(k)),
            Filter::Both(a, k) => (Some(a), Some(k)),
        };
        // Precompute one small coverage mask per entry in O(entries * depth).
        // Bit 0 Clean, bit 1 Suggested, bit 2 Review, bit 3 Protected.
        // An actionable Clean/Suggested ancestor owns its whole subtree; Review
        // and Protected only fold their own advice to keep independently
        // handleable caches visible inside mixed/protected containers.
        let bit = |a: Advice| match a {
            Advice::Clean => 1u8,
            Advice::Suggested => 2,
            Advice::Review => 4,
            Advice::Protected => 8,
        };
        let mut masks = vec![0u8; self.entries.len()];
        for (i, slot) in masks.iter_mut().enumerate().skip(self.direct) {
            let mut mask = 0u8;
            for p in self.ancestors(i) {
                if search && !matches[p] {
                    continue;
                }
                if let Some(parent_advice) = self.display_advice(p) {
                    mask |= match parent_advice {
                        Advice::Clean | Advice::Suggested => 0b0111,
                        other => bit(other),
                    };
                }
            }
            *slot = mask;
        }
        // Advice views list the scope's actual matching objects directly,
        // at any depth, with their source parent path -- the a408a05
        // semantics -- instead of forcing the user to drill folder by
        // folder from the drive root. The All view stays layered (direct
        // rows only). In an advice view a descendant is hidden only when
        // a same-tier ancestor shown by that same view already
        // represents it (see `covered_current` below): hiding it behind
        // a different-tier ancestor left its residual bytes in the facet
        // total with no list row to show for them. Residual totals still
        // partition every byte exactly once.
        // Residual partition: deepest rows claim their bytes first; each
        // ancestor keeps only what no registered descendant claimed. Real
        // directory sizes and the basket's outermost-selection dedup are
        // untouched — this only changes how facet totals are attributed.
        let residual = {
            let len = self.entries.len();
            let mut residual = vec![0u64; len];
            if len > self.direct {
                let mut depth = vec![0u32; len];
                let mut deepest = 0u32;
                for i in self.direct..len {
                    if let Some(&parent) = self.parents.get(&i) {
                        depth[i] = depth[parent] + 1;
                        deepest = deepest.max(depth[i]);
                    }
                }
                let mut claimed = vec![0u64; len];
                for level in (0..=deepest).rev() {
                    for i in 0..len {
                        if depth[i] != level || self.entries[i].size == 0 {
                            continue;
                        }
                        residual[i] = self.entries[i].size.saturating_sub(claimed[i]);
                        if let Some(&parent) = self.parents.get(&i) {
                            claimed[parent] = claimed[parent]
                                .saturating_add(self.entries[i].size)
                                .min(self.entries[parent].size);
                        }
                    }
                }
            } else {
                for (i, entry) in self.entries.iter().enumerate() {
                    residual[i] = entry.size;
                }
            }
            residual
        };
        // Advice facet totals are published unconditionally: before
        // analysis they are the local rule tiers' residual partition,
        // after analysis the published merge reclassifies rows and the
        // same partition follows. The four facets always sum to All.
        for a in Advice::ALL {
            self.totals.entry(Filter::Advice(a)).or_default();
        }
        for k in Kind::ALL {
            self.totals.entry(Filter::Kind(k)).or_default();
        }
        // The overview shows the current scope, not a hidden Files kind
        // facet or a query whose search box is not even on screen there.
        // Keep an unconditional scope-wide residual partition so its
        // "cleanable" number and the cleanup list it opens agree.
        self.scope_advice.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            if residual[i] > 0 {
                let n = self.scope_advice.entry(entry.advice).or_default();
                *n = n.saturating_add(residual[i]);
            }
        }
        let mut disk = self.stats.hidden_file_bytes;
        for &i in &self.order {
            let e = &self.entries[i];
            if i < self.direct {
                disk = disk.saturating_add(e.size);
            }
            if search && !matches[i] {
                continue;
            }
            let mask = masks[i];
            let covered_kind = |a: Advice| mask & (0b0011 | bit(a)) != 0;
            let covered_all = mask != 0;
            let displayed = self.display_advice(i);
            // A mixed folder (locked as a whole, actionable children
            // inside) has no tier of its own to display, but its
            // unclaimed remainder is counted in its Protected facet
            // total; the Protected view therefore lists the mixed
            // folder itself (labelled as handling children only)
            // beside its protected findings instead of showing a
            // nonzero total with an empty list. It stays locked: the
            // basket and preflight never accept it as one target.
            let advice_ok = advice.is_none()
                || advice == displayed
                || (self.mixed_folder(i) && advice == Some(e.advice));
            let kind_ok = kind.is_none_or(|k| k == e.kind);
            // Facet amounts answer "what would this tab show with the other facet held?"
            // Each entry contributes only its residual (see below), so with
            // complete data the four advice facets partition the All total
            // exactly: no byte is counted for both a parent and a child,
            // and a mixed parent's unclaimed remainder stays in its own
            // advice bucket instead of vanishing or double-counting.
            let a = Filter::Advice(e.advice);
            let k = Filter::Kind(e.kind);
            let count_a = kind_ok;
            let count_k = advice_ok;
            let covered_current = match self.filter {
                Filter::All => covered_all,
                // Kind/All keep the layered coverage masks: browsing one
                // real level at a time is the point of those views.
                Filter::Kind(_) => covered_kind(e.advice),
                Filter::Advice(_) | Filter::Both(..) => advice.is_some_and(|a| {
                    // Covered only by an ancestor this same view would
                    // show (same displayed tier, kind facet satisfied,
                    // and matching the search when searching). A
                    // different-tier ancestor is not a row here, so it
                    // must not hide this row: its residual bytes are in
                    // this facet's total and need a visible real object.
                    self.ancestors(i).any(|p| {
                        self.display_advice(p) == Some(a)
                            && kind.is_none_or(|k| k == self.entries[p].kind)
                            && (!search || matches[p])
                    })
                }),
            };
            let shown = advice_ok
                && kind_ok
                && (i < self.direct || search || self.filter != Filter::All)
                // Show verified files even under an already suggested folder.
                // Facet totals above still count the containing folder only once.
                && (!covered_current
                    || (advice == Some(Advice::Suggested) && self.is_duplicate(i)));
            if shown {
                self.visible.push(i);
            }
            if count_a && residual[i] > 0 {
                let n = self.totals.entry(a).or_default();
                *n = n.saturating_add(residual[i]);
            }
            if count_k && residual[i] > 0 {
                let n = self.totals.entry(k).or_default();
                *n = n.saturating_add(residual[i]);
            }
        }
        // Inside-hints are local arithmetic over the same rows, so they
        // are shown (and reserve row height) before any AI analysis too.
        self.max_hints = self
            .visible
            .iter()
            .map(|&i| {
                self.inside.get(&i).map_or(0, |s| {
                    u8::from(s.clean > 0) + u8::from(s.suggested > 0) + u8::from(s.review_items > 0)
                })
            })
            .max()
            .unwrap_or(0);
        self.totals.insert(Filter::All, disk);
        self.residuals = residual;
    }
    #[cfg(test)]
    pub(super) fn publish_test_caches(&mut self) {
        let rows: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                e.advice == Advice::Clean && self.decision(*i).is_none() && !self.ai_pending(*i)
            })
            .map(|(_, e)| e.path.clone())
            .collect();
        for path in rows {
            self.decided(
                path,
                Decision {
                    purpose: "Cache".into(),
                    advice: Some(Advice::Clean),
                    reason: "Regenerable".into(),
                    impact: "Rebuild".into(),
                    ..Default::default()
                },
            );
        }
        self.finish_batch();
    }
    pub fn published_tier(&self, i: usize) -> Option<Advice> {
        let e = self.entries.get(i)?;
        (e.complete
            && self.ai_analyzed()
            && !self.ai_pending(i)
            && matches!(
                self.advice_source(i),
                AdviceSource::AiConfirmed | AdviceSource::AiReclassified | AdviceSource::AiCapped
            )
            && self.decision(i).is_some_and(|d| d.is_complete()))
        .then_some(e.advice)
    }
    pub fn batch_clean(&self, basket: &mut Basket, keep: &KeepList) -> usize {
        // Only a published Clean decision can be batch-selected.
        // F2: a Clean ancestor of an already-picked descendant is skipped
        // (counted for user feedback) instead of expanding that single
        // pick to the whole parent; manual parent-row selection stays on
        // `toggle_entry`/`Basket::toggle` and is unchanged. F3: rows
        // outside this page's own volume root are never batch-added, so
        // a batch click cannot implicitly expand across drives/shares.
        // Returns the number of skipped ancestors of picked descendants.
        if self.status != Status::Ready {
            return 0;
        }
        let root = batch_root(&self.path);
        let mut skipped_ancestors = 0;
        for &i in &self.visible {
            let e = &self.entries[i];
            if self.published_tier(i) == Some(Advice::Clean)
                && e.complete
                && !self.browse_only(i)
                && (root.is_empty() || batch_root(&e.path) == root)
                && !basket.contains(&e.path)
                && !basket.covered(&e.path)
                && !basket.last_copy(&e.path)
            {
                if basket.has_picked_descendant(&e.path) {
                    skipped_ancestors += 1;
                    continue;
                }
                basket.add_for_batch(e, keep);
            }
        }
        skipped_ancestors
    }
    pub fn relative_parent(&self, i: usize) -> Option<&Path> {
        if i < self.direct {
            return None;
        }
        self.entries
            .get(i)?
            .path
            .parent()?
            .strip_prefix(&self.path)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(path: &str, size: u64) -> Entry {
        let path = PathBuf::from(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            is_dir: true,
            size,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }
    fn workspace() -> Page {
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/Studio", 100),
            folder("Q:/Other", 50),
        ]));
        p.apply(Update::Insights(vec![
            (
                folder("Q:/Studio/Browser/GPUCache/Code Cache", 12),
                Facts::default(),
            ),
            (folder("Q:/Studio/Browser/GPUCache", 30), Facts::default()),
            (folder("Q:/Other/GPUCache", 13), Facts::default()),
        ]));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        p
    }
    #[test]
    fn drill_down_counts_each_branch_once_and_never_preselects() {
        let mut p = workspace();
        let clean = Filter::Advice(Advice::Clean);
        assert_eq!(p.visible, vec![0, 1]);
        assert_eq!(p.totals[&Filter::All], 150);
        assert_eq!(p.totals[&clean], 43);
        assert_eq!(p.clean_inside(0), 30);
        let mut basket = Basket::default();
        let keep = KeepList::default();
        p.filter = p.filter.toggle(clean);
        p.rebuild();
        // Flattened advice view: the actual Clean objects at any depth,
        // with source paths, instead of only their direct parents.
        assert_eq!(p.visible, vec![3, 4]);
        assert_eq!(p.relative_parent(3), Some(Path::new("Studio/Browser")));
        assert_eq!(p.relative_parent(4), Some(Path::new("Other")));
        assert!(basket.is_empty());
        p.query = "browser".into();
        p.rebuild();
        assert_eq!(p.visible, vec![3]);
        assert_eq!(p.totals[&clean], 30);
        p.publish_test_caches();
        p.batch_clean(&mut basket, &keep);
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.bytes(), 30);
        assert_eq!(basket.len(), 1);
        p.query = "code cache".into();
        p.rebuild();
        assert_eq!(p.visible, vec![2]);
        // Already covered by the selected GPUCache parent: never double-added.
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.bytes(), 30);
    }
    #[test]
    fn batch_clean_never_expands_a_picked_child_to_its_parent_but_manual_parent_still_allowed() {
        // F2/F3 at the real Page call site: with u1 (400, unrelated) and
        // i1 (100, under D:\Downloads) already picked (500 total), the
        // explicit pick-clean batch must skip the Clean parent directory
        // (counted once for feedback) and must never add the foreign-root
        // E: row, while a direct manual click on the parent row still
        // legitimately selects it (630).
        let file = |path: &str, size: u64| {
            let mut e = folder(path, size);
            e.is_dir = false;
            e
        };
        let mut p = Page::new(PathBuf::from("D:\\"));
        p.apply(Update::Listed(vec![
            file(r"D:\Videos\movie.mkv", 400),
            file(r"D:\Downloads\setup.zip", 100),
            folder(r"D:\Downloads", 230),
            file(r"E:\Downloads\setup.zip", 999),
        ]));
        p.apply(Update::Done);
        for e in &mut p.entries {
            e.advice = Advice::Clean;
        }
        p.decided(
            p.entries[2].path.clone(),
            Decision {
                purpose: "cache".into(),
                kind: Some(Kind::Cache),
                advice: Some(Advice::Clean),
                reason: "test".into(),
                impact: "test".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        let keep = KeepList::default();
        let mut basket = Basket::default();
        p.toggle_entry(0, &mut basket, &keep);
        p.toggle_entry(1, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (2, 500));
        let skipped = p.batch_clean(&mut basket, &keep);
        assert_eq!(skipped, 1);
        assert_eq!((basket.len(), basket.bytes()), (2, 500));
        assert!(!basket.contains(Path::new(r"D:\Downloads")));
        assert!(!basket.contains(Path::new(r"E:\Downloads\setup.zip")));
        // Manual parent-row selection semantics are unchanged.
        p.toggle_entry(2, &mut basket, &keep);
        assert!(basket.contains(Path::new(r"D:\Downloads")));
        assert_eq!(basket.bytes(), 630);
    }
    #[test]
    fn verified_files_are_individually_visible_without_double_counting_their_directory() {
        use crate::duplicates::{MIN_SIZE, find};
        use std::{fs, sync::atomic::AtomicBool};
        let root = std::env::temp_dir().join(format!("page-duplicates-{}", std::process::id()));
        let sub = root.join("Videos");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&sub).unwrap();
        let original = root.join("one.mp4");
        let copy = sub.join("two.mp4");
        for path in [&original, &copy] {
            fs::File::create(path).unwrap().set_len(MIN_SIZE).unwrap();
        }
        let keep = KeepList::default();
        let groups = find(&root, &keep, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(groups.len(), 1);
        let direct = groups[0]
            .iter()
            .find(|e| e.path == original)
            .unwrap()
            .clone();
        let rows = vec![folder(sub.to_str().unwrap(), MIN_SIZE), direct];
        let mut p = Page::new(root.clone());
        p.apply(Update::Listed(rows.clone()));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        let before = p.entries[1].advice;
        assert_eq!(p.entries[0].advice, Advice::Suggested);
        let suggested = Filter::Advice(Advice::Suggested);
        p.filter = suggested;
        for _ in 0..2 {
            p.apply_duplicates(&groups, &keep);
            assert!(p.duplicates_checked());
            // Flattened: the Suggested folder and both verified copies
            // (direct and nested) are real rows; totals count each byte
            // once via the residual partition.
            assert_eq!(p.visible.len(), 3);
            assert!(p.visible.contains(&0) && p.visible.contains(&1) && p.visible.contains(&2));
            assert_eq!(p.entries.len(), 3);
            assert_eq!(p.totals[&Filter::All], MIN_SIZE * 2);
            assert_eq!(p.totals[&suggested], MIN_SIZE * 2);
            assert_eq!(p.relative_parent(2), Some(Path::new("Videos")));
            for i in [1, 2] {
                assert!(p.is_duplicate(i));
                assert_eq!(p.purpose(i).unwrap().0, tr!("重复文件"));
                assert_eq!(p.explanation(i), tr!("第 {} 组 · 内容相同，共 {} 份", 1, 2));
            }
        }
        p.filter = Filter::Both(Advice::Suggested, Kind::Media);
        p.rebuild();
        assert_eq!(p.visible.len(), 3);
        assert_eq!(p.totals[&Filter::Kind(Kind::Media)], MIN_SIZE * 2);
        p.query = tr!("重复文件").into();
        p.relocalize();
        assert_eq!(p.visible.len(), 2);
        assert_eq!(p.totals[&suggested], MIN_SIZE * 2);
        let mut basket = Basket::default();
        p.batch_clean(&mut basket, &keep);
        assert!(basket.is_empty());
        p.query.clear();
        p.filter = Filter::All;
        p.rebuild();
        assert_eq!(p.visible.len(), 2);
        p.apply_duplicates(&[], &keep);
        assert!(p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.entries[1].advice, before);
        assert!(!p.is_duplicate(1));
        p.apply_duplicates(&groups, &keep);
        p.refresh_protection(&keep);
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        p.apply_duplicates(&groups, &keep);
        p.apply(Update::Listed(rows));
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries.len(), 2);
        fs::remove_file(original).unwrap();
        fs::remove_file(copy).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn protected_or_changed_file_invalidates_the_group() {
        let mut p = workspace();
        let file = |path| Entry {
            is_dir: false,
            ..folder(path, 10)
        };
        let group = vec![file("Q:/Studio/a.txt"), file("Q:/Other/b.txt")];
        let config =
            std::env::temp_dir().join(format!("duplicates-keep-{}.json", std::process::id()));
        std::fs::write(&config, r#"[{"Path":"Q:\\Studio\\a.txt"}]"#).unwrap();
        let keep = KeepList::open(config.clone()).unwrap();
        std::fs::remove_file(config).unwrap();
        p.apply_duplicates(std::slice::from_ref(&group), &keep);
        assert!(p.duplicates.as_ref().unwrap().is_empty());
        p.apply_duplicates(std::slice::from_ref(&group), &KeepList::default());
        assert_eq!(p.duplicates.as_ref().unwrap().len(), 2);
        p.refresh_protection(&keep);
        assert!(!p.duplicates_checked());
        assert_eq!(p.entries[0].advice, Advice::Protected);
        let mut stale = group[0].clone();
        stale.size += 1;
        let mut page = Page::new(PathBuf::from("Q:/Studio"));
        page.apply(Update::Listed(vec![stale, file("Q:/Studio/b.txt")]));
        page.apply(Update::Done);
        page.apply_duplicates(
            &[vec![group[0].clone(), file("Q:/Studio/b.txt")]],
            &KeepList::default(),
        );
        assert!(!page.is_duplicate(1));
    }
    #[test]
    fn nested_insights_recheck_incomplete_rows_and_protect_parents() {
        let mut p = workspace();
        let mut protected = folder("Q:/Studio/App/GPUCache", 14);
        protected.complete = false;
        p.apply(Update::Insights(vec![(protected, Facts::default())]));
        p.finish_batch();
        assert_eq!(p.entries.last().unwrap().advice, Advice::Review);
        let guard = folder("Q:/Studio/.codex", 14);
        p.apply(Update::Insights(vec![(guard, Facts::default())]));
        p.finish_batch();
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.clean_inside(0), 30);
    }
    #[test]
    fn mixed_folders_show_real_children_without_unlocking_or_counting_the_parent() {
        let mut p = workspace();
        let guard = folder("Q:/Studio/.git", 7);
        let downloads = folder("Q:/Studio/Downloads", 24);
        p.apply(Update::Insights(vec![
            (guard, Facts::default()),
            (downloads, Facts::default()),
            (folder("Q:/Studio/Downloads/backup", 8), Facts::default()),
        ]));
        p.finish_batch();
        let protected = Filter::Advice(Advice::Protected);
        let suggested = Filter::Advice(Advice::Suggested);
        let clean = Filter::Advice(Advice::Clean);
        assert_eq!(p.visible, [0, 1]);
        assert!(p.mixed_folder(0));
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.clean_inside(0), 30);
        assert_eq!(p.suggested_inside(0), 24);
        // Residual partition: .git keeps its own 7 Protected bytes and the
        // mixed Studio parent keeps its unclaimed remainder (39) in the
        // same bucket, so the four facets sum to the All total exactly.
        assert_eq!(p.totals[&protected], 46);
        assert_eq!(p.totals[&suggested], 24);
        assert_eq!(p.totals[&clean], 43);
        assert_eq!(p.totals[&Filter::All], 150);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            150
        );
        let mut basket = Basket::default();
        basket.toggle(&p.entries[0], &KeepList::default());
        assert!(basket.is_empty());
        p.filter = protected;
        p.rebuild();
        // The mixed folder lists beside its protected finding: its
        // unclaimed remainder is inside the Protected total, and the
        // row is labelled as handling children only (never locked-open).
        assert_eq!(p.visible, [0, 5]);
        assert_eq!(p.advice_label(0), tr!("仅处理子项"));
        // Pin the kind facet so this segment holds regardless of the
        // local kind the rules assign to a `.git` folder.
        p.entries[5].kind = Kind::Apps;
        p.entries[0].kind = Kind::Other;
        p.filter = protected.toggle(Filter::Kind(p.entries[5].kind));
        p.query = "studio".into();
        p.rebuild();
        assert_eq!(p.visible, [5]);
        assert_eq!(p.totals[&protected], 7);
        p.filter = suggested;
        p.rebuild();
        assert_eq!(p.visible, [6]);
        p.query = "backup".into();
        p.rebuild();
        assert_eq!(p.visible, [7]);
        assert_eq!(p.totals[&suggested], 8);
        assert_eq!(p.suggested_inside(0), 24);
    }
    #[test]
    fn protected_system_and_explicitly_kept_folders_stay_in_protection() {
        let mut p = workspace();
        let config = std::env::temp_dir().join(format!("mixed-keep-{}.json", std::process::id()));
        let contents = serde_json::json!([
            {"Path": "Q:/Studio"},
            {"Path": "Q:/Other/personal"}
        ]);
        std::fs::write(&config, contents.to_string()).unwrap();
        let keep = KeepList::open(config.clone()).unwrap();
        std::fs::remove_file(config).unwrap();
        p.filter = Filter::Advice(Advice::Protected);
        p.refresh_protection(&keep);
        // Both locked containers keep their unclaimed Protected remainder:
        // kept Studio (whole subtree locked) and mixed Other (kept personal
        // child, actionable GPUCache child). Neither is selectable as a whole.
        assert_eq!(p.visible, [0, 1]);
        // Kept Studio's whole subtree is locked, so it shows as plain
        // Protected; mixed Other lists as children-only and stays locked.
        assert_eq!(p.advice_label(0), Advice::Protected.label());
        assert_eq!(p.advice_label(1), tr!("仅处理子项"));
        let mut locked = Basket::default();
        p.toggle_entry(0, &mut locked, &keep);
        p.toggle_entry(1, &mut locked, &keep);
        assert!(locked.is_empty());
        assert_eq!(p.clean_inside(0), 0);
        assert!(p.mixed_folder(1));
        assert_eq!(p.clean_inside(1), 13);
        // Kept Studio contributes its full 100 to Protected and the mixed
        // Other parent its 37-byte residual; Clean keeps the 13-byte child,
        // so the facets still partition the 150-byte All total.
        assert_eq!(p.totals[&p.filter], 137);
        assert_eq!(
            p.totals[&p.filter] + p.totals[&Filter::Advice(Advice::Clean)],
            p.totals[&Filter::All]
        );
        p.refresh_protection(&KeepList::default());
        assert!(!p.mixed_folder(1));
        assert!(p.visible.is_empty());
        p.apply(Update::Listed(vec![folder("Q:/Users", 50)]));
        p.apply(Update::Insights(vec![(
            folder("Q:/Users/Example/GPUCache", 12),
            Facts::default(),
        )]));
        p.apply(Update::Done);
        assert_eq!(p.visible, [0]);
        assert!(!p.mixed_folder(0));
        assert_eq!(p.clean_inside(0), 12);
    }
    #[test]
    fn decisions_reclassify_objects_but_never_lower_hard_protection() {
        let mut p = workspace();
        let kind = Filter::Kind(Kind::Games);
        let suggested = Filter::Advice(Advice::Suggested);
        p.filter = kind.toggle(suggested);
        p.rebuild();
        assert!(p.visible.is_empty());
        // A complete AI decision really reclassifies its object, parent
        // folders included: kind and tier (here Review -> Suggested with
        // a kind change) come from the model within the allowed range.
        // Coverage masks + residual totals keep descendants from being
        // double-counted after the flip.
        let path = p.entries[0].path.clone();
        p.decided(
            path.clone(),
            Decision {
                purpose: "游戏资源".into(),
                kind: Some(Kind::Games),
                advice: Some(Advice::Suggested),
                reason: "内容分布".into(),
                impact: "可能含有存档".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[0].kind, Kind::Games);
        assert_eq!(p.entries[0].advice, Advice::Suggested);
        assert_eq!(p.visible, vec![0]);
        assert_eq!(p.purpose(0).unwrap().0, "游戏资源");
        assert_eq!(p.filter.toggle(suggested), kind);
        assert_eq!(p.filter.toggle(kind), suggested);
        p.filter = Filter::All;
        for term in ["游戏资源", "内容分布", "存档"] {
            p.query = term.into();
            p.rebuild();
            assert_eq!(p.visible, vec![0]);
        }
        p.query.clear();
        // AI `clean` without the local regenerable signature is capped at
        // Suggested: the model can downgrade any tier and upgrade to
        // Suggested, but granting the green tier stays a local decision
        // (and preflight re-checks it independently).
        p.decided(
            path,
            Decision {
                purpose: "测试缓存".into(),
                advice: Some(Advice::Clean),
                reason: "看起来可以重新生成".into(),
                impact: "可能需要重新下载".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[0].advice, Advice::Suggested);
        // Same cap on a leaf row, and a complete Suggested decision
        // applies its kind as well.
        p.apply(Update::Insights(vec![(
            folder("Q:/Studio/UnknownFolder", 24),
            Facts::default(),
        )]));
        p.finish_batch();
        let leaf = p.entries.len() - 1;
        assert_eq!(p.entries[leaf].advice, Advice::Review);
        let leaf_path = p.entries[leaf].path.clone();
        p.decided(
            leaf_path.clone(),
            Decision {
                purpose: "测试".into(),
                advice: Some(Advice::Clean),
                reason: "看起来可以重新生成".into(),
                impact: "可能需要重新下载".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[leaf].advice, Advice::Suggested);
        p.decided(
            leaf_path,
            Decision {
                purpose: "测试".into(),
                kind: Some(Kind::Games),
                advice: Some(Advice::Suggested),
                reason: "包含游戏资源".into(),
                impact: "整理前核对存档".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[leaf].kind, Kind::Games);
        assert_eq!(p.entries[leaf].advice, Advice::Suggested);
        // A pending (failed/incomplete) object is never presented as
        // cleanable: a locally-Clean row demotes to Review while pending.
        let cache_leaf = 3; // Q:/Studio/Browser/GPUCache, locally Clean
        assert_eq!(p.entries[cache_leaf].advice, Advice::Clean);
        p.set_ai_pending([p.entries[cache_leaf].path.clone()].into());
        assert!(p.ai_pending(cache_leaf));
        assert_eq!(p.entries[cache_leaf].advice, Advice::Review);
        p.set_ai_pending(Default::default());
        assert_eq!(p.entries[cache_leaf].advice, Advice::Clean);
    }

    #[test]
    fn review_parent_and_suggested_children_partition_without_double_counting() {
        // Mirrors the security-course page: a Review parent whose complete
        // size already contains Suggested chapter children. The four
        // facets must sum to All exactly — children keep their tier, the
        // parent keeps only its residual, nothing is truncated away.
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![folder("Q:/SecurityPlus", 100)]));
        p.apply(Update::Insights(vec![
            (folder("Q:/SecurityPlus/01 - Intro", 30), Facts::default()),
            (folder("Q:/SecurityPlus/02 - Core", 40), Facts::default()),
        ]));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        p.entries[1].advice = Advice::Suggested;
        p.entries[2].advice = Advice::Suggested;
        p.rebuild();
        assert_eq!(p.entries[0].advice, Advice::Review);
        assert_eq!(p.totals[&Filter::Advice(Advice::Suggested)], 70);
        assert_eq!(p.totals[&Filter::Advice(Advice::Review)], 30);
        assert_eq!(p.totals[&Filter::All], 100);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            p.totals[&Filter::All]
        );
        // Real directory size is untouched. Under Suggested (analyzed
        // scope) the chapter objects themselves list directly with their
        // source parent; the Review parent is not a Suggested row here.
        assert_eq!(p.entries[0].size, 100);
        p.filter = Filter::Advice(Advice::Suggested);
        p.rebuild();
        assert_eq!(p.visible, [2, 1]);
        assert!(!p.browse_only(1) && !p.browse_only(2));
        assert_eq!(p.relative_parent(1), Some(Path::new("SecurityPlus")));
        assert_eq!(p.suggested_inside(0), 70);
        let mut basket = Basket::default();
        p.toggle_entry(1, &mut basket, &KeepList::default());
        assert_eq!((basket.len(), basket.bytes()), (1, 30));
        // Selecting the parent afterwards replaces (never adds to) the
        // covered chapter: outermost-only accounting holds.
        p.toggle_entry(0, &mut basket, &KeepList::default());
        assert_eq!(basket.bytes(), 100);
    }

    #[test]
    fn library_originals_cannot_enter_the_basket_or_take_ai_advice() {
        let mut p = Page::new(PathBuf::from("D:/"));
        let mut original = folder("D:/素材库/.bf/.recycle/IMG_0001.CR3", 200);
        original.is_dir = false;
        original.name = "IMG_0001.CR3".into();
        let preview = folder("D:/素材库/.bf/.preview", 80);
        p.apply(Update::Listed(vec![folder("D:/素材库", 280)]));
        p.apply(Update::Insights(vec![
            (original.clone(), Facts::default()),
            (preview, Facts::default()),
        ]));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        // Even a stale Suggested MP4/CR3 row is locked by the path guard.
        let cr3 = p.entries[1].clone();
        assert_eq!(cr3.advice, Advice::Protected);
        let mut stale = cr3.clone();
        stale.advice = Advice::Suggested;
        let mut basket = Basket::default();
        basket.toggle(&stale, &KeepList::default());
        assert!(basket.is_empty());
        // Preview folders are capped at Review locally, and an AI decision
        // (even a cached/restored one) cannot upgrade them to Suggested.
        let preview_index = 2;
        assert_eq!(p.entries[preview_index].advice, Advice::Review);
        p.decided(
            p.entries[preview_index].path.clone(),
            Decision {
                purpose: "预览缓存".into(),
                advice: Some(Advice::Suggested),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[preview_index].advice, Advice::Review);
        assert_eq!(p.purpose(preview_index).unwrap().0, "预览缓存");
    }

    #[test]
    fn clean_and_suggested_list_actual_objects_at_any_depth() {
        // Mirrors the reported layout under the restored flattened
        // semantics: the drive-level Clean/Suggested views list the
        // actual matching objects at any depth (with source parents),
        // while All stays one real folder level at a time. A descendant
        // is hidden only behind a same-tier ancestor shown in the same
        // view; the basket still never double-charges parent + child.
        fn layered_page(path: &str, listed: Vec<Entry>, insights: Vec<Entry>) -> Page {
            let mut p = Page::new(PathBuf::from(path));
            p.apply(Update::Listed(listed));
            if !insights.is_empty() {
                p.apply(Update::Insights(
                    insights
                        .into_iter()
                        .map(|e| (e, Facts::default()))
                        .collect(),
                ));
            }
            p.apply(Update::Done);
            p.mark_ai_analyzed();
            p
        }
        fn set_advice(p: &mut Page, tail: &str, advice: Advice) {
            for e in &mut p.entries {
                if e.path.ends_with(tail) {
                    e.advice = advice;
                }
            }
        }
        let keep = KeepList::default();
        let mut basket = Basket::default();
        let mut root = layered_page(
            "D:/",
            vec![
                folder("D:/视频", 1000),
                folder("D:/保险箱", 600),
                folder("D:/照片", 400),
            ],
            vec![
                folder("D:/视频/轻音少女素材个人整理", 100),
                folder("D:/视频/NVIDIA", 500),
                folder("D:/视频/NVIDIA/Valorant", 200),
                folder("D:/视频/NVIDIA/Valorant/GPUCache", 25),
                folder("D:/视频/瓦", 300),
                folder("D:/视频/瓦/夸张", 50),
                folder("D:/照片/2024旅行", 80),
                folder("D:/保险箱/缓存", 60),
            ],
        );
        for (tail, advice) in [
            ("视频", Advice::Review),
            ("保险箱", Advice::Protected),
            ("照片", Advice::Review),
            ("轻音少女素材个人整理", Advice::Suggested),
            ("NVIDIA", Advice::Review),
            ("Valorant", Advice::Suggested),
            ("GPUCache", Advice::Clean),
            ("瓦", Advice::Review),
            ("夸张", Advice::Clean),
            ("2024旅行", Advice::Suggested),
            ("缓存", Advice::Clean),
        ] {
            set_advice(&mut root, tail, advice);
        }
        root.rebuild();
        assert_eq!(root.totals[&Filter::All], 2000);
        assert_eq!(root.totals[&Filter::Advice(Advice::Clean)], 135);
        assert_eq!(root.totals[&Filter::Advice(Advice::Suggested)], 355);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| root.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            2000
        );
        // The mixed (locked) container is browsable but not selectable.
        assert!(root.mixed_folder(1));
        // Clean level: every Clean residual byte has a visible real
        // object. The GPUCache under the Suggested Valorant folder is
        // listed here (its folder is not a Clean row), so the visible
        // sizes sum to the sidebar total instead of orphaning 25 bytes.
        root.filter = Filter::Advice(Advice::Clean);
        root.rebuild();
        assert_eq!(root.visible, [10, 8, 6]);
        assert_eq!(
            root.totals[&Filter::Advice(Advice::Clean)],
            root.visible
                .iter()
                .map(|&i| root.entries[i].size)
                .sum::<u64>()
        );
        assert_eq!(root.relative_parent(8), Some(Path::new("视频/瓦")));
        assert_eq!(root.relative_parent(10), Some(Path::new("保险箱")));
        assert!(root.visible.iter().all(|&i| !root.browse_only(i)));
        assert_eq!(root.clean_inside(0), 50);
        assert_eq!(root.suggested_inside(0), 300);
        assert_eq!(root.clean_inside(1), 60);
        root.toggle_entry(10, &mut basket, &keep);
        root.toggle_entry(8, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (2, 110));
        // Pick-clean adds the remaining visible Clean object; the
        // basket's outermost-only accounting keeps the total exact.
        root.publish_test_caches();
        root.batch_clean(&mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (3, 135));
        // Suggested level: the three Suggested objects, wherever they sit.
        root.filter = Filter::Advice(Advice::Suggested);
        root.rebuild();
        assert_eq!(root.visible, [5, 3, 9]);
        assert!(root.visible.iter().all(|&i| !root.browse_only(i)));
        assert_eq!(root.relative_parent(5), Some(Path::new("视频/NVIDIA")));
        assert_eq!(root.clean_inside(0), 50);
        assert_eq!(root.suggested_inside(0), 300);
        assert_eq!(root.suggested_inside(2), 80);
        let saved = root.view(-321.);
        // Search still lists the deep match with its relative parent.
        root.query = "Valorant".into();
        root.rebuild();
        assert_eq!(root.visible, [5]);
        assert_eq!(root.relative_parent(5), Some(Path::new("视频/NVIDIA")));
        assert!(!root.browse_only(5));
        root.query.clear();
        // Returning restores the exact filter, ordering and position.
        root.filter = Filter::All;
        root.rebuild();
        root.restore_view(saved);
        assert_eq!(root.filter, Filter::Advice(Advice::Suggested));
        assert_eq!(root.offset, -321.);
        assert_eq!(root.visible, [5, 3, 9]);
        root.sort = Sort::Name;
        root.ascending = true;
        root.rebuild();
        let mut names: Vec<_> = root
            .visible
            .iter()
            .map(|&i| root.entries[i].name.clone())
            .collect();
        names.sort();
        assert_eq!(names, ["2024旅行", "Valorant", "轻音少女素材个人整理"]);
        root.sort = Sort::Size;
        root.ascending = false;
        root.rebuild();

        // Inside 视频 the same objects list directly (Valorant is a real
        // selectable row here too, as a deep row of the drive page).
        let mut video = layered_page(
            "D:/视频",
            vec![
                folder("D:/视频/轻音少女素材个人整理", 100),
                folder("D:/视频/NVIDIA", 500),
                folder("D:/视频/瓦", 300),
            ],
            vec![
                folder("D:/视频/NVIDIA/Valorant", 200),
                folder("D:/视频/NVIDIA/Valorant/GPUCache", 25),
                folder("D:/视频/瓦/夸张", 50),
            ],
        );
        for (tail, advice) in [
            ("轻音少女素材个人整理", Advice::Suggested),
            ("NVIDIA", Advice::Review),
            ("瓦", Advice::Review),
            ("Valorant", Advice::Suggested),
            ("GPUCache", Advice::Clean),
            ("夸张", Advice::Clean),
        ] {
            set_advice(&mut video, tail, advice);
        }
        let mut basket = Basket::default();
        video.filter = Filter::Advice(Advice::Suggested);
        video.rebuild();
        assert_eq!(video.visible, [3, 0]);
        assert!(video.visible.iter().all(|&i| !video.browse_only(i)));
        assert_eq!(video.suggested_inside(1), 200);
        assert_eq!(video.clean_inside(1), 0);
        assert_eq!(video.clean_inside(2), 50);
        video.toggle_entry(3, &mut basket, &keep);
        video.toggle_entry(0, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (2, 300));
        // Clean level inside 视频 lists both Clean objects: 夸张 and
        // the GPUCache under the Suggested Valorant folder (a different
        // tier ancestor does not hide it in the Clean view).
        video.filter = Filter::Advice(Advice::Clean);
        video.rebuild();
        assert_eq!(video.visible, [5, 4]);
        video.toggle_entry(5, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (3, 350));

        // Inside NVIDIA the Suggested project itself is a selectable row,
        // and the shared basket dedups against covered descendants.
        let mut nvidia = layered_page(
            "D:/视频/NVIDIA",
            vec![folder("D:/视频/NVIDIA/Valorant", 200)],
            vec![folder("D:/视频/NVIDIA/Valorant/GPUCache", 25)],
        );
        set_advice(&mut nvidia, "Valorant", Advice::Suggested);
        set_advice(&mut nvidia, "GPUCache", Advice::Clean);
        let mut basket = Basket::default();
        nvidia.filter = Filter::Advice(Advice::Suggested);
        nvidia.rebuild();
        assert_eq!(nvidia.visible, [0]);
        assert!(!nvidia.browse_only(0));
        nvidia.toggle_entry(0, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (1, 200));
        // The cache child is visible in the Clean view (no orphan
        // total), but the basket still refuses to charge it on top of
        // its selected parent folder.
        nvidia.filter = Filter::Advice(Advice::Clean);
        nvidia.rebuild();
        assert_eq!(nvidia.visible, [1]);
        nvidia.toggle_entry(1, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (1, 200));
        // Basket entries can always be removed again from any level.
        nvidia.filter = Filter::Advice(Advice::Suggested);
        nvidia.rebuild();
        nvidia.toggle_entry(0, &mut basket, &keep);
        assert!(basket.is_empty());
    }

    #[test]
    fn unpublished_evidence_stays_out_of_suggestions_until_ai_publishes() {
        // Same shape as `workspace()` but deliberately NOT marked analyzed.
        // Publication gate: before a complete published decision lands,
        // ordinary rows carry no Clean/Suggested tier and no cleanable
        // capacity at all — local rules are evidence only, shown as an
        // honest Review. Manual selection still works (asserted below).
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/Studio", 100),
            folder("Q:/Other", 50),
        ]));
        p.apply(Update::Insights(vec![
            (
                folder("Q:/Studio/Browser/GPUCache/Code Cache", 12),
                Facts::default(),
            ),
            (folder("Q:/Studio/Browser/GPUCache", 30), Facts::default()),
            (folder("Q:/Other/GPUCache", 13), Facts::default()),
        ]));
        p.apply(Update::Done);
        assert!(!p.ai_analyzed());
        assert!((0..p.entries.len()).all(|i| p.published_tier(i).is_none()));
        assert_eq!(p.totals[&Filter::All], 150);
        p.query = tr!("可清理").into();
        p.rebuild();
        assert!(p.visible.is_empty());
        p.query.clear();
        p.filter = Filter::Advice(Advice::Clean);
        p.rebuild();
        let keep = KeepList::default();
        let mut basket = Basket::default();
        p.batch_clean(&mut basket, &keep);
        assert!(basket.is_empty());
        // A purpose-only decision alone never opens the gate, and its AI
        // purpose text stays hidden (old caches cannot impersonate a run).
        p.decided(
            p.entries[3].path.clone(),
            Decision {
                purpose: "浏览器缓存".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert!(!p.ai_analyzed());
        assert!(p.purpose(3).is_none());
        // Before publication the detail shows the local basis, labelled
        // as a local rule that has not been AI-verified yet.
        assert!(!p.explanation(3).contains("尚未进行 AI 分析"));
        assert_eq!(p.advice_source_label(3), tr!("本地规则（尚未分析）"));
        // Manual selection of an allowed item works without any analysis.
        let mut basket = Basket::default();
        p.toggle_entry(3, &mut basket, &keep);
        assert_eq!(basket.bytes(), 30);
        // A complete published decision opens the scope: the same object
        // reclassifies, its basis/impact are readable, and the Clean view
        // lists it directly with its source parent.
        p.decided(
            p.entries[3].path.clone(),
            Decision {
                purpose: "浏览器缓存".into(),
                kind: Some(Kind::Cache),
                advice: Some(Advice::Clean),
                reason: "可重新生成的渲染缓存".into(),
                impact: "删除后重新打开应用会自动重建".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert!(p.ai_analyzed());
        assert_eq!(p.purpose(3).unwrap().0, "浏览器缓存");
        let decision = p.decision(3).unwrap();
        assert_eq!(decision.impact_text(), "删除后重新打开应用会自动重建");
        p.filter = Filter::Advice(Advice::Clean);
        p.rebuild();
        assert!(p.visible.contains(&3));
        assert_eq!(p.relative_parent(3), Some(Path::new("Studio/Browser")));
    }

    #[test]
    fn empty_search_result_recovers_when_query_clears() {
        // S33-class guard: an empty list must be recoverable by clearing
        // the search, with the advice filter and its local total intact
        // — never a dead end that looks like "nothing is cleanable".
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/Studio", 100),
            folder("Q:/Other", 50),
        ]));
        p.apply(Update::Insights(vec![
            (folder("Q:/Studio/Browser/GPUCache", 30), Facts::default()),
            (folder("Q:/Other/GPUCache", 13), Facts::default()),
        ]));
        p.apply(Update::Done);
        p.filter = Filter::Advice(Advice::Clean);
        p.query = "不存在的词xyz".into();
        p.rebuild();
        assert!(p.visible.is_empty());
        // The unfiltered scope total stays visible beside the empty
        // list, so the user can tell "search matched nothing" from
        // "this scope has no cleanable bytes".
        assert_eq!(p.totals[&Filter::All], 150);
        p.query.clear();
        p.rebuild();
        assert_eq!(p.filter, Filter::Advice(Advice::Clean));
        assert_eq!(p.visible, vec![2, 3]);
        assert_eq!(p.totals[&Filter::Advice(Advice::Clean)], 43);
    }

    #[test]
    fn ai_cannot_lower_hard_protection_or_manual_labels() {
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/Windows", 100),
            folder("Q:/Studio", 50),
        ]));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        assert_eq!(p.entries[0].advice, Advice::Protected);
        let kind_before = p.entries[0].kind;
        // Malicious/buggy model output asking to clean a hard-protected
        // system folder: tier and kind stay locked, only the label shows.
        p.decided(
            p.entries[0].path.clone(),
            Decision {
                purpose: "临时缓存文件".into(),
                kind: Some(Kind::Cache),
                advice: Some(Advice::Clean),
                reason: "模型认为可以清理".into(),
                impact: "模型声称无影响".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.entries[0].kind, kind_before);
        assert_eq!(p.purpose(0).unwrap().0, "临时缓存文件");
        // Manual labels keep priority over any AI decision.
        let dev = p.entries[1].path.clone();
        p.imported.insert(
            dev.clone(),
            crate::legacy::Label {
                text: "我的项目".into(),
                source: crate::legacy::Source::User,
            },
        );
        let local_advice = p.entries[1].advice;
        p.decided(
            dev,
            Decision {
                purpose: "废弃缓存".into(),
                kind: Some(Kind::Cache),
                advice: Some(Advice::Clean),
                reason: "模型认为可以清理".into(),
                impact: "模型声称无影响".into(),
                ..Default::default()
            },
        );
        p.finish_batch();
        assert_eq!(p.manual_purpose(1), Some("我的项目"));
        assert_eq!(p.entries[1].advice, local_advice);
    }

    #[test]
    fn advice_sources_record_where_each_tier_came_from() {
        // The detail pane must never present a revealed local tier as an
        // AI decision (or vice versa): confirmed, reclassified, locally
        // capped, hard-protected, unfinished and untouched-local rows
        // each carry their real origin after the merge.
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/confirmed", 10),
            folder("Q:/reclassified", 10),
            folder("Q:/capped", 10),
            folder("Q:/safe", 10),
            folder("Q:/purposeonly", 10),
            folder("Q:/todo", 10),
            folder("Q:/plain", 10),
            folder("Q:/manual", 10),
        ]));
        p.apply(Update::Done);
        for (i, advice) in [
            Advice::Suggested,
            Advice::Clean,
            Advice::Review,
            Advice::Protected,
            Advice::Suggested,
            Advice::Clean,
            Advice::Suggested,
            Advice::Review,
        ]
        .into_iter()
        .enumerate()
        {
            p.entries[i].advice = advice;
        }
        p.mark_ai_analyzed();
        let full = |purpose: &str, advice: Advice| Decision {
            purpose: purpose.into(),
            advice: Some(advice),
            reason: "看到了缓存证据".into(),
            impact: "删除后可自动重建".into(),
            ..Default::default()
        };
        let paths: Vec<PathBuf> = p.entries.iter().map(|e| e.path.clone()).collect();
        p.decided(paths[0].clone(), full("与本地一致", Advice::Suggested));
        p.decided(
            paths[1].clone(),
            full("本地可清理但模型降级", Advice::Review),
        );
        p.decided(
            paths[2].clone(),
            full("模型想清理但无本地签名", Advice::Clean),
        );
        p.decided(paths[3].clone(), full("模型想清理受保护项", Advice::Clean));
        p.decided(
            paths[4].clone(),
            Decision {
                purpose: "只给了用途".into(),
                ..Default::default()
            },
        );
        p.imported.insert(
            paths[7].clone(),
            crate::legacy::Label {
                text: "我的标注".into(),
                source: crate::legacy::Source::User,
            },
        );
        p.decided(paths[7].clone(), full("想改判手动项", Advice::Clean));
        p.set_ai_pending([paths[4].clone(), paths[5].clone()].into());
        p.finish_batch();
        let expect = [
            (Advice::Suggested, AdviceSource::AiConfirmed),
            (Advice::Review, AdviceSource::AiReclassified),
            (Advice::Suggested, AdviceSource::AiCapped),
            (Advice::Protected, AdviceSource::Protected),
            // Publication gate: unfinished rows never keep a local
            // Clean/Suggested tier; they display as honest Review.
            (Advice::Review, AdviceSource::Pending),
            (Advice::Review, AdviceSource::Pending),
            (Advice::Suggested, AdviceSource::Pending), // internal signature only
            (Advice::Review, AdviceSource::Manual),
        ];
        for (i, (advice, source)) in expect.into_iter().enumerate() {
            assert_eq!(p.entries[i].advice, advice, "tier of row {i}");
            assert_eq!(p.advice_source(i), source, "source of row {i}");
        }
        assert!(p.published_tier(6).is_none());
        // A purpose-only row keeps its AI purpose label while its tier
        // source stays local/unfinished — the two axes stay distinct.
        assert_eq!(p.purpose(4).unwrap().0, "只给了用途");
        assert_eq!(p.advice_source_label(4), tr!("未完成（本地规则）"));
        assert_eq!(p.advice_source_label(6), tr!("未完成（本地规则）"));
    }

    #[test]
    fn scoped_application_without_publish_keeps_the_scope_collapsed() {
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![folder("Q:/Studio", 100)]));
        p.apply(Update::Done);
        let decisions = [(
            PathBuf::from("Q:/Studio"),
            Decision {
                purpose: "游戏工程".into(),
                kind: Some(Kind::Dev),
                advice: Some(Advice::Review),
                reason: "包含工程文件".into(),
                impact: "删除可能丢失源码".into(),
                ..Default::default()
            },
        )]
        .into();
        // A parent scope receiving a subfolder run's decisions stores the
        // labels but does not open its own advice views.
        p.apply_recognition_scoped(&decisions, &KeepList::default(), false);
        assert!(!p.ai_analyzed());
        assert!(p.purpose(0).is_none());
        p.mark_ai_analyzed();
        assert_eq!(p.purpose(0).unwrap().0, "游戏工程");
    }

    #[test]
    fn review_filter_lists_outermost_actual_objects() {
        // Mirrors the reported drive-root screenshot: under 待看 the
        // flattened analyzed view lists the outermost Review objects at
        // any depth (a Review ancestor owns its Review descendants), each
        // with its source parent -- no drilling from the drive root.
        fn set_advice(p: &mut Page, tail: &str, advice: Advice) {
            for e in &mut p.entries {
                if e.path.ends_with(tail) {
                    e.advice = advice;
                }
            }
        }
        let keep = KeepList::default();
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/biz", 1000),
            folder("Q:/downloads", 800),
            folder("Q:/vault", 600),
            folder("Q:/photos", 400),
            folder("Q:/cleanleaf", 50),
            {
                let mut f = folder("Q:/note.txt", 10);
                f.is_dir = false;
                f
            },
        ]));
        p.apply(Update::Insights(vec![
            (folder("Q:/biz/oldtool", 300), Facts::default()),
            (folder("Q:/biz/oldtool/1.0.3179.45", 100), Facts::default()),
            (folder("Q:/downloads/patch", 200), Facts::default()),
            (folder("Q:/vault/缓存", 120), Facts::default()),
            (folder("Q:/photos/2024", 80), Facts::default()),
        ]));
        p.apply(Update::Done);
        for (tail, advice) in [
            ("biz", Advice::Review),
            ("oldtool", Advice::Review),
            ("1.0.3179.45", Advice::Review),
            ("downloads", Advice::Suggested),
            ("patch", Advice::Review),
            ("vault", Advice::Protected),
            ("缓存", Advice::Review),
            ("photos", Advice::Review),
            ("2024", Advice::Review),
            ("cleanleaf", Advice::Clean),
            ("note.txt", Advice::Review),
        ] {
            set_advice(&mut p, tail, advice);
        }
        p.entries[3].kind = Kind::Media;
        p.mark_ai_analyzed();
        p.rebuild();
        assert_eq!(p.totals[&Filter::All], 2860);
        assert_eq!(p.totals[&Filter::Advice(Advice::Review)], 1730);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            2860
        );
        assert!(p.mixed_folder(2));
        assert_eq!(p.review_inside(0), (1, 300));
        assert_eq!(p.review_inside(1), (1, 200));
        assert_eq!(p.review_inside(2), (1, 120));
        assert_eq!(p.review_inside(3), (1, 80));
        // Flattened like Clean/Suggested: biz (owning oldtool+version),
        // photos (owning 2024), the vault cache under its Protected
        // parent, the direct note file, and patch — its Suggested
        // downloads parent is not a Review row, so it must not hide
        // patch's 200 bytes from this view (no orphan sidebar total).
        p.filter = Filter::Advice(Advice::Review);
        p.rebuild();
        assert_eq!(p.visible, [0, 3, 8, 9, 5]);
        assert_eq!(
            p.totals[&Filter::Advice(Advice::Review)],
            p.visible.iter().map(|&i| p.entries[i].size).sum::<u64>()
        );
        assert!(p.visible.iter().all(|&i| !p.browse_only(i)));
        assert_eq!(p.relative_parent(9), Some(Path::new("vault")));
        let mut basket = Basket::default();
        p.batch_clean(&mut basket, &keep);
        assert!(basket.is_empty());
        // A direct Review folder is a genuine selectable leaf at this
        // level; removing it again always works.
        p.toggle_entry(0, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (1, 1000));
        p.toggle_entry(0, &mut basket, &keep);
        assert!(basket.is_empty());
        // The kind facet still narrows the flattened view: only photos is
        // both Review and Media; the other branches are Other.
        p.filter = Filter::Both(Advice::Review, Kind::Media);
        p.rebuild();
        assert_eq!(p.visible, [3]);
        p.filter = Filter::Advice(Advice::Review);
        // Sorting and returning restore the same flattened view.
        let saved = p.view(-321.);
        p.sort = Sort::Name;
        p.ascending = true;
        p.rebuild();
        let names: Vec<_> = p
            .visible
            .iter()
            .map(|&i| p.entries[i].name.clone())
            .collect();
        assert_eq!(names, ["biz", "note.txt", "patch", "photos", "缓存"]);
        p.filter = Filter::All;
        p.rebuild();
        p.restore_view(saved);
        assert_eq!(p.filter, Filter::Advice(Advice::Review));
        assert_eq!(p.offset, -321.);
        assert_eq!(p.visible, [0, 3, 8, 9, 5]);
        // Search still reaches the flattened deep version, with its path.
        p.query = "1.0.3179".into();
        p.rebuild();
        assert_eq!(p.visible, [7]);
        assert_eq!(p.relative_parent(7), Some(Path::new("biz/oldtool")));
        p.query.clear();
        // Inside the protected parent the branch becomes a direct row.
        let mut vault = Page::new(PathBuf::from("Q:/vault"));
        vault.apply(Update::Listed(vec![folder("Q:/vault/缓存", 120)]));
        vault.apply(Update::Done);
        vault.mark_ai_analyzed();
        set_advice(&mut vault, "缓存", Advice::Review);
        vault.filter = Filter::Advice(Advice::Review);
        vault.rebuild();
        assert_eq!(vault.visible, [0]);
        assert!(!vault.browse_only(0));
        vault.toggle_entry(0, &mut basket, &keep);
        assert_eq!((basket.len(), basket.bytes()), (1, 120));
        vault.toggle_entry(0, &mut basket, &keep);
        assert!(basket.is_empty());
        // Protecting the only Review branch removes its hint — no stale counts.
        set_advice(&mut p, "patch", Advice::Protected);
        p.rebuild();
        assert_eq!(p.review_inside(1), (0, 0));
        assert!(!p.visible.contains(&8));
    }

    #[test]
    fn overview_clean_capacity_and_jump_survive_hidden_filters_and_mixed_folders() {
        // Overview is the current folder's whole picture: a Files kind
        // facet or hidden query must not zero its cleanup number, and the
        // cleanup jump must clear that query so the list matches the shown
        // capacity instead of opening zero rows.
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/GPUCache", 67),
            folder("Q:/Docs", 50),
        ]));
        p.apply(Update::Done);
        p.entries[0].kind = Kind::Cache;
        p.entries[0].advice = Advice::Clean;
        p.entries[1].kind = Kind::Docs;
        p.entries[1].advice = Advice::Suggested;
        p.filter = Filter::Kind(Kind::Docs);
        p.query = "不存在的搜索词".into();
        p.rebuild();
        // The active facet/search makes the ordinary Att filter view empty,
        // while the scope-wide overview capacity stays nonzero.
        assert_eq!(p.totals.get(&Filter::Advice(Advice::Clean)), Some(&0));
        assert!(p.visible.is_empty());
        assert_eq!(p.scope_advice_bytes(Advice::Clean), 67);
        // Same jump as open_cleanup_suggestions: advice facet + cleared
        // query (with the search input reset by Render) list the object.
        p.filter = Filter::Advice(Advice::Clean);
        p.query.clear();
        p.rebuild();
        assert_eq!(p.visible, vec![0]);
        assert_eq!(p.totals[&Filter::Advice(Advice::Clean)], 67);
        assert_eq!(p.category_bytes(0), 67);
        let mut basket = Basket::default();
        let keep = KeepList::default();
        assert!(basket.is_empty());
        p.publish_test_caches();
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.bytes(), 67);

        // Mixed folder: the row shows its whole 100-byte folder occupancy,
        // while its category contribution is only the 39-byte Protected
        // residual after the Clean/Suggested children claim theirs. Parent
        // and child are never double-counted, and protection stays locked
        // and unselected by default.
        let mut mixed = workspace();
        mixed.apply(Update::Insights(vec![(
            folder("Q:/Studio/.git", 7),
            Facts::default(),
        )]));
        mixed.finish_batch();
        assert!(mixed.mixed_folder(0));
        assert_eq!(mixed.entries[0].advice, Advice::Protected);
        assert_eq!(mixed.entries[0].size, 100);
        assert!(mixed.category_bytes(0) < mixed.entries[0].size);
        let nested: u64 = mixed
            .entries
            .iter()
            .enumerate()
            .filter(|&(i, _)| p_is_nested_under(&mixed, i, 0))
            .map(|(i, _)| mixed.category_bytes(i))
            .sum();
        assert_eq!(mixed.category_bytes(0) + nested, mixed.entries[0].size);
        let advice_sum: u64 = Advice::ALL
            .iter()
            .map(|a| mixed.scope_advice_bytes(*a))
            .sum();
        assert_eq!(advice_sum, mixed.totals[&Filter::All]);
        mixed.filter = Filter::Advice(Advice::Protected);
        mixed.rebuild();
        assert_eq!(mixed.visible, [0, 5]);
        assert_eq!(mixed.advice_label(0), tr!("仅处理子项"));
        let mut protected_basket = Basket::default();
        mixed.publish_test_caches();
        mixed.batch_clean(&mut protected_basket, &KeepList::default());
        assert!(protected_basket.is_empty());
        mixed.filter = Filter::Advice(Advice::Clean);
        mixed.rebuild();
        assert!(!mixed.visible.contains(&0));
        for &i in &mixed.visible {
            assert_ne!(mixed.entries[i].advice, Advice::Protected);
        }
    }

    fn p_is_nested_under(page: &Page, i: usize, parent: usize) -> bool {
        page.entries[i]
            .path
            .strip_prefix(&page.entries[parent].path)
            .is_ok_and(|rest| !rest.as_os_str().is_empty())
    }
    #[test]
    fn s33_capped_suggested_parents_keep_all_four_clean_children_without_double_counting() {
        const MIB: u64 = 1 << 20;
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![
            folder("Q:/工程甲", 45 * MIB),
            folder("Q:/backup", 24 * MIB),
            folder("Q:/工程丙", 16 * MIB),
        ]));
        p.apply(Update::Insights(vec![
            (folder("Q:/工程甲/GPUCache", 25 * MIB), Facts::default()),
            (folder("Q:/工程甲/Code Cache", 12 * MIB), Facts::default()),
            (folder("Q:/backup/GPUCache", 18 * MIB), Facts::default()),
            (folder("Q:/工程丙/GPUCache", 12 * MIB), Facts::default()),
        ]));
        p.apply(Update::Done);
        let parent_paths = [
            PathBuf::from("Q:/工程甲"),
            PathBuf::from("Q:/backup"),
            PathBuf::from("Q:/工程丙"),
        ];
        let index_of =
            |p: &Page, path: &Path| p.entries.iter().position(|e| e.path == path).unwrap();
        // Pre-cap local tiers differ (generic Review vs backup Suggested),
        // none is locally Clean; every AI "clean" is capped to Suggested.
        let locals: Vec<Advice> = parent_paths
            .iter()
            .map(|path| p.entries[index_of(&p, path)].advice)
            .collect();
        assert!(locals.iter().all(|a| *a != Advice::Clean), "{locals:?}");
        assert!(locals.contains(&Advice::Suggested), "{locals:?}");
        for path in &parent_paths {
            p.decided(
                path.clone(),
                Decision {
                    purpose: "工程资料".into(),
                    kind: Some(Kind::Other),
                    advice: Some(Advice::Clean),
                    reason: "模型看到可清理子项".into(),
                    impact: "删除后需要重新生成".into(),
                    ..Default::default()
                },
            );
        }
        p.finish_batch();
        for path in &parent_paths {
            let i = index_of(&p, path);
            assert_eq!(p.entries[i].advice, Advice::Suggested, "{path:?}");
            assert!(
                p.advice_source_label(i).contains("本地封顶"),
                "{}",
                p.advice_source_label(i)
            );
        }
        let clean = Filter::Advice(Advice::Clean);
        let suggested = Filter::Advice(Advice::Suggested);
        let child_paths = [
            PathBuf::from("Q:/工程甲/GPUCache"),
            PathBuf::from("Q:/工程甲/Code Cache"),
            PathBuf::from("Q:/backup/GPUCache"),
            PathBuf::from("Q:/工程丙/GPUCache"),
        ];
        assert_eq!(p.totals[&Filter::All], 85 * MIB);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            85 * MIB
        );
        // Clean filter: all four real child objects list at any depth even
        // though every parent was capped to Suggested (different-tier
        // ancestors never hide their residual Clean objects).
        p.filter = clean;
        p.rebuild();
        assert_eq!(p.totals[&clean], 67 * MIB);
        assert_eq!(p.totals[&suggested], 18 * MIB);
        assert_eq!(p.visible.len(), 4);
        for path in &child_paths {
            assert!(
                p.visible.iter().any(|&i| p.entries[i].path == *path),
                "missing {path:?}"
            );
        }
        assert!(p.visible.iter().all(|&i| p.relative_parent(i).is_some()));
        assert!(
            p.visible
                .iter()
                .all(|&i| { p.entries[i].advice == Advice::Clean && !p.browse_only(i) })
        );
        assert_eq!(
            p.visible.iter().map(|&i| p.entries[i].size).sum::<u64>(),
            67 * MIB
        );
        assert_eq!(
            p.visible.iter().map(|&i| p.category_bytes(i)).sum::<u64>(),
            67 * MIB
        );
        // The three same-name GPUCache leaves fold into one 55 MiB group;
        // the lone Code Cache leaf stays loose.
        assert_eq!(p.group_count(), 1);
        let group_id = (0..p.entries.len())
            .find(|&id| p.result_group(id).is_some())
            .unwrap();
        let group = p.result_group(group_id).unwrap();
        assert_eq!(group.title, "GPUCache");
        assert_eq!(group.members.len(), 3);
        assert_eq!(group.bytes, 55 * MIB);
        assert!(!group.expanded);
        assert_eq!(p.row_count(), 3); // loose row + divider + collapsed group
        let group_row = (0..p.row_count())
            .find(|&n| matches!(p.row_at(n), Some(TableRow::Group(_))))
            .unwrap();
        assert_eq!(
            p.next_row(None, 1),
            Some(0),
            "keyboard starts on the loose real row"
        );
        assert_eq!(
            p.next_row(Some(0), 1),
            Some(group_row),
            "keyboard skips the merge divider"
        );
        assert!(p.toggle_group(group_row));
        assert_eq!(p.row_count(), 6);
        let members: Vec<usize> = (0..p.row_count())
            .filter_map(|n| match p.row_at(n) {
                Some(TableRow::Child(i)) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(members.len(), 3);
        assert_eq!(
            members.iter().map(|&i| p.entries[i].size).sum::<u64>(),
            55 * MIB
        );
        let keep = KeepList::default();
        let mut basket = Basket::default();
        assert!(basket.is_empty(), "projection never preselects");
        let first = members[0];
        p.toggle_entry(first, &mut basket, &keep);
        assert_eq!(basket.len(), 1);
        assert_eq!(basket.bytes(), p.entries[first].size);
        assert_ne!(basket.bytes(), 55 * MIB);
        let second = members.iter().copied().find(|&i| i != first).unwrap();
        p.toggle_entry(second, &mut basket, &keep);
        assert_eq!(basket.len(), 2);
        assert_eq!(
            basket.bytes(),
            p.entries[first].size + p.entries[second].size
        );
        // Explicit pick-clean completes exactly 4 objects / 67 MiB once.
        p.publish_test_caches();
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.len(), 4);
        assert_eq!(basket.bytes(), 67 * MIB);
        // Search exposes the 3 matching GPUCache objects (55 MiB) with no
        // grouped double count; clearing restores the 4 objects, 67 MiB,
        // and the group stays expanded with the basket untouched.
        p.query = "GPUCache".into();
        p.rebuild();
        assert_eq!(p.group_count(), 0);
        assert_eq!(p.visible.len(), 3);
        assert_eq!(p.totals[&clean], 55 * MIB);
        assert_eq!(p.totals[&Filter::All], 85 * MIB);
        assert!(p.visible.iter().all(|&i| p.entries[i].name == "GPUCache"));
        p.query.clear();
        p.rebuild();
        assert_eq!(p.group_count(), 1);
        assert_eq!(p.visible.len(), 4);
        assert_eq!(p.totals[&clean], 67 * MIB);
        assert_eq!(p.row_count(), 6);
        assert!(p.result_group(group_id).unwrap().expanded);
        assert_eq!(basket.len(), 4);
        assert_eq!(basket.bytes(), 67 * MIB);
        // Switching to Suggested lists the parents (their 18 MiB residual);
        // switching back restores the same four objects and totals.
        p.filter = suggested;
        p.rebuild();
        assert_eq!(p.visible.len(), 3);
        assert_eq!(p.totals[&suggested], 18 * MIB);
        assert_eq!(p.totals[&clean], 67 * MIB);
        p.filter = clean;
        p.rebuild();
        assert_eq!(p.visible.len(), 4);
        assert_eq!(p.totals[&clean], 67 * MIB);
        assert_eq!(basket.bytes(), 67 * MIB);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            p.totals[&Filter::All]
        );
    }

    #[test]
    fn s33_mixed_protected_search_keeps_parent_locked_and_totals_reconciled() {
        const MIB: u64 = 1 << 20;
        let mut p = Page::new(PathBuf::from("Q:/"));
        p.apply(Update::Listed(vec![folder("Q:/工程混合", 100 * MIB)]));
        p.apply(Update::Insights(vec![
            (folder("Q:/工程混合/.git", 7 * MIB), Facts::default()),
            (folder("Q:/工程混合/GPUCache", 25 * MIB), Facts::default()),
        ]));
        p.apply(Update::Done);
        p.mark_ai_analyzed();
        let clean = Filter::Advice(Advice::Clean);
        let protected = Filter::Advice(Advice::Protected);
        let all = Filter::All;
        let gpu = p.entries.iter().position(|e| e.name == "GPUCache").unwrap();
        let git = p.entries.iter().position(|e| e.name == ".git").unwrap();
        assert!(p.mixed_folder(0));
        assert_eq!(p.entries[0].advice, Advice::Protected);
        assert_eq!(p.entries[0].size, 100 * MIB);
        assert_eq!(p.category_bytes(0), 68 * MIB);
        assert_eq!(p.totals[&all], 100 * MIB);
        assert_eq!(p.totals[&clean], 25 * MIB);
        assert_eq!(p.totals[&protected], 75 * MIB);
        assert_eq!(
            Advice::ALL
                .iter()
                .map(|a| p.totals[&Filter::Advice(*a)])
                .sum::<u64>(),
            100 * MIB
        );
        let keep = KeepList::default();
        // Protected view: mixed parent listed as children-only and locked,
        // beside its .git finding; default projection selects nothing.
        p.filter = protected;
        p.rebuild();
        assert_eq!(p.visible.len(), 2);
        assert!(p.visible.contains(&0) && p.visible.contains(&git));
        assert_eq!(p.advice_label(0), tr!("仅处理子项"));
        let mut locked = Basket::default();
        p.toggle_entry(0, &mut locked, &keep);
        p.toggle_entry(git, &mut locked, &keep);
        p.batch_clean(&mut locked, &keep);
        assert!(locked.is_empty(), "protected rows are never selectable");
        // Search within Protected: only matching rows count in the range
        // partition; All remains the unfiltered scope total.
        p.query = "git".into();
        p.rebuild();
        assert_eq!(p.visible, vec![git]);
        assert_eq!(p.totals[&protected], 7 * MIB);
        assert_eq!(p.totals[&all], 100 * MIB);
        let mut locked = Basket::default();
        p.toggle_entry(git, &mut locked, &keep);
        assert!(locked.is_empty());
        p.query = "工程混合".into();
        p.rebuild();
        assert!(p.visible.contains(&0) && p.visible.contains(&git));
        assert_eq!(p.totals[&protected], 75 * MIB);
        let mut locked = Basket::default();
        p.toggle_entry(0, &mut locked, &keep);
        assert!(locked.is_empty());
        // Clean view + search finds the actionable child under the locked
        // mixed parent; the parent itself never becomes Clean or selectable.
        p.filter = clean;
        p.query = "GPUCache".into();
        p.rebuild();
        assert_eq!(p.visible, vec![gpu]);
        assert_eq!(p.totals[&clean], 25 * MIB);
        assert_eq!(p.totals[&all], 100 * MIB);
        p.query.clear();
        p.rebuild();
        assert_eq!(p.visible, vec![gpu]);
        assert!(!p.visible.contains(&0));
        let mut basket = Basket::default();
        assert!(basket.is_empty());
        p.publish_test_caches();
        p.batch_clean(&mut basket, &keep);
        assert_eq!(basket.len(), 1);
        assert_eq!(basket.bytes(), 25 * MIB);
        assert!(basket.contains(&p.entries[gpu].path));
        // Empty search result: list empty, range tier total 0, All preserved;
        // clearing restores the real Clean object.
        p.query = "no-such-item".into();
        p.rebuild();
        assert!(p.visible.is_empty());
        assert_eq!(p.totals[&clean], 0);
        assert_eq!(p.totals[&all], 100 * MIB);
        p.query.clear();
        p.rebuild();
        assert_eq!(p.visible, vec![gpu]);
        assert_eq!(p.totals[&clean], 25 * MIB);
        assert_eq!(basket.bytes(), 25 * MIB);
    }
}
