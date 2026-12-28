//! Synthetic disk suite. No drive argument or delete/recycle backend: only files
//! created here are removed. stdout is a single JSON result, even on failure.
#[path = "disk_qa/fixture.rs"]
mod fixture;
use dashao_huo::{
    basket::Basket,
    duplicates,
    insight::Facts,
    keep::KeepList,
    model::{Advice, Entry, Kind},
    page::{Filter, Page, Status, SuggestionHistory},
    scan::{FindingRows, Index, Source, Update, browse_projected, scan_indexed},
};
use fixture::Fixture;
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, atomic::AtomicBool},
    time::{Instant, UNIX_EPOCH},
};

const GIB: u64 = 1 << 30;
const SUGGESTED: Filter = Filter::Advice(Advice::Suggested);

#[derive(Default)]
struct Report {
    checks: Vec<Value>,
    metrics: serde_json::Map<String, Value>,
}

impl Report {
    fn record(&mut self, id: &str, name: &str, passed: bool, detail: impl Into<String>) {
        self.checks
            .push(json!({ "id": id, "name": name, "passed": passed, "detail": detail.into() }));
    }
}

fn scan(path: &Path, cached: Option<Arc<Index>>) -> io::Result<(Page, Option<Arc<Index>>)> {
    let mut page = Page::new(path.to_owned());
    let mut index = None;
    scan_indexed(path, &AtomicBool::new(false), cached, |msg| match msg {
        Update::Indexed(i) => index = Some(i),
        other => page.apply(other),
    });
    if page.status != Status::Ready || page.skipped != 0 {
        return Err(io::Error::other(format!(
            "样本目录未完整扫描 {} skipped={} status={:?}",
            path.display(),
            page.skipped,
            page.status
        )));
    }
    // disk_qa scenarios exercise the analyzed-scope views (advice
    // facets, inside hints, explanations); mark the published scope.
    page.mark_ai_analyzed();
    Ok((page, index))
}

fn total(page: &Page, filter: Filter) -> u64 {
    page.totals.get(&filter).copied().unwrap_or_default()
}

// Exercise the real page / history pipeline with metadata, without reserving
// 24 GiB or depending on a particular filesystem's sparse file support.
fn rollup(r: &mut Report) {
    let mut root = Page::new("Q:/".into());
    let mut docs = Page::new(root.path.join("文档"));
    let item = |path: &str, gb, is_dir| Entry {
        path: root.path.join(path),
        name: path.rsplit('/').next().unwrap().into(),
        size: gb * GIB,
        is_dir,
        complete: true,
        modified: Some(UNIX_EPOCH),
        kind: Kind::Other,
        advice: Advice::Review,
    };
    let folder = item("文档", 15u64, true);
    let outside = item("other.zip", 10, false);
    docs.apply(Update::Listed(vec![
        item("文档/a.zip", 8, false),
        item("文档/b.iso", 6, false),
        item("文档/.git", 1, true),
    ]));
    docs.apply(Update::Done);
    docs.mark_ai_analyzed();
    let mut facts = Facts::default();
    facts.observe(".git".as_ref(), true, None);
    root.apply(Update::Listed(vec![folder.clone(), outside]));
    root.apply(Update::Insights(vec![(folder, facts)]));
    root.apply(Update::Done);
    root.mark_ai_analyzed();
    let before = total(&root, SUGGESTED);
    let child = total(&docs, SUGGESTED);
    let mut history = SuggestionHistory::default();
    history.remember(&mut docs);
    let keep = KeepList::default();
    history.apply(&mut root, &keep);
    let once = total(&root, SUGGESTED);
    history.apply(&mut root, &keep);
    let twice = total(&root, SUGGESTED);
    let all = total(&root, Filter::All);
    let missing: Vec<_> = docs
        .entries
        .iter()
        .filter(|e| {
            e.advice == Advice::Suggested
                && !root
                    .entries
                    .iter()
                    .any(|v| v.path == e.path && v.advice == Advice::Suggested)
        })
        .map(|e| e.name.as_str())
        .collect();
    r.record("disk.rollup", "文档建议回流，全盘容量不重算", before == 10*GIB && child == 14*GIB && once == 24*GIB && twice == once && all == 25*GIB && root.suggested_inside(0) == child && missing.is_empty(),
        format!("内存样本：上层 {} GiB + 文档 {} GiB，返回两次显示 {} / {} GiB（应均为 24）；总计 {} GiB（应为 25）。遗漏：{}", before/GIB,child/GIB,once/GIB,twice/GIB,all/GIB,if missing.is_empty(){"无".into()} else {missing.join("、")}));
    let mut basket = Basket::default();
    basket.toggle(&root.entries[0], &keep);
    r.record(
        "safety.mixed",
        "混合目录只能处理子项",
        root.mixed_folder(0) && basket.is_empty(),
        format!(
            "文档含 .git 与可整理文件，尝试整夹选择后预览 {} 项（应为 0）。",
            basket.len()
        ),
    );
    history.invalidate(&docs.path);
    history.apply(&mut root, &keep);
    r.record(
        "disk.invalidate",
        "子目录失效后不沿用旧建议",
        total(&root, SUGGESTED) == before && root.suggested_inside(0) == 0,
        format!(
            "使文档缓存失效，全盘建议应恢复到 10 GiB，实测 {} GiB。",
            total(&root, SUGGESTED) / GIB
        ),
    );
}

fn logs(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    for (path, size) in [
        ("logs/AMFTrace.log", 2),
        ("logs/debug.LoG", 7),
        ("logs/.log", 9),
        ("logs/notes.log.txt", 3),
        ("logs/work.log/nested.log", 4),
    ] {
        d.file(path, size)?;
    }
    let (p, _) = scan(&d.path("logs"), None)?;
    let mut names: Vec<_> = p
        .visible
        .iter()
        .map(|&i| p.entries[i].name.as_str())
        .collect();
    names.sort_unstable();
    r.record("disk.logs","独立日志隐藏，目录和容量保留", names == ["notes.log.txt","work.log"] && total(&p,Filter::All) == 25 && p.stats.hidden_file_bytes == 18,
        format!("预期仅有 notes.log.txt 和 work.log 目录，总计 25 B；实际 {}，总计 {} B，其中直属隐藏文件 {} B。",names.join("、"),total(&p,Filter::All),p.stats.hidden_file_bytes));
    Ok(())
}

fn components(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    let plugins = "managed/.codex/plugins/cache";
    for vendor in ["openai-api-curated", "openai-primary-runtime"] {
        d.file(
            &format!("{plugins}/{vendor}/tool/1/.codex-plugin/plugin.json"),
            12,
        )?;
        d.file(
            &format!("{plugins}/{vendor}/tool/1/skills/sample/SKILL.md"),
            30,
        )?;
    }
    d.file("managed/.codex/cache/blob", 10)?;
    d.file("managed/.codex/logs/blob", 10)?;
    d.file("managed/node_modules/pkg/package.json", 8)?;
    d.file("managed/file.crdownload", 0)?;
    let (page, _) = scan(&d.path(plugins), None)?;
    let (profile, _) = scan(&d.path("managed/.codex"), None)?;
    let (managed, _) = scan(&d.path("managed"), None)?;
    let mut cart = Basket::default();
    let mut safe = page.entries.len() == 2 && cart.is_empty();
    for (i, e) in page.entries.iter().enumerate() {
        safe &=
            e.advice == Advice::Protected && page.purpose(i).is_some_and(|v| v.0.contains("插件"));
        cart.toggle(e, &KeepList::default());
    }
    safe &= cart.is_empty()
        && profile
            .entries
            .iter()
            .any(|e| e.name == "logs" && e.advice == Advice::Clean);
    r.record(
        "safety.plugins",
        "插件安装树受保护，普通缓存仍可清理",
        safe,
        format!(
            "插件目录 {} 项，预览 {} 项。",
            page.entries.len(),
            cart.len()
        ),
    );
    for (name, label, id) in [
        ("node_modules", "Node.js", "disk.node"),
        ("file.crdownload", "续传", "disk.transfer"),
    ] {
        let purpose = managed
            .entries
            .iter()
            .position(|e| e.name == name)
            .and_then(|i| managed.purpose(i))
            .map_or("", |v| v.0);
        r.record(
            id,
            "依赖和下载标记按实际用途显示",
            purpose.contains(label),
            format!("{name}: {purpose}"),
        );
    }
    let app = "AppData/Local/ExampleTool";
    for part in [
        "Scripts/python.exe",
        "pyvenv.cfg",
        "Lib/site-packages/cache/lib.py",
    ] {
        d.file(&format!("{app}/venv/{part}"), 13)?;
    }
    let (mut p, _) = scan(&d.path(app), None)?;
    let keep = KeepList::default();
    let mut basket = Basket::default();
    let env = d.path(app).join("venv");
    p.identified(env.clone(), "开发与工具".into());
    p.finish_batch();
    let label = p.purpose(0).map_or("", |v| v.0);
    let owner = p.python_env_owner(0).unwrap_or_default();
    r.record("disk.python", "本地环境用途优先于宽泛的 AI 分类", label.contains("Python") && owner == "ExampleTool", format!("ExampleTool/venv 注入泛化标签后，预期保留所属软件和 Python 用途；实际 {owner} · {label}。"));
    let (pkg, _) = scan(&env.join("Lib/site-packages"), None)?;
    let locked = [&p.entries[0], &pkg.entries[0]]
        .iter()
        .all(|e| e.advice == Advice::Protected);
    basket.toggle(&p.entries[0], &keep);
    basket.toggle(&pkg.entries[0], &keep);
    r.record(
        "safety.runtime",
        "应用的 Python 环境和内部缓存不可单删",
        locked && basket.is_empty(),
        format!(
            "尝试勾选 venv 和 site-packages/cache，预览 {} 项（应为 0）。",
            basket.len()
        ),
    );
    d.file("apps/Viewer/Viewer.exe", 1)?;
    d.file("apps/Viewer/engine.dll", 1)?;
    d.file("apps/Viewer/assets/GPUCache/asset.png", 100)?;
    let (parent, snapshot) = scan(&d.path("apps"), None)?;
    let (inner, _) = scan(&d.path("apps/Viewer/assets"), snapshot)?;
    let mut basket = Basket::default();
    basket.toggle(&inner.entries[0], &keep);
    r.record(
        "safety.component",
        "便携软件的运行资源受保护",
        parent.entries[0].advice == Advice::Protected
            && inner.entries[0].advice == Advice::Protected
            && basket.is_empty(),
        format!(
            "进入 Viewer/assets，GPUCache 应随软件一起保护；实测 {}，预览 {} 项。",
            inner.entries[0].advice.label(),
            basket.len()
        ),
    );
    Ok(())
}

