//! Real-chain regression for a partial recognition leg that later retries.
//!
//! The authorization root is a temporary subdirectory created by this test.
//! The test drives the production scan/candidate/evidence path, a real
//! loopback HTTP response through `ai_wire`, the real checkpoint/cache and
//! `ai::run_drive` events, then mirrors the binary's finish handling:
//! `Recognition::settle_run`, `ai::record_published`, page projection and
//! `proactive::build_tour`. No product logic is bypassed and no queue state
//! is fabricated.
//!
//! Boundary: this is a binary unit test without a WIC window. It exercises
//! the product publication/tour data path, not GPUI rendering or clicks.

use super::*;
use crate::proactive;
use dashao_huo::{
    ai_config::Config,
    basket::Basket,
    model::{Advice, Entry},
    scan,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    hash::{BuildHasher, RandomState},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MIB: u64 = 1024 * 1024;
const NAMES: [&str; 13] = [
    "GPUCache",
    "独立资料甲",
    "独立资料乙",
    "独立资料丙",
    "独立资料丁",
    "独立资料戊",
    "独立资料己",
    "独立资料庚",
    "独立资料辛",
    "独立资料壬",
    "独立资料癸",
    "独立资料子",
    "独立资料丑",
];
const FAILED: &str = "独立资料丑";

static ISOLATED_CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Owns a self-created temporary authorization/config tree and restores the
/// process-wide config override on drop. This test lives in the binary test
/// harness; no other test in that harness resolves DASHAOHUO_CONFIG_DIR.
struct Isolated {
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    previous: Option<std::ffi::OsString>,
}

impl Isolated {
    fn new() -> io::Result<Self> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let nonce = RandomState::new().hash_one((std::process::id(), now));
        let base = env::temp_dir().join(format!("dashao-natural-{nonce:016x}"));
        let root = base.join("authorized-root");
        let config = base.join("config");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&config)?;
        let previous = env::var_os("DASHAOHUO_CONFIG_DIR");
        // SAFETY: this is the only binary test that sets the config override;
        // the guard restores the previous value before removing the tree.
        unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", &config) };
        Ok(Self {
            base,
            root,
            config,
            previous,
        })
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        // SAFETY: see Isolated::new; the test has no live reader by now.
        match &self.previous {
            Some(value) => unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", value) },
            None => unsafe { env::remove_var("DASHAOHUO_CONFIG_DIR") },
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn fixture(root: &Path) -> io::Result<()> {
    for (index, name) in NAMES.iter().enumerate() {
        let dir = root.join(name);
        fs::create_dir(&dir)?;
        // 13 independent candidates above the 10 MiB candidate floor. The
        // failed one is deliberately smallest, so it sorts last and owns the
        // second batch (12 successful + 1 failed in the first leg).
        let size = if *name == FAILED {
            10 * MIB + 1
        } else {
            10 * MIB + 2 * 1024 + (index as u64) * 1024
        };
        let file = dir.join("sample.bin");
        let handle = fs::File::create(&file)?;
        handle.set_len(size)?;
    }
    Ok(())
}

fn answer_row(card: &Value) -> io::Result<Value> {
    let id = card["id"]
        .as_u64()
        .ok_or_else(|| io::Error::other("模型请求缺少整数 id"))?;
    let name = card["name"]
        .as_str()
        .ok_or_else(|| io::Error::other("模型请求缺少候选名"))?;
    let (purpose, kind, advice, reason, impact) = match name {
        "GPUCache" => (
            "图形缓存副本",
            "cache",
            "clean",
            "可重新生成的应用缓存",
            "之后需要重新加载",
        ),
        "独立资料甲" | "独立资料乙" | "独立资料丙" => (
            "归档文档副本",
            "docs",
            "suggested",
            "包含可归档的文档",
            "需核对后保留原件",
        ),
        "独立资料丑" => (
            "归档资料整理",
            "docs",
            "suggested",
            "包含需整理的资料",
            "需核对并保留原件",
        ),
        _ if NAMES.contains(&name) => (
            "保留资料目录",
            "docs",
            "review",
            "包含需要保留的资料",
            "需核对并保留原件",
        ),
        _ => return Err(io::Error::other("请求包含测试范围外的目录")),
    };
    Ok(json!({
        "id": id,
        "purpose": purpose,
        "kind": kind,
        "advice": advice,
        "reason": reason,
        "impact": impact
    }))
}

fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(5) =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    }
}

