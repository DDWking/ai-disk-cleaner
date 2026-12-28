use super::*;
mod ai_panel;
pub(crate) mod detail;
mod flow_bar;
mod growth;
mod guide;
#[allow(dead_code)]
mod studio;
pub(crate) use studio::VisualState;
use studio::*;
#[allow(dead_code)]
mod atlas;
mod overview;
mod paths;
mod purpose;
mod recovery;
pub(crate) mod ai_dial;
mod ai_dial_view;
pub(crate) mod spatial_ring;
mod topbar;
use crate::theme::LIGHT;
use cleanup::{Note, Phase};
use dashao_huo::preflight;
use dashao_huo::tr;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    assets::IconName,
    component::{Icon, Sizable, TitleBar},
};
use motion::{CHECK, DRAWER, SLIDE, tween};
pub(super) use purpose::PurposeEdit;
// Theme roles stay available as constants for the dense layout code below;
// switching themes only changes which palette these resolve to.
const INK: u32 = LIGHT.ink;
const MUTED: u32 = LIGHT.muted;
const ORANGE: u32 = LIGHT.orange;
const RUST: u32 = LIGHT.rust;
const TINT: u32 = LIGHT.tint;
const SIDE: u32 = LIGHT.side;
const LINE: u32 = LIGHT.line;
const WHITE: u32 = LIGHT.white;
const TAB_HEIGHT: f32 = 30.;
/// Uniform list row heights. `uniform_list` measures row 0 once per
/// render and requires one height for every row, so a page whose
/// tallest row carries all three stacked hints (Clean/Suggested/
/// Review, 3 x 15px lines) uses the taller row for the whole page
/// instead of letting that one row's hints paint over its neighbors.
const ROW_HEIGHT: f32 = 38.;
const ROW_HEIGHT_TALL: f32 = 49.;
const HEADING_HEIGHT: f32 = 38.;
const RAIL: f32 = 202.;
const RAIL_COMPACT: f32 = 70.;
const RAIL_BREAKPOINT: f32 = 960.;
fn compact_window(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < RAIL_BREAKPOINT
}
fn rail_width(compact: bool) -> f32 {
    if compact { RAIL_COMPACT } else { RAIL }
}
struct GroupDisplay {
    key: &'static str,
    arrow: IconName,
    count: String,
    size: String,
    summary: Option<String>,
    purpose: String,
    picked: Option<String>,
    description: String,
}
fn row() -> Div {
    div().flex().flex_row().items_center()
}
// Share the same column boundaries between the sortable header and every list row.
fn table_cell(sort: Sort) -> Div {
    let cell = row().h_full();
    match sort {
        Sort::Name | Sort::Kind => cell
            .flex_1()
            .flex_grow(if sort == Sort::Name { 11. } else { 9. })
            .min_w_0()
            .mr(px(18.)),
        Sort::Date => cell.w(px(104.)).flex_shrink_0(),
        Sort::Size => cell.w(px(88.)).flex_shrink_0().justify_end(),
    }
}
fn advice_dot(advice: Advice) -> Div {
    div()
        .rounded_full()
        .size(px(6.))
        .flex_shrink_0()
        .bg(rgb(match advice {
            Advice::Clean => 0x229674,
            Advice::Suggested => 0xe99026,
            Advice::Review => 0x949494,
            Advice::Protected => 0x8c98b2,
        }))
}
fn column() -> Div {
    div().flex().flex_col().min_h_0()
}
fn icon(name: IconName, color: u32) -> Icon {
    Icon::new(name).with_size(px(16.)).text_color(rgb(color))
}
fn control(id: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .gap(px(6.))
        .justify_center()
        .rounded(px(6.))
        .h(px(30.))
        .px(px(9.))
        .hover(|s| s.bg(rgb(LIGHT.control_hover)))
        .active(|s| s.bg(rgb(LIGHT.control_active)).pt(px(2.)))
}
fn label(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}
fn display_path(path: &std::path::Path) -> String {
    // Give the text layout a break point between path components.
    path.to_string_lossy().replace('\\', "\\\u{200b}")
}
/// Count label with English singular/plural agreement (Chinese keeps `项`).
pub(super) fn items_label(count: usize) -> String {
    if count == 1 {
        tr!("1 项").to_owned()
    } else {
        tr!("{} 项", count)
    }
}
/// Cleanup list header label with singular/plural agreement for items and groups.
pub(super) fn items_groups_label(items: usize, groups: usize) -> String {
    match (items == 1, groups == 1) {
        (true, true) => tr!("1 项 · 1 组").to_owned(),
        (true, false) => tr!("1 项 · {} 组", groups),
        (false, true) => tr!("{} 项 · 1 组", items),
        (false, false) => tr!("{} 项 · {} 组", items, groups),
    }
}
fn heading(text: &'static str) -> Div {
    div()
        .h(px(HEADING_HEIGHT))
        .flex_shrink_0()
        .pt(px(14.))
        .pb(px(6.))
        .px(px(10.))
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(text)
}

impl Browser {
    fn finish_drawer_resize(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((start, width)) = self.resizing.take() {
            self.panel_width = (width + start - f32::from(event.position.x)).clamp(286., 620.);
            cx.notify();
        }
    }

