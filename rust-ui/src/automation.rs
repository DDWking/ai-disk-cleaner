//! Opt-in developer command. TestAppContext supplies an in-memory window and a
//! fake HTTP client. No command channel, arbitrary input script or live drives.
use super::{
    Advice, Browser, Filter, Kind, Page, Panel, ProductView, Status, Update, launch, model,
};
use gpui_kit::{
    AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, base::Root, point, px, size,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) fn try_run() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "--automation-smoke" {
        return None;
    }
    let Some(path) = args.next().map(PathBuf::from) else {
        return Some(2);
    };
    if args.next().is_some()
        || !path.is_absolute()
        || !matches!(path.components().next(),Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(),std::path::Prefix::Disk(_)))
        || path.to_string_lossy()[2..].contains(':')
        || path
            .extension()
            .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
    {
        return Some(2);
    }
    let Ok(file) = File::create_new(path) else {
        return Some(2);
    };
    let report = std::panic::catch_unwind(run).unwrap_or_else(|_| json!({
        "checks":[{"id":"ui.exception","name":"GPUI 场景异常","passed":false,"detail":"场景中断，请查看测试进程的错误输出。"}], "metrics":{}
    }));
    let failed = report["checks"]
        .as_array()
        .is_none_or(|r| r.is_empty() || r.iter().any(|c| c["passed"] != true));
    if serde_json::to_writer_pretty(file, &report).is_err() {
        return Some(2);
    }
    Some(i32::from(failed))
}

fn entry(path: PathBuf, size: u64, dir: bool) -> model::Entry {
    model::Entry {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        size,
        complete: true,
        is_dir: dir,
        modified: None,
        advice: Advice::Review,
        kind: Kind::Other,
    }
}
fn ready(path: &Path, rows: Vec<model::Entry>) -> Page {
    let mut p = Page::new(path.to_owned());
    p.apply(Update::Listed(rows));
    p.apply(Update::Done);
    // The fixture simulates an explicitly analyzed scope.
    p.mark_ai_analyzed();
    p
}

/// Entry whose size and modified time come from the real isolated fixture
/// file, so the production preview preflight can verify it honestly.
fn file_entry(path: PathBuf) -> model::Entry {
    let meta = fs::metadata(&path).ok();
    let regular = meta.as_ref().is_some_and(|m| m.is_file());
    model::Entry {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path,
        size: meta
            .as_ref()
            .filter(|_| regular)
            .map(|m| m.len())
            .unwrap_or(0),
        complete: regular,
        is_dir: false,
        modified: meta.and_then(|m| m.modified().ok()),
        advice: Advice::Review,
        kind: Kind::Other,
    }
}

/// QA-only isolated sample root. Every run gets a brand new directory under
/// an explicit isolated root (never a drive root or an existing user folder),
/// and only the files/directories created by this test are removed on drop.
struct OwnedQaTemp(PathBuf);

impl OwnedQaTemp {
    fn create() -> Result<Self, String> {
        let base = std::env::var_os("DASHAOHUO_DOWNLOADS_QA_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(std::env::temp_dir);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = base.join(format!(
            "dashao-downloads-window-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("Downloads")).map_err(|error| error.to_string())?;
        fs::create_dir_all(dir.join("config")).map_err(|error| error.to_string())?;
        Ok(Self(dir))
    }
    fn root(&self) -> &Path {
        &self.0
    }
    fn downloads(&self) -> PathBuf {
        self.root().join("Downloads")
    }
    fn config(&self) -> PathBuf {
        self.root().join("config")
    }
}

impl Drop for OwnedQaTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Point production `KeepList::load()` at the empty isolated config directory
/// for the duration of the preview check, then restore the process value.
struct QaConfigEnv(Option<std::ffi::OsString>);

impl QaConfigEnv {
    fn set(path: &Path) -> Self {
        let previous = std::env::var_os("DASHAOHUO_CONFIG_DIR");
        // SAFETY: the automation checks run serially on one thread, and this
        // guard is dropped before the next check starts.
        unsafe { std::env::set_var("DASHAOHUO_CONFIG_DIR", path) };
        Self(previous)
    }
}

impl Drop for QaConfigEnv {
    fn drop(&mut self) {
        // SAFETY: same serial test-thread ownership as `set`.
        unsafe {
            match self.0.take() {
                Some(previous) => std::env::set_var("DASHAOHUO_CONFIG_DIR", previous),
                None => std::env::remove_var("DASHAOHUO_CONFIG_DIR"),
            }
        }
    }
}

fn write_sample_file(path: &Path, bytes: u64) -> Result<(), String> {
    let file = File::create(path).map_err(|error| error.to_string())?;
    file.set_len(bytes).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

fn optional_shot(s: &mut Session, name: &str) {
    if let Ok(dir) = std::env::var("DASHAOHUO_AUTOMATION_SHOTS") {
        shot(s, Path::new(&dir), name);
    }
}

#[cfg(windows)]
fn working_set() -> Option<usize> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: the output buffer is live and matches the requested byte count.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (ok != 0).then_some(counters.WorkingSetSize)
}

fn fixture(window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Browser>) -> Browser {
    let a = PathBuf::from("<disk-A>");
    let b = PathBuf::from("<disk-B>");
    let mut browser = Browser::with_targets(
        window,
        cx,
        340.,
        launch::Targets {
            first: a.clone(),
            drives: vec![a.clone(), b.clone()],
            pending: Default::default(),
            automatic: false,
        },
    );
    browser.keep_loaded = true;
    let mut folders = Vec::new();
    let mut insights = Vec::new();
    for (name, bytes) in [("Alpha", 2048), ("Beta", 1024)] {
        let path = a.join(name);
        folders.push(entry(path.clone(), bytes, true));
        let cache = path.join("GPUCache");
        insights.push((entry(cache.clone(), bytes, true), Default::default()));
        browser.cache.push_back(ready(
            &cache,
            vec![entry(cache.join("tile.dat"), bytes, false)],
        ));
    }
    folders.push(entry(a.join("memo.txt"), 128, false));
    folders.push(entry(a.join(".ssh"), 64, true));
    // The Alpha page lists GPUCache directly (Clean) beside a non-Clean
    // sibling, so entering it under the Clean filter shows exactly one row.
    let alpha = a.join("Alpha");
    let mut alpha_page = Page::new(alpha.clone());
    alpha_page.apply(Update::Listed(vec![
        entry(alpha.join("GPUCache"), 2048, true),
        entry(alpha.join("notes.txt"), 128, false),
    ]));
    alpha_page.apply(Update::Insights(vec![(
        entry(alpha.join("GPUCache"), 2048, true),
        Default::default(),
    )]));
    alpha_page.apply(Update::Done);
    alpha_page.mark_ai_analyzed();
    browser.cache.push_back(alpha_page);
    // A deep Review version branch under Alpha, mirroring the reported
    // flattened .nuget version rows: layered 待看 must carry it on Alpha
    // instead of listing it at the drive level.
    insights.push((
        entry(a.join("Alpha/oldtool/1.0.3179.45"), 90, true),
        Default::default(),
    ));
    browser.page.apply(Update::Listed(folders));
    browser.page.apply(Update::Insights(insights));
    browser.page.apply(Update::Done);
    browser.page.mark_ai_analyzed();
    browser
        .cache
        .push_back(ready(&b, vec![entry(b.join("video.mp4"), 1400, false)]));
    browser
}

struct Session {
    view: Entity<Browser>,
    window: VisualTestContext,
    checks: Vec<Value>,
}
impl Session {
    fn new() -> Self {
        let mut app = TestAppContext::single();
        app.update(gpui_kit::init);
        let mut view = None;
        let handle = app.open_window(size(px(1040.), px(820.)), |window, cx| {
            let browser = cx.new(|cx| fixture(window, cx));
            view = Some(browser.clone());
            Root::new(browser, window, cx)
        });
        let mut s = Self {
            view: view.unwrap(),
            window: VisualTestContext::from_window(handle.into(), &app),
            checks: vec![],
        };
        s.frame();
        s
    }
    fn frame(&mut self) {
        self.window.run_until_parked();
        self.window.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    fn click(&mut self, x: f32, y: f32) {
        let pos = point(px(x), px(y));
        self.window
            .simulate_mouse_move(pos, None, Modifiers::default());
        self.window.simulate_click(pos, Modifiers::default());
        self.frame();
    }
    fn keys(&mut self, keys: &str) {
        self.window.simulate_keystrokes(keys);
        self.frame();
    }
    fn read<T>(&self, f: impl FnOnce(&Browser) -> T) -> T {
        self.window.read(|cx| f(self.view.read(cx)))
    }
    fn sample(&mut self, rows: Vec<model::Entry>) {
        self.window.update(|window, cx| {
            self.view.update(cx, |v, cx| {
                v.basket.clear();
                v.page = ready(Path::new(""), rows);
                v.cursor = None;
                v.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                window.focus(&v.focus, cx);
                cx.notify();
            })
        });
        self.frame();
    }
    fn check(&mut self, id: &str, name: &str, expected: &str, passed: bool) {
        let detail = self.read(|v| {
            format!(
                "{expected}；实际：目录 {}，筛选「{}」，搜索「{}」，{} 行，已选 {} 项。",
                if v.page.sample() {
                    "示例".to_owned()
                } else {
                    v.page.path.display().to_string()
                },
                v.page.filter.label(),
                v.page.query,
                v.page.row_count(),
                v.basket.len()
            )
        });
        self.checks
            .push(json!({"id":id,"name":name,"detail":detail,"passed":passed}));
    }
}

fn png_from_rgba(width: u32, height: u32, raw: &[u8]) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1)));
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_data = Vec::with_capacity(4 + data.len());
        crc_data.extend_from_slice(kind);
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
    }
    let stride = width as usize * 4;
    let mut scanlines = Vec::with_capacity((stride + 1) * height as usize);
    for row in 0..height as usize {
        scanlines.push(0);
        scanlines.extend_from_slice(&raw[row * stride..(row + 1) * stride]);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<_> = scanlines.chunks(65535).collect();
    for (index, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(index + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let mut adler_a = 1u32;
    let mut adler_b = 0u32;
    for &byte in &scanlines {
        adler_a = (adler_a + byte as u32) % 65521;
        adler_b = (adler_b + adler_a) % 65521;
    }
    zlib.extend_from_slice(&((adler_b << 16) | adler_a).to_be_bytes());
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    png
}
fn shot(s: &mut Session, dir: &Path, name: &str) {
    let stem = Path::new(name)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let fail = |reason: String| {
        let _ = fs::write(dir.join(format!("{stem}.error.txt")), reason);
    };
    match s.window.update(|window, _cx| window.render_to_image()) {
        Ok(image) => {
            let bytes = png_from_rgba(image.width(), image.height(), image.as_raw());
            if let Err(error) = fs::write(dir.join(name), bytes) {
                fail(error.to_string());
            }
        }
        Err(error) => fail(format!("{error}")),
    }
}
fn capture_shots(s: &mut Session, dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let gpu = PathBuf::from("<disk-A>/Alpha/GPUCache");
    let mut gpu_entry = entry(gpu.clone(), 2048, true);
    gpu_entry.advice = Advice::Clean;
    gpu_entry.kind = Kind::Cache;
    let memo = entry(PathBuf::from("<disk-A>/memo.txt"), 128, false);
    // Before: a real page that was never marked analyzed.
    s.window.update(|window, cx| {
        s.view.update(cx, |v, cx| {
            v.basket.clear();
            let mut page = Page::new(PathBuf::from("<disk-A>"));
            page.apply(Update::Listed(vec![gpu_entry.clone(), memo.clone()]));
            page.apply(Update::Done);
            v.page = page;
            v.cursor = None;
            v.search
                .update(cx, |input, cx| input.set_value("", window, cx));
            window.focus(&v.focus, cx);
            cx.notify();
        });
    });
    s.frame();
    shot(s, dir, "before-automation.png");
    // After: the analyzed fixture page with a complete AI decision on
    // the GPUCache entry, filtered straight to the clean objects.
    s.sample(vec![gpu_entry, memo]);
    s.window.update(|window, cx| {
        let _ = window;
        s.view.update(cx, |v, cx| {
            v.page.decided(
                gpu.clone(),
                dashao_huo::ai::Decision {
                    purpose: "显卡缓存".into(),
                    kind: Some(Kind::Cache),
                    advice: Some(Advice::Clean),
                    reason: "可重新生成的渲染缓存副本".into(),
                    impact: "删除后重新打开应用会自动重建".into(),
                    ..Default::default()
                },
            );
            v.page.finish_batch();
            v.page.filter = Filter::Advice(Advice::Clean);
            v.relist(cx);
        });
    });
    s.frame();
    shot(s, dir, "after-direct.png");
    s.window.update(|window, cx| {
        let _ = window;
        s.view.update(cx, |v, cx| v.show(Some(Panel::Item(0)), cx));
    });
    s.frame();
    shot(s, dir, "detail-after.png");
}
fn check_facets(s: &mut Session) {
    // Distinct powers of two let each total identify exactly which rows it contains.
    let rows = Kind::ALL
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let mut e = entry(format!("<示例>/item{i}").into(), 1 << i, true);
            e.kind = kind;
            e.advice = Advice::ALL[i % Advice::ALL.len()];
            e
        })
        .collect();
    s.sample(rows);
    let mut errors = Vec::new();
    let mut verify = |s: &mut Session, filter: Filter, count: usize, bytes: u64| {
        s.read(|v| {
            let p = &v.page;
            let shown = p.visible.iter().map(|&i| p.entries[i].size).sum::<u64>();
            let total = p.totals.get(&filter).copied().unwrap_or_default();
            let all = p.totals.get(&Filter::All).copied().unwrap_or_default();
            if p.filter != filter || p.visible.len() != count || shown != bytes || total != bytes || all != 255 {
                errors.push(format!(
                    "{} 应为 {count} 行 {bytes} B，实际 {}：{} 行 {shown} B，侧栏 {total} B，全部 {all} B",
                    filter.label(), p.filter.label(), p.visible.len()
                ));
            }
        })
    };
    // 新版侧栏在顶栏（56px）下方：智能清理建议页签中心 112+30i；文件浏览
    // 「全部」中心 74，用途中心 142+30i。
    s.window.update(|window, cx| {
        let _ = window;
        s.view
            .update(cx, |v, cx| v.set_product_view(ProductView::Cleanup, cx));
    });
    s.frame();
    for (i, advice) in Advice::ALL.into_iter().enumerate() {
        s.click(95., 112. + 30. * i as f32);
        verify(s, Filter::Advice(advice), 2, 17 << i);
    }
    s.window.update(|window, cx| {
        let _ = window;
        s.view
            .update(cx, |v, cx| v.set_product_view(ProductView::Files, cx));
    });
    s.frame();
    s.click(95., 74.);
    verify(s, Filter::All, 8, 255);
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        s.click(95., 142. + 30. * i as f32);
        verify(s, Filter::Kind(kind), 1, 1 << i);
    }
    s.check(
        "ui.facets",
        "逐项点击清理建议和用途分类",
        &format!(
            "4 个建议、8 个用途的列表容量应与侧栏一致，全部 255 B。{}",
            errors.join("；")
        ),
        errors.is_empty(),
    );
}