fn read_request(stream: &TcpStream, nonce: &str) -> io::Result<Value> {
    let mut reader = BufReader::new(stream.take(64 * 1024));
    let mut first = String::new();
    if reader.read_line(&mut first)? == 0 {
        return Err(io::Error::other("回放请求不完整"));
    }
    if !first.starts_with("POST /v1/chat/completions ") {
        return Err(io::Error::other("意外请求路径"));
    }
    let mut length = None;
    let mut permitted = false;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            return Err(io::Error::other("回放请求头不完整"));
        }
        if header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
            if name.eq_ignore_ascii_case("authorization") {
                permitted = value.trim() == format!("Bearer {nonce}");
            }
        }
    }
    if !permitted {
        return Err(io::Error::other("无效本机会话"));
    }
    let mut bytes = vec![
        0;
        length
            .filter(|n| *n <= 32768)
            .ok_or_else(|| io::Error::other("请求大小异常"))?
    ];
    reader.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|error| io::Error::other(error.to_string()))
}

fn serve<F>(
    listener: TcpListener,
    nonce: &str,
    expected: usize,
    mut respond: F,
) -> io::Result<usize>
where
    F: FnMut(&[Value]) -> io::Result<Vec<Value>>,
{
    listener.set_nonblocking(true)?;
    let mut handled = 0usize;
    for _ in 0..expected {
        let mut stream = accept(&listener)?;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let request = read_request(&stream, nonce)?;
        if request["messages"][0]["content"]
            .as_str()
            .is_none_or(|text| text.is_empty())
        {
            return Err(io::Error::other("缺少系统请求"));
        }
        let prompt = request["messages"][1]["content"]
            .as_str()
            .ok_or_else(|| io::Error::other("请求格式异常"))?;
        let payload: Value = serde_json::from_str(prompt)?;
        let items = payload["items"]
            .as_array()
            .ok_or_else(|| io::Error::other("候选范围异常"))?;
        let rows = respond(items)?;
        let content = json!({ "items": rows }).to_string();
        let body = json!({
            "choices": [{ "message": { "content": content } }],
            "usage": { "prompt_tokens": 13, "completion_tokens": 7 }
        })
        .to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )?;
        stream.flush()?;
        handled += 1;
    }
    Ok(handled)
}

#[derive(Default)]
struct Leg {
    updates: HashMap<PathBuf, ai::Decision>,
    pending: HashSet<PathBuf>,
    keys: HashMap<PathBuf, (String, Option<String>)>,
    guide_entries: Vec<Entry>,
    identified: usize,
    cached: usize,
    failed: usize,
    not_started: usize,
    refining: usize,
    progress_total: usize,
    tokens: (u64, u64),
    info: ai::CheckpointInfo,
}

