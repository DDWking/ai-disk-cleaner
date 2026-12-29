use super::*;
use std::{cmp::Reverse, collections::HashSet};

pub(super) fn current_item(c: &Candidate, ctx: &Context<'_>) -> bool {
    let path = &c.entry.path;
    if ctx.stopped()
        || stamp(path) != Some(c.identity)
        || ctx.blocked(&c.entry).is_some()
        || fs::symlink_metadata(path).and_then(|m| m.modified()).ok() != Some(c.modified)
    {
        return false;
    }
    let Some(mut card) = ctx.card(path) else {
        return false;
    };
    card.id = c.card.id;
    card == c.card && stamp(path) == Some(c.identity)
}

// Unknown outcome after a crash requires explicit retry, never a silent resend.
pub(super) fn interrupted(d: &mut Draft) {
    for row in &mut d.rows {
        if matches!(row.status, Status::InFlight) {
            row.status = Status::Failed("上次请求中断，未收到完整答复".into())
        }
    }
}

struct Batch {
    indices: Vec<usize>,
    cards: Vec<EvidenceCard>,
    body: serde_json::Value,
    respond: mpsc::Sender<BatchResult>,
}
struct BatchResult {
    indices: Vec<usize>,
    cards: Vec<EvidenceCard>,
    result: Result<serde_json::Value, String>,
}

// Fixed worker count and a bounded work channel. A wave never contains more
// batches than workers; no second wave until this one's replies are drained.
fn pool(parallel: usize, execute: Execute, cfg: &AiConfig) -> mpsc::SyncSender<Batch> {
    let (tx, rx) = mpsc::sync_channel::<Batch>(parallel);
    let queue = Arc::new(Mutex::new(rx));
    for _ in 0..parallel {
        let queue = queue.clone();
        let execute = execute.clone();
        let config = cfg.clone();
        thread::spawn(move || loop {
            let next = queue.lock().unwrap_or_else(|e| e.into_inner()).recv();
            let Ok(Batch {
                indices,
                cards,
                body,
                respond,
            }) = next
            else {
                break;
            };
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(&config, &body)))
                    .unwrap_or_else(|_| Err("请求异常中止".into()));
            let _ = respond.send(BatchResult {
                indices,
                cards,
                result,
            });
        });
    }
    tx
}

struct Coordinator<'a> {
    root: PathBuf,
    dir: PathBuf,
    p: Prepared,
    cfg: AiConfig,
    live: &'a Live,
    draft: Draft,
    cache: Cache,
    queue: mpsc::SyncSender<Batch>,
    parallel: usize,
    saved: Option<usize>,
    cache_warning: bool,
    next_id: u32,
}

pub(super) fn run(
    root: PathBuf,
    p: Prepared,
    cfg: AiConfig,
    live: &Live,
    rx: mpsc::Receiver<Action>,
    mode: Mode,
    execute: Execute,
    parallel: usize,
) -> Result<(), String> {
    let dir = directory(&root);
    let b = Binding::new(&p, &cfg)?;
    let cache = Cache::load(&dir);
    let event = live.lock().clone();
    let mut d = match mode {
        Mode::New | Mode::Refresh => Draft::new(&p, b, &event, mode == Mode::Refresh),
        Mode::Resume | Mode::RetryFailed => {
            let ledger = Ledger::read(&dir, &b.scope)?;
            let mut d = checkpoint(&dir, &b)
                .filter(|d| !ledger.contains(&d.job_id) && d.valid(&p, &b, &cfg))
                .ok_or("断点不存在或已失效，请重新确认范围")?;
            interrupted(&mut d);
            d.job_id = event.job_id;
            d.scan_id = event.scan_id;
            d.generation = event.generation;
            if mode == Mode::RetryFailed
                && !d.rows.iter().any(|r| matches!(r.status, Status::Failed(_)))
            {
                return Err("没有可重试的失败项".into());
            }
            d
        }
    };
    let ctx = Context::new(&p.snapshot, &cfg.api_key).ok_or(STALE)?;
    for (r, c) in d.rows.iter_mut().zip(&p.items) {
        if !current_item(c, &ctx) {
            return Err(STALE.into());
        }
        if !d.refresh && matches!(r.status, Status::New) {
            if let Some((deep, answer)) = cache.lookup(&r.key, c, &ctx, &cfg) {
                r.deep = deep;
                r.status = Status::Done {
                    answer,
                    cached: true,
                };
            }
        }
    }
    let queue = pool(parallel, execute, &cfg);
    let mut task = Coordinator {
        root,
        dir,
        p,
        cfg,
        live,
        draft: d,
        cache,
        queue,
        parallel,
        saved: None,
        cache_warning: false,
        next_id: 0,
    };
    let mut action = if mode == Mode::RetryFailed {
        Action::Retry
    } else {
        Action::Resume
    };
    loop {
        if action == Action::Cancel || task.stopping() {
            return task.cancel();
        }
        task.validate_scope()?;
        task.persist();
        if action == Action::AbandonFailed && task.running() {
            task.abandon_unresolved();
        } else if action != Action::Save && task.running() {
            task.round(action)?
        }
        if task.stopping() {
            return task.cancel();
        }
        task.persist();
        task.validate_scope()?;
        if task.draft.complete() && task.running() {
            match task.publish()? {
                Publish::Committed => return Ok(()),
                Publish::RetryLocal => {
                    action = rx.recv().map_err(|_| "任务已退出")?;
                    continue;
                }
                Publish::Interrupted => {}
            }
        }
        if task.stopping() {
            return task.cancel();
        }
        {
            let mut e = live.lock();
            if e.phase == Phase::Pausing {
                let frozen = e.payload.percent;
                e.payload = task.progress();
                e.payload.percent = frozen;
                e.phase = Phase::Paused;
                live.push(&mut e);
            } else if e.phase.running() {
                e.payload = task.progress();
                e.phase = Phase::Incomplete;
                live.push(&mut e);
            } else if e.phase.terminal() {
                return Ok(());
            }
        }
        // Idle workers are parked on commands, never on a timer.
        action = rx.recv().map_err(|_| "任务已退出")?;
    }
}

