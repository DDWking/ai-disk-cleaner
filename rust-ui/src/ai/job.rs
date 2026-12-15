//! One coordinator owns progress, cache commits and publication. Workers only
//! return replies: the order of responses must not affect path assignment.
use super::*;
use std::{collections::BTreeMap, sync::mpsc, thread};

const PARALLEL: usize = 4;
const LARGE: u64 = 500 * 1024 * 1024;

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

    pub(super) fn cached<'a>(
        &self,
        cache: &'a Cache,
        key: &str,
        item: &Entry,
        privacy: &Privacy,
    ) -> Option<&'a Decision> {
        let decision = cache.get(key)?;
        if let Some(expected) = cache.deep_key(key) {
            let card =
                evidence::indexed_sample(self.scope?, item, self.keep, privacy, self.stop, true)?;
            if cache::fingerprint(self.config, item, &card) != expected {
                return None;
            }
        }
        (!self.cancelled()).then_some(decision)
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
        mut send: impl FnMut(Event),
        path: Option<PathBuf>,
        reuse: Reuse,
        request: impl Fn(&[Pending<'_>]) -> Result<Reply, String> + Sync,
    ) {
        let targets: Vec<_> = items
            .iter()
            .take_while(|_| !self.cancelled())
            .filter(|item| evidence::eligible(item, self.keep))
            .collect();
        if self.cancelled() {
            return;
        }
        let total = targets.len();
        let mut done = 0;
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
        let mut missing = 0usize;
        for (wave, entries) in targets.chunks(BATCH * width).enumerate() {
            let mut pending = Vec::new();
            for (i, &item) in entries.iter().enumerate() {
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
                if let Some(mut card) = card {
                    let key = cache::fingerprint(self.config, item, &card);
                    let id = wave * BATCH * width + i + 1;
                    let deep_key = cache.deep_key(&key);
                    if reuse == Reuse::Allowed
                        && let Some(decision) = self.cached(&cache, &key, item, &privacy)
                    {
                        if self.scope.is_some() && deep_key.is_none() {
                            uncertain.consider(item, id, &key, Some(decision));
                        } else if deep_key.is_some() && self.scope.is_some_and(|s| !s.filtered) {
                            // A refined parent can have an independent child label to restore.
                            refined_parents.push(item);
                        }
                        send(Event::Identified {
                            path: item.path.clone(),
                            decision: decision.clone(),
                            cached: true,
                        });
                    } else {
                        card["id"] = json!(id);
                        pending.push(Pending {
                            item,
                            id,
                            key,
                            card,
                        });
                        continue;
                    }
                } else {
                    send(Event::Failed {
                        count: 1,
                        reason: tr!("目录不可读或缺少可用线索").into(),
                    });
                }
                done += 1;
                send(Event::Progress { done, total });
            }
            let mut blocked = false;
            let mut usable_batch = false;
            dispatch(&pending, self.stop, &request, |start, result| {
                let batch = &pending[start..pending.len().min(start + BATCH)];
                let reply = match result {
                    Ok(reply) => reply,
                    Err(reason) => {
                        blocked = true;
                        done += batch.len();
                        send(Event::Failed {
                            count: batch.len(),
                            reason,
                        });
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
                        done += batch.len();
                        send(Event::Failed {
                            count: batch.len(),
                            reason: reason.into(),
                        });
                        send(Event::Progress { done, total });
                        return;
                    }
                };
                usable_batch = true;
                let mut updated = false;
                let mut failed = 0;
                for row in batch {
                    if self.cancelled() {
                        break;
                    }
                    let decision = answers.remove(&row.id);
                    if self.scope.is_some() {
                        uncertain.consider(row.item, row.id, &row.key, decision.as_ref());
                        if decision.is_none() {
                            missing += 1;
                        }
                    } else if decision.is_none() {
                        failed += 1;
                    }
                    if let Some(decision) = decision {
                        cache.insert(row.key.clone(), decision.clone());
                        updated = true;
                        send(Event::Identified {
                            path: row.item.path.clone(),
                            decision,
                            cached: false,
                        });
                    }
                }
                if updated {
                    cache.save();
                }
                if self.cancelled() {
                    return;
                }
                if failed > 0 {
                    send(incomplete(failed));
                }
                done += batch.len();
                send(Event::Progress { done, total });
            });
            if self.cancelled() {
                return;
            }
            // Stop subsequent spending on a transport failure or a wave
            // with no readable replies. Jobs not yet attempted are not failures.
            if blocked || (!pending.is_empty() && !usable_batch) {
                if missing > 0 {
                    send(incomplete(missing));
                }
                send(Event::Progress { done, total });
                if done < total {
                    send(Event::NotStarted {
                        count: total - done,
                    });
                }
                return;
            }
        }
        if let Some(scope) = self.scope
            && (!uncertain.0.is_empty() || !refined_parents.is_empty())
        {
            let seen = targets
                .iter()
                .map(|e| e.path.as_path())
                .collect::<HashSet<_>>();
            let mut parents_to_check = Vec::new();
            let mut children = Vec::new();
            let mut extra = Vec::new();
            let mut parents = HashMap::new();
            for ((_, _, id), (item, key, previous)) in uncertain.0.into_iter().rev() {
                if self.cancelled() {
                    return;
                }
                if !scope.filtered {
                    parents_to_check.push(item);
                }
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
                });
            }
            for item in parents_to_check.into_iter().chain(refined_parents) {
                if children.len() >= BATCH || self.cancelled() {
                    break;
                }
                let remaining = BATCH - children.len();
                children.extend(
                    evidence::unexplored(scope, item, &seen, self.keep, self.stop)
                        .into_iter()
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
                    && let Some(decision) = self.cached(&cache, &key, item, &privacy)
                {
                    send(Event::Identified {
                        path: item.path.clone(),
                        decision: decision.clone(),
                        cached: true,
                    });
                    continue;
                }
                let id = total + n + 1;
                card["id"] = json!(id);
                extra.push(Pending {
                    item,
                    id,
                    key,
                    card,
                });
            }
            if !extra.is_empty() && !self.cancelled() {
                send(Event::Refining { total: extra.len() });
                let mut refined = 0;
                for batch in extra.chunks(BATCH) {
                    if self.cancelled() {
                        return;
                    }
                    missing += batch.iter().filter(|row| row.id > total).count();
                    match request(batch) {
                        Err(reason) => {
                            if !self.cancelled() {
                                send(Event::Failed {
                                    count: missing,
                                    reason,
                                });
                            }
                            return;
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
                                    send(Event::Failed {
                                        count: missing,
                                        reason: reason.into(),
                                    });
                                    return;
                                }
                            };
                            for row in batch {
                                if self.cancelled() {
                                    break;
                                }
                                if let Some(mut decision) = answers.remove(&row.id) {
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
                                        } else {
                                            missing -= 1;
                                        }
                                        cache.refine(row.key.clone(), deep, decision.clone());
                                    } else {
                                        missing -= 1;
                                        cache.insert(row.key.clone(), decision.clone());
                                    }
                                    send(Event::Identified {
                                        path: row.item.path.clone(),
                                        decision,
                                        cached: false,
                                    });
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
            }
        }
        if missing > 0 && !self.cancelled() {
            send(incomplete(missing));
        }
    }
}

fn validated(reply: &Reply, privacy: &Privacy) -> Result<HashMap<usize, Decision>, &'static str> {
    if let Some(reason) = reply.issue {
        return Err(reason);
    }
    parse_checked(&reply.text, privacy).ok_or_else(|| tr!("模型回复格式不符合要求"))
}

fn incomplete(count: usize) -> Event {
    Event::Failed {
        count,
        reason: tr!("部分目录未返回有效用途，可重新识别").into(),
    }
}
