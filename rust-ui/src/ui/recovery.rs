//! 回收记录与应用内还原界面（GPUI）。渲染入口由 `ui.rs` 按主模式分发，
//! 见 `dist/verify/product-v2/recovery-contract.md` 的接线约定。
use super::*;
use crate::recovery::{
    Availability, ConfirmTarget, LiveItem, LiveLoad, NewRecord, RecoveryFilter, RestoreRequest,
    enumerate_bin, fmt_time, journal_path, load_journal, now_unix, parent_is_real_dir, path_exists,
    restore_blocking,
};
use dashao_huo::{model, scan, tr};
use gpui_kit::component::tooltip::Tooltip;

const SYSTEM_DISPLAY_CAP: usize = 200;

/// 应用记录行的状态文案。还原被拒绝后若快照里仍是旧的「可恢复」，
/// 只要该行还带着拒绝原因就不显示矛盾的绿色可恢复文案（等用户刷新）。
fn record_status_line(
    restored: bool,
    restored_at: Option<i64>,
    loading: bool,
    failed: Option<&str>,
    status: Option<Availability>,
    row_error: bool,
) -> Option<(u32, String)> {
    if restored {
        Some((
            0x158365,
            tr!(
                "已还原 · {}",
                restored_at.map(fmt_time).unwrap_or_else(|| "—".into())
            ),
        ))
    } else if loading {
        Some((MUTED, tr!("正在核对回收站…").into()))
    } else if let Some(message) = failed {
        Some((RUST, format!("{} · {}", tr!("未能核对回收站"), message)))
    } else {
        match status {
            Some(Availability::Available) if row_error => None,
            Some(Availability::Available) => {
                Some((0x158365, tr!("仍可恢复，还原位置暂无同名项目").into()))
            }
            Some(Availability::DestinationHere) => Some((
                ORANGE,
                tr!("原位置已有同名项目，不能直接还原（不会覆盖）").into(),
            )),
            Some(Availability::ParentGone) => {
                Some((RUST, tr!("原文件夹已不存在，无法应用内还原").into()))
            }
            Some(Availability::Ambiguous) => {
                Some((RUST, tr!("回收站中有多个同名项目，无法安全区分").into()))
            }
            Some(Availability::Unverified) => Some((
                ORANGE,
                tr!("无法安全确认回收站中的同一项，未自动还原；请打开系统回收站核对").into(),
            )),
            Some(Availability::Gone) => Some((
                MUTED,
                tr!("已不在回收站（可能已清空，或已在系统中还原）").into(),
            )),
            _ => Some((MUTED, tr!("尚未核对").into())),
        }
    }
}

/// 系统回收站行的状态文案。与 `record_status_line` 同一口径：
/// 还原拒绝后若仍有旧可恢复状态，带拒绝原因的行不显示绿色可恢复文案。
fn system_status_line(
    item: &LiveItem,
    has_original: bool,
    row_error: bool,
) -> Option<(u32, String)> {
    if !has_original {
        Some((MUTED, tr!("无法确认原路径，仅可在系统回收站处理").into()))
    } else if item.payload.is_none() {
        Some((
            ORANGE,
            tr!("无法安全确认回收站中的同一项，未自动还原；请打开系统回收站核对").into(),
        ))
    } else if item.dest_exists {
        Some((
            ORANGE,
            tr!("原位置已有同名项目，不能直接还原（不会覆盖）").into(),
        ))
    } else if !item.parent_real {
        Some((RUST, tr!("原文件夹已不存在，无法应用内还原").into()))
    } else if row_error {
        None
    } else {
        Some((0x158365, tr!("仍可恢复，还原位置暂无同名项目").into()))
    }
}

fn can_restore_record(
    busy: bool,
    loading: bool,
    failed: bool,
    restored: bool,
    status: Option<Availability>,
    row_error: bool,
) -> bool {
    !busy
        && !loading
        && !failed
        && !restored
        && !row_error
        && status == Some(Availability::Available)
}

fn can_restore_system(
    busy: bool,
    loading: bool,
    row_error: bool,
    has_original: bool,
    has_payload: bool,
    dest_exists: bool,
    parent_real: bool,
) -> bool {
    !busy && !loading && !row_error && has_original && has_payload && !dest_exists && parent_real
}

