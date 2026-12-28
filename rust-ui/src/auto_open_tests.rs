//! Auto-open wiring regression for a natural publication in `Browser::identify_run`.
//!
//! Uses the existing in-memory GPUI test window, a synthetic temporary
//! directory tree, the production scanner and a loopback-only fixture
//! endpoint. It drives the real `Browser::identify_run` event loop and never
//! calls `start_tour_for` directly; no product code or release switch changes.

use super::{Browser, Panel, ProductView, flow::FlowStage, launch::Targets};
use dashao_huo::{
    ai::{self, Reuse, RunMode},
    ai_config::{Config, Editor},
    keep::KeepList,
    model::Advice,
    page::Page,
    scan,
};
use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext, base::Root, px, size};
use serde_json::{Value, json};
use std::{
    env, fs,
    hash::{BuildHasher, RandomState},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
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

static TEST_LOCK: Mutex<()> = Mutex::new(());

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
        let base = env::temp_dir().join(format!("dashao-auto-open-{nonce:016x}"));
        let root = base.join("authorized-root");
        let config = base.join("config");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&config)?;
        let previous = env::var_os("DASHAOHUO_CONFIG_DIR");
        // SAFETY: serialized by TEST_LOCK and restored before removing the tree.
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
        // SAFETY: TEST_LOCK is held until after the UI and server drop.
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
        .ok_or_else(|| io::Error::other("missing integer id"))?;
    let name = card["name"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing candidate name"))?;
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
        _ => return Err(io::Error::other("request outside fixture scope")),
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

fn read_request(stream: &TcpStream, key: &str) -> io::Result<Value> {
    let mut reader = BufReader::new(stream.take(64 * 1024));
    let mut first = String::new();
    if reader.read_line(&mut first)? == 0 {
        return Err(io::Error::other("empty request"));
    }
    if !first.starts_with("POST /v1/chat/completions ") {
        return Err(io::Error::other("unexpected request path"));
    }
    let mut length = None;
    let mut permitted = false;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            return Err(io::Error::other("incomplete request headers"));
        }
        if header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
            if name.eq_ignore_ascii_case("authorization") {
                permitted = value.trim() == format!("Bearer {key}");
            }
        }
    }
    if !permitted {
        return Err(io::Error::other("invalid fixture key"));
    }
    let mut bytes = vec![
        0;
        length
            .filter(|n| *n <= 32768)
            .ok_or_else(|| io::Error::other("request body too large"))?
    ];
    reader.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|err| io::Error::other(err.to_string()))
}

fn handle_conn(
    mut stream: TcpStream,
    key: &str,
    fail: &AtomicBool,
    hold: &AtomicBool,
    seen: &AtomicBool,
    release: &AtomicBool,
    stop: &AtomicBool,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let request = read_request(&stream, key)?;
    let prompt = request["messages"][1]["content"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing prompt"))?;
    let content = if prompt.trim() == "在吗" {
        "可以".to_owned()
    } else {
        if hold.load(Ordering::Acquire) {
            seen.store(true, Ordering::Release);
            while !release.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(4));
            }
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        let payload: Value = serde_json::from_str(prompt)?;
        let cards = payload["items"]
            .as_array()
            .ok_or_else(|| io::Error::other("missing items"))?;
        let mut rows = Vec::new();
        for card in cards {
            let name = card["name"]
                .as_str()
                .ok_or_else(|| io::Error::other("missing name"))?;
            if name == FAILED && fail.load(Ordering::Acquire) {
                continue;
            }
            rows.push(answer_row(card)?);
        }
        json!({ "items": rows }).to_string()
    };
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
    Ok(())
}

struct Loopback {
    address: SocketAddr,
    key: String,
    stop: Arc<AtomicBool>,
    fail: Arc<AtomicBool>,
    hold: Arc<AtomicBool>,
    seen: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    errors: Arc<Mutex<Vec<String>>>,
    handle: Option<JoinHandle<()>>,
}

