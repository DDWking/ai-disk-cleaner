//! Compact flow view model + narrow bottom decision bar.
//! The map/topbar renderer consumes `flow_view()`; this file also renders the
//! small, non-floating consent/retry prompt bar so the production entry has an
//! explicit user choice even before the map UI is assembled.

use super::*;
use crate::flow::{
    ConsentChoice, FileJumpView, FlowAction, FlowBar, FlowStage, FlowView, Takeover,
};

fn plain_status(text: &str) -> String {
    let first = text.split(['；', '。']).next().unwrap_or(text).trim();
    first.to_owned()
}

impl Browser {
    /// Minimal production interface for the map/topbar/assembly:
    /// target path, stage, plan highlights, takeover/restore, file jump,
    /// narrow bottom decision bar and short status copy.
    pub(crate) fn flow_view(&self) -> FlowView {
        let drive = self.current_drive_root();
        let pending = self.flow.pending_consent().map(Path::to_path_buf);
        let guided = self.studio_tour();
        let tour = self.current_tour();
        let compare_open = self.visual.compare_open.clone();
        let inspect = self.visual.inspect.clone();
        let ai_busy = self.ai.busy();
        let page_busy = self.page.busy();
        // Retry is offered only for the same still-authorized unfinished
        // scope; a sibling/parent page or a taken-over/new scan context must
        // not inherit the old button.
        let incomplete = self.flow.retryable_incomplete_for(&self.page.path).cloned();

        let stage = if pending.is_some() {
            FlowStage::AwaitingConsent
        } else if self.cleanup.executing() {
            FlowStage::Cleanup
        } else if self.panel == Some(Panel::Preview) {
            FlowStage::Preview
        } else if ai_busy {
            if page_busy && self.pending_analyze_root.is_some() {
                FlowStage::Scanning
            } else {
                FlowStage::Analyzing
            }
        } else if page_busy {
            FlowStage::Scanning
        } else if let Some(tour) = guided {
            if compare_open.is_some() {
                FlowStage::Compare
            } else if self.visual.plan || tour.finished {
                FlowStage::Plan
            } else {
                FlowStage::Guiding
            }
        } else if tour.is_some_and(|tour| tour.paused) {
            FlowStage::Takeover
        } else if incomplete.is_some() {
            FlowStage::Incomplete
        } else {
            FlowStage::Idle
        };

        let tour_target = guided.and_then(|tour| tour.current()).and_then(|group| {
            inspect
                .as_ref()
                .and_then(|path| {
                    group
                        .items
                        .iter()
                        .find(|entry| &entry.path == path)
                        .map(|entry| entry.path.clone())
                })
                .or_else(|| group.items.first().map(|entry| entry.path.clone()))
        });
        let panel_item = match self.panel {
            Some(Panel::Item(i)) => self.page.entries.get(i).map(|entry| entry.path.clone()),
            _ => None,
        };
        let default_target = pending
            .clone()
            .or_else(|| compare_open.clone())
            .or_else(|| inspect.clone())
            .or_else(|| tour_target.clone())
            .or_else(|| panel_item.clone())
            .or_else(|| self.flow.last_target().cloned())
            .or_else(|| (!self.page.sample()).then(|| self.page.path.clone()));
        // While the user has taken over a paused guide, the visible
        // selection is only the manual map inspect choice. It may be empty:
        // falling back to the old guide target would make the previous block
        // pop back by itself after the user collapses or clicks blank space.
        let target = if stage == FlowStage::Takeover {
            inspect.clone()
        } else {
            default_target
        };

        let scope = pending.clone().or_else(|| {
            (ai_busy && !self.ai.origin.as_os_str().is_empty()).then(|| self.ai.origin.clone())
        });
        let scope = scope.or_else(|| self.flow.last_scope().map(Path::to_path_buf));

        let plan_highlights: Vec<PathBuf> = drive
            .as_ref()
            .map(|drive| self.explicit_plan.highlight_paths(drive))
            .unwrap_or_default();

        let takeover = if tour.is_some_and(|tour| tour.paused) {
            Some(Takeover {
                target: target.clone(),
                scope: drive.clone(),
                can_restore: true,
            })
        } else if stage == FlowStage::Takeover {
            self.flow.takeover().cloned()
        } else {
            None
        };

        let jump_path = compare_open
            .clone()
            .or_else(|| inspect.clone())
            .or_else(|| panel_item.clone());
        let file_jump = jump_path.map(|path| FileJumpView {
            path,
            return_to: self.flow.return_target().or_else(|| tour_target.clone()),
        });

        let selection_count = self.flow_selection_len();
        let selection_bytes = self.flow_selection_bytes();
        let status = if pending.is_some() {
            tr!("待确认 AI 分析范围").to_owned()
        } else if ai_busy {
            let short = plain_status(&self.ai.status);
            if short.is_empty() {
                tr!("正在分析…").to_owned()
            } else {
                short
            }
        } else if page_busy {
            self.flow
                .status_text()
                .map(str::to_owned)
                .unwrap_or_else(|| tr!("正在扫描当前范围…").to_owned())
        } else if let Some(tour) = guided {
            if self.visual.compare_open.is_some() {
                tr!("正在核对差异").to_owned()
            } else if self.visual.plan || tour.finished {
                tr!("方案 {} 项 · {}", selection_count, bytes(selection_bytes))
            } else if tour.revisiting {
                tr!("回看稍后处理的项目").to_owned()
            } else {
                tr!("第 {} / {} 组", tour.index + 1, tour.groups.len())
            }
        } else if stage == FlowStage::Takeover {
            tr!("已暂停带看，可继续恢复").to_owned()
        } else if let Some(info) = incomplete
            .as_ref()
            .filter(|_| stage == FlowStage::Incomplete)
        {
            tr!("分析未完整完成 · 待处理 {} 项", info.pending).to_owned()
        } else if selection_count > 0 {
            tr!("方案 {} 项 · {}", selection_count, bytes(selection_bytes))
        } else if self.page.sample() {
            tr!("示例数据").to_owned()
        } else if self.page.status == Status::Unscanned {
            tr!("尚未扫描").to_owned()
        } else {
            tr!("本地浏览").to_owned()
        };

        let bar = match stage {
            FlowStage::AwaitingConsent => {
                let name = pending
                    .as_ref()
                    .map(|path| display_path(path))
                    .unwrap_or_else(|| tr!("当前范围").to_owned());
                Some(FlowBar {
                    title: tr!("扫描完成，是否用 AI 分析 {}？", name),
                    detail: tr!("只发送脱敏线索；配置密钥不等于授权，请明确选择本次范围。")
                        .to_owned(),
                    actions: vec![
                        FlowAction::ConsentOnce,
                        FlowAction::ConsentAlways,
                        FlowAction::ConsentLocal,
                    ],
                    status: status.clone(),
                    target: target.clone(),
                })
            }
            FlowStage::Incomplete => Some(FlowBar {
                title: tr!("分析未完整完成").to_owned(),
                detail: incomplete.as_ref().map_or_else(
                    || tr!("重试只补缺失项，不会重复请求已完成项").to_owned(),
                    |info| {
                        tr!(
                            "待处理 {} 项（失败 {} 项）；重试只补缺失项",
                            info.pending,
                            info.failed
                        )
                    },
                ),
                actions: vec![FlowAction::RetryMissing, FlowAction::OpenAi],
                status: status.clone(),
                target: target.clone(),
            }),
            FlowStage::Guiding => {
                let (title, detail, advice) = guided
                    .and_then(|tour| tour.current().map(|group| (tour, group)))
                    .map_or_else(
                        || (tr!("带看中").to_owned(), String::new(), None),
                        |(_, group)| {
                            let title = group
                                .items
                                .first()
                                .map(|entry| entry.name.clone())
                                .unwrap_or_else(|| group.title.clone());
                            let detail = target
                                .as_ref()
                                .and_then(|path| group.reasons.get(path))
                                .map(|(reason, impact)| {
                                    if impact.is_empty() {
                                        reason.clone()
                                    } else {
                                        tr!("{} · 影响：{}", reason, impact)
                                    }
                                })
                                .unwrap_or_default();
                            (title, detail, group.advice)
                        },
                    );
                let mut actions = Vec::new();
                if matches!(advice, Some(Advice::Clean | Advice::Suggested)) {
                    actions.push(FlowAction::Include);
                }
                actions.push(FlowAction::Keep);
                actions.push(FlowAction::Later);
                Some(FlowBar {
                    title,
                    detail,
                    actions,
                    status: status.clone(),
                    target: target.clone(),
                })
            }
            FlowStage::Plan => Some(FlowBar {
                title: tr!("清理方案").to_owned(),
                detail: tr!(
                    "预览清理会直接汇总你明确加入的对象，不再要求重复勾选；最终仍需你确认。"
                )
                .to_owned(),
                actions: vec![FlowAction::PreviewSelection, FlowAction::ResumeFlow],
                status: status.clone(),
                target: target.clone(),
            }),
            FlowStage::Takeover => Some(FlowBar {
                title: tr!("已暂停带看").to_owned(),
                detail: tr!("已随时让出控制；继续带看可恢复原目标").to_owned(),
                actions: vec![FlowAction::ResumeFlow],
                status: status.clone(),
                target: target.clone(),
            }),
            FlowStage::Scanning | FlowStage::Analyzing => Some(FlowBar {
                title: if stage == FlowStage::Scanning {
                    tr!("正在扫描当前范围…").to_owned()
                } else {
                    tr!("正在分析…").to_owned()
                },
                detail: self.ai.status.clone(),
                actions: if stage == FlowStage::Analyzing {
                    vec![FlowAction::PauseAnalysis, FlowAction::OpenAi]
                } else {
                    Vec::new()
                },
                status: status.clone(),
                target: target.clone(),
            }),
            FlowStage::Compare => Some(FlowBar {
                title: tr!("压缩包与同名目录核对").to_owned(),
                detail: tr!("核对结果只说明差异，不会自动勾选或清理").to_owned(),
                actions: vec![FlowAction::ResumeFlow],
                status: status.clone(),
                target: target.clone(),
            }),
            FlowStage::Preview | FlowStage::Cleanup | FlowStage::Idle => Some(FlowBar {
                title: if self.page.status == Status::Unscanned {
                    tr!("尚未扫描").to_owned()
                } else if stage == FlowStage::Cleanup {
                    self.cleanup.summary()
                } else if selection_count > 0 {
                    tr!("方案 {} 项 · {}", selection_count, bytes(selection_bytes))
                } else {
                    tr!("本地扫描结果").to_owned()
                },
                detail: if selection_count > 0 {
                    tr!("预览清理会直接汇总你明确加入的对象，不再要求重复勾选；最终仍需你确认。")
                        .to_owned()
                } else {
                    String::new()
                },
                actions: if selection_count > 0 {
                    vec![FlowAction::PreviewSelection]
                } else {
                    Vec::new()
                },
                status: status.clone(),
                target: target.clone(),
            }),
        };

        FlowView {
            target,
            scope: scope.or_else(|| drive.clone()),
            stage,
            plan_highlights,
            takeover,
            file_jump,
            bar,
            status,
        }
    }