fn drive_leg(
    config: &Config,
    keep: &KeepList,
    root: &Path,
    index: Arc<scan::Index>,
    mode: ai::RunMode,
    reuse: ai::Reuse,
) -> Leg {
    let stop = AtomicBool::new(false);
    let scope = ai::Scope {
        root: root.to_path_buf(),
        index: Some(index),
        excluded: Vec::new(),
    };
    let mut updates = HashMap::new();
    let mut pending = HashSet::new();
    let mut keys = HashMap::new();
    let mut guide_entries = Vec::new();
    let mut identified = 0usize;
    let mut cached = 0usize;
    let mut failed = 0usize;
    let mut not_started = 0usize;
    let mut refining = 0usize;
    let mut progress_total = 0usize;
    let mut tokens = (0u64, 0u64);
    let info = ai::run_drive(
        config,
        keep,
        &stop,
        scope,
        mode,
        reuse,
        |event| match event {
            Event::Identified {
                path,
                decision,
                entry,
                cached: from_cache,
                ..
            } if path.starts_with(root) && !keep.covers(&path) => {
                identified += 1;
                if from_cache {
                    cached += 1;
                }
                if !decision.is_complete() {
                    pending.insert(path.clone());
                }
                guide_entries.push(entry);
                updates.insert(path, decision);
            }
            Event::Identified { .. } => (),
            Event::Failed { count, paths, .. } => {
                failed += count;
                pending.extend(paths);
            }
            Event::NotStarted { count, paths, .. } => {
                not_started += count;
                pending.extend(paths);
            }
            Event::Progress { total, .. } => {
                progress_total = progress_total.max(total);
            }
            Event::Refining { total } => {
                refining += total;
            }
            Event::Usage { input, output } => {
                tokens.0 = tokens.0.saturating_add(input);
                tokens.1 = tokens.1.saturating_add(output);
            }
        },
        |path, key, deep| {
            if path.starts_with(root) && !keep.covers(path) {
                keys.insert(
                    path.to_path_buf(),
                    (key.to_owned(), deep.map(str::to_owned)),
                );
            }
        },
    );
    Leg {
        updates,
        pending,
        keys,
        guide_entries,
        identified,
        cached,
        failed,
        not_started,
        refining,
        progress_total,
        tokens,
        info,
    }
}