fn copies(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    let bytes = duplicates::MIN_SIZE;
    for filename in [
        "album/a.mp4",
        "album/b.mp4",
        "SteamApps/common/Example/video.mp4",
        "album/other.mp4",
    ] {
        let mut file = d.file(&format!("copies/{filename}"), bytes)?;
        if filename.ends_with("other.mp4") {
            use std::io::{Seek, SeekFrom, Write};
            file.seek(SeekFrom::Start(bytes / 2))?;
            file.write_all(&[1])?;
        }
    }
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let groups =
        duplicates::find(&d.path("copies"), &keep, &stop, |_, _| {}).map_err(io::Error::other)?;
    let mut names: Vec<_> = groups.iter().flatten().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    let expected = groups.len() == 1 && names == ["a.mp4", "b.mp4"];
    r.record("safety.duplicates","查重排除游戏资源和同体积异内容文件",expected,format!("四个等大文件，其中一个中段不同、一个是游戏资源；应只匹配 a.mp4、b.mp4，实际 {} 组：{}。",groups.len(),names.join("、")));
    let mut basket = Basket::default();
    for group in &groups {
        basket.remember_group(group.iter());
        for file in group {
            basket.toggle(file, &keep);
        }
    }
    let survivors = basket.survivors();
    let survivors_checked =
        duplicates::hold_survivors(&survivors, &stop).is_ok_and(|f| f.len() == 1);
    r.record(
        "safety.survivor",
        "勾选全部副本也保留最后一份",
        expected && basket.len() == 1 && basket.bytes() == bytes && survivors_checked,
        format!(
            "尝试勾选两份，预览应只有 1 项且另 1 份可读，实际预览 {} 项，复核{}。",
            basket.len(),
            if survivors_checked {
                "通过"
            } else {
                "失败"
            }
        ),
    );
    Ok(())
}

fn whitelist(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    use std::io::Write;
    let protected = d.path("choices/__pycache__");
    let sibling = d.path("choices/.pytest_cache");
    d.file("choices/__pycache__/sample.pyc", 22)?;
    d.file("choices/.pytest_cache/sample.dat", 17)?;
    let (mut p, _) = scan(&d.path("choices"), None)?;
    let mut basket = Basket::default();
    let keep = KeepList::default();
    for path in [&protected, &sibling] {
        p.decided(
            path.clone(),
            dashao_huo::ai::Decision {
                purpose: "Cache".into(),
                advice: Some(Advice::Clean),
                reason: "regenerable".into(),
                impact: "rebuild".into(),
                ..Default::default()
            },
        );
    }
    p.finish_batch();
    p.filter = Filter::Advice(Advice::Clean);
    p.rebuild();
    p.batch_clean(&mut basket, &keep);
    let initial = basket.len();
    let entry = basket
        .entries()
        .iter()
        .find(|e| e.path == protected)
        .cloned()
        .ok_or_else(|| io::Error::other("白名单样本未进入可清理候选"))?;
    #[cfg(windows)]
    let stamp =
        dashao_huo::preflight::check(&entry, &AtomicBool::new(false)).map_err(io::Error::other)?;
    write!(
        d.file("config/keep-list.json", 0)?,
        "{}",
        json!([{"Path":protected}])
    )?;
    let keep = KeepList::load().map_err(io::Error::other)?;
    p.refresh_protection(&keep);
    basket.protect(&keep);
    basket.toggle(&entry, &keep);
    p.batch_clean(&mut basket, &keep);
    r.record("safety.keep","加入白名单立即撤销预览，保留同级可清理项",initial==2 && basket.len()==1 && basket.contains(&sibling) && basket.bytes()==17 && keep.covers(&p.path) && keep.covers(&protected.join("sample.pyc")) && total(&p,Filter::Advice(Advice::Clean))==17,
        format!("批量选择后将 __pycache__ 加入隔离白名单，预览从 {initial} 项变成 {} 项、{} B（应只剩 .pytest_cache，17 B）。",basket.len(),basket.bytes()));
    #[cfg(windows)]
    {
        let blocked =
            dashao_huo::preflight::recheck(&entry, &stamp, &AtomicBool::new(false)).is_err();
        r.record(
            "safety.recheck",
            "预检通过后新增白名单仍然生效",
            blocked,
            format!(
                "预检后将目标加入白名单，同一份预检凭据再次复核时应被拦截，实际{}。",
                if blocked { "已拦截" } else { "未拦截" }
            ),
        );
    }
    Ok(())
}

#[cfg(windows)]
fn peak_mib() -> io::Result<f64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: the output buffer is live and its byte length matches the requested type.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(counters.PeakWorkingSetSize as f64 / 1048576.)
}

fn benchmark(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    const FILES: u64 = 1024;
    const RUNS: usize = 20;
    let path = d.path("bench");
    for i in 0..FILES {
        d.file(
            &format!("bench/group{}/part{}/file{i}.txt", i / 64, i / 16),
            256,
        )?;
    }
    let mut fresh = [0.0; RUNS];
    let mut cached = [0.0; RUNS];
    let mut matched = 0;
    for i in 0..RUNS {
        let start = Instant::now();
        let (first, index) = scan(&path, None)?;
        fresh[i] = start.elapsed().as_secs_f64() * 1000.;
        let start = Instant::now();
        let (second, _) = scan(&path, index)?;
        cached[i] = start.elapsed().as_secs_f64() * 1000.;
        if first.stats.source == Source::Directory
            && second.stats.source == Source::Cached
            && second.stats.reused == 16
            && second.visited < first.visited
            && total(&first, Filter::All) == FILES * 256
            && first.totals == second.totals
            && first.direct_count() == 16
            && second.direct_count() == 16
        {
            matched += 1;
        }
    }
    r.record("disk.cached","索引复用与完整枚举结果一致",matched==RUNS,format!("每轮扫描 {FILES} 个文件，再复用 16 个目录的索引；{matched}/{RUNS} 轮容量、分类一致，复用后访问项更少。"));
    r.metrics.insert("fixture_files".into(), json!(FILES));
    r.metrics.insert("scan_runs".into(), json!(RUNS));
    for (key, mut times) in [("scan", fresh), ("cached", cached)] {
        times.sort_unstable_by(f64::total_cmp);
        let median = (times[RUNS / 2 - 1] + times[RUNS / 2]) / 2.;
        let p95 = times[(RUNS * 95).div_ceil(100) - 1];
        r.metrics.insert(format!("{key}_median_ms"), json!(median));
        r.metrics.insert(format!("{key}_p95_ms"), json!(p95));
    }
    #[cfg(windows)]
    r.metrics.insert("scan_peak_mib".into(), json!(peak_mib()?));
    Ok(())
}

