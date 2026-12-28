//! Unified top navigation matching the approved 大扫货 v15 Spatial Demo aesthetic:
//! - Left: official 大扫货 circular logo + brand title + live drive badge (C: · total GB)
//! - Center-left: strictly 2-mode pill switcher (`✨ 空间概览` | `列表视图`) + contextual pill
//!   (MFT scan status in Overview; live batch progress & absorbed plan pill in AI Dial mode)
//! - Right: Undo (`↶ Z 撤销` when guiding), Growth shortcut, Recovery history, Settings, native controls
use super::*;
use std::sync::OnceLock;

const LOGO_BYTES: &[u8] = include_bytes!("../../../src/AiDiskCleaner/Assets/logo-256.png");

fn brand_logo() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_BYTES.to_vec())))
        .clone()
}

impl Browser {
    pub(super) fn atlas_topbar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vw = f32::from(window.viewport_size().width);
        let compact = vw < 920.;
        let is_overview = matches!(
            self.product_view,
            ProductView::Overview | ProductView::Growth
        );
        let is_list = matches!(
            self.product_view,
            ProductView::Files | ProductView::Cleanup
        );
        let is_recovery = self.product_view == ProductView::Recovery;
        let flow = self.flow_view();
        let guiding = flow.stage == crate::flow::FlowStage::Guiding && self.studio_tour().is_some();
        let tour_info = self.studio_tour().map(|t| {
            let batches = ai_dial::build_dial_batches(t);
            let bi = ai_dial::batch_index_for_group(&batches, t.index);
            (
                bi + 1,
                batches.len().max(1),
                t.can_undo(),
                t.plan_items().len(),
                t.plan_bytes(),
            )
        });

        let root = self.current_drive_root();
        let cap = root
            .as_ref()
            .and_then(|p| self.visual.capacity.get(p))
            .copied();
        let drive_badge = match (&root, cap) {
            (Some(r), Some((total, _))) => {
                format!("本地磁盘 ({}) · {}", launch::name(r), bytes(total))
            }
            (Some(r), None) => format!("本地磁盘 ({})", launch::name(r)),
            (None, _) if self.page.sample() => tr!("示例磁盘").to_owned(),
            (None, _) => tr!("当前磁盘").to_owned(),
        };

        let (pill_busy, pill_ready, pill_text) = if self.ai.busy() {
            (true, false, self.ai.status.clone())
        } else if self.page.busy() {
            (
                true,
                false,
                tr!("正在扫描 · 已访问 {} 项", self.page.visited),
            )
        } else if self.page.status == Status::Ready && !self.page.sample() {
            let count_str = if self.page.visited >= 10_000 {
                format!("{:.1} 万项", self.page.visited as f64 / 10_000.0)
            } else {
                format!("{} 项", self.page.visited)
            };
            (
                false,
                true,
                format!(
                    "{} · {} · {}",
                    self.page.stats.source.label(),
                    self.page.stats.duration_label(),
                    count_str
                ),
            )
        } else if self.page.sample() {
            (false, true, tr!("示例数据 · 纯本地演示").to_owned())
        } else {
            (false, false, tr!("等待扫描 · 点击开始读取磁盘").to_owned())
        };

