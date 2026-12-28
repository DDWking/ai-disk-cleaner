use super::*;
use dashao_huo::tr;
use gpui_kit::component::tooltip::Tooltip;

pub(crate) struct PurposeEdit {
    path: PathBuf,
    expected: Option<String>,
    field: Entity<InputState>,
    error: Option<String>,
    _events: Subscription,
}

fn known_label(title: &str, codex_git: bool) -> Option<&'static str> {
    if codex_git {
        return Some(tr!("Git 临时工作目录"));
    }
    Some(match title.to_ascii_lowercase().as_str() {
        "__pycache__" => tr!("Python 字节码缓存"),
        ".pytest_cache" => tr!("pytest 测试缓存"),
        ".mypy_cache" => tr!("mypy 类型检查缓存"),
        ".ruff_cache" => tr!("Ruff 代码检查缓存"),
        "npm-cache" => tr!("npm 包下载缓存"),
        "go-build" => tr!("Go 编译缓存"),
        "crashpad" => tr!("应用崩溃报告"),
        "startupcache" => tr!("浏览器启动缓存"),
        "target" | "build" | "dist" | "obj" | "out" | "debug" | "release" => {
            tr!("工程构建产物")
        }
        "gpucache" | "dawncache" => tr!("GPU 图形渲染缓存"),
        "shadercache" | "dxcache" | "glcache" | "d3dscache" => tr!("着色器编译缓存"),
        "code cache" => tr!("应用代码缓存"),
        "log" | "logs" => tr!("程序运行日志"),
        ".tmp" | "temp" | "tmp" => tr!("临时文件目录"),
        "cache" | "caches" | "cache2" | "cacheddata" | ".cache" | "offlinecache" => tr!("应用缓存"),
        "历史安装包" => tr!("历史安装包"),
        ".parcel-cache" | "nv_cache" => tr!("缓存与临时"),
        "emoji-resource" => tr!("表情资源目录"),
        "assets" => tr!("资源目录"),
        _ => return None,
    })
}

/// Labels proven by path structure itself. These outrank a generic AI or
/// local purpose (never a user's own manual label) so the list, the group
/// header and the detail panel describe the same thing.
fn structural_label(page: &Page, i: usize) -> Option<String> {
    let entry = page.entries.get(i)?;
    if !entry.is_dir {
        return None;
    }
    let name = entry.name.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "target" | "build" | "dist" | "obj" | "out" | "debug" | "release"
    ) {
        return Some(tr!("工程构建产物").into());
    }
    if name == "startupcache" {
        return Some(tr!("浏览器启动缓存").into());
    }
    if name == "cache"
        && entry
            .path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|p| p.eq_ignore_ascii_case("electron"))
    {
        return Some(tr!("Electron 下载缓存").into());
    }
    if name == "npm-cache"
        && entry.path.ancestors().any(|p| {
            p.file_name().is_some_and(|segment| {
                let segment = segment.to_string_lossy().to_ascii_lowercase();
                matches!(segment.as_str(), "updates" | "update" | "staging" | "stage")
                    || segment.starts_with("stage-")
            })
        })
    {
        return Some(tr!("更新暂存中的 npm 缓存").into());
    }
    None
}

pub(super) fn group_label(page: &Page, id: usize) -> String {
    let group = page.result_group(id).unwrap();
    if let Some(text) = structural_label(page, id) {
        return text;
    }
    if let Some(text) = &group.purpose {
        return text.clone();
    }
    if let Some(text) = known_label(&group.title, group.codex_git) {
        return text.into();
    }
    let kind = page.entries[id].kind;
    if kind != Kind::Other && group.members.iter().all(|&i| page.entries[i].kind == kind) {
        return kind.label().into();
    }
    let counts = group
        .members
        .iter()
        .try_fold((0u64, 0u64), |(files, dirs), &i| {
            let (f, d) = page.direct_counts(i)?;
            (f != u16::MAX && d != u16::MAX).then_some((files + u64::from(f), dirs + u64::from(d)))
        });
    match counts {
        Some((0, 0)) | None => group.context.as_ref().map_or_else(
            || tr!("{} 个目录 · {}", group.members.len(), bytes(group.bytes)),
            |s| tr!("位于 {}", s),
        ),
        Some((f, d)) => tr!("本层 {} 文件 · {} 子目录", f, d),
    }
}