/// 增长模块可复现风险段：只在总装设置 DASHAOHUO_GROWTH_QA_DIR（D 盘隔离目录）
/// 时运行，直接调用真实 GrowthState（不经文件浏览像素层）。未设置则零检查，
/// 不静默冒充通过；完整风险分析见 dist/verify/product-v2/acceptance/receipt.md。
fn growth_risk_checks() -> Vec<Value> {
    use crate::growth::{
        CaptureOutcome, ChangeKind, GrowthCaliber, GrowthReport, GrowthRowInput, GrowthScan,
        GrowthState, ScanEvidence, VolumeId,
    };
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * 1024 * 1024;
    fn grow_row(path: &str, size: u64) -> GrowthRowInput {
        GrowthRowInput {
            path: PathBuf::from(path),
            size,
            complete: true,
            is_dir: true,
        }
    }
    fn grow_scan(at: u64, rows: Vec<GrowthRowInput>) -> GrowthScan {
        GrowthScan {
            root: PathBuf::from(r"Q:\"),
            caliber: GrowthCaliber::Directory,
            admin: false,
            at,
            measured: true,
            projected: false,
            truncated: false,
            rows,
        }
    }
    fn volume(id: u32) -> Option<VolumeId> {
        Some(VolumeId::new(
            id,
            format!("00000000-0000-0000-0000-{id:012x}"),
        ))
    }
    fn evidence(id: u32, skipped: u64, deep_complete: bool) -> ScanEvidence {
        ScanEvidence {
            volume: volume(id),
            skipped,
            fallback: false,
            cache_error: false,
            inside_application: false,
            deep_complete,
        }
    }
    fn report(state: &mut GrowthState) -> Option<GrowthReport> {
        state
            .scope_for(
                Some(Path::new(r"Q:\")),
                Some(GrowthCaliber::Directory),
                false,
            )
            .and_then(|scope| scope.report)
    }
    fn paths_of(report: &GrowthReport, kind: ChangeKind) -> Vec<String> {
        let mut out: Vec<String> = report
            .growth
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.path.clone())
            .collect();
        if kind == ChangeKind::FirstSeen {
            out.extend(report.first_seen.iter().map(|r| r.path.clone()));
        }
        out
    }
    let Some(base) = std::env::var("DASHAOHUO_GROWTH_QA_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        return Vec::new();
    };
    let mut checks = Vec::new();
    // Every section gets a clean isolated config directory so repeated smoke
    // runs never inherit an older baseline (first/second scan + restart).
    let fresh_config = |label: &str| {
        let dir = format!(r"{base}\{label}");
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: serial section, runs before Session::new; no other reader.
        unsafe { std::env::set_var("DASHAOHUO_CONFIG_DIR", &dir) };
    };
    // G1（P-G1）：首扫因跳过/无权而不完整（skipped=1, 截断=0），次扫同样卷
    // 完整出现 Q:\Locked 时不得标「新增」，只能列「首次观察」。
    fresh_config("g1");
    let mut g1 = GrowthState::default();
    let g1_first = g1.record_scan_with_evidence(
        grow_scan(100, vec![grow_row(r"Q:\Open", GIB)]),
        evidence(1, 1, false),
    );
    let g1_second = g1.record_scan_with_evidence(
        grow_scan(
            200,
            vec![grow_row(r"Q:\Open", GIB), grow_row(r"Q:\Locked", 3 * GIB)],
        ),
        evidence(1, 0, false),
    );
    let g1_report = report(&mut g1);
    let g1_new = g1_report
        .as_ref()
        .map(|r| paths_of(r, ChangeKind::New))
        .unwrap_or_default();
    let g1_first_seen = g1_report
        .as_ref()
        .map(|r| paths_of(r, ChangeKind::FirstSeen))
        .unwrap_or_default();
    checks.push(json!({
        "id": "growth.missed-not-new",
        "name": "首扫未见的老文件夹次扫不得标新增",
        "detail": format!(
            r"首扫 skipped=1、同卷同口径；次扫完整覆盖并出现 Q:\Locked。首扫={g1_first:?}、次扫={g1_second:?}；新增列表：[{}]；首次观察：[{}]；期望新增不含 Locked 且列首次观察。",
            g1_new.join("，"), g1_first_seen.join("，")
        ),
        "passed": g1_first == CaptureOutcome::BaselineEstablished
            && g1_second == CaptureOutcome::ReportProduced
            && !g1_new.iter().any(|p| p.eq_ignore_ascii_case(r"Q:\Locked"))
            && g1_first_seen.iter().any(|p| p.eq_ignore_ascii_case(r"Q:\Locked"))
    }));
    // G2（P-G2）：基线 8192 行封顶丢弃过的老文件夹，次扫入围后不得被标「新增」，
    // 只能列「首次观察」；基线与本次截断标志都如实说明。
    fresh_config("g2");
    let big_rows = |target: u64| -> Vec<GrowthRowInput> {
        let mut rows: Vec<GrowthRowInput> = (0..8192u64)
            .map(|i| grow_row(&format!(r"Q:\d{i}"), (10000 - i) * MIB))
            .collect();
        rows.push(grow_row(r"Q:\Target", target));
        rows
    };
    let mut g2 = GrowthState::default();
    let g2_first =
        g2.record_scan_with_evidence(grow_scan(100, big_rows(5 * MIB)), evidence(1, 0, false));
    let g2_second =
        g2.record_scan_with_evidence(grow_scan(200, big_rows(5000 * MIB)), evidence(1, 0, false));
    let g2_report = report(&mut g2);
    let g2_new = g2_report
        .as_ref()
        .map(|r| paths_of(r, ChangeKind::New))
        .unwrap_or_default();
    let g2_first_seen = g2_report
        .as_ref()
        .map(|r| paths_of(r, ChangeKind::FirstSeen))
        .unwrap_or_default();
    let g2_flags = g2_report
        .as_ref()
        .is_some_and(|r| r.baseline_truncated && r.current_truncated);
    checks.push(json!({
        "id": "growth.cap-not-new",
        "name": "8192 封顶丢弃过的老文件夹不得标新增",
        "detail": format!(
            r"首扫 8193 行使 5 MiB 的 Q:\Target 被封顶丢弃，次扫其涨至 5000 MiB 后新增列表：[{}]；首次观察：[{}]；截断口径声明={g2_flags}；期望新增不含 Target 且列首次观察。",
            g2_new.join("，"), g2_first_seen.join("，")
        ),
        "passed": g2_first == CaptureOutcome::BaselineEstablished
            && g2_second == CaptureOutcome::ReportProduced
            && !g2_new.iter().any(|p| p.eq_ignore_ascii_case(r"Q:\Target"))
            && g2_first_seen.iter().any(|p| p.eq_ignore_ascii_case(r"Q:\Target"))
            && g2_flags
    }));
    // G3（P-G3 + 重启）：基线持久化后重新加载，同盘符但卷身份不同（serial/GUID）
    // 必须重建基线，不得把异卷同名路径当同一文件夹算增长；同卷第三次才对照。
    fresh_config("g3");
    let mut g3 = GrowthState::default();
    let g3_first = g3.record_scan_with_evidence(
        grow_scan(100, vec![grow_row(r"Q:\A", 2 * GIB)]),
        evidence(1, 0, false),
    );
    drop(g3);
    let mut reloaded = GrowthState::default();
    let g3_swap = reloaded.record_scan_with_evidence(
        grow_scan(200, vec![grow_row(r"Q:\A", 3 * GIB)]),
        evidence(2, 0, false),
    );
    let g3_same = reloaded.record_scan_with_evidence(
        grow_scan(300, vec![grow_row(r"Q:\A", 4 * GIB)]),
        evidence(2, 0, false),
    );
    let g3_report = report(&mut reloaded);
    let g3_growth = g3_report
        .as_ref()
        .and_then(|r| {
            r.growth
                .iter()
                .find(|row| row.path.eq_ignore_ascii_case(r"Q:\A"))
        })
        .map(|row| (row.kind, row.delta));
    checks.push(json!({
        "id": "growth.volume-swap",
        "name": "同盘符换卷不得续算同一文件夹增长（含重启读回）",
        "detail": format!(
            "首扫卷 1 建基线={g3_first:?}；重启读回后卷 2 同路径 2→3 GiB 应为 BaselineEstablished，实际 {g3_swap:?}；卷 2 再扫 3→4 GiB={g3_same:?}，增长行 {g3_growth:?}；期望 (Grown, +1 GiB)。"
        ),
        "passed": g3_first == CaptureOutcome::BaselineEstablished
            && g3_swap == CaptureOutcome::BaselineEstablished
            && g3_same == CaptureOutcome::ReportProduced
            && matches!(g3_growth, Some((ChangeKind::Grown, delta)) if delta == GIB as i64)
    }));
    // G4（不变量）：三级父子链同时 +100 MiB，去叠后只保留最深层精确增量，
    // 不祖先与后代双列，合计严格等于展示行之和。
    fresh_config("g4");
    let mut g4 = GrowthState::default();
    let g4_first = g4.record_scan_with_evidence(
        grow_scan(
            100,
            vec![
                grow_row(r"Q:\A", 100 * MIB),
                grow_row(r"Q:\A\B", 90 * MIB),
                grow_row(r"Q:\A\B\C", 85 * MIB),
            ],
        ),
        evidence(1, 0, true),
    );
    let g4_second = g4.record_scan_with_evidence(
        grow_scan(
            200,
            vec![
                grow_row(r"Q:\A", 200 * MIB),
                grow_row(r"Q:\A\B", 190 * MIB),
                grow_row(r"Q:\A\B\C", 185 * MIB),
            ],
        ),
        evidence(1, 0, true),
    );
    let (g4_rows, g4_total) = report(&mut g4)
        .map(|report| {
            (
                report
                    .growth
                    .iter()
                    .map(|r| r.path.clone())
                    .collect::<Vec<_>>(),
                report.growth_total,
            )
        })
        .unwrap_or_default();
    let lower: Vec<String> = g4_rows.iter().map(|p| p.to_lowercase()).collect();
    let ancestor_pair = lower.iter().any(|a| {
        lower.iter().any(|b| {
            b.len() > a.len() && b.starts_with(a.as_str()) && b.as_bytes()[a.len()] == b'\\'
        })
    });
    let deepest_only = g4_rows.len() == 1 && g4_rows[0].eq_ignore_ascii_case(r"Q:\A\B\C");
    checks.push(json!({
        "id": "growth.chain-no-double",
        "name": "三级父子链增长不双列双计",
        "detail": format!(
            "A/B/C 各 +100 MiB 后报告行：[{}]，growth_total={} MiB；期望仅最深层一行且合计 100 MiB。",
            g4_rows.join("，"),
            g4_total / MIB
        ),
        "passed": g4_first == CaptureOutcome::BaselineEstablished
            && g4_second == CaptureOutcome::ReportProduced
            && !ancestor_pair
            && deepest_only
            && g4_total == 100 * MIB
    }));
    checks
}

fn run() -> Value {
    let growth_checks = growth_risk_checks();
    let mut s = Session::new();
    let root = Path::new("<disk-A>");
    s.check(
        "ui.initial",
        "初始清理选择",
        "默认不勾选，显示 4 个直接子项",
        s.read(|v| v.basket.is_empty() && v.page.row_count() == 4),
    );
    s.check(
        "ui.v2-overview-default",
        "新版默认落空间概览",
        "未点击任何导航时主模式为空间概览且未勾选",
        s.read(|v| v.product_view == ProductView::Overview && v.basket.is_empty()),
    );
    s.window
        .update(|_, cx| s.view.update(cx, |v, cx| v.open_cleanup_suggestions(cx)));
    s.frame();
    let clean = Filter::Advice(Advice::Clean);
    // Flattened analyzed view: the two deep GPUCache objects list
    // directly (folded into one same-name group), nothing pre-selected.
    let flattened = s.read(|v| {
        let p = &v.page;
        p.filter == clean
            && v.product_view == ProductView::Cleanup
            && p.group_count() == 1
            && p.totals.get(&clean) == Some(&3072)
            && v.basket.is_empty()
            && p.visible.len() == 2
            && p.visible.iter().all(|&i| p.entries[i].name == "GPUCache")
            && p.visible.iter().all(|&i| p.relative_parent(i).is_some())
    });
    s.check(
        "ui.filter",
        "侧栏筛选直达实际对象",
        "点击可清理，直接显示 Alpha、Beta 内的两个 GPUCache 并折叠为一组，容量 3072 B 且未勾选",
        flattened,
    );
    if flattened {
        // Expand the group with the keyboard: real members appear.
        s.keys("down enter");
    }
    let expanded = s.read(|v| {
        v.page.row_count() == 3
            && v.page.row_at(1).is_some_and(|r| r.entry().is_some())
            && v.page.row_at(2).is_some_and(|r| r.entry().is_some())
    });
    if expanded {
        // Select the first real member; entering it lands in its own
        // All view (its direct tile.dat row), basket keeps the member.
        s.keys("down space");
        s.check(
            "ui.group-select",
            "展开后选中实际成员",
            "空格选中展开后的首个 GPUCache 成员",
            s.read(|v| v.basket.len() == 1),
        );
        s.keys("enter");
    }
    let gpu_cache = root.join("Alpha").join("GPUCache");
    let entered_cache = s.read(|v| {
        v.page.path == gpu_cache
            && v.product_view == ProductView::Cleanup
            && v.page.filter == clean
            && v.page.row_count() == 1
            && v.page.visible.len() == 1
            && v.page.entries[v.page.visible[0]].name == "tile.dat"
            && v.basket.contains(&gpu_cache)
    });
    s.check(
        "ui.group",
        "展开分组并进入实际成员",
        "回车展开折叠组，空格选中 Alpha/GPUCache，回车进入其自身列表（保持智能清理·可清理，仅显示 tile.dat），且选中保留",
        flattened && expanded && entered_cache,
    );
    if entered_cache {
        s.keys("backspace");
    }
    s.check(
        "ui.history",
        "返回恢复筛选与位置",
        "应回到原可清理筛选页（含展开的分组与已选成员），而非物理上级",
        entered_cache
            && s.read(|v| {
                v.page.path == root
                    && v.page.filter == clean
                    && v.page.row_count() == 3
                    && v.basket.contains(&gpu_cache)
                    && v.history.is_empty()
            }),
    );
    // 智能清理视图内「待看」页签：顶栏 56 + 侧栏顶 3 + 标题 38 + 第 3 档中心 75 = 172。
    s.click(95., 172.);
    let review_flat = s.read(|v| {
        let p = &v.page;
        let alpha = p.entries.iter().position(|e| e.name == "Alpha");
        // Outermost semantics: Alpha (Review) owns the deep version row
        // in the flat list; the version itself is reached via search
        // below. Direct Review rows list, nothing browse-only.
        p.filter == Filter::Advice(Advice::Review)
            && !p.visible.is_empty()
            && p.visible.iter().all(|&i| !p.browse_only(i))
            && !p
                .visible
                .iter()
                .any(|&i| p.entries[i].path.to_string_lossy().contains("1.0.3179"))
            && alpha.is_some_and(|i| p.review_inside(i).0 >= 1)
            && v.basket.len() == 1
    });
    s.check(
        "ui.review-flat",
        "待看侧栏显示最外层实际对象",
        "点击待看显示最外层 Review 行，Alpha 携带深层版本分支，已选成员不丢失且无 browse-only 行",
        review_flat,
    );
    s.window.update(|window, cx| {
        s.view.update(cx, |v, cx| {
            v.page.query = "oldtool".into();
            v.relist(cx);
        });
        let _ = window;
    });
    s.frame();
    let review_search = s.read(|v| {
        let p = &v.page;
        p.visible.iter().any(|&i| {
            i >= p.direct_count()
                && p.entries[i].path.to_string_lossy().contains("1.0.3179")
                && p.relative_parent(i)
                    .is_some_and(|r| r == Path::new("Alpha/oldtool"))
        })
    });
    s.check(
        "ui.review-search",
        "待看搜索深层命中带路径",
        "搜索 oldtool 应命中深层版本行并显示 Alpha/oldtool 来源",
        review_search,
    );
    s.window.update(|window, cx| {
        s.view.update(cx, |v, cx| {
            v.page.query.clear();
            v.search
                .update(cx, |input, cx| input.set_value("", window, cx));
            v.relist(cx);
        });
    });
    s.frame();
    // 顶栏「文件浏览」标签（中心 y=28）把建议筛选归一为全部；再点「全部」
    // 页签（中心 y=74）；文件工具栏最右是搜索框。
    s.click(489., 28.);
    s.click(95., 74.);
    s.click(932., 78.);
    s.keys("m e m o");
    s.check(
        "ui.search",
        "搜索框联动列表",
        "输入 memo 应仅保留 memo.txt",
        s.read(|v| {
            v.page.query == "memo"
                && v.page.visible.len() == 1
                && v.page.entries[v.page.visible[0]].name == "memo.txt"
        }),
    );
    let mut durations = Vec::with_capacity(100);
    let mut switches = 0;
    #[cfg(windows)]
    let before = working_set();
    let start = Instant::now();
    for n in 0..100 {
        let index = 1 - n % 2;
        if !s.read(|v| {
            v.cache
                .iter()
                .any(|p| p.path == v.drives[index] && p.status == Status::Ready)
        }) {
            break;
        }
        let started = Instant::now();
        s.click(if index == 1 { 143. } else { 58. }, 707.);
        if !s.read(|v| {
            v.page.path == v.drives[index]
                && v.page.status == Status::Ready
                && v.page.row_count() == 1
                && v.page.query == if index == 1 { "" } else { "memo" }
        }) {
            break;
        }
        durations.push(started.elapsed().as_secs_f64() * 1000.);
        switches += 1;
    }
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    #[cfg(windows)]
    let after = working_set();
    s.check(
        "ui.drives",
        "模拟盘切换与状态隔离",
        &format!("目标 100 次，成功 {switches} 次；返回 A 盘时保留搜索"),
        switches == 100,
    );
    check_facets(&mut s);
    // No local recommendation is visible before a complete publication.
    {
        let gpu = PathBuf::from("<disk-A>/Alpha/GPUCache");
        let mut gpu_entry = entry(gpu.clone(), 2048, true);
        gpu_entry.advice = Advice::Clean;
        gpu_entry.kind = Kind::Cache;
        let memo = entry(PathBuf::from("<disk-A>/memo.txt"), 128, false);
        s.window.update(|window, cx| {
            s.view.update(cx, |v, cx| {
                v.basket.clear();
                let mut page = Page::new(PathBuf::from("<disk-A>"));
                page.apply(Update::Listed(vec![gpu_entry.clone(), memo.clone()]));
                page.apply(Update::Done);
                v.page = page;
                v.cursor = None;
                v.product_view = ProductView::Overview;
                v.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                window.focus(&v.focus, cx);
                cx.notify();
            });
        });
        s.frame();
        let at_overview = s.read(|v| {
            v.product_view == ProductView::Overview && !v.page.ai_analyzed() && v.basket.is_empty()
        });
        s.check(
            "ui.v2-noai-cleanup",
            "未接入 AI 只显示占用",
            "本地缓存签名不产生方案或勾选",
            at_overview
                && s.read(|v| v.current_tour().is_none() && v.page.published_tier(0).is_none()),
        );
        s.click(489., 28.);
        let files = s
            .read(|v| v.product_view == ProductView::Files && v.page.path == Path::new("<disk-A>"));
        s.click(395., 28.);
        s.check(
            "ui.v2-nav",
            "三个主入口",
            "文件浏览和概览切换保留当前范围",
            files && s.read(|v| v.product_view == ProductView::Overview),
        );
        s.window.update(|window, cx| {
            s.view.update(cx, |v, cx| {
                let root = PathBuf::from("<disk-A>");
                let mut p = Page::new(root.clone());
                let rows: Vec<_> = ["GPUCache", "Videos", "Notes"]
                    .iter()
                    .map(|name| entry(root.join(name), 1024, true))
                    .collect();
                p.apply(Update::Listed(rows.clone()));
                p.apply(Update::Done);
                for (e, tier) in rows
                    .iter()
                    .zip([Advice::Clean, Advice::Suggested, Advice::Review])
                {
                    p.decided(
                        e.path.clone(),
                        dashao_huo::ai::Decision {
                            purpose: e.name.clone(),
                            advice: Some(tier),
                            reason: "Local evidence".into(),
                            impact: "Check first".into(),
                            ..Default::default()
                        },
                    );
                }
                p.finish_batch();
                v.page = p;
                v.cursor = None;
                v.start_tour_for(&root, None, true, cx);
                window.focus(&v.focus, cx);
            })
        });
        s.frame();
        let valid = s.read(|v| {
            v.basket.is_empty()
                && v.current_tour()
                    .is_some_and(|t| t.groups.len() == 3 && !t.paused && t.plan_bytes() == 0)
        });
        s.keys("ctrl-k");
        let ask = s.read(|v| {
            v.ask_open && v.ask_context.as_ref() == Some(&Path::new("<disk-A>").join("GPUCache"))
        });
        s.keys("escape");
        let dismissed = ask && s.read(|v| !v.ask_open && v.basket.is_empty());
        let detail = if valid && ask && dismissed {
            "三档生效，Ctrl+K 绑定当前组，无默认方案/勾选".to_owned()
        } else {
            format!(
                "三档生效，Ctrl+K 绑定当前组，无默认方案/勾选 [valid={valid} ask={ask} dismissed={dismissed}]"
            )
        };
        s.check(
            "ui.agent-review",
            "发布后主动带看",
            &detail,
            valid && ask && dismissed,
        );
        s.window
            .update(|_, cx| s.view.update(cx, |v, _| v.tours.clear()));
    }
    // S33 原型定向回归：25+18+12+12 MiB 四个可清理子项分布在本地档位不同
    // （Review / Suggested / Review）的可操作父目录内，全部父级被 AI 封顶为
    // Suggested 时，Clean 视图仍应列出四项真实对象；同名 GPUCache 折叠成
    // 55 MiB 一组，展开按对象选中与批量计量不双计；进入成员再返回、搜索、
    // 切换 Files/Cleanup 后计数与选择保持一致。
    {
        const MIB: u64 = 1 << 20;
        let s33_root = Path::new("<disk-A>");
        let mut s33_page = Page::new(s33_root.to_path_buf());
        s33_page.apply(Update::Listed(vec![
            entry(s33_root.join("工程甲"), 45 * MIB, true),
            entry(s33_root.join("backup"), 24 * MIB, true),
            entry(s33_root.join("工程丙"), 16 * MIB, true),
        ]));
        s33_page.apply(Update::Insights(vec![
            (
                entry(s33_root.join("工程甲").join("GPUCache"), 25 * MIB, true),
                Default::default(),
            ),
            (
                entry(s33_root.join("工程甲").join("Code Cache"), 12 * MIB, true),
                Default::default(),
            ),
            (
                entry(s33_root.join("backup").join("GPUCache"), 18 * MIB, true),
                Default::default(),
            ),
            (
                entry(s33_root.join("工程丙").join("GPUCache"), 12 * MIB, true),
                Default::default(),
            ),
        ]));
        s33_page.apply(Update::Done);
        let s33_locals: Vec<Advice> = ["工程甲", "backup", "工程丙"]
            .iter()
            .filter_map(|name| {
                s33_page
                    .entries
                    .iter()
                    .find(|e| e.name == *name)
                    .map(|e| e.advice)
            })
            .collect();
        for parent in ["工程甲", "backup", "工程丙"] {
            s33_page.decided(
                s33_root.join(parent),
                dashao_huo::ai::Decision {
                    purpose: "工程资料".into(),
                    kind: Some(Kind::Other),
                    advice: Some(Advice::Clean),
                    reason: "模型看到可清理子项".into(),
                    impact: "删除后需要重新生成".into(),
                    ..Default::default()
                },
            );
        }
        s33_page.finish_batch();
        let s33_member = s33_root.join("工程甲").join("GPUCache");
        let mut s33_child = Page::new(s33_member.clone());
        s33_child.apply(Update::Listed(vec![entry(
            s33_member.join("tile.dat"),
            1024,
            false,
        )]));
        s33_child.apply(Update::Done);
        s.window.update(|window, cx| {
            s.view.update(cx, |v, cx| {
                v.basket.clear();
                v.page = s33_page;
                v.cache.push_back(s33_child);
                v.cursor = None;
                v.product_view = ProductView::Overview;
                v.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                window.focus(&v.focus, cx);
                cx.notify();
            });
        });
        s.frame();
        s.window.update(|window, cx| {
            let _ = window;
            s.view.update(cx, |v, cx| v.open_cleanup_suggestions(cx));
        });
        s.frame();
        let s33_clean = Filter::Advice(Advice::Clean);
        let s33_initial = s.read(|v| {
            let p = &v.page;
            let parents_suggested = ["工程甲", "backup", "工程丙"].iter().all(|name| {
                p.entries
                    .iter()
                    .find(|e| e.name == *name)
                    .is_some_and(|e| e.advice == Advice::Suggested)
            });
            v.product_view == ProductView::Cleanup
                && p.filter == s33_clean
                && p.totals.get(&s33_clean) == Some(&(67 * MIB))
                && p.group_count() == 1
                && p.visible.len() == 4
                && p.visible.iter().all(|&i| p.relative_parent(i).is_some())
                && !p.browse_only(p.visible[0])
                && v.basket.is_empty()
                && parents_suggested
                && s33_locals.iter().all(|a| *a != Advice::Clean)
        });
        s.check(
            "ui.v2-s33-clean",
            "AI 封顶 Suggested 父级下 Clean 仍找到四个真实子项",
            "25+18+12+12 MiB 四子项分布在本地 Review/Suggested 父级且全部被 AI 封顶 Suggested；Clean 列表四项、合计 67 MiB、GPUCache 折叠一组、零预选",
            s33_initial,
        );
        // 行布局：松散 Code Cache 行、分隔行、折叠的 GPUCache 组；键盘从松散行
        // 跳到组（跳过不可选分隔行）展开。展开后组头不参与对象计量。
        s.keys("down down enter");
        let s33_expanded = s.read(|v| {
            let p = &v.page;
            let children = (0..p.row_count())
                .filter_map(|n| match p.row_at(n) {
                    Some(dashao_huo::page::TableRow::Child(i)) => Some(i),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let group = (0..p.entries.len())
                .find_map(|id| p.result_group(id))
                .is_some_and(|g| g.expanded && g.members.len() == 3 && g.bytes == 55 * MIB);
            p.row_count() == 6
                && children.len() == 3
                && children.iter().map(|&i| p.entries[i].size).sum::<u64>() == 55 * MIB
                && group
        });
        s.check(
            "ui.v2-s33-expanded",
            "展开 GPUCache 折叠组按真实对象计量",
            "键盘展开后 3 个 GPUCache 子对象可见（组头+分隔行不计入对象），成员大小和 55 MiB、全页可见对象和仍为 67 MiB",
            s33_expanded,
        );
        if s33_expanded {
            // 选中展开后的首个对象（工程甲/GPUCache 25 MiB），计费只加单个对象，
            // 不加 55 MiB 组头，也不与 Code Cache/其他成员双计。
            s.keys("down space");
        }
        let s33_selected = s.read(|v| {
            let p = &v.page;
            let member_i = p.entries.iter().position(|e| e.path == s33_member);
            v.basket.len() == 1
                && member_i.is_some_and(|i| v.basket.contains(&p.entries[i].path))
                && v.basket.bytes() == 25 * MIB
                && (v.basket.bytes() < 55 * MIB)
        });
        if s33_selected {
            s.keys("enter");
        }
        let s33_entered = s.read(|v| {
            v.page.path == s33_member
                && v.product_view == ProductView::Cleanup
                && v.page.filter == s33_clean
                && v.page.row_count() == 1
                && v.page.visible.len() == 1
                && v.page.entries[v.page.visible[0]].name == "tile.dat"
                && v.basket.len() == 1
                && v.basket.bytes() == 25 * MIB
        });
        if s33_entered {
            s.keys("backspace");
        }
        let s33_returned = s.read(|v| {
            let p = &v.page;
            p.path == s33_root
                && p.filter == s33_clean
                && p.totals.get(&s33_clean) == Some(&(67 * MIB))
                && p.visible.len() == 4
                && p.row_count() == 6
                && (0..p.entries.len())
                    .find_map(|id| p.result_group(id))
                    .is_some_and(|g| g.expanded && g.bytes == 55 * MIB)
                && v.basket.len() == 1
                && v.basket.bytes() == 25 * MIB
        });
        s.check(
            "ui.v2-s33-nodouble",
            "展开组按对象选择并进入/返回不双计",
            "空格只选中单个 25 MiB 成员（非 55 MiB 组头），进入其自身目录再返回 Clean 展开态与 67 MiB 合计、25 MiB 已选保持一致",
            s33_expanded && s33_selected && s33_entered && s33_returned,
        );
        // 搜索只统计命中对象（3 个 GPUCache=55 MiB），清空恢复四项/67 MiB
        // 与展开态；切换 Files 再回 Cleanup 保留筛选、选择与组展开。
        s.window.update(|window, cx| {
            s.view.update(cx, |v, cx| {
                v.page.query = "GPUCache".into();
                v.relist(cx);
            });
            let _ = window;
        });
        s.frame();
        let s33_search = s.read(|v| {
            let p = &v.page;
            p.query == "GPUCache"
                && p.visible.len() == 3
                && p.group_count() == 0
                && p.totals.get(&s33_clean) == Some(&(55 * MIB))
                && p.totals.get(&Filter::All) == Some(&(85 * MIB))
                && p.visible.iter().all(|&i| p.entries[i].name == "GPUCache")
                && v.basket.bytes() == 25 * MIB
        });
        s.window.update(|window, cx| {
            s.view.update(cx, |v, cx| {
                v.page.query.clear();
                v.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                v.relist(cx);
            });
        });
        s.frame();
        let s33_cleared = s.read(|v| {
            let p = &v.page;
            p.query.is_empty()
                && p.visible.len() == 4
                && p.totals.get(&s33_clean) == Some(&(67 * MIB))
                && p.row_count() == 6
                && (0..p.entries.len())
                    .find_map(|id| p.result_group(id))
                    .is_some_and(|g| g.expanded)
                && v.basket.bytes() == 25 * MIB
        });
        s.click(489., 28.);
        let s33_files = s.read(|v| {
            v.product_view == ProductView::Files
                && v.page.path == s33_root
                && v.page.filter == Filter::All
                && v.basket.bytes() == 25 * MIB
        });
        s.window
            .update(|_, cx| s.view.update(cx, |v, cx| v.open_cleanup_suggestions(cx)));
        s.frame();
        let s33_switched = s.read(|v| {
            let p = &v.page;
            v.product_view == ProductView::Cleanup
                && p.filter == s33_clean
                && p.visible.len() == 4
                && p.totals.get(&s33_clean) == Some(&(67 * MIB))
                && p.row_count() == 6
                && (0..p.entries.len())
                    .find_map(|id| p.result_group(id))
                    .is_some_and(|g| g.expanded)
                && v.basket.len() == 1
                && v.basket.bytes() == 25 * MIB
        });
        s.check(
            "ui.v2-s33-search-switch",
            "S33 搜索、清空与视图切换计数一致",
            "搜索 GPUCache 列出 3 项 55 MiB（全部仍 85 MiB），清空恢复 4 项 67 MiB 展开态；切 Files/回 Cleanup 保留筛选、已选 25 MiB 与展开组",
            s33_search && s33_cleared && s33_files && s33_switched,
        );
    }
    // Sample pages use the product's own preview-only path. Even opening
    // the preview panel cannot enqueue a filesystem preflight or deletion.
    let mut locked = entry("<示例>/guard".into(), 512, true);
    locked.advice = Advice::Protected;
    s.sample(vec![locked, entry("<示例>/demo.txt".into(), 256, false)]);
    s.keys("down space");
    s.check(
        "ui.protection",
        "保护项不能勾选",
        "对受保护文件夹按空格后勾选数仍为 0",
        s.read(|v| v.cursor_index() == Some(0) && v.basket.is_empty()),
    );
    s.keys("down space");
    s.check(
        "ui.select",
        "勾选普通项",
        "切换到下一项并按空格，仅选中 demo.txt",
        s.read(|v| v.basket.len() == 1 && v.basket.contains(Path::new("<示例>/demo.txt"))),
    );
    s.click(976., 793.);
    s.check(
        "ui.preview",
        "打开模拟清理预览",
        "只预览 1 个 256 B 的样本，未启动清理",
        s.read(|v| {
            v.basket.len() == 1
                && v.basket.bytes() == 256
                && v.panel_target
                && v.panel == Some(Panel::Preview)
                && v.cleanup.idle()
        }),
    );
    let was_preview = s.read(|v| v.panel_target && v.panel == Some(Panel::Preview));
    s.keys("escape");
    s.check(
        "ui.dismiss",
        "退出预览",
        "Esc 收起预览并保留勾选",
        was_preview && s.read(|v| !v.panel_target && v.basket.len() == 1 && v.cleanup.idle()),
    );
    if let Ok(dir) = std::env::var("DASHAOHUO_AUTOMATION_SHOTS") {
        capture_shots(&mut s, Path::new(&dir));
    }
    // F1 end-to-end through the real Browser guards: a kept child drops a
    // covering parent pick while leaving an unrelated pick, the old Ready
    // preview/confirmation is invalidated, and an execute attempt against a
    // freshly re-picked parent is rejected before any worker is spawned.
    s.window.update(|window, cx| {
        s.view.update(cx, |v, cx| {
            let root = PathBuf::from("<disk-A>");
            let parent = entry(root.join("GPUCache"), 300, true);
            let child = entry(root.join("GPUCache").join("GPUCache"), 100, true);
            let unrelated = entry(root.join("manual.tmp"), 7, false);
            let mut page = ready(
                &root,
                vec![parent.clone(), child.clone(), unrelated.clone()],
            );
            for row in [&parent, &child] {
                page.decided(
                    row.path.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "缓存".into(),
                        advice: Some(Advice::Clean),
                        reason: "测试依据".into(),
                        impact: "可重新生成".into(),
                        ..Default::default()
                    },
                );
            }
            page.finish_batch();
            v.basket.clear();
            v.tours.clear();
            v.cleanup = crate::cleanup::Cleanup::default();
            v.panel = None;
            v.panel_target = false;
            v.page = page;
            let _ = window;
            v.start_tour_for(&root, None, true, cx);
            let drive = v.tour_drive_root(&root);
            if let Some(t) = v.tours.get_mut(&drive)
                && let Some(key) = t
                    .groups
                    .iter()
                    .find(|g| g.items.iter().any(|e| e.path == child.path))
                    .map(|g| g.key.clone())
            {
                t.choose(&key, crate::proactive::Choice::Keep);
            }
            let keep_list = dashao_huo::keep::KeepList::default();
            v.basket.toggle(&parent, &keep_list);
            v.basket.toggle(&unrelated, &keep_list);
            let mut preview = crate::cleanup::Cleanup::default();
            preview.phase = crate::cleanup::Phase::Ready;
            preview.items = std::sync::Arc::new(v.basket.entries().to_vec());
            v.cleanup = preview;
            v.selection_changed(cx);
        });
    });
    s.frame();
    let after_keep = s.read(|v| {
        v.basket.len() == 1
            && v.basket.contains(Path::new("<disk-A>/manual.tmp"))
            && v.cleanup.idle()
            && v.cleanup.items.is_empty()
    });
    s.window.update(|_, cx| {
        s.view.update(cx, |v, cx| {
            let root = PathBuf::from("<disk-A>");
            let parent = entry(root.join("GPUCache"), 300, true);
            let unrelated = entry(root.join("manual.tmp"), 7, false);
            let keep_list = dashao_huo::keep::KeepList::default();
            v.basket.clear();
            v.basket.toggle(&parent, &keep_list);
            v.basket.toggle(&unrelated, &keep_list);
            let mut preview = crate::cleanup::Cleanup::default();
            preview.phase = crate::cleanup::Phase::Ready;
            preview.items = std::sync::Arc::new(v.basket.entries().to_vec());
            v.cleanup = preview;
            v.begin_cleanup(true, cx);
        });
    });
    s.frame();
    let after_execute_guard = s.read(|v| {
        v.basket.len() == 1
            && v.basket.contains(Path::new("<disk-A>/manual.tmp"))
            && v.cleanup.idle()
            && v.cleanup.items.is_empty()
            && !v.cleanup.executing()
    });
    s.check(
        "ui.v2-keep-guard",
        "保留子项后旧预览/最终确认失效且不误伤无关勾选",
        "旧 Ready 预览与最终确认失效（Idle/空 items），父目录勾选移除，无关 manual.tmp 保留；重新勾父目录后 execute 提交被守卫拒绝",
        after_keep && after_execute_guard,
    );
    // V3 standalone file candidate: a published single-file decision becomes
    // a real tier group (not directory evidence); Include/Keep only change
    // the tour/plan and preserve the explicit manual basket rule.
    let v3_root = PathBuf::from("<disk-A>");
    let v3_file = v3_root.join("Downloads").join("setup.msi");
    let v3_size = 10 * 1024 * 1024u64;
    s.window.update(|window, cx| {
        s.view.update(cx, |v, cx| {
            let parent = entry(v3_root.join("Downloads"), v3_size * 2, true);
            let file = entry(v3_file.clone(), v3_size, false);
            let mut p = Page::new(v3_root.clone());
            p.apply(Update::Listed(vec![parent.clone()]));
            p.apply(Update::Insights(vec![(
                file.clone(),
                dashao_huo::insight::Facts::default(),
            )]));
            p.apply(Update::Done);
            let keep = std::sync::Arc::new(dashao_huo::keep::KeepList::default());
            let decisions = std::collections::HashMap::from([
                (
                    parent.path.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "下载目录".into(),
                        kind: Some(Kind::Installers),
                        advice: Some(Advice::Suggested),
                        reason: "下载目录依据".into(),
                        impact: "需核对目录".into(),
                        ..Default::default()
                    },
                ),
                (
                    file.path.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "安装包单文件判定".into(),
                        kind: Some(Kind::Installers),
                        advice: Some(Advice::Suggested),
                        reason: "单文件依据".into(),
                        impact: "需核对安装包".into(),
                        ..Default::default()
                    },
                ),
            ]);
            p.apply_recognition_scoped(&decisions, keep.as_ref(), true);
            p.set_ai_pending(std::collections::HashSet::new());
            p.mark_ai_analyzed();
            v.page = p;
            v.keep = keep;
            v.keep_loaded = true;
            v.keep_busy = false;
            v.basket.clear();
            v.tours.clear();
            v.cleanup = crate::cleanup::Cleanup::default();
            v.start_tour_for(&v3_root, None, true, cx);
            let _ = window;
            cx.notify();
        });
    });
    s.frame();
    let v3_initial = s.read(|v| {
        let Some(t) = v.current_tour() else {
            return false;
        };
        t.groups.len() == 2
            && t.groups
                .iter()
                .all(|g| g.advice == Some(Advice::Suggested) && g.evidence_from.is_none())
            && t.groups
                .iter()
                .any(|g| g.items.iter().any(|e| !e.is_dir && e.path == v3_file))
            && t.plan_items().is_empty()
            && v.basket.is_empty()
    });
    s.window.update(|_, cx| {
        s.view.update(cx, |v, cx| {
            let drive = v.tour_drive_root(&v3_root);
            if let Some(t) = v.tours.get_mut(&drive) {
                let key = t
                    .groups
                    .iter()
                    .find(|g| g.items.iter().any(|e| e.path == v3_file))
                    .map(|g| g.key.clone());
                if let Some(key) = key {
                    t.choose(&key, crate::proactive::Choice::Include);
                }
            }
            cx.notify();
        });
    });
    s.frame();
    let v3_included = s.read(|v| {
        v.current_tour().is_some_and(|t| t.plan_bytes() == v3_size) && v.basket.is_empty()
    });
    s.window.update(|_, cx| {
        s.view.update(cx, |v, cx| {
            let drive = v.tour_drive_root(&v3_root);
            if let Some(t) = v.tours.get_mut(&drive) {
                let key = t
                    .groups
                    .iter()
                    .find(|g| g.items.iter().any(|e| e.path == v3_file))
                    .map(|g| g.key.clone());
                if let Some(key) = key {
                    t.choose(&key, crate::proactive::Choice::Keep);
                }
            }
            let parent = v
                .page
                .entries
                .iter()
                .find(|e| e.name == "Downloads")
                .cloned();
            if let Some(parent) = parent {
                let keep = v.keep.clone();
                v.basket.toggle(&parent, &keep);
            }
            v.selection_changed(cx);
            cx.notify();
        });
    });
    s.frame();
    let v3_kept = s.read(|v| {
        let Some(t) = v.current_tour() else {
            return false;
        };
        crate::cleanup::kept_paths(t) == vec![v3_file.clone()]
            && t.plan_items().is_empty()
            && v.basket.is_empty()
            && v.cleanup.idle()
            && v.cleanup.items.is_empty()
    });
    s.check(
        "ui.v3-file-guide",
        "单文件独立判定进入正常带看档位并受保留守卫约束",
        "单文件决策形成独立 Suggested 组（非目录证据），加入方案不改手工勾选，留在原处移除父目录旧勾选并清空方案/旧预览",
        v3_initial && v3_included && v3_kept,
    );
    // V4 Downloads window: real isolated 11 MiB ZIP + 17 MiB installer plus
    // a manually checked unrelated file on another page. The guide plan
    // preview must contain ONLY the explicitly added setup.msi (never the
    // manual pick, ZIP or parent folder); after exiting, the file-browser
    // manual preview contains ONLY the original manual pick. Stops at
    // Preview/Ready: no confirm/recycle action is clicked or called.
    let mut d4_passed = false;
    let mut d4_expected = String::from(
        "隔离临时目录建 patch.zip 11 MiB、setup.msi 17 MiB 和另一页手动勾选的 manual.tmp 5 MiB；真实带看中保留 ZIP、仅安装包加入方案；直接开带看预览只汇总 setup.msi 17 MiB（不含手勾文件、ZIP 或 Downloads 父目录），退出后切文件浏览手动预览只含原手勾 manual.tmp 5 MiB，两方互不合并，停在 Ready 不确认",
    );
    let mut d4_steps = String::new();
    match OwnedQaTemp::create() {
        Err(error) => d4_expected.push_str(&format!("；创建隔离目录失败：{error}")),
        Ok(temp) => {
            const MIB: u64 = 1024 * 1024;
            let archive_bytes = 11 * MIB;
            let installer_bytes = 17 * MIB;
            let manual_bytes = 5 * MIB;
            let downloads = temp.downloads();
            let archive = downloads.join("patch.zip");
            let installer = downloads.join("setup.msi");
            let other = temp.root().join("Other");
            let manual = other.join("manual.tmp");
            let created = write_sample_file(&archive, archive_bytes)
                .and_then(|_| write_sample_file(&installer, installer_bytes))
                .and_then(|_| fs::create_dir_all(&other).map_err(|error| error.to_string()))
                .and_then(|_| write_sample_file(&manual, manual_bytes));
            if let Err(error) = &created {
                d4_expected.push_str(&format!("；创建隔离样本失败：{error}"));
            }
            if created.is_ok() {
                let keep = std::sync::Arc::new(dashao_huo::keep::KeepList::default());
                let decisions = std::collections::HashMap::from([
                    (
                        archive.clone(),
                        dashao_huo::ai::Decision {
                            purpose: "压缩包单文件判定".to_owned(),
                            advice: Some(Advice::Suggested),
                            reason: "下载区域的压缩包，尚未核对是否仍需保留。".to_owned(),
                            impact: "保留原件，核对内容后再决定。".to_owned(),
                            ..Default::default()
                        },
                    ),
                    (
                        installer.clone(),
                        dashao_huo::ai::Decision {
                            purpose: "安装包单文件判定".to_owned(),
                            kind: Some(Kind::Installers),
                            advice: Some(Advice::Suggested),
                            reason: "下载区域的安装程序文件。".to_owned(),
                            impact: "核对是否仍需离线安装。".to_owned(),
                            ..Default::default()
                        },
                    ),
                ]);
                let mut page = Page::new(downloads.clone());
                page.apply(Update::Listed(vec![
                    file_entry(archive.clone()),
                    file_entry(installer.clone()),
                ]));
                page.apply(Update::Done);
                page.apply_recognition_scoped(&decisions, keep.as_ref(), true);
                page.set_ai_pending(std::collections::HashSet::new());
                page.mark_ai_analyzed();
                let manual_row = file_entry(manual.clone());
                s.window.update(|_, cx| {
                    s.view.update(cx, |v, cx| {
                        v.page = page;
                        v.keep = keep;
                        v.keep_loaded = true;
                        v.keep_busy = false;
                        v.basket.clear();
                        v.tours.clear();
                        v.cleanup = crate::cleanup::Cleanup::default();
                        v.panel = None;
                        v.panel_target = false;
                        v.cursor = None;
                        v.product_view = ProductView::Overview;
                        // Pre-check an unrelated file on another page before
                        // entering the guide: it must stay manual-only.
                        v.basket.toggle(&manual_row, v.keep.as_ref());
                        v.start_tour_for(&downloads, None, true, cx);
                        cx.notify();
                    });
                });
                s.frame();
                let keys = s.read(|v| {
                    let tour = v.current_tour()?;
                    let key_for = |path: &Path| {
                        tour.groups
                            .iter()
                            .find(|g| g.items.iter().any(|e| e.path == path))
                            .map(|g| g.key.clone())
                    };
                    Some((key_for(&archive)?, key_for(&installer)?))
                });
                let (zip_key, msi_key) = match keys {
                    Some((zip_key, msi_key)) => (zip_key, msi_key),
                    None => (String::new(), String::new()),
                };
                let initial = s.read(|v| {
                    let Some(tour) = v.current_tour() else {
                        return false;
                    };
                    tour.groups.len() == 2
                        && tour.groups.iter().all(|g| {
                            g.advice == Some(Advice::Suggested)
                                && g.evidence_from.is_none()
                                && g.items.len() == 1
                                && !g.items[0].is_dir
                        })
                        && tour.groups.iter().any(|g| g.key == zip_key)
                        && tour.groups.iter().any(|g| g.key == msi_key)
                        && !zip_key.is_empty()
                        && !msi_key.is_empty()
                        && tour.choice(&zip_key).is_none()
                        && tour.choice(&msi_key).is_none()
                        && tour.plan_items().is_empty()
                        && tour.plan_bytes() == 0
                        && v.basket.len() == 1
                        && v.basket.bytes() == manual_bytes
                        && v.basket.contains(&manual)
                        && !v.basket.contains(&archive)
                        && !v.basket.contains(&installer)
                        && v.flow_selection_len() == 0
                        && v.cleanup.idle()
                        && v.cleanup.items.is_empty()
                });
                optional_shot(&mut s, "downloads-window-initial.png");
                // Keep the ZIP through the published tour choice.
                s.window.update(|_, cx| {
                    s.view.update(cx, |v, cx| {
                        let drive = v.tour_drive_root(&downloads);
                        if let Some(tour) = v.tours.get_mut(&drive) {
                            tour.choose(&zip_key, crate::proactive::Choice::Keep);
                        }
                        v.selection_changed(cx);
                        cx.notify();
                    });
                });
                s.frame();
                let after_keep = s.read(|v| {
                    let Some(tour) = v.current_tour() else {
                        return false;
                    };
                    tour.choice(&zip_key) == Some(crate::proactive::Choice::Keep)
                        && tour.choice(&msi_key).is_none()
                        && crate::cleanup::kept_paths(tour) == vec![archive.clone()]
                        && tour.plan_items().is_empty()
                        && tour.plan_bytes() == 0
                        && v.basket.len() == 1
                        && v.basket.bytes() == manual_bytes
                        && v.basket.contains(&manual)
                        && v.flow_selection_len() == 0
                        && v.cleanup.idle()
                        && v.cleanup.items.is_empty()
                });
                // Include only the installer in the explicit plan; the
                // unrelated manual pick stays in the manual basket and is
                // never merged into the guide plan.
                s.window.update(|_, cx| {
                    s.view.update(cx, |v, cx| {
                        let drive = v.tour_drive_root(&downloads);
                        if let Some(tour) = v.tours.get_mut(&drive) {
                            tour.choose(&msi_key, crate::proactive::Choice::Include);
                        }
                        v.flow_sync_plan(cx);
                        cx.notify();
                    });
                });
                s.frame();
                let after_include = s.read(|v| {
                    let Some(tour) = v.current_tour() else {
                        return false;
                    };
                    let plan: Vec<PathBuf> = tour
                        .plan_items()
                        .into_iter()
                        .map(|(_, entry)| entry.path.clone())
                        .collect();
                    let manual_items: Vec<PathBuf> = v
                        .flow_selection_basket_for(crate::flow::SelectionSource::Manual)
                        .entries()
                        .iter()
                        .map(|entry| entry.path.clone())
                        .collect();
                    let plan_items: Vec<PathBuf> = v
                        .flow_selection_basket_for(crate::flow::SelectionSource::Plan)
                        .entries()
                        .iter()
                        .map(|entry| entry.path.clone())
                        .collect();
                    tour.choice(&zip_key) == Some(crate::proactive::Choice::Keep)
                        && tour.choice(&msi_key) == Some(crate::proactive::Choice::Include)
                        && plan == vec![installer.clone()]
                        && tour.plan_bytes() == installer_bytes
                        && crate::cleanup::kept_paths(tour) == vec![archive.clone()]
                        && v.basket.len() == 1
                        && v.basket.bytes() == manual_bytes
                        && v.basket.contains(&manual)
                        && !v.basket.contains(&installer)
                        && manual_items == vec![manual.clone()]
                        && plan_items == vec![installer.clone()]
                        && v.flow_selection_len() == 1
                        && v.flow_selection_bytes() == installer_bytes
                        && v.flow_selection_entries()
                            .iter()
                            .map(|entry| entry.path.clone())
                            .collect::<Vec<_>>()
                            == vec![installer.clone()]
                        && v.cleanup.idle()
                        && v.cleanup.items.is_empty()
                });
                optional_shot(&mut s, "downloads-window-installer-included.png");
                let config_env = QaConfigEnv::set(&temp.config());
                // Open the guide-plan preview through the production entry
                // bound to the explicit-plan source.
                s.window.update(|_, cx| {
                    s.view.update(cx, |v, cx| {
                        v.open_selection_preview(crate::flow::SelectionSource::Plan, cx)
                    });
                });
                s.frame();
                let opened_preview = s.read(|v| {
                    v.preview_source == crate::flow::SelectionSource::Plan
                        && v.basket.len() == 1
                        && v.basket.bytes() == manual_bytes
                        && v.basket.contains(&manual)
                        && v.flow_selection_len() == 1
                        && v.panel_target
                        && v.panel == Some(Panel::Preview)
                        && v.cleanup.items.len() == 1
                        && v.cleanup
                            .items
                            .first()
                            .is_some_and(|entry| entry.path == installer)
                        && v.cleanup.selected_bytes() == installer_bytes
                        && v.cleanup.items.iter().all(|entry| {
                            !entry.is_dir
                                && entry.path != archive
                                && entry.path != downloads
                                && entry.path != manual
                        })
                        && !v.cleanup.executing()
                });
                let mut preview = false;
                if opened_preview {
                    // Wait for the real background preflight over the isolated files.
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        if s.read(|v| v.cleanup.ready()) || Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                        s.window
                            .cx
                            .executor()
                            .advance_clock(Duration::from_millis(80));
                        s.window.run_until_parked();
                    }
                    s.frame();
                    preview = s.read(|v| {
                        let items: Vec<PathBuf> = v
                            .cleanup
                            .items
                            .iter()
                            .map(|entry| entry.path.clone())
                            .collect();
                        items == vec![installer.clone()]
                            && v.preview_source == crate::flow::SelectionSource::Plan
                            && v.cleanup.items.len() == 1
                            && v.cleanup.items.first().is_some_and(|entry| !entry.is_dir)
                            && v.cleanup.phase == crate::cleanup::Phase::Ready
                            && !v.cleanup.executing()
                            && v.cleanup.ready()
                            && v.cleanup.executable() == 1
                            && v.cleanup.selected_bytes() == installer_bytes
                            && v.cleanup.checked_bytes() == installer_bytes
                            && v.cleanup.notes.len() == 1
                            && matches!(
                                v.cleanup.notes.first(),
                                Some(crate::cleanup::Note::Checked(_))
                            )
                            && v.basket.len() == 1
                            && v.basket.bytes() == manual_bytes
                            && v.basket.contains(&manual)
                            && v.flow_selection_len() == 1
                            && v.flow_selection_bytes() == installer_bytes
                            && !v.basket.contains(&archive)
                            && !v.basket.contains(&installer)
                            && !v.basket.contains(&downloads)
                            && v.cleanup.items.iter().all(|entry| {
                                entry.path != archive
                                    && entry.path != downloads
                                    && entry.path != manual
                            })
                            && v.panel_target
                            && v.panel == Some(Panel::Preview)
                    });
                }
                optional_shot(&mut s, "downloads-window-preview.png");
                // Exit the plan preview through the same panel-close handler
                // Escape uses, then open the manual preview from the
                // file-browsing view: it must contain only the original
                // manual pick, never the guide plan item.
                s.window
                    .update(|_, cx| s.view.update(cx, |v, cx| v.show(None, cx)));
                s.window
                    .cx
                    .executor()
                    .advance_clock(Duration::from_millis(400));
                s.frame();
                let exited_plan = s.read(|v| {
                    let Some(tour) = v.current_tour() else {
                        return false;
                    };
                    !v.panel_target
                        && v.panel.is_none()
                        && v.cleanup.idle()
                        && v.cleanup.items.is_empty()
                        && v.basket.len() == 1
                        && v.basket.bytes() == manual_bytes
                        && v.basket.contains(&manual)
                        && !v.basket.contains(&installer)
                        && tour.choice(&msi_key) == Some(crate::proactive::Choice::Include)
                        && tour.plan_items().len() == 1
                        && tour.plan_bytes() == installer_bytes
                });
                s.window.update(|_, cx| {
                    s.view.update(cx, |v, cx| {
                        v.set_product_view(ProductView::Files, cx);
                        v.show(Some(Panel::Preview), cx);
                    });
                });
                s.frame();
                let opened_manual = s.read(|v| {
                    v.preview_source == crate::flow::SelectionSource::Manual
                        && v.panel_target
                        && v.panel == Some(Panel::Preview)
                        && v.cleanup.items.len() == 1
                        && v.cleanup
                            .items
                            .first()
                            .is_some_and(|entry| entry.path == manual)
                        && v.cleanup.selected_bytes() == manual_bytes
                        && v.cleanup.items.iter().all(|entry| {
                            !entry.is_dir && entry.path != installer && entry.path != archive
                        })
                        && v.basket.len() == 1
                        && v.basket.contains(&manual)
                        && !v.cleanup.executing()
                });
                let mut manual_preview = false;
                if opened_manual {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        if s.read(|v| v.cleanup.ready()) || Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                        s.window
                            .cx
                            .executor()
                            .advance_clock(Duration::from_millis(80));
                        s.window.run_until_parked();
                    }
                    s.frame();
                    manual_preview = s.read(|v| {
                        let items: Vec<PathBuf> = v
                            .cleanup
                            .items
                            .iter()
                            .map(|entry| entry.path.clone())
                            .collect();
                        let Some(tour) = v.current_tour() else {
                            return false;
                        };
                        items == vec![manual.clone()]
                            && v.preview_source == crate::flow::SelectionSource::Manual
                            && v.cleanup.phase == crate::cleanup::Phase::Ready
                            && !v.cleanup.executing()
                            && v.cleanup.ready()
                            && v.cleanup.executable() == 1
                            && v.cleanup.selected_bytes() == manual_bytes
                            && v.cleanup.checked_bytes() == manual_bytes
                            && v.cleanup.notes.len() == 1
                            && matches!(
                                v.cleanup.notes.first(),
                                Some(crate::cleanup::Note::Checked(_))
                            )
                            && v.basket.len() == 1
                            && v.basket.contains(&manual)
                            && !v.basket.contains(&installer)
                            && tour.plan_items().len() == 1
                            && tour.plan_bytes() == installer_bytes
                            && v.panel_target
                            && v.panel == Some(Panel::Preview)
                    });
                }
                optional_shot(&mut s, "downloads-window-manual-preview.png");
                drop(config_env);
                d4_passed = initial
                    && after_keep
                    && after_include
                    && opened_preview
                    && preview
                    && exited_plan
                    && opened_manual
                    && manual_preview;
                if !d4_passed {
                    d4_steps = format!(
                        "；分步: initial={initial} after_keep={after_keep} after_include={after_include} opened_preview={opened_preview} preview={preview} exited_plan={exited_plan} opened_manual={opened_manual} manual_preview={manual_preview}"
                    );
                }
            }
        }
    }
    if !d4_steps.is_empty() {
        d4_expected.push_str(&d4_steps);
    }
    s.check(
        "ui.v4-downloads-window",
        "Downloads 双独立文件带看、保留 ZIP、仅加入 setup.msi 后直接生产预览",
        &d4_expected,
        d4_passed,
    );
    let mut metrics = json!({"gpui_switch_count":switches,"gpui_switch_total_ms":elapsed});
    #[cfg(windows)]
    if let (Some(before), Some(after)) = (before, after) {
        metrics["gpui_switch_working_set_before_bytes"] = json!(before);
        metrics["gpui_switch_working_set_after_bytes"] = json!(after);
    }
    if durations.len() == 100 {
        durations.sort_unstable_by(f64::total_cmp);
        metrics["gpui_switch_p95_ms"] = json!(durations[94]);
    }
    let mut checks = s.checks;
    checks.extend(growth_checks);
    json!({"checks":checks,"metrics":metrics})
}