impl Loopback {
    fn start() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let key = format!(
            "{:016x}{:016x}",
            RandomState::new().hash_one(("auto-open-key", std::process::id())),
            RandomState::new().hash_one(("auto-open-port", address.port()))
        );
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let fail = Arc::new(AtomicBool::new(false));
        let hold = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let errors = Arc::new(Mutex::new(Vec::new()));
        let thread_stop = stop.clone();
        let thread_fail = fail.clone();
        let thread_hold = hold.clone();
        let thread_seen = seen.clone();
        let thread_release = release.clone();
        let thread_errors = errors.clone();
        let thread_key = key.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Err(err) = handle_conn(
                            stream,
                            &thread_key,
                            &thread_fail,
                            &thread_hold,
                            &thread_seen,
                            &thread_release,
                            &thread_stop,
                        ) {
                            thread_errors
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .push(err.to_string());
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(4));
                    }
                    Err(err) => {
                        thread_errors
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .push(err.to_string());
                        break;
                    }
                }
            }
        });
        Ok(Self {
            address,
            key,
            stop,
            fail,
            hold,
            seen,
            release,
            errors,
            handle: Some(handle),
        })
    }

    fn clear_seen(&self) {
        self.seen.store(false, Ordering::Release);
    }

    fn key(&self) -> &str {
        &self.key
    }

    fn set_fail(&self, value: bool) {
        self.fail.store(value, Ordering::Release);
    }

    fn set_hold(&self, value: bool) {
        self.seen.store(false, Ordering::Release);
        self.release.store(!value, Ordering::Release);
        self.hold.store(value, Ordering::Release);
    }

    fn seen(&self) -> bool {
        self.seen.load(Ordering::Acquire)
    }

    fn release(&self) {
        self.release.store(true, Ordering::Release);
    }

    fn shutdown(&mut self) -> Vec<String> {
        self.release.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.errors
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn browser_fixture(
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<Browser>,
    root: PathBuf,
    drives: Vec<PathBuf>,
    page: Page,
    index: Arc<scan::Index>,
    config: Config,
) -> Browser {
    let mut browser = Browser::with_targets(
        window,
        cx,
        340.,
        Targets {
            first: root,
            drives,
            pending: Default::default(),
            automatic: false,
        },
    );
    browser.keep_loaded = true;
    browser.page = page;
    browser.indexes.remember(index);
    browser.ai.pending = Some(Editor {
        config,
        accounts: Vec::new(),
    });
    browser.install_ai_form(window, cx);
    browser
}

struct Ui {
    view: Entity<Browser>,
    window: VisualTestContext,
}

impl Ui {
    fn new(
        root: PathBuf,
        drives: Vec<PathBuf>,
        page: Page,
        index: Arc<scan::Index>,
        config: Config,
    ) -> Self {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let mut view = None;
        let mut root = Some(root);
        let mut drives = Some(drives);
        let mut page = Some(page);
        let mut index = Some(index);
        let mut config = Some(config);
        let handle = app.open_window(size(px(1040.), px(820.)), |window, cx| {
            let browser = cx.new(|cx| {
                browser_fixture(
                    window,
                    cx,
                    root.take().unwrap(),
                    drives.take().unwrap(),
                    page.take().unwrap(),
                    index.take().unwrap(),
                    config.take().unwrap(),
                )
            });
            view = Some(browser.clone());
            Root::new(browser, window, cx)
        });
        let mut ui = Self {
            view: view.unwrap(),
            window: VisualTestContext::from_window(handle.into(), &app),
        };
        ui.frame();
        ui
    }

    /// Same in-memory Browser without a pre-installed AI form, so the real
    /// startup active-account preload path runs from the isolated config dir.
    fn new_bare(root: PathBuf, drives: Vec<PathBuf>, page: Page, index: Arc<scan::Index>) -> Self {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let mut view = None;
        let mut root = Some(root);
        let mut drives = Some(drives);
        let mut page = Some(page);
        let mut index = Some(index);
        let handle = app.open_window(size(px(1040.), px(820.)), |window, cx| {
            let browser = cx.new(|cx| {
                let root = root.take().unwrap();
                let mut browser = Browser::with_targets(
                    window,
                    cx,
                    340.,
                    Targets {
                        first: root,
                        drives: drives.take().unwrap(),
                        pending: Default::default(),
                        automatic: false,
                    },
                );
                browser.keep_loaded = true;
                browser.page = page.take().unwrap();
                browser.indexes.remember(index.take().unwrap());
                browser
            });
            view = Some(browser.clone());
            Root::new(browser, window, cx)
        });
        let mut ui = Self {
            view: view.unwrap(),
            window: VisualTestContext::from_window(handle.into(), &app),
        };
        ui.frame();
        ui
    }

    fn wait_frames(&mut self, label: &str, mut done: impl FnMut(&Browser) -> bool) {
        for _ in 0..600 {
            self.frame();
            self.pulse();
            if self.read(&mut done) {
                return;
            }
        }
        panic!(
            "timed out waiting for {label}; status={}",
            self.read(|browser| browser.ai.status.clone())
        );
    }

    fn frame(&mut self) {
        self.window.run_until_parked();
        self.window.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn pulse(&mut self) {
        thread::sleep(Duration::from_millis(15));
        self.window
            .cx
            .executor()
            .advance_clock(Duration::from_millis(60));
        self.window.run_until_parked();
    }

    fn read<R>(&self, read: impl FnOnce(&Browser) -> R) -> R {
        self.window.read(|cx| read(self.view.read(cx)))
    }

    fn update<R>(
        &mut self,
        update: impl FnOnce(&mut Browser, &mut gpui_kit::Context<Browser>) -> R,
    ) -> R {
        let view = self.view.clone();
        self.window
            .update(|_window, cx| view.update(cx, |browser, cx| update(browser, cx)))
    }

    fn update_window<R>(
        &mut self,
        update: impl FnOnce(&mut Browser, &mut gpui_kit::Window, &mut gpui_kit::Context<Browser>) -> R,
    ) -> R {
        let view = self.view.clone();
        self.window
            .update(|window, cx| view.update(cx, |browser, cx| update(browser, window, cx)))
    }

    fn wait(&mut self, label: &str, mut done: impl FnMut(&Browser) -> bool) {
        for _ in 0..600 {
            if self.read(&mut done) {
                return;
            }
            self.pulse();
        }
        panic!(
            "timed out waiting for {label}; status={}",
            self.read(|browser| browser.ai.status.clone())
        );
    }
}

fn prepare() -> (
    Isolated,
    PathBuf,
    PathBuf,
    PathBuf,
    Config,
    Loopback,
    Page,
    Arc<scan::Index>,
) {
    let isolated = Isolated::new().expect("isolated temporary tree");
    fixture(&isolated.root).expect("fixture files");
    let keep = KeepList::default();
    let mut index = None;
    let mut page = Page::new(isolated.root.clone());
    scan::scan_indexed(&isolated.root, &AtomicBool::new(false), None, |update| {
        if let scan::Update::Indexed(shared) = &update {
            index = Some(shared.clone());
        }
        page.apply_with_keep(update, &keep);
    });
    let index = index.expect("real scan must publish an index");
    assert_eq!(page.entries.len(), NAMES.len());
    assert!(
        page.entries
            .iter()
            .all(|entry| entry.is_dir && entry.complete)
    );
    assert!(!page.ai_analyzed());

    let other = isolated.base.join("other-volume");
    fs::create_dir_all(&other).expect("second synthetic volume folder");

    let server = Loopback::start().expect("loopback fixture");
    let mut config = Config::preset("custom");
    config.endpoint = format!("http://{}/v1", server.address);
    config.model = "auto-open-fixture".into();
    config.api_key = server.key().to_owned();

    // Production seed leg: 12 complete answers + 1 omitted retryable failure.
    server.set_fail(true);
    let stop = AtomicBool::new(false);
    ai::run_drive(
        &config,
        &keep,
        &stop,
        ai::Scope {
            root: isolated.root.clone(),
            index: Some(index.clone()),
            excluded: Vec::new(),
        },
        RunMode::New,
        Reuse::ForceRefresh,
        |_| {},
        |_, _, _| {},
    );
    let info = ai::checkpoint_info(&isolated.root, &config);
    assert_eq!(
        (info.total, info.identified, info.failed, info.pending()),
        (NAMES.len(), 12, 1, 1)
    );
    assert!(isolated.config.join("rust-decisions-v2.json").is_file());
    assert!(!isolated.config.join("rust-published-v1.json").exists());
    server.set_fail(false);

    let root = isolated.root.clone();
    let config_dir = isolated.config.clone();
    (
        isolated, root, other, config_dir, config, server, page, index,
    )
}

#[core::prelude::v1::test]
fn incomplete_never_opens_tour_and_complete_auto_opens_first_group_without_input() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, _other, config_dir, config, mut server, page, index) = prepare();
    let mut ui = Ui::new(root.clone(), vec![root.clone()], page, index, config);

    server.set_fail(true);
    ui.update(|browser, cx| {
        browser.identify_run(RunMode::RetryFailed, Reuse::Allowed, Some(root.clone()), cx)
    });
    assert!(
        ui.read(|browser| browser.ai.active.is_some()),
        "identify_run must start the real asynchronous job"
    );
    ui.wait("incomplete retry leg", |browser| {
        browser.ai.active.is_none()
    });
    let no_tour = ui.read(|browser| {
        let info = browser
            .ai
            .checkpoint
            .as_ref()
            .filter(|(scope, _)| scope == &root)
            .map(|(_, info)| (info.total, info.identified, info.failed, info.pending()));
        info == Some((NAMES.len(), 12, 1, 1))
            && browser.ai.analyzed_scopes.is_empty()
            && !browser.page.ai_analyzed()
            && (0..browser.page.entries.len()).all(|i| {
                browser.page.published_tier(i).is_none() && browser.page.decision(i).is_none()
            })
            && browser.current_tour().is_none()
            && browser.tours.is_empty()
            && browser.basket.is_empty()
    });
    assert!(
        no_tour,
        "a 12+1 incomplete run must not publish or open any tour group"
    );
    assert!(!config_dir.join("rust-published-v1.json").exists());

    server.set_fail(false);
    ui.update(|browser, cx| {
        browser.identify_run(RunMode::RetryFailed, Reuse::Allowed, Some(root.clone()), cx)
    });
    assert!(
        ui.read(|browser| browser.ai.active.is_some()),
        "retry must start the real asynchronous job"
    );
    ui.wait("complete retry leg", |browser| browser.ai.active.is_none());
    let opened = ui.read(|browser| {
        let info = browser
            .ai
            .checkpoint
            .as_ref()
            .filter(|(scope, _)| scope == &root)
            .map(|(_, info)| (info.total, info.identified, info.failed, info.pending()));
        let tour = browser.current_tour();
        info == Some((NAMES.len(), NAMES.len(), 0, 0))
            && browser.page.ai_analyzed()
            && browser.product_view == ProductView::Overview
            && browser.basket.is_empty()
            && (0..browser.page.entries.len()).all(|i| browser.page.published_tier(i).is_some())
            && tour.is_some_and(|tour| {
                !tour.paused
                    && !tour.finished
                    && tour.index == 0
                    && tour.groups.first().is_some_and(|group| {
                        group.advice == Some(Advice::Clean) && !group.items.is_empty()
                    })
                    && tour
                        .groups
                        .iter()
                        .all(|group| tour.choice(&group.key).is_none())
                    && tour.directory_items().len() == NAMES.len()
            })
    });
    assert!(
        opened,
        "complete publication must auto-open the first eligible group with zero checks"
    );
    assert_eq!(ui.read(|browser| browser.basket.len()), 0);
    assert!(config_dir.join("rust-published-v1.json").is_file());
    let errors = server.shutdown();
    assert!(errors.is_empty(), "loopback fixture errors: {errors:?}");
    drop(ui);
    drop(isolated);
}