// An inventory is a display fallback only, never an editable label or a recognition result.
pub(super) fn display_text(page: &Page, i: usize) -> String {
    if let Some(app) = page.python_env_owner(i) {
        return tr!("{} 的 Python 虚拟环境", app);
    }
    if let Some(text) = page.manual_purpose(i) {
        return text.to_owned();
    }
    if let Some(text) = structural_label(page, i) {
        return text;
    }
    if let Some((text, _)) = page.purpose(i) {
        return text.to_owned();
    }
    let entry = &page.entries[i];
    if entry.is_dir && entry.complete && entry.advice == Advice::Suggested {
        if let Some(text) = known_label(&entry.name, false).filter(|_| {
            matches!(
                entry.name.to_ascii_lowercase().as_str(),
                "emoji-resource" | "assets"
            )
        }) {
            return text.into();
        }
        if entry.kind == Kind::Other
            && let Some(parent) = page.folder_location(i)
        {
            return tr!("位于 {}", parent);
        }
    }
    if !entry.is_dir || entry.kind != Kind::Other {
        return entry.kind.label().to_owned();
    }
    let counts = page.direct_counts(i);
    if counts.is_none()
        && matches!(
            page.status,
            Status::Loading | Status::Measuring | Status::Analyzing
        )
    {
        return tr!("统计中").into();
    }
    if !entry.complete {
        return tr!("统计不完整").into();
    }
    if entry.is_dir {
        // Prefer the purpose of the largest identifiable child over a bare
        // inventory (\"本层 N 个文件\") whenever child evidence exists.
        let mut children: Vec<usize> = page
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.path.parent() == Some(entry.path.as_path()))
            .map(|(i, _)| i)
            .collect();
        children.sort_unstable_by(|&a, &b| {
            page.entries[b]
                .size
                .cmp(&page.entries[a].size)
                .then_with(|| page.entries[a].name.cmp(&page.entries[b].name))
        });
        for &child in children.iter().take(4) {
            let child_entry = &page.entries[child];
            let label = structural_label(page, child)
                .or_else(|| known_label(&child_entry.name, false).map(|text| text.to_owned()))
                .or_else(|| {
                    page.python_env_owner(child)
                        .map(|app| tr!("{} 的 Python 虚拟环境", app))
                })
                .or_else(|| page.purpose(child).map(|(text, _)| text.to_owned()))
                .or_else(|| {
                    (child_entry.kind != Kind::Other).then(|| child_entry.kind.label().to_owned())
                });
            if let Some(label) = label {
                return tr!("主要含 {} · {}", child_entry.name, label);
            }
        }
    }
    // The compact snapshot saturates each direct count independently at u16::MAX.
    let count = |n: u16| {
        if n == u16::MAX {
            format!("{n}+")
        } else {
            n.to_string()
        }
    };
    match counts {
        Some((0, 0)) if entry.size == 0 => tr!("空文件夹").into(),
        Some((0, 0)) | None => tr!("未标注用途").into(),
        Some((files, 0)) => tr!("本层 {} 个文件", count(files)),
        Some((0, dirs)) => tr!("本层 {} 个子目录", count(dirs)),
        Some((files, dirs)) => tr!("本层 {} 文件 · {} 子目录", count(files), count(dirs)),
    }
}

impl Browser {
    pub(super) fn can_edit_purpose(&self, i: usize) -> bool {
        self.page.status == Status::Ready
            && !self.page.sample()
            && self.keep_loaded
            && !self.keep_busy
            && !self.cleanup.executing()
            && self.ai.active.is_none()
            && self.page.entries.get(i).is_some_and(|e| {
                e.is_dir
                    && e.complete
                    && e.advice != Advice::Protected
                    && !self.keep.covers(&e.path)
            })
    }