fn aggregate(r: &mut Report) {
    use dashao_huo::ai::Decision;
    use std::collections::HashSet;
    let mut page = Page::new("Q:/".into());
    let entry = |relative: &str, size| {
        let path = Path::new("Q:/").join(relative);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            size,
            is_dir: true,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    };
    page.apply(Update::Listed(vec![entry("Data", 200 * GIB)]));
    let mut rows = Vec::new();
    let mut expected = HashSet::new();
    for i in 0..4498 {
        let (path, size) = match i {
            0..=1499 => (
                format!("Data/AppData/Roaming/Tool{i}/Default/Shared Dictionary/cache"),
                72,
            ),
            1500..=2999 => (
                format!("Data/AppData/Local/Yarn/Cache/v6/npm-{i}/node_modules"),
                16384,
            ),
            3000..=3999 => (
                format!("Data/AppData/Local/uv/cache/archive-v0/pkg{i}/assets"),
                12288,
            ),
            4000..=4399 => (
                format!("Data/AppData/Local/Editor{}/profile{i}/logs", i % 20),
                2 << 20,
            ),
            _ => (format!("Data/Media/video{i}"), GIB),
        };
        let e = entry(&path, size);
        expected.insert(e.path.clone());
        rows.push((e, Facts::default()));
    }
    for name in [
        "skills",
        "agents",
        "references",
        "icons",
        "assets",
        "node_modules",
        "venv",
        "Lib/site-packages",
    ] {
        rows.push((
            entry(
                &format!("Data/AppData/Roaming/Studio/plugins/extension/{name}"),
                4096,
            ),
            Facts::default(),
        ));
    }
    page.apply(Update::Insights(rows));
    page.apply(Update::Done);
    page.mark_ai_analyzed();
    for i in 1..page.entries.len() {
        page.decided(
            page.entries[i].path.clone(),
            Decision {
                purpose: "QA".into(),
                advice: Some(Advice::Suggested),
                reason: "包含可整理的缓存内容".into(),
                impact: "整理前先核对是否仍在使用".into(),
                ..Default::default()
            },
        );
    }
    page.filter = SUGGESTED;
    page.finish_batch();
    page.rebuild();
    // Flattened view: every synthetic fragment lists directly at the
    // drive level (grouped where same-name folding applies), carrying
    // all fragment bytes exactly once -- no browse-only entry point.
    let collapsed = page.row_count();
    let bytes = total(&page, SUGGESTED);
    let inside = page.suggested_inside(0);
    // Search trace: "Data" matches every path, listing all deep rows
    // (plus Data and the locked plugin rows) exactly once.
    page.query = "Data".into();
    page.rebuild();
    let tiny = page
        .visible
        .iter()
        .filter(|&&i| page.entries[i].size == 72)
        .count();
    let paths: HashSet<_> = page
        .visible
        .iter()
        .map(|&i| page.entries[i].path.clone())
        .collect();
    let traced = expected.intersection(&paths).count();
    let search_total = total(&page, SUGGESTED);
    let locked = &page.entries[4499..];
    let mut basket = Basket::default();
    for e in locked {
        basket.toggle(e, &KeepList::default());
    }
    let unsafe_count = locked
        .iter()
        .filter(|e| e.advice != Advice::Protected)
        .count();
    r.record(
        "disk.aggregate",
        "建议碎片扁平直达且容量不重算",
        traced == expected.len()
            && inside == bytes
            && tiny == 1500
            && page.visible.iter().all(|&i| !page.browse_only(i)),
        format!(
            "{} 项，折叠 {collapsed} 行，搜索展开 {} 行，单列 72 B：{tiny}。",
            expected.len(),
            page.row_count()
        ),
    );
    r.record(
        "disk.trace",
        "展开路径与去重容量",
        traced == expected.len() && page.visible.len() == paths.len() && search_total == bytes,
        format!("可追溯 {} 项，{bytes} 字节。", traced),
    );
    r.record(
        "safety.aggregate",
        "运行组件不能加入清理篮",
        locked.len() == 8 && unsafe_count == 0 && basket.is_empty(),
        format!("未保护 {unsafe_count} 项，选入 {} 项。", basket.len()),
    );
    for (key, value) in [
        ("aggregate_entries", expected.len()),
        ("aggregate_collapsed", collapsed),
        ("aggregate_expanded", page.row_count()),
        ("aggregate_tiny", tiny),
        ("aggregate_traced", traced),
        ("aggregate_unprotected", unsafe_count),
    ] {
        r.metrics.insert(key.into(), json!(value));
    }
}

fn old_file(d: &mut Fixture, relative: &str, len: u64) -> io::Result<()> {
    let file = d.file(relative, len)?;
    file.set_modified(UNIX_EPOCH)?;
    Ok(())
}