#[core::prelude::v1::test]
fn manual_takeover_blocks_stale_completion_from_stealing_the_view() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, _other, _config_dir, config, mut server, page, index) = prepare();
    let mut ui = Ui::new(root.clone(), vec![root.clone()], page, index, config);

    server.set_fail(false);
    server.set_hold(true);
    ui.update(|browser, cx| {
        browser.identify_run(RunMode::RetryFailed, Reuse::Allowed, Some(root.clone()), cx)
    });
    assert!(ui.read(|browser| browser.ai.active.is_some()));
    let started = SystemTime::now();
    while !server.seen() && started.elapsed().unwrap_or_default() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(server.seen(), "classification request must be in flight");

    ui.update(|browser, cx| browser.set_product_view(ProductView::Files, cx));
    assert!(ui.read(|browser| browser.product_view == ProductView::Files));
    server.release();
    ui.wait("stale completion after manual takeover", |browser| {
        browser.ai.active.is_none()
    });
    let held = ui.read(|browser| {
        browser.product_view == ProductView::Files
            && browser.current_tour().is_none_or(|tour| tour.paused)
            && browser.basket.is_empty()
    });
    assert!(
        held,
        "manual takeover must keep the old completion from taking the view back"
    );
    let errors = server.shutdown();
    assert!(errors.is_empty(), "loopback fixture errors: {errors:?}");
    drop(ui);
    drop(isolated);
}

