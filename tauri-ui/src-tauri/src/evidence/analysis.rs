//! P2. ScanManager serializes ticket consumption and replacement of the active
//! slot. One coordinator owns the draft. No network work holds either lock.
mod published;
mod review;
pub(crate) use review::Review;
mod store;
#[cfg(all(test, windows))]
mod tests;
mod wire;
mod worker;

use super::*;
use ai_config::AiConfig;
pub(crate) use published::{history, DetailCard, DetailCards, Receipt, Recovery};
use serde::Deserialize;
use std::{
    fs,
    sync::{mpsc, Mutex, MutexGuard},
    thread,
};
use store::*;
use tauri::Emitter;
use wire::{Answer, Execute};
use worker::{current_item, interrupted};

const BATCH: usize = 12;
const DEFAULT_PARALLEL: usize = 2;
const MAX_PARALLEL: usize = 4;
const STALE: &str = "扫描、保护范围、目录证据或 AI 配置已变化，请重新扫描并确认";
const UNSAVED: &str = "本轮不能跨重启续跑";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Mode {
    New,
    Refresh,
    Resume,
    RetryFailed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Preparing,
    Running,
    Refining,
    Pausing,
    Paused,
    Incomplete,
    Saving,
    SaveFailed,
    Cancelling,
    Cancelled,
    Invalidated,
    Published,
}
impl Phase {
    fn terminal(self) -> bool {
        matches!(self, Self::Cancelled | Self::Invalidated | Self::Published)
    }
    fn running(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Running | Self::Refining | Self::Saving
        )
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    requests: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
    reported_requests: u64,
}
impl Usage {
    fn record(&mut self, v: &serde_json::Value) {
        let u = &v["usage"];
        let input = u["prompt_tokens"].as_u64();
        let output = u["completion_tokens"].as_u64();
        let total = u["total_tokens"].as_u64();
        if input.is_some() || output.is_some() || total.is_some() {
            self.reported_requests += 1;
        }
        self.prompt_tokens = self.prompt_tokens.saturating_add(input.unwrap_or(0));
        self.completion_tokens = self.completion_tokens.saturating_add(output.unwrap_or(0));
        self.total_tokens = self.total_tokens.saturating_add(
            total
                .or_else(|| input.zip(output).map(|(a, b)| a.saturating_add(b)))
                .unwrap_or(0),
        );
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Gap {
    object_id: String,
    display_name: String,
    reason: String,
}
#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    total: usize,
    checked: usize,
    cached: usize,
    failed: usize,
    not_started: usize,
    checking: usize,
    saved: Option<usize>,
    percent: usize,
    progress_capped: bool,
    #[serde(flatten)]
    usage: Usage,
    gaps: Vec<Gap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    storage_warning: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    published: Option<Receipt>,
}
impl Progress {
    fn from_draft(d: &Draft) -> Self {
        let mut p = Self {
            total: d.rows.len(),
            usage: d.usage.clone(),
            ..Default::default()
        };
        for r in &d.rows {
            match &r.status {
                Status::New => p.not_started += 1,
                Status::Failed(reason) => {
                    p.failed += 1;
                    p.gaps.push(Gap {
                        object_id: r.object_id.clone(),
                        display_name: r
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        reason: reason.clone(),
                    });
                }
                Status::Done { cached, .. } => {
                    p.checked += 1;
                    p.cached += usize::from(*cached);
                }
                _ => p.checking += 1,
            }
        }
        p.percent = p.checked * 100 / p.total.max(1);
        p.progress_capped = p.percent > 95;
        p.percent = p.percent.min(95);
        p
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Event {
    scan_id: u64,
    job_id: String,
    generation: u64,
    seq: u64,
    #[serde(rename = "type")]
    phase: Phase,
    payload: Progress,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Pause,
    Resume,
    Retry,
    AbandonFailed,
    Cancel,
    Save,
}
type Sink = Arc<dyn Fn(Event) + Send + Sync>;
pub(crate) struct Live {
    state: Mutex<Event>,
    wake: mpsc::Sender<Action>,
    sink: Sink,
}
impl Live {
    fn lock(&self) -> MutexGuard<'_, Event> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    // Enqueue in exactly the same order as the state transitions. No wire or
    // disk data in an event, no subsequent callback mutates this snapshot.
    fn push(&self, e: &mut Event) {
        e.seq += 1;
        (self.sink)(e.clone())
    }
    fn invalidate(&self, msg: &str) {
        let mut e = self.lock();
        if !e.phase.terminal() {
            e.phase = Phase::Invalidated;
            e.payload.error = Some(msg.into());
            self.push(&mut e);
            let _ = self.wake.send(Action::Cancel);
        }
    }
    fn control(&self, mut a: Action) -> Result<(), String> {
        let mut e = self.lock();
        e.phase = match a {
            Action::Cancel if !e.phase.terminal() && e.phase != Phase::Cancelling => {
                Phase::Cancelling
            }
            Action::Pause if e.phase.running() => Phase::Pausing,
            Action::Resume | Action::Retry if e.phase == Phase::SaveFailed => {
                a = Action::Save;
                Phase::Saving
            }
            Action::Resume
                if e.phase == Phase::Paused
                    || (e.phase == Phase::Incomplete
                        && (e.payload.not_started > 0 || e.payload.checking > 0)) =>
            {
                Phase::Running
            }
            Action::Retry
                if matches!(e.phase, Phase::Paused | Phase::Incomplete) && e.payload.failed > 0 =>
            {
                Phase::Running
            }
            Action::AbandonFailed if e.phase == Phase::Incomplete => Phase::Saving,
            _ => return Err("当前任务状态不允许此操作或没有对应目标".into()),
        };
        self.push(&mut e);
        if a != Action::Pause {
            self.wake.send(a).map_err(|_| "任务已结束")?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct AnalysisManager {
    active: Option<Arc<Live>>,
    pub review: Arc<Review>,
    generation: u64,
}
impl AnalysisManager {
    pub fn busy(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|j| !j.lock().phase.terminal())
    }
    pub fn available(&self, refresh: bool) -> bool {
        !self.busy()
            || (refresh
                && self.active.as_ref().is_some_and(|j| {
                    matches!(
                        j.lock().phase,
                        Phase::Paused | Phase::Incomplete | Phase::SaveFailed
                    )
                }))
    }
    pub fn get(&self, id: &str) -> Result<Arc<Live>, String> {
        self.active
            .as_ref()
            .filter(|j| j.lock().job_id == id)
            .cloned()
            .ok_or("任务不存在或已切换".into())
    }
    pub fn accepts(&self, id: &str, scan: u64, generation: u64) -> bool {
        self.active.as_ref().is_some_and(|j| {
            let e = j.lock();
            e.scan_id == scan && e.job_id == id && e.generation == generation
        })
    }
    pub fn install(&mut self, create: impl FnOnce(u64) -> Arc<Live>) -> Arc<Live> {
        self.invalidate();
        self.generation += 1;
        let job = create(self.generation);
        self.active = Some(job.clone());
        job
    }
    pub fn invalidate(&mut self) {
        self.review.revoke();
        self.review = Arc::default();
        if let Some(job) = self.active.take() {
            job.invalidate(STALE)
        }
    }
}
impl Drop for AnalysisManager {
    fn drop(&mut self) {
        self.invalidate()
    }
}

fn start(
    manager: &ScanManager,
    root: PathBuf,
    ticket: &str,
    mode: Mode,
    sink: Sink,
    execute: Execute,
    parallel: usize,
) -> Result<String, String> {
    let scan = manager.active_snapshot()?;
    if !scan.current() {
        manager.invalidate_scan(scan.scan_id);
        return Err(STALE.into());
    }
    let cfg = ai_config::read_for_prepare(&root)?;
    if !cfg.is_configured() || !cfg.api_key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("请先核对 AI 配置".into());
    }
    let (wake, rx) = mpsc::channel();
    let id = Uuid::new_v4().to_string();
    let (prepared, job) = manager.begin_job(ticket, mode == Mode::Refresh, |p, generation| {
        let total = p.items.len();
        Arc::new(Live {
            state: Mutex::new(Event {
                scan_id: p.snapshot.scan_id,
                job_id: id.clone(),
                generation,
                seq: 0,
                phase: Phase::Preparing,
                payload: Progress {
                    total,
                    not_started: total,
                    ..Default::default()
                },
            }),
            wake,
            sink,
        })
    })?;
    if !Arc::ptr_eq(&scan, &prepared.snapshot) || !config_matches(&prepared, &cfg) {
        job.invalidate(STALE);
        return Err(STALE.into());
    }
    {
        let mut e = job.lock();
        if e.phase.terminal() {
            return Err(STALE.into());
        }
        job.push(&mut e);
    }
    let active = job.clone();
    thread::Builder::new()
        .name("analysis".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker::run(
                    root,
                    prepared,
                    cfg,
                    &active,
                    rx,
                    mode,
                    execute,
                    parallel.clamp(1, MAX_PARALLEL),
                )
            }));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(msg)) => active.invalidate(&msg),
                Err(_) => active.invalidate("任务异常中止，请重新确认"),
            }
        })
        .map_err(|_| {
            job.invalidate("无法启动分析线程");
            "无法启动分析线程"
        })?;
    Ok(id)
}
fn config_matches(p: &Prepared, cfg: &AiConfig) -> bool {
    serde_json::to_vec(cfg).is_ok_and(|v| <[u8; 32]>::from(Sha256::digest(v)) == p.config_digest)
}
fn launch(
    app: AppHandle,
    manager: &ScanManager,
    ticket: &str,
    mode: Mode,
) -> Result<String, String> {
    let dir = ai_config::config_dir(&app)?;
    let (tx, rx) = mpsc::channel::<Event>();
    let current = manager.job_filter();
    // Single ordered event stream. An old generation can never be relabelled
    // as the new one. Receiving clients can recover a gap with ai_snapshot.
    thread::spawn(move || {
        let mut seq = 0;
        for event in rx {
            if event.seq <= seq {
                continue;
            }
            if !current(&event.job_id, event.scan_id, event.generation) {
                break;
            }
            seq = event.seq;
            let _ = app.emit("ai-analysis-event", &event);
            if event.phase.terminal() {
                break;
            }
        }
    });
    start(
        manager,
        dir,
        ticket,
        mode,
        Arc::new(move |e| {
            let _ = tx.send(e);
        }),
        Arc::new(wire::post),
        DEFAULT_PARALLEL,
    )
}
#[tauri::command]
pub(crate) fn ai_start(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    ticket: String,
    mode: Mode,
) -> Result<String, String> {
    launch(app, &manager, &ticket, mode)
}
#[tauri::command]
pub(crate) fn ai_reidentify(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    ticket: String,
    confirm_charges: bool,
) -> Result<String, String> {
    if !confirm_charges {
        return Err("重新识别会跳过缓存并重新计费，请单独确认".into());
    }
    launch(app, &manager, &ticket, Mode::Refresh)
}
#[tauri::command]
pub(crate) fn ai_snapshot(
    manager: State<'_, ScanManager>,
    job_id: String,
) -> Result<Event, String> {
    Ok(manager.job(&job_id)?.lock().clone())
}
#[tauri::command]
pub(crate) fn ai_pause(manager: State<'_, ScanManager>, job_id: String) -> Result<(), String> {
    manager.job(&job_id)?.control(Action::Pause)
}
#[tauri::command]
pub(crate) fn ai_cancel(manager: State<'_, ScanManager>, job_id: String) -> Result<(), String> {
    manager.job(&job_id)?.control(Action::Cancel)
}
#[tauri::command]
pub(crate) fn ai_resume(manager: State<'_, ScanManager>, job_id: String) -> Result<(), String> {
    manager.job(&job_id)?.control(Action::Resume)
}
#[tauri::command]
pub(crate) fn ai_retry_failed(
    manager: State<'_, ScanManager>,
    job_id: String,
) -> Result<(), String> {
    manager.job(&job_id)?.control(Action::Retry)
}
#[tauri::command]
pub(crate) fn ai_abandon_failed(
    manager: State<'_, ScanManager>,
    job_id: String,
) -> Result<(), String> {
    manager.job(&job_id)?.control(Action::AbandonFailed)
}
#[tauri::command]
pub(crate) async fn ai_items(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    publication_id: String,
    bucket: Option<String>,
    cursor: Option<String>,
) -> Result<published::Page, String> {
    let dir = ai_config::config_dir(&app)?;
    let scan = manager.active_snapshot()?;
    tauri::async_runtime::spawn_blocking(move || {
        published::items(&dir, scan, &publication_id, bucket, cursor)
    })
    .await
    .map_err(|_| "核对正式版本失败".to_owned())?
}
pub(crate) fn clear(root: &Path) -> Result<(), String> {
    let dir = directory(root).join("checkpoints");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|_| "无法读取断点目录")? {
        let path = entry.map_err(|_| "无法核对断点")?.path();
        if path.extension().is_some_and(|s| s == "bin")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            fs::remove_file(path).map_err(|_| "清除断点失败")?;
        }
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn ai_clear_checkpoints(
    app: AppHandle,
    manager: State<'_, ScanManager>,
) -> Result<(), String> {
    manager.clear_drafts(&ai_config::config_dir(&app)?)
}

#[tauri::command]
pub(crate) async fn ai_ask(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    publication_id: String,
    object_id: String,
    question_id: review::Question,
) -> Result<String, String> {
    let dir = ai_config::config_dir(&app)?;
    let (scan, session) = manager.review_session()?;
    tauri::async_runtime::spawn_blocking(move || {
        review::ask(
            &dir,
            scan,
            &session,
            &publication_id,
            &object_id,
            question_id,
            Arc::new(wire::post),
        )
    })
    .await
    .map_err(|_| "询问失败，请重试".to_owned())?
}
#[tauri::command]
pub(crate) async fn ai_plan(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    publication_id: String,
    object_id: String,
    action: review::Edit,
) -> Result<review::Plan, String> {
    let dir = ai_config::config_dir(&app)?;
    let (scan, session) = manager.review_session()?;
    tauri::async_runtime::spawn_blocking(move || {
        review::plan(&dir, scan, &session, &publication_id, &object_id, action)
    })
    .await
    .map_err(|_| "无法核对清单".to_owned())?
}