    /// Rendered narrow prompt bar for the explicit consent/retry decisions.
    /// Normal guide/plan layouts keep their existing geometry; the map agent
    /// can render other `FlowBar` actions from `flow_view().bar` in the map.
    pub(crate) fn flow_prompt_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let view = self.flow_view();
        let bar = view.bar?;
        let prompt = bar.actions.iter().any(|action| {
            matches!(
                action,
                FlowAction::ConsentOnce
                    | FlowAction::ConsentAlways
                    | FlowAction::ConsentLocal
                    | FlowAction::RetryMissing
            )
        });
        if !prompt {
            return None;
        }
        let mut actions = row().gap(px(8.)).flex_wrap();
        for action in &bar.actions {
            match action {
                FlowAction::ConsentOnce => {
                    let label = tr!("仅本次分析");
                    actions = actions.child(
                        self.btn("flow-consent-once", label, cx)
                            .h(px(32.))
                            .px(px(12.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flow_consent_choice(ConsentChoice::OneTime, cx)
                            })),
                    );
                }
                FlowAction::ConsentAlways => {
                    let label = tr!("此范围以后自动分析");
                    actions = actions.child(
                        self.btn("flow-consent-always", label, cx)
                            .h(px(32.))
                            .px(px(12.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flow_consent_choice(ConsentChoice::Always, cx)
                            })),
                    );
                }
                FlowAction::ConsentLocal => {
                    let label = tr!("仅本地浏览");
                    actions = actions.child(
                        self.btn("flow-consent-local", label, cx)
                            .h(px(32.))
                            .px(px(12.))
                            .text_color(rgb(MUTED))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flow_consent_choice(ConsentChoice::LocalOnly, cx)
                            })),
                    );
                }
                FlowAction::RetryMissing => {
                    let label = tr!("仅重试缺失项");
                    actions = actions.child(
                        self.btn("flow-retry-missing", label, cx)
                            .h(px(32.))
                            .px(px(12.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| this.flow_retry_missing(cx))),
                    );
                }
                FlowAction::OpenAi => {
                    let label = tr!("打开 AI 面板");
                    actions = actions.child(
                        self.btn("flow-open-ai", label, cx)
                            .h(px(32.))
                            .px(px(12.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx))),
                    );
                }
                _ => {}
            }
        }
        Some(
            column()
                .absolute()
                .left(px(24.))
                .bottom(px(22.))
                .w(px(520.))
                .px(px(14.))
                .py(px(11.))
                .gap(px(4.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE).opacity(0.98))
                .shadow(vec![
                    BoxShadow::new(
                        px(0.),
                        px(12.),
                        rgb(0x27272a).opacity(0.10).into(),
                    )
                    .blur_radius(px(22.)),
                ])
                .child(
                    row()
                        .gap(px(10.))
                        .items_center()
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK))
                                        .child(bar.title),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child(bar.detail),
                                ),
                        )
                        .child(actions),
                ),
        )
    }

    #[allow(dead_code)]
    pub(crate) fn flow_return_to_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, target)) = self.flow.take_return() else {
            return;
        };
        if self.page.path != page {
            self.visit(page, window, cx);
        }
        if let Some(drive) = self.current_drive_root()
            && let Some(tour) = self.tours.get_mut(&drive)
        {
            if let Some(index) = tour
                .groups
                .iter()
                .position(|group| group.items.iter().any(|entry| entry.path == target))
            {
                tour.index = index;
                tour.revisiting = false;
                tour.finished = false;
            }
            tour.paused = false;
        }
        self.flow.resume();
        self.visual.reset();
        self.visual.inspect = Some(target);
        self.product_view = ProductView::Overview;
        self.show(None, cx);
        self.navigation = motion::Reveal::new(0., 9.);
        cx.notify();
    }
}