#[core::prelude::v1::test]
fn drive_switch_blocks_stale_completion_from_stealing_the_new_drive() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, other, _config_dir, config, mut server, page, index) = prepare();
    let mut ui = Ui::new(
        root.clone(),
        vec![root.clone(), other.clone()],
        page,
        index,
        config,
    );

    server.set_fail(false);
    server.set_hold(true);
    ui.update(|browser, cx| {
        browser.identify_run(RunMode::RetryFailed, Reuse::Allowed, Some(root.clone()), cx)
    });
    assert!(ui.read(|browser| browser.ai.active.is_some()));
    let started = SystemTime::now();
    while !server.seen() && started.elapsed().unwrap_or_default() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(server.seen(), "classification request must be in flight");

    ui.update_window(|browser, window, cx| browser.visit_drive(other.clone(), window, cx));
    assert!(ui.read(|browser| browser.page.path == other));
    server.release();
    ui.wait("stale completion after drive switch", |browser| {
        browser.ai.active.is_none()
    });
    let held = ui.read(|browser| {
        browser.page.path == other
            && browser.current_tour().is_none()
            && browser.tours.get(&root).is_some_and(|tour| tour.paused)
            && browser.basket.is_empty()
    });
    assert!(
        held,
        "switching drives must keep the old completion from grabbing the new drive"
    );
    let errors = server.shutdown();
    assert!(errors.is_empty(), "loopback fixture errors: {errors:?}");
    drop(ui);
    drop(isolated);
}