    fn resize_drawer(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((start, width)) = self.resizing {
            if event.pressed_button == Some(MouseButton::Left) {
                self.panel_width = (width + start - f32::from(event.position.x)).clamp(286., 620.);
                cx.notify();
            } else {
                self.resizing = None;
            }
        }
    }
    fn focusable(&self, key: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.focus_handles
            .borrow_mut()
            .entry(key.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }
    /// Gives an existing interactive element a tab stop, a stable accessibility
    /// id, a name for screen readers and a visible keyboard focus ring.
    fn wired(
        &self,
        key: &str,
        elem: Stateful<Div>,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.focusable(key, cx);
        elem.accessibility_id(key.to_owned())
            .aria_label(name.into())
            .track_focus(&handle)
            .focus_visible(|s| s.border_1().border_color(rgb(ORANGE)))
    }
    /// A keyboard reachable button with the standard control look.
    fn button(
        &self,
        key: &str,
        elem: impl Into<ElementId>,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.button_hover(key, elem, name, LIGHT.control_hover, cx)
    }
    fn button_hover(
        &self,
        key: &str,
        elem: impl Into<ElementId>,
        name: impl Into<SharedString>,
        hover: u32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.focusable(key, cx);
        row()
            .id(elem)
            .cursor_pointer()
            .gap(px(6.))
            .justify_center()
            .rounded(px(6.))
            .h(px(30.))
            .px(px(9.))
            .hover(|s| s.bg(rgb(hover)))
            .active(|s| s.bg(rgb(LIGHT.control_active)).pt(px(2.)))
            .accessibility_id(key.to_owned())
            .role(Role::Button)
            .aria_label(name.into())
            .track_focus(&handle)
            .focus_visible(|s| s.border_1().border_color(rgb(ORANGE)))
    }
    fn btn(
        &self,
        key: &'static str,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.button(key, key, name, cx)
    }
    fn export_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.btn("export-scan", tr!("导出扫描诊断"), cx)
            .bg(rgb(TINT))
            .text_color(rgb(RUST))
            .child(icon(IconName::Download, RUST))
            .child(tr!("导出扫描诊断"))
            .on_click(cx.listener(|this, _, _, cx| this.diagnostics(true, cx)))
    }
    fn drawer(
        &self,
        panel: Panel,
        width: f32,
        amount: f32,
        offset: motion::Offset,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let detail = |key: &'static str, value: String| {
            row()
                .h(px(38.))
                .gap(px(12.))
                .border_b_1()
                .border_color(rgb(LINE))
                .justify_between()
                .child(div().text_color(rgb(MUTED)).child(key))
                .child(label(value))
        };
        let mut body = column().p(px(20.)).gap(px(6.)).flex_shrink_0();
        if matches!(panel, Panel::Item(_) | Panel::Keep)
            && let Some(error) = &self.keep_error
        {
            body = body
                .child(div().text_color(rgb(RUST)).child(error.clone()))
                .child(
                    self.btn("retry-keep", tr!("重新加载白名单"), cx)
                        .child(icon(IconName::RefreshCw, RUST))
                        .child(tr!("重新加载白名单"))
                        .on_click(cx.listener(|this, _, _, cx| this.update_keep(None, cx))),
                );
        }
        let title = match panel {
            Panel::Preferences => {
                body = body
                    .child(
                        self.btn("open-about", tr!("关于"), cx)
                            .child(icon(IconName::Info, MUTED))
                            .child(tr!("关于"))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.show(Some(Panel::About), cx)),
                            ),
                    )
                    .child(self.preferences_panel(cx));
                tr!("设置")
            }
            Panel::About => {
                let name = div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("大扫货"));
                let description = tr!(
                    "异常记录仅保存在本机。导出包含扫描统计和会话 Token 用量，不含文件路径、密钥或日志原文。"
                );
                let back = self
                    .btn("about-back", tr!("返回设置"), cx)
                    .child(icon(IconName::ArrowLeft, MUTED))
                    .child(tr!("返回设置"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.show(Some(Panel::Preferences), cx)),
                    );
                let open = self
                    .btn("open-diagnostics", tr!("打开诊断目录"), cx)
                    .child(icon(IconName::FolderOpen, MUTED))
                    .child(tr!("打开诊断目录"))
                    .on_click(cx.listener(|this, _, _, cx| this.diagnostics(false, cx)));
                body = body
                    .child(row().child(back))
                    .child(row().gap(px(10.)).child(spark(ORANGE, 28.)).child(name))
                    .child(detail(tr!("版本"), env!("CARGO_PKG_VERSION").to_owned()))
                    .child(detail(tr!("平台"), "Windows x64 · Rust / GPUI".to_owned()))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child("© 2026 DDWking · MIT License"),
                    )
                    .child(heading(tr!("本地诊断")))
                    .child(div().text_color(rgb(MUTED)).child(description))
                    .child(self.export_button(cx))
                    .child(open);
                tr!("关于")
            }
            Panel::Ai => {
                body = body.child(self.ai_panel(cx));
                tr!("AI 分析")
            }
            Panel::Keep => {
                body = body
                    .child(
                        row()
                            .justify_between()
                            .child(
                                label(tr!("已保护 {} 项", self.keep.paths().len()))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                self.btn(
                                    "read-keep",
                                    if self.keep_busy {
                                        tr!("同步中")
                                    } else {
                                        tr!("刷新")
                                    },
                                    cx,
                                )
                                .child(icon(IconName::RefreshCw, MUTED))
                                .child(if self.keep_busy {
                                    tr!("同步中")
                                } else {
                                    tr!("刷新")
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.update_keep(None, cx))),
                            ),
                    )
                    .when(self.keep_loaded || self.keep_error.is_some(), |s| {
                        let enabled = !self.keep_busy && !self.cleanup.executing();
                        s.child(
                            row()
                                .gap(px(6.))
                                .justify_end()
                                .child(if self.keep_confirm_clear {
                                    row()
                                        .gap(px(6.))
                                        .child(
                                            self.btn("clear-keep-cancel", tr!("取消"), cx)
                                                .child(tr!("取消"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.keep_confirm_clear = false;
                                                    this.pending_focus = Some("clear-keep");
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            self.btn(
                                                "clear-keep-confirm",
                                                tr!("确认清空白名单"),
                                                cx,
                                            )
                                            .bg(rgb(TINT))
                                            .text_color(rgb(RUST))
                                            .when(enabled, |s| {
                                                s.on_click(cx.listener(|this, _, _, cx| {
                                                    this.clear_keep(cx);
                                                }))
                                            })
                                            .when(!enabled, |s| s.opacity(0.4))
                                            .child(tr!("确认清空白名单")),
                                        )
                                } else {
                                    row().gap(px(6.)).child(
                                        self.btn("clear-keep", tr!("清空白名单"), cx)
                                            .text_color(rgb(RUST))
                                            .when(enabled, |s| {
                                                s.on_click(cx.listener(|this, _, _, cx| {
                                                    this.keep_confirm_clear = true;
                                                    this.pending_focus = Some("clear-keep-cancel");
                                                    cx.notify();
                                                }))
                                            })
                                            .when(!enabled, |s| s.opacity(0.4))
                                            .child(icon(IconName::Trash, RUST))
                                            .child(tr!("清空白名单")),
                                    )
                                }),
                        )
                    })
                    .when(self.keep_loaded && self.keep.paths().is_empty(), |s| {
                        s.child(
                            div()
                                .pt(px(18.))
                                .text_color(rgb(MUTED))
                                .child(tr!("白名单为空")),
                        )
                    })
                    .children(self.keep.paths().iter().enumerate().map(|(index, path)| {
                        let path = path.clone();
                        let remove_key = format!("keep-remove-{index}");
                        let remove_name = tr!("移出白名单：{}", path.display());
                        let remove_label = tr!("移出白名单");
                        column()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .py(px(10.))
                            .gap(px(4.))
                            .flex_shrink_0()
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(icon(IconName::Lock, MUTED))
                                    .child(
                                        label(
                                            path.file_name()
                                                .unwrap_or_default()
                                                .to_string_lossy()
                                                .into_owned(),
                                        )
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(self.locate_button("keep", index, &path, cx))
                                    .child(
                                        self.wired(
                                            &remove_key,
                                            row()
                                                .id(("remove-keep", index))
                                                .rounded(px(5.))
                                                .px(px(6.))
                                                .h(px(26.))
                                                .flex_shrink_0()
                                                .text_color(rgb(RUST))
                                                .child(remove_label),
                                            remove_name,
                                            cx,
                                        )
                                        .when(
                                            self.keep_loaded && !self.keep_busy,
                                            |s| {
                                                s.cursor_pointer()
                                                    .hover(|s| s.bg(rgb(TINT)))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.pending_focus = Some("close");
                                                        this.update_keep(
                                                            Some((path.clone(), false)),
                                                            cx,
                                                        )
                                                    }))
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(self.keep.paths()[index].display().to_string()),
                            )
                    }));
                tr!("白名单")
            }
            Panel::Item(_) if !self.drill.stack.is_empty() => {
                if let Some(item) = self.drill.stack.last() {
                    body = body.child(self.drill_child(item, detail, cx));
                }
                tr!("项目详情")
            }
            Panel::Item(i) => {
                let e = &self.page.entries[i];
                let checked = self.basket.contains(&e.path);
                let browse_only = self.page.browse_only(i);
                body = body
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon(
                                if e.is_dir {
                                    IconName::Folder
                                } else {
                                    IconName::File
                                },
                                ORANGE,
                            ))
                            .child(
                                label(e.name.clone())
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_size(px(12.))
                            .pb(px(10.))
                            .child(display_path(&e.path)),
                    )
                    .when(
                        e.is_dir && !self.page.sample() && !locations::bin_root(&e.path),
                        |s| s.child(self.drill_tabs(cx)),
                    );
                if self.drill.preview {
                    body = body.child(self.drill_list(cx));
                } else {
                    body = body
                        .when(
                            (e.is_dir && e.kind == Kind::Other)
                                || self.page.purpose(i).is_some()
                                || self.can_edit_purpose(i),
                            |s| s.child(self.purpose_panel(i, cx)),
                        )
                        .child(detail(tr!("用途分类"), e.kind.label().into()))
                        .when(self.page.published_tier(i).is_some(),|s|s.child(detail(tr!("清理建议"),self.page.advice_label(i).into())))
                        .child(detail(
                            tr!("分类来源"),
                            self.page.advice_source_label(i).into(),
                        ))
                        .child(detail(tr!("最近修改"), date(e.modified)))
                        .child(detail(tr!("大小"), self.amount(i)))
                        .when(
                            self.page.published_tier(i).is_some() && e.is_dir && e.complete && self.page.category_bytes(i) < e.size,
                            |s| {
                                s.child(detail(
                                    tr!("本类计入"),
                                    bytes(self.page.category_bytes(i)),
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child(tr!(
                                            "文件夹行显示整夹占用；内部其他类别的子项各自计入本类，父子不重复计算。"
                                        )),
                                )
                            },
                        )
                        .when_some(self.drill.used.filter(|_| e.complete), |s, n| {
                            s.child(detail(
                                tr!("占磁盘已用空间"),
                                format!("{:.1}%", 100. * e.size as f64 / n as f64),
                            ))
                        })
                        .when_some(self.page.decision(i), |s, decision| {
                            s.when(!decision.reason.is_empty(), |s| {
                                s.child(div().pt(px(8.)).child(tr!("AI 判断依据：{}", decision.reason)))
                            })
                            .when(!decision.impact_text().is_empty(), |s| {
                                s.child(
                                    div()
                                        .text_color(rgb(RUST))
                                        .child(tr!("清理影响：{}", decision.impact_text())),
                                )
                            })
                            .when(
                                !decision.risk.is_empty()
                                    && decision.risk != decision.impact_text(),
                                |s| {
                                    s.child(
                                        div()
                                            .text_color(rgb(RUST))
                                            .child(tr!("风险：{}", decision.risk)),
                                    )
                                },
                            )
                        })
                        .when_some(self.page.published_directory_evidence(i), |s, (source, decision)| {
                            s.child(
                                div()
                                    .pt(px(8.))
                                    .child(tr!("目录证据明细（非独立判定）")),
                            )
                            .when(!decision.purpose.trim().is_empty(), |s| {
                                s.child(div().child(tr!(
                                    "所属目录用途：{}",
                                    decision.purpose.trim()
                                )))
                            })
                            .when(!decision.reason.is_empty(), |s| {
                                s.child(div().child(tr!(
                                    "所属目录判断依据：{}",
                                    decision.reason
                                )))
                            })
                            .when(!decision.impact_text().is_empty(), |s| {
                                s.child(
                                    div()
                                        .text_color(rgb(RUST))
                                        .child(tr!(
                                            "所属目录清理影响：{}",
                                            decision.impact_text()
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(tr!(
                                        "来源目录：{}（{}）· 不是对此文件的独立判定。",
                                        launch::name(source),
                                        display_path(source)
                                    )),
                            )
                        })
                        .child(self.btn("detail-ai",tr!("追问此项"),cx).child(tr!("追问此项")).on_click(cx.listener(move |this,_,w,cx|{let path=this.page.entries[i].path.clone();this.show(None,cx);this.ask_here(Some(path),w,cx);})))
                        .when(self.page.ai_pending(i), |s| {
                            s.child(
                                div()
                                    .pt(px(8.))
                                    .text_color(rgb(RUST))
                                    .child(tr!("AI 状态：本次分析未完成此项（失败、无效或未开始），可重试；未完成不会默认列为可清理。")),
                            )
                            .child(
                                self.btn("detail-ai-retry", tr!("重新分析"), cx)
                                    .child(tr!("重新分析"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_ai(None, cx)
                                    })),
                            )
                        })
                        .child(
                            div().py(px(10.)).text_color(rgb(MUTED)).child(
                                if self.keep.contains(&e.path) {
                                    tr!("此项目已加入白名单。")
                                } else if !self.page.mixed_folder(i) && self.keep.covers(&e.path) {
                                    tr!("此项目位于白名单目录内，或包含白名单中的项目。")
                                } else {
                                    // page::explanation() already gives the local
                                    // basis before analysis; the source line
                                    // above states whether it is AI-confirmed.
                                    if self.page.published_tier(i).is_some()||e.advice==Advice::Protected{self.page.explanation(i)}else{tr!("尚无 AI 判断，可手动核对文件。")}
                                }
                                .to_owned(),
                            ),
                        );
                    if !self.cleanup.executing()
                        && (self.page.sample() || (self.keep_loaded && !self.keep_busy))
                    {
                        if self.basket.last_copy(&e.path) {
                            body = body.child(
                                div()
                                    .text_color(rgb(RUST))
                                    .child(tr!("此项包含最后一份未选中的副本，已保留。")),
                            );
                        } else if e.advice != Advice::Protected
                            && e.complete
                            && (!browse_only || checked)
                            && (!self.basket.covered(&e.path) || checked)
                        {
                            let mark_label = if checked {
                                tr!("取消选择")
                            } else {
                                tr!("选择此项")
                            };
                            body = body.child(
                                self.btn("mark", mark_label, cx)
                                    .bg(rgb(TINT))
                                    .text_color(rgb(RUST))
                                    .child(mark_label)
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.toggle(i, cx)),
                                    ),
                            );
                        }
                        let pinned = self.keep.contains(&e.path);
                        let covering = if pinned {
                            None
                        } else {
                            self.keep.covering(&e.path)
                        };
                        if !self.page.sample()
                            && (pinned || covering.is_some() || e.advice != Advice::Protected)
                        {
                            let (target, add, text, tip): (PathBuf, bool, String, Option<String>) =
                                if pinned {
                                    (e.path.clone(), false, tr!("移出白名单").to_owned(), None)
                                } else if let Some(ancestor) = covering {
                                    let tip = tr!(
                                        "将上级目录移出白名单，影响其下所有子项：{}",
                                        ancestor.display()
                                    );
                                    (
                                        ancestor,
                                        false,
                                        tr!("将上级目录移出白名单").to_owned(),
                                        Some(tip),
                                    )
                                } else {
                                    (e.path.clone(), true, tr!("加入白名单").to_owned(), None)
                                };
                            body = body.child(
                                self.btn("keep", text.clone(), cx)
                                    .when_some(tip, |s, tip| {
                                        s.tooltip(move |w, cx| {
                                            Tooltip::new(tip.clone()).build(w, cx)
                                        })
                                    })
                                    .child(icon(IconName::Lock, MUTED))
                                    .child(text)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_keep(Some((target.clone(), add)), cx);
                                    })),
                            );
                        }
                    }
                    if !self.page.sample() {
                        if locations::bin_root(&e.path) {
                            body = body.child(self.bin_controls(cx));
                        } else {
                            body = body.child(self.location_actions("item", i, &e.path, true, cx));
                        }
                    }
                }
                tr!("项目详情")
            }
            Panel::Preview => {
                let state = &self.cleanup;
                let done = state.phase == Phase::Done;
                let frozen = done || state.executing();
                let live_items = if frozen {
                    Vec::new()
                } else {
                    self.flow_selection_entries()
                };
                let items = if frozen {
                    state.items.as_slice()
                } else {
                    live_items.as_slice()
                };
                let range = review_range(self.preview_page, items.len());
                let total = if frozen {
                    items
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| {
                            !done
                                || matches!(
                                    state.notes.get(*i),
                                    Some(Note::Recycled | Note::Uncertain(_))
                                )
                        })
                        .fold(0u64, |n, (_, e)| n.saturating_add(e.size))
                } else {
                    live_items
                        .iter()
                        .fold(0u64, |n, e| n.saturating_add(e.size))
                };
                body = body
                    .child(
                        div()
                            .text_size(px(23.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(bytes(total)),
                    )
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .pb(px(10.))
                            .child(if self.page.sample() {
                                tr!("示例数据 · 已选 {} 项，仅预览", items.len())
                            } else {
                                state.summary()
                            }),
                    )
                    .when_some(state.message.clone(), |s, m| {
                        s.child(div().text_color(rgb(RUST)).child(m))
                    })
                    .when(
                        done && state
                            .notes
                            .iter()
                            .any(|note| matches!(note, Note::Uncertain(_))),
                        |s| {
                            s.child(div().text_size(px(12.)).text_color(rgb(RUST)).child(tr!(
                                "有项报错但路径已消失，无法确认是否进了回收站，请到回收站核对。"
                            )))
                        },
                    )
                    .when(!frozen && !state.reminders.is_empty(), |s| {
                        s.child(
                            column()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(rgb(RUST))
                                .children(
                                    state.reminders.iter().map(|note| div().child(note.clone())),
                                ),
                        )
                    })
                    .when(state.busy(), |s| {
                        let progress = (state.position as f32
                            + state.percent.unwrap_or_default() as f32 / 100.)
                            / items.len().max(1) as f32;
                        s.child(
                            div()
                                .h(px(3.))
                                .w_full()
                                .bg(rgb(LINE))
                                .child(div().h_full().w(relative(progress)).bg(rgb(ORANGE))),
                        )
                        .child(label(
                            state
                                .items
                                .get(state.position)
                                .map_or_else(String::new, |e| e.name.clone()),
                        ))
                        .child(
                            self.btn("stop-job", tr!("停止"), cx)
                                .child(icon(IconName::X, MUTED))
                                .child(tr!("停止"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cleanup.stop();
                                    cx.notify();
                                })),
                        )
                    })
                    .when(state.ready(), |s| {
                        let executable = state.executable();
                        let sensitive = state.sensitive_count();
                        let live = items
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| matches!(state.notes.get(*i), Some(Note::Checked(_))))
                            .map(|(_, e)| e);
                        let reminder = if live.clone().any(|e| e.advice == Advice::Review) {
                            tr!("请核对所选路径和个人资料。")
                        } else if live.clone().any(|e| e.is_dir) {
                            tr!("所选文件夹内的全部内容将一起移入回收站。")
                        } else {
                            tr!("移入回收站后仍会占用磁盘空间。")
                        };
                        let mut section = s.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(RUST))
                                .child(reminder),
                        );
                        let checked_text = if executable == 1 {
                            tr!("已核对通过 1 项 · {}", bytes(state.checked_bytes()))
                        } else {
                            tr!(
                                "已核对通过 {} 项 · {}",
                                executable,
                                bytes(state.checked_bytes())
                            )
                        };
                        section = section.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(checked_text),
                        );
                        if executable < items.len() {
                            section = section.child(
                                div().text_size(px(12.)).text_color(rgb(MUTED)).child(tr!(
                                    "跳过 {} 项未通过检查的项目 · {}",
                                    state.skipped_count(),
                                    bytes(state.skipped_bytes())
                                )),
                            );
                        }
                        if sensitive > 0 {
                            section = section.child(
                                div().text_size(px(12.)).text_color(rgb(RUST)).child(tr!(
                                    "其中 {} 项为敏感位置（软件目录 / 用户目录根等），请核对。",
                                    sensitive
                                )),
                            );
                        }
                        if sensitive > 0 && !state.sensitive_ack {
                            section.child(
                                self.btn("sensitive-ack", tr!("已核对敏感位置，继续"), cx)
                                    .bg(rgb(SIDE))
                                    .text_color(rgb(RUST))
                                    .child(icon(IconName::Lock, RUST))
                                    .child(tr!("已核对敏感位置，继续"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cleanup.sensitive_ack = true;
                                        this.pending_focus = Some("recycle-confirm");
                                        cx.notify();
                                    })),
                            )
                        } else {
                            let confirm_label = if executable == 1 {
                                tr!("确认移入回收站 · 1 项").to_owned()
                            } else {
                                tr!("确认移入回收站 · {} 项", executable)
                            };
                            section.child(
                                self.button_hover(
                                    "recycle-confirm",
                                    "recycle-confirm",
                                    confirm_label.clone(),
                                    RUST,
                                    cx,
                                )
                                .h(px(34.))
                                .bg(rgb(ORANGE))
                                .text_color(rgb(WHITE))
                                .child(icon(IconName::Trash, WHITE))
                                .child(confirm_label)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.begin_cleanup(true, cx)),
                                ),
                            )
                        }
                    })
                    .when(state.phase == Phase::Ready && !state.ready(), |s| {
                        s.child(div().text_size(px(12.)).text_color(rgb(RUST)).child(tr!(
                            "没有项目通过核对，无法回收。请关闭占用相关程序后重新检查。"
                        )))
                        .child(
                            self.btn("retry-plan", tr!("重新检查"), cx)
                                .bg(rgb(SIDE))
                                .child(icon(IconName::RefreshCw, MUTED))
                                .child(tr!("重新检查"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.begin_cleanup(false, cx)),
                                ),
                        )
                    })
                    .when(done, |s| {
                        s.child(
                            self.btn("dismiss-job", tr!("完成"), cx)
                                .bg(rgb(SIDE))
                                .child(tr!("完成"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.show(None, cx);
                                    w.focus(&this.focus, cx);
                                })),
                        )
                    })
                    .child(self.review_pager(range.start, items.len(), cx))
                    .children(range.map(|i| {
                        let e = &items[i];
                        let path = e.path.clone();
                        let remove_key = format!("preview-remove-{i}");
                        let remove_name = tr!("从选择中移除：{}", e.name);
                        column()
                            .id(("preview-item", i))
                            .accessibility_id(format!("preview-item-{i}"))
                            .role(Role::ListItem)
                            .aria_label(e.name.clone())
                            .gap(px(4.))
                            .py(px(8.))
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(icon(
                                        if e.is_dir {
                                            IconName::Folder
                                        } else {
                                            IconName::File
                                        },
                                        MUTED,
                                    ))
                                    .child(label(e.name.clone()).flex_1())
                                    .child(label(bytes(e.size)))
                                    .when(!frozen && !self.page.sample(), |s| {
                                        s.child(self.locate_button("preview", i, &e.path, cx))
                                    })
                                    .when(!frozen && !self.page.sample(), |s| {
                                        s.child(
                                            self.location_actions("preview", i, &e.path, false, cx),
                                        )
                                    })
                                    .when(!frozen, |s| {
                                        s.child(
                                            self.wired(
                                                &remove_key,
                                                row()
                                                    .id(("remove", i))
                                                    .cursor_pointer()
                                                    .p(px(4.))
                                                    .child(icon(IconName::X, MUTED)),
                                                remove_name,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    if this.cleanup.executing() {
                                                        return;
                                                    }
                                                    this.flow_remove_selection_item(&path, cx);
                                                    this.pending_focus = Some("close");
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(display_path(&e.path)),
                            )
                            .when(state.phase == Phase::Ready, |s| {
                                // Same safety reason as the detail panel, so a
                                // skipped/protected item explains itself here.
                                s.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child(dashao_huo::model::analyze(e).2.to_owned()),
                                )
                            })
                            .when(state.phase == Phase::Ready || done, |s| {
                                let (color, text): (u32, String) = match (done, state.notes.get(i))
                                {
                                    (true, Some(Note::Recycled)) => {
                                        (0x158365, tr!("已移入回收站").to_owned())
                                    }
                                    (true, Some(Note::Uncertain(error))) => (
                                        ORANGE,
                                        format!(
                                            "{} · {}",
                                            tr!("结果不确定，请到回收站核对"),
                                            error
                                        ),
                                    ),
                                    (true, Some(Note::Failed(error))) => (RUST, error.clone()),
                                    (true, Some(Note::Skipped(error))) => {
                                        (MUTED, format!("{} · {}", tr!("未处理"), error))
                                    }
                                    (true, _) => (MUTED, tr!("未处理").to_owned()),
                                    (false, Some(Note::Checked(_))) => {
                                        match preflight::sensitive(&e.path) {
                                            Some(kind) => (
                                                ORANGE,
                                                format!(
                                                    "{} · {}",
                                                    tr!("需要你确认"),
                                                    kind.reason(e.is_dir)
                                                ),
                                            ),
                                            None => (0x158365, tr!("核对通过").to_owned()),
                                        }
                                    }
                                    (false, Some(Note::Skipped(error))) => (RUST, error.clone()),
                                    (false, _) => (MUTED, tr!("未处理").to_owned()),
                                };
                                s.child(div().text_size(px(12.)).text_color(rgb(color)).child(text))
                            })
                    }));
                if done {
                    tr!("回收结果")
                } else if frozen {
                    tr!("清理进度")
                } else {
                    tr!("清理预览")
                }
            }
            Panel::Scan => {
                let stats = &self.page.stats;
                body =
                    body.child(div().font_weight(FontWeight::SEMIBOLD).child(
                        if self.page.sample() {
                            tr!("十万行样本").into()
                        } else {
                            display_path(&self.page.path)
                        },
                    ))
                    .child(self.export_button(cx))
                    .child(detail(
                        tr!("扫描方式"),
                        if self.page.sample() {
                            tr!("示例数据")
                        } else {
                            self.page.stats.source.label()
                        }
                        .into(),
                    ))
                    .child(detail(
                        tr!("当前权限"),
                        if self.prefs.admin {
                            tr!("管理员")
                        } else {
                            tr!("标准用户")
                        }
                        .into(),
                    ))
                    .when_some(stats.fallback, |s, reason| {
                        s.child(detail(tr!("快扫未启用"), reason.into()))
                    })
                    .when(stats.journal_fallback, |s| {
                        let message = if stats.source == scan::Source::Snapshot {
                            tr!("变更日志不可用，已使用近期快照")
                        } else {
                            tr!("变更日志不可用，已重新全盘扫描")
                        };
                        s.child(detail(tr!("增量扫描"), message.into()))
                    })
                    .when(self.page.status == Status::Analyzing, |s| {
                        s.child(detail(
                            tr!("扫描进度"),
                            tr!("容量已统计 · 正在归类…").into(),
                        ))
                    })
                    .when(
                        self.page.status == Status::Ready && !self.page.sample(),
                        |s| s.child(detail(tr!("扫描耗时"), stats.duration_label())),
                    )
                    .children(
                        [
                            (tr!("变更日志核对"), stats.journal_elapsed),
                            (tr!("文件表快扫"), stats.mft_elapsed),
                            (tr!("目录统计"), stats.measure_elapsed),
                            (tr!("建议分析"), stats.insights_elapsed),
                            (tr!("快照读写"), stats.snapshot_elapsed),
                        ]
                        .into_iter()
                        .filter(|(_, elapsed)| !elapsed.is_zero())
                        .map(|(name, elapsed)| detail(name, stats.stage_label(elapsed))),
                    )
                    .when(
                        matches!(
                            stats.source,
                            scan::Source::Cached
                                | scan::Source::Incremental
                                | scan::Source::Snapshot
                        ),
                        |s| s.child(detail(tr!("复用子目录"), stats.reused.to_string())),
                    )
                    .when(stats.changed_dirs > 0, |s| {
                        s.child(detail(tr!("变更目录"), stats.changed_dirs.to_string()))
                    })
                    .when(stats.indexed_dirs > 0, |s| {
                        s.child(detail(tr!("已索引目录"), stats.indexed_dirs.to_string()))
                    })
                    .when(stats.truncated, |s| {
                        s.child(detail(
                            tr!("目录索引"),
                            tr!("达到上限，部分目录未缓存").into(),
                        ))
                    })
                    .when(stats.cache_error, |s| {
                        s.child(detail(tr!("磁盘快照"), tr!("更新失败").into()))
                    })
                    .when(!self.page.growth().is_empty(), |s| {
                        s.child(
                            div()
                                .pt(px(8.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr!("增长 ≥ 2 GiB · {} 项", self.page.growth().len())),
                        )
                        .children(
                            self.page
                                .growth()
                                .iter()
                                .take(5)
                                .enumerate()
                                .map(|(rank, &(i, n))| {
                                    let name = self.page.entries[i].name.clone();
                                    let delta = format!("+{}", bytes(n));
                                    self.button(
                                        &format!("growth-{rank}"),
                                        ("growth", rank),
                                        format!("{name} {delta}"),
                                        cx,
                                    )
                                    .w_full()
                                    .justify_between()
                                    .bg(rgb(TINT))
                                    .child(label(name).flex_1())
                                    .child(div().flex_shrink_0().text_color(rgb(RUST)).child(delta))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.show(Some(Panel::Item(i)), cx),
                                    ))
                                }),
                        )
                    })
                    .child(detail(tr!("扫描项数"), self.page.visited.to_string()))
                    .when(self.prefs.background, |s| {
                        s.child(detail(tr!("后台更新"), self.refresh.summary()))
                    })
                    .child(detail(tr!("跳过或不可读"), self.page.skipped.to_string()))
                    .when(
                        self.page.skipped > 0
                            || stats.diagnostics.mft_orphans.unwrap_or_default() > 0,
                        |s| {
                            s.child(
                                div()
                                    .text_color(rgb(MUTED))
                                    .text_size(px(12.))
                                    .child(stats.diagnostics_text(self.page.skipped)),
                            )
                        },
                    )
                    .child(detail(
                        tr!("当前层项目"),
                        self.page.direct_count().to_string(),
                    ))
                    .child(detail(
                        tr!("深层命中"),
                        items_label(self.page.entries.len() - self.page.direct_count()),
                    ))
                    .when(!self.page.sample(), |s| s.child(self.bin_controls(cx)))
                    .child(detail(tr!("白名单"), self.keep.paths().len().to_string()))
                    .child(detail(
                        tr!("AI 识别结果"),
                        items_label(self.page.purpose_counts().0),
                    ))
                    .when(self.page.purpose_counts().1 > 0, |s| {
                        s.child(detail(
                            tr!("本地记录用途"),
                            items_label(self.page.purpose_counts().1),
                        ))
                    })
                    .when_some(self.ai.last_usage_text(&self.page.path), |s, text| {
                        s.child(
                            div()
                                .pt(px(8.))
                                .text_color(rgb(MUTED))
                                .child(tr!("本盘上次识别")),
                        )
                        .child(div().child(text))
                    })
                    .child(detail(
                        tr!("会话 Token 消耗"),
                        self.ai.usage.0.saturating_add(self.ai.usage.1).to_string(),
                    ))
                    .child(detail(
                        tr!("输入 / 输出"),
                        format!("{} / {}", self.ai.usage.0, self.ai.usage.1),
                    ))
                    .when(!self.launch_report.is_empty(), |s| {
                        s.child(heading(tr!("启动扫描")))
                            .children(self.launch_report.iter().map(|(name, status)| {
                                row()
                                    .w_full()
                                    .gap(px(10.))
                                    .justify_between()
                                    .child(label(name.clone()).text_color(rgb(MUTED)))
                                    .child(label(status.clone()))
                            }))
                    })
                    .child(div().pt(px(12.)).text_color(rgb(MUTED)).child(tr!(
                        "容量按文件逻辑大小合计。带 ≥ 的目录含跳过项，实际大小可能更大。"
                    )));
                tr!("扫描信息")
            }
        };
        column()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px((-width * (1. - amount)).round()))
            .w(px(width))
            .bg(rgb(WHITE))
            .border_l_1()
            .border_color(rgb(LINE))
            .shadow(vec![
                BoxShadow::new(px(-3.), px(0.), rgb(INK).opacity(0.13 * amount).into())
                    .blur_radius(px(18.)),
            ])
            .occlude()
            .on_mouse_move(cx.listener(Self::resize_drawer))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drawer_resize))
            .child(
                row()
                    .h(px(54.))
                    .flex_shrink_0()
                    .justify_between()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        self.btn("close", tr!("关闭"), cx)
                            .child(icon(IconName::X, MUTED))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.show(None, cx);
                                w.focus(&this.focus, cx);
                            })),
                    ),
            )
            .child(
                column()
                    .id((
                        "panel-body",
                        match panel {
                            Panel::Ai => usize::MAX,
                            Panel::About => usize::MAX - 1,
                            Panel::Scan => usize::MAX - 2,
                            Panel::Preview => 1 + self.preview_page,
                            Panel::Item(_) => {
                                usize::MAX
                                    - 3
                                    - self.drill.stack.len()
                                    - usize::from(self.drill.preview)
                            }
                            _ => 0,
                        },
                    ))
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body.relative().top(px(offset.y)).opacity(1. - offset.fade)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(6.))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if event.click_count == 2 {
                                this.panel_width = 342.;
                                this.resizing = None;
                            } else {
                                this.resizing = Some((event.position.x.into(), width));
                            }
                            cx.notify();
                        }),
                    ),
            )
    }
    fn group_display(&self, id: usize) -> Option<GroupDisplay> {
        let group = self.page.result_group(id)?;
        let entry = self.page.entries.get(id)?;
        let selected = if self.basket.is_empty() {
            0
        } else {
            group
                .members
                .iter()
                .filter(|&&i| self.basket.contains(&self.page.entries[i].path))
                .count()
        };
        let arrow = if group.expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let action = group.toggle_action();
        let picked = (selected > 0).then(|| tr!("已选 {} 项", selected));
        let (key, count, size, summary, purpose) = if let Some(info) = &group.copies {
            let each = tr!("每份 {}", bytes(entry.size));
            let caption = info
                .context
                .as_ref()
                .map_or_else(|| each.clone(), |ctx| format!("{ctx} · {each}"));
            let purpose = tr!("重复文件 · 保留至少一份");
            (
                "duplicate-group",
                tr!("{} 份", group.members.len()),
                tr!("共 {}", bytes(group.bytes)),
                Some(caption),
                purpose.to_owned(),
            )
        } else {
            (
                "cache-group",
                items_label(group.members.len()),
                bytes(group.bytes),
                group.context.clone(),
                purpose::group_label(&self.page, id),
            )
        };
        let mut description = format!("{action} {} · {count} · {size}", group.title);
        if let Some(caption) = &summary {
            description.push_str(" · ");
            description.push_str(caption);
        }
        description.push_str(" · ");
        description.push_str(&purpose);
        if let Some(text) = &picked {
            description.push_str(" · ");
            description.push_str(text);
        }
        Some(GroupDisplay {
            key,
            arrow,
            count,
            size,
            summary,
            purpose,
            picked,
            description,
        })
    }
    pub(crate) fn group_tooltip(&self, id: usize) -> Option<String> {
        self.group_display(id).map(|display| display.description)
    }
    fn table_row_height(&self) -> f32 {
        // `row_tall` is recomputed once per render in `Render` (local hints
        // are shown before any AI analysis, when project() may not have
        // recorded max_hints); `max_hints` remains the fast path.
        if self.row_tall || self.page.max_hints() >= 3 {
            ROW_HEIGHT_TALL
        } else {
            ROW_HEIGHT
        }
    }
    fn merge_divider_row(&self) -> AnyElement {
        // Same uniform row height as entries/groups: uniform_list measures
        // row 0 once, so the boundary must not introduce an offset mismatch.
        row()
            .h(px(self.table_row_height()))
            .px(px(18.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(LIGHT.border_soft))
            .bg(rgb(LIGHT.surface))
            .child(div().h(px(1.)).flex_1().bg(rgb(LIGHT.line)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(tr!("合并项目")),
            )
            .child(div().h(px(1.)).flex_1().bg(rgb(LIGHT.line)))
            .into_any_element()
    }
    fn result_group_row(
        &self,
        pos: usize,
        id: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group = self.page.result_group(id)?;
        let entry = &self.page.entries[id];
        let display = self.group_display(id)?;
        let GroupDisplay {
            key,
            arrow,
            count,
            size,
            summary,
            purpose,
            picked,
            description,
        } = display;
        Some(
            row()
                .id((key, id))
                .accessibility_id(format!("{key}-{id}"))
                .role(Role::Button)
                .aria_label(description)
                // App-owned tooltip state follows the current expansion in
                // render, unlike the native tooltip view built once on enter.
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    if *hovered {
                        let position = window.mouse_position();
                        let next = (id, f32::from(position.x), f32::from(position.y));
                        if this.group_tip != Some(next) {
                            this.group_tip = Some(next);
                            cx.notify();
                        }
                    } else if this.group_tip.is_some_and(|(tip, _, _)| tip == id) {
                        this.group_tip = None;
                        cx.notify();
                    }
                }))
                .relative()
                .w_full()
                .h(px(self.table_row_height()))
                .px(px(18.))
                .border_b_1()
                .border_color(rgb(LIGHT.border_soft))
                .bg(rgb(SIDE))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(LIGHT.control_hover)))
                .when(self.cursor_index() == Some(pos), |s| {
                    s.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(rgb(ORANGE)),
                    )
                })
                .child(row().w(px(28.)).flex_shrink_0().child(icon(arrow, MUTED)))
                .child(
                    table_cell(Sort::Name)
                        .gap(px(8.))
                        .overflow_hidden()
                        .child(if group.copies.is_some() {
                            icon(IconName::Copy, MUTED)
                        } else {
                            icon(
                                if group.expanded {
                                    IconName::FolderOpen
                                } else {
                                    IconName::Folder
                                },
                                0xe89822,
                            )
                        })
                        .child(
                            column()
                                .min_w_0()
                                .justify_center()
                                .child(label(group.title.clone()).font_weight(FontWeight::SEMIBOLD))
                                .when_some(summary, |s, caption| {
                                    s.child(
                                        label(caption).text_color(rgb(MUTED)).text_size(px(11.)),
                                    )
                                }),
                        )
                        .child(
                            label(count)
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .flex_shrink_0()
                                .bg(rgb(WHITE))
                                .rounded(px(4.))
                                .px(px(5.)),
                        )
                        .when_some(picked, |s, text| {
                            s.child(label(text).text_color(rgb(RUST)).text_size(px(11.)))
                        }),
                )
                .child(
                    table_cell(Sort::Kind)
                        .gap(px(6.))
                        .text_color(rgb(LIGHT.body))
                        .when(self.product_view == ProductView::Cleanup, |s| {
                            s.child(advice_dot(entry.advice))
                        })
                        .child(label(purpose)),
                )
                .child(
                    table_cell(Sort::Date)
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(date(group.latest)),
                )
                .child(
                    table_cell(Sort::Size)
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label(size).text_right()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.page.row_at(pos) == Some(TableRow::Group(id)) {
                        this.toggle_result_group(pos, cx);
                    }
                }))
                .into_any_element(),
        )
    }
    fn item(
        &self,
        i: usize,
        child: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entry = &self.page.entries[i];
        let menu = self.row_menu(i, cx);
        let checked = self.basket.contains(&entry.path);
        let last_copy = self.basket.last_copy(&entry.path);
        let protected = entry.advice == Advice::Protected || last_copy;
        let mixed = self.page.mixed_folder(i);
        let browse_only = self.page.browse_only(i);
        let clean = self.page.clean_inside(i);
        let suggested = self.page.suggested_inside(i);
        let review = self.page.review_inside(i).0;
        let disabled = self.cleanup.executing()
            || protected
            || (browse_only && !checked)
            || (!checked && self.page.status != Status::Ready)
            || (!checked && self.basket.covered(&entry.path))
            || !entry.complete
            || (!self.page.sample() && !checked && (!self.keep_loaded || self.keep_busy));
        let show_lock = protected || (browse_only && !checked);
        let selected = (self.panel == Some(Panel::Item(i)) && self.panel_target)
            || self.jump.as_ref().is_some_and(|j| j.highlighted == Some(i));
        let is_cursor = self
            .cursor_index()
            .and_then(|n| self.page.row_at(n))
            .and_then(TableRow::entry)
            == Some(i);
        let copy = self.page.copy_location(i);
        let parent = self.page.relative_parent(i).filter(|_| copy.is_none());
        let purpose = if copy.is_none() {
            purpose::display_text(&self.page, i)
        } else if last_copy {
            tr!("保留最后一份").to_owned()
        } else if checked {
            tr!("已选清理").to_owned()
        } else if self.basket.covered(&entry.path) {
            tr!("已选中上级目录").to_owned()
        } else {
            tr!("查看详情").to_owned()
        };
        let title = copy.unwrap_or(&entry.name).to_owned();
        let subtitle = if child {
            parent.map(|p| p.to_string_lossy().into_owned())
        } else if entry.is_dir && entry.advice == Advice::Suggested {
            self.page.folder_location(i)
        } else {
            parent.map(|p| p.to_string_lossy().into_owned())
        };
        let accessible_name = if child && (parent.is_some() || copy.is_some()) {
            entry.path.display().to_string()
        } else {
            entry.name.clone()
        };
        let amount = self.amount(i);
        let fill = tween((i, "check"), f32::from(checked), 150, CHECK, window, cx);
        let highlight = tween(
            (i, "highlight"),
            f32::from(checked || selected),
            110,
            SLIDE,
            window,
            cx,
        );
        let tick = ((fill - 0.72) / 0.28).clamp(0., 1.);
        row()
            .id(("entry", i))
            .relative()
            .w_full()
            .h(px(self.table_row_height()))
            .px(px(18.))
            .border_b_1()
            .border_color(rgb(LIGHT.border_soft))
            .bg(rgb(TINT).opacity(highlight))
            .when(is_cursor, |s| {
                s.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(rgb(ORANGE)),
                )
            })
            .when(highlight == 0., |s| {
                s.hover(|s| s.bg(rgb(LIGHT.subtle_hover)))
            })
            .child(
                row()
                    .id(("select", i))
                    .accessibility_id(format!("row-select-{i}"))
                    .role(Role::CheckBox)
                    .aria_label(accessible_name.clone())
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .w(px(28.))
                    .h_full()
                    .flex_shrink_0()
                    .when(!disabled, |s| {
                        s.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(i, cx)))
                    })
                    .when(show_lock, |s| s.child(icon(IconName::Lock, 0xb7b6b3)))
                    .when(!show_lock, |s| {
                        s.child(
                            row()
                                .size(px(15.))
                                .flex_shrink_0()
                                .border_1()
                                .border_color(
                                    rgb(if disabled { LINE } else { 0xc5c4c1 })
                                        .blend(rgb(ORANGE).opacity(fill)),
                                )
                                .rounded(px(4.))
                                .bg(rgb(if disabled { SIDE } else { WHITE })
                                    .blend(rgb(ORANGE).opacity(fill)))
                                .when(tick > 0., |s| {
                                    s.child(
                                        row().w(px(13. * tick)).overflow_hidden().child(
                                            row().size(px(13.)).flex_shrink_0().child(
                                                icon(IconName::Check, WHITE).with_size(px(13.)),
                                            ),
                                        ),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                table_cell(Sort::Name)
                    .child(
                        row()
                            .id(("name", i))
                            .accessibility_id(format!("row-open-{i}"))
                            .role(Role::Button)
                            .aria_label(accessible_name.clone())
                            .cursor_pointer()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .when(child, |s| {
                                s.child(
                                    div()
                                        .ml(px(7.))
                                        .w(px(1.))
                                        .h_full()
                                        .flex_shrink_0()
                                        .bg(rgb(LINE)),
                                )
                            })
                            .child(if entry.is_dir {
                                icon(IconName::Folder, 0xe89822)
                            } else {
                                icon(IconName::File, 0x878e98)
                            })
                            .child(
                                column()
                                    .min_w_0()
                                    .justify_center()
                                    .child(label(title))
                                    .when_some(subtitle, |s, path| {
                                        s.child(
                                            label(path).text_size(px(11.)).text_color(rgb(MUTED)),
                                        )
                                    }),
                            )
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.locations.hovered = Some(i);
                                    let dir = this
                                        .page
                                        .entries
                                        .get(i)
                                        .filter(|e| e.is_dir && !locations::bin_root(&e.path))
                                        .map(|e| e.path.clone());
                                    if let Some(path) = dir {
                                        this.promote_preload(path, cx);
                                    }
                                } else if this.locations.hovered == Some(i) {
                                    this.locations.hovered = None;
                                }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let entry = &this.page.entries[i];
                                if entry.is_dir {
                                    if locations::bin_root(&entry.path) {
                                        this.show(Some(Panel::Item(i)), cx)
                                    } else {
                                        this.visit(entry.path.clone(), window, cx)
                                    }
                                } else {
                                    this.show(Some(Panel::Item(i)), cx)
                                }
                            })),
                    )
                    .when(
                        self.product_view == ProductView::Cleanup
                            && (clean > 0 || suggested > 0 || review > 0),
                        |s| {
                            // Stacked hints keep their natural width instead of
                            // squeezing into a fixed share of the name cell; the
                            // name absorbs the truncation. The cap only guards
                            // the narrowest windows. Row height follows the
                            // tallest stack on the page (see table_row_height).
                            let mut hints = column()
                                .ml(px(8.))
                                .flex_shrink_0()
                                .max_w(relative(0.62))
                                .min_w_0();
                            for (advice, size, count) in [
                                (Advice::Clean, clean, 0usize),
                                (Advice::Suggested, suggested, 0),
                                (Advice::Review, 0, review),
                            ] {
                                if size == 0 && count == 0 {
                                    continue;
                                }
                                let (id, color, hint) = match advice {
                                    Advice::Clean => {
                                        ("inside", 0x20805f, tr!("含 {} 可清理", bytes(size)))
                                    }
                                    Advice::Suggested => (
                                        "inside-suggested",
                                        RUST,
                                        tr!("含 {} 建议整理", bytes(size)),
                                    ),
                                    _ => (
                                        "inside-review",
                                        0x949494,
                                        tr!("含 {} 项待看", count.to_string()),
                                    ),
                                };
                                hints = hints.child(
                                    row()
                                        .id((id, i))
                                        .role(Role::Button)
                                        .aria_label(hint.clone())
                                        .text_color(rgb(color))
                                        .text_size(px(11.))
                                        .line_height(px(15.))
                                        .flex_shrink_0()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .hover(|s| s.underline())
                                        .child(label(hint))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            // Same page, flattened: switch this
                                            // scope's view to the hinted advice
                                            // category instead of drilling in.
                                            this.product_view = ProductView::Cleanup;
                                            this.page.filter = Filter::Advice(advice);
                                            this.page.query.clear();
                                            this.search
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.relist(cx);
                                        })),
                                );
                            }
                            s.child(hints)
                        },
                    ),
            )
            .child(
                table_cell(Sort::Kind)
                    .id(("use", i))
                    .accessibility_id(format!("row-purpose-{i}"))
                    .role(Role::Button)
                    .aria_label(tr!("查看用途：{}", accessible_name))
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_color(rgb(LIGHT.body))
                    .hover(|s| s.text_color(rgb(RUST)))
                    .when(
                        self.page.published_tier(i).is_some()
                            && copy.is_none()
                            && !mixed
                            && !browse_only,
                        |s| s.child(advice_dot(entry.advice)),
                    )
                    .when(copy.is_some(), |s| {
                        s.text_size(px(12.))
                            .text_color(rgb(if checked { RUST } else { MUTED }))
                    })
                    .child(label(purpose))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.show(Some(Panel::Item(i)), cx)),
                    ),
            )
            .child(
                table_cell(Sort::Date)
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(date(entry.modified)),
            )
            .child(
                table_cell(Sort::Size)
                    .text_size(px(12.))
                    .child(label(amount).text_right()),
            )
            .context_menu(menu)
    }
    fn amount(&self, i: usize) -> String {
        let e = &self.page.entries[i];
        if e.complete {
            bytes(e.size)
        } else if self.page.measured.contains(&i) {
            format!("≥ {}", bytes(e.size))
        } else if matches!(self.page.status, Status::Loading | Status::Measuring) {
            tr!("统计中").into()
        } else {
            tr!("未统计").into()
        }
    }
    fn table(&self, offset: motion::Offset, cx: &mut Context<Self>) -> AnyElement {
        if self.page.visible.is_empty() {
            let message = match &self.page.status {
                Status::Error(reason) => tr!("读取失败：{}", reason),
                Status::Loading => tr!("正在读取目录…").into(),
                Status::Unscanned => tr!("尚未扫描").into(),
                _ if self.duplicate_check.running() => tr!("正在查重…").into(),
                Status::Stopped if self.page.entries.is_empty() => tr!("已停止扫描").into(),
                _ if !self.page.query.is_empty() || self.page.filter != Filter::All => {
                    tr!("没有符合条件的项目").into()
                }
                _ => tr!("当前目录没有可显示的项目").into(),
            };
            return row()
                .flex_1()
                .justify_center()
                .text_color(rgb(MUTED))
                .child(message)
                .into_any_element();
        }
        let list = uniform_list(
            ("entries", self.page_id),
            self.page.row_count(),
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                range
                    .filter_map(|n| match this.page.row_at(n)? {
                        TableRow::Group(id) => this.result_group_row(n, id, cx),
                        TableRow::MergeDivider => Some(this.merge_divider_row()),
                        TableRow::Entry(i) => {
                            Some(this.item(i, false, window, cx).into_any_element())
                        }
                        TableRow::Child(i) => {
                            Some(this.item(i, true, window, cx).into_any_element())
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        column()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                list.relative()
                    .left(px(offset.x))
                    .top(px(offset.y))
                    .opacity(1. - offset.fade),
            )
            .child(gpui_kit::component::scroll::Scrollbar::vertical(
                &self.scroll,
            ))
            .into_any_element()
    }
    fn footer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.flow_selection_len();
        let selection_bytes = self.flow_selection_bytes();
        let job = self.cleanup.executing() || self.cleanup.phase == Phase::Done;
        let action = tween(
            "selection",
            f32::from(count > 0 || job),
            160,
            SLIDE,
            window,
            cx,
        );
        let ready = tween(
            "ready",
            f32::from(self.page.status == Status::Ready),
            200,
            SLIDE,
            window,
            cx,
        );
        let hovered = self
            .locations
            .hovered
            .and_then(|i| self.page.entries.get(i));
        let status = match self.page.status {
            Status::Ready if self.duplicate_check.running() => tr!("正在查重…").into(),
            Status::Ready if self.duplicate_check.error.is_some() => {
                self.duplicate_check.error.clone().unwrap_or_default()
            }
            Status::Loading => tr!("正在读取目录…").into(),
            Status::Unscanned => tr!("尚未扫描").into(),
            Status::Measuring => tr!(
                "{} · {} 项",
                self.page.stats.source.label(),
                self.page.visited
            ),
            Status::Analyzing => tr!("容量已统计 · 正在归类…").into(),
            Status::Stopped => tr!("已停止").into(),
            Status::Ready if self.page.sample() => tr!("示例数据").into(),
            Status::Ready if let Some(entry) = hovered => entry.path.display().to_string(),
            Status::Ready => format!(
                "{} · {}",
                self.page.stats.source.label(),
                self.page.stats.duration_label()
            ),
            Status::Error(_) => tr!("读取失败").into(),
        };
        let footer = row()
            .h(px(54.))
            .px(px(18.))
            .gap(px(10.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(7.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(ORANGE).blend(rgb(LIGHT.ready).opacity(ready))),
                    )
                    .child(label(status).text_size(px(12.)).text_color(rgb(MUTED))),
            )
            .child(
                label(if job {
                    self.cleanup.summary()
                } else {
                    tr!("已选 {} 项   {}", count, bytes(selection_bytes))
                })
                .text_color(rgb(MUTED).blend(rgb(INK).opacity(action))),
            )
            .child(
                row()
                    .w(px(if job { 0. } else { 76. * action }))
                    .overflow_hidden()
                    .opacity(action)
                    .child(
                        self.btn("clear", tr!("取消选择"), cx)
                            .w(px(76.))
                            .flex_shrink_0()
                            .child(tr!("取消选择"))
                            .when(count > 0 && !job, |s| {
                                s.on_click(cx.listener(|this, _, _, cx| {
                                    if this.cleanup.executing() {
                                        return;
                                    }
                                    this.flow_clear_selection(cx);
                                    cx.notify();
                                }))
                            }),
                    ),
            )
            .child({
                let preview_label = if self.cleanup.executing() {
                    tr!("查看进度")
                } else if job {
                    tr!("回收结果")
                } else {
                    tr!("清理预览")
                };
                self.wired(
                    "preview",
                    row()
                        .id("preview")
                        .h(px(33.))
                        .px(px(16.))
                        .rounded(px(6.))
                        .text_color(rgb(WHITE))
                        .bg(rgb(LIGHT.action_muted).blend(rgb(ORANGE).opacity(action)))
                        .child(preview_label),
                    preview_label,
                    cx,
                )
                .role(Role::Button)
                .when(count > 0 || job, |s| {
                    s.cursor_pointer()
                        .hover(|s| s.bg(rgb(LIGHT.orange_hover)))
                        .active(|s| s.pt(px(2.)).bg(rgb(RUST)))
                        .on_click(cx.listener(|this, _, _, cx| this.flow_open_active_preview(cx)))
                })
            });
        if self.flow.pending_consent().is_some()
            && let Some(prompt) = self.flow_prompt_bar(cx)
        {
            return column()
                .flex_shrink_0()
                .w_full()
                .child(prompt)
                .into_any_element();
        }
        footer.into_any_element()
    }
    fn activate_nav(&mut self, view: ProductView, window: &mut Window, cx: &mut Context<Self>) {
        if self.product_view != view || self.studio_tour().is_some() {
            self.pause_tours_manual();
            self.set_product_view(view, cx);
        }
        // Keep list keyboard navigation working right after a nav click.
        window.focus(&self.focus, cx);
    }
    fn activate_filter(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Direct assignment in both sub-filter views: clicking the
        // active advice tab must not bounce back to the layered
        // All list inside Cleanup.
        if matches!(self.product_view, ProductView::Cleanup | ProductView::Files) {
            self.page.filter = filter;
        } else {
            self.page.filter = self.page.filter.toggle(filter);
        }
        self.navigation = motion::Reveal::new(0., 6.);
        self.relist(cx);
    }
    fn activate_drive(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.path != path {
            self.visit_drive(path, window, cx);
        }
        window.focus(&self.focus, cx);
    }
    fn sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Sub-filters live inside their own product view: Cleanup owns the
        // advice facet, Files owns the kind facet. The top level never
        // stacks both, and neither is hidden behind AI state.
        let compact = compact_window(window);
        let y = match self.product_view {
            ProductView::Cleanup => {
                let a = match self.page.filter {
                    Filter::Advice(a) | Filter::Both(a, _) => a,
                    _ => Advice::Clean,
                };
                HEADING_HEIGHT
                    + TAB_HEIGHT * Advice::ALL.iter().position(|&x| x == a).unwrap() as f32
            }
            ProductView::Files => match self.page.filter {
                Filter::Kind(k) => {
                    let position = Kind::ALL.iter().position(|&x| x == k).unwrap() as f32;
                    HEADING_HEIGHT + TAB_HEIGHT * (1. + position)
                }
                _ => HEADING_HEIGHT,
            },
            _ => 0.,
        };
        let indicator = tween("filter-position", y, 185, SLIDE, window, cx);
        let tab = |filter: Filter, n: usize, cx: &mut Context<Self>| {
            let active = self.page.filter.active(filter);
            let amount = self.page.totals.get(&filter).copied().unwrap_or_default();
            let (symbol, tone) = match filter {
                Filter::All => (IconName::LayoutDashboard, INK),
                Filter::Advice(Advice::Clean) => (IconName::Trash, 0x20805f),
                Filter::Advice(Advice::Suggested) => (IconName::Folder, 0xdc8300),
                Filter::Advice(Advice::Review) => (IconName::Clock, MUTED),
                Filter::Advice(Advice::Protected) => (IconName::Lock, MUTED),
                Filter::Kind(Kind::Docs) => (IconName::File, MUTED),
                Filter::Kind(Kind::Media) => (IconName::Image, MUTED),
                Filter::Kind(Kind::Dev) => (IconName::Code, MUTED),
                Filter::Kind(Kind::Installers) => (IconName::Download, MUTED),
                Filter::Kind(Kind::Games) => (IconName::Gamepad2, MUTED),
                Filter::Kind(Kind::Apps) => (IconName::Settings, MUTED),
                Filter::Kind(Kind::Cache) => (IconName::HardDrive, MUTED),
                Filter::Kind(Kind::Other) => (IconName::Folder, MUTED),
                Filter::Both(..) => unreachable!("each sidebar tab represents a single facet"),
            };
            let name = filter.label();
            let key = format!("filter-{n}");
            let item = row()
                .id(("filter", n))
                .cursor_pointer()
                .h(px(if compact { 32. } else { TAB_HEIGHT }))
                .flex_shrink_0()
                .rounded(px(6.))
                .when(compact, |s| {
                    s.w_full()
                        .px_0()
                        .justify_center()
                        .when(active, |s| s.bg(rgb(TINT)))
                })
                .when(!compact, |s| {
                    s.px(px(9.))
                        .gap(px(7.))
                        .when(active, |s| {
                            s.text_color(rgb(RUST)).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(
                            active
                                && matches!(self.page.filter, Filter::Both(..))
                                && matches!(filter, Filter::Kind(_)),
                            |s| s.bg(rgb(TINT)),
                        )
                        .when(!active, |s| s.hover(|s| s.bg(rgb(LIGHT.row_hover))))
                })
                .child(icon(symbol, if active { ORANGE } else { tone }))
                .when(!compact, |s| {
                    s.child(label(name).flex_1()).child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if active { RUST } else { MUTED }))
                            .child(if amount == 0 && self.page.busy() {
                                "…".into()
                            } else {
                                bytes(amount)
                            }),
                    )
                });
            self.wired(&key, item, name, cx)
                .role(Role::Tab)
                .aria_selected(active)
                .when(compact, |s| {
                    s.tooltip(move |w, cx| Tooltip::new(name).build(w, cx))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate_filter(filter, window, cx);
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        this.activate_filter(filter, window, cx);
                    }
                }))
        };
        let facets = matches!(self.product_view, ProductView::Files | ProductView::Cleanup);
        column()
            .w(px(rail_width(compact)))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                column()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        column()
                            .id("filters")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll)
                            .px(px(if compact { 10. } else { 9. }))
                            .pt(px(3.))
                            .pb(px(4.))
                            .child(
                                column()
                                    .relative()
                                    .flex_shrink_0()
                                    .when(compact, |s| s.gap(px(2.)))
                                    .when(
                                        !compact
                                            && matches!(
                                                self.product_view,
                                                ProductView::Files | ProductView::Cleanup
                                            ),
                                        |s| {
                                            s.child(
                                                div()
                                                    .absolute()
                                                    .left_0()
                                                    .right_0()
                                                    .top(px(indicator))
                                                    .h(px(TAB_HEIGHT))
                                                    .rounded(px(6.))
                                                    .bg(rgb(TINT)),
                                            )
                                        },
                                    )
                                    .when(self.product_view == ProductView::Files, |s| {
                                        s.child(tab(Filter::All, 0, cx))
                                    })
                                    .when(self.product_view == ProductView::Cleanup, |s| {
                                        s.when(!compact, |s| s.child(heading(tr!("清理建议"))))
                                            .children(
                                                Advice::ALL.into_iter().enumerate().map(
                                                    |(i, a)| tab(Filter::Advice(a), i + 1, cx),
                                                ),
                                            )
                                    })
                                    .when(self.product_view == ProductView::Files, |s| {
                                        s.when(!compact, |s| s.child(heading(tr!("用途分类"))))
                                            .children(
                                                Kind::ALL
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(i, k)| tab(Filter::Kind(k), i + 10, cx)),
                                            )
                                    })
                                    .when(compact, |s| s.child(self.compact_drives(cx)))
                                    .when(!compact && !facets, |s| s.child(self.drive_cards(cx))),
                            ),
                    )
                    .when(!compact, |s| {
                        s.child(
                            gpui_kit::component::scroll::Scrollbar::vertical(&self.sidebar_scroll)
                                .mode(gpui_kit::component::scroll::ScrollbarMode::Always),
                        )
                    }),
            )
            .when(facets && !compact, |s| {
                s.child(
                    row()
                        .id("quick-drives")
                        .px(px(12.))
                        .gap(px(5.))
                        .h(px(44.))
                        .flex_shrink_0()
                        .overflow_x_scroll()
                        .children(self.drives.iter().enumerate().map(|(i, d)| {
                            let path = d.clone();
                            let active = self.page.path.starts_with(d);
                            let name = launch::name(d);
                            self.button(&format!("drive-{i}"), ("drive", i), name.clone(), cx)
                                .w(px(85.))
                                .flex_shrink_0()
                                .when(active, |s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
                                .child(icon(
                                    IconName::HardDrive,
                                    if active { ORANGE } else { MUTED },
                                ))
                                .child(label(name))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if this.page.path != path {
                                        this.visit_drive(path.clone(), w, cx)
                                    }
                                    w.focus(&this.focus, cx)
                                }))
                        })),
                )
            })
            .child(self.side_tools(compact, cx))
    }
    fn review_pager(&self, start: usize, len: usize, cx: &mut Context<Self>) -> Div {
        if len <= PAGE_LIMIT {
            return div();
        }
        let page = start / PAGE_LIMIT;
        let pages = len.div_ceil(PAGE_LIMIT);
        row()
            .justify_between()
            .child(
                self.btn("earlier", tr!("上一页"), cx)
                    .child(icon(IconName::ArrowLeft, if page > 0 { INK } else { LINE }))
                    .when(page > 0, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| {
                            this.preview_page = page - 1;
                            cx.notify();
                        }))
                    }),
            )
            .child(label(format!("{} / {}", page + 1, pages)).text_color(rgb(MUTED)))
            .child(
                self.btn("later", tr!("下一页"), cx)
                    .child(icon(
                        IconName::ChevronRight,
                        if page + 1 < pages { INK } else { LINE },
                    ))
                    .when(page + 1 < pages, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| {
                            this.preview_page = page + 1;
                            cx.notify();
                        }))
                    }),
            )
    }
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut crumbs: Vec<_> = self
            .page
            .path
            .ancestors()
            .take(3)
            .map(|p| p.to_path_buf())
            .collect();
        crumbs.reverse();
        let cleanup_scope = match self.page.filter {
            Filter::Advice(a) | Filter::Both(a, _) => a.label(),
            _ => Filter::All.label(),
        };
        column()
            .flex_shrink_0()
            .when(self.product_view == ProductView::Cleanup, |s| {
                s.child(
                    row()
                        .h(px(34.))
                        .px(px(15.))
                        .gap(px(8.))
                        .items_center()
                        .bg(rgb(LIGHT.surface))
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr!("智能清理")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(MUTED))
                                .child(label(tr!(
                                    "当前范围：{} · {}",
                                    display_path(&self.page.path),
                                    cleanup_scope
                                ))),
                        )
                        .child(
                            div()
                                .id("cleanup-scope-note")
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .tooltip(|w, cx| {
                                    Tooltip::new(tr!(
                                        "分类合计按最外层对象去重，每个字节只计一类；文件夹行显示整夹占用，混合目录中整夹占用可能大于本类计入。"
                                    ))
                                    .build(w, cx)
                                })
                                .child(tr!("AI 会逐组解释影响，由你决定是否处理。")),
                        ),
                )
            })
            .child(
                row()
                    .h(px(45.))
                    .px(px(15.))
                    .gap(px(4.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        self.btn("back", tr!("返回"), cx)
                            .child(icon(
                                IconName::ArrowLeft,
                                if !self.can_go_back() { 0xc5c4c1 } else { INK },
                            ))
                            .when_some(self.jump.as_ref(), |s, jump| {
                                s.bg(rgb(TINT)).text_color(rgb(RUST)).child(jump.label())
                            })
                            .on_click(cx.listener(|this, _, w, cx| this.go_back(w, cx))),
                    )
                    .child(row().flex_1().min_w_0().overflow_hidden().children(
                        crumbs.into_iter().enumerate().map(|(i, path)| {
                            let name = if self.page.sample() {
                                tr!("十万行样本").to_string()
                            } else {
                                path.file_name()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| path.display().to_string())
                            };
                            let current = path == self.page.path;
                            let aria = if current {
                                format!("{} · {}", name, tr!("当前位置"))
                            } else {
                                name.clone()
                            };
                            let key = format!("crumb-{i}");
                            self.wired(
                                &key,
                                row()
                                    .id(("crumb", i))
                                    .min_w_0()
                                    .gap(px(3.))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(rgb(RUST)))
                                    .when(i > 0, |s| {
                                        s.child(icon(IconName::ChevronRight, 0xb2b1ad))
                                    })
                                    .when(current, |s| s.font_weight(FontWeight::SEMIBOLD))
                                    .child(label(name.clone())),
                                aria,
                                cx,
                            )
                            .role(Role::Link)
                            .on_click(cx.listener(
                                move |this, _, w, cx| {
                                    if !current {
                                        this.visit(path.clone(), w, cx)
                                    }
                                },
                            ))
                        }),
                    ))
                    .child(
                        label(if self.page.group_count() == 0 {
                            items_label(self.page.visible.len())
                        } else {
                            items_groups_label(
                                self.page.visible.len(),
                                self.page.group_count(),
                            )
                        })
                        .flex_shrink_0()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.)),
                    )
                    .child(
                        div().occlude().w(px(186.)).child(
                            Input::new(&self.search)
                                .small()
                                .cleanable(true)
                                .accessibility_id("search"),
                        ),
                    ),
            )
    }
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        row()
            .px(px(18.))
            .h(px(33.))
            .flex_shrink_0()
            .bg(rgb(LIGHT.surface))
            .text_color(rgb(MUTED))
            .text_size(px(12.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().w(px(28.)).flex_shrink_0().when(
                self.page.status == Status::Ready
                    && (self.page.sample() || (self.keep_loaded && !self.keep_busy))
                    && !self.cleanup.executing()
                    && self.page.visible.iter().any(|&i| {
                        self.page.published_tier(i) == Some(Advice::Clean)
                            && !self.page.browse_only(i)
                    }),
                |s| {
                    s.child(
                        self.btn("pick-clean", tr!("勾选列表中可清理的项目"), cx)
                            .w(px(16.))
                            .px_0()
                            .child(icon(IconName::Check, 0x20805f))
                            .tooltip(|w, cx| {
                                Tooltip::new(tr!("勾选列表中可清理的项目")).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.cleanup.executing()
                                    || (!this.page.sample()
                                        && (!this.keep_loaded || this.keep_busy))
                                {
                                    return;
                                }
                                let skipped = this.page.batch_clean(&mut this.basket, &this.keep);
                                if skipped > 0 {
                                    this.notify_briefly(
                                        tr!(
                                            "有 {} 个目录因已有子项被勾选已跳过，未扩大勾选范围",
                                            skipped
                                        ),
                                        cx,
                                    );
                                }
                                this.selection_changed(cx);
                                cx.notify();
                            })),
                    )
                },
            ))
            .children(
                [
                    (Sort::Name, tr!("名称")),
                    (Sort::Kind, tr!("用途")),
                    (Sort::Date, tr!("最近修改")),
                    (Sort::Size, tr!("大小")),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (sort, title))| {
                    let active = self.page.sort == sort;
                    let key = format!("sort-{i}");
                    self.wired(
                        &key,
                        table_cell(sort)
                            .id(("sort", i))
                            .gap(px(3.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(INK)))
                            .when(active, |s| s.text_color(rgb(RUST)))
                            .when(active && sort == Sort::Size, |s| {
                                s.child(if self.page.ascending { "↑" } else { "↓" })
                            })
                            .child(title)
                            .when(active && sort != Sort::Size, |s| {
                                s.child(if self.page.ascending { "↑" } else { "↓" })
                            }),
                        title,
                        cx,
                    )
                    .role(Role::ColumnHeader)
                    .aria_selected(active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page.ascending = if active {
                            !this.page.ascending
                        } else {
                            matches!(sort, Sort::Name | Sort::Kind)
                        };
                        this.page.sort = sort;
                        this.navigation =
                            motion::Reveal::new(0., if this.page.ascending { 5. } else { -5. });
                        this.relist(cx)
                    }))
                })
                .collect::<Vec<_>>(),
            )
    }
}

