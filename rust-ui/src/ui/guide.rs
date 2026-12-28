use super::*;
use crate::proactive::{Choice, Tour};
use gpui_kit::base::Collapsible;
/// Manual archive checks open their diff canvas (and may reset an inline
/// question); background automatic probes only cache their report and must
/// leave another group's inline question and input untouched.
fn archive_probe_opens_canvas(automatic: bool) -> bool {
    !automatic
}
/// Whether a diff directory is an actual member of the shown cleanup plan:
/// the "留在方案外" note must never contradict the plan list/capacity.
fn plan_difference_in_plan(plan: &[(usize, &dashao_huo::model::Entry)], path: &Path) -> bool {
    plan.iter()
        .any(|(_, e)| crate::proactive::under_root(&e.path, path))
}
fn reconcile_guide_selection(
    _before_plan: &[PathBuf],
    _after_plan: &[PathBuf],
    kept: &[PathBuf],
    basket: &mut dashao_huo::basket::Basket,
    cleanup: &mut crate::cleanup::Cleanup,
) -> (bool, Vec<PathBuf>) {
    // The explicit cleanup plan is its own identity snapshot; shrinking or
    // undoing it must never rewrite the independent manual basket. Only an
    // explicit Keep is a guard that also removes conflicting manual picks
    // (the kept item, its ancestors and its descendants).
    let kept_removed = crate::cleanup::prune_kept_conflicts(basket, cleanup, kept);
    (!kept_removed.is_empty(), kept_removed)
}
impl Browser {
    pub(crate) fn close_question(&mut self) {
        self.ask_revision = self.ask_revision.wrapping_add(1);
        self.ask_context = None;
        self.ask_answer = None;
        self.ask_busy = false;
        self.ask_open = false;
    }
    pub(super) fn ask_here(
        &mut self,
        path: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_question();
        self.ask_open = true;
        if path.is_some() {
            self.flow.remember_target(path.clone());
        }
        self.visual.inspect = path.clone();
        self.ask_context = path;
        self.ask_input
            .update(cx, |input, cx| input.set_value("", w, cx));
        w.focus(&self.ask_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn question_bar(&self, cx: &mut Context<Self>) -> Div {
        let name = self
            .ask_context
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("当前磁盘").into());
        column()
            .flex_shrink_0()
            .bg(rgb(TINT))
            .px(px(16.))
            .py(px(10.))
            .gap(px(6.))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        div()
                            .max_w(px(150.))
                            .truncate()
                            .text_color(rgb(RUST))
                            .child(name),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.ask_input)
                                .small()
                                .accessibility_id("agent-question"),
                        ),
                    )
                    .child(
                        self.btn("agent-send", tr!("发送"), cx)
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .child(if self.ask_busy {
                                tr!("思考中…")
                            } else {
                                tr!("发送")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.ask_ai(cx))),
                    )
                    .child(
                        self.btn("agent-dismiss", tr!("收起"), cx)
                            .child(tr!("收起"))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.close_question();
                                w.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.ask_answer.clone(), |s, text| {
                s.child(
                    div()
                        .id("agent-answer")
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .child(text),
                )
            })
    }
    pub(super) fn change_guide(&mut self, f: impl FnOnce(&mut Tour), cx: &mut Context<Self>) {
        self.apply_guide_change(f, false, cx);
    }
    /// A single-file decision refines the current group in place; keep the
    /// inline row explanation mounted instead of resetting the current focus.
    pub(super) fn change_guide_item(&mut self, f: impl FnOnce(&mut Tour), cx: &mut Context<Self>) {
        self.apply_guide_change(f, true, cx);
    }
    fn apply_guide_change(
        &mut self,
        f: impl FnOnce(&mut Tour),
        keep_inspect: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(drive) = self.current_drive_root() else {
            return;
        };
        self.close_question();
        // Moving between groups keeps already-completed ZIP checks available
        // (and in-flight probes running) so revisiting a group never loses
        // its evidence. Only an explicit manual takeover cancels them.
        if !keep_inspect {
            self.visual.inspect = None;
        }
        self.visual.plan = false;
        self.visual.compare_open = None;
        let before_plan: Vec<PathBuf> = self
            .tours
            .get(&drive)
            .map(|t| {
                t.plan_items()
                    .into_iter()
                    .map(|(_, e)| e.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(t) = self.tours.get_mut(&drive) {
            t.generation = self.tour_generation;
            f(t);
        }
        if self.tours.contains_key(&drive) {
            let kept = crate::cleanup::all_kept_paths(self.tours.values());
            let (basket_changed, kept_removed) = reconcile_guide_selection(
                &before_plan,
                &before_plan,
                &kept,
                &mut self.basket,
                &mut self.cleanup,
            );
            let plan_removed = self.explicit_plan.prune_kept(&kept);
            let mut plan_changed = false;
            if let Some(t) = self.tours.get(&drive) {
                plan_changed = self.explicit_plan.sync_from_tour(&drive, t).changed;
                let target = t
                    .current()
                    .and_then(|group| group.items.first().map(|entry| entry.path.clone()));
                self.flow.remember_target(target);
            }
            let changed_rows = self.flow_prune_plan_against_current();
            if !kept_removed.is_empty() {
                self.notify_briefly(crate::cleanup::kept_guard_notice(&kept_removed), cx);
            } else if !plan_removed.is_empty() {
                self.notify_briefly(
                    tr!(
                        "已保留的项目已移出清理方案（{} 项），其他选择保持不变。",
                        plan_removed.len()
                    )
                    .to_owned(),
                    cx,
                );
            } else if changed_rows {
                self.notify_briefly(tr!("项目已变化，已移出清理方案").to_owned(), cx);
            }
            let changed =
                basket_changed || !plan_removed.is_empty() || plan_changed || changed_rows;
            if changed {
                self.selection_changed(cx);
            }
            self.flow.resume();
            self.visual.restart_motion();
            self.navigation = motion::Reveal::new(0., 9.);
            self.probe_archive_pairs(cx);
            cx.notify();
        }
    }
    /// Warm evidence only for the current stop. Each group is eligible as
    /// the walk reaches it; entering the walk must not hammer the entire disk.
    pub(crate) fn probe_archive_pairs(&mut self, cx: &mut Context<Self>) {
        let Some(tour) = self.studio_tour() else {
            return;
        };
        let Some(group) = tour.current() else {
            return;
        };
        let dirs: Vec<_> = group
            .items
            .iter()
            .filter(|item| item.is_dir)
            .map(|item| item.path.clone())
            .take(1)
            .collect();
        for dir in dirs {
            if self.visual.comparing.contains_key(&dir) || self.visual.compare.contains_key(&dir) {
                continue;
            }
            self.compare_archive(dir, true, cx);
        }
    }
    /// Context for Ctrl+K / "问 AI": the item the user is currently
    /// inspecting or has focused wins over the group's first item.
    pub(crate) fn ask_target(&self) -> Option<PathBuf> {
        if let Some(path) = &self.visual.inspect {
            return Some(path.clone());
        }
        if let Some(Panel::Item(i)) = self.panel
            && let Some(path) = self.page.entries.get(i).map(|e| e.path.clone())
        {
            return Some(path);
        }
        if let Some(i) = self
            .cursor_index()
            .and_then(|n| self.page.row_at(n))
            .and_then(TableRow::entry)
            && let Some(path) = self.page.entries.get(i).map(|e| e.path.clone())
        {
            return Some(path);
        }
        self.studio_tour()
            .filter(|_| !self.visual.plan)
            .and_then(Tour::current)
            .map(|g| g.items[0].path.clone())
    }
    pub(super) fn guide_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(t) = self.studio_tour() else {
            return column();
        };
        if let Some(open) = self.visual.compare_open.as_ref()
            && let Some(report) = self.visual.compare.get(open)
        {
            return self.archive_scene(open, report, cx);
        }
        let show_plan = t.finished || self.visual.plan;
        let mut nav = row()
            .flex_wrap()
            .gap(px(7.))
            .child(
                self.btn("guide-home", tr!("返回空间概览"), cx)
                    .px_0()
                    .text_color(rgb(MUTED))
                    .child(icon(IconName::ArrowLeft, MUTED))
                    .child(tr!("空间概览"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pause_tours_manual();
                        cx.notify()
                    })),
            )
            .child(div().flex_1());
        if t.index > 0 || t.finished {
            nav = nav.child(
                self.btn("guide-prev", tr!("上一组"), cx)
                    .child(tr!("上一组"))
                    .on_click(cx.listener(|this, _, _, cx| this.change_guide(Tour::prev, cx))),
            );
        }
        if t.can_undo() {
            nav = nav.child(
                self.btn("guide-undo", tr!("撤销"), cx)
                    .text_color(rgb(RUST))
                    .child(tr!("撤销"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_guide(
                            |t| {
                                t.undo();
                            },
                            cx,
                        )
                    })),
            );
        }
        if !t.finished {
            let button = if show_plan {
                tr!("继续带看")
            } else {
                tr!("清理方案")
            };
            nav = nav.child(
                self.secondary("guide-plan", button, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_question();
                        this.visual.inspect = None;
                        this.visual.compare_open = None;
                        this.visual.plan = !this.visual.plan;
                        this.visual.restart_motion();
                        this.navigation = motion::Reveal::new(0., 9.);
                        cx.notify();
                    })),
            );
        }
        let mut body = column().gap(px(18.)).flex_shrink_0().child(nav);
        if show_plan {
            let plan = t.plan_items();
            let differences: Vec<(usize, PathBuf, usize)> = self
                .visual
                .compare
                .iter()
                .filter_map(|(path, report)| {
                    let diff = report.missing + report.extra + report.changed;
                    (diff > 0).then(|| (diff, path.clone()))
                })
                .enumerate()
                .map(|(i, (diff, path))| (i, path, diff))
                .collect();
            body = body.child(
                row()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(strong(25.).child(tr!("清理方案")))
                            .child(muted().child(tr!(
                                "预览清理会直接汇总你明确加入的对象，不再要求重复勾选；最终仍需你确认。"
                            ))),
                    )
                    .child(muted().child(items_label(plan.len())))
                    .child(
                        strong(32.)
                            .font_family("Segoe UI")
                            .child(bytes(t.plan_bytes())),
                    )
                    .when(!plan.is_empty(), |s| {
                        s.child(
                            self.primary("plan-preview", tr!("清理预览"), cx)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_selection_preview(
                                        crate::flow::SelectionSource::Plan,
                                        cx,
                                    )
                                })),
                        )
                    }),
            );
            if t.can_undo() || !differences.is_empty() {
                let mut note = column().gap(px(7.)).flex_1().min_w_0();
                if t.can_undo() {
                    note = note
                        .child(
                            row()
                                .gap(px(8.))
                                .child(spark(ORANGE, 17.))
                                .child(strong(14.).child(tr!("已按你的选择更新方案"))),
                        )
                        .child(muted().child(tr!(
                            "当前方案合计 {} · 已跳过 {} 个受保护项目和 {} 个手动标注项目。",
                            bytes(t.plan_bytes()),
                            t.excluded.0,
                            t.excluded.1
                        )));
                }
                for (i, path, diff) in differences {
                    let target = path.clone();
                    let name = launch::name(&path);
                    let in_plan = plan_difference_in_plan(&plan, &path);
                    let state = if in_plan {
                        tr!("仍在方案中，请核对后再决定")
                    } else {
                        tr!("保留在方案外")
                    };
                    note = note.child(
                        row()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(muted().text_color(rgb(RUST)).child(tr!(
                                "{}：{} 处差异，{}",
                                name,
                                diff,
                                state
                            )))
                            .child(
                                self.button(
                                    &format!("plan-diff-{i}"),
                                    ("plan-diff", i),
                                    tr!("查看差异"),
                                    cx,
                                )
                                .text_size(px(12.))
                                .text_color(rgb(RUST))
                                .child(tr!("查看差异"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.visual.compare_open = Some(target.clone());
                                        this.close_question();
                                        this.visual.restart_motion();
                                        this.navigation = motion::Reveal::new(0., 12.);
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }
                body = body.child(
                    row()
                        .gap(px(12.))
                        .p(px(18.))
                        .rounded(px(13.))
                        .bg(rgb(0xfff6f0))
                        .border_1()
                        .border_color(rgb(0xffdac6))
                        .items_start()
                        .child(note),
                );
            } else {
                body = body.child(
                    row()
                        .gap(px(12.))
                        .p(px(18.))
                        .rounded(px(13.))
                        .bg(rgb(0xfff6f0))
                        .border_1()
                        .border_color(rgb(0xffdac6))
                        .child(spark(ORANGE, 18.))
                        .child(
                            column()
                                .flex_1()
                                .gap(px(5.))
                                .child(strong(14.).child(if t.finished {
                                    tr!(
                                        "已看完 {} 组 · 方案合计 {}",
                                        t.groups.len(),
                                        bytes(t.plan_bytes())
                                    )
                                } else {
                                    tr!("第 {} / {} 组", t.index + 1, t.groups.len())
                                }))
                                .child(muted().child(tr!(
                                    "已跳过 {} 个受保护项目和 {} 个手动标注项目。",
                                    t.excluded.0,
                                    t.excluded.1
                                ))),
                        ),
                );
            }
            let mut list = tile().px(px(20.)).py(px(8.));
            let mut index = 0;
            for (id, items) in plan
                .chunk_by(|a, b| a.0 == b.0)
                .map(|items| (items[0].0, items))
            {
                let group = &t.groups[id];
                let total = items
                    .iter()
                    .fold(0u64, |sum, (_, e)| sum.saturating_add(e.size));
                list = list.child(
                    row()
                        .py(px(15.))
                        .justify_between()
                        .child(strong(15.).child(group.title.clone()))
                        .child(strong(14.).child(bytes(total))),
                );
                for (_, e) in items {
                    list = list.child(self.guide_line(e, index, true, window, cx));
                    index += 1;
                }
            }
            if plan.is_empty() {
                list = list.child(muted().p(px(22.)).child(tr!("目前没有加入方案的项目。")));
            }
            return body.child(list);
        }
        let Some(g) = t.current() else { return body };
        let progress = if t.revisiting {
            tr!("回看稍后处理的项目").to_owned()
        } else {
            tr!("第 {} / {} 组", t.index + 1, t.groups.len())
        };
        let item = self
            .visual
            .inspect
            .as_ref()
            .and_then(|p| g.items.iter().find(|e| &e.path == p))
            .unwrap_or(&g.items[0]);
        let (reason, impact) = &g.reasons[&item.path];
        let report = self.visual.compare.get(&item.path);
        let group_probing = g
            .items
            .iter()
            .any(|e| self.visual.comparing.contains_key(&e.path));
        let headline = match g.advice {
            Some(Advice::Clean) => tr!("这组可以清理，要纳入清理方案吗？"),
            Some(Advice::Suggested) => tr!("还需要这组内容吗？"),
            Some(_) => tr!("证据还不够，先保留这组吗？"),
            None => tr!("所属目录的已发布说明，不是对此文件的独立判定。"),
        };
        let title = if g.items.len() == 1 {
            item.name.clone()
        } else {
            g.title.clone()
        };
        let caption = match t.choice(&g.key) {
            Some(Choice::Keep) => tr!("已保留"),
            Some(Choice::Include) => tr!("已纳入清理方案"),
            Some(Choice::Later) => tr!("稍后再看"),
            Some(Choice::Exclude) => tr!("已移出清理方案"),
            None if g.advice.is_none() => tr!("目录证据明细（非独立判定）"),
            None => tr!("我需要确认一件事"),
        };
        // Review (待看), Protected and directory-only evidence groups never
        // offer Include; they keep the honest Keep/Later choices instead.
        let include_allowed = matches!(g.advice, Some(Advice::Clean | Advice::Suggested));
        let in_plan = t.includes(g);
        let mut actions = row().gap(px(8.)).flex_wrap();
        for (choice, id) in [
            (Choice::Include, "guide-add"),
            (Choice::Keep, "guide-keep"),
            (Choice::Later, "guide-later"),
        ] {
            if choice == Choice::Include && !include_allowed {
                continue;
            }
            let button = match choice {
                Choice::Include => self.primary(
                    id,
                    if in_plan {
                        tr!("确认纳入方案 · {}", bytes(g.bytes))
                    } else {
                        tr!("加入清理方案 · {}", bytes(g.bytes))
                    },
                    cx,
                ),
                Choice::Keep => {
                    let label = if g.items.len() == 1 && !item.is_dir {
                        tr!("保留文件")
                    } else if g.items.len() == 1 {
                        tr!("留在原处")
                    } else {
                        tr!("保留这组")
                    };
                    if g.advice.is_none() || g.advice == Some(Advice::Review) {
                        self.primary(id, label, cx)
                    } else {
                        self.secondary(id, label, cx)
                    }
                }
                _ => {
                    let label = tr!("稍后再看");
                    self.btn(id, label, cx).text_color(rgb(MUTED)).child(label)
                }
            };
            let tip: SharedString = match choice {
                Choice::Include if in_plan => tr!(
                    "已在清理方案中；确认后继续下一组。可直接在清理预览中查看，无需重复勾选；不会自动清理，仍需你最终确认。"
                )
                .into(),
                Choice::Include => {
                    tr!("把这一组加入清理方案；可直接在清理预览中查看，无需重复勾选；不会自动清理，仍需你最终确认。")
                        .into()
                }
                Choice::Keep if g.advice.is_none() => {
                    tr!("保留此文件；覆盖它的上级目录不会进入清理，不会自动勾选。").into()
                }
                Choice::Keep => {
                    tr!("保留这组；不会加入清理方案，已勾选的覆盖项会移出方案。").into()
                }
                Choice::Later => tr!("稍后再看；本轮先不加入，最后再回看这组。").into(),
                Choice::Exclude => tr!("已移出清理方案").into(),
            };
            actions = actions.child(
                button
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_guide(
                            |t| {
                                if let Some(g) = t.current() {
                                    let key = g.key.clone();
                                    t.choose(&key, choice);
                                    t.next()
                                }
                            },
                            cx,
                        )
                    })),
            );
        }
        let path = item.path.clone();
        actions = actions.child(
            self.btn("guide-ask", tr!("追问"), cx)
                .text_color(rgb(MUTED))
                .child(tr!("追问"))
                .on_click(
                    cx.listener(move |this, _, w, cx| this.ask_here(Some(path.clone()), w, cx)),
                ),
        );
        if let Some(report) = report {
            let difference = report.missing + report.extra + report.changed;
            let detail: SharedString = if difference > 0 {
                tr!("查看 {} 处差异", difference).into()
            } else {
                tr!("查看核对结果").into()
            };
            let target = item.path.clone();
            actions = actions.child(
                self.btn("guide-difference", detail.clone(), cx)
                    .rounded(px(9.))
                    .px(px(13.))
                    .h(px(36.))
                    .border_1()
                    .border_color(rgb(0xdddddd))
                    .bg(rgb(WHITE))
                    .text_color(rgb(RUST))
                    .child(detail)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow_remember_jump(target.clone());
                        this.visual.compare_open = Some(target.clone());
                        this.close_question();
                        this.visual.restart_motion();
                        this.navigation = motion::Reveal::new(0., 12.);
                        cx.notify()
                    }))
                    .tooltip(|w, cx| Tooltip::new(tr!("本次核对仅在本机进行。")).build(w, cx)),
            );
        }
        let mut question = column()
            .gap(px(8.))
            .px(px(24.))
            .pt(px(18.))
            .pb(px(16.))
            .bg(rgb(0xfff6f0))
            .border_b_1()
            .border_color(rgb(0xffe6d8))
            .child(
                row()
                    .gap(px(8.))
                    .text_color(rgb(RUST))
                    .child(spark(ORANGE, 17.))
                    .child(strong(13.).child(caption)),
            )
            .child(strong(22.).line_height(px(31.)).child(headline))
            .when_some(g.evidence_from.as_ref(), |s, source| {
                s.child(
                    div()
                        .max_w(px(760.))
                        .text_size(px(12.5))
                        .text_color(rgb(MUTED))
                        .line_height(px(19.))
                        .child(tr!(
                            "来源目录：{}（{}）· 已发布目录的证据明细，不是对此文件的独立判定。",
                            launch::name(source.as_path()),
                            display_path(source.as_path())
                        )),
                )
            })
            .child(
                div()
                    .max_w(px(760.))
                    .text_size(px(14.))
                    .text_color(rgb(0x4f5562))
                    .line_height(px(24.))
                    .child(reason.clone()),
            )
            .when(!impact.is_empty(), |s| {
                s.child(
                    div()
                        .max_w(px(760.))
                        .text_size(px(12.5))
                        .text_color(rgb(MUTED))
                        .line_height(px(19.))
                        .child(tr!("影响：{}", impact)),
                )
            })
            .when(group_probing, |s| {
                let head = self.visual.pulse * 8.;
                let reduced = self.visual.reduced;
                s.child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(row().gap(px(3.)).children((0..8).map(|i| {
                            let distance = (i as f32 - head).abs();
                            let front = (1. - distance / 2.4).clamp(0., 1.);
                            let weight = if reduced { 0.55 } else { front };
                            div()
                                .w(px(8.))
                                .h(px(14.))
                                .rounded(px(3.))
                                .bg(rgb(0xc4cbd4).blend(rgb(ORANGE).opacity(weight)))
                        })))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(0x656369))
                                .child(tr!("正在核对两边的文件…")),
                        ),
                )
            })
            .when_some(report, |s, r| {
                let difference = r.missing + r.extra + r.changed;
                s.child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(strong(13.).text_color(rgb(RUST)).child(format!(
                            "{} · {}",
                            launch::name(&item.path),
                            archive_verdict(r)
                        )))
                        .child(muted().child(tr!("{} 项一致 · {} 处差异", r.matched, difference))),
                )
            })
            .child(actions);
        if self.ask_open && self.inline_asking() {
            question = question.child(self.question_bar(cx))
        }
        let fade = SLIDE.sample(self.visual.phase);
        let answer = SLIDE.sample(self.visual.answer_phase());
        let mut focus = column()
            .flex_shrink_0()
            .border_1()
            .border_color(rgb(0xffc8a7))
            .rounded(px(17.))
            .overflow_hidden()
            .relative()
            .top(px((1. - answer) * 9.))
            .opacity(0.16 + 0.84 * answer)
            .child(question);
        let mut rows = column().px(px(16.)).flex_shrink_0();
        for (i, e) in g
            .items
            .iter()
            .take(if t.expanded { usize::MAX } else { 4 })
            .enumerate()
        {
            rows = rows.child(self.guide_line(e, i, false, window, cx));
        }
        if g.items.len() > 4 {
            rows = rows.child(
                self.btn("guide-expand", tr!("展开明细"), cx)
                    .my(px(8.))
                    .child(if t.expanded {
                        tr!("收起").to_owned()
                    } else {
                        tr!("查看全部 {} 项", g.items.len())
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_guide(|t| t.expanded = !t.expanded, cx)
                    })),
            );
        }
        focus = focus.child(rows);
        body = body
            .child(
                row()
                    .flex_wrap()
                    .gap(px(16.))
                    .child(
                        column()
                            .gap(px(6.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                label(title)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(24.)),
                            )
                            .child(muted().child(format!(
                                "{}  ·  {}  ·  {}",
                                g.advice.map_or(
                                    tr!("目录证据明细（非独立判定）"),
                                    |advice| advice.label()
                                ),
                                items_label(g.items.len()),
                                bytes(g.bytes)
                            ))),
                    )
                    .child(muted().child(progress))
                    .child(
                        self.secondary("guide-next", tr!("下一组"), cx).on_click(
                            cx.listener(|this, _, _, cx| this.change_guide(Tour::next, cx)),
                        ),
                    ),
            )
            .child(
                div().h(px(3.)).bg(rgb(0xf2f3f6)).rounded_full().child(
                    div().h_full().rounded_full().bg(rgb(ORANGE)).w(relative(
                        ((t.index as f32 + if t.revisiting { 0. } else { fade })
                            / t.groups.len() as f32)
                            .clamp(0., 1.),
                    )),
                ),
            )
            .child(focus);
        let neighbors = self
            .page
            .entries
            .iter()
            .filter(|e| {
                e.path.parent() == item.path.parent() && !g.items.iter().any(|x| x.path == e.path)
            })
            .take(6);
        let mut context = column().px(px(16.));
        for (i, e) in neighbors.enumerate() {
            let p = e.path.clone();
            let folder = e.is_dir;
            context = context.child(
                self.button(&format!("nearby-{i}"), ("nearby", i), e.name.clone(), cx)
                    .h(px(53.))
                    .justify_start()
                    .gap(px(13.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(badge(
                        if folder {
                            IconName::Folder
                        } else {
                            IconName::File
                        },
                        false,
                    ))
                    .child(label(e.name.clone()).flex_1())
                    .child(bytes(e.size))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if folder {
                            this.open_product_path(p.clone(), cx)
                        } else if let Some(i) = this.page.entries.iter().position(|e| e.path == p) {
                            this.show(Some(Panel::Item(i)), cx)
                        }
                    })),
            );
        }
        body.child(context)
    }
    fn guide_line(
        &self,
        e: &model::Entry,
        i: usize,
        plan: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = e.path.clone();
        let ask = open.clone();
        let inspect = open.clone();
        let tip = open.display().to_string();
        let scope = open
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| format!("位于 {}", n.to_string_lossy()))
            .unwrap_or_else(|| display_path(open.as_path()));
        let selected = if plan {
            self.explicit_plan.contains(&e.path)
        } else {
            self.basket.contains(&e.path)
        };
        let active = self.visual.inspect.as_ref() == Some(&e.path);
        let item_choice = if !plan
            && let Some(t) = self.studio_tour()
            && let Some(g) = t.current()
            && g.advice.is_some()
            && g.items.len() > 1
            && !e.is_dir
        {
            Some((
                matches!(g.advice, Some(Advice::Clean | Advice::Suggested)),
                t.item_effective_choice(g, e) == Some(Choice::Keep),
                t.item_included(g, e),
            ))
        } else {
            None
        };
        let mut line = row()
            .flex_wrap()
            .gap(px(11.))
            .min_h(px(63.))
            .px(px(6.))
            .border_b_1()
            .border_color(rgb(0xf0f2f4));
        if plan {
            line = line.child(
                row()
                    .id(("guide-check", i))
                    .accessibility_id(format!("guide-check-{i}"))
                    .aria_label(tr!("已加入清理方案"))
                    .px(px(6.))
                    .child(
                        row()
                            .justify_center()
                            .size(px(18.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(if selected { ORANGE } else { 0xb5bac3 }))
                            .when(selected, |s| {
                                s.bg(rgb(ORANGE)).child(icon(IconName::Check, WHITE))
                            }),
                    ),
            );
        }
        line = line
            .child(badge(
                if e.is_dir {
                    IconName::Folder
                } else {
                    IconName::File
                },
                !plan,
            ))
            .child(
                column()
                    .id(("guide-path", i))
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(RUST)))
                    .child(label(e.name.clone()).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        muted()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(scope.clone()),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow_remember_jump(open.clone());
                        this.open_product_path(open.clone(), cx)
                    })),
            )
            .when(!plan, |s| {
                s.child(
                    self.button(
                        &format!("guide-inspect-{i}"),
                        ("guide-inspect", i),
                        tr!("查看依据"),
                        cx,
                    )
                    .text_color(rgb(RUST))
                    .child(if active {
                        tr!("收起")
                    } else {
                        tr!("查看依据")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_question();
                        this.visual.compare_open = None;
                        this.visual.inspect = if active { None } else { Some(inspect.clone()) };
                        cx.notify()
                    })),
                )
            })
            .when_some(item_choice, |s, (include_allowed, keeps, included)| {
                let keep_label = if keeps {
                    tr!("已保留此文件")
                } else {
                    tr!("保留此文件")
                };
                let keep_path = e.path.clone();
                let keep_key = format!("guide-item-keep-{i}");
                let keep_tip =
                    tr!("只保留此文件；不会加入方案，上级目录也不会覆盖它，不会自动勾选或清理。");
                let keep_button = self
                    .button(&keep_key, ("guide-item-keep", i), keep_label, cx)
                    .rounded(px(9.))
                    .px(px(10.))
                    .h(px(30.))
                    .text_size(px(12.))
                    .border_1()
                    .border_color(rgb(if keeps { ORANGE } else { 0xffd3ba }))
                    .bg(rgb(if keeps { 0xfff1e7 } else { WHITE }))
                    .text_color(rgb(RUST))
                    .child(keep_label)
                    .tooltip(move |w, cx| Tooltip::new(keep_tip).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = keep_path.clone();
                        this.change_guide_item(|t| t.choose_item(&path, Choice::Keep), cx)
                    }));
                let mut acts = row()
                    .gap(px(6.))
                    .flex_wrap()
                    .items_center()
                    .child(keep_button);
                if include_allowed {
                    let include_label = if included {
                        tr!("此文件已加入方案")
                    } else {
                        tr!("将此文件加入方案")
                    };
                    let include_path = e.path.clone();
                    let include_key = format!("guide-item-include-{i}");
                    let include_tip =
                        tr!("只将此文件加入清理方案；可直接在清理预览中查看，无需重复勾选；不会自动清理，仍需你最终确认。");
                    acts = acts.child(
                        self.button(&include_key, ("guide-item-include", i), include_label, cx)
                            .rounded(px(9.))
                            .px(px(10.))
                            .h(px(30.))
                            .text_size(px(12.))
                            .border_1()
                            .border_color(rgb(if included { ORANGE } else { 0xffc8a7 }))
                            .bg(rgb(if included { ORANGE } else { WHITE }))
                            .text_color(rgb(if included { WHITE } else { RUST }))
                            .when(included, |b| b.font_weight(FontWeight::SEMIBOLD))
                            .child(include_label)
                            .tooltip(move |w, cx| Tooltip::new(include_tip).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let path = include_path.clone();
                                this.change_guide_item(
                                    |t| t.choose_item(&path, Choice::Include),
                                    cx,
                                )
                            })),
                    );
                }
                s.child(acts)
            })
            .child(
                self.button(&format!("guide-q-{i}"), ("guide-q", i), tr!("追问"), cx)
                    .child(spark(if active { ORANGE } else { 0x8792a3 }, 16.))
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.ask_here(Some(ask.clone()), w, cx)),
                    ),
            )
            .child(strong(13.).w(px(76.)).text_right().child(bytes(e.size)));
        let mut result = column().flex_shrink_0().child(line);
        if !plan && let Some(g) = self.studio_tour().and_then(Tour::current) {
            let folder = e.path.clone();
            let checking = self.visual.comparing.contains_key(&folder);
            let pair_report = self.visual.compare.get(&folder);
            let file_type: String = if e.is_dir {
                tr!("文件夹").to_owned()
            } else if let Some(ext) = e
                .path
                .extension()
                .and_then(|ext| ext.to_str())
                .filter(|ext| !ext.is_empty())
            {
                tr!("文件（.{}）", ext.to_lowercase())
            } else {
                tr!("文件").to_owned()
            };
            let modified = if e.modified.is_some() {
                date(e.modified)
            } else {
                tr!("未记录").to_owned()
            };
            let difference_status: String = if e.is_dir {
                if checking {
                    tr!("正在核对同名 ZIP…").to_owned()
                } else if let Some(report) = pair_report {
                    let difference = report.missing + report.extra + report.changed;
                    tr!("已核对：{} 项一致 · {} 处差异", report.matched, difference)
                } else {
                    tr!("尚未核对同名 ZIP").to_owned()
                }
            } else {
                tr!("不适用（仅文件夹可与同名 ZIP 对比）").to_owned()
            };
            let fact = |label_text: &'static str, value: String| {
                row()
                    .gap(px(8.))
                    .items_start()
                    .child(
                        div()
                            .w(px(92.))
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .line_height(px(19.))
                            .text_color(rgb(MUTED))
                            .child(label_text),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(19.))
                            .text_color(rgb(0x4f5562))
                            .child(value),
                    )
            };
            let mut panel = column()
                .gap(px(6.))
                .mt(px(2.))
                .bg(rgb(0xfffaf5))
                .pl(px(49.))
                .pr(px(10.))
                .pt(px(10.))
                .pb(px(12.))
                .border_t_1()
                .border_color(rgb(0xf3e3d8))
                .child(
                    row()
                        .gap(px(7.))
                        .child(spark(ORANGE, 15.))
                        .child(strong(13.).text_color(rgb(RUST)).child(tr!("该行已有记录"))),
                )
                .child(fact(tr!("位置"), display_path(&e.path)))
                .child(fact(tr!("文件类型"), file_type))
                .child(fact(
                    tr!("大小"),
                    tr!("{}（{} 字节）", bytes(e.size), e.size),
                ))
                .child(fact(tr!("最近修改"), modified))
                .child(fact(tr!("差异核对"), difference_status));
            if g.advice.is_none() {
                panel = panel.child(
                    div()
                        .max_w(px(720.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child(tr!(
                            "暂无针对此文件的独立判定；以上仅为该行已有的扫描信息，不能证明内容一致。下一步：保留文件，或打开所在位置核对后再决定。"
                        )),
                );
            }
            if e.modified.is_none() {
                panel = panel.child(
                    div()
                        .max_w(px(720.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child(tr!(
                            "扫描未记录修改时间，无法据此判断新旧；可打开所在位置核对实际文件时间。"
                        )),
                );
            }
            if e.is_dir {
                let click_folder = folder.clone();
                let mut acts = row().flex_wrap().gap(px(8.)).child(
                    self.secondary(
                        "check-pair",
                        if checking {
                            tr!("停止核对")
                        } else {
                            tr!("核对同名 ZIP")
                        },
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.visual.comparing.contains_key(&click_folder) {
                            this.visual.stop_comparing(&click_folder);
                            cx.notify();
                        } else {
                            this.compare_archive(click_folder.clone(), false, cx)
                        }
                    })),
                );
                if let Some(report) = pair_report {
                    let difference = report.missing + report.extra + report.changed;
                    let text: SharedString = if difference > 0 {
                        tr!("查看 {} 处差异", difference).into()
                    } else {
                        tr!("查看核对结果").into()
                    };
                    let target = folder.clone();
                    acts = acts.child(
                        self.btn("inline-difference", text.clone(), cx)
                            .text_color(rgb(RUST))
                            .child(text)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.flow_remember_jump(target.clone());
                                this.visual.inspect = Some(target.clone());
                                this.visual.compare_open = Some(target.clone());
                                this.close_question();
                                this.visual.restart_motion();
                                this.navigation = motion::Reveal::new(0., 12.);
                                cx.notify()
                            })),
                    );
                }
                panel = panel.child(acts);
            }
            // Keep the reveal mounted while closed: `tween` adopts the first
            // target immediately, so unmounting it would skip the opening
            // transition. `Collapsible` measures the panel and clips height
            // per frame without hard-coding wrapped text height.
            let reveal_key: SharedString = format!("guide-inline:{}:{i}", g.key).into();
            let open = tween(
                (reveal_key.clone(), "open"),
                f32::from(active),
                280,
                SLIDE,
                window,
                cx,
            );
            result = result.child(Collapsible::new().reveal(reveal_key, open).content(panel));
        }
        result
    }
}
impl Browser {
    fn compare_archive(&mut self, dir: PathBuf, automatic: bool, cx: &mut Context<Self>) {
        if self.visual.comparing.contains_key(&dir) {
            self.visual.stop_comparing(&dir);
            cx.notify();
            return;
        }
        if !self.keep_loaded
            || self.keep_busy
            || self.keep.covers(&dir)
            || !self.studio_tour().is_some_and(|t| {
                t.groups
                    .iter()
                    .any(|g| g.items.iter().any(|e| e.path == dir && e.is_dir))
            })
        {
            return;
        }
        if automatic && self.visual.compare.contains_key(&dir) {
            return;
        }
        self.visual.compare.remove(&dir);
        let flag = Arc::new(AtomicBool::new(false));
        self.visual.comparing.insert(dir.clone(), flag.clone());
        let keep = self.keep.clone();
        let token = flag.clone();
        let path = dir.clone();
        let task = cx.background_executor().spawn(async move {
            let zip = dashao_huo::archive_evidence::same_stem_zip_for_dir(&path)?;
            if keep.covers(&zip) {
                return None;
            }
            let mut options = dashao_huo::archive_evidence::wiring_options();
            options.max_reported_paths = 12;
            Some(dashao_huo::archive_content_check::check_archive_vs_dir(
                &zip, &path, &options, &token,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let still_current = this
                    .visual
                    .comparing
                    .get(&dir)
                    .is_some_and(|current| Arc::ptr_eq(current, &flag));
                if !still_current {
                    return;
                }
                this.visual.comparing.remove(&dir);
                if flag.load(Ordering::Relaxed)
                    || !this.studio_tour().is_some_and(|t| {
                        t.groups
                            .iter()
                            .any(|g| g.items.iter().any(|e| e.path == dir && e.is_dir))
                    })
                    || this.keep_busy
                    || this.keep.covers(&dir)
                {
                    return;
                }
                if let Some(report) = result {
                    this.visual.compare.insert(dir.clone(), report);
                    if archive_probe_opens_canvas(automatic) {
                        // Automatic probes finish in the background for every
                        // tour folder; they must not dismiss an inline answer
                        // the user is typing on another group.
                        this.close_question();
                        this.visual.compare_open = Some(dir.clone());
                        this.visual.restart_motion();
                        this.navigation = motion::Reveal::new(0., 9.);
                    }
                } else if archive_probe_opens_canvas(automatic) {
                    this.notify_briefly(tr!("没有可核对的同名 ZIP。").to_owned(), cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn archive_scene(
        &self,
        path: &Path,
        r: &dashao_huo::archive_content_check::ArchiveCheckReport,
        cx: &mut Context<Self>,
    ) -> Div {
        use dashao_huo::archive_content_check::{ArchiveRowState, VerdictKind};
        let message = archive_verdict(r);
        let name = launch::name(path);
        let from_plan = self.visual.plan;
        let back_label = if from_plan {
            tr!("返回方案")
        } else {
            tr!("返回带看")
        };
        let summary = match r.verdict {
            VerdictKind::InsufficientEvidence => tr!(
                "核对未完成 · {} 项一致 · 缺少 {} 项 · 不同 {} 项 · 多出 {} 项",
                r.matched,
                r.missing,
                r.changed,
                r.extra
            )
            .to_owned(),
            VerdictKind::SampledNoDifference => tr!(
                "抽查比对 {} 项 · {} 项一致 · 缺少 {} 项 · 不同 {} 项 · 多出 {} 项",
                r.compared,
                r.matched,
                r.missing,
                r.changed,
                r.extra
            )
            .to_owned(),
            _ => tr!(
                "完整比对 {} 项 · {} 项一致 · 缺少 {} 项 · 不同 {} 项 · 多出 {} 项",
                r.zip_files.saturating_add(r.extra),
                r.matched,
                r.missing,
                r.changed,
                r.extra
            )
            .to_owned(),
        };
        let mut pairs = tile().p(px(20.)).gap(px(8.)).child(
            row()
                .gap(px(12.))
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .child(strong(15.).child(tr!("压缩包内")))
                        .child(muted().child(format!(
                            "{}.zip · {} · {}",
                            name,
                            items_label(r.zip_files),
                            bytes(r.zip_bytes)
                        ))),
                )
                .child(div().w(relative(0.24)).flex_shrink_0())
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .child(strong(15.).child(tr!("同名目录")))
                        .child(muted().child(format!(
                            "{} · {} · {}",
                            name,
                            items_label(r.dir_files),
                            bytes(r.dir_bytes)
                        ))),
                ),
        );
        for (i, item) in r.rows.iter().enumerate() {
            let accent = item.state != ArchiveRowState::Matched;
            let (left_text, right_text) = match item.state {
                ArchiveRowState::Matched => (item.path.clone(), item.path.clone()),
                ArchiveRowState::Missing => (item.path.clone(), tr!("未找到").to_owned()),
                ArchiveRowState::Changed => (item.path.clone(), item.path.clone()),
                ArchiveRowState::Extra => ("—".to_owned(), item.path.clone()),
            };
            let left_size = item.zip_size.map_or_else(|| "—".to_owned(), bytes);
            let right_size = item.dir_size.map_or_else(
                || {
                    if item.state == ArchiveRowState::Missing {
                        tr!("缺失").to_owned()
                    } else {
                        "—".to_owned()
                    }
                },
                bytes,
            );
            let label_text = match item.state {
                ArchiveRowState::Matched => tr!("一致"),
                ArchiveRowState::Missing => tr!("缺少文件"),
                ArchiveRowState::Changed => tr!("内容不同"),
                ArchiveRowState::Extra => tr!("目录多出"),
            };
            let cell = |text: String, size: String, accent: bool| {
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .bg(rgb(if accent { 0xfff3e9 } else { 0xfafafb }))
                    .text_color(rgb(if accent { RUST } else { INK }))
                    .child(label(text).flex_1())
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(rgb(if accent { RUST } else { MUTED }))
                            .child(size),
                    )
            };
            let progress = if self.visual.reduced {
                1.
            } else {
                SLIDE.sample((self.visual.phase * 1.6 - i as f32 * 0.05).clamp(0., 1.))
            };
            pairs = pairs.child(
                row()
                    .gap(px(10.))
                    .child(cell(left_text, left_size, accent))
                    .child(
                        column()
                            .w(relative(0.24))
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(if accent { RUST } else { MUTED }))
                                    .child(label_text),
                            )
                            .child(
                                div()
                                    .rounded_full()
                                    .h(px(2.))
                                    .w(relative(progress))
                                    .bg(rgb(if accent { ORANGE } else { 0xd4d9e0 })),
                            ),
                    )
                    .child(cell(right_text, right_size, accent)),
            );
        }
        if r.rows.is_empty() {
            pairs = pairs.child(
                muted()
                    .py(px(18.))
                    .child(tr!("未完成完整核对，建议先保留。")),
            );
        }
        let archive_path = path.to_path_buf();
        let next = if from_plan {
            self.primary("compare-back-plan", tr!("返回方案"), cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.visual.compare_open = None;
                    this.visual.restart_motion();
                    this.navigation = motion::Reveal::new(0., 8.);
                    cx.notify();
                }))
        } else {
            self.primary("compare-next", tr!("继续带看"), cx)
                .on_click(cx.listener(|this, _, _, cx| this.change_guide(Tour::next, cx)))
        };
        column()
            .gap(px(17.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(12.))
                    .justify_between()
                    .child(strong(24.).child(tr!("压缩包与同名目录")))
                    .child(
                        self.btn("guide-back", back_label, cx)
                            .rounded(px(9.))
                            .px(px(13.))
                            .h(px(36.))
                            .border_1()
                            .border_color(rgb(0xdde1e7))
                            .bg(rgb(WHITE))
                            .child(back_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.visual.compare_open = None;
                                this.visual.restart_motion();
                                this.navigation = motion::Reveal::new(0., 8.);
                                cx.notify();
                            })),
                    ),
            )
            .child(muted().child(summary))
            .child(pairs)
            .child(
                row()
                    .flex_wrap()
                    .p(px(20.))
                    .gap(px(12.))
                    .bg(rgb(0xfff6ef))
                    .rounded(px(15.))
                    .child(spark(ORANGE, 20.))
                    .child(
                        column()
                            .flex_1()
                            .min_w(px(180.))
                            .gap(px(4.))
                            .child(strong(16.).child(message))
                            .child(
                                muted().child(tr!("核对结果只说明文件差异，不会自动勾选或清理。")),
                            ),
                    )
                    .child(
                        row().flex_wrap().gap(px(8.)).child(next).child(
                            self.secondary("compare-ask", tr!("追问"), cx)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.ask_here(Some(archive_path.clone()), w, cx)
                                })),
                        ),
                    ),
            )
    }
}