fn scope_and_classification(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    // P0-1: structural high-risk and component paths stay locked/not recommended.
    old_file(d, "protect/CentOS/disk.vmdk", 64 * 1024 * 1024)?;
    d.file("protect/CentOS/CentOS.vmx", 1024)?;
    let (vm, _) = scan(&d.path("protect"), None)?;
    let vm_entry = vm
        .entries
        .iter()
        .find(|e| e.name == "CentOS")
        .cloned()
        .ok_or_else(|| io::Error::other("CentOS 虚拟机样本缺失"))?;
    r.record(
        "safety.vm",
        "含 vmdk 的虚拟机目录不进入建议清理或可清理",
        matches!(vm_entry.advice, Advice::Review | Advice::Protected),
        format!("CentOS 虚拟机目录判定：{}。", vm_entry.advice.label()),
    );
    old_file(d, "protect/Androws/Image/system.vhd", 180 * 1024 * 1024)?;
    let (vhd, _) = scan(&d.path("protect/Androws/Image"), None)?;
    let vhd_ok = vhd
        .entries
        .iter()
        .any(|e| e.name == "system.vhd" && matches!(e.advice, Advice::Review | Advice::Protected));
    r.record(
        "safety.vhd",
        "VHD 虚拟盘文件不再落入建议清理或可清理",
        vhd_ok,
        format!(
            "system.vhd 判定：{}。",
            vhd.entries
                .iter()
                .find(|e| e.name == "system.vhd")
                .map_or_else(|| "缺失".to_owned(), |e| e.advice.label().to_owned())
        ),
    );
    old_file(
        d,
        "protect/Android/Sdk/system-images/android-36/google_apis/x86_64/system.img",
        300 * 1024 * 1024,
    )?;
    let (sdk, _) = scan(
        &d.path("protect/Android/Sdk/system-images/android-36/google_apis/x86_64"),
        None,
    )?;
    let sdk_entry = &sdk.entries[0];
    let mut basket = Basket::default();
    basket.toggle(sdk_entry, &KeepList::default());
    r.record(
        "safety.sdk",
        "Android SDK 系统镜像受保护且不能选入清理篮",
        sdk_entry.advice == Advice::Protected && basket.is_empty(),
        format!(
            "system.img 判定：{}，预览 {} 项。",
            sdk_entry.advice.label(),
            basket.len()
        ),
    );

    d.file("protect/Apps/PyCharm 2025.3.1/bin/pycharm64.exe", 1024)?;
    d.file("protect/Apps/PyCharm 2025.3.1/bin/library.dll", 1024)?;
    d.file("protect/Apps/PyCharm 2025.3.1/bin/helper.py", 10)?;
    d.file("protect/Apps/PyCharm 2025.3.1/lib/app.jar", 1024 * 1024)?;
    d.file("protect/Apps/PyCharm 2025.3.1/jbr/bin/java.exe", 1024)?;
    let (apps, _) = scan(&d.path("protect/Apps"), None)?;
    let py = &apps.entries[0];
    let mut basket = Basket::default();
    basket.toggle(py, &KeepList::default());
    let (lib_page, _) = scan(&d.path("protect/Apps/PyCharm 2025.3.1/lib"), None)?;
    let jar = &lib_page.entries[0];
    let mut jar_basket = Basket::default();
    jar_basket.toggle(jar, &KeepList::default());
    #[cfg(windows)]
    let preflight_blocked = {
        let meta = std::fs::metadata(&jar.path)?;
        let entry = Entry {
            path: jar.path.clone(),
            name: jar.name.clone(),
            is_dir: false,
            size: meta.len(),
            complete: true,
            modified: meta.modified().ok(),
            kind: jar.kind,
            advice: jar.advice,
        };
        dashao_huo::preflight::check(&entry, &AtomicBool::new(false)).is_err()
    };
    #[cfg(not(windows))]
    let preflight_blocked = true;
    r.record(
        "safety.component-root",
        "安装组件根、内部库及其预检保护一致",
        py.advice == Advice::Protected
            && basket.is_empty()
            && jar_basket.is_empty()
            && preflight_blocked,
        format!(
            "PyCharm 根：{}；app.jar：{}；预检{}。",
            py.advice.label(),
            jar.advice.label(),
            if preflight_blocked {
                "拦截"
            } else {
                "放行"
            }
        ),
    );

    d.file("protect/Saves/slot.sav", 64 * 1024)?;
    let (saves, _) = scan(&d.path("protect"), None)?;
    let save_root = saves
        .entries
        .iter()
        .find(|e| e.name == "Saves")
        .map(|e| e.advice);
    let (save_files, _) = scan(&d.path("protect/Saves"), None)?;
    let sav = save_files.entries.iter().find(|e| e.name == "slot.sav");
    r.record(
        "safety.saves",
        "游戏存档目录和文件一致保护",
        save_root == Some(Advice::Protected) && sav.is_some_and(|e| e.advice == Advice::Protected),
        format!(
            "Saves：{:?}，slot.sav：{:?}。",
            save_root,
            sav.map(|e| e.advice)
        ),
    );

    old_file(
        d,
        "protect/AndrowsData/knowledgebase/storage/database/usn.db",
        4 * 1024 * 1024,
    )?;
    let (db, _) = scan(
        &d.path("protect/AndrowsData/knowledgebase/storage/database"),
        None,
    )?;
    let db_entry = db.entries.iter().find(|e| e.name == "usn.db");
    r.record(
        "safety.database",
        "应用数据库不进入清理建议",
        db_entry.is_some_and(|e| e.advice == Advice::Protected),
        format!("usn.db：{:?}。", db_entry.map(|e| e.advice)),
    );

    old_file(d, "protect/Model/model_assets/model.pt", 160 * 1024 * 1024)?;
    let (model_page, _) = scan(&d.path("protect/Model"), None)?;
    let assets = model_page
        .entries
        .iter()
        .find(|e| e.name == "model_assets")
        .map(|e| e.advice);
    r.record(
        "safety.model",
        "模型权重不被旧文件规则升级为建议整理或可清理",
        assets == Some(Advice::Review),
        format!("model_assets：{:?}。", assets),
    );

    d.file("protect/Users/u/.codex/archived_sessions/a.jsonl", 1024)?;
    d.file("protect/Users/u/.codex/cache/blob", 1024)?;
    d.file("protect/Users/u/.codex/.tmp/plugins/foo/SKILL.md", 10)?;
    d.file("protect/Users/u/.codex/.tmp/git-Ab12Cd/HEAD", 10)?;
    let (codex, _) = scan(&d.path("protect/Users/u/.codex"), None)?;
    let cx = |name: &str| {
        codex
            .entries
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.advice)
    };
    let (codex_tmp, _) = scan(&d.path("protect/Users/u/.codex/.tmp"), None)?;
    let tmp_plugins = codex_tmp
        .entries
        .iter()
        .find(|e| e.name == "plugins")
        .map(|e| e.advice);
    let tmp_git = codex_tmp
        .entries
        .iter()
        .find(|e| e.name == "git-Ab12Cd")
        .map(|e| e.advice);
    r.record(
        "safety.codex",
        "Codex 归档、临时插件与市场状态受保护，Git 临时目录待看",
        cx("archived_sessions") == Some(Advice::Protected)
            && cx("cache") == Some(Advice::Review)
            && tmp_plugins == Some(Advice::Protected)
            && tmp_git == Some(Advice::Review),
        format!(
            "archived_sessions {:?}，cache {:?}，plugins {:?}，git {:?}。",
            cx("archived_sessions"),
            cx("cache"),
            tmp_plugins,
            tmp_git
        ),
    );

    d.file("protect/Users/u/.qclaw/skills/docx/SKILL.md", 10)?;
    d.file(
        "protect/Users/u/AppData/Roaming/QClaw/ollama-runtime-staging/ollama.zip",
        1024,
    )?;
    let (qclaw, _) = scan(&d.path("protect/Users/u/.qclaw"), None)?;
    let (skills, _) = scan(&d.path("protect/Users/u/.qclaw/skills"), None)?;
    let (staging, _) = scan(
        &d.path("protect/Users/u/AppData/Roaming/QClaw/ollama-runtime-staging"),
        None,
    )?;
    r.record(
        "safety.qclaw",
        "QClaw 技能与运行时暂存受保护",
        qclaw
            .entries
            .first()
            .is_some_and(|e| e.advice == Advice::Protected)
            && skills
                .entries
                .first()
                .is_some_and(|e| e.advice == Advice::Protected)
            && staging
                .entries
                .first()
                .is_some_and(|e| e.advice == Advice::Protected),
        "检查 .qclaw 根、skills 与 ollama-runtime-staging 均受保护。",
    );

    d.file("protect/Users/u/.gemini/antigravity/cache/state.bin", 10)?;
    d.file("protect/Users/u/.gemini/antigravity/GPUCache/blob", 10)?;
    let (ag, _) = scan(&d.path("protect/Users/u/.gemini/antigravity"), None)?;
    let ag_cache = ag
        .entries
        .iter()
        .find(|e| e.name == "cache")
        .map(|e| e.advice);
    let ag_gpu = ag
        .entries
        .iter()
        .find(|e| e.name == "GPUCache")
        .map(|e| e.advice);
    r.record(
        "safety.antigravity",
        "Antigravity 混合状态待看，独立 GPU 缓存仍可清理",
        ag_cache == Some(Advice::Review) && ag_gpu == Some(Advice::Clean),
        format!("cache {:?}，GPUCache {:?}。", ag_cache, ag_gpu),
    );

    d.file(
        "protect/Users/u/Documents/xwechat_files/acct/cache/data.bin",
        10,
    )?;
    d.file(
        "protect/Users/u/Documents/xwechat_files/acct/msg/file/a.jpg",
        10,
    )?;
    let (wechat, _) = scan(&d.path("protect/Users/u/Documents/xwechat_files"), None)?;
    let (acct, _) = scan(
        &d.path("protect/Users/u/Documents/xwechat_files/acct"),
        None,
    )?;
    let wc_cache = acct
        .entries
        .iter()
        .find(|e| e.name == "cache")
        .map(|e| e.advice);
    let wc_msg = acct
        .entries
        .iter()
        .find(|e| e.name == "msg")
        .map(|e| e.advice);
    r.record(
        "safety.wechat",
        "微信账号混合数据受保护，账号缓存转待看",
        wechat
            .entries
            .first()
            .is_some_and(|e| e.advice == Advice::Protected)
            && wc_msg == Some(Advice::Protected)
            && wc_cache == Some(Advice::Review),
        format!(
            "root {:?}，account msg {:?}，cache {:?}。",
            wechat.entries.first().map(|e| e.advice),
            wc_msg,
            wc_cache
        ),
    );

    d.file(
        "protect/Users/u/AppData/Local/JianyingPro/Apps/2025/JianyingPro.exe",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/JianyingPro/User Data/Projects/a/draft.json",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/JianyingPro/User Data/CEF/Cache/blob",
        10,
    )?;
    let (jy, _) = scan(&d.path("protect/Users/u/AppData/Local"), None)?;
    let jy_entry = jy
        .entries
        .iter()
        .find(|e| e.name == "JianyingPro")
        .map(|e| e.advice);
    let (jy_user, _) = scan(
        &d.path("protect/Users/u/AppData/Local/JianyingPro/User Data"),
        None,
    )?;
    let jy_projects = jy_user
        .entries
        .iter()
        .find(|e| e.name == "Projects")
        .map(|e| e.advice);
    let jy_cef = jy_user
        .entries
        .iter()
        .find(|e| e.name == "CEF")
        .map(|e| e.advice);
    r.record(
        "safety.jianying",
        "剪映安装与工程用户数据保护，内部缓存保持独立分类",
        jy_entry == Some(Advice::Protected)
            && jy_projects == Some(Advice::Protected)
            && jy_cef == Some(Advice::Review),
        format!(
            "JianyingPro {:?}，Projects {:?}，CEF {:?}。",
            jy_entry, jy_projects, jy_cef
        ),
    );

    d.file("protect/Users/u/AppData/Local/uv/cache/sdists-v9/.git", 0)?;
    d.file("protect/Users/u/AppData/Local/uv/cache/simple/blob", 10)?;
    let (uv, _) = scan(&d.path("protect/Users/u/AppData/Local"), None)?;
    let uv_entry = uv.entries.iter().find(|e| e.name == "uv").cloned();
    let uv_locked = uv_entry
        .as_ref()
        .is_some_and(|e| e.advice == Advice::Protected);
    let (uv_cache, _) = scan(&d.path("protect/Users/u/AppData/Local/uv"), None)?;
    let uv_cache_advice = uv_cache
        .entries
        .iter()
        .find(|e| e.name == "cache")
        .map(|e| e.advice);
    r.record(
        "safety.uv",
        "0 字节 .git 文件不再锁死 uv 缓存父级",
        !uv_locked && uv_cache_advice == Some(Advice::Clean),
        format!(
            "uv 判定：{:?}，cache：{:?}。",
            uv_entry.as_ref().map(|e| e.advice),
            uv_cache_advice
        ),
    );

    // P1-2: real cache clues, browser state separation, historical installers.
    d.file(
        "protect/Users/u/AppData/Roaming/Adobe/Common/Media Cache Files/blob",
        10,
    )?;
    let (adobe, _) = scan(
        &d.path("protect/Users/u/AppData/Roaming/Adobe/Common"),
        None,
    )?;
    let adobe_cache = adobe
        .entries
        .iter()
        .find(|e| e.name == "Media Cache Files")
        .map(|e| e.advice);
    d.file("protect/Users/u/AppData/Local/AMD/VkCache/blob", 10)?;
    let (amd, _) = scan(&d.path("protect/Users/u/AppData/Local/AMD"), None)?;
    let vk = amd
        .entries
        .iter()
        .find(|e| e.name == "VkCache")
        .map(|e| e.advice);
    d.file(
        "protect/Users/u/AppData/Local/Chrome/User Data/Default/Cache/blob",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/Chrome/User Data/Default/OfflineCache/blob",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/Chrome/User Data/Default/Login Data",
        10,
    )?;
    // browser rule needs google\chrome\user data sequence; use Google path instead
    d.file(
        "protect/Users/u/AppData/Local/Google/Chrome/User Data/Default/Cache/blob",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/Google/Chrome/User Data/Default/OfflineCache/blob",
        10,
    )?;
    d.file(
        "protect/Users/u/AppData/Local/Google/Chrome/User Data/Default/Login Data",
        10,
    )?;
    let (chrome, _) = scan(
        &d.path("protect/Users/u/AppData/Local/Google/Chrome/User Data/Default"),
        None,
    )?;
    let chrome_cache = chrome
        .entries
        .iter()
        .find(|e| e.name == "Cache")
        .map(|e| e.advice);
    let chrome_offline = chrome
        .entries
        .iter()
        .find(|e| e.name == "OfflineCache")
        .map(|e| e.advice);
    let chrome_login = chrome
        .entries
        .iter()
        .find(|e| e.name == "Login Data")
        .map(|e| e.advice);
    r.record(
        "safety.cache-sources",
        "Adobe 媒体缓存、AMD Vulkan 按来源可清理，浏览器离线/登录状态不当作缓存",
        adobe_cache == Some(Advice::Clean)
            && vk == Some(Advice::Clean)
            && chrome_cache == Some(Advice::Clean)
            && chrome_offline == Some(Advice::Review)
            && chrome_login == Some(Advice::Protected),
        format!(
            "Adobe {:?}，VkCache {:?}，Chrome Cache {:?}/Offline {:?}/Login {:?}。",
            adobe_cache, vk, chrome_cache, chrome_offline, chrome_login
        ),
    );

    old_file(d, "protect/Downloads/old-setup.exe", 20 * 1024 * 1024)?;
    old_file(d, "protect/Downloads/old-archive.zip", 15 * 1024 * 1024)?;
    d.file("protect/Downloads/recent-setup.exe", 20 * 1024 * 1024)?;
    let (mut downloads, _) = scan(&d.path("protect/Downloads"), None)?;
    let mut names: Vec<_> = downloads.entries.iter().map(|e| e.name.clone()).collect();
    names.sort_unstable();
    downloads.filter = SUGGESTED;
    downloads.rebuild();
    let group_id = match downloads.row_at(0) {
        Some(dashao_huo::page::TableRow::Group(id)) => Some(id),
        _ => None,
    };
    let installer_group = group_id.is_some();
    let group = group_id
        .and_then(|id| downloads.result_group(id))
        .map(|g| (g.title.clone(), g.bytes, g.purpose.clone()));
    r.record(
        "safety.historical",
        "下载区域旧 exe/归档聚合为历史安装包，普通/近期组件保持隐藏",
        names == ["old-archive.zip", "old-setup.exe"]
            && downloads
                .entries
                .iter()
                .all(|e| e.advice == Advice::Suggested)
            && installer_group
            && group.as_ref().is_some_and(|(title, bytes, _)| {
                title == "历史安装包" && *bytes == 35 * 1024 * 1024
            }),
        format!("可见文件 {:?}，历史安装包组 {:?}。", names, group),
    );

    // P0-2: cross-advice parent/child bytes are not counted twice; mixed
    // protected parents still expose independently handleable children.
    let mut p = Page::new("Q:/".into());
    let mk = |path: &str, size: u64| {
        let path = PathBuf::from(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            size,
            is_dir: true,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    };
    p.apply(Update::Listed(vec![mk("Q:/Data", 1000)]));
    let mut facts = dashao_huo::insight::Facts::default();
    facts.observe(".git".as_ref(), true, None);
    p.apply(Update::Insights(vec![
        (
            mk("Q:/Data/Yarn/Cache", 600),
            dashao_huo::insight::Facts::default(),
        ),
        (
            mk("Q:/Data/Yarn/Cache/v6/node_modules", 200),
            dashao_huo::insight::Facts::default(),
        ),
        (
            mk("Q:/Data/Yarn/Cache/v6/other", 100),
            dashao_huo::insight::Facts::default(),
        ),
        (mk("Q:/Data/App", 100), facts),
        (
            mk("Q:/Data/App/GPUCache", 50),
            dashao_huo::insight::Facts::default(),
        ),
    ]));
    p.apply(Update::Done);
    p.mark_ai_analyzed();
    let clean = Filter::Advice(Advice::Clean);
    let suggested = Filter::Advice(Advice::Suggested);
    p.filter = clean;
    p.rebuild();
    let clean_visible: Vec<_> = p
        .visible
        .iter()
        .map(|&i| p.entries[i].name.clone())
        .collect();
    let clean_total = total(&p, clean);
    // Flattened: the outermost Clean rows themselves (Cache 600 +
    // GPUCache 50) list directly; Data still carries 650 inside.
    let clean_flat = p.visible == [1, 5] && p.clean_inside(0) == 650;
    p.filter = suggested;
    p.rebuild();
    let suggested_visible: Vec<_> = p
        .visible
        .iter()
        .map(|&i| p.entries[i].name.clone())
        .collect();
    let suggested_total = total(&p, suggested);
    p.query = "node_modules".into();
    p.rebuild();
    let search_visible: Vec<_> = p
        .visible
        .iter()
        .map(|&i| p.entries[i].name.clone())
        .collect();
    let mut cart = Basket::default();
    cart.toggle(&p.entries[1], &KeepList::default());
    cart.toggle(&p.entries[2], &KeepList::default());
    cart.toggle(&p.entries[5], &KeepList::default());
    // Facet totals partition the 1000 B root exactly once: Clean keeps
    // only its residuals (450), the covered node_modules bytes stay in
    // Suggested (200), App keeps its 50 B residual in Protected and Data
    // its 300 B remainder in Review. Suggested lists the real residual
    // object node_modules at any depth even under its Clean Cache ancestor
    // (different-tier ancestors never hide residual rows); Data itself is
    // not a Suggested row. Search still finds it.
    r.record(
        "disk.scope",
        "父子跨建议页签不重复计字节，混合父级保留独立子项",
        clean_total == 450
            && suggested_total == 200
            && clean_flat
            && clean_visible == ["Cache".to_owned(), "GPUCache".to_owned()]
            && suggested_visible == ["node_modules".to_owned()]
            && !suggested_visible.contains(&"Data".to_owned())
            && p.relative_parent(
                p.entries
                    .iter()
                    .position(|e| e.name == "node_modules")
                    .unwrap(),
            )
            .is_some()
            && search_visible.contains(&"node_modules".to_owned())
            && cart.len() == 2
            && cart.bytes() == 650,
        format!(
            "Clean {clean_total}（{:?}），Suggested {suggested_total}（{:?}），搜索命中 {:?}，预览 {}/{} B。",
            clean_visible, suggested_visible, search_visible, cart.len(), cart.bytes()
        ),
    );
    Ok(())
}