#[core::prelude::v1::test]
fn takeover_focus_is_manual_only_and_resume_restores_tour_without_stale_inspect() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, _other, _config_dir, config, mut server, page, index) = prepare();
    let mut ui = Ui::new(root.clone(), vec![root.clone()], page, index, config);

    server.set_fail(false);
    ui.update(|browser, cx| {
        browser.identify_run(RunMode::RetryFailed, Reuse::Allowed, Some(root.clone()), cx)
    });
    ui.wait("complete retry leg", |browser| browser.ai.active.is_none());
    let (first, other) = ui.read(|browser| {
        let tour = browser.current_tour().expect("published tour");
        assert!(!tour.paused && !tour.finished);
        let first = tour
            .current()
            .and_then(|group| group.items.first())
            .map(|entry| entry.path.clone())
            .expect("first guide target");
        let other = browser
            .page
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .find(|path| path != &first)
            .expect("second target");
        (first, other)
    });

    // Map click B during the guide: manual takeover + inspect B.
    ui.update(|browser, cx| browser.map_select(other.clone(), cx));
    ui.frame();
    let (stage, target) = ui.read(|browser| {
        let view = browser.flow_view();
        (view.stage, view.target.clone())
    });
    assert_eq!(stage, FlowStage::Takeover);
    assert_eq!(target, Some(other.clone()));

    // Click B again / blank space collapses the manual inspect selection.
    // The old guide target A must not pop back while the guide is paused.
    ui.update(|browser, cx| {
        browser.map_select(other.clone(), cx);
        browser.set_compare_open_for_test(Some(other.clone()));
    });
    ui.frame();
    let empty = ui.read(|browser| {
        let view = browser.flow_view();
        (
            view.stage,
            view.target.clone(),
            view.takeover
                .as_ref()
                .and_then(|takeover| takeover.target.clone()),
        )
    });
    assert_eq!(empty.0, FlowStage::Takeover);
    assert_eq!(
        empty.1, None,
        "takeover with empty inspect must not fall back to the old guide target"
    );
    assert_eq!(empty.2, None);

    // Resume returns to the real guided group A and clears manual focus /
    // compare state instead of keeping inspect B selected.
    ui.update(|browser, cx| browser.flow_resume(cx));
    ui.frame();
    let resumed = ui.read(|browser| {
        let view = browser.flow_view();
        (
            view.stage,
            view.target.clone(),
            view.file_jump.is_some(),
            browser.product_view,
            browser
                .current_tour()
                .is_some_and(|tour| !tour.paused && !tour.finished),
        )
    });
    assert_eq!(resumed.0, FlowStage::Guiding);
    assert_eq!(resumed.1, Some(first));
    assert!(
        !resumed.2,
        "resume must clear manual compare/file-jump state"
    );
    assert_eq!(resumed.3, ProductView::Overview);
    assert!(resumed.4);

    let errors = server.shutdown();
    assert!(errors.is_empty(), "loopback fixture errors: {errors:?}");
    drop(ui);
    drop(isolated);
}