impl Browser {
    /// 清理开始时由 `cleanup::begin_cleanup` 调用（仅真正执行回收时）：
    /// 启动本批开始前回收站承载路径基线快照并交给状态保存。工作线程会
    /// 先等快照枚举完成，吸收记录时只用操作前后差集中的新增项绑定。
    pub(crate) fn recovery_start_cleanup_baseline(&mut self) -> crate::recovery::BaselineSnapshot {
        let snapshot = crate::recovery::BaselineSnapshot::start();
        self.recovery.begin_cleanup_batch(snapshot.clone());
        snapshot
    }

    /// 清理执行完成后由 `cleanup::finish_cleanup` 调用：把已确认回收的项
    /// 写入本机记录并刷新指纹（异步枚举）。不主动执行任何回收/还原。
    pub(crate) fn recovery_absorb_recycled(
        &mut self,
        recycled: Vec<NewRecord>,
        cx: &mut Context<Self>,
    ) {
        if recycled.is_empty() {
            self.recovery.discard_cleanup_baseline();
            return;
        }
        // 记录文件只在首次使用时同步读取一次（≤500 条、本地小文件），
        // 避免异步加载在途时先落盘覆盖旧记录。读取失败不覆盖原文件。
        if !self.recovery.journal_loaded && !self.recovery_load_journal() {
            self.recovery.discard_cleanup_baseline();
            self.recovery.notice =
                Some(tr!("回收记录文件无法读取，本次回收未写入记录，原文件已保留。").into());
            cx.notify();
            return;
        }
        self.recovery.absorb(recycled);
        self.recovery.recompute_statuses();
        self.recovery_refresh(cx);
        cx.notify();
    }

    fn recovery_load_journal(&mut self) -> bool {
        self.recovery.journal_loaded = true;
        match journal_path().and_then(|p| load_journal(&p)) {
            Ok(records) => {
                self.recovery.records = records;
                self.recovery.load_error = None;
                self.recovery.recompute_statuses();
                true
            }
            Err(message) => {
                self.recovery.load_error = Some(message);
                false
            }
        }
    }