#[::core::prelude::v1::test]
fn partial_loopback_publication_retries_once_then_opens_full_three_tier_tour() {
    // Both natural-chain tests mutate the process-wide config override.
    let _config_lock = ISOLATED_CONFIG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let isolated = Isolated::new().expect("isolated temp tree");
    fixture(&isolated.root).expect("fixture files");
    let keep = KeepList::default();

    // Real directory scan + published index; also builds the same Page a
    // resumed browser shows before analysis.
    let mut index = None;
    let mut page = Page::new(isolated.root.clone());
    scan::scan_indexed(&isolated.root, &AtomicBool::new(false), None, |update| {
        if let Update::Indexed(shared) = &update {
            index = Some(shared.clone());
        }
        page.apply_with_keep(update, &keep);
    });
    let index = index.expect("真实扫描应发布索引");
    assert_eq!(page.entries.len(), NAMES.len());
    assert!(
        page.entries
            .iter()
            .all(|entry| entry.is_dir && entry.complete && entry.size >= 10 * MIB)
    );
    let gpu = page
        .entries
        .iter()
        .position(|entry| entry.name == "GPUCache")
        .expect("GPUCache 候选");
    assert_eq!(
        page.entries[gpu].advice,
        Advice::Clean,
        "fixture 必须保留本地可再生签名，才能有正式 Clean 档"
    );
    assert!(!page.ai_analyzed());
    for i in 0..page.entries.len() {
        assert!(page.decision(i).is_none());
        assert!(page.published_tier(i).is_none());
        assert!(!page.ai_pending(i));
    }

    // One loopback endpoint for both legs so cache/checkpoint fingerprints
    // keep matching. First leg omits FAILED; retry answers it.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("loopback listener");
    let address = listener.local_addr().expect("loopback address");
    let nonce = format!(
        "{:016x}{:016x}",
        RandomState::new().hash_one(("natural-key-1", std::process::id())),
        RandomState::new().hash_one(("natural-key-2", address.port()))
    );
    let mut config = Config::preset("custom");
    config.endpoint = format!("http://{address}/v1");
    config.model = "natural-loopback".into();
    config.api_key = nonce.clone();
    let retry_phase = Arc::new(AtomicBool::new(false));
    let server_retry = retry_phase.clone();
    let server = thread::spawn(move || {
        serve(listener, &nonce, 3, move |cards| {
            let retry = server_retry.load(Ordering::Acquire);
            let mut rows = Vec::new();
            for card in cards {
                let name = card["name"]
                    .as_str()
                    .ok_or_else(|| io::Error::other("模型请求缺少候选名"))?;
                if name == FAILED && !retry {
                    continue;
                }
                rows.push(answer_row(card)?);
            }
            Ok(rows)
        })
    });

    let before_first = config.meter.counts();
    let leg1 = drive_leg(
        &config,
        &keep,
        &isolated.root,
        index.clone(),
        ai::RunMode::New,
        ai::Reuse::ForceRefresh,
    );
    let after_first = config.meter.counts();
    assert_eq!(
        (
            after_first.0 - before_first.0,
            after_first.1 - before_first.1
        ),
        (2, 2),
        "first leg must be two real loopback batches (12 + 1)"
    );
    assert_eq!(leg1.identified, 12);
    assert_eq!(leg1.cached, 0);
    assert_eq!(leg1.failed, 1);
    assert_eq!(leg1.not_started, 0);
    assert_eq!(leg1.refining, 0);
    assert_eq!(leg1.progress_total, 13);
    assert!(leg1.tokens.0 > 0 && leg1.tokens.1 > 0);
    assert_eq!(leg1.info.total, 13);
    assert_eq!(leg1.info.identified, 12);
    assert_eq!(leg1.info.failed, 1);
    assert_eq!(leg1.info.pending(), 1);
    assert_eq!(leg1.updates.len(), 12);
    let failed_path = isolated.root.join(FAILED);
    assert!(!leg1.updates.contains_key(&failed_path));
    assert!(leg1.pending.contains(&failed_path));
    assert!(
        isolated.config.join("rust-decisions-v2.json").is_file(),
        "first leg should cache the twelve successful answers"
    );

    let mut state = Recognition::default();
    let first = state.settle_run(
        &isolated.root,
        leg1.updates,
        leg1.pending,
        leg1.keys,
        leg1.info.total,
    );
    assert!(
        matches!(first, Settle::NoComplete),
        "12+1 partial response must not publish a first report"
    );
    assert!(!state.scope_published(&isolated.root));
    assert!(state.decisions.is_empty());
    assert!(state.pending_paths.is_empty());
    assert!(state.analyzed_scopes.is_empty());
    assert!(
        !isolated.config.join("rust-published-v1.json").exists(),
        "partial leg must not write the publication ledger"
    );
    state.restore(&mut page, &keep);
    assert!(!page.ai_analyzed());
    for i in 0..page.entries.len() {
        assert!(page.decision(i).is_none());
        assert!(page.published_tier(i).is_none());
        assert!(!page.ai_pending(i));
    }
    assert!(
        proactive::build_tour(isolated.root.clone(), 1, &[&page]).is_none(),
        "partial publication must not open the proactive tour"
    );

    // Retry the one failed path: the other twelve come back as cached
    // Identified events, and only one new loopback request is sent.
    retry_phase.store(true, Ordering::Release);
    let before_retry = config.meter.counts();
    let leg2 = drive_leg(
        &config,
        &keep,
        &isolated.root,
        index,
        ai::RunMode::RetryFailed,
        ai::Reuse::Allowed,
    );
    let after_retry = config.meter.counts();
    assert_eq!(
        (
            after_retry.0 - before_retry.0,
            after_retry.1 - before_retry.1
        ),
        (1, 1),
        "retry must request only the one failed candidate"
    );
    assert_eq!(leg2.identified, 13);
    assert_eq!(leg2.cached, 12);
    assert_eq!(leg2.failed, 0);
    assert_eq!(leg2.not_started, 0);
    assert_eq!(leg2.refining, 0);
    assert_eq!(leg2.progress_total, 13);
    assert_eq!(leg2.info.total, 13);
    assert_eq!(leg2.info.identified, 13);
    assert_eq!(leg2.info.failed, 0);
    assert_eq!(leg2.info.cached, 12);
    assert_eq!(leg2.info.pending(), 0);
    assert_eq!(leg2.updates.len(), 13);
    assert!(leg2.pending.is_empty());
    assert_eq!(leg2.keys.len(), 13);
    assert_eq!(leg2.guide_entries.len(), 13);
    let served = server
        .join()
        .expect("loopback server thread")
        .expect("loopback exchange");
    assert_eq!(served, 3);
    assert_eq!(config.meter.counts(), (3, 3));

    let basket = Basket::default();
    let mut guide_entries = leg2.guide_entries;
    let settled = state.settle_run(
        &isolated.root,
        leg2.updates,
        leg2.pending,
        leg2.keys,
        leg2.info.total,
    );
    let Settle::Published(updates, pending, keys) = settled else {
        panic!("retry completion must publish the complete scope exactly once");
    };
    assert_eq!(updates.len(), 13);
    assert!(pending.is_empty());
    assert_eq!(keys.len(), 13);
    assert_eq!(state.decisions.len(), 13);
    assert!(state.pending_paths.is_empty());
    assert!(state.scope_published(&isolated.root));

    // Production finish path: persist the actual publication, apply the
    // same decisions to the real page, then build the guide from an extra
    // page populated by the job's Identified entry events.
    ai::record_published(&isolated.root, &updates, &pending, &keys);
    let ledger = fs::read_to_string(isolated.config.join("rust-published-v1.json"))
        .expect("published ledger written");
    let ledger: Value = serde_json::from_str(&ledger).expect("published ledger json");
    assert_eq!(
        ledger["records"].as_array().map(|rows| rows.len()),
        Some(13)
    );
    let checkpoint = ai::checkpoint_info(&isolated.root, &config);
    assert_eq!(
        (
            checkpoint.total,
            checkpoint.identified,
            checkpoint.failed,
            checkpoint.pending()
        ),
        (13, 13, 0, 0)
    );

    page.forget_decisions(&pending);
    page.apply_recognition_scoped(&updates, &keep, true);
    page.set_ai_pending(pending.clone());
    page.mark_ai_analyzed();
    assert!(page.ai_analyzed());
    for i in 0..page.entries.len() {
        assert!(page.decision(i).is_some());
        assert!(page.published_tier(i).is_some());
        assert!(!page.ai_pending(i));
    }

    let mut extra = Page::new(isolated.root.clone());
    extra.apply(Update::Listed(std::mem::take(&mut guide_entries)));
    extra.apply(Update::Done);
    extra.apply_recognition(&state.decisions, &keep);
    extra.set_ai_pending(state.pending_paths.clone());
    let tour = proactive::build_tour(isolated.root.clone(), 1, &[&page, &extra])
        .expect("complete publication must open the proactive tour");

    let tiers: Vec<Advice> = tour
        .groups
        .iter()
        .filter_map(|group| group.advice)
        .collect();
    assert!(tiers.contains(&Advice::Clean), "Clean 档缺失");
    assert!(tiers.contains(&Advice::Suggested), "Suggested 档缺失");
    assert!(tiers.contains(&Advice::Review), "Review 档缺失");
    assert_eq!(tiers.first(), Some(&Advice::Clean));
    assert_eq!(tiers.last(), Some(&Advice::Review));
    assert!(
        tour.groups
            .iter()
            .all(|group| !group.items.is_empty() && group.bytes > 0)
    );
    let tour_paths: HashSet<PathBuf> = tour
        .groups
        .iter()
        .flat_map(|group| group.items.iter().map(|entry| entry.path.clone()))
        .collect();
    assert_eq!(tour_paths.len(), 13);
    for name in NAMES {
        assert!(
            tour_paths.contains(&isolated.root.join(name)),
            "{name} missing from tour"
        );
    }
    assert_eq!(tour.directory_items().len(), 13);
    let retried_group = tour
        .groups
        .iter()
        .find(|group| {
            group
                .items
                .iter()
                .any(|entry| entry.path == isolated.root.join(FAILED))
        })
        .expect("retried candidate must enter the tour");
    assert_eq!(retried_group.advice, Some(Advice::Suggested));

    // Zero default selection: publication and tour start never pre-check a
    // cleanup candidate. Basket is explicit user selection; no group has a
    // default user choice either.
    assert!(basket.is_empty());
    assert_eq!(basket.len(), 0);
    assert_eq!(basket.bytes(), 0);
    assert!(basket.entries().is_empty());
    assert!(
        tour.groups
            .iter()
            .all(|group| tour.choice(&group.key).is_none())
    );
}