    fn start_purpose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving_purpose || !self.can_edit_purpose(i) || self.panel != Some(Panel::Item(i)) {
            return;
        }
        let initial = self.page.purpose(i).map_or("", |p| p.0).to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(tr!("文件夹用途"))
        });
        let events = cx.subscribe(&field, move |this, input, event: &InputEvent, cx| {
            if this
                .purpose_edit
                .as_ref()
                .is_none_or(|edit| edit.field != input)
            {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => this.save_purpose(i, false, cx),
                InputEvent::Change => {
                    if let Some(edit) = &mut this.purpose_edit {
                        edit.error = None;
                    }
                    cx.notify();
                }
                _ => (),
            }
        });
        window.focus(&field.read(cx).focus_handle(cx), cx);
        self.purpose_edit = Some(PurposeEdit {
            path: self.page.entries[i].path.clone(),
            expected: self.page.manual_purpose(i).map(str::to_owned),
            field,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    fn save_purpose(&mut self, i: usize, reset: bool, cx: &mut Context<Self>) {
        if self.saving_purpose || !self.can_edit_purpose(i) || self.panel != Some(Panel::Item(i)) {
            return;
        }
        let Some(edit) = &self.purpose_edit else {
            return;
        };
        let item = self.page.entries[i].clone();
        if edit.path != item.path || (reset && edit.expected.is_none()) {
            return;
        }
        let expected = edit.expected.clone();
        let next = (!reset).then(|| edit.field.read(cx).value().trim().to_owned());
        let parent = self.page.path.clone();
        let field = edit.field.clone();
        self.saving_purpose = true;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            dashao_huo::legacy::save_correction(&item, expected.as_deref(), next.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving_purpose = false;
                let same = this
                    .purpose_edit
                    .as_ref()
                    .is_some_and(|edit| edit.field == field);
                match result {
                    Ok(labels) => {
                        if let Some(page) = std::iter::once(&mut this.page)
                            .chain(&mut this.cache)
                            .find(|page| page.path == parent && page.status == Status::Ready)
                        {
                            page.replace_labels(labels, &this.keep);
                        }
                        if same {
                            this.purpose_edit = None;
                            if this.panel.is_some() {
                                this.pending_focus = Some("purpose-edit");
                            } else {
                                window.focus(&this.focus, cx);
                            }
                        }
                        this.notify_briefly(
                            if reset {
                                tr!("已恢复自动识别")
                            } else {
                                tr!("用途已保存")
                            }
                            .into(),
                            cx,
                        );
                    }
                    Err(message) => {
                        if same && let Some(edit) = &mut this.purpose_edit {
                            edit.error = Some(message);
                        } else {
                            this.notify_briefly(message, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn purpose_panel(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let e = &self.page.entries[i];
        let editable = self.can_edit_purpose(i);
        let busy = self.saving_purpose;
        let root = column().flex_shrink_0().gap(px(5.));
        if editable
            && let Some(edit) = self
                .purpose_edit
                .as_ref()
                .filter(|edit| edit.path == e.path)
        {
            return root
                .child(Input::new(&edit.field).small().disabled(busy))
                .when_some(edit.error.clone(), |s, err| {
                    s.child(div().text_size(px(12.)).text_color(rgb(RUST)).child(err))
                })
                .child(
                    row()
                        .gap(px(4.))
                        .when(edit.expected.is_some() && !busy, |s| {
                            s.child(
                                self.btn("purpose-reset", tr!("恢复自动识别"), cx)
                                    .px(px(3.))
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(tr!("恢复自动识别"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_purpose(i, true, cx)
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .when(!busy, |s| {
                            s.child(
                                self.btn("purpose-cancel", tr!("取消修改"), cx)
                                    .child(icon(IconName::X, MUTED))
                                    .tooltip(|w, cx| Tooltip::new(tr!("取消修改")).build(w, cx))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.purpose_edit = None;
                                        if this.panel.is_some() {
                                            this.pending_focus = Some("purpose-edit");
                                        } else {
                                            w.focus(&this.focus, cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            self.btn(
                                "purpose-save",
                                if busy {
                                    tr!("保存中…")
                                } else {
                                    tr!("保存")
                                },
                                cx,
                            )
                            .bg(rgb(TINT))
                            .text_color(rgb(RUST))
                            .child(if busy {
                                tr!("保存中…")
                            } else {
                                tr!("保存")
                            })
                            .when(!busy, |s| {
                                s.on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_purpose(i, false, cx)
                                }))
                            }),
                        ),
                );
        }
        let purpose = self.page.purpose(i);
        root.child(
            row()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(display_text(&self.page, i)),
                )
                .when(editable && !busy, |s| {
                    s.child(
                        self.btn("purpose-edit", tr!("修改用途"), cx)
                            .flex_shrink_0()
                            .child(icon(IconName::Pencil, RUST))
                            .tooltip(|w, cx| Tooltip::new(tr!("修改用途")).build(w, cx))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.start_purpose(i, w, cx)),
                            ),
                    )
                }),
        )
        .when_some(purpose, |s, (_, source)| {
            s.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(source),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Advice, Kind, Page, Update, display_text, model};
    use dashao_huo::{insight::Facts, tr};
    use std::path::PathBuf;

    #[core::prelude::v1::test]
    fn file_purpose_distinguishes_backups_from_unclassified_files() {
        for (name, label) in [
            ("config.bak", tr!("备份或旧版本 · 建议保留")),
            ("setup.exe.OLD", tr!("备份或旧版本 · 建议保留")),
            ("catalog", Kind::Other.label()),
        ] {
            let mut page = Page::new("D:/sample".into());
            page.apply(Update::Listed(vec![model::Entry {
                name: name.into(),
                path: page.path.join(name),
                is_dir: false,
                size: 1,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            }]));
            assert_eq!(display_text(&page, 0), label);
        }
    }

    #[core::prelude::v1::test]
    fn python_runtimes_explain_ownership_and_resist_generic_ai_labels() {
        use dashao_huo::scan::scan_indexed;
        use std::{fs, path::Path, sync::atomic::AtomicBool};
        let base = std::env::temp_dir().join(format!("env-purpose-{}", std::process::id()));
        let area = base.join("AppData").join("Local");
        let app = area.join("ExampleTool");
        let project = base.join("project");
        let scan = |path: &Path| {
            let mut page = Page::new(path.to_owned());
            scan_indexed(path, &AtomicBool::new(false), None, |msg| page.apply(msg));
            page
        };
        fs::create_dir(&base).unwrap();
        for (parent, name, private) in [(&app, "VeNv", true), (&project, ".venv", false)] {
            let env = parent.join(name);
            let lib = env.join("Lib");
            let packages = lib.join("site-packages");
            let cache = packages.join("__pycache__");
            let scripts = env.join("Scripts");
            fs::create_dir_all(&scripts).unwrap();
            fs::create_dir_all(&cache).unwrap();
            let exe = scripts.join("python.exe");
            let cfg = env.join("pyvenv.cfg");
            let dep = cache.join("module.pyc");
            fs::write(&cfg, b"example").unwrap();
            fs::File::create(&dep)
                .unwrap()
                .set_len(9 * 1024 * 1024)
                .unwrap();
            fs::write(&exe, b"fixture").unwrap();
            let mut page = scan(parent);
            let inner = scan(&packages);
            let outer = private.then(|| scan(&area));
            fs::remove_file(&exe).unwrap();
            fs::remove_file(&dep).unwrap();
            fs::remove_file(&cfg).unwrap();
            for dir in [&cache, &packages, &lib, &scripts, &env, parent] {
                fs::remove_dir(dir).unwrap();
            }
            assert_eq!(page.entries.len(), 1);
            assert_eq!(inner.entries[0].advice, Advice::Protected);
            assert_eq!(page.entries[0].kind, Kind::Dev);
            let label = if private {
                tr!("{} 的 Python 虚拟环境", "ExampleTool")
            } else {
                tr!("Python 虚拟环境").to_owned()
            };
            assert_eq!(display_text(&page, 0), label);
            assert_eq!(
                page.entries[0].advice,
                if private {
                    Advice::Protected
                } else {
                    Advice::Review
                }
            );
            assert!(page.explanation(0).contains(if private {
                "无法启动"
            } else {
                "重建环境"
            }));
            if let Some(outer) = outer {
                let index = outer.entries.iter().position(|e| e.path == env).unwrap();
                assert_eq!(display_text(&outer, index), label);
                assert_eq!(outer.entries[index].advice, Advice::Protected);
                assert_eq!(model::classify(&dep, false, None).1, Advice::Protected);
            }
            page.identified(env.clone(), Kind::Dev.label().into());
            page.finish_batch();
            page.apply_recognition(&[(env, Default::default())].into(), &Default::default());
            assert_eq!(display_text(&page, 0), label);
            assert!(page.decision(0).is_none());
        }
        for dir in [&area, &base.join("AppData"), &base] {
            fs::remove_dir(dir).unwrap();
        }
    }

    #[core::prelude::v1::test]
    fn largest_identifiable_child_outranks_bare_inventory() {
        let root = PathBuf::from("D:/sample");
        let parent = root.join("unknown");
        let child = parent.join("__pycache__");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            model::Entry {
                name: "unknown".into(),
                path: parent.clone(),
                is_dir: true,
                size: 500,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            },
            model::Entry {
                name: "__pycache__".into(),
                path: child,
                is_dir: true,
                size: 400,
                complete: true,
                modified: None,
                kind: Kind::Dev,
                advice: Advice::Clean,
            },
        ]));
        page.apply(Update::Done);
        assert_eq!(
            display_text(&page, 0),
            tr!("主要含 {} · {}", "__pycache__", tr!("Python 字节码缓存"))
        );
    }

    #[core::prelude::v1::test]
    fn inventory_is_not_a_purpose_and_zero_bytes_need_not_mean_empty() {
        let mut page = Page::new("D:/sample".into());
        let entry = model::Entry {
            name: "unknown".into(),
            path: page.path.join("unknown"),
            is_dir: true,
            size: 0,
            complete: false,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        page.apply(Update::Listed(vec![entry.clone()]));
        assert_eq!(display_text(&page, 0), tr!("统计中"));
        page.apply(Update::Size(0, 0, true));
        let mut facts = Facts::default();
        facts.observe("empty.dat".as_ref(), false, None);
        facts.observe("child".as_ref(), true, None);
        page.apply(Update::Insights(vec![(entry.clone(), facts)]));
        page.apply(Update::Done);
        assert_eq!(
            display_text(&page, 0),
            tr!("本层 {} 文件 · {} 子目录", 1, 1)
        );
        assert_eq!(page.purpose(0), None);
        assert_eq!(page.purpose_counts(), (0, 0));
        page.apply(Update::Insights(vec![(entry, Facts::default())]));
        assert_eq!(display_text(&page, 0), tr!("空文件夹"));
        page.apply(Update::Size(0, 0, false));
        assert_eq!(display_text(&page, 0), tr!("统计不完整"));
    }
}
