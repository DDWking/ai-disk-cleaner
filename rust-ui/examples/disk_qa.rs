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
    scan::{Index, Source, Update, scan_indexed},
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
        return Err(io::Error::other("样本目录未完整扫描"));
    }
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
    let mut facts = Facts::default();
    facts.observe(".git".as_ref(), true, None);
    root.apply(Update::Listed(vec![folder.clone(), outside]));
    root.apply(Update::Insights(vec![(folder, facts)]));
    root.apply(Update::Done);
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
    use dashao_huo::{ai::Decision, page::TableRow};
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
    for i in 1..page.entries.len() {
        page.decided(
            page.entries[i].path.clone(),
            Decision {
                purpose: "QA".into(),
                advice: Some(Advice::Suggested),
                ..Default::default()
            },
        );
    }
    page.filter = SUGGESTED;
    page.finish_batch();
    page.rebuild();
    let collapsed = page.row_count();
    let mut tiny = 0;
    let mut small = 0;
    let mut bytes = 0;
    let mut virtual_only = true;
    for n in (0..collapsed).rev() {
        match page.row_at(n).unwrap() {
            TableRow::Group(id) => {
                let g = page.result_group(id).unwrap();
                virtual_only &= g.copies.is_none()
                    && g.members
                        .iter()
                        .all(|&i| page.entries[i].advice == Advice::Suggested);
                bytes += g.bytes;
                assert!(page.toggle_group(n));
            }
            TableRow::Entry(i) => {
                let size = page.entries[i].size;
                bytes += size;
                tiny += usize::from(size == 72);
                small += usize::from(size < 1 << 20);
            }
            TableRow::MergeDivider => (),
            TableRow::Child(_) => unreachable!(),
        }
    }
    let paths: HashSet<_> = (0..page.row_count())
        .filter_map(|n| page.row_at(n)?.entry())
        .map(|i| page.entries[i].path.clone())
        .collect();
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
        "按来源折叠碎片",
        small == 0 && collapsed * 10 <= expected.len() && virtual_only,
        format!(
            "{} 项，折叠 {collapsed} 行，展开 {} 行，单列 72 B：{tiny}。",
            expected.len(),
            page.row_count()
        ),
    );
    r.record(
        "disk.trace",
        "展开路径与去重容量",
        paths == expected
            && page.visible.len() == expected.len()
            && page.visible.iter().collect::<HashSet<_>>().len() == expected.len()
            && bytes == total(&page, SUGGESTED),
        format!("可追溯 {} 项，{bytes} 字节。", paths.len()),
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
        ("aggregate_traced", paths.len()),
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
    // its 300 B remainder in Review. Visibility is unchanged (the Clean
    // Cache still covers node_modules outside search).
    r.record(
        "disk.scope",
        "父子跨建议页签不重复计字节，混合父级保留独立子项",
        clean_total == 450
            && suggested_total == 200
            && clean_visible.contains(&"Cache".to_owned())
            && clean_visible.contains(&"GPUCache".to_owned())
            && !suggested_visible.contains(&"node_modules".to_owned())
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

fn run(r: &mut Report) -> io::Result<()> {
    aggregate(r);
    let mut d = Fixture::new()?;
    scope_and_classification(&mut d, r)?;
    rollup(r);
    logs(&mut d, r)?;
    components(&mut d, r)?;
    copies(&mut d, r)?;
    whitelist(&mut d, r)?;
    benchmark(&mut d, r)?;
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