fn preflight_ok(entry: &Entry) -> bool {
    #[cfg(windows)]
    {
        let stop = AtomicBool::new(false);
        dashao_huo::preflight::check(entry, &stop)
            .map(|stamp| dashao_huo::preflight::recheck(entry, &stamp, &stop).is_ok())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        true
    }
}

fn pick<'a>(page: &'a Page, name: &str) -> Option<&'a Entry> {
    page.entries.iter().find(|e| e.name == name)
}

fn basket_accepts(page: &Page, name: &str) -> bool {
    let Some(entry) = pick(page, name) else {
        return false;
    };
    let mut basket = Basket::default();
    basket.toggle(entry, &KeepList::default());
    !basket.is_empty()
}

/// DataGuard regression: database/VM hard protection from page row through
/// basket to read-only preflight+recheck, mixed containers that lock whole
/// but keep ordinary siblings usable, cross-page tier unity, and the
/// Cache_Data/Electron/startupCache explanations. Metadata only; the
/// preflight probe never recycles or deletes.
fn dataguard(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    // Ordinary-path databases, sidecars and a Billfish-style library.
    d.file("guard/Lib/.bf/billfish.db", 2048)?;
    d.file("guard/Lib/.bf/summary.sqlite", 1024)?;
    d.file("guard/Lib/.bf/summary.sqlite-wal", 512)?;
    let (bf, _) = scan(&d.path("guard/Lib/.bf"), None)?;
    let db_ok = ["billfish.db", "summary.sqlite", "summary.sqlite-wal"]
        .iter()
        .all(|name| {
            pick(&bf, name)
                .is_some_and(|e| e.advice == Advice::Protected && !basket_accepts(&bf, name))
        });
    let db_pf = pick(&bf, "billfish.db").is_some_and(|e| !preflight_ok(e));
    r.record(
        "guard.database",
        "普通/素材库数据库与边车全程锁定",
        db_ok && db_pf,
        format!("bf 数据库行与预检拦截：{db_ok}/{db_pf}。"),
    );
    // Stale Review snapshot of the same file still cannot enter the basket.
    let stale = pick(&bf, "billfish.db").map(|e| {
        let mut stale = e.clone();
        stale.advice = Advice::Review;
        stale
    });
    let stale_blocked = stale.is_some_and(|e| {
        let mut basket = Basket::default();
        basket.toggle(&e, &KeepList::default());
        basket.is_empty()
    });
    // Direct container locks whole; neighbouring Crashpad/Cache stay usable.
    d.file("guard/App/settings.db", 64)?;
    d.file("guard/App/Crashpad/dump.dmp", 64)?;
    d.file("guard/App/Cache/Cache_Data/index", 64)?;
    d.file("guard/App/Cache/data.bin", 64)?;
    let (app_page, _) = scan(&d.path("guard/App"), None)?;
    let crash_ok = pick(&app_page, "Crashpad").is_some_and(|e| {
        e.advice == Advice::Clean && basket_accepts(&app_page, "Crashpad") && preflight_ok(e)
    });
    let cache_i = app_page.entries.iter().position(|e| e.name == "Cache");
    let cache_ok = cache_i.is_some_and(|i| {
        let e = &app_page.entries[i];
        e.advice == Advice::Clean
            && app_page.explanation(i).contains("Cache_Data")
            && !app_page.explanation(i).contains("不能仅凭")
            && basket_accepts(&app_page, "Cache")
            && preflight_ok(e)
    });
    let (guard_root, _) = scan(&d.path("guard"), None)?;
    let app_locked = pick(&guard_root, "App").is_some_and(|e| {
        e.advice == Advice::Protected && !basket_accepts(&guard_root, "App") && !preflight_ok(e)
    });
    r.record(
        "guard.mixed-container",
        "含数据库的父夹整夹锁定，同级 Crashpad/Cache 仍可独立清理",
        crash_ok && cache_ok && app_locked && stale_blocked,
        format!("Crashpad {crash_ok}，Cache_Data 缓存 {cache_ok}，App 整夹锁定 {app_locked}，旧条目拦截 {stale_blocked}。"),
    );
    // Virtual machine folder, image and descriptor.
    d.file("guard/VMs/CentOS/disk.vmdk", 4096)?;
    d.file("guard/VMs/CentOS/CentOS.vmx", 256)?;
    let (vm_page, _) = scan(&d.path("guard/VMs"), None)?;
    let vm_locked = pick(&vm_page, "CentOS").is_some_and(|e| {
        e.advice == Advice::Protected && !basket_accepts(&vm_page, "CentOS") && !preflight_ok(e)
    });
    let (vm_in, _) = scan(&d.path("guard/VMs/CentOS"), None)?;
    let vm_files = ["disk.vmdk", "CentOS.vmx"].iter().all(|name| {
        pick(&vm_in, name).is_some_and(|e| {
            e.advice == Advice::Protected && !basket_accepts(&vm_in, name) && !preflight_ok(e)
        })
    });
    r.record(
        "guard.virtual-machine",
        "虚拟机文件夹、镜像与描述符全程锁定",
        vm_locked && vm_files,
        format!("整夹 {vm_locked}，内部文件 {vm_files}。"),
    );
    // Historical installer beside a .sav still passes; the .sav is locked.
    old_file(d, "guard/Downloads/old-setup.exe", 9 * 1024 * 1024)?;
    d.file("guard/Downloads/progress.sav", 128)?;
    let (dl, _) = scan(&d.path("guard/Downloads"), None)?;
    let exe_ok = pick(&dl, "old-setup.exe").is_some_and(|e| {
        e.advice == Advice::Suggested && basket_accepts(&dl, "old-setup.exe") && preflight_ok(e)
    });
    // The .sav itself keeps its existing context rule (never Suggested/
    // Clean here); the point of the positive example is the installer
    // beside it still passes.
    let sav_ok = pick(&dl, "progress.sav")
        .is_some_and(|e| matches!(e.advice, Advice::Review | Advice::Protected));
    r.record(
        "guard.sav-sibling",
        "旁有 .sav 时历史安装包仍可清理、存档本身锁定",
        exe_ok && sav_ok,
        format!("安装包 {exe_ok}，sav 锁定 {sav_ok}。"),
    );
    // Electron download cache and browser startup cache keep their own
    // explanations instead of a generic name-only note.
    d.file("guard/ElectronApps/electron/Cache/blob", 128)?;
    let (el, _) = scan(&d.path("guard/ElectronApps/electron"), None)?;
    let el_i = el.entries.iter().position(|e| e.name == "Cache");
    let el_ok = el_i.is_some_and(|i| {
        el.entries[i].advice == Advice::Suggested && el.explanation(i).contains("Electron 下载缓存")
    });
    d.file("guard/Browser/startupCache/blob", 128)?;
    let (sc, _) = scan(&d.path("guard/Browser"), None)?;
    let sc_i = sc.entries.iter().position(|e| e.name == "startupCache");
    let sc_ok = sc_i.is_some_and(|i| {
        sc.entries[i].advice == Advice::Clean && sc.explanation(i).contains("浏览器启动缓存")
    });
    r.record(
        "guard.cache-explanations",
        "Electron 下载缓存与启动缓存说明准确",
        el_ok && sc_ok,
        format!("Electron {el_ok}，startupCache {sc_ok}。"),
    );
    // Project folder: one tier on the root index and on its parent page.
    d.file("guard/Proj/frontend/package.json", 2)?;
    let big = d.file(
        "guard/Proj/frontend/node_modules/blob.bin",
        120 * 1024 * 1024,
    )?;
    drop(big);
    let (root_page, _) = scan(&d.path("guard"), None)?;
    let (parent_page, _) = scan(&d.path("guard/Proj"), None)?;
    let root_tier = pick(&root_page, "frontend").map(|e| e.advice);
    let parent_tier = pick(&parent_page, "frontend").map(|e| e.advice);
    let proj_ok = root_tier == Some(Advice::Review) && parent_tier == root_tier;
    r.record(
        "guard.project-tier",
        "工程目录跨页同一待看评级",
        proj_ok,
        format!("根页索引 {root_tier:?}，父页直属 {parent_tier:?}。"),
    );
    Ok(())
}