#[core::prelude::v1::test]
fn stale_publication_does_not_overwrite_newer_tour_plan_or_preview() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, _other, _config_dir, config, mut server, page, index) = prepare();
    let mut ui = Ui::new(root.clone(), vec![root.clone()], page, index, config);

    // Newer B tour: two real fixture folders published as Suggested.
    let b_first = root.join("独立资料甲");
    let b_second = root.join("独立资料乙");
    let mk = |path: PathBuf, size: u64| dashao_huo::model::Entry {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        is_dir: true,
        size,
        complete: true,
        modified: None,
        kind: dashao_huo::model::Kind::Other,
        advice: Advice::Suggested,
    };
    let b_rows = vec![
        mk(b_first.clone(), 20 * MIB),
        mk(b_second.clone(), 10 * MIB),
    ];
    let mut b_page = Page::new(root.clone());
    b_page.apply(dashao_huo::scan::Update::Listed(b_rows.clone()));
    b_page.apply(dashao_huo::scan::Update::Done);
    let mut decisions = std::collections::HashMap::new();
    for row in &b_rows {
        decisions.insert(
            row.path.clone(),
            dashao_huo::ai::Decision {
                purpose: format!("B-{}", row.name),
                advice: Some(Advice::Suggested),
                reason: "B result".into(),
                impact: "B impact".into(),
                ..Default::default()
            },
        );
    }
    b_page.apply_recognition_scoped(&decisions, &Default::default(), true);
    b_page.set_ai_pending(std::collections::HashSet::new());
    b_page.mark_ai_analyzed();
    ui.update(|browser, cx| {
        browser.page = b_page;
        browser.visual.reset();
        browser.start_tour_for(&root, None, true, cx);
        let key = browser
            .current_tour()
            .and_then(|tour| tour.groups.first())
            .map(|group| group.key.clone())
            .expect("B tour group");
        if let Some(tour) = browser.tours.get_mut(&root) {
            tour.choose(&key, super::proactive::Choice::Include);
        }
        browser.flow_sync_plan(cx);
        browser.open_selection_preview(crate::flow::SelectionSource::Plan, cx);
    });
    ui.frame();
    let before = ui.read(|browser| {
        let key = browser
            .current_tour()
            .and_then(|tour| tour.groups.first())
            .map(|group| group.key.clone())
            .expect("B tour group");
        (
            key,
            browser.tours.get(&root).map(|tour| tour.groups.len()),
            browser.explicit_plan.highlight_paths(&root),
            browser.panel == Some(Panel::Preview),
            browser.panel_target,
            browser.preview_source,
            browser.cleanup.items.len(),
            browser
                .cleanup
                .items
                .first()
                .map(|entry| entry.path.clone()),
        )
    });
    assert_eq!(before.0.is_empty(), false);
    assert_eq!(before.1, Some(2));
    assert_eq!(before.2, vec![b_first.clone()]);
    assert!(before.3);
    assert!(before.4);
    assert_eq!(before.5, crate::flow::SelectionSource::Plan);
    assert_eq!(before.6, 1);
    assert_eq!(before.7, Some(b_first.clone()));

    // Old A callback arrives with a stale generation and its own extra page.
    let mut old_page = Page::new(root.clone());
    let old_entry = mk(root.join("GPUCache"), 30 * MIB);
    old_page.apply(dashao_huo::scan::Update::Listed(vec![old_entry.clone()]));
    old_page.apply(dashao_huo::scan::Update::Done);
    let mut old_decisions = std::collections::HashMap::new();
    old_decisions.insert(
        old_entry.path.clone(),
        dashao_huo::ai::Decision {
            purpose: "old A".into(),
            advice: Some(Advice::Suggested),
            reason: "old".into(),
            impact: "old".into(),
            ..Default::default()
        },
    );
    old_page.apply_recognition_scoped(&old_decisions, &Default::default(), true);
    old_page.set_ai_pending(std::collections::HashSet::new());
    old_page.mark_ai_analyzed();
    let stale_generation = ui.read(|browser| browser.tour_generation);
    ui.update(|browser, cx| {
        browser.tour_generation = browser.tour_generation.wrapping_add(1);
        browser.publish_tour_result(&root, &old_page, stale_generation, cx);
    });
    ui.frame();
    let after = ui.read(|browser| {
        let key = browser
            .current_tour()
            .and_then(|tour| tour.groups.first())
            .map(|group| group.key.clone())
            .expect("B tour group");
        (
            key,
            browser.tours.get(&root).map(|tour| tour.groups.len()),
            browser.explicit_plan.highlight_paths(&root),
            browser.panel == Some(Panel::Preview),
            browser.panel_target,
            browser.preview_source,
            browser.cleanup.items.len(),
            browser
                .cleanup
                .items
                .first()
                .map(|entry| entry.path.clone()),
        )
    });
    assert_eq!(after, before, "stale A callback must not replace B");
    assert!(!after.0.contains("old A") && after.0.contains("b-"));

    // A fresh result that cannot take focus is still saved paused when the
    // drive has no tour, without clearing the existing plan/preview.
    ui.update(|browser, cx| {
        browser.tours.clear();
        let generation = browser.tour_generation;
        browser.publish_tour_result(&root, &old_page, generation, cx);
    });
    let paused = ui.read(|browser| {
        (
            browser.tours.get(&root).is_some_and(|tour| {
                tour.paused
                    && tour
                        .groups
                        .iter()
                        .any(|group| group.items.iter().any(|entry| entry.path == old_entry.path))
            }),
            browser.explicit_plan.highlight_paths(&root),
            browser.panel == Some(Panel::Preview),
            browser.panel_target,
        )
    });
    assert!(
        paused.0,
        "no-focus publication with no existing tour saves paused"
    );
    assert_eq!(paused.1, vec![b_first.clone()]);
    assert!(paused.2);
    assert!(paused.3);

    let errors = server.shutdown();
    assert!(errors.is_empty());
    drop(ui);
    drop(isolated);
}

