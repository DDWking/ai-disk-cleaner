//! One coordinator owns progress, cache commits and publication. Workers only
//! return replies: the order of responses must not affect path assignment.
use super::*;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::mpsc,
    thread,
};

const PARALLEL: usize = 4;
const LARGE: u64 = 500 * 1024 * 1024;

fn item_stamp(item: &Entry) -> ObjectStamp {
    evidence::live_object_stamp(item).unwrap_or_else(|| ObjectStamp::from_entry(item))
}

fn generic(item: &Entry, decision: &Decision) -> bool {
    decision.purpose.eq_ignore_ascii_case(&item.name)
        || matches!(
            decision.purpose.as_str(),
            "游戏娱乐"
                | "影音动漫"
                | "下载与安装包"
                | "开发与工具"
                | "文档与资料"
                | "未归类"
                | "文件夹"
                | "数据文件"
                | "应用数据"
                | "软件目录"
                | "其他"
        )
}

// Missing purposes have priority over broad labels. Keep at most one
// batch of parent paths, not a second copy of the entire candidate list.
#[derive(Default)]
struct Uncertain<'a>(BTreeMap<(bool, u64, usize), WeakRow<'a>>);
type WeakRow<'a> = (&'a Entry, String, Option<Decision>);

impl<'a> Uncertain<'a> {
    fn consider(&mut self, item: &'a Entry, id: usize, key: &str, decision: Option<&Decision>) {
        if decision.is_some_and(|d| !generic(item, d) && (d.kind.is_some() || item.size < LARGE)) {
            return;
        }
        self.0.insert(
            (decision.is_none(), item.size, id),
            (item, key.to_owned(), decision.cloned()),
        );
        if self.0.len() > BATCH {
            self.0.pop_first();
        }
    }
}

pub(super) struct Plan<'a> {
    pub config: &'a Config,
    pub keep: &'a KeepList,
    pub stop: &'a AtomicBool,
    pub scope: Option<&'a Scope>,
}

type Request<'a> = dyn Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync + 'a;

fn dispatch(
    pending: &[Pending<'_>],
    stop: &AtomicBool,
    request: &Request<'_>,
    mut receive: impl FnMut(usize, Result<Reply, String>),
) {
    if pending.len() <= BATCH {
        if !pending.is_empty() && !stop.load(Ordering::Acquire) {
            receive(0, request(pending));
        }
        return;
    }
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for (n, batch) in pending.chunks(BATCH).enumerate() {
            let tx = tx.clone();
            scope.spawn(move || {
                if !stop.load(Ordering::Acquire) {
                    let _ = tx.send((n * BATCH, request(batch)));
                }
            });
        }
        drop(tx);
        for (start, result) in rx {
            receive(start, result);
        }
    });
}