fn archive_verdict(r: &dashao_huo::archive_content_check::ArchiveCheckReport) -> &'static str {
    use dashao_huo::archive_content_check::VerdictKind::*;
    match r.verdict {
        IdenticalContent => tr!("内容一致，请确认要保留哪一份。"),
        Mismatch => tr!("两边的内容不一致，建议保留压缩包。"),
        SampledNoDifference => tr!("抽查未见差异，无法确认全部一致。"),
        InsufficientEvidence => tr!("未完成核对，建议先保留。"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proactive::{Choice, build_tour};
    use dashao_huo::ai::Decision;
    use dashao_huo::basket::Basket;
    use dashao_huo::keep::KeepList;
    use dashao_huo::model::{Advice, Entry, Kind};
    use dashao_huo::page::Page;
    use dashao_huo::scan::Update;
    use std::collections::HashMap;

    fn dir(root: &Path, name: &str, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: root.join(name),
            is_dir: true,
            size,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }

    fn complete(purpose: &str, advice: Advice) -> Decision {
        Decision {
            purpose: purpose.into(),
            advice: Some(advice),
            reason: "依据".into(),
            impact: "无".into(),
            ..Default::default()
        }
    }

    #[core::prelude::v1::test]
    fn explicit_plan_sync_tracks_include_undo_without_rewriting_manual_basket() {
        let root = PathBuf::from(r"Q:\");
        let parent = dir(&root, "GPUCache", 300);
        let child = Entry {
            name: "GPUCache".into(),
            path: parent.path.join("GPUCache"),
            is_dir: true,
            size: 100,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Clean,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("parent-cache", Advice::Clean));
        decisions.insert(child.path.clone(), complete("child-cache", Advice::Clean));
        page.apply_recognition(&decisions, &KeepList::default());
        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        let parent_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == parent.path))
            .expect("parent group")
            .key
            .clone();
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        assert!(
            tour.plan_items().is_empty(),
            "no default plan from publication"
        );

        let keep = KeepList::default();
        let mut basket = Basket::default();
        let unrelated = Entry {
            name: "manual.tmp".into(),
            path: PathBuf::from(r"Q:\Other\manual.tmp"),
            is_dir: false,
            size: 7,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        basket.toggle(&unrelated, &keep);
        let mut plan = crate::flow::ExplicitPlan::default();

        tour.choose(&parent_key, Choice::Include);
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        assert!(basket.contains(&unrelated.path));

        // Keeping the child removes the covering parent from the explicit
        // plan, but the unrelated manual pick is untouched.
        tour.choose(&child_key, Choice::Keep);
        plan.sync_from_tour(&root, &tour);
        assert!(tour.plan_items().is_empty());
        assert!(plan.entries_for(&root).is_empty());
        assert!(basket.contains(&unrelated.path));
        assert!(!basket.contains(&parent.path));

        // Undo restores the explicit Include, never silently re-checking.
        assert!(tour.undo());
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        assert!(basket.contains(&unrelated.path));
        assert!(!basket.contains(&parent.path));
        // The guide plan preview contains only the explicit plan item and
        // never merges the unrelated manual file from the basket.
        let plan_preview = basket.isolated_snapshot(&plan.entries_for(&root), &keep);
        let paths: Vec<PathBuf> = plan_preview
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        assert_eq!(paths, vec![parent.path.clone()]);
        assert!(!plan_preview.contains(&unrelated.path));
        let manual_preview = basket.snapshot();
        assert_eq!(
            manual_preview
                .entries()
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            vec![unrelated.path.clone()]
        );
        assert!(!manual_preview.contains(&parent.path));
    }

    #[core::prelude::v1::test]
    fn single_group_keep_drops_its_ticked_plan_item() {
        let root = PathBuf::from(r"Q:\");
        let parent = dir(&root, "GPUCache", 300);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("parent-cache", Advice::Clean));
        page.apply_recognition(&decisions, &KeepList::default());
        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        let key = tour.groups[0].key.clone();
        assert!(tour.plan_items().is_empty());
        let mut plan = crate::flow::ExplicitPlan::default();
        let mut basket = Basket::default();
        basket.toggle(&parent, &KeepList::default());
        assert!(basket.contains(&parent.path));

        tour.choose(&key, Choice::Include);
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);

        // Keeping the group drops the explicit plan item and the keep guard
        // removes the covering manual pick; nothing else is touched.
        tour.choose(&key, Choice::Keep);
        plan.sync_from_tour(&root, &tour);
        assert!(tour.plan_items().is_empty());
        assert!(plan.entries_for(&root).is_empty());
        let kept = crate::cleanup::kept_paths(&tour);
        let mut cleanup = crate::cleanup::Cleanup::default();
        let removed = crate::cleanup::prune_kept_conflicts(&mut basket, &mut cleanup, &kept);
        assert_eq!(removed, vec![parent.path.clone()]);
        assert!(basket.is_empty());
    }
    #[core::prelude::v1::test]
    fn keep_child_after_ticked_parent_invalidates_old_preview_and_recheck_keeps_unrelated() {
        use crate::cleanup::{Cleanup, Phase, kept_paths};
        use crate::proactive::under_root;
        use std::sync::Arc;

        let root = PathBuf::from(r"Q:\");
        let parent = dir(&root, "GPUCache", 300);
        let child = Entry {
            name: "GPUCache".into(),
            path: parent.path.join("GPUCache"),
            is_dir: true,
            size: 100,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Clean,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("缓存", Advice::Clean));
        decisions.insert(child.path.clone(), complete("保留子项", Advice::Clean));
        let keep = KeepList::default();
        page.apply_recognition(&decisions, &keep);
        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        let parent_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == parent.path))
            .expect("parent group")
            .key
            .clone();
        tour.choose(&parent_key, Choice::Include);
        let before_plan: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        assert_eq!(before_plan, vec![parent.path.clone()]);
        let mut plan = crate::flow::ExplicitPlan::default();
        plan.sync_from_tour(&root, &tour);
        assert_eq!(plan.highlight_paths(&root), vec![parent.path.clone()]);
        let unrelated = Entry {
            name: "manual.tmp".into(),
            path: PathBuf::from(r"Q:\Other\manual.tmp"),
            is_dir: false,
            size: 7,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let mut basket = Basket::default();
        basket.toggle(&parent, &keep);
        basket.toggle(&unrelated, &keep);
        let mut stale_preview = Cleanup::default();
        stale_preview.phase = Phase::Ready;
        stale_preview.items = Arc::new(basket.entries().to_vec());
        assert!(matches!(stale_preview.phase, Phase::Ready));

        // Active keep on the child: production change_guide runs
        // reconcile_guide_selection with the real Tour before/after plan
        // and kept set, and selection_changed resets the old preview.
        tour.choose(&child_key, Choice::Keep);
        let after_plan: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        assert!(after_plan.is_empty());
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);
        let (changed, removed) = reconcile_guide_selection(
            &before_plan,
            &after_plan,
            &kept,
            &mut basket,
            &mut stale_preview,
        );
        assert!(changed);
        assert_eq!(removed, vec![parent.path.clone()]);
        plan.sync_from_tour(&root, &tour);
        assert!(plan.entries_for(&root).is_empty());
        assert!(stale_preview.idle());
        assert!(stale_preview.items.is_empty());
        assert!(!stale_preview.ready());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        let fresh_items: Vec<PathBuf> = basket.entries().iter().map(|e| e.path.clone()).collect();
        assert_eq!(fresh_items, vec![unrelated.path.clone()]);
        assert_eq!((basket.len(), basket.bytes()), (1, 7));
        assert!(
            fresh_items
                .iter()
                .all(|p| !under_root(p, &child.path) && !under_root(&child.path, p))
        );

        // Undo restores the plan but never re-checks the removed parent.
        assert!(tour.undo());
        let undone_plan: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        assert_eq!(undone_plan, before_plan);
        assert!(kept_paths(&tour).is_empty());
        let mut fresh_preview = Cleanup::default();
        fresh_preview.phase = Phase::Checking;
        fresh_preview.items = Arc::new(basket.entries().to_vec());
        let (changed_undo, removed_undo) = reconcile_guide_selection(
            &undone_plan,
            &undone_plan,
            &kept_paths(&tour),
            &mut basket,
            &mut fresh_preview,
        );
        assert!(!changed_undo);
        assert!(removed_undo.is_empty());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        assert!(matches!(fresh_preview.phase, Phase::Checking));
    }

    #[core::prelude::v1::test]
    fn keep_guard_catches_manual_parent_pick_when_child_never_entered_plan() {
        use crate::cleanup::{Cleanup, Phase, kept_paths};
        use crate::proactive::under_root;

        let root = PathBuf::from(r"Q:\");
        let parent = dir(&root, "Cache", 300);
        let child = Entry {
            name: "kept".into(),
            path: parent.path.join("kept"),
            is_dir: true,
            size: 100,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Suggested,
        };
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), child.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("缓存", Advice::Clean));
        decisions.insert(
            child.path.clone(),
            complete("AI 改判子组", Advice::Suggested),
        );
        let keep = KeepList::default();
        page.apply_recognition(&decisions, &keep);
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        let child_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == child.path))
            .expect("child group")
            .key
            .clone();
        let before_plan: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        // A Suggested child is already out of the default plan, so a manual
        // table pick of the parent is not caught by old plan-diff alone.
        assert!(before_plan.is_empty());
        let unrelated = Entry {
            name: "manual.tmp".into(),
            path: PathBuf::from(r"Q:\Other\manual.tmp"),
            is_dir: false,
            size: 7,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let mut basket = Basket::default();
        basket.toggle(&parent, &keep);
        basket.toggle(&unrelated, &keep);
        let mut preview = Cleanup::default();
        preview.phase = Phase::Ready;
        preview.items = Arc::new(basket.entries().to_vec());
        // No plan shrink touches the manual pick; only the explicit Keep
        // guard below removes the covering parent.
        tour.choose(&child_key, Choice::Keep);
        let after_plan: Vec<PathBuf> = tour
            .plan_items()
            .into_iter()
            .map(|(_, e)| e.path.clone())
            .collect();
        assert!(after_plan.is_empty());
        let kept = kept_paths(&tour);
        assert_eq!(kept, vec![child.path.clone()]);
        let (changed, removed) =
            reconcile_guide_selection(&before_plan, &after_plan, &kept, &mut basket, &mut preview);
        assert!(changed);
        assert_eq!(removed, vec![parent.path.clone()]);
        assert!(preview.idle());
        assert!(!basket.contains(&parent.path));
        assert!(basket.contains(&unrelated.path));
        assert!(
            basket
                .entries()
                .iter()
                .all(|e| !under_root(&e.path, &child.path) && !under_root(&child.path, &e.path))
        );
    }

    #[core::prelude::v1::test]
    fn automatic_archive_probe_leaves_inline_question_alone() {
        // Automatic probes only cache their report; manual checks may open
        // the diff canvas and reset an inline question.
        assert!(!archive_probe_opens_canvas(true));
        assert!(archive_probe_opens_canvas(false));
    }

    #[core::prelude::v1::test]
    fn same_group_files_keep_zip_include_installer_preview_only_manual_installer() {
        use crate::cleanup::{Cleanup, Phase, kept_paths, prune_kept_conflicts};
        use std::collections::HashSet;
        use std::sync::Arc;

        let root = PathBuf::from(r"Q:\");
        let downloads = dir(&root, "Downloads", 200 * 1024 * 1024);
        let old = Some(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 86_400));
        let file = |name: &str, size: u64| Entry {
            name: name.into(),
            path: downloads.path.join(name),
            is_dir: false,
            size,
            complete: true,
            modified: old,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let archive = file("patch.zip", 11 * 1024 * 1024);
        let installer = file("setup.msi", 17 * 1024 * 1024);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![downloads.clone()]));
        page.apply(Update::Insights(vec![
            (archive.clone(), dashao_huo::insight::Facts::default()),
            (installer.clone(), dashao_huo::insight::Facts::default()),
        ]));
        page.apply(Update::Done);
        let keep = KeepList::default();
        // Same tier and same purpose on purpose: production grouping keeps
        // both independently decided files in ONE tour group.
        let decisions = HashMap::from([
            (
                downloads.path.clone(),
                complete("下载目录", Advice::Suggested),
            ),
            (
                archive.path.clone(),
                complete("下载与安装包", Advice::Suggested),
            ),
            (
                installer.path.clone(),
                complete("下载与安装包", Advice::Suggested),
            ),
        ]);
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();
        for (path, purpose) in [
            (&downloads.path, "下载目录"),
            (&archive.path, "下载与安装包"),
            (&installer.path, "下载与安装包"),
        ] {
            let i = page
                .entries
                .iter()
                .position(|e| &e.path == path)
                .expect("row");
            assert!(
                page.decision(i)
                    .is_some_and(|d| d.purpose.as_str() == purpose)
            );
            assert_eq!(page.published_tier(i), Some(Advice::Suggested));
        }

        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("same-group file tour");
        let file_group = tour
            .groups
            .iter()
            .find(|g| {
                g.items.iter().any(|e| e.path == archive.path)
                    && g.items.iter().any(|e| e.path == installer.path)
            })
            .expect("both independently decided files share one tier+purpose group");
        assert_eq!(file_group.items.len(), 2);
        assert_eq!(file_group.advice, Some(Advice::Suggested));
        assert!(file_group.evidence_from.is_none());
        let file_key = file_group.key.clone();
        let parent_key = tour
            .groups
            .iter()
            .find(|g| g.items.iter().any(|e| e.path == downloads.path))
            .expect("parent group")
            .key
            .clone();
        assert_ne!(file_key, parent_key);
        assert_eq!(tour.item_choice(&archive.path), None);
        assert_eq!(tour.item_choice(&installer.path), None);
        assert_eq!(tour.choice(&file_key), None);
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);

        let mut basket = Basket::default();
        let mut cleanup = Cleanup::default();
        let item_action = |tour: &mut Tour,
                           basket: &mut Basket,
                           cleanup: &mut Cleanup,
                           path: &Path,
                           choice: Choice| {
            let before: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            tour.choose_item(path, choice);
            let after: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            let kept = kept_paths(tour);
            reconcile_guide_selection(&before, &after, &kept, basket, cleanup)
        };
        let group_action = |tour: &mut Tour,
                            basket: &mut Basket,
                            cleanup: &mut Cleanup,
                            key: &str,
                            choice: Choice| {
            let before: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            tour.choose(key, choice);
            let after: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            let kept = kept_paths(tour);
            reconcile_guide_selection(&before, &after, &kept, basket, cleanup)
        };

        // Per-item Keep on the ZIP only, then per-item Include on the
        // installer only. The group stays whole; nothing is auto-checked.
        let (changed, removed) = item_action(
            &mut tour,
            &mut basket,
            &mut cleanup,
            &archive.path,
            Choice::Keep,
        );
        assert!(!changed && removed.is_empty());
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), None);
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);
        assert!(basket.is_empty());
        assert!(cleanup.idle() && cleanup.items.is_empty());

        let (changed, removed) = item_action(
            &mut tour,
            &mut basket,
            &mut cleanup,
            &installer.path,
            Choice::Include,
        );
        assert!(!changed && removed.is_empty());
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), installer.size);
        assert!(basket.is_empty());
        assert_eq!((basket.len(), basket.bytes()), (0, 0));
        assert!(cleanup.idle() && cleanup.items.is_empty());

        // The existing keep-guard still blocks a manually picked covering
        // parent folder before any preview can be built.
        let downloads_row = page
            .entries
            .iter()
            .find(|e| e.path == downloads.path)
            .cloned()
            .expect("parent row");
        basket.toggle(&downloads_row, &keep);
        assert!(basket.contains(&downloads.path));
        let mut guard_preview = Cleanup::default();
        guard_preview.phase = Phase::Ready;
        guard_preview.items = Arc::new(basket.entries().to_vec());
        let kept_all = crate::cleanup::all_kept_paths([&tour].into_iter());
        let removed = prune_kept_conflicts(&mut basket, &mut guard_preview, &kept_all);
        assert_eq!(removed, vec![downloads.path.clone()]);
        assert!(basket.is_empty());
        assert!(guard_preview.idle() && guard_preview.items.is_empty());

        // Only the user's manual installer pick enters the basket/preview.
        let installer_row = page
            .entries
            .iter()
            .find(|e| e.path == installer.path)
            .cloned()
            .expect("installer row");
        basket.toggle(&installer_row, &keep);
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!((basket.len(), basket.bytes()), (1, installer.size));
        assert!(!basket.contains(&archive.path));
        assert!(!basket.contains(&downloads.path));
        let mut preview = Cleanup::default();
        preview.phase = Phase::Ready;
        preview.items = Arc::new(basket.entries().to_vec());
        assert_eq!(
            preview
                .items
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(preview.selected_bytes(), installer.size);
        assert!(
            preview
                .items
                .iter()
                .all(|e| { !e.is_dir && e.path != archive.path && e.path != downloads.path })
        );

        // Switching groups, a Later revisit round and undoing a group Include
        // all preserve the by-object item decisions and the manual basket.
        tour.next();
        tour.prev();
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!((basket.len(), basket.bytes()), (1, installer.size));
        assert!(matches!(preview.phase, Phase::Ready));
        assert_eq!(preview.selected_bytes(), installer.size);

        let (changed, removed) = group_action(
            &mut tour,
            &mut basket,
            &mut cleanup,
            &parent_key,
            Choice::Include,
        );
        assert!(!changed && removed.is_empty());
        assert_eq!(tour.choice(&parent_key), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), installer.size);

        tour.choose(&file_key, Choice::Later);
        assert_eq!(tour.choice(&file_key), Some(Choice::Later));
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        let file_pos = tour
            .groups
            .iter()
            .position(|g| g.key == file_key)
            .expect("file group position");
        for _ in 0..(tour.groups.len() * 2 + 2) {
            if tour.revisiting && tour.index == file_pos {
                break;
            }
            tour.next();
        }
        assert!(
            tour.revisiting && tour.index == file_pos,
            "file group must be revisited after Later"
        );
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));

        // Undo the revisit/Later, then the parent Include, then each item.
        assert!(tour.undo());
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(tour.index, file_pos);
        assert!(!tour.revisiting);

        assert!(tour.undo());
        assert_eq!(tour.choice(&parent_key), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert_eq!(tour.item_choice(&installer.path), Some(Choice::Include));
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );

        assert!(tour.undo());
        assert_eq!(tour.item_choice(&installer.path), None);
        assert_eq!(tour.item_choice(&archive.path), Some(Choice::Keep));
        assert!(tour.plan_items().is_empty());
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);

        assert!(tour.undo());
        assert_eq!(tour.item_choice(&archive.path), None);
        assert!(kept_paths(&tour).is_empty());
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.choice(&file_key), None);
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!((basket.len(), basket.bytes()), (1, installer.size));
        assert!(matches!(preview.phase, Phase::Ready));
        assert_eq!(preview.selected_bytes(), installer.size);
    }

    #[core::prelude::v1::test]
    fn plan_difference_membership_matches_plan_list_and_capacity() {
        let root = PathBuf::from(r"Q:\");
        let parent = dir(&root, "GPUCache", 300);
        let outside = dir(&root, "Archive", 40);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![parent.clone(), outside.clone()]));
        page.apply(Update::Done);
        let mut decisions = HashMap::new();
        decisions.insert(parent.path.clone(), complete("缓存", Advice::Clean));
        decisions.insert(outside.path.clone(), complete("待看", Advice::Review));
        page.apply_recognition(&decisions, &KeepList::default());
        let mut tour = build_tour(root, 1, &[&page]).expect("tour");
        assert!(tour.plan_items().is_empty());
        let key = tour.groups[0].key.clone();
        tour.choose(&key, Choice::Include);
        let plan = tour.plan_items();
        assert_eq!(
            plan.iter().map(|(_, e)| e.path.clone()).collect::<Vec<_>>(),
            vec![parent.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), 300);
        assert!(plan_difference_in_plan(&plan, &parent.path));
        assert!(!plan_difference_in_plan(&plan, &outside.path));

        // Once the only member is explicitly kept it leaves both the plan
        // list and the plan capacity, so "保留在方案外" is then truthful.
        tour.choose(&key, Choice::Keep);
        let plan = tour.plan_items();
        assert!(plan.is_empty());
        assert_eq!(tour.plan_bytes(), 0);
        assert!(!plan_difference_in_plan(&plan, &parent.path));
    }

    #[core::prelude::v1::test]
    fn downloads_zip_keep_and_installer_include_never_auto_pick_and_preview_only_installer() {
        use crate::cleanup::{Cleanup, Phase, kept_paths};
        use std::collections::HashSet;
        use std::sync::Arc;

        let root = PathBuf::from(r"Q:\Downloads");
        let file = |name: &str, size: u64| Entry {
            name: name.into(),
            path: root.join(name),
            is_dir: false,
            size,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let archive = file("patch.zip", 11 * 1024 * 1024);
        let installer = file("setup.msi", 17 * 1024 * 1024);
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![archive.clone(), installer.clone()]));
        page.apply(Update::Done);
        let keep = KeepList::default();
        // Injected at the published-decision boundary. The real candidate /
        // loopback publication chain is already covered by
        // recognition::tests::natural_test::partial_loopback_file_candidates_publish_only_after_retry.
        // Projection, tour build, group choices, basket and preview below are
        // production code.
        let decisions = HashMap::from([
            (
                archive.path.clone(),
                complete("压缩包单文件判定", Advice::Suggested),
            ),
            (
                installer.path.clone(),
                complete("安装包单文件判定", Advice::Suggested),
            ),
        ]);
        page.apply_recognition_scoped(&decisions, &keep, true);
        page.set_ai_pending(HashSet::new());
        page.mark_ai_analyzed();
        let idx = |path: &Path| {
            page.entries
                .iter()
                .position(|e| e.path == path)
                .expect("file row")
        };
        for (path, purpose) in [
            (&archive.path, "压缩包单文件判定"),
            (&installer.path, "安装包单文件判定"),
        ] {
            let i = idx(path);
            assert!(
                page.decision(i)
                    .is_some_and(|d| d.purpose.as_str() == purpose)
            );
            assert_eq!(page.published_tier(i), Some(Advice::Suggested));
            assert!(page.published_directory_evidence(i).is_none());
        }

        let mut tour = build_tour(root.clone(), 1, &[&page]).expect("independent file tour");
        assert_eq!(tour.groups.len(), 2);
        assert!(tour.groups.iter().all(|g| {
            g.advice == Some(Advice::Suggested)
                && g.evidence_from.is_none()
                && g.items.len() == 1
                && !g.items[0].is_dir
        }));
        let key_for = |path: &Path| {
            tour.groups
                .iter()
                .find(|g| g.items.iter().any(|e| e.path == path))
                .expect("file group")
                .key
                .clone()
        };
        let archive_key = key_for(&archive.path);
        let installer_key = key_for(&installer.path);
        assert_ne!(archive_key, installer_key);
        assert_eq!(tour.choice(&archive_key), None);
        assert_eq!(tour.choice(&installer_key), None);
        assert!(tour.plan_items().is_empty());
        assert_eq!(tour.plan_bytes(), 0);

        let mut basket = Basket::default();
        let mut cleanup = Cleanup::default();
        assert!(basket.is_empty());
        assert_eq!((basket.len(), basket.bytes()), (0, 0));
        let group_action = |tour: &mut crate::proactive::Tour,
                            basket: &mut Basket,
                            cleanup: &mut Cleanup,
                            key: &str,
                            choice: Choice| {
            let before: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            tour.choose(key, choice);
            let after: Vec<PathBuf> = tour
                .plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect();
            let kept = kept_paths(tour);
            reconcile_guide_selection(&before, &after, &kept, basket, cleanup)
        };

        // Keep ZIP, then Include the installer through production
        // change_guide reconciliation: nothing is auto-checked.
        let (changed, removed) = group_action(
            &mut tour,
            &mut basket,
            &mut cleanup,
            &archive_key,
            Choice::Keep,
        );
        assert!(!changed && removed.is_empty());
        assert_eq!(tour.choice(&archive_key), Some(Choice::Keep));
        assert_eq!(tour.choice(&installer_key), None);
        assert!(basket.is_empty());

        let (changed, removed) = group_action(
            &mut tour,
            &mut basket,
            &mut cleanup,
            &installer_key,
            Choice::Include,
        );
        assert!(!changed && removed.is_empty());
        assert_eq!(tour.choice(&archive_key), Some(Choice::Keep));
        assert_eq!(tour.choice(&installer_key), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(tour.plan_bytes(), installer.size);
        assert!(basket.is_empty());
        assert_eq!((basket.len(), basket.bytes()), (0, 0));
        assert!(basket.entries().is_empty());
        assert!(cleanup.idle() && cleanup.items.is_empty());

        // Only the user's manual installer pick enters the basket/preview.
        let installer_row = page.entries[idx(&installer.path)].clone();
        basket.toggle(&installer_row, &keep);
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!((basket.len(), basket.bytes()), (1, installer.size));
        let mut preview = Cleanup::default();
        preview.phase = Phase::Ready;
        preview.items = Arc::new(basket.entries().to_vec());
        assert_eq!(
            preview
                .items
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(preview.selected_bytes(), installer.size);
        assert!(
            preview
                .items
                .iter()
                .all(|e| { !e.is_dir && e.path != archive.path && e.path != root })
        );
        assert!(!basket.contains(&archive.path));
        assert!(!basket.contains(&root));

        // Repeating either group choice and moving between groups must not
        // rewrite the explicit choices, manual pick, plan or ready preview.
        for (key, choice) in [
            (&archive_key, Choice::Keep),
            (&installer_key, Choice::Include),
        ] {
            let (changed, removed) =
                group_action(&mut tour, &mut basket, &mut cleanup, key, choice);
            assert!(!changed && removed.is_empty());
        }
        tour.next();
        tour.prev();
        assert_eq!(tour.choice(&archive_key), Some(Choice::Keep));
        assert_eq!(tour.choice(&installer_key), Some(Choice::Include));
        assert_eq!(kept_paths(&tour), vec![archive.path.clone()]);
        assert_eq!(
            tour.plan_items()
                .into_iter()
                .map(|(_, e)| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!(
            basket
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            vec![installer.path.clone()]
        );
        assert_eq!((basket.len(), basket.bytes()), (1, installer.size));
        assert!(matches!(preview.phase, Phase::Ready));
        assert_eq!(preview.selected_bytes(), installer.size);
    }
}