enum Publish {
    Committed,
    RetryLocal,
    Interrupted,
}
impl Coordinator<'_> {
    fn stopping(&self) -> bool {
        let phase = self.live.lock().phase;
        phase.terminal() || phase == Phase::Cancelling
    }
    fn running(&self) -> bool {
        self.live.lock().phase.running()
    }
    fn validate_scope(&self) -> Result<(), String> {
        if !self.p.snapshot.current()
            || !config_matches(&self.p, &ai_config::read_for_prepare(&self.root)?)
        {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn progress(&self) -> Progress {
        let mut p = Progress::from_draft(&self.draft);
        p.saved = self.saved;
        if self.saved.is_none() {
            p.storage_warning = Some(UNSAVED.into())
        } else if self.cache_warning {
            p.storage_warning = Some("本机响应缓存保存失败".into())
        }
        p
    }
    fn report(&self, phase: Phase) {
        let p = self.progress();
        let mut e = self.live.lock();
        if e.phase.running() {
            e.phase = phase;
            e.payload = p;
            self.live.push(&mut e)
        } else if e.phase == Phase::Pausing {
            e.payload.usage = p.usage;
            e.payload.saved = p.saved;
            e.payload.storage_warning = p.storage_warning;
            self.live.push(&mut e)
        }
    }
    fn persist(&mut self) {
        if self.stopping() {
            return;
        }
        let cache = self.cache.stage(&self.dir);
        let file = save_checkpoint(&self.dir, &self.draft);
        let checked = self
            .draft
            .rows
            .iter()
            .filter(|r| matches!(r.status, Status::Done { .. }))
            .count();
        // Only final same-directory replaces share the cancellation gate.
        let e = self.live.lock();
        if e.phase.terminal() {
            return;
        }
        self.cache_warning |= cache
            .and_then(|f| f.map(Staged::commit).transpose())
            .is_err();
        if e.phase == Phase::Cancelling {
            return;
        }
        self.saved = file.and_then(Staged::commit).ok().map(|_| checked);
        if self.saved.is_none() {
            let _ = fs::remove_file(draft_path(&self.dir, &self.draft.scope));
        }
    }
    fn cancel(&mut self) -> Result<(), String> {
        let cache = self.cache.stage(&self.dir);
        let mut e = self.live.lock();
        if e.phase != Phase::Cancelling {
            return Ok(());
        }
        let _ = cache.and_then(|f| f.map(Staged::commit).transpose());
        let removed = fs::remove_file(draft_path(&self.dir, &self.draft.scope));
        let total = e.payload.total;
        e.payload = Progress {
            total,
            not_started: total,
            usage: self.draft.usage.clone(),
            ..Default::default()
        };
        if removed.is_err_and(|err| err.kind() != std::io::ErrorKind::NotFound) {
            e.payload.storage_warning = Some("无法清除本机断点，请手动清除".into())
        }
        e.phase = Phase::Cancelled;
        self.live.push(&mut e);
        Ok(())
    }
    fn publish(&mut self) -> Result<Publish, String> {
        let b = Binding::new(&self.p, &self.cfg)?;
        if !self.draft.valid(&self.p, &b, &self.cfg) {
            return Err(STALE.into());
        }
        self.report(Phase::Saving);
        if !self.running() {
            return Ok(Publish::Interrupted);
        }
        published::stamp_sources(&mut self.draft, &self.p);
        let staged = Ledger::read(&self.dir, &self.draft.scope)
            .and_then(|l| l.stage(&self.dir, &self.draft));
        let receipt = staged
            .as_ref()
            .ok()
            .map(|(_, time)| published::receipt(&self.draft, &self.p, *time));
        let details = published::DetailCards::from_decisions(&self.draft, &self.p);
        self.validate_scope()?;
        if !self.draft.valid(&self.p, &b, &self.cfg) {
            return Err(STALE.into());
        }
        let mut e = self.live.lock();
        if e.phase != Phase::Saving
            || e.job_id != self.draft.job_id
            || e.scan_id != self.draft.scan_id
            || e.generation != self.draft.generation
            || !self.draft.complete()
        {
            return Ok(Publish::Interrupted);
        }
        if staged.and_then(|(file, _)| file.commit()).is_err() {
            e.phase = Phase::SaveFailed;
            e.payload.error = Some("保存建议失败，可在本机重试保存，不会请求模型".into());
            self.live.push(&mut e);
            return Ok(Publish::RetryLocal);
        }
        let _ = fs::remove_file(draft_path(&self.dir, &self.draft.scope));
        // Install only after the formal ledger commit, never on a retry or a draft.
        *self.p.snapshot.detail_cards.write().unwrap_or_else(|e| e.into_inner()) = details;
        e.phase = Phase::Published;
        e.payload.percent = 100;
        e.payload.progress_capped = false;
        e.payload.published = receipt;
        self.live.push(&mut e);
        Ok(Publish::Committed)
    }
    fn abandon_unresolved(&mut self) {
        for (row, item) in self.draft.rows.iter_mut().zip(&self.p.items) {
            if matches!(row.status, Status::Done { .. }) {
                continue;
            }
            let reason = match &row.status {
                Status::Failed(msg)
                    if msg.contains("超时")
                        || msg.contains("网络")
                        || msg.contains("连接")
                        || msg.contains("限流")
                        || msg.contains("繁忙")
                        || msg.contains("中断") =>
                {
                    "transport_failed"
                }
                _ => "retry_exhausted",
            };
            row.deep = None;
            row.abandon_reason = Some(reason.into());
            row.status = Status::Done {
                answer: Answer::Insufficient {
                    id: item.card.id,
                    status: wire::Abstention::Insufficient,
                },
                cached: false,
            };
        }
    }
    fn round(&mut self, action: Action) -> Result<(), String> {
        // Freeze the allowed set BEFORE changing any status. No negative
        // selection (e.g. `!done`) can bridge retry and resume.
        let targets: Vec<usize> = self
            .draft
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                matches!(
                    (action, &r.status),
                    (Action::Resume, Status::New) | (Action::Retry, Status::Failed(_))
                )
                .then_some(i)
            })
            .collect();
        let selected: HashSet<_> = targets.iter().copied().collect();
        self.report(Phase::Running);
        if !self.dispatch(&targets, action, false)? || !self.running() {
            return Ok(());
        }
        let eligible = |i: &usize| action == Action::Resume || selected.contains(i);
        let mut weak: Vec<_> = self
            .draft
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match &r.status {
                Status::Weak(answer) if eligible(&i) => {
                    Some((Reverse((answer.is_none(), self.p.items[i].entry.size)), i))
                }
                _ => None,
            })
            .collect();
        weak.sort_unstable();
        for (_, i) in weak {
            if !self.running() {
                return Ok(());
            }
            let c = &self.p.items[i];
            let ctx = Context::new(&self.p.snapshot, &self.cfg.api_key).ok_or(STALE)?;
            if !current_item(c, &ctx) {
                return Err(STALE.into());
            }
            let count = if c.parent_id.is_some() {
                &mut self.draft.deep_children
            } else {
                &mut self.draft.deep_parents
            };
            let row = &mut self.draft.rows[i];
            if *count < BATCH {
                if let Some(card) = ctx.deeper(c) {
                    row.deep = Some(deep_key(&row.key, &card));
                    row.status = Status::PendingDeep;
                    *count += 1;
                    continue;
                }
            }
            if let Status::Weak(Some(answer)) = &row.status {
                self.cache.insert(row, answer);
                row.status = Status::Done {
                    answer: answer.clone(),
                    cached: false,
                };
            } else {
                row.status = Status::Failed(wire::MISSING.into())
            }
        }
        let deep: Vec<_> = self
            .draft
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (eligible(&i) && matches!(r.status, Status::PendingDeep)).then_some(i)
            })
            .collect();
        if !deep.is_empty() {
            self.persist();
            self.dispatch(&deep, action, true)?;
        }
        Ok(())
    }

    // Bound each wave to at most `parallel` batches. Each immutable batch and
    // its result travel together; no global lookup by a provider-supplied ID.
    fn dispatch(&mut self, targets: &[usize], action: Action, deep: bool) -> Result<bool, String> {
        let phase = if deep {
            Phase::Refining
        } else {
            Phase::Running
        };
        for wave in targets.chunks(BATCH * self.parallel) {
            let (tx, rx) = mpsc::channel();
            for batch in wave.chunks(BATCH) {
                if !self.running() {
                    break;
                }
                self.validate_scope()?;
                let ctx = Context::new(&self.p.snapshot, &self.cfg.api_key).ok_or(STALE)?;
                let mut cards = Vec::new();
                for &i in batch {
                    let c = &self.p.items[i];
                    let r = &self.draft.rows[i];
                    assert!(matches!(
                        (deep, action, &r.status),
                        (false, Action::Resume, Status::New)
                            | (false, Action::Retry, Status::Failed(_))
                            | (true, _, Status::PendingDeep)
                    ));
                    if !current_item(c, &ctx) {
                        return Err(STALE.into());
                    }
                    let mut card =
                        verified_card(c, &ctx, &r.key, r.deep.as_deref()).ok_or(STALE)?;
                    self.next_id = self.next_id.checked_add(1).ok_or("请求数量超过上限")?;
                    card.id = self.next_id;
                    cards.push(card);
                }
                let body = wire::request(&self.cfg, &cards);
                // Record ambiguous in-flight work before sending. A crash now
                // requires an explicit retry, never an automatic paid resume.
                let prior: Vec<_> = batch
                    .iter()
                    .map(|&i| std::mem::replace(&mut self.draft.rows[i].status, Status::InFlight))
                    .collect();
                self.persist();
                let e = self.live.lock();
                if !e.phase.running() {
                    for (&i, status) in batch.iter().zip(prior) {
                        self.draft.rows[i].status = status;
                    }
                    break;
                }
                self.queue
                    .try_send(Batch {
                        indices: batch.to_vec(),
                        cards,
                        body,
                        respond: tx.clone(),
                    })
                    .map_err(|_| "无法提交本批请求")?;
                self.draft.usage.requests += 1;
                drop(e);
                self.report(phase);
            }
            drop(tx);
            let mut network_failed = false;
            for BatchResult {
                indices,
                cards,
                result,
            } in rx
            {
                if let Ok(v) = &result {
                    self.draft.usage.record(v)
                }
                if self.stopping() {
                    continue;
                }
                self.validate_scope()?;
                let rows = match &result {
                    Err(message) => {
                        network_failed = true;
                        vec![Err(message.as_str()); indices.len()]
                    }
                    Ok(v) => wire::parse(v, &cards, &indices, &self.p, &self.cfg),
                };
                for (i, res) in indices.into_iter().zip(rows) {
                    let r = &mut self.draft.rows[i];
                    assert!(matches!(r.status, Status::InFlight));
                    r.status = match res {
                        Ok(a) if r.deep.is_none() && a.uncertain(&self.p.items[i]) => {
                            Status::Weak(Some(a))
                        }
                        Ok(a) => {
                            self.cache.insert(r, &a);
                            Status::Done {
                                answer: a,
                                cached: false,
                            }
                        }
                        Err(wire::MISSING) if r.deep.is_none() => Status::Weak(None),
                        Err(msg) => Status::Failed(msg.into()),
                    }
                }
                self.persist();
                self.report(phase);
            }
            if network_failed || !self.running() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