impl Plan<'_> {
    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn cached_display<'a>(
        &self,
        cache: &'a Cache,
        key: &str,
        item: &Entry,
        privacy: &Privacy,
        card: &Value,
    ) -> Option<&'a Decision> {
        self.cached_inner(cache, key, item, privacy, card, true)
            .map(|(decision, _)| decision)
    }

    /// Like `cached`, also returning the deeper-fingerprint key the
    /// record expects (if it was refined) so publication can preserve
    /// the exact verification identity.
    fn cached_match<'a>(
        &self,
        cache: &'a Cache,
        key: &str,
        item: &Entry,
        privacy: &Privacy,
        card: &Value,
    ) -> Option<(&'a Decision, Option<String>)> {
        self.cached_inner(cache, key, item, privacy, card, false)
    }

    fn cached_inner<'a>(
        &self,
        cache: &'a Cache,
        key: &str,
        item: &Entry,
        privacy: &Privacy,
        card: &Value,
        allow_protected: bool,
    ) -> Option<(&'a Decision, Option<String>)> {
        if self.cancelled() {
            return None;
        }
        if let Some(decision) = self.cached_at(cache, key, item, privacy, allow_protected) {
            return Some((decision, cache.deep_key(key).map(str::to_owned)));
        }
        let scope = self.scope?;
        let legacy = evidence::legacy_card(scope, item, privacy, card)?;
        let legacy_key = cache::fingerprint(self.config, item, &legacy);
        if legacy_key == key {
            return None;
        }
        self.cached_at(cache, &legacy_key, item, privacy, allow_protected)
            .map(|decision| (decision, cache.deep_key(&legacy_key).map(str::to_owned)))
    }

    fn cached_at<'a>(
        &self,
        cache: &'a Cache,
        key: &str,
        item: &Entry,
        privacy: &Privacy,
        allow_protected: bool,
    ) -> Option<&'a Decision> {
        let decision = cache.get(key)?;
        if stale_decision(item, decision) {
            return None;
        }
        if let Some(object) = cache.object(key)
            && !object.matches_live(item)
        {
            return None;
        }
        if let Some(expected) = cache.deep_key(key) {
            let scope = self.scope?;
            let card = if allow_protected {
                evidence::indexed_sample_display(scope, item, self.keep, privacy, self.stop, true)?
            } else {
                evidence::indexed_sample(scope, item, self.keep, privacy, self.stop, true)?
            };
            if cache::fingerprint(self.config, item, &card) == expected {
                return Some(decision);
            }
            if let Some(legacy) = evidence::legacy_card(scope, item, privacy, &card)
                && cache::fingerprint(self.config, item, &legacy) == expected
            {
                return Some(decision);
            }
            return None;
        }
        Some(decision)
    }

    #[cfg(test)]
    pub(super) fn execute(
        &self,
        items: &[Entry],
        send: impl FnMut(Event),
        path: Option<PathBuf>,
        request: impl Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync,
    ) {
        self.execute_with_policy(items, send, path, Reuse::Allowed, request)
    }

    pub(super) fn execute_with_policy(
        &self,
        items: &[Entry],
        send: impl FnMut(Event),
        path: Option<PathBuf>,
        reuse: Reuse,
        request: impl Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync,
    ) {
        let mut ignore = |_: &Path, _: &str, _: Option<&str>| {};
        self.execute_internal(
            items,
            send,
            path,
            reuse,
            &HashSet::new(),
            request,
            &mut ignore,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn execute_checkpointed_recording(
        &self,
        items: &[Entry],
        send: impl FnMut(Event),
        path: Option<PathBuf>,
        reuse: Reuse,
        skip_requests: &HashSet<PathBuf>,
        request: impl Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync,
        on_key: &mut dyn FnMut(&Path, &str, Option<&str>),
    ) {
        self.execute_internal(items, send, path, reuse, skip_requests, request, on_key);
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_internal(
        &self,
        items: &[Entry],
        mut send: impl FnMut(Event),
        path: Option<PathBuf>,
        reuse: Reuse,
        skip_requests: &HashSet<PathBuf>,
        request: impl Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync,
        on_key: &mut dyn FnMut(&Path, &str, Option<&str>),
    ) {
        let targets: Vec<_> = items
            .iter()
            .take_while(|_| !self.cancelled())
            .filter(|item| {
                evidence::eligible(item, self.keep)
                    || evidence::eligible_labelled(
                        item,
                        self.keep,
                        self.scope
                            .and_then(|scope| scope.index.as_deref())
                            .and_then(|index| index.get(&item.path))
                            .is_some_and(|total| total.facts.labelled_protection()),
                    )
            })
            .collect();
        if self.cancelled() {
            return;
        }
        let total = targets.len();
        let mut done = 0usize;
        send(Event::Progress { done, total });
        if total == 0 || self.cancelled() {
            return;
        }
        let privacy = Privacy::new(&self.config.api_key);
        let mut cache = Cache::open(path, &privacy);
        // Materialize one wave at a time; refinement is capped at two batches.
        let width = if self.scope.is_some() { PARALLEL } else { 1 };
        let mut uncertain = Uncertain::default();
        let mut refined_parents = Vec::new();
        let mut identified = HashSet::new();
        let mut failed = HashSet::new();
        let skipped: HashSet<PathBuf> = targets
            .iter()
            .filter(|item| skip_requests.contains(&item.path))
            .map(|item| item.path.clone())
            .collect();
        // Unresolved original candidates (main parsed answer missing) are
        // finalized only after the single refinement pass.
        let mut missing_entries: BTreeMap<PathBuf, Entry> = BTreeMap::new();

        // Restore every valid cached decision before dispatching any new
        // request. This makes resume-after-interruption cheap and deterministic
        // and prevents a format error in one batch from hiding cached siblings.
        let mut pending = Vec::new();
        for (index, item) in targets.iter().enumerate() {
            if self.cancelled() {
                return;
            }
            let card = match self.scope {
                Some(scope) => {
                    evidence::indexed_sample(scope, item, self.keep, &privacy, self.stop, false)
                }
                None => evidence::sample(item, self.keep, &privacy, self.stop),
            };
            if self.cancelled() {
                return;
            }
            let id = index + 1;
            if let Some(mut card) = card {
                let key = cache::fingerprint(self.config, item, &card);
                if reuse == Reuse::Allowed
                    && let Some((decision, matched_deep)) =
                        self.cached_match(&cache, &key, item, &privacy, &card)
                {
                    let deep_key = matched_deep.as_deref();
                    if self.scope.is_some() && item.is_dir && deep_key.is_none() {
                        uncertain.consider(item, id, &key, Some(decision));
                    } else if deep_key.is_some() && self.scope.is_some() && item.is_dir {
                        refined_parents.push(*item);
                    }
                    on_key(&item.path, &key, deep_key);
                    let stamp = evidence::live_object_stamp(item)
                        .or_else(|| Some(ObjectStamp::from_entry(item)));
                    send(Event::Identified {
                        path: item.path.clone(),
                        decision: decision.clone(),
                        cached: true,
                        entry: (*item).clone(),
                        stamp,
                    });
                    identified.insert(item.path.clone());
                    done += 1;
                    send(Event::Progress { done, total });
                    continue;
                }
                if skip_requests.contains(&item.path) {
                    // Already identified/failed in the checkpoint: never
                    // silently re-request it during a normal/continue run,
                    // and never drop it silently either -- with no valid
                    // cached decision the item is an honest, retryable
                    // pending result, not an analysis recommendation.
                    failed.insert(item.path.clone());
                    send(Event::Failed {
                        count: 1,
                        reason: tr!("本机缓存已失效，未取得分析结果，可重新识别").into(),
                        paths: vec![item.path.clone()],
                        entries: vec![(*item).clone()],
                        paid: false,
                        stamps: vec![evidence::live_object_stamp(item)],
                    });
                    done += 1;
                    send(Event::Progress { done, total });
                    continue;
                }
                card["id"] = json!(id);
                pending.push(Pending {
                    item,
                    id,
                    key,
                    card,
                    stamp: item_stamp(item),
                });
            } else if skip_requests.contains(&item.path) {
                failed.insert(item.path.clone());
                send(Event::Failed {
                    count: 1,
                    reason: tr!("本机缓存已失效，未取得分析结果，可重新识别").into(),
                    paths: vec![item.path.clone()],
                    entries: vec![(*item).clone()],
                    paid: false,
                    stamps: vec![evidence::live_object_stamp(item)],
                });
                done += 1;
                send(Event::Progress { done, total });
            } else {
                done += 1;
                failed.insert(item.path.clone());
                send(Event::Failed {
                    count: 1,
                    reason: tr!("目录不可读或缺少可用线索").into(),
                    paths: vec![item.path.clone()],
                    entries: vec![(*item).clone()],
                    paid: false,
                    stamps: vec![evidence::live_object_stamp(item)],
                });
                send(Event::Progress { done, total });
            }
        }
        if self.cancelled() {
            return;
        }

        let mut blocked = false;
        for wave in pending.chunks(BATCH * width) {
            if self.cancelled() {
                return;
            }
            let mut missing_rows: Vec<Entry> = Vec::new();
            dispatch(wave, self.stop, &request, |start, result| {
                let batch = &wave[start..wave.len().min(start + BATCH)];
                let reply = match result {
                    Ok(reply) => reply,
                    Err(reason) => {
                        blocked = true;
                        done += batch.len();
                        let entries: Vec<_> = batch.iter().map(|row| row.item.clone()).collect();
                        let paths: Vec<_> = entries.iter().map(|e| e.path.clone()).collect();
                        let stamps: Vec<_> =
                            entries.iter().map(evidence::live_object_stamp).collect();
                        for path in &paths {
                            failed.insert(path.clone());
                        }
                        send(Event::Failed {
                            count: entries.len(),
                            reason,
                            paths,
                            entries,
                            paid: false,
                            stamps,
                        });
                        send(Event::Progress { done, total });
                        return;
                    }
                };
                send(Event::Usage {
                    input: reply.input,
                    output: reply.output,
                });
                if self.cancelled() {
                    return;
                }
                let mut answers = match validated(&reply, &privacy) {
                    Ok(answers) => answers,
                    Err(reason) => {
                        // One malformed/truncated batch must not abort other
                        // batches or later waves. It is a paid failed batch.
                        done += batch.len();
                        let entries: Vec<_> = batch.iter().map(|row| row.item.clone()).collect();
                        let paths: Vec<_> = entries.iter().map(|e| e.path.clone()).collect();
                        let stamps: Vec<_> =
                            entries.iter().map(evidence::live_object_stamp).collect();
                        for path in &paths {
                            failed.insert(path.clone());
                        }
                        send(Event::Failed {
                            count: entries.len(),
                            reason: reason.into(),
                            paths,
                            entries,
                            paid: true,
                            stamps,
                        });
                        send(Event::Progress { done, total });
                        return;
                    }
                };
                let mut updated = false;
                for row in batch {
                    if self.cancelled() {
                        break;
                    }
                    let decision = answers.remove(&row.id);
                    let live = evidence::live_object_stamp(row.item);
                    if let Some(decision) = decision {
                        // The answer was produced from a card sampled before
                        // the request. If the local object changed meanwhile
                        // (type/size/time/identity), never attach the old
                        // answer to the new object.
                        if !row.stamp.still_current(row.item, live.as_ref()) {
                            failed.insert(row.item.path.clone());
                            missing_entries.remove(&row.item.path);
                            send(Event::Failed {
                                count: 1,
                                reason: tr!("项目已变化，请刷新后重新选择").into(),
                                paths: vec![row.item.path.clone()],
                                entries: vec![row.item.clone()],
                                paid: true,
                                stamps: vec![live],
                            });
                            continue;
                        }
                        let stamp = live.or_else(|| Some(row.stamp.clone()));
                        if self.scope.is_some() {
                            if row.item.is_dir {
                                uncertain.consider(row.item, row.id, &row.key, Some(&decision));
                            }
                            cache.insert(row.key.clone(), decision.clone(), stamp);
                            updated = true;
                            on_key(&row.item.path, &row.key, None);
                            send(Event::Identified {
                                path: row.item.path.clone(),
                                decision,
                                cached: false,
                                entry: row.item.clone(),
                                stamp: Some(row.stamp.clone()),
                            });
                            identified.insert(row.item.path.clone());
                        } else {
                            cache.insert(row.key.clone(), decision.clone(), stamp);
                            updated = true;
                            on_key(&row.item.path, &row.key, None);
                            send(Event::Identified {
                                path: row.item.path.clone(),
                                decision,
                                cached: false,
                                entry: row.item.clone(),
                                stamp: Some(row.stamp.clone()),
                            });
                            identified.insert(row.item.path.clone());
                        }
                    } else if self.scope.is_some() {
                        if row.item.is_dir {
                            uncertain.consider(row.item, row.id, &row.key, None);
                        }
                        missing_entries.insert(row.item.path.clone(), row.item.clone());
                    } else {
                        missing_rows.push(row.item.clone());
                        failed.insert(row.item.path.clone());
                    }
                }
                if updated {
                    cache.save();
                }
                if self.cancelled() {
                    return;
                }
                if !missing_rows.is_empty() {
                    for row in &missing_rows {
                        lost(&mut failed, row);
                    }
                    send(incomplete(&missing_rows));
                }
                done += batch.len();
                send(Event::Progress { done, total });
            });
            if self.cancelled() {
                return;
            }
            if blocked {
                // Batches already attempted without a usable answer are paid
                // failures; unattempted targets remain resumable.
                if !missing_entries.is_empty() {
                    let entries: Vec<_> = missing_entries
                        .values()
                        .filter(|e| !identified.contains(&e.path) && !failed.contains(&e.path))
                        .cloned()
                        .collect();
                    for entry in &entries {
                        failed.insert(entry.path.clone());
                    }
                    if !entries.is_empty() {
                        send(incomplete(&entries));
                    }
                }
                let remaining: Vec<_> = targets
                    .iter()
                    .filter(|entry| {
                        !identified.contains(&entry.path)
                            && !failed.contains(&entry.path)
                            && !skipped.contains(&entry.path)
                    })
                    .map(|entry| (*entry).clone())
                    .collect();
                let stamps = remaining.iter().map(evidence::live_object_stamp).collect();
                send(Event::NotStarted {
                    count: remaining.len(),
                    paths: remaining.iter().map(|e| e.path.clone()).collect(),
                    entries: remaining,
                    stamps,
                });
                send(Event::Progress { done, total });
                return;
            }
        }

        if let Some(scope) = self.scope
            && (!uncertain.0.is_empty() || !refined_parents.is_empty())
        {
            let seen: HashSet<&Path> = targets.iter().map(|e| e.path.as_path()).collect();
            let mut parents_to_check = Vec::new();
            let mut children = Vec::new();
            let mut extra = Vec::new();
            let mut parents = HashMap::new();
            for ((_, _, id), (item, key, previous)) in uncertain.0.into_iter().rev() {
                if self.cancelled() {
                    return;
                }
                parents_to_check.push(item);
                let Some(mut card) =
                    evidence::indexed_sample(scope, item, self.keep, &privacy, self.stop, true)
                else {
                    continue;
                };
                // No second charge when a deeper look yields the same evidence.
                let deep = cache::fingerprint(self.config, item, &card);
                if deep == key {
                    continue;
                }
                parents.insert(id, (deep, previous));
                card["id"] = json!(id);
                extra.push(Pending {
                    item,
                    id,
                    key,
                    card,
                    stamp: item_stamp(item),
                });
            }
            let mut child_seen: HashSet<PathBuf> = HashSet::new();
            for item in parents_to_check.into_iter().chain(refined_parents) {
                if children.len() >= BATCH || self.cancelled() {
                    break;
                }
                let remaining = BATCH - children.len();
                children.extend(
                    evidence::unexplored(scope, item, &seen, self.keep, self.stop)
                        .into_iter()
                        .filter(|child| child_seen.insert(child.path.clone()))
                        .take(remaining),
                );
            }
            // Unique paths: first-pass items are deduplicated and a child
            // can have only one immediate parent. Assign fresh, stable IDs.
            for (n, item) in children.iter().enumerate() {
                if self.cancelled() {
                    return;
                }
                let Some(mut card) =
                    evidence::indexed_sample(scope, item, self.keep, &privacy, self.stop, false)
                else {
                    continue;
                };
                let key = cache::fingerprint(self.config, item, &card);
                if reuse == Reuse::Allowed
                    && let Some((decision, matched_deep)) =
                        self.cached_match(&cache, &key, item, &privacy, &card)
                {
                    on_key(&item.path, &key, matched_deep.as_deref());
                    let stamp = evidence::live_object_stamp(item)
                        .or_else(|| Some(ObjectStamp::from_entry(item)));
                    send(Event::Identified {
                        path: item.path.clone(),
                        decision: decision.clone(),
                        cached: true,
                        entry: item.clone(),
                        stamp,
                    });
                    identified.insert(item.path.clone());
                    continue;
                }
                let id = total + n + 1;
                card["id"] = json!(id);
                extra.push(Pending {
                    item,
                    id,
                    key,
                    card,
                    stamp: item_stamp(item),
                });
            }
            if !extra.is_empty() && !self.cancelled() {
                send(Event::Refining { total: extra.len() });
                let mut refined = 0;
                let mut refined_failed: Vec<Entry> = Vec::new();
                for batch in extra.chunks(BATCH) {
                    if self.cancelled() {
                        return;
                    }
                    match request(batch) {
                        Err(reason) => {
                            if !self.cancelled() {
                                let entries: Vec<_> = batch
                                    .iter()
                                    .filter(|row| !identified.contains(&row.item.path))
                                    .map(|row| row.item.clone())
                                    .collect();
                                let stamps: Vec<_> =
                                    entries.iter().map(evidence::live_object_stamp).collect();
                                for entry in &entries {
                                    failed.insert(entry.path.clone());
                                }
                                if !entries.is_empty() {
                                    send(Event::Failed {
                                        count: entries.len(),
                                        paths: entries.iter().map(|e| e.path.clone()).collect(),
                                        entries,
                                        reason,
                                        paid: false,
                                        stamps,
                                    });
                                }
                            }
                            break;
                        }
                        Ok(reply) => {
                            send(Event::Usage {
                                input: reply.input,
                                output: reply.output,
                            });
                            if self.cancelled() {
                                return;
                            }
                            let mut answers = match validated(&reply, &privacy) {
                                Ok(answers) => answers,
                                Err(reason) => {
                                    let entries: Vec<_> = batch
                                        .iter()
                                        .filter(|row| !identified.contains(&row.item.path))
                                        .map(|row| row.item.clone())
                                        .collect();
                                    let stamps: Vec<_> =
                                        entries.iter().map(evidence::live_object_stamp).collect();
                                    for entry in &entries {
                                        failed.insert(entry.path.clone());
                                    }
                                    if !entries.is_empty() {
                                        send(Event::Failed {
                                            count: entries.len(),
                                            paths: entries.iter().map(|e| e.path.clone()).collect(),
                                            entries,
                                            reason: reason.into(),
                                            paid: true,
                                            stamps,
                                        });
                                    }
                                    refined += batch.len();
                                    send(Event::Progress {
                                        done: refined,
                                        total: extra.len(),
                                    });
                                    continue;
                                }
                            };
                            for row in batch {
                                if self.cancelled() {
                                    break;
                                }
                                let live = evidence::live_object_stamp(row.item);
                                if let Some(mut decision) = answers.remove(&row.id) {
                                    if !row.stamp.still_current(row.item, live.as_ref()) {
                                        failed.insert(row.item.path.clone());
                                        missing_entries.remove(&row.item.path);
                                        send(Event::Failed {
                                            count: 1,
                                            reason: tr!("项目已变化，请刷新后重新选择").into(),
                                            paths: vec![row.item.path.clone()],
                                            entries: vec![row.item.clone()],
                                            paid: true,
                                            stamps: vec![live],
                                        });
                                        continue;
                                    }
                                    let deep_key =
                                        if let Some((deep, prior)) = parents.remove(&row.id) {
                                            if let Some(old) = prior {
                                                // A second response must not downgrade a useful
                                                // label to just a category or remove a known kind.
                                                if generic(row.item, &decision)
                                                    || (decision.kind.is_none()
                                                        && !generic(row.item, &old))
                                                {
                                                    decision = old;
                                                } else if decision.kind.is_none() {
                                                    decision.kind = old.kind;
                                                }
                                            }
                                            cache.refine(
                                                row.key.clone(),
                                                deep.clone(),
                                                decision.clone(),
                                                Some(row.stamp.clone()),
                                            );
                                            missing_entries.remove(&row.item.path);
                                            Some(deep)
                                        } else {
                                            cache.insert(
                                                row.key.clone(),
                                                decision.clone(),
                                                Some(row.stamp.clone()),
                                            );
                                            missing_entries.remove(&row.item.path);
                                            None
                                        };
                                    on_key(&row.item.path, &row.key, deep_key.as_deref());
                                    send(Event::Identified {
                                        path: row.item.path.clone(),
                                        decision,
                                        cached: false,
                                        entry: row.item.clone(),
                                        stamp: Some(row.stamp.clone()),
                                    });
                                    identified.insert(row.item.path.clone());
                                } else if row.id > total
                                    && !identified.contains(&row.item.path)
                                    && !failed.contains(&row.item.path)
                                {
                                    refined_failed.push(row.item.clone());
                                }
                            }
                            cache.save();
                        }
                    }
                    refined += batch.len();
                    send(Event::Progress {
                        done: refined,
                        total: extra.len(),
                    });
                }
                if !refined_failed.is_empty() && !self.cancelled() {
                    let mut unique = HashSet::new();
                    let entries: Vec<_> = refined_failed
                        .into_iter()
                        .filter(|entry| {
                            !identified.contains(&entry.path)
                                && !failed.contains(&entry.path)
                                && unique.insert(entry.path.clone())
                        })
                        .collect();
                    for entry in &entries {
                        failed.insert(entry.path.clone());
                    }
                    if !entries.is_empty() {
                        send(incomplete(&entries));
                    }
                }
            }
        }
        if !missing_entries.is_empty() && !self.cancelled() {
            let entries: Vec<_> = missing_entries
                .into_values()
                .filter(|entry| !identified.contains(&entry.path) && !failed.contains(&entry.path))
                .collect();
            if !entries.is_empty() {
                for entry in &entries {
                    failed.insert(entry.path.clone());
                }
                send(incomplete(&entries));
            }
        }
    }
}

fn lost(failed: &mut HashSet<PathBuf>, entry: &Entry) {
    failed.insert(entry.path.clone());
}

fn validated(reply: &Reply, privacy: &Privacy) -> Result<HashMap<usize, Decision>, &'static str> {
    if let Some(reason) = reply.issue {
        return Err(reason);
    }
    parse_checked(&reply.text, privacy).ok_or_else(|| tr!("模型回复格式不符合要求"))
}

fn incomplete(entries: &[Entry]) -> Event {
    Event::Failed {
        count: entries.len(),
        reason: tr!("部分目录未返回有效用途，可重新识别").into(),
        paths: entries.iter().map(|e| e.path.clone()).collect(),
        stamps: entries.iter().map(evidence::live_object_stamp).collect(),
        entries: entries.to_vec(),
        paid: true,
    }
}