        let overview_tab = {
            let item = column()
                .id(("product-nav", 0usize))
                .cursor_pointer()
                .h(px(32.))
                .justify_center()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if is_overview {
                            spatial_ring::RING_INK
                        } else {
                            spatial_ring::RING_MUTED
                        }))
                        .whitespace_nowrap()
                        .child(tr!("空间概览")),
                )
                .when(is_overview, |c| {
                    c.child(
                        div()
                            .w(px(44.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(rgb(spatial_ring::BRAND_ORANGE)),
                    )
                });
            self.wired("product-nav-0", item, tr!("空间概览"), cx)
                .role(Role::Tab)
                .aria_selected(is_overview)
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.product_view == ProductView::Overview && this.studio_tour().is_some() {
                        this.pause_tours_manual();
                        cx.notify();
                    } else {
                        this.activate_nav(ProductView::Overview, window, cx);
                    }
                }))
        };

        let list_tab = {
            let item = column()
                .id(("product-nav", 1usize))
                .cursor_pointer()
                .h(px(32.))
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if is_list {
                            spatial_ring::RING_INK
                        } else {
                            spatial_ring::RING_MUTED
                        }))
                        .whitespace_nowrap()
                        .child(tr!("列表视图")),
                );
            self.wired("product-nav-1", item, tr!("列表视图"), cx)
                .role(Role::Tab)
                .aria_selected(is_list)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.activate_nav(ProductView::Files, window, cx);
                }))
        };

        let recovery_btn = {
            let item = row()
                .id(("product-nav", 2usize))
                .occlude()
                .cursor_pointer()
                .justify_center()
                .h(px(32.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if is_recovery {
                            spatial_ring::RING_INK
                        } else {
                            spatial_ring::RING_MUTED
                        }))
                        .whitespace_nowrap()
                        .child(tr!("回收记录")),
                )
                .tooltip(|window, cx| Tooltip::new(tr!("回收记录")).build(window, cx));
            self.wired("product-nav-2", item, tr!("回收记录"), cx)
                .role(Role::Tab)
                .aria_selected(is_recovery)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.activate_nav(ProductView::Recovery, window, cx);
                }))
        };

        let bar_alpha = if self.visual.reduced {
            1.0
        } else {
            (self.visual.phase / 0.45).clamp(0.0, 1.0)
        };

        TitleBar::new()
            .h(px(atlas::TOPBAR_H))
            .pl_0()
            .bg(rgb(spatial_ring::BG_PEARL))
            .border_color(rgb(spatial_ring::RING_LINE))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .opacity(bar_alpha)
                    .pl(px(if compact { 14. } else { 42. }))
                    .pr(px(8.))
                    .gap(px(12.))
                    // Left: Brand Logo + Name + Drive info
                    .child(
                        row()
                            .gap(px(9.))
                            .flex_shrink_0()
                            .child(
                                img(ImageSource::Image(brand_logo()))
                                    .size(px(34.))
                                    .flex_shrink_0(),
                            )
                            .child(
                                strong(16.5)
                                    .text_color(rgb(spatial_ring::RING_INK))
                                    .whitespace_nowrap()
                                    .child(tr!("大扫货")),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(18.))
                            .opacity(0.)
                            .bg(rgb(spatial_ring::RING_LINE))
                            .flex_shrink_0(),
                    )
                    .child(
                        column()
                            .id("drive-chip")
                            .gap(px(0.))
                            .flex_shrink_0()
                            .absolute()
                            .right(px(if compact { 14. } else { 30. }))
                            .top(px(27.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show(Some(Panel::Scan), cx);
                            }))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(icon(IconName::HardDrive, spatial_ring::RING_MUTED))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(spatial_ring::RING_INK))
                                            .whitespace_nowrap()
                                            .child(drive_badge.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(spatial_ring::RING_MUTED))
                                    .whitespace_nowrap()
                                    .child(format!("当前文件夹 · {}", launch::name(&self.page.path))),
                            )
                            .when(self.drives.len() > 1 && !compact && !guiding, |r| {
                                r.child(row().ml(px(4.)).gap(px(3.)).children(
                                    self.drives.iter().enumerate().map(|(i, d)| {
                                        let path = d.clone();
                                        let name = launch::name(d);
                                        let active = self.page.path.starts_with(d);
                                        let aria: SharedString =
                                            format!("{} {}", drive_role(d), name).into();
                                        self.button(&format!("drive-{i}"), ("drive", i), aria, cx)
                                            .occlude()
                                            .h(px(22.))
                                            .px(px(6.))
                                            .rounded(px(6.))
                                            .text_size(px(11.))
                                            .when(active, |s| {
                                                s.bg(rgb(spatial_ring::BRAND_ORANGE_SOFT))
                                                    .text_color(rgb(
                                                        spatial_ring::BRAND_ORANGE_TEXT,
                                                    ))
                                            })
                                            .child(label(name))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                if this.page.path != path {
                                                    this.visit_drive(path.clone(), w, cx);
                                                }
                                                w.focus(&this.focus, cx);
                                            }))
                                    }),
                                ))
                            }),
                    )
                    // 2-View Pill Switcher (`✨ 空间概览` | `列表视图`)
                    .child(
                        row()
                            .occlude()
                            .p(px(0.))
                            .gap(px(18.))
                            .flex_shrink_0()
                            .bg(rgb(spatial_ring::BG_PEARL))
                            .border_color(rgb(spatial_ring::BG_PEARL))
                            .child(overview_tab)
                            .child(list_tab),
                    )
                    // Contextual Status Pill:
                    // - When Guiding: shows absorbed plan capsule (if >0) + batch caption (`第 1 / N 批 · 按风险从低到高`)
                    // - Otherwise: shows live MFT scan pill
                    .when(!compact && guiding, |bar| {
                        let (b_cur, b_tot, _, plan_cnt, plan_b) =
                            tour_info.unwrap_or((1, 1, false, 0, 0));
                        bar.when(plan_cnt > 0, |r| {
                            r.child(
                                row()
                                    .occlude()
                                    .id("topbar-vault-pill")
                                    .cursor_pointer()
                                    .h(px(29.))
                                    .px(px(10.))
                                    .gap(px(6.))
                                    .rounded_full()
                                    .bg(rgb(spatial_ring::BRAND_ORANGE_SOFT))
                                    .border_1()
                                    .border_color(rgb(spatial_ring::BRAND_ORANGE))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.visual.dial.orb_vault_open =
                                            !this.visual.dial.orb_vault_open;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "待确认计划 · {} 项 · {}",
                                                plan_cnt,
                                                bytes(plan_b)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(rgb(spatial_ring::BRAND_ORANGE))
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(WHITE))
                                            .child("核对"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(spatial_ring::RING_MUTED))
                                .whitespace_nowrap()
                                .child(format!("第 {b_cur} / {b_tot} 批 · 按风险从低到高")),
                        )
                    })
                    .when(!compact && !guiding, |bar| {
                        bar.child(
                            row()
                                .occlude()
                                .id("topbar-scan-status")
                                .cursor_pointer()
                                .gap(px(6.))
                                .px(px(11.))
                                .h(px(29.))
                                .rounded_full()
                                .bg(rgb(if pill_busy {
                                    spatial_ring::RING_INK
                                } else if pill_ready {
                                    spatial_ring::BRAND_ORANGE_SOFT
                                } else {
                                    0xf4f2ec
                                }))
                                .border_1()
                                .border_color(rgb(if pill_busy {
                                    spatial_ring::RING_INK
                                } else if pill_ready {
                                    spatial_ring::BRAND_ORANGE_BORDER
                                } else {
                                    spatial_ring::RING_LINE
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show(Some(Panel::Scan), cx);
                                }))
                                .child(icon(
                                    if pill_busy {
                                        IconName::Sparkles
                                    } else if pill_ready {
                                        IconName::Check
                                    } else {
                                        IconName::HardDrive
                                    },
                                    if pill_busy {
                                        spatial_ring::BRAND_ORANGE_BRIGHT
                                    } else if pill_ready {
                                        spatial_ring::BRAND_ORANGE
                                    } else {
                                        spatial_ring::RING_MUTED
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if pill_busy {
                                            WHITE
                                        } else {
                                            spatial_ring::RING_INK
                                        }))
                                        .whitespace_nowrap()
                                        .child(pill_text),
                                ),
                        )
                    })
                    .child(div().flex_1())
                    // Right controls: Undo (`Z 撤销`) when guiding, Rescan/Growth subtle icons, Clock, Settings
                    .child(
                        row()
                            .h_full()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(4.))
                            .when(guiding, |r| {
                                let can_undo = tour_info.is_some_and(|x| x.2);
                                r.when(can_undo, |r| {
                                    r.child(
                                        self.btn("guide-undo", tr!("撤销"), cx)
                                            .occlude()
                                            .h(px(29.))
                                            .px(px(10.))
                                            .rounded_full()
                                            .bg(rgb(0xf4f2ec))
                                            .border_1()
                                            .border_color(rgb(spatial_ring::RING_LINE))
                                            .gap(px(4.))
                                            .child(
                                                icon(
                                                    IconName::RotateCcw,
                                                    spatial_ring::BRAND_ORANGE_TEXT,
                                                )
                                                .with_size(px(12.5)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(spatial_ring::BRAND_ORANGE_TEXT))
                                                    .whitespace_nowrap()
                                                    .child("Z 撤销"),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dial_undo(cx);
                                            })),
                                    )
                                })
                                .child(
                                    self.btn("guide-home", tr!("返回空间概览"), cx)
                                        .occlude()
                                        .h(px(29.))
                                        .px(px(9.))
                                        .rounded_full()
                                        .bg(rgb(WHITE))
                                        .border_1()
                                        .border_color(rgb(spatial_ring::RING_LINE))
                                        .text_size(px(11.5))
                                        .text_color(rgb(spatial_ring::RING_MUTED))
                                        .child(tr!("退出转盘"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pause_tours_manual();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(!guiding && !self.page.busy() && !self.ai.busy() && !self.page.sample(), |r| {
                                r.child(
                                    self.btn("overview-rescan", tr!("刷新占用"), cx)
                                        .occlude()
                                        .size(px(32.))
                                        .px_0()
                                        .rounded(px(9.))
                                        .child(
                                            icon(IconName::RefreshCw, spatial_ring::RING_MUTED)
                                                .with_size(px(15.)),
                                        )
                                        .tooltip(|w, cx| Tooltip::new(tr!("刷新占用")).build(w, cx))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.visit(this.page.path.clone(), w, cx)
                                        })),
                                )
                            })
                            .child(recovery_btn)
                            .child(
                                self.btn("preferences", tr!("设置"), cx)
                                    .occlude()
                                    .h(px(34.))
                                    .w(px(34.))
                                    .px_0()
                                    .rounded(px(9.))
                                    .child(icon(IconName::Settings, spatial_ring::RING_INK))
                                    .tooltip(|window, cx| {
                                        Tooltip::new(tr!("设置")).build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show(Some(Panel::Preferences), cx)
                                    })),
                            ),
                    ),
            )
    }
}
