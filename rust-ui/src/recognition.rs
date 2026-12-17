use super::*;
use dashao_huo::tr;
use dashao_huo::{
    ai::{self, Event},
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
    restoring: HashMap<PathBuf, Arc<AtomicBool>>,
    pub checkpoint: Option<(PathBuf, ai::CheckpointInfo)>,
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
    fn cancel_restores(&mut self, path: Option<&std::path::Path>) {
        self.restoring.retain(|root, stop| {
            let cancel = path.is_none_or(|p| scan::overlaps(root, p));
            if cancel {
                stop.store(true, Ordering::Release);
            }
            !cancel
        });
    }
    pub fn stop(&mut self) {
        self.cancel_restores(None);
        if let Some(stop) = &self.active {
            stop.store(true, Ordering::Relaxed);
        }
    }
    pub fn invalidate(&mut self, path: &std::path::Path) {
        self.cancel_restores(Some(path));
        if scan::overlaps(&self.origin, path)
            && let Some(stop) = &self.active
        {
            stop.store(true, Ordering::Relaxed);
        }
        self.decisions.retain(|key, _| !scan::overlaps(key, path));
    }
    pub fn protect(&mut self, keep: &KeepList) {
        self.decisions.retain(|key, _| !keep.covers(key));
    }
    pub fn restore(&self, page: &mut Page, keep: &KeepList) {
        page.apply_recognition(&self.decisions, keep);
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
    pub fn restore_ai_cache(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        // Load once per disk in the background, even if there are no AI results.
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
        if !self.keep_loaded
            || self.keep_busy
            || self.cleanup.executing()
            || self.ai.waiting
            || (self.ai.active.is_some() && scan::overlaps(&self.ai.origin, &root))
        {
            return;
        }
        let Some(page) = std::iter::once(&self.page)
            .chain(&self.cache)
            .find(|p| p.path == root && p.status == Status::Ready && !p.sample())
        else {
            return;
        };
        let items: Vec<_> = page
            .entries
            .iter()
            .filter(|e| e.is_dir && e.complete && !self.ai.decisions.contains_key(&e.path))
            .cloned()
            .collect();
        if items.is_empty() {
            return;
        }
        let scope = ai::Scope {
            // Match the environment hints used by the drive-wide job, even
            // when this page only shows a directory several levels down.
            root: drive_root(&root).unwrap_or(&root).to_owned(),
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
                hits.retain(|path, _| !this.ai.decisions.contains_key(path));
                if hits.is_empty()
                    || stop.load(Ordering::Acquire)
                    || !this.keep_loaded
                    || this.keep_busy
                {
                    return;
                }
                if let Some(page) = std::iter::once(&mut this.page)
                    .chain(&mut this.cache)
                    .find(|p| p.path == root)
                {
                    page.apply_recognition(&hits, &this.keep);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn refresh_ai_checkpoint(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.recognition_root().map(Path::to_owned) else {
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
                // A slow read from a drive we already left must not replace
                // the checkpoint summary for the current drive.
                if this.recognition_root() == Some(root.as_path()) {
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
        self.ai.cancel_restores(None);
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

    pub fn identify_run(&mut self, mode: ai::RunMode, reuse: ai::Reuse, cx: &mut Context<Self>) {
        if self.ai.active.is_some() {
            self.ai.stop();
            self.ai.status = tr!("正在停止，等待当前请求结束…").into();
            cx.notify();
            return;
        }
        let Some(root) = self
            .recognition_root()
            .filter(|root| self.can_identify(root))
        else {
            return;
        };
        let root = root.to_owned();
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
        self.ai.cancel_restores(Some(&root));
        self.ai.active = Some(stop.clone());
        self.ai.origin = root.clone();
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
            let info = ai::run_drive(&config, &keep, &signal, scope, mode, reuse, |event| {
                #[cfg(feature = "automation")]
                trace.observe(&event);
                if let Event::Usage { input, output } = &event {
                    usage.input = usage.input.saturating_add(*input);
                    usage.output = usage.output.saturating_add(*output);
                }
                if tx.send(JobMessage::Event(event)).is_err() {
                    signal.store(true, Ordering::Relaxed);
                }
            });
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
        cx.spawn(async move |this, cx| {
            let mut pending_count = 0;
            let mut tokens = 0u64;
            let mut refining = false;
            let mut error = String::new();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut events = Vec::new();
                let mut indexed = None;
                let mut finished = false;
                let mut completed_usage = None;
                let mut completed_info = None;
                while events.len() < 2048 {
                    match rx.try_recv() {
                        Ok(JobMessage::Event(e)) => events.push(e),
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
                if events.is_empty() && indexed.is_none() && !finished {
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
                            }
                            this.ai.status = tr!("正在整理目录线索…").into();
                        }
                        let mut updates = HashMap::new();
                        for e in events {
                            match e {
                                Event::Usage { input, output } => {
                                    this.ai.record(input, output);
                                    tokens = tokens.saturating_add(input).saturating_add(output);
                                }
                                Event::Identified { path, decision, .. }
                                    if !cancelled
                                        && path.starts_with(&root)
                                        && !this.keep.covers(&path) =>
                                {
                                    updates.insert(path, decision);
                                }
                                Event::NotStarted { count, .. } => pending_count = count,
                                Event::Failed { reason, .. } => {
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
                                    this.ai.status.push_str(&tr!(" · {} Token", tokens));
                                }
                                _ => (),
                            }
                        }
                        if !updates.is_empty() {
                            for page in std::iter::once(&mut this.page).chain(&mut this.cache) {
                                if scan::overlaps(&root, &page.path) {
                                    page.apply_recognition(&updates, &this.keep);
                                }
                            }
                            this.ai.decisions.extend(updates);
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
                            let new_requests = info.identified.saturating_sub(info.cached);
                            let mut note = if cancelled {
                                tr!(
                                    "已停止 · 已识别 {} 项（缓存复用 {} · 新请求 {}）",
                                    info.identified,
                                    info.cached,
                                    new_requests
                                )
                            } else if info.total == 0 && error.is_empty() {
                                tr!("没有需要识别的文件夹").to_owned()
                            } else {
                                tr!(
                                    "已识别 {} 项（缓存复用 {} · 新请求 {}）",
                                    info.identified,
                                    info.cached,
                                    new_requests
                                )
                            };
                            if !cancelled && info.failed > 0 {
                                note.push_str(&tr!(" · 失败 {} 项", info.failed));
                            }
                            if !cancelled && info.not_started > 0 {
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
                            if !cancelled && (!error.is_empty() || info.last_error.is_some()) {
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
    fn refreshing_a_child_cancels_only_overlapping_offline_reads() {
        let mut state = Recognition::default();
        let root = PathBuf::from(r"Q:\");
        let old = Arc::new(AtomicBool::new(false));
        let unrelated = Arc::new(AtomicBool::new(false));
        state.restoring.insert(root.clone(), old.clone());
        state
            .restoring
            .insert(PathBuf::from(r"R:\"), unrelated.clone());
        state.invalidate(&root.join("project"));
        assert!(old.load(Ordering::Acquire));
        assert!(!unrelated.load(Ordering::Acquire));
        assert_eq!(state.restoring.len(), 1);
        state.stop();
        assert!(unrelated.load(Ordering::Acquire));
        assert!(state.restoring.is_empty());
    }
    #[::core::prelude::v1::test]
    fn unrelated_refresh_preserves_job_and_reopening_a_page_restores_its_own_results() {
        let origin = PathBuf::from(r"Q:\");
        let nested = origin.join("Examples");
        let path = nested.join("Workbench");
        let signal = Arc::new(AtomicBool::new(false));
        let mut job = Recognition {
            active: Some(signal.clone()),
            origin,
            ..Default::default()
        };
        job.decisions.insert(
            path.clone(),
            ai::Decision {
                purpose: "工作文件".into(),
                ..Default::default()
            },
        );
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
        assert!(listed(other).purpose(0).is_none());
        assert_eq!(listed(nested.clone()).purpose(0).unwrap().0, "工作文件");
        job.invalidate(&nested);
        assert!(signal.load(Ordering::Relaxed));
        assert!(!job.decisions.contains_key(&path));
    }
}