#[core::prelude::v1::test]
fn startup_account_preload_handles_no_config_consent_and_authorized_scopes() {
    let _serial: MutexGuard<'static, ()> = TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let (isolated, root, _other, config_dir, config, mut server, page, index) = prepare();
    let page_entries = page.entries.clone();
    let make_page = || {
        let mut p = Page::new(root.clone());
        p.apply(scan::Update::Listed(page_entries.clone()));
        p.apply(scan::Update::Done);
        p
    };

    // 1) No saved config: startup preload finishes without opening panel/focus
    //    and a scan stays local with zero requests.
    server.clear_seen();
    let mut ui = Ui::new_bare(root.clone(), vec![root.clone()], make_page(), index.clone());
    ui.update(|browser, cx| {
        browser.flow.begin_scan(&root);
        browser.flow_after_scan_ready(root.clone(), cx);
    });
    ui.wait_frames("local-only startup decision", |browser| {
        browser.auto_account_ready() && browser.ai.form.is_some() && !browser.flow.waiting_scan()
    });
    let local = ui.read(|browser| {
        (
            browser.flow.pending_consent().is_none(),
            browser.ai.active.is_none(),
            !browser.ask_open,
            browser.panel.is_none(),
            browser.ai.form.is_some(),
            browser.flow.status_text().is_some(),
        )
    });
    assert!(local.0, "no config must stay local");
    assert!(local.1);
    assert!(local.2, "startup preload must not open the Ask-AI bar");
    assert!(local.3, "startup preload must not open a panel");
    assert!(local.4);
    assert!(local.5);
    assert!(!server.seen(), "no config must send zero AI requests");
    drop(ui);

    // Save the loopback account into the isolated config (encrypted secret).
    config.save().expect("save isolated account");
    let secret = config.api_key.clone();

    // 2) Configured but unauthorized: explicit consent prompt, zero requests,
    //    no secret in visible status.
    server.clear_seen();
    let mut ui = Ui::new_bare(root.clone(), vec![root.clone()], make_page(), index.clone());
    ui.update(|browser, cx| {
        browser.flow.begin_scan(&root);
        browser.flow_after_scan_ready(root.clone(), cx);
    });
    ui.wait_frames("configured unauthorized consent prompt", |browser| {
        browser.flow.pending_consent().is_some()
    });
    let unauth = ui.read(|browser| {
        (
            browser
                .flow
                .pending_consent()
                .map(|path| path.to_path_buf()),
            browser.ai.active.is_none(),
            browser.ai.form.is_some(),
            !browser.ask_open,
            browser.panel.is_none(),
            browser.ai.status.contains(&secret)
                || browser
                    .flow
                    .status_text()
                    .unwrap_or_default()
                    .contains(&secret),
        )
    });
    assert_eq!(unauth.0, Some(root.clone()));
    assert!(unauth.1, "unauthorized scan must not start analysis");
    assert!(unauth.2, "form is installed after async startup parse");
    assert!(unauth.3 && unauth.4);
    assert!(!unauth.5, "secret must never be written to status text");
    std::thread::sleep(Duration::from_millis(80));
    ui.frame();
    assert!(
        !server.seen(),
        "unauthorized scan must send zero AI requests"
    );
    drop(ui);

    // 3) Configured + explicitly authorized scope: automatic analysis starts
    //    without opening the AI panel, using the preloaded account.
    let consent_path = config_dir.join("rust-auto-analysis.json");
    fs::write(
        &consent_path,
        serde_json::to_vec(&json!({
            "version": 1,
            "auto_analysis_scopes": [root.to_string_lossy()]
        }))
        .unwrap(),
    )
    .expect("write isolated consent file");
    server.clear_seen();
    let mut ui = Ui::new_bare(root.clone(), vec![root.clone()], make_page(), index);
    ui.update(|browser, cx| {
        browser.flow.begin_scan(&root);
        browser.flow_after_scan_ready(root.clone(), cx);
    });
    ui.wait_frames("authorized scope auto analysis", |browser| {
        browser.ai.active.is_some() || server.seen()
    });
    let auth = ui.read(|browser| {
        (
            browser.ai.active.is_some() || browser.ai.origin == root,
            browser.ai.form.is_some(),
            !browser.ask_open,
            browser.panel.is_none(),
            browser.ai.status.contains(&secret),
        )
    });
    assert!(auth.0, "authorized scope must auto-start analysis");
    assert!(auth.1);
    assert!(auth.2 && auth.3, "auto analysis must not steal focus/panel");
    assert!(!auth.4, "secret must never be written to status text");
    ui.update(|browser, cx| {
        browser.cancel_ai(cx);
    });
    ui.wait_frames("auto analysis cancelled cleanly", |browser| {
        browser.ai.active.is_none()
    });
    let errors = server.shutdown();
    assert!(errors.is_empty(), "loopback fixture errors: {errors:?}");
    drop(ui);
    drop(isolated);
}