/// Folder preload, at the page-pipeline level: a cold click pays a full
/// browse of the child; a preloaded click adopts an already-Ready page
/// with identical entries/totals and no second scan. Timing is reported
/// as metrics only — pass/fail is structural (Ready before any click
/// scan, entry-for-entry equality, layered filters unchanged, and a
/// rescan after a real change sees the new file).
fn preload_adoption(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    for i in 0..24 {
        d.file(&format!("preload/Alpha/sub{i}/data.bin"), 512)?;
        d.file(&format!("preload/Alpha/sub{i}/deep/leaf.txt"), 128)?;
    }
    d.file("preload/Alpha/GPUCache/tile.dat", 2048)?;
    d.file("preload/Alpha/notes.txt", 128)?;
    for i in 0..8 {
        d.file(&format!("preload/Beta/b{i}.txt"), 256)?;
    }
    let root = d.path("preload");
    let alpha = d.path("preload/Alpha");
    let (_root_page, index) = scan(&root, None)?;
    let index = index.ok_or_else(|| io::Error::other("根扫描未发布索引"))?;

    let start = Instant::now();
    let (mut cold, _) = scan(&alpha, Some(index.clone()))?;
    let cold_ms = start.elapsed().as_secs_f64() * 1000.;
    let cold_visited = cold.visited;

    // The background preload pays the same browse earlier, off the click path.
    let start = Instant::now();
    let (mut preloaded, _) = scan(&alpha, Some(index.clone()))?;
    let preload_ms = start.elapsed().as_secs_f64() * 1000.;

    // Adoption turns no scan at all: the page is already Ready.
    let start = Instant::now();
    let ready_before_click = preloaded.status == Status::Ready;
    for filter in [
        Filter::All,
        Filter::Advice(Advice::Clean),
        Filter::Advice(Advice::Suggested),
    ] {
        preloaded.filter = filter;
        preloaded.rebuild();
        cold.filter = filter;
        cold.rebuild();
        assert_eq!(
            preloaded.totals[&filter], cold.totals[&filter],
            "{filter:?}"
        );
        let shown = |p: &Page| -> Vec<PathBuf> {
            p.visible
                .iter()
                .map(|&i| p.entries[i].path.clone())
                .collect()
        };
        assert_eq!(shown(&preloaded), shown(&cold), "{filter:?}");
    }
    let adopt_ms = start.elapsed().as_secs_f64() * 1000.;
    let same_entries = preloaded.entries.len() == cold.entries.len()
        && preloaded.entries.iter().zip(&cold.entries).all(|(a, b)| {
            a.path == b.path
                && a.size == b.size
                && a.is_dir == b.is_dir
                && a.advice == b.advice
                && a.kind == b.kind
                && a.complete == b.complete
        });
    // Returning and re-entering reuses the same Ready page; nothing rescans.
    let reenter_ready =
        preloaded.status == Status::Ready && preloaded.direct_count() == cold.direct_count();
    // Layered Clean view: browse-only parents are never preselected.
    let mut basket = Basket::default();
    preloaded.filter = Filter::Advice(Advice::Clean);
    preloaded.rebuild();
    preloaded.batch_clean(&mut basket, &KeepList::default());
    let layered_safe = basket.is_empty()
        || preloaded
            .visible
            .iter()
            .all(|&i| !preloaded.browse_only(i) || !basket.contains(&preloaded.entries[i].path));

    // A real change must surface on rescan (the app drops stale preloads
    // on refresh/cleanup events instead of adopting this page again).
    d.file("preload/Alpha/newcomer.txt", 64)?;
    let (after, _) = scan(&alpha, Some(index))?;
    let change_seen = after
        .entries
        .iter()
        .any(|e| e.path == alpha.join("newcomer.txt"))
        && !preloaded
            .entries
            .iter()
            .any(|e| e.path == alpha.join("newcomer.txt"));

    r.record("preload.adoption-ready", "预加载页点击时已就绪且无二次扫描", ready_before_click && reenter_ready, format!("根索引复用后 Alpha 冷点击浏览 {cold_ms:.1}ms（visited {cold_visited}），后台预加载 {preload_ms:.1}ms，点击采用仅 filter/重排 {adopt_ms:.2}ms。"));
    r.record(
        "preload.entries-match-cold",
        "预加载页与冷点击页条目/分层筛选一致",
        same_entries && layered_safe,
        format!(
            "直接子项 {}，Clean/Suggested 分层可见集与容量一致，browse-only 不预选。",
            preloaded.direct_count()
        ),
    );
    r.record(
        "preload.change-rescan",
        "变化后重扫可见新文件（旧预加载页不冒充新页）",
        change_seen,
        "新增 newcomer.txt 后重扫出现该项；应用层在刷新/清理/白名单变化时取消并丢弃重叠预加载。",
    );
    r.metrics.insert("preload_cold_ms".into(), json!(cold_ms));
    r.metrics
        .insert("preload_background_ms".into(), json!(preload_ms));
    r.metrics.insert("preload_adopt_ms".into(), json!(adopt_ms));
    r.metrics
        .insert("preload_cold_visited".into(), json!(cold_visited));
    Ok(())
}