const PAGE_LIMIT: usize = 25;
fn review_range(page: usize, count: usize) -> std::ops::Range<usize> {
    let first = page.min(count.saturating_sub(1) / PAGE_LIMIT) * PAGE_LIMIT;
    first..(first + PAGE_LIMIT).min(count)
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(key) = self.pending_focus.take() {
            let handle = self.focusable(key, cx);
            window.focus(&handle, cx);
        }
        if self.placeholder_lang != self.prefs.lang {
            let placeholder = tr!("搜索当前目录");
            self.search.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
            window.set_window_title(tr!("大扫货"));
            self.placeholder_lang = self.prefs.lang;
        }
        self.install_ai_form(window, cx);
        self.process_deferred_scan_ready(cx);
        if self.pending_search_clear {
            self.pending_search_clear = false;
            let has_query = !self.search.read(cx).value().is_empty();
            if has_query {
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        if let Some(path) = self.pending_product_path.take() {
            self.visit(path, window, cx);
            self.normalize_filter_for_view();
        }
        // One scan per render for the tall-row decision (see table_row_height).
        self.row_tall = matches!(self.product_view, ProductView::Files | ProductView::Cleanup)
            && self.page.visible.iter().any(|&i| {
                u8::from(self.page.clean_inside(i) > 0)
                    + u8::from(self.page.suggested_inside(i) > 0)
                    + u8::from(self.page.review_inside(i).0 > 0)
                    >= 3
            });
        self.visual
            .update(self.page_id, self.page.status == Status::Ready, window, cx);
        let fraction = tween(
            (self.page_id, "drawer"),
            f32::from(self.panel_target),
            210,
            DRAWER,
            window,
            cx,
        );
        if !self.panel_target && fraction == 0. {
            self.panel = None;
        }
        let page_offset = if self.page.status == Status::Loading {
            motion::Offset::default()
        } else {
            self.navigation.frame(window, cx)
        };
        let detail_offset = self.detail.frame(window, cx);
        let width = self
            .panel_width
            .min(f32::from(window.viewport_size().width) * 0.62);
        let group_tip = self
            .group_tip
            .and_then(|(id, x, y)| self.group_tooltip(id).map(|text| (text, x, y)));
        column()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(WHITE))
            .text_color(rgb(INK))
            .text_size(px(13.))
            .font_family("Microsoft YaHei UI")
            .track_focus(&self.focus)
            .focus_visible(|s| s.border_2().border_color(rgb(ORANGE)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                let key = event.keystroke.key.as_str();
                if key == "k" && event.keystroke.modifiers.control {
                    let path = this.ask_target();
                    this.ask_here(path, w, cx);
                    return;
                }
                if this.ask_open && key == "escape" {
                    this.close_question();
                    w.focus(&this.focus, cx);
                    cx.notify();
                    return;
                }
                if key == "escape" {
                    if this.visual.dial.orb_vault_open {
                        this.visual.dial.orb_vault_open = false;
                        cx.notify();
                    } else if this.keep_confirm_clear {
                        this.keep_confirm_clear = false;
                        this.pending_focus = Some("clear-keep");
                        cx.notify();
                    } else if this.purpose_edit.take().is_some() {
                        this.pending_focus = Some("purpose-edit");
                        cx.notify();
                    } else {
                        this.show(None, cx);
                        w.focus(&this.focus, cx);
                    }
                    return;
                }
                if key == "f5" {
                    this.visit(this.page.path.clone(), w, cx);
                    return;
                }
                if !this.focus.is_focused(w) || this.panel.is_some() {
                    return;
                }
                if this.product_view == ProductView::Overview
                    && this.flow_view().stage == crate::flow::FlowStage::Guiding
                    && this.studio_tour().is_some()
                {
                    match key {
                        "left" => {
                            this.dial_keep_current(cx);
                            return;
                        }
                        "right" => {
                            this.dial_include_current_from_window(w, cx);
                            return;
                        }
                        "z" => {
                            this.dial_undo(cx);
                            return;
                        }
                        _ => (),
                    }
                }
                if !matches!(this.product_view, ProductView::Files | ProductView::Cleanup) {
                    return;
                }
                match key {
                    "up" => this.move_cursor(-1, cx),
                    "down" => this.move_cursor(1, cx),
                    "left" | "backspace" => this.go_back(w, cx),
                    "right" | "enter" if event.keystroke.modifiers.alt => this.detail_cursor(cx),
                    "right" | "enter" => {
                        if let Some(i) = this.cursor_index() {
                            this.open_entry(i, w, cx);
                        }
                    }
                    "space" => this.toggle_cursor(cx),
                    _ => (),
                }
            }))
            .on_mouse_move(cx.listener(Self::resize_drawer))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drawer_resize))
            .child(self.atlas_topbar(window, cx))
            .child(
                row()
                    .relative()
                    .min_h_0()
                    .w_full()
                    .flex_1()
                    .overflow_hidden()
                    .when(
                        matches!(self.product_view, ProductView::Files | ProductView::Cleanup),
                        |s| s.child(self.sidebar(window, cx)),
                    )
                    .child(
                        column()
                            .min_w_0()
                            .h_full()
                            .flex_1()
                            .when(self.ask_open && !self.inline_asking(), |s| {
                                s.child(self.question_bar(cx))
                            })
                            .child(match self.product_view {
                                ProductView::Overview => {
                                    self.render_overview(page_offset, window, cx)
                                }
                                ProductView::Growth => self.render_growth(cx),
                                ProductView::Recovery => self.render_recovery(cx),
                                ProductView::Cleanup | ProductView::Files => column()
                                    .flex_1()
                                    .min_h_0()
                                    .child(self.toolbar(cx))
                                    .child(self.header(cx))
                                    .child(self.table(page_offset, cx))
                                    .into_any_element(),
                            })
                            .when(
                                matches!(
                                    self.product_view,
                                    ProductView::Files | ProductView::Cleanup
                                ) || (self.flow_has_selection()
                                    && !matches!(self.product_view, ProductView::Overview)),
                                |s| s.child(self.footer(window, cx)),
                            ),
                    )
                    .when_some(self.panel, |s, p| {
                        s.child(self.drawer(p, width, fraction, detail_offset, cx))
                    }),
            )
            .when_some(self.notice.clone(), |s, message| {
                s.child(
                    div()
                        .absolute()
                        .bottom(px(58.))
                        .left(px(208.))
                        .rounded(px(6.))
                        .py(px(8.))
                        .px(px(12.))
                        .bg(rgb(INK))
                        .text_color(rgb(WHITE))
                        .child(message),
                )
            })
            .when_some(group_tip, |s, (description, x, y)| {
                let viewport = window.viewport_size();
                let vw = f32::from(viewport.width);
                let vh = f32::from(viewport.height);
                let max_width = 420f32.min((vw - 24.).max(120.));
                let left = (x + 14.).min((vw - max_width - 8.).max(8.));
                let top = if y + 64. > vh {
                    (y - 48.).max(8.)
                } else {
                    y + 18.
                };
                s.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .max_w(px(max_width))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(WHITE))
                        .shadow(vec![
                            BoxShadow::new(px(0.), px(2.), rgb(INK).opacity(0.16).into())
                                .blur_radius(px(10.)),
                        ])
                        .px(px(9.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(INK))
                        .child(description),
                )
            })
    }
}
