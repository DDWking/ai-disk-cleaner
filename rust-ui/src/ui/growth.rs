//! 「最近增长」视图：只呈现 growth.rs 的持久对照快照，并把每项的变化
//! 交回真实文件浏览核实。视图本身不扫盘、不勾选、不删除。
use super::*;
use crate::growth::{ChangeKind, ChangeRow, GrowthCaliber, GrowthRowInput, GrowthScan, GrowthSort};
use dashao_huo::tr;
use std::path::{Path, PathBuf};

/// 扫描口径 → 增长口径。缓存/快照不是本轮实测，不参与基线推进。
fn caliber_of(source: dashao_huo::scan::Source) -> Option<GrowthCaliber> {
    match source {
        dashao_huo::scan::Source::Mft => Some(GrowthCaliber::Mft),
        dashao_huo::scan::Source::Directory | dashao_huo::scan::Source::Incremental => {
            Some(GrowthCaliber::Directory)
        }
        dashao_huo::scan::Source::Cached | dashao_huo::scan::Source::Snapshot => None,
    }
}

fn stamp(secs: u64) -> String {
    if secs == 0 {
        return "—".to_owned();
    }
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    chrono::DateTime::<chrono::Local>::from(time)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

fn folder_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

/// 盘根恒等比较（大小写/斜杠/`C:` 与 `C:\` 不敏感）。
fn same_root(stored: &str, root: &Path) -> bool {
    fn key(text: &str) -> String {
        let text = text.strip_prefix(r"\\?\").unwrap_or(text);
        let mut key = text
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        if key.len() == 2 && key.as_bytes()[1] == b':' {
            key.push('\\');
        }
        key
    }
    key(stored) == key(&root.to_string_lossy())
}

/// 「查看所在目录」的落点：该项当前仍是目录就进它本身，否则进父目录，
/// 再否则回盘根。实际跳转一律走 open_product_path（真实文件浏览）。
fn open_target(path: &str, root: &str) -> PathBuf {
    let target = PathBuf::from(path);
    if target.is_dir() {
        return target;
    }
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        return parent.to_path_buf();
    }
    PathBuf::from(root)
}

impl Browser {
    /// 盘根页一次真实扫描完成时捕获（pump_scan 的 ready 分支，见 growth-contract.md）。
    /// 内部全部门禁再验一遍：必须是盘根页、Ready、非样本、非投影、实测口径；
    /// 子页浏览与重复回放都由 growth.rs 的指纹/截断/口径门禁挡下。
    pub(crate) fn capture_growth_for(&mut self, path: &Path) {
        let captured = {
            let page = if self.page.path.as_path() == path {
                Some(&self.page)
            } else {
                self.cache.iter().find(|p| p.path.as_path() == path)
            };
            let Some(page) = page else {
                return;
            };
            if page.sample()
                || page.status != Status::Ready
                || page.path.parent().is_some()
                || page.stats.projected
            {
                return;
            }
            let Some(caliber) = caliber_of(page.stats.source) else {
                return;
            };
            let scan = GrowthScan {
                root: page.path.clone(),
                caliber,
                admin: self.prefs.admin,
                at: crate::growth::now_secs(),
                measured: true,
                projected: false,
                truncated: page.stats.truncated,
                rows: page
                    .entries
                    .iter()
                    .map(|entry| GrowthRowInput {
                        path: entry.path.clone(),
                        size: entry.size,
                        complete: entry.complete,
                        is_dir: entry.is_dir,
                    })
                    .collect(),
            };
            let evidence = crate::growth::ScanEvidence {
                // 卷身份只在本轮真实捕获时查一次；网络盘/不可用返回 None，
                // growth.rs 会安全退化（只建基线、不跨次比较）。
                volume: crate::growth::probe_volume_id(&page.path),
                skipped: page.skipped,
                fallback: page.stats.fallback.is_some(),
                cache_error: page.stats.cache_error,
                inside_application: page.stats.inside_application,
                // 页面深层行来自有界发现摘要，不能证明全盘深层都记录过。
                deep_complete: false,
            };
            (scan, evidence)
        };
        if self.page.path == path {
            // 标记本轮已捕获，避免用户打开增长视图时惰性兜底再次探测卷。
            let token = self.growth_lazy_token();
            self.growth.claim_lazy(&token);
        }
        self.growth
            .record_scan_with_evidence(captured.0, captured.1);
    }

    fn growth_lazy_token(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            self.page_id,
            self.page.path.display(),
            self.page.visited,
            self.page.entries.len(),
            self.page.stats.elapsed.as_millis()
        )
    }

    /// 惰性兜底：用户首次打开本页时，若当前页正是一次盘根实测完成页，
    /// 就地补捕获（覆盖启动已备页）。token 按页面代次去重，避免逐帧哈希整表；
    /// 真正的抗重复浏览由 growth.rs 指纹保证。
    fn capture_growth_lazy(&mut self) {
        if self.page.sample()
            || self.page.status != Status::Ready
            || self.page.path.parent().is_some()
        {
            return;
        }
        let token = self.growth_lazy_token();
        if self.growth.claim_lazy(&token) {
            let path = self.page.path.clone();
            self.capture_growth_for(&path);
        }
    }

    fn growth_open_button(
        &self,
        key: String,
        elem: (&'static str, usize),
        path: &str,
        root: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = tr!("查看所在目录：{}", path);
        let target = open_target(path, root);
        self.button(&key, elem, name, cx)
            .h(px(26.))
            .px(px(8.))
            .flex_shrink_0()
            .child(icon(IconName::FolderOpen, MUTED))
            .child(tr!("查看所在目录"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_product_path(target.clone(), cx);
            }))
    }

    fn growth_change_row(
        &self,
        change: &ChangeRow,
        section: &'static str,
        index: usize,
        root: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let (delta_text, delta_color) = match change.kind {
            ChangeKind::New => (
                tr!("基线未见 +{}", bytes(change.after.unwrap_or_default())),
                RUST,
            ),
            ChangeKind::Shrunk => (format!("-{}", bytes(change.delta.unsigned_abs())), 0x20805f),
            ChangeKind::Grown | ChangeKind::NotSeen => {
                (format!("+{}", bytes(change.delta.max(0) as u64)), RUST)
            }
            ChangeKind::FirstSeen => (bytes(change.after.unwrap_or_default()), MUTED),
            ChangeKind::Moved => (tr!("不计入合计").to_owned(), MUTED),
        };
        let meta = match change.kind {
            ChangeKind::New => tr!(
                "基线未见（新增或改名/移入） · 现在 {}",
                bytes(change.after.unwrap_or_default())
            ),
            ChangeKind::FirstSeen => tr!(
                "首次观察（上次未记录，不计入合计） · 现在 {}",
                bytes(change.after.unwrap_or_default())
            ),
            ChangeKind::Moved => match &change.renamed_from {
                Some(old) => tr!("疑似改名/移动（大小一致，不计入合计）：原路径 {}", old),
                None => tr!(
                    "疑似改名/移动（大小一致，不计入合计） · 现在 {}",
                    bytes(change.after.unwrap_or_default())
                ),
            },
            _ => match (change.before, change.after) {
                (Some(before), Some(after)) => tr!("{} → {}", bytes(before), bytes(after)),
                _ => change.kind.label().to_owned(),
            },
        };
        let name = folder_name(&change.path);
        let key = format!("growth-open-{section}-{index}");
        column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(LINE))
            .py(px(10.))
            .gap(px(3.))
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        label(name)
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(delta_color))
                            .child(delta_text),
                    ),
            )
            .child(label(meta).text_size(px(12.)).text_color(rgb(MUTED)))
            .child(
                label(display_path(Path::new(&change.path)))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED)),
            )
            .child(row().pt(px(3.)).child(self.growth_open_button(
                key,
                ("growth-open", index),
                &change.path,
                root,
                cx,
            )))
    }

    pub(super) fn render_growth(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.capture_growth_lazy();
        let root = self.current_drive_root();
        let caliber = caliber_of(self.page.stats.source);
        let admin = self.prefs.admin;
        let scope = self
            .growth
            .scope_for(root.as_deref(), caliber, admin)
            .filter(|scope| match root.as_deref() {
                Some(root) => same_root(&scope.root, root),
                None => true,
            });
        let summaries = self.growth.scope_summaries();
        let sort = self.growth.sort();
        let load_error = self.growth.load_error.clone();
        let persist_error = self.growth.persist_error.clone();

        let detail = |key: &'static str, value: String| {
            row()
                .h(px(36.))
                .gap(px(12.))
                .border_b_1()
                .border_color(rgb(LINE))
                .justify_between()
                .flex_shrink_0()
                .child(div().text_color(rgb(MUTED)).child(key))
                .child(label(value))
        };
        let privilege = |is_admin: bool| -> String {
            if is_admin {
                tr!("管理员运行").to_owned()
            } else {
                tr!("标准用户运行").to_owned()
            }
        };
        let note = |text: String| {
            div()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .flex_shrink_0()
                .child(text)
        };

        let mut body = column().p(px(18.)).gap(px(12.)).flex_shrink_0().min_w_0();
        body = body
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_shrink_0()
                    .child(tr!("最近增长")),
            )
            .child(note(
                tr!("比较同一磁盘两次真实扫描之间，哪些文件夹变大了。").to_owned(),
            ));
        if let Some(error) = &load_error {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(RUST))
                    .flex_shrink_0()
                    .child(error.clone()),
            );
        }
        if let Some(error) = &persist_error {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(RUST))
                    .flex_shrink_0()
                    .child(error.clone()),
            );
        }

        match &scope {
            None => {
                body = body
                    .child(
                        div()
                            .pt(px(6.))
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_shrink_0()
                            .child(tr!("尚未建立基线")),
                    )
                    .child(note(
                        tr!(
                            "已有文件过多、过旧都不会被算作新增：第一次扫描只记住大小，第二次真实扫描才会列出变化。"
                        )
                        .to_owned(),
                    ));
                if self.page.path.parent().is_some() && !self.page.sample() {
                    body = body.child(note(tr!(
                        "你现在位于文件夹页面（{}）。基线只在盘根页面的整盘扫描完成时建立。",
                        display_path(&self.page.path)
                    )));
                } else {
                    let current = root
                        .as_ref()
                        .map(|r| r.display().to_string())
                        .unwrap_or_else(|| tr!("当前磁盘").to_owned());
                    body = body.child(note(tr!(
                        "当前磁盘 {} 还没有基线。下一步：停留在盘根页面点「重新扫描」，等待扫描完成。",
                        current
                    )));
                }
                for (other_root, other_caliber, other_admin, at, _) in &summaries {
                    body = body.child(note(format!(
                        "{} · {} · {} · {}",
                        other_root,
                        other_caliber.label(),
                        privilege(*other_admin),
                        stamp(*at)
                    )));
                }
                body = body.child(note(
                    tr!("基线按磁盘与统计口径分开保存在本机，不上传路径。").to_owned(),
                ));
            }
            Some(scope) => {
                let caliber_text =
                    format!("{} · {}", scope.caliber.label(), privilege(scope.admin));
                match &scope.report {
                    None => {
                        body = body
                            .child(
                                div()
                                    .pt(px(6.))
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_shrink_0()
                                    .child(tr!("已建立基线")),
                            )
                            .child(detail(tr!("建立时间"), stamp(scope.baseline_at)))
                            .child(detail(tr!("统计口径"), caliber_text))
                            .child(detail(tr!("磁盘范围"), scope.root.clone()))
                            .child(detail(
                                tr!("已记录文件夹"),
                                tr!("{} 个", scope.baseline_count()),
                            ));
                        if scope.baseline_truncated {
                            body = body.child(note(tr!(
                                "文件夹过多，基线仅保留最大的 8192 个文件夹；未记载的文件夹下次只列为首次观察，不计入增长合计。"
                            ).to_owned()));
                        } else if !scope.baseline_direct_complete {
                            body = body.child(note(tr!(
                                "建立该基线时扫描未完整覆盖（有跳过、回退或旧格式基线）：未记载的文件夹下次只列为「首次观察」，不计入增长合计；两边都已记录的文件夹仍照常比较。"
                            ).to_owned()));
                        }
                        if scope.volume.is_none() {
                            body = body.child(note(tr!(
                                "无法确认磁盘卷身份（网络盘、卷信息不可用或无卷标识的旧基线）：每轮只记录基线，不做跨次比较，避免同盘符换卷误算增长。"
                            ).to_owned()));
                        }
                        if !scope.baseline_deep_complete && !scope.baseline_truncated {
                            body = body.child(note(tr!(
                                "深层文件夹只按页面可见摘要记录，并不完整；上次未列出的深层文件夹下次只列为「首次观察」，不计入增长合计。"
                            ).to_owned()));
                        }
                        if scope.partial_at.is_some_and(|at| at > scope.baseline_at) {
                            body = body.child(note(
                                tr!("最近一次扫描未完整完成，未更新基线，也未生成对照。")
                                    .to_owned(),
                            ));
                        }
                        body = body.child(note(
                            tr!(
                                "下一步：再完成一次真实扫描（盘根页面点「重新扫描」并等待完成），这里会列出增长最多与已经变小的文件夹。"
                            )
                            .to_owned(),
                        ));
                    }
                    Some(report) => {
                        body = body
                            .child(detail(tr!("上次扫描"), stamp(report.from_at)))
                            .child(detail(tr!("本次扫描"), stamp(report.to_at)))
                            .child(detail(tr!("统计口径"), caliber_text))
                            .child(detail(tr!("磁盘范围"), scope.root.clone()));
                        if report.baseline_truncated {
                            body = body.child(note(tr!(
                                "上次基线仅记录最大的 8192 个文件夹：当时未记载的文件夹只列为「首次观察」，不计入增长合计。"
                            ).to_owned()));
                        } else if report.baseline_incomplete {
                            body = body.child(note(tr!(
                                "上次扫描未完整覆盖（有跳过、回退、旧格式基线或深层未记录）：当时未记载的文件夹只列为「首次观察」，不计入增长合计；两边都已记录的完整文件夹仍照常比较。"
                            ).to_owned()));
                        }
                        if report.current_truncated {
                            body = body.child(note(tr!(
                                "本次基线同样只记录最大的 8192 个文件夹，后续对照会继续按此口径标注。"
                            ).to_owned()));
                        } else if report.current_incomplete {
                            body = body.child(note(tr!(
                                "本次扫描未完整覆盖（有跳过或回退项）：变化只对两边都完整记录的文件夹计算，合计可能不完整。"
                            ).to_owned()));
                        }
                        if report.baseline_deep_incomplete && !report.first_seen.is_empty() {
                            body = body.child(note(tr!(
                                "深层文件夹只按页面可见摘要记录：上次未列出的深层文件夹只列为「首次观察」，不计入增长合计。"
                            ).to_owned()));
                        }
                        body = body.child(detail(
                            tr!("变大合计（仅下方展示行）"),
                            format!("+{}", bytes(report.growth_total)),
                        ));
                        if report.shrink_total > 0 {
                            body = body.child(detail(
                                tr!("变小合计（仅下方展示行）"),
                                format!("-{}", bytes(report.shrink_total)),
                            ));
                        }
                        let new_count = report
                            .growth
                            .iter()
                            .filter(|r| r.kind == ChangeKind::New)
                            .count();
                        if new_count > 0 {
                            body = body.child(detail(
                                tr!("基线未见（新增或改名/移入）"),
                                tr!("{} 个", new_count),
                            ));
                        }
                        if report.growth_truncated || report.shrunk_truncated {
                            body = body.child(note(tr!(
                                "变化行超过展示上限：只列出变化最大的部分，合计只相加下方已展示的行。"
                            ).to_owned()));
                        }
                        body = body.child(note(tr!(
                            "变大/变小合计只相加下方互不重叠的展示行（同一文件夹不会与其子文件夹重复计入）；首次观察、疑似移动与本次未见均不计入合计。"
                        ).to_owned()));

                        let sort_button =
                            |key: &'static str,
                             label_text: &'static str,
                             value: GrowthSort,
                             active: bool,
                             cx: &mut Context<Self>| {
                                self.btn(key, label_text, cx)
                                    .flex_shrink_0()
                                    .when(active, |s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.growth.set_sort(value);
                                        cx.notify();
                                    }))
                            };
                        body = body.child(
                            row()
                                .gap(px(6.))
                                .items_center()
                                .flex_shrink_0()
                                .pt(px(4.))
                                .child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .flex_shrink_0()
                                        .child(tr!("排序")),
                                )
                                .child(sort_button(
                                    "growth-sort-delta",
                                    tr!("按增量"),
                                    GrowthSort::Delta,
                                    sort == GrowthSort::Delta,
                                    cx,
                                ))
                                .child(sort_button(
                                    "growth-sort-size",
                                    tr!("按当前大小"),
                                    GrowthSort::Size,
                                    sort == GrowthSort::Size,
                                    cx,
                                ))
                                .child(sort_button(
                                    "growth-sort-name",
                                    tr!("按名称"),
                                    GrowthSort::Name,
                                    sort == GrowthSort::Name,
                                    cx,
                                )),
                        );

                        let mut grown = report.growth.clone();
                        let mut shrunk = report.shrunk.clone();
                        let mut first_seen = report.first_seen.clone();
                        let mut moved = report.moved.clone();
                        match sort {
                            GrowthSort::Delta => {}
                            GrowthSort::Size => {
                                grown.sort_by(|a, b| {
                                    b.after.cmp(&a.after).then_with(|| b.delta.cmp(&a.delta))
                                });
                                shrunk.sort_by(|a, b| {
                                    b.after.cmp(&a.after).then_with(|| a.delta.cmp(&b.delta))
                                });
                                first_seen.sort_by(|a, b| {
                                    b.after.cmp(&a.after).then_with(|| a.path.cmp(&b.path))
                                });
                                moved.sort_by(|a, b| {
                                    b.after.cmp(&a.after).then_with(|| a.path.cmp(&b.path))
                                });
                            }
                            GrowthSort::Name => {
                                grown.sort_by(|a, b| a.path.cmp(&b.path));
                                shrunk.sort_by(|a, b| a.path.cmp(&b.path));
                                first_seen.sort_by(|a, b| a.path.cmp(&b.path));
                                moved.sort_by(|a, b| a.path.cmp(&b.path));
                            }
                        }

                        if grown.is_empty()
                            && shrunk.is_empty()
                            && first_seen.is_empty()
                            && moved.is_empty()
                            && report.not_seen.is_empty()
                        {
                            body = body.child(note(
                                tr!("两次扫描之间，没有文件夹出现 1 MiB 以上的变化。").to_owned(),
                            ));
                        } else {
                            if !grown.is_empty() || !shrunk.is_empty() {
                                body = body.child(heading(tr!("增长最多")));
                                if grown.is_empty() {
                                    body = body.child(note(
                                        tr!("两次扫描之间，没有文件夹出现 1 MiB 以上的增长。")
                                            .to_owned(),
                                    ));
                                }
                                for (index, row) in grown.iter().enumerate() {
                                    body = body.child(self.growth_change_row(
                                        row,
                                        "up",
                                        index,
                                        &scope.root,
                                        cx,
                                    ));
                                }
                                if !shrunk.is_empty() {
                                    body = body.child(heading(tr!("已经变小")));
                                    for (index, row) in shrunk.iter().enumerate() {
                                        body = body.child(self.growth_change_row(
                                            row,
                                            "down",
                                            index,
                                            &scope.root,
                                            cx,
                                        ));
                                    }
                                }
                            }
                            if !first_seen.is_empty() {
                                body = body.child(heading(tr!("首次观察（上次未记录）")));
                                body = body.child(note(
                                    tr!("证据不足，无法证明是新增：这些文件夹不计入增长合计。")
                                        .to_owned(),
                                ));
                                for (index, row) in first_seen.iter().enumerate() {
                                    body = body.child(self.growth_change_row(
                                        row,
                                        "first",
                                        index,
                                        &scope.root,
                                        cx,
                                    ));
                                }
                            }
                            if !moved.is_empty() {
                                body = body.child(heading(tr!("疑似改名或移动")));
                                body = body.child(note(tr!(
                                    "旧路径本次未见、新路径大小一致：按疑似改名/移动列出，不计入增长合计。"
                                ).to_owned()));
                                for (index, row) in moved.iter().enumerate() {
                                    body = body.child(self.growth_change_row(
                                        row,
                                        "moved",
                                        index,
                                        &scope.root,
                                        cx,
                                    ));
                                }
                            }
                        }

                        if !report.not_seen.is_empty() {
                            body = body
                                .child(
                                    div()
                                        .pt(px(10.))
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .flex_shrink_0()
                                        .child(tr!(
                                            "本次未见 {} 个文件夹",
                                            report.not_seen.len()
                                        )),
                                )
                                .child(note(
                                    tr!(
                                        "这些文件夹本次没有被完整统计：可能已删除或改名，也可能访问受限或未纳入本轮汇总，因此不计入减少。"
                                    )
                                    .to_owned(),
                                ));
                            for (index, path) in report.not_seen.iter().enumerate() {
                                let key = format!("growth-open-missing-{index}");
                                body = body.child(
                                    column()
                                        .w_full()
                                        .min_w_0()
                                        .flex_shrink_0()
                                        .border_b_1()
                                        .border_color(rgb(LINE))
                                        .py(px(8.))
                                        .gap(px(3.))
                                        .child(
                                            label(display_path(Path::new(path))).text_size(px(12.)),
                                        )
                                        .child(self.growth_open_button(
                                            key,
                                            ("growth-open-missing", index),
                                            path,
                                            &scope.root,
                                            cx,
                                        )),
                                );
                            }
                        }
                    }
                }
            }
        }

        body = body.child(
            div()
                .pt(px(10.))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .flex_shrink_0()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(tr!(
                    "这是两次扫描间的逻辑体积变化，不是进程实时监控；删除后能释放多少以实际回收为准。这里不会自动勾选或删除任何文件，基线只保存在本机，不上传路径。"
                )),
        );

        column()
            .id("growth")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }
}