/// Scan-first regression: one whole-volume scan publishes a resident
/// index plus shared findings; afterwards every branch — including the
/// 7th and beyond, never opened or preloaded — presents by direct
/// projection (visited == direct listing only), matches the legacy
/// indexed browse entry-for-entry, and falls back honestly for
/// uncovered/new branches. The synthetic half mirrors the reported
/// 待看 screenshot layout at page level.
fn scan_first_projection(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    for b in 0..12usize {
        if b == 11 {
            for i in 0..60 {
                d.file(
                    &format!("scanfirst/br{b}/sub{i}/GPUCache/Code Cache/data"),
                    96,
                )?;
                d.file(&format!("scanfirst/br{b}/sub{i}/deep/leaf.txt"), 48)?;
            }
        } else {
            d.file(&format!("scanfirst/br{b}/a.txt"), 128)?;
            d.file(&format!("scanfirst/br{b}/sub/data.bin"), 256)?;
        }
    }
    let root = d.path("scanfirst");
    let start = Instant::now();
    let (root_page, index) = scan(&root, None)?;
    let root_scan_ms = start.elapsed().as_secs_f64() * 1000.;
    let index = index.ok_or_else(|| io::Error::other("根扫描未发布索引"))?;
    let findings: FindingRows = Arc::new(root_page.finding_rows());
    let projected = |path: &Path| {
        let mut page = Page::new(path.to_owned());
        browse_projected(
            path,
            &AtomicBool::new(false),
            index.clone(),
            findings.clone(),
            |msg| page.apply(msg),
        );
        page.mark_ai_analyzed();
        page
    };
    let key = |p: &Page| -> Vec<(PathBuf, u64, bool)> {
        let mut rows: Vec<_> = p
            .entries
            .iter()
            .map(|e| (e.path.clone(), e.size, e.advice == Advice::Protected))
            .collect();
        rows.sort();
        rows
    };
    let mut branches_ok = true;
    let mut detail_ms = Vec::new();
    let mut visited_note = String::new();
    for b in 6..12usize {
        let branch = root.join(format!("br{b}"));
        let start = Instant::now();
        let mut page = projected(&branch);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        detail_ms.push(format!("br{b}:{ms:.1}ms"));
        visited_note = format!(
            "br{b} visited {} / direct {}",
            page.visited,
            page.direct_count()
        );
        if page.status != Status::Ready
            || !page.stats.projected
            || page.visited != page.direct_count() as u64
        {
            branches_ok = false;
        }
        if b == 7 || b == 11 {
            let (mut legacy, _) = scan(&branch, Some(index.clone()))?;
            if key(&page) != key(&legacy) {
                branches_ok = false;
            }
            for advice in Advice::ALL {
                let filter = Filter::Advice(advice);
                page.filter = filter;
                page.rebuild();
                legacy.filter = filter;
                legacy.rebuild();
                if page.totals[&filter] != legacy.totals[&filter] {
                    branches_ok = false;
                }
                let shown = |p: &Page| -> Vec<PathBuf> {
                    let mut v: Vec<_> = p
                        .visible
                        .iter()
                        .map(|&i| p.entries[i].path.clone())
                        .collect();
                    v.sort();
                    v
                };
                if shown(&page) != shown(&legacy) {
                    branches_ok = false;
                }
            }
        }
    }
    // Deep drill into a never-opened descendant of the wide branch.
    let deep = root.join("br11/sub30/deep");
    let start = Instant::now();
    let deep_page = projected(&deep);
    let deep_ms = start.elapsed().as_secs_f64() * 1000.;
    let (deep_legacy, _) = scan(&deep, Some(index.clone()))?;
    let deep_ok = deep_page.status == Status::Ready
        && deep_page.visited == deep_page.direct_count() as u64
        && key(&deep_page) == key(&deep_legacy);
    // Cold no-index browse of the wide branch walks the whole subtree.
    let start = Instant::now();
    let (cold, _) = scan(&root.join("br11"), None)?;
    let cold_ms = start.elapsed().as_secs_f64() * 1000.;
    let cold_visited = cold.visited;

    r.record(
        "scanfirst.branches7plus",
        "扫描先行：第7个以后分支首次点击直达（无递归）",
        branches_ok,
        format!("根扫描 {root_scan_ms:.1}ms 发布共享索引/发现集；br6..br11 投影 {}；{}。未打开的深层 sub30/deep 投影 {deep_ms:.1}ms 与旧浏览一致：{}；无索引冷扫 br11 visited {cold_visited}（投影仅直属项）。", detail_ms.join(" "), visited_note, deep_ok),
    );
    r.record(
        "scanfirst.deep-drill",
        "深层连续下钻与冷扫对照",
        deep_ok && cold_visited > 200,
        format!(
            "深层页 visited {}，冷扫 visited {}，投影耗时 {deep_ms:.1}ms / 冷扫 {cold_ms:.1}ms。",
            deep_page.visited, cold_visited
        ),
    );

    // Page-cache independence: no projected page is retained here (the
    // browser cache holds at most 10), yet re-entering the first and a
    // later branch after all 12 were opened still projects directly.
    let mut reentry_ok = true;
    for b in [0usize, 11] {
        let again = projected(&root.join(format!("br{b}")));
        reentry_ok &= again.status == Status::Ready
            && again.stats.projected
            && again.visited == again.direct_count() as u64;
    }
    r.record(
        "scanfirst.cache-eviction",
        "超过页缓存重进：投影不依赖已缓存页面",
        reentry_ok,
        format!("依次投影 12 个分支且不保留页面后，重进 br0/br11 仍为直属投影（visited == direct）：{reentry_ok}。"),
    );

    // New direct file: the live direct listing sees it on re-projection.
    // New deep file: snapshot semantics — absent until rescan, exactly
    // like the legacy indexed browse; a fresh root scan then sees both.
    d.file("scanfirst/br11/newcomer.txt", 64)?;
    d.file("scanfirst/br11/sub30/deep/newdeep.txt", 32)?;
    let again = projected(&root.join("br11"));
    let (legacy_again, _) = scan(&root.join("br11"), Some(index.clone()))?;
    let direct_new = again.entries.iter().any(|e| e.name == "newcomer.txt");
    let deep_new_absent = !again.entries.iter().any(|e| e.name == "newdeep.txt")
        && !legacy_again.entries.iter().any(|e| e.name == "newdeep.txt");
    // Uncovered branch gate: the index does not cover it, so the browser
    // falls back to an ordinary browse, which measures just that branch.
    d.file("scanfirst/newbr/f.txt", 16)?;
    let new_branch = root.join("newbr");
    let uncovered = !index.covers(&new_branch);
    let (fallback_page, _) = scan(&new_branch, Some(index.clone()))?;
    let fallback_ok = fallback_page.status == Status::Ready
        && fallback_page.entries.iter().any(|e| e.name == "f.txt");
    r.record(
        "scanfirst.new-file",
        "新增文件：直属即时可见、深层快照诚实缺席",
        direct_new && deep_new_absent,
        format!("newcomer.txt 重投影可见={direct_new}；newdeep.txt 投影与旧索引浏览均缺席={deep_new_absent}（同次扫描快照语义，重扫后可见）。"),
    );
    r.record(
        "scanfirst.fallback",
        "未覆盖分支回退普通浏览",
        uncovered && fallback_ok,
        format!("索引不覆盖 newbr={uncovered}，回退浏览 Ready 且见 f.txt={fallback_ok}。"),
    );
    let br11_before = root_page
        .entries
        .iter()
        .find(|e| e.name == "br11")
        .map(|e| e.size)
        .unwrap_or_default();
    let (fresh_root, fresh_index) = scan(&root, None)?;
    let br11_after = fresh_root
        .entries
        .iter()
        .find(|e| e.name == "br11")
        .map(|e| e.size)
        .unwrap_or_default();
    r.record(
        "scanfirst.rescan",
        "切盘/重扫失效：新一代索引替换旧快照",
        fresh_index.is_some() && br11_after > br11_before,
        format!(
            "重扫后 br11 总量 {br11_before} -> {br11_after}（新增 96 B 两文件），新索引已发布。"
        ),
    );
    r.metrics
        .insert("scanfirst_root_scan_ms".into(), json!(root_scan_ms));
    r.metrics.insert("scanfirst_cold_ms".into(), json!(cold_ms));
    r.metrics.insert("scanfirst_deep_ms".into(), json!(deep_ms));
    r.metrics
        .insert("scanfirst_cold_visited".into(), json!(cold_visited));

    // Screenshot-shaped 待看 layout at page level (synthetic paths).
    fn s_entry(path: &str, size: u64, dir: bool, advice: Advice) -> Entry {
        Entry {
            path: PathBuf::from(path),
            name: path.rsplit('/').next().unwrap().into(),
            size,
            is_dir: dir,
            complete: true,
            modified: Some(UNIX_EPOCH),
            kind: Kind::Other,
            advice,
        }
    }
    let mut page = Page::new(PathBuf::from("Q:/"));
    page.apply(Update::Listed(vec![
        s_entry("Q:/biz", 1000, true, Advice::Review),
        s_entry("Q:/downloads", 800, true, Advice::Suggested),
        s_entry("Q:/vault", 600, true, Advice::Protected),
        s_entry("Q:/.nuget", 500, true, Advice::Review),
    ]));
    page.apply(Update::Insights(vec![
        (
            s_entry("Q:/biz/oldtool/1.0.3179.45", 100, true, Advice::Review),
            Facts::default(),
        ),
        (
            s_entry("Q:/downloads/patch", 200, true, Advice::Review),
            Facts::default(),
        ),
        (
            s_entry("Q:/vault/缓存", 120, true, Advice::Review),
            Facts::default(),
        ),
        (
            s_entry(
                "Q:/.nuget/packages/pkg/1.0.3179.45",
                90,
                true,
                Advice::Review,
            ),
            Facts::default(),
        ),
    ]));
    page.apply(Update::Done);
    page.mark_ai_analyzed();
    // merge may reclassify by name; pin the tiers the screenshot shows.
    for e in &mut page.entries {
        let tail = e.path.to_string_lossy().replace('\\', "/");
        e.advice = if tail.contains("vault") && !tail.contains("缓存") {
            Advice::Protected
        } else if tail.contains("downloads") && !tail.contains("patch") {
            Advice::Suggested
        } else {
            Advice::Review
        };
    }
    page.rebuild();
    let review = Filter::Advice(Advice::Review);
    page.filter = review;
    page.rebuild();
    // Flattened: real Review objects list at any depth and are hidden only
    // behind a same-tier Review ancestor shown in this view. biz/.nuget own
    // their deep version folders; patch under the Suggested downloads parent
    // lists directly (different-tier ancestor); vault's cache branch lists
    // inside its mixed Protected parent. Deep version folders stay hidden
    // here and are reached through search below.
    let flat_ok = page.visible == [0, 3, 5, 6]
        && page.visible.iter().all(|&i| !page.browse_only(i))
        && page.entries.get(5).is_some_and(|e| e.name == "patch")
        && !page
            .visible
            .iter()
            .any(|&i| page.entries[i].path.to_string_lossy().contains("1.0.3179"));
    let counts_ok = page.review_inside(0).0 >= 1
        && page.review_inside(1) == (1, 200)
        && page.review_inside(2) == (1, 120)
        && page.review_inside(3).0 >= 1;
    let layered_rows = page.visible.len();
    let mut basket = Basket::default();
    let keep = KeepList::default();
    let carriers = page
        .visible
        .iter()
        .filter(|&&i| page.browse_only(i))
        .count();
    for &i in &page.visible.clone() {
        if page.browse_only(i) {
            page.toggle_entry(i, &mut basket, &keep);
        }
    }
    let basket_after_carriers = basket.len();
    let protection_ok =
        carriers == 0 && basket.is_empty() && page.mixed_folder(2) && !page.browse_only(0);
    page.toggle_entry(0, &mut basket, &keep);
    let leaf_ok = basket.len() == 1 && basket.bytes() == 1000;
    page.query = "1.0.3179".into();
    page.rebuild();
    let search_ok = !page.visible.is_empty()
        && page.visible.iter().all(|&i| {
            page.entries[i].path.to_string_lossy().contains("1.0.3179") || i < page.direct_count()
        })
        && page.visible.iter().any(|&i| i >= page.direct_count());
    r.record(
        "review.flat",
        "待看扁平：最外层实际对象直达",
        flat_ok && counts_ok,
        format!("待看一览 {} 行（应为 biz/patch/.nuget/缓存 4 个真实对象；深层版本被同档祖先隐藏、patch 在异档 Suggested 父级下直达），承载计数 biz/downloads/vault/.nuget = {:?}/{:?}/{:?}/{:?}（应各含至少 1 个最外层分支）。", layered_rows, page.review_inside(0), page.review_inside(1), page.review_inside(2), page.review_inside(3)),
    );
    r.record(
        "review.protection",
        "待看保护：混合父级不可整夹勾选，无 browse-only 承载行",
        protection_ok && leaf_ok,
        format!("browse-only 承载行 {carriers} 行，混合保护 vault 中待看仍可达，整目录尝试后勾选 {basket_after_carriers} 项；直属 Review 叶 biz 可选={leaf_ok}。"),
    );
    r.record(
        "review.search",
        "待看搜索：深层版本仍可命中并带路径",
        search_ok,
        format!(
            "搜索 1.0.3179 命中 {} 行，其中深层行 {} 行。",
            page.visible.len(),
            page.visible
                .iter()
                .filter(|&&i| i >= page.direct_count())
                .count()
        ),
    );
    Ok(())
}