/// Real-chain regression for standalone installer/archive files: a real
/// directory scan produces two independent file candidates (not directory
/// evidence), a loopback model answers one and omits the other, the partial
/// leg publishes nothing, and the failed retry completes and opens a normal
/// tier tour whose items are the files themselves with independent decisions.
#[::core::prelude::v1::test]
fn partial_loopback_file_candidates_publish_only_after_retry() {
    let _config_lock = ISOLATED_CONFIG_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let isolated = Isolated::new().expect("isolated temp tree");
    let root = isolated.root.join("downloads");
    fs::create_dir_all(&root).expect("downloads root");
    let mib = 1024 * 1024;
    let make = |name: &str, size: u64| {
        let path = root.join(name);
        let file = fs::File::create(&path).expect("fixture file");
        file.set_len(size).expect("sparse file");
        path
    };
    let installer = make("setup.msi", mib + 17);
    let archive = make("patch.zip", mib + 11);
    let keep = KeepList::default();
    let mut index = None;
    let mut page = Page::new(root.clone());
    scan::scan_indexed(&root, &AtomicBool::new(false), None, |update| {
        if let Update::Indexed(shared) = &update {
            index = Some(shared.clone());
        }
        page.apply_with_keep(update, &keep);
    });
    let index = index.expect("scan publishes an index");
    assert_eq!(page.entries.len(), 2);
    assert!(page.entries.iter().all(|e| !e.is_dir && e.complete));
    assert!(!page.ai_analyzed());

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("loopback listener");
    let address = listener.local_addr().expect("loopback address");
    let nonce = format!(
        "{:016x}{:016x}",
        RandomState::new().hash_one(("natural-file-key-1", std::process::id())),
        RandomState::new().hash_one(("natural-file-key-2", address.port()))
    );
    let mut config = Config::preset("custom");
    config.endpoint = format!("http://{address}/v1");
    config.model = "natural-file-loopback".into();
    config.api_key = nonce.clone();
    let retry_phase = Arc::new(AtomicBool::new(false));
    let server_retry = retry_phase.clone();
    let forbidden = root.to_string_lossy().into_owned();
    let server = thread::spawn(move || {
        serve(listener, &nonce, 2, move |cards| {
            let retry = server_retry.load(Ordering::Acquire);
            let text = json!(cards).to_string();
            if text.contains(&forbidden) || text.contains("1048583") || text.contains("1048579") {
                return Err(io::Error::other("文件线索泄露了路径或精确大小"));
            }
            let mut rows = Vec::new();
            for card in cards {
                if card["kind"].as_str() != Some("file") {
                    return Err(io::Error::other("不是独立文件候选卡片"));
                }
                let id = card["id"]
                    .as_u64()
                    .ok_or_else(|| io::Error::other("模型请求缺少整数 id"))?;
                let marker = card["type"].as_str().unwrap_or_default();
                if marker == "archive" && !retry {
                    continue;
                }
                let (purpose, kind, reason, impact) = match marker {
                    "installer" => (
                        "安装包单文件判定",
                        "installers",
                        "下载区域的安装程序文件",
                        "核对是否仍需离线安装",
                    ),
                    "archive" => (
                        "压缩包单文件判定",
                        "installers",
                        "下载区域的归档压缩包",
                        "核对是否已解压并保留原件",
                    ),
                    _ => return Err(io::Error::other("意外文件类型")),
                };
                rows.push(json!({
                    "id": id,
                    "purpose": purpose,
                    "kind": kind,
                    "advice": "suggested",
                    "reason": reason,
                    "impact": impact
                }));
            }
            Ok(rows)
        })
    });

    let leg1 = drive_leg(
        &config,
        &keep,
        &root,
        index.clone(),
        ai::RunMode::New,
        ai::Reuse::ForceRefresh,
    );
    assert_eq!(leg1.identified, 1);
    assert_eq!(leg1.failed, 1);
    assert_eq!(leg1.info.total, 2);
    let mut state = Recognition::default();
    let first = state.settle_run(
        &root,
        leg1.updates,
        leg1.pending,
        leg1.keys,
        leg1.info.total,
    );
    assert!(matches!(first, Settle::NoComplete));
    assert!(!state.scope_published(&root));
    assert!(!isolated.config.join("rust-published-v1.json").exists());
    state.restore(&mut page, &keep);
    assert!(!page.ai_analyzed());
    assert!((0..page.entries.len()).all(|i| page.decision(i).is_none()));
    assert!(proactive::build_tour(root.clone(), 1, &[&page]).is_none());

    retry_phase.store(true, Ordering::Release);
    let leg2 = drive_leg(
        &config,
        &keep,
        &root,
        index,
        ai::RunMode::RetryFailed,
        ai::Reuse::Allowed,
    );
    assert_eq!(leg2.identified, 2);
    assert_eq!(leg2.cached, 1);
    assert_eq!(leg2.failed, 0);
    assert_eq!(leg2.info.total, 2);
    assert_eq!(leg2.info.pending(), 0);
    assert_eq!(leg2.updates.len(), 2);
    assert!(leg2.pending.is_empty());
    let served = server
        .join()
        .expect("loopback server thread")
        .expect("loopback exchange");
    assert_eq!(served, 2);
    let Settle::Published(updates, pending, keys) = state.settle_run(
        &root,
        leg2.updates,
        leg2.pending,
        leg2.keys,
        leg2.info.total,
    ) else {
        panic!("retry completion must publish the two independent files")
    };
    assert_eq!(updates.len(), 2);
    assert!(pending.is_empty());
    assert_eq!(keys.len(), 2);
    assert!(state.scope_published(&root));
    ai::record_published(&root, &updates, &pending, &keys);
    let ledger: Value = serde_json::from_str(
        &fs::read_to_string(isolated.config.join("rust-published-v1.json"))
            .expect("published ledger written"),
    )
    .expect("published ledger json");
    assert_eq!(ledger["records"].as_array().map(|rows| rows.len()), Some(2));

    page.forget_decisions(&pending);
    page.apply_recognition_scoped(&updates, &keep, true);
    page.set_ai_pending(pending.clone());
    page.mark_ai_analyzed();
    let idx = |path: &Path| {
        page.entries
            .iter()
            .position(|e| e.path == path)
            .expect("file row")
    };
    for path in [&installer, &archive] {
        let i = idx(path);
        assert!(page.decision(i).is_some());
        assert_eq!(page.published_tier(i), Some(Advice::Suggested));
        assert!(page.published_directory_evidence(i).is_none());
    }
    let mut tour = proactive::build_tour(root.clone(), 1, &[&page])
        .expect("complete file publication opens a tour");
    assert_eq!(tour.groups.len(), 2);
    assert!(
        tour.groups
            .iter()
            .all(|g| g.advice == Some(Advice::Suggested) && g.evidence_from.is_none())
    );
    let tour_paths: HashSet<PathBuf> = tour
        .groups
        .iter()
        .flat_map(|g| g.items.iter().map(|e| e.path.clone()))
        .collect();
    assert_eq!(
        tour_paths,
        HashSet::from([installer.clone(), archive.clone()])
    );
    assert!(tour.directory_items().is_empty());
    assert!(tour.plan_items().is_empty());
    assert!(Basket::default().is_empty());
    let installer_key = tour
        .groups
        .iter()
        .find(|g| g.items.iter().any(|e| e.path == installer))
        .expect("installer group")
        .key
        .clone();
    tour.choose(&installer_key, crate::proactive::Choice::Include);
    assert_eq!(tour.plan_bytes(), mib + 17);
    tour.choose(&installer_key, crate::proactive::Choice::Keep);
    assert!(tour.plan_items().is_empty());
    assert_eq!(crate::cleanup::kept_paths(&tour), vec![installer]);
    assert!(Basket::default().is_empty());
}