    /// 重新读取回收站。`clear_errors=false` 用于还原失败后的内部重核，
    /// 保留逐行拒绝原因直到用户手动刷新。
    fn recovery_refresh_with(&mut self, cx: &mut Context<Self>, clear_errors: bool) {
        let generation = self.recovery.next_generation();
        self.recovery.live = LiveLoad::Loading;
        self.recovery.confirming = None;
        if clear_errors {
            self.recovery.errors.clear();
        }
        let job = cx
            .background_executor()
            .spawn(async move { enumerate_bin() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.recovery.generation() != generation {
                    return;
                }
                match result {
                    Ok(mut items) => {
                        for item in &mut items {
                            if let Some(path) = item.original_path() {
                                item.dest_exists = path_exists(&path);
                                item.parent_real = path.parent().is_some_and(parent_is_real_dir);
                            }
                        }
                        this.recovery.apply_fingerprints(&items);
                        this.recovery.live = LiveLoad::Ready(items);
                    }
                    Err(message) => {
                        this.recovery.live = LiveLoad::Failed(message);
                        this.recovery.statuses.clear();
                    }
                }
                this.recovery.recompute_statuses();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn recovery_refresh(&mut self, cx: &mut Context<Self>) {
        self.recovery_refresh_with(cx, true);
    }

    /// 与本次还原目标指向同一回收项的相关行（应用记录 ↔ 系统回收站项）。
    /// 非确定性失败时把它们一并标记为同一拒绝原因，避免相关行仍显示
    /// 「仍可恢复」并保留可用按钮；刷新会清掉这些原因重新核验。
    fn recovery_related_target_keys(&self, target: &ConfirmTarget) -> Vec<String> {
        let mut keys = Vec::new();
        match target {
            ConfirmTarget::Record(id) => {
                let Some(record) = self.recovery.records.iter().find(|r| &r.id == id) else {
                    return keys;
                };
                let Some(bin_path) = record.bin_path.as_deref() else {
                    return keys;
                };
                let want = crate::recovery::folder_key(std::path::Path::new(bin_path));
                for item in self.recovery.live_items() {
                    if item.payload.as_deref().is_some_and(|p| {
                        crate::recovery::folder_key(std::path::Path::new(p)) == want
                    }) {
                        let key = ConfirmTarget::System(item.system_key()).key();
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
            }
            ConfirmTarget::System(key) => {
                let Some(payload) = key.payload.as_deref() else {
                    return keys;
                };
                for record in &self.recovery.records {
                    if record.restored() {
                        continue;
                    }
                    if record.bin_path.as_deref().is_some_and(|p| {
                        crate::recovery::folder_key(std::path::Path::new(p)) == payload
                    }) {
                        keys.push(ConfirmTarget::Record(record.id.clone()).key());
                    }
                }
            }
        }
        keys
    }

    fn recovery_start_restore(
        &mut self,
        target: ConfirmTarget,
        request: RestoreRequest,
        original_path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.recovery.busy || self.cleanup.executing() {
            return;
        }
        let key = target.key();
        self.recovery.busy = true;
        self.recovery.confirming = None;
        self.recovery.errors.remove(&key);
        self.recovery.notice = None;
        let done_key = key.clone();
        let done_target = target.clone();
        let done_path = original_path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { restore_blocking(&request) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.recovery.busy = false;
                this.recovery.confirming = None;
                match result {
                    Ok(()) => {
                        if let ConfirmTarget::Record(id) = &done_target {
                            if let Some(record) =
                                this.recovery.records.iter_mut().find(|r| &r.id == id)
                            {
                                record.restored_at = Some(now_unix());
                            }
                            this.recovery.persist();
                        }
                        this.recovery.notice = Some(tr!("已还原到原位置：{}", done_path.display()));
                        // 扫描数据立即跟上还原结果，不留「已成功但列表没变」。
                        this.indexes.changed(&done_path);
                        this.suggestions.invalidate(&done_path);
                        this.tours.remove(&this.tour_drive_root(&done_path));
                        this.ai.invalidate(&done_path);
                        this.basket.invalidate(&done_path);
                        for page in &this.cache {
                            if scan::overlaps(&page.path, &done_path) {
                                this.scans.cancel(&page.path);
                            }
                        }
                        this.cache.retain(|p| !scan::overlaps(&p.path, &done_path));
                        this.drop_preloads_overlapping(&done_path);
                        let overlaps_page = scan::overlaps(&this.page.path, &done_path);
                        this.recovery.live = LiveLoad::NotLoaded;
                        this.recovery_refresh(cx);
                        if overlaps_page {
                            let current = this.page.path.clone();
                            this.visit(current, window, cx);
                            return;
                        }
                    }
                    Err(error) => {
                        // 让还原前启动的异步枚举回调失效，避免旧快照覆盖
                        // 本次实际核验出的冲突/缺失状态。
                        this.recovery.next_generation();
                        let message = error.message();
                        this.recovery.errors.insert(done_key, message.clone());
                        this.recovery.notice = Some(message.clone());
                        let related = if error.blocks_related_restore() {
                            this.recovery_related_target_keys(&done_target)
                        } else {
                            Vec::new()
                        };
                        let needs_reload = this.recovery.reconcile_restore_failure(
                            &done_target,
                            &done_path,
                            &error,
                        );
                        for key in related {
                            this.recovery
                                .errors
                                .entry(key)
                                .or_insert_with(|| message.clone());
                        }
                        if needs_reload {
                            // 快照当时不是 Ready（例如旧刷新被上面作废）：
                            // 只重读一次，保留拒绝原因。
                            this.recovery_refresh_with(cx, false);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_recovery(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.recovery.journal_loaded {
            self.recovery_load_journal();
        }
        if matches!(self.recovery.live, LiveLoad::NotLoaded) {
            self.recovery_refresh(cx);
        }
        let records = self.recovery.records.clone();
        let statuses = self.recovery.statuses.clone();
        let items: Vec<LiveItem> = self.recovery.live_items().to_vec();
        let confirming = self.recovery.confirming.clone();
        let busy = self.recovery.busy;
        let errors = self.recovery.errors.clone();
        let filter = self.recovery.filter;
        let show_app = matches!(filter, RecoveryFilter::All | RecoveryFilter::AppOnly);
        let show_system = matches!(filter, RecoveryFilter::All | RecoveryFilter::SystemOnly);
        let loading = matches!(self.recovery.live, LiveLoad::Loading);
        let failed = match &self.recovery.live {
            LiveLoad::Failed(message) => Some(message.clone()),
            _ => None,
        };
        let drive = self
            .current_drive_root()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "—".into());

        let chip = |this: &Self,
                    id: &'static str,
                    text: &'static str,
                    active: bool,
                    cx: &mut Context<Self>| {
            let value = match id {
                "recovery-filter-app" => RecoveryFilter::AppOnly,
                "recovery-filter-system" => RecoveryFilter::SystemOnly,
                _ => RecoveryFilter::All,
            };
            this.wired(
                id,
                row()
                    .id(id)
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .when(active, |s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
                    .when(!active, |s| s.hover(|s| s.bg(rgb(LIGHT.control_hover)))),
                text,
                cx,
            )
            .when(!active, |s| {
                s.on_click(cx.listener(move |this, _, _, cx| {
                    this.recovery.filter = value;
                    cx.notify();
                }))
            })
            .child(text)
        };

        let mut body = column()
            .id("recovery-body")
            .p(px(20.))
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("回收记录")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(tr!(
                        "这里显示本应用经你确认回收过的项目，以及系统回收站现有内容。还原只回到原位置、一次一项；原位置已有同名项目时不会覆盖。记录仅保存在本机。"
                    )),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(chip(
                        self,
                        "recovery-filter-all",
                        tr!("全部"),
                        filter == RecoveryFilter::All,
                        cx,
                    ))
                    .child(chip(
                        self,
                        "recovery-filter-app",
                        tr!("本应用记录"),
                        filter == RecoveryFilter::AppOnly,
                        cx,
                    ))
                    .child(chip(
                        self,
                        "recovery-filter-system",
                        tr!("系统回收站"),
                        filter == RecoveryFilter::SystemOnly,
                        cx,
                    ))
                    .child(
                        self.btn(
                            "recovery-refresh",
                            if loading { tr!("读取中") } else { tr!("刷新列表") },
                            cx,
                        )
                        .when(loading, |s| s.opacity(0.45))
                        .child(icon(IconName::RefreshCw, MUTED))
                        .child(if loading { tr!("读取中") } else { tr!("刷新列表") })
                        .when(!loading, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| {
                                if matches!(this.recovery.live, LiveLoad::Loading) {
                                    return;
                                }
                                this.recovery.notice = None;
                                this.recovery_refresh(cx);
                            }))
                        }),
                    )
                    .child(
                        self.btn("recovery-open-bin", tr!("打开系统回收站"), cx)
                            .child(icon(IconName::Trash, MUTED))
                            .child(tr!("打开系统回收站"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.explore(None, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "{} · {}",
                        tr!("当前磁盘 {}", drive),
                        match &self.recovery.live {
                            LiveLoad::Ready(items) => tr!("系统回收站共 {} 项", items.len()),
                            LiveLoad::Loading => tr!("正在读取系统回收站…").into(),
                            LiveLoad::Failed(_) => {
                                tr!("系统回收站未能读取，可打开系统回收站处理").into()
                            }
                            LiveLoad::NotLoaded => tr!("尚未读取系统回收站").into(),
                        }
                    )),
            );
        if let Some(message) = self.recovery.load_error.clone() {
            body = body.child(div().text_color(rgb(RUST)).child(message));
        }
        if let Some(message) = self.recovery.save_error.clone() {
            body = body.child(
                div()
                    .text_color(rgb(RUST))
                    .child(tr!("回收记录未保存到本机（重启后可能不可见）：{}", message)),
            );
        }
        if let Some(message) = &self.recovery.notice {
            body = body.child(
                div()
                    .rounded(px(6.))
                    .p(px(8.))
                    .bg(rgb(TINT))
                    .text_color(rgb(RUST))
                    .child(message.clone()),
            );
        }
        if let Some(message) = &failed {
            body = body.child(div().text_color(rgb(RUST)).child(tr!(
                "无法核对系统回收站：{}。可打开系统回收站处理。",
                message
            )));
        }

        if show_app {
            body = body.child(
                div()
                    .pt(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("本应用回收记录（{} 项）", records.len())),
            );
            if self.recovery.journal_loaded && records.is_empty() {
                body = body.child(div().text_color(rgb(MUTED)).child(tr!(
                    "还没有本应用回收记录。经你确认移入回收站的项目会显示在这里。"
                )));
            }
            body = body.children(records.iter().enumerate().map(|(index, record)| {
                let id = record.id.clone();
                let target = ConfirmTarget::Record(id.clone());
                let target_key = target.key();
                let row_error = errors.get(&target_key).cloned();
                let is_confirming = row_error.is_none() && confirming.as_ref() == Some(&target);
                let status = statuses.get(&id).copied();
                let status_line = record_status_line(
                    record.restored(),
                    record.restored_at,
                    loading,
                    failed.as_deref(),
                    status,
                    row_error.is_some(),
                );
                let can_restore = can_restore_record(
                    busy,
                    loading,
                    failed.is_some(),
                    record.restored(),
                    status,
                    row_error.is_some(),
                );
                let parent = record.original_path.parent().map(|p| p.to_path_buf());
                let show_folder = matches!(
                    status,
                    Some(Availability::Available | Availability::DestinationHere)
                ) || record.restored();
                let path_text = record.original_path.display().to_string();
                let restore_key = format!("recovery-restore-record-{index}");
                let folder_key = format!("recovery-folder-record-{index}");
                column()
                    .id(("recovery-record", index))
                    .flex_shrink_0()
                    .gap(px(4.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon(
                                if record.is_dir {
                                    IconName::Folder
                                } else {
                                    IconName::File
                                },
                                ORANGE,
                            ))
                            .child(
                                label(record.name.clone())
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(label(format!(
                                "{} · {}",
                                if record.is_dir {
                                    tr!("文件夹")
                                } else {
                                    tr!("文件")
                                },
                                if record.size_complete {
                                    model::bytes(record.size)
                                } else {
                                    "—".into()
                                }
                            )))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .rounded(px(4.))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .bg(rgb(TINT))
                                    .text_color(rgb(RUST))
                                    .text_size(px(11.))
                                    .child(tr!("本应用回收")),
                            ),
                    )
                    .child(
                        div()
                            .id(("recovery-record-path", index))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(display_path(&record.original_path))
                            .tooltip(move |w, cx| Tooltip::new(path_text.clone()).build(w, cx)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(tr!("回收于 {}", fmt_time(record.deleted_at))),
                    )
                    .when_some(status_line, |s, (color, text)| {
                        s.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(color))
                                .child(text),
                        )
                    })
                    .when_some(row_error.clone(), |s, message| {
                        s.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(RUST))
                                .child(message),
                        )
                    })
                    .when(can_restore && !is_confirming, |s| {
                        s.child(
                            row().gap(px(6.)).child(
                                self.wired(
                                    &restore_key,
                                    row()
                                        .id(("recovery-restore-record", index))
                                        .cursor_pointer()
                                        .gap(px(6.))
                                        .justify_center()
                                        .rounded(px(6.))
                                        .h(px(30.))
                                        .px(px(9.))
                                        .bg(rgb(TINT))
                                        .text_color(rgb(RUST))
                                        .hover(|s| s.bg(rgb(LIGHT.control_hover)))
                                        .child(icon(IconName::RefreshCw, RUST))
                                        .child(tr!("还原到原位置")),
                                    tr!("还原到原位置：{}", record.original_path.display()),
                                    cx,
                                )
                                .when(!busy, |s| {
                                    let id = id.clone();
                                    s.on_click(cx.listener(move |this, _, _, cx| {
                                        if this.recovery.busy || this.cleanup.executing() {
                                            return;
                                        }
                                        this.recovery.confirming =
                                            Some(ConfirmTarget::Record(id.clone()));
                                        cx.notify();
                                    }))
                                }),
                            ),
                        )
                    })
                    .when(is_confirming, |s| {
                        let id = id.clone();
                        let path = record.original_path.clone();
                        let request = record.restore_request();
                        let cancel_key = format!("recovery-cancel-record-{index}");
                        let confirm_key = format!("recovery-confirm-record-{index}");
                        s.child(
                            column()
                                .gap(px(6.))
                                .rounded(px(6.))
                                .p(px(10.))
                                .bg(rgb(TINT))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(tr!("将只还原这一项到原位置：")),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .child(display_path(&path)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child(tr!(
                                            "仅在原位置无同名项目时执行，不会覆盖或改名；完成后会核对项目是否已回到原位置。"
                                        )),
                                )
                                .child(
                                    row().gap(px(6.)).child(
                                        self.wired(
                                            &confirm_key,
                                            row()
                                                .id(("recovery-confirm-record", index))
                                                .cursor_pointer()
                                                .gap(px(6.))
                                                .justify_center()
                                                .rounded(px(6.))
                                                .h(px(30.))
                                                .px(px(9.))
                                                .bg(rgb(ORANGE))
                                                .text_color(rgb(WHITE))
                                                .child(icon(IconName::Check, WHITE))
                                                .child(tr!("确认还原")),
                                            tr!("确认还原到原位置"),
                                            cx,
                                        )
                                        .when(!busy, |s| {
                                            s.on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    this.recovery_start_restore(
                                                        ConfirmTarget::Record(id.clone()),
                                                        request.clone(),
                                                        path.clone(),
                                                        cx,
                                                    );
                                                },
                                            ))
                                        }),
                                    )
                                    .child(
                                        self.wired(
                                            &cancel_key,
                                            row()
                                                .id(("recovery-cancel-record", index))
                                                .cursor_pointer()
                                                .gap(px(6.))
                                                .justify_center()
                                                .rounded(px(6.))
                                                .h(px(30.))
                                                .px(px(9.))
                                                .child(tr!("取消")),
                                            tr!("取消还原"),
                                            cx,
                                        )
                                        .when(!busy, |s| {
                                            s.on_click(cx.listener(|this, _, _, cx| {
                                                this.recovery.confirming = None;
                                                cx.notify();
                                            }))
                                        }),
                                    ),
                                ),
                        )
                    })
                    .when(show_folder, |s| {
                        if let Some(parent) = parent.clone() {
                            s.child(
                                row().gap(px(6.)).child(
                                    self.wired(
                                        &folder_key,
                                        row()
                                            .id(("recovery-folder-record", index))
                                            .cursor_pointer()
                                            .gap(px(6.))
                                            .justify_center()
                                            .rounded(px(6.))
                                            .h(px(30.))
                                            .px(px(9.))
                                            .child(icon(IconName::FolderOpen, MUTED))
                                            .child(tr!("打开原文件夹")),
                                        tr!("打开原文件夹"),
                                        cx,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_product_path(parent.clone(), cx);
                                    })),
                                ),
                            )
                        } else {
                            s
                        }
                    })
            }));
        }

        if show_system {
            body = body.child(
                div()
                    .pt(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("系统回收站现有内容（{} 项）", items.len())),
            );
            if matches!(self.recovery.live, LiveLoad::Ready(_)) && items.is_empty() {
                body = body.child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(tr!("系统回收站当前为空。")),
                );
            }
            let shown = items.iter().take(SYSTEM_DISPLAY_CAP);
            body = body.children(shown.enumerate().map(|(index, item)| {
                let original = item.original_path();
                let target = ConfirmTarget::System(item.system_key());
                let target_key = target.key();
                let row_error = errors.get(&target_key).cloned();
                let is_confirming = row_error.is_none() && confirming.as_ref() == Some(&target);
                let status_line = system_status_line(item, original.is_some(), row_error.is_some());
                let can_restore = can_restore_system(
                    busy,
                    loading,
                    row_error.is_some(),
                    original.is_some(),
                    item.payload.is_some(),
                    item.dest_exists,
                    item.parent_real,
                );
                let restore_key = format!("recovery-restore-system-{index}");
                let folder_key = format!("recovery-folder-system-{index}");
                let full_path = original
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| item.name.clone());
                column()
                    .id(("recovery-system", index))
                    .flex_shrink_0()
                    .gap(px(4.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon(
                                if item.is_dir == Some(true) {
                                    IconName::Folder
                                } else {
                                    IconName::File
                                },
                                MUTED,
                            ))
                            .child(label(item.name.clone()).flex_1().font_weight(FontWeight::SEMIBOLD))
                            .child(label(
                                item.size
                                    .map(model::bytes)
                                    .unwrap_or_else(|| "—".into()),
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .rounded(px(4.))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .bg(rgb(SIDE))
                                    .text_color(rgb(MUTED))
                                    .text_size(px(11.))
                                    .child(tr!("系统回收站")),
                            ),
                    )
                    .child(
                        div()
                            .id(("recovery-system-path", index))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(match &original {
                                Some(path) => display_path(path),
                                None => item.folder.clone().unwrap_or_default(),
                            })
                            .tooltip(move |w, cx| Tooltip::new(full_path.clone()).build(w, cx)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(tr!(
                                "删除于 {}",
                                item.deleted_unix.map(fmt_time).unwrap_or_else(|| "—".into())
                            )),
                    )
                    .when_some(status_line, |s, (color, text)| {
                        s.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(color))
                                .child(text),
                        )
                    })
                    .when_some(row_error.clone(), |s, message| {
                        s.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(RUST))
                                .child(message),
                        )
                    })
                    .when(can_restore && !is_confirming, |s| {
                        s.child(row().gap(px(6.)).child(
                            self.wired(
                                &restore_key,
                                row()
                                    .id(("recovery-restore-system", index))
                                    .cursor_pointer()
                                    .gap(px(6.))
                                    .justify_center()
                                    .rounded(px(6.))
                                    .h(px(30.))
                                    .px(px(9.))
                                    .bg(rgb(TINT))
                                    .text_color(rgb(RUST))
                                    .hover(|s| s.bg(rgb(LIGHT.control_hover)))
                                    .child(icon(IconName::RefreshCw, RUST))
                                    .child(tr!("还原到原位置")),
                                tr!("还原到原位置"),
                                cx,
                            )
                            .when(!busy, |s| {
                                let target = target.clone();
                                s.on_click(cx.listener(move |this, _, _, cx| {
                                    if this.recovery.busy || this.cleanup.executing() {
                                        return;
                                    }
                                    this.recovery.confirming = Some(target.clone());
                                    cx.notify();
                                }))
                            }),
                        ))
                    })
                    .when(is_confirming, |s| {
                        if let Some(path) = original.clone() {
                            let request = RestoreRequest::for_system(item);
                            let cancel_key = format!("recovery-cancel-system-{index}");
                            let confirm_key = format!("recovery-confirm-system-{index}");
                            s.child(
                                column()
                                    .gap(px(6.))
                                    .rounded(px(6.))
                                    .p(px(10.))
                                    .bg(rgb(TINT))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(tr!("将只还原这一项到原位置：")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .child(display_path(&path)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(MUTED))
                                            .child(tr!(
                                                "仅在原位置无同名项目时执行，不会覆盖或改名；完成后会核对项目是否已回到原位置。"
                                            )),
                                    )
                                    .child(
                                        row().gap(px(6.))
                                        .child(
                                            self.wired(
                                                &confirm_key,
                                                row()
                                                    .id(("recovery-confirm-system", index))
                                                    .cursor_pointer()
                                                    .gap(px(6.))
                                                    .justify_center()
                                                    .rounded(px(6.))
                                                    .h(px(30.))
                                                    .px(px(9.))
                                                    .bg(rgb(ORANGE))
                                                    .text_color(rgb(WHITE))
                                                    .child(icon(IconName::Check, WHITE))
                                                    .child(tr!("确认还原")),
                                                tr!("确认还原到原位置"),
                                                cx,
                                            )
                                            .when(!busy, |s| {
                                                let target = target.clone();
                                                let request = request.clone();
                                                let path = path.clone();
                                                s.on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(request) = request.clone() {
                                                        this.recovery_start_restore(
                                                            target.clone(),
                                                            request,
                                                            path.clone(),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                            }),
                                        )
                                        .child(
                                            self.wired(
                                                &cancel_key,
                                                row()
                                                    .id(("recovery-cancel-system", index))
                                                    .cursor_pointer()
                                                    .gap(px(6.))
                                                    .justify_center()
                                                    .rounded(px(6.))
                                                    .h(px(30.))
                                                    .px(px(9.))
                                                    .child(tr!("取消")),
                                                tr!("取消还原"),
                                                cx,
                                            )
                                            .when(!busy, |s| {
                                                s.on_click(cx.listener(|this, _, _, cx| {
                                                    this.recovery.confirming = None;
                                                    cx.notify();
                                                }))
                                            }),
                                        ),
                                    ),
                            )
                        } else {
                            s
                        }
                    })
                    .when(original.is_some() && item.parent_real, |s| {
                        if let Some(path) = original.clone()
                            && let Some(parent) = path.parent().map(|p| p.to_path_buf())
                        {
                            s.child(row().gap(px(6.)).child(
                                self.wired(
                                    &folder_key,
                                    row()
                                        .id(("recovery-folder-system", index))
                                        .cursor_pointer()
                                        .gap(px(6.))
                                        .justify_center()
                                        .rounded(px(6.))
                                        .h(px(30.))
                                        .px(px(9.))
                                        .child(icon(IconName::FolderOpen, MUTED))
                                        .child(tr!("打开原文件夹")),
                                    tr!("打开原文件夹"),
                                    cx,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_product_path(parent.clone(), cx);
                                })),
                            ))
                        } else {
                            s
                        }
                    })
            }));
            if items.len() > SYSTEM_DISPLAY_CAP {
                body = body.child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(tr!(
                    "系统回收站共有 {} 项，这里仅显示最近 {} 项，其余请在系统回收站中查看。",
                    items.len(),
                    SYSTEM_DISPLAY_CAP
                )));
            }
        }

        column()
            .id("recovery")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.recovery.scroll)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_item(dest_exists: bool, parent_real: bool) -> LiveItem {
        LiveItem {
            name: "a.txt".into(),
            folder: None,
            payload: Some(r"E:\$Recycle.Bin\$Ra".into()),
            deleted_unix: Some(5000),
            size: Some(1),
            is_dir: Some(false),
            dest_exists,
            parent_real,
        }
    }

    #[core::prelude::v1::test]
    fn stale_available_action_is_hidden_after_failure_and_restored_by_refresh() {
        assert!(can_restore_record(
            false,
            false,
            false,
            false,
            Some(Availability::Available),
            false
        ));
        // 旧快照仍是 Available，但本行已有拒绝原因：不得保留可操作按钮。
        assert!(!can_restore_record(
            false,
            false,
            false,
            false,
            Some(Availability::Available),
            true
        ));
        assert!(!can_restore_record(
            false,
            false,
            false,
            false,
            Some(Availability::DestinationHere),
            true
        ));
        assert!(!can_restore_record(
            false,
            true,
            false,
            false,
            Some(Availability::Available),
            false
        ));
        assert!(!can_restore_record(
            false,
            false,
            false,
            true,
            Some(Availability::Available),
            false
        ));
        assert!(!can_restore_record(
            true,
            false,
            false,
            false,
            Some(Availability::Available),
            false
        ));
        assert!(!can_restore_record(
            false,
            false,
            true,
            false,
            Some(Availability::Available),
            false
        ));
    }

    #[core::prelude::v1::test]
    fn status_lines_never_show_recoverable_beside_a_rejection() {
        assert!(
            record_status_line(
                false,
                None,
                false,
                None,
                Some(Availability::Available),
                true
            )
            .is_none()
        );
        assert!(
            record_status_line(
                false,
                None,
                false,
                None,
                Some(Availability::Available),
                false
            )
            .is_some()
        );
        assert!(
            record_status_line(
                false,
                None,
                false,
                None,
                Some(Availability::DestinationHere),
                true
            )
            .is_some()
        );
        let conflict = live_item(true, true);
        assert!(system_status_line(&conflict, true, false).is_some());
        let ok = live_item(false, true);
        assert!(system_status_line(&ok, true, true).is_none());
        assert!(system_status_line(&ok, true, false).is_some());
    }

    #[core::prelude::v1::test]
    fn system_restore_action_follows_conflict_and_error_state() {
        assert!(can_restore_system(
            false, false, false, true, true, false, true
        ));
        assert!(!can_restore_system(
            false, false, false, true, true, true, true
        ));
        assert!(!can_restore_system(
            false, false, true, true, true, false, true
        ));
        assert!(!can_restore_system(
            false, true, false, true, true, false, true
        ));
        assert!(!can_restore_system(
            false, false, false, true, true, false, false
        ));
    }
}