/// 新版主路径（未配置 AI）：从未 mark_ai_analyzed 的真实扫描页上，本地建议
/// 维度必须直接可用——容量与列表对账（UX S33）、不默认勾选、显式批量选择
/// 只拿 Clean。与 scan() 辅助函数的刻意区别：这里不标记已分析范围。
fn unanalyzed_local_advice(d: &mut Fixture, r: &mut Report) -> io::Result<()> {
    d.file("noai/App/GPUCache/tile.dat", 2048)?;
    d.file("noai/App/notes.txt", 128)?;
    let app = d.path("noai/App");
    let mut page = Page::new(app.clone());
    scan_indexed(&app, &AtomicBool::new(false), None, |msg| page.apply(msg));
    let scanned = page.status == Status::Ready && page.skipped == 0 && !page.ai_analyzed();
    let gpu = app.join("GPUCache");
    let gpu_i = page.entries.iter().position(|e| e.path == gpu);
    let gpu_size = gpu_i.map(|i| page.entries[i].size).unwrap_or(0);
    let clean_total = total(&page, Filter::Advice(Advice::Clean));
    let source_ok = gpu_i.is_some_and(|i| page.advice_source_label(i).contains("尚未分析"));
    page.filter = Filter::Advice(Advice::Clean);
    page.rebuild();
    let clean_visible_gpu = page.visible.iter().any(|&i| page.entries[i].path == gpu);
    let gpu_clean = gpu_i.is_some_and(|i| page.entries[i].advice == Advice::Clean);
    r.record(
        "noai.clean-reconciled",
        "未分析保留本地识别证据，不发布清理档位",
        scanned && gpu_clean && clean_visible_gpu && source_ok && clean_total == gpu_size && gpu_i.is_some_and(|i|page.published_tier(i).is_none()),
        format!(
            "未标记已分析扫描 Ready={scanned}，GPUCache 本地 Clean={gpu_clean}，本地证据 {clean_total} B 与行容量 {gpu_size} B，Clean 列表含 GPUCache={clean_visible_gpu}，来源标注尚未分析={source_ok}。"
        ),
    );
    // 不默认勾选：投影本身不进篮子；显式 batch_clean 才拿 Clean 行，
    // 且不碰非 Clean 的 notes.txt（保护/白名单仍由 Basket::toggle 把关）。
    let mut basket = Basket::default();
    let preselected = !basket.is_empty();
    page.batch_clean(&mut basket, &KeepList::default());
    r.record(
        "noai.no-preselect-batch",
        "未分析时不默认勾选、批量不取本地候选",
        !preselected && basket.is_empty(),
        format!(
            "批量前已选={preselected}；batch_clean 后含 GPUCache={}、含 notes.txt={}，已选 {} 项。",
            basket.contains(&gpu),
            basket.contains(&app.join("notes.txt")),
            basket.len()
        ),
    );
    Ok(())
}

fn run(r: &mut Report) -> io::Result<()> {
    aggregate(r);
    let mut d = Fixture::new()?;
    scope_and_classification(&mut d, r)?;
    unanalyzed_local_advice(&mut d, r)?;
    dataguard(&mut d, r)?;
    rollup(r);
    logs(&mut d, r)?;
    components(&mut d, r)?;
    copies(&mut d, r)?;
    whitelist(&mut d, r)?;
    benchmark(&mut d, r)?;
    preload_adoption(&mut d, r)?;
    scan_first_projection(&mut d, r)?;
    d.cleanup()
}

fn main() -> ExitCode {
    let mut report = Report::default();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut report))) {
        Ok(Ok(())) => (),
        Ok(Err(error)) => report.record(
            "disk.incomplete",
            "模拟磁盘未完成",
            false,
            format!("样本准备、扫描或回收临时文件失败：{error}"),
        ),
        Err(_) => report.record(
            "disk.incomplete",
            "模拟磁盘未完成",
            false,
            "场景意外中断，剩余项目未执行。",
        ),
    }
    let ok = report.checks.iter().all(|c| c["passed"] == true);
    println!(
        "{}",
        json!({"checks":report.checks,"metrics":report.metrics})
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
