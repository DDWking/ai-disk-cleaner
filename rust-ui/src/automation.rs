//! Opt-in developer command. TestAppContext supplies an in-memory window and a
//! fake HTTP client. No command channel, arbitrary input script or live drives.
use super::{Advice, Browser, Filter, Kind, Page, Panel, Status, TableRow, Update, launch, model};
use gpui_kit::{
    AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, base::Root, point, px, size,
};
use serde_json::{Value, json};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Instant,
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
    p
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
    browser.page.apply(Update::Listed(folders));
    browser.page.apply(Update::Insights(insights));
    browser.page.apply(Update::Done);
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
        let handle = app.open_window(size(px(1040.), px(640.)), |window, cx| {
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
    for (i, advice) in Advice::ALL.into_iter().enumerate() {
        s.click(55., 138. + 30. * i as f32);
        verify(s, Filter::Advice(advice), 2, 17 << i);
    }
    s.click(55., 69.);
    verify(s, Filter::All, 8, 255);
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        s.click(55., 296. + 30. * i as f32);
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

fn run() -> Value {
    let mut s = Session::new();
    let root = Path::new("<disk-A>");
    let child = root.join("Alpha").join("GPUCache");
    s.check(
        "ui.initial",
        "初始清理选择",
        "默认不勾选，显示 4 个直接子项",
        s.read(|v| v.basket.is_empty() && v.page.row_count() == 4),
    );
    s.click(60., 135.);
    let clean = Filter::Advice(Advice::Clean);
    let grouped = s.read(|v| {
        v.page.filter == clean
            && v.page.row_count() == 1
            && v.page.group_count() == 1
            && v.page.totals.get(&clean) == Some(&3072)
    });
    s.check(
        "ui.filter",
        "侧栏筛选和同名折叠",
        "点击可清理，两处 GPUCache 折叠为 1 行，合计 3072 B",
        grouped,
    );
    if grouped {
        s.keys("down enter");
    }
    let expanded =
        s.read(|v| v.page.row_count() == 3 && matches!(v.page.row_at(1), Some(TableRow::Child(_))));
    s.check(
        "ui.group",
        "展开同名组",
        "键盘展开后显示组头和 2 个子项",
        expanded,
    );
    if expanded {
        s.keys("down");
        if s.read(|v| {
            v.cursor_index()
                .and_then(|n| v.page.row_at(n))
                .and_then(TableRow::entry)
                .is_some_and(|i| v.page.entries[i].path == child)
                && v.cache.iter().any(|p| p.path == child)
        }) {
            s.keys("enter");
        }
    }
    let entered = s.read(|v| v.page.path == child && v.page.row_count() == 1);
    if entered {
        s.keys("backspace");
    }
    s.check(
        "ui.history",
        "进入深层子项后返回",
        "应回到原筛选页并保持折叠组展开，而非物理上级",
        entered
            && s.read(|v| {
                v.page.path == root
                    && v.page.filter == clean
                    && v.page.row_count() == 3
                    && v.history.is_empty()
            }),
    );
    s.click(55., 69.);
    s.click(710., 25.);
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
        s.click(if index == 1 { 301. } else { 230. }, 25.);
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
    s.click(976., 613.);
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
    json!({"checks":s.checks,"metrics":metrics})
}

#[cfg(test)]
mod tests {
    #[test]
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