/// Standalone development-window fixture. Never enabled in the shipping binary.
pub(super) fn visual_fixture(browser: &mut Browser, cx: &mut gpui_kit::Context<Browser>) -> bool {
    let Some(dir) = std::env::var_os("DASHAOHUO_VISUAL_SAMPLE").map(PathBuf::from) else {
        return false;
    };
    if !dir.is_absolute()
        || dir.file_name() != Some(std::ffi::OsStr::new("visual-samples"))
        || !dir.join(".qa-fixture").is_file()
    {
        return false;
    }
    // Opt-in manual-preview QA fixture: one real isolated manual pick in
    // Files view opened through the ordinary source-bound preview entry.
    if std::env::var_os("DASHAOHUO_VISUAL_MANUAL_PREVIEW").is_some() {
        let other = dir.join("Other");
        let manual = other.join("manual.tmp");
        if fs::metadata(&manual).is_ok_and(|meta| meta.is_file() && meta.len() == 5 * 1024 * 1024) {
            let keep = std::sync::Arc::new(dashao_huo::keep::KeepList::default());
            let mut page = Page::new(other.clone());
            let row = file_entry(manual);
            page.apply(Update::Listed(vec![row.clone()]));
            page.apply(Update::Done);
            browser.page = page;
            browser.keep = keep;
            browser.keep_loaded = true;
            browser.keep_busy = false;
            browser.basket.clear();
            browser.tours.clear();
            browser.cleanup = crate::cleanup::Cleanup::default();
            browser.panel = None;
            browser.panel_target = false;
            browser.product_view = ProductView::Files;
            browser.basket.toggle(&row, browser.keep.as_ref());
            browser.open_selection_preview(crate::flow::SelectionSource::Manual, cx);
            return true;
        }
    }
    // Opt-in layered QA fixture (never compiled into the shipping binary):
    // real folder with real child files so the Atlas map can show the lifted
    // target and its real-composition layers. Sizes come from the isolated
    // fixture files; nothing is hard-coded into the production app.
    if std::env::var_os("DASHAOHUO_VISUAL_LAYERS").is_some() {
        let downloads = dir.join("Downloads");
        let gpu = dir.join("GPUCache");
        let photos = dir.join("旅行照片素材包");
        let archive = downloads.join("patch.zip");
        let installer = downloads.join("setup.msi");
        let readme = downloads.join("readme.txt");
        let exact = |path: &Path, bytes: u64| {
            fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == bytes)
        };
        if exact(&archive, 11 * 1024 * 1024)
            && exact(&installer, 17 * 1024 * 1024)
            && fs::metadata(&readme).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            let keep = std::sync::Arc::new(dashao_huo::keep::KeepList::default());
            let decisions = std::collections::HashMap::from([
                (
                    downloads.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "下载与安装包".to_owned(),
                        kind: Some(Kind::Installers),
                        advice: Some(Advice::Clean),
                        reason: "下载目录只包含未安装的安装包、压缩包与说明文件。".to_owned(),
                        impact: "删除后需要重新下载离线安装包。".to_owned(),
                        ..Default::default()
                    },
                ),
                (
                    gpu.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "图形缓存".to_owned(),
                        kind: Some(Kind::Cache),
                        advice: Some(Advice::Suggested),
                        reason: "浏览器图形缓存可重新生成。".to_owned(),
                        impact: "首次打开网页可能稍慢。".to_owned(),
                        ..Default::default()
                    },
                ),
                (
                    photos.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "旅行照片".to_owned(),
                        kind: Some(Kind::Media),
                        advice: Some(Advice::Review),
                        reason: "照片素材可能包含唯一原件。".to_owned(),
                        impact: "请保留原件并核对备份。".to_owned(),
                        ..Default::default()
                    },
                ),
            ]);
            let mut page = Page::new(dir.clone());
            let mut rows = vec![
                entry(downloads.clone(), isolated_size(&downloads), true),
                entry(gpu.clone(), isolated_size(&gpu), true),
                entry(photos.clone(), isolated_size(&photos), true),
                file_entry(archive.clone()),
                file_entry(installer.clone()),
                file_entry(readme.clone()),
            ];
            if let Some(child) = fs::read_dir(&gpu)
                .ok()
                .and_then(|mut read| read.next())
                .and_then(Result::ok)
            {
                rows.push(file_entry(child.path()));
            }
            page.apply(Update::Listed(rows));
            page.apply(Update::Done);
            for row in &mut page.entries {
                row.kind = match row.name.as_str() {
                    "patch.zip" | "setup.msi" => Kind::Installers,
                    "readme.txt" => Kind::Docs,
                    "GPUCache" => Kind::Cache,
                    "旅行照片素材包" => Kind::Media,
                    _ => row.kind,
                };
            }
            page.apply_recognition_scoped(&decisions, keep.as_ref(), true);
            page.set_ai_pending(std::collections::HashSet::new());
            page.mark_ai_analyzed();
            browser.page = page;
            browser.keep = keep;
            browser.keep_loaded = true;
            browser.keep_busy = false;
            browser.basket.clear();
            browser.tours.clear();
            browser.cleanup = crate::cleanup::Cleanup::default();
            browser.panel = None;
            browser.panel_target = false;
            browser.start_tour_for(&dir, None, true, cx);
            return true;
        }
    }
    // Opt-in isolated Downloads window (QA/gpui_qa only): page root is
    // Downloads with patch.zip 11 MiB and setup.msi 17 MiB, each with its own
    // simulated published decision (different purpose) and real guide groups.
    if std::env::var_os("DASHAOHUO_VISUAL_DOWNLOADS").is_some() {
        const MIB: u64 = 1024 * 1024;
        let downloads = dir.join("Downloads");
        let archive = downloads.join("patch.zip");
        let installer = downloads.join("setup.msi");
        let exact = |path: &Path, bytes: u64| {
            fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == bytes)
        };
        if exact(&archive, 11 * MIB) && exact(&installer, 17 * MIB) {
            let keep = std::sync::Arc::new(dashao_huo::keep::KeepList::default());
            let decisions = std::collections::HashMap::from([
                (
                    archive.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "压缩包单文件判定".to_owned(),
                        advice: Some(Advice::Suggested),
                        reason: "下载区域的压缩包，尚未核对是否仍需保留。".to_owned(),
                        impact: "保留原件，核对内容后再决定。".to_owned(),
                        ..Default::default()
                    },
                ),
                (
                    installer.clone(),
                    dashao_huo::ai::Decision {
                        purpose: "安装包单文件判定".to_owned(),
                        kind: Some(Kind::Installers),
                        advice: Some(Advice::Suggested),
                        reason: "下载区域的安装程序文件。".to_owned(),
                        impact: "核对是否仍需离线安装。".to_owned(),
                        ..Default::default()
                    },
                ),
            ]);
            let mut page = Page::new(downloads.clone());
            page.apply(Update::Listed(vec![
                file_entry(archive.clone()),
                file_entry(installer.clone()),
            ]));
            page.apply(Update::Done);
            page.apply_recognition_scoped(&decisions, keep.as_ref(), true);
            page.set_ai_pending(std::collections::HashSet::new());
            page.mark_ai_analyzed();
            browser.page = page;
            browser.keep = keep;
            browser.keep_loaded = true;
            browser.keep_busy = false;
            browser.basket.clear();
            browser.tours.clear();
            browser.cleanup = crate::cleanup::Cleanup::default();
            browser.panel = None;
            browser.panel_target = false;
            browser.start_tour_for(&downloads, None, true, cx);
            return true;
        }
    }
    fn isolated_size(path: &Path) -> u64 {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return 0;
        };
        if meta.file_type().is_symlink() {
            return 0;
        }
        if meta.is_file() {
            return meta.len();
        }
        if !meta.is_dir() {
            return 0;
        }
        let Ok(read) = fs::read_dir(path) else {
            return 0;
        };
        read.filter_map(Result::ok).fold(0u64, |sum, item| {
            sum.saturating_add(isolated_size(&item.path()))
        })
    }
    let mut decisions = std::collections::HashMap::new();
    let mut entries = vec![];
    for (name, advice, purpose, reason, impact) in [
        (
            "GPUCache",
            Advice::Clean,
            "浏览器图形缓存",
            "浏览器会在下次启动时重新生成这些缓存。",
            "首次打开网页时可能稍慢。",
        ),
        (
            "Downloads",
            Advice::Suggested,
            "下载的安装包",
            "这里有几份安装包。如果不需要离线重装，可以先核对再加入方案。",
            "回收后需要重新下载安装包。",
        ),
        (
            "旅行照片素材包",
            Advice::Review,
            "旅行照片",
            "发现了同名压缩包。仅凭文件名无法判断是否已经完整解压。",
            "保留原件，核对两边的内容后再决定。",
        ),
    ] {
        let p = dir.join(name);
        entries.push(entry(p.clone(), isolated_size(&p), true));
        decisions.insert(
            p,
            dashao_huo::ai::Decision {
                purpose: purpose.to_owned(),
                reason: reason.to_owned(),
                impact: impact.to_owned(),
                advice: Some(advice),
                ..Default::default()
            },
        );
    }
    for name in ["项目计划.pdf", "素材备份.zip", "录屏.mp4"] {
        let p = dir.join(name);
        entries.push(entry(p.clone(), isolated_size(&p), false));
    }
    // Opt-in single-file fixture for screenshots: a real sample installer
    // inside Downloads with its own published decision (never in release).
    if std::env::var_os("DASHAOHUO_VISUAL_FILE").is_some() {
        let p = dir.join("Downloads").join("SetupPack.zip");
        entries.push(entry(p.clone(), isolated_size(&p), false));
        decisions.insert(
            p,
            dashao_huo::ai::Decision {
                purpose: "安装包单文件判定".to_owned(),
                kind: Some(Kind::Installers),
                reason: "下载区域的安装程序文件。".to_owned(),
                impact: "核对是否仍需离线安装。".to_owned(),
                advice: Some(Advice::Suggested),
                ..Default::default()
            },
        );
    }
    browser.page = ready(&dir, entries);
    browser.keep_loaded = true;
    browser.page.apply_recognition(&decisions, &browser.keep);
    browser.start_tour_for(&dir, None, true, cx);
    true
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn native_interactions() {
        let report = super::run();
        let failed: Vec<_> = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["passed"] != true)
            .collect();
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
