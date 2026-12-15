use super::*;
use crate::theme;
use dashao_huo::i18n::Lang;
use dashao_huo::tr;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use std::path::Path;

impl Browser {
    fn language_choice(
        &self,
        id: &'static str,
        text: &'static str,
        active: bool,
        lang: Lang,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.focusable(id, cx);
        control(id)
            .accessibility_id(id)
            .aria_label(text)
            .role(Role::RadioButton)
            .aria_selected(active)
            .track_focus(&handle)
            .focus_visible(|s| s.border_1().border_color(rgb(ORANGE)))
            .when(active, |s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
            .when(!active, |s| s.text_color(rgb(MUTED)))
            .when(self.prefs.busy, |s| s.opacity(0.55))
            .when(!self.prefs.busy && !active, |s| {
                s.on_click(cx.listener(move |this, _, _, cx| this.set_language(lang, cx)))
            })
            .child(text)
    }
    pub(super) fn preferences_panel(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.prefs.background;
        let request_admin = self.prefs.request_admin;
        let running = self.refresh.running();
        let palette = theme::palette();
        let privilege = if self.prefs.admin {
            tr!("管理员")
        } else {
            tr!("标准用户")
        };
        column()
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                row()
                    .justify_between()
                    .child(label(tr!("外观主题")))
                    .child(label(theme::active().label()).text_color(rgb(palette.muted))),
            )
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(palette.line))
                    .pt(px(14.))
                    .justify_between()
                    .child(label(tr!("语言")))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(self.language_choice(
                                "lang-zh",
                                "中文",
                                self.prefs.lang == Lang::Zh,
                                Lang::Zh,
                                cx,
                            ))
                            .child(self.language_choice(
                                "lang-en",
                                "English",
                                self.prefs.lang == Lang::En,
                                Lang::En,
                                cx,
                            )),
                    ),
            )
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(14.))
                    .justify_between()
                    .child(label(tr!("后台更新磁盘快照")))
                    .child(
                        self.wired(
                            "snapshot-toggle",
                            row()
                                .id("snapshot-toggle")
                                .w(px(36.))
                                .h(px(21.))
                                .rounded_full()
                                .px(px(3.))
                                .bg(rgb(if enabled {
                                    palette.orange
                                } else {
                                    palette.action_muted
                                }))
                                .when(enabled, |s| s.justify_end())
                                .child(div().size(px(15.)).rounded_full().bg(rgb(WHITE))),
                            tr!("后台更新磁盘快照"),
                            cx,
                        )
                        .role(Role::Switch)
                        .aria_toggled(if enabled {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .when(self.prefs.busy, |s| s.opacity(0.55))
                        .when(!self.prefs.busy, |s| {
                            s.cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_background(cx)))
                        }),
                    ),
            )
            .when(enabled, |s| {
                s.child(
                    row()
                        .justify_between()
                        .child(
                            label(self.refresh.summary())
                                .text_size(px(12.))
                                .text_color(rgb(MUTED)),
                        )
                        .when(running, |s| {
                            s.child(
                                self.btn("stop-background", tr!("停止"), cx)
                                    .child(icon(IconName::X, MUTED))
                                    .child(tr!("停止"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh.stop();
                                        this.pending_focus = Some("close");
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(14.))
                    .justify_between()
                    .child(label(tr!("启动时请求管理员权限")))
                    .child(
                        self.wired(
                            "admin-toggle",
                            row()
                                .id("admin-toggle")
                                .w(px(36.))
                                .h(px(21.))
                                .rounded_full()
                                .px(px(3.))
                                .bg(rgb(if request_admin {
                                    palette.orange
                                } else {
                                    palette.action_muted
                                }))
                                .when(request_admin, |s| s.justify_end())
                                .child(div().size(px(15.)).rounded_full().bg(rgb(WHITE))),
                            tr!("启动时请求管理员权限"),
                            cx,
                        )
                        .role(Role::Switch)
                        .aria_toggled(if request_admin {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .when(self.prefs.busy, |s| s.opacity(0.55))
                        .when(!self.prefs.busy, |s| {
                            s.cursor_pointer().on_click(
                                cx.listener(|this, _, _, cx| this.toggle_request_admin(cx)),
                            )
                        }),
                    ),
            )
            .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(tr!(
                "当前以{}运行；取消授权后继续以标准权限扫描。",
                privilege
            )))
            .when_some(self.prefs.error.clone(), |s, e| {
                s.child(div().text_color(rgb(RUST)).child(e))
            })
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(10.))
                    .child(
                        self.btn("prefs-ai", tr!("AI 服务设置"), cx)
                            .child(icon(IconName::Settings, MUTED))
                            .child(tr!("AI 服务设置"))
                            .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx))),
                    ),
            )
            .child(
                self.button("prefs-keep", "prefs-keep", tr!("白名单"), cx)
                    .justify_start()
                    .child(icon(IconName::Lock, MUTED))
                    .child(tr!("白名单"))
                    .on_click(cx.listener(|this, _, _, cx| this.show(Some(Panel::Keep), cx))),
            )
    }
    pub(super) fn locate_button(
        &self,
        scope: &'static str,
        index: usize,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = path.to_owned();
        let enabled = target.is_absolute()
            && target.parent().is_some()
            && !self.cleanup.executing()
            && !self.keep_busy;
        row()
            .id(format!("locate-{scope}-{index}"))
            .accessibility_id(format!("locate-{scope}-{index}"))
            .role(Role::Button)
            .aria_label(tr!("在目录列表中定位"))
            .size(px(22.))
            .flex_shrink_0()
            .justify_center()
            .rounded(px(5.))
            .child(icon(IconName::LocateFixed, MUTED))
            .tooltip(|w, cx| Tooltip::new(tr!("在目录列表中定位")).build(w, cx))
            .when(enabled, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(rgb(TINT)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.locate(target.clone(), w, cx);
                    }))
            })
            .when(!enabled, |s| s.opacity(0.4))
    }
    pub(super) fn row_menu(
        &self,
        i: usize,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let owner = cx.weak_entity();
        let page_id = self.page_id;
        let path = self.page.entries[i].path.clone();
        move |menu, _, cx| {
            let Some(browser) = owner.upgrade() else {
                return menu;
            };
            let this = browser.read(cx);
            let Some(entry) = this
                .page
                .entries
                .get(i)
                .filter(|e| e.path == path && this.page_id == page_id)
            else {
                return menu;
            };
            let pinned = this.keep.contains(&path);
            let covering = if pinned {
                None
            } else {
                this.keep.covering(&path)
            };
            let kept_ancestor = covering.is_some();
            let target = covering.unwrap_or_else(|| path.clone());
            let add = !pinned && !kept_ancestor;
            let can_keep = this.keep_loaded
                && !this.keep_busy
                && !this.cleanup.executing()
                && (pinned || kept_ancestor || entry.advice != Advice::Protected);
            let action = |name: &'static str, symbol, op| {
                let owner = owner.clone();
                let path = path.clone();
                let target = target.clone();
                PopupMenuItem::new(name)
                    .icon(icon(symbol, MUTED))
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.page_id != page_id
                                || this.page.entries.get(i).is_none_or(|e| e.path != path)
                            {
                                return;
                            }
                            match op {
                                0 => this.show(Some(Panel::Item(i)), cx),
                                1 => this.explore(Some(path.clone()), cx),
                                2 => this.copy_location(&path, cx),
                                _ if can_keep && this.keep.contains(&path) == pinned => {
                                    this.update_keep(Some((target.clone(), add)), cx)
                                }
                                _ => (),
                            }
                        });
                    })
            };
            let menu = menu.item(action(tr!("项目详情"), IconName::Info, 0));
            if this.page.sample() {
                return menu;
            }
            menu.item(action(tr!("在资源管理器中打开"), IconName::FolderOpen, 1))
                .item(action(tr!("复制完整路径"), IconName::Copy, 2))
                .separator()
                .item(
                    action(
                        if pinned {
                            tr!("移出白名单")
                        } else if kept_ancestor {
                            tr!("将上级目录移出白名单")
                        } else {
                            tr!("加入白名单")
                        },
                        IconName::Lock,
                        3,
                    )
                    .disabled(!can_keep),
                )
        }
    }
    pub(super) fn location_actions(
        &self,
        scope: &'static str,
        index: usize,
        path: &Path,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        row().gap(px(4.)).flex_shrink_0().children(
            [
                (
                    "explore-path",
                    IconName::FolderOpen,
                    tr!("在资源管理器中打开"),
                    false,
                ),
                ("copy-path", IconName::Copy, tr!("复制完整路径"), true),
            ]
            .map(|(id, symbol, title, copy)| {
                let path = path.to_owned();
                row()
                    .id(format!("{id}-{scope}-{index}"))
                    .accessibility_id(format!("{id}-{scope}-{index}"))
                    .role(Role::Button)
                    .aria_label(title)
                    .h(px(if wide { 30. } else { 22. }))
                    .px(px(if wide { 8. } else { 3. }))
                    .gap(px(5.))
                    .rounded(px(5.))
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(TINT)).text_color(rgb(RUST)))
                    .child(icon(symbol, MUTED))
                    .when(wide, |s| {
                        s.child(if copy {
                            tr!("复制路径")
                        } else {
                            tr!("在资源管理器中打开")
                        })
                    })
                    .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if copy {
                            this.copy_location(&path, cx);
                        } else {
                            this.explore(Some(path.clone()), cx);
                        }
                    }))
            }),
        )
    }
    fn bin_preview(&self, preview: &locations::BinPreview, cx: &mut Context<Self>) -> Div {
        let body = column()
            .gap(px(5.))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .flex_shrink_0();
        let rows = match &preview.rows {
            None => return body.child(tr!("正在读取明细…")),
            Some(Err(reason)) => return body.child(reason.clone()),
            Some(Ok(rows)) if rows.is_empty() => return body.child(tr!("暂无可显示的本盘明细")),
            Some(Ok(rows)) => rows,
        };
        const PER_PAGE: usize = 5;
        let count = rows.len().div_ceil(PER_PAGE);
        let page = preview.page.min(count - 1);
        let mut change_page =
            |id: &'static str, name: IconName, title: &'static str, dest: usize| {
                self.btn(id, title, cx)
                    .px(px(5.))
                    .child(icon(name, MUTED))
                    .tooltip(move |w, cx| Tooltip::new(title).build(w, cx))
                    .when(dest == page, |s| s.opacity(0.35))
                    .when(dest != page, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(preview) = &mut this.locations.bin {
                                preview.page = dest;
                                cx.notify();
                            }
                        }))
                    })
            };
        let total = self
            .locations
            .stats
            .as_ref()
            .and_then(|v| v.as_ref().ok())
            .map_or(0, |s| s.count);
        let caption = if (rows.len() as u64) < total {
            tr!("预览 {} 项", rows.len())
        } else {
            tr!("按删除日期").to_owned()
        };
        body.child(
            row()
                .justify_between()
                .child(label(caption))
                .when(count > 1, |s| {
                    s.child(
                        row()
                            .gap(px(5.))
                            .child(change_page(
                                "bin-prev",
                                IconName::ArrowLeft,
                                tr!("上一页"),
                                page.saturating_sub(1),
                            ))
                            .child(label(format!("{} / {}", page + 1, count)))
                            .child(change_page(
                                "bin-next",
                                IconName::ChevronRight,
                                tr!("下一页"),
                                (page + 1).min(count - 1),
                            )),
                    )
                }),
        )
        .children(
            rows.iter()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .enumerate()
                .map(|(i, entry)| {
                    let full = entry
                        .folder
                        .as_ref()
                        .map(|dir| {
                            Path::new(dir)
                                .join(&entry.name)
                                .to_string_lossy()
                                .into_owned()
                        })
                        .unwrap_or_else(|| entry.name.clone());
                    column()
                        .id(("bin-row", page * PER_PAGE + i))
                        .flex_shrink_0()
                        .gap(px(2.))
                        .py(px(4.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    label(entry.name.clone())
                                        .flex_1()
                                        .text_color(rgb(INK))
                                        .text_size(px(13.)),
                                )
                                .child(
                                    label(entry.size.map(bytes).unwrap_or_else(|| "—".into()))
                                        .flex_shrink_0(),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(8.))
                                .child(label(entry.folder.clone().unwrap_or_default()).flex_1())
                                .child(
                                    label(tr!("删除于 {}", date(entry.deleted))).flex_shrink_0(),
                                ),
                        )
                        .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx))
                }),
        )
    }
    pub(super) fn bin_controls(&self, cx: &mut Context<Self>) -> Div {
        let value = match &self.locations.stats {
            None => tr!("查询中…").to_owned(),
            Some(Ok(stats)) => tr!("{} 项 · {}", stats.count, bytes(stats.bytes)),
            Some(Err(reason)) => reason.clone(),
        };
        column()
            .gap(px(4.))
            .flex_shrink_0()
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(6.))
                    .justify_between()
                    .child(
                        label(tr!("本盘回收站"))
                            .text_color(rgb(MUTED))
                            .flex_shrink_0(),
                    )
                    .child(label(value)),
            )
            .child(
                row()
                    .justify_between()
                    .child(
                        self.btn("bin-open", tr!("系统回收站"), cx)
                            .child(icon(IconName::Trash, MUTED))
                            .px(px(6.))
                            .child(tr!("系统回收站"))
                            .tooltip(|w, cx| Tooltip::new(tr!("打开系统回收站")).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| this.explore(None, cx))),
                    )
                    .when(
                        matches!(self.locations.stats, Some(Ok(stats)) if stats.count > 0),
                        |s| {
                            s.child(
                                self.btn(
                                    "bin-details",
                                    if self.locations.bin.is_some() {
                                        tr!("收起")
                                    } else {
                                        tr!("明细")
                                    },
                                    cx,
                                )
                                .px(px(6.))
                                .child(if self.locations.bin.is_some() {
                                    tr!("收起")
                                } else {
                                    tr!("明细")
                                })
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_bin_preview(cx)),
                                ),
                            )
                        },
                    )
                    .child(
                        self.btn("bin-refresh", tr!("刷新回收站统计"), cx)
                            .child(icon(IconName::RefreshCw, MUTED))
                            .tooltip(|w, cx| Tooltip::new(tr!("刷新回收站统计")).build(w, cx))
                            .when(self.locations.stats.is_some(), |s| {
                                s.on_click(cx.listener(|this, _, _, cx| this.refresh_bin(cx)))
                            }),
                    ),
            )
            .when_some(self.locations.bin.as_ref(), |s, preview| {
                s.child(self.bin_preview(preview, cx))
            })
    }
}
