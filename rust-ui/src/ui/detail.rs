use super::*;
use dashao_huo::detail::{self as preview, Item, Listing};
use dashao_huo::tr;

#[derive(Default)]
pub(crate) struct Drill {
    pub(super) preview: bool,
    pub(super) stack: Vec<Item>,
    pub(super) used: Option<u64>,
    list: Option<Result<Listing, String>>,
    stop: Option<Arc<AtomicBool>>,
}

impl Drop for Drill {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn name(item: &Item) -> String {
    item.path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn amount(item: &Item) -> String {
    if item.complete {
        bytes(item.size)
    } else if item.size == 0 {
        "—".to_owned()
    } else {
        format!("≥ {}", bytes(item.size))
    }
}

impl Browser {
    pub(crate) fn change_drill(&mut self, next: Option<Panel>, cx: &mut Context<Self>) {
        // Preserve the current contents for the slide-out animation.
        if next.is_none() {
            if let Some(stop) = self.drill.stop.take() {
                stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        self.drill = Drill::default();
        if let Some(Panel::Item(i)) = next
            && !self.page.sample()
        {
            self.load_drill(i, cx);
        }
    }

    pub(crate) fn refresh_drill(&mut self, cx: &mut Context<Self>) {
        if self.panel_target
            && let Some(Panel::Item(i)) = self.panel
            && let Some(entry) = self.page.entries.get(i)
            && entry.is_dir
            && !locations::bin_root(&entry.path)
            && let Some(index) = self.indexes.find(&entry.path)
        {
            for item in &mut self.drill.stack {
                item.refresh_size(&index);
            }
            if self.drill.stack.last().is_none_or(|item| item.directory) {
                self.load_drill(i, cx);
            }
        }
    }

    fn load_drill(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(root) = self.page.entries.get(i) else {
            return;
        };
        let (path, directory) = match self.drill.stack.last() {
            Some(item) => (item.path.clone(), item.directory),
            None => (
                root.path.clone(),
                root.is_dir && !locations::bin_root(&root.path),
            ),
        };
        let index = self.indexes.find(&path);
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.drill.stop.replace(stop.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        self.drill.list = None;
        let cancel = stop.clone();
        let job = cx.background_executor().spawn(async move {
            let used = preview::disk_used(&path);
            let list = directory.then(|| {
                preview::largest(&path, index.as_deref(), &cancel).map_err(|err| err.to_string())
            });
            (used, list)
        });
        cx.spawn(async move |this, cx| {
            let (used, list) = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.panel_target
                    && this.panel == Some(Panel::Item(i))
                    && this
                        .drill
                        .stop
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &stop))
                {
                    this.drill.used = used;
                    this.drill.list = list;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn drill_step(&mut self, child: Option<(usize, &std::path::Path)>, cx: &mut Context<Self>) {
        let Some(Panel::Item(i)) = self.panel else {
            return;
        };
        if !self.panel_target || self.saving_purpose || self.page.sample() {
            return;
        }
        if let Some((n, path)) = child {
            let Some(Ok(list)) = self.drill.list.as_ref() else {
                return;
            };
            let Some(item) = list.rows.get(n).filter(|row| row.path == path) else {
                return;
            };
            self.drill.stack.push(item.clone());
        } else if self.drill.stack.pop().is_none() {
            return;
        }
        self.purpose_edit = None;
        self.pending_focus = Some(if self.drill.stack.is_empty() {
            "detail-largest"
        } else {
            "detail-back"
        });
        self.load_drill(i, cx);
        cx.notify();
    }

    pub(super) fn drill_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut tabs = row()
            .gap(px(4.))
            .bg(rgb(SIDE))
            .p(px(3.))
            .rounded(px(8.))
            .flex_shrink_0();
        for (is_preview, key, title) in [
            (false, "detail-summary", tr!("概览")),
            (true, "detail-largest", tr!("最大子项")),
        ] {
            let active = self.drill.preview == is_preview;
            let tab = self
                .btn(key, title, cx)
                .flex_1()
                .child(title)
                .when(active, |s| {
                    s.bg(rgb(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(RUST))
                })
                .when(!active && !self.saving_purpose, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| {
                        if this.drill.stack.is_empty() && !this.saving_purpose {
                            this.drill.preview = is_preview;
                            this.pending_focus = Some(key);
                            cx.notify();
                        }
                    }))
                });
            tabs = tabs.child(tab);
        }
        tabs
    }
    pub(super) fn drill_list(&self, cx: &mut Context<Self>) -> Div {
        let mut block = column()
            .flex_shrink_0()
            .mt(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(LINE));
        let mut header = row().justify_between().pb(px(6.)).child(
            label(if self.drill.stack.is_empty() {
                tr!("按大小排序")
            } else {
                tr!("最大子项")
            })
            .font_weight(FontWeight::SEMIBOLD),
        );
        let list = match &self.drill.list {
            None => {
                return block
                    .child(header)
                    .child(label(tr!("统计中")).text_color(rgb(MUTED)));
            }
            Some(Err(message)) => {
                return block.child(header).child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(tr!("无法读取子项：{}", message)),
                );
            }
            Some(Ok(list)) => list,
        };
        header = header
            .child(label(format!("{} / {}", list.rows.len(), list.total)).text_color(rgb(MUTED)));
        block = block.child(header);
        if list.partial {
            block = block.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(tr!("部分子项统计不完整，排序仅供参考。")),
            );
        } else if list.rows.is_empty() {
            block = block.child(label(tr!("没有可预览的子项")).text_color(rgb(MUTED)));
        }
        block.children(list.rows.iter().enumerate().map(|(n, item)| {
            let title = name(item);
            let path = item.path.clone();
            self.button(
                &format!("detail-child-{n}"),
                ("detail-child", n),
                title.clone(),
                cx,
            )
            .px(px(3.))
            .flex_shrink_0()
            .child(icon(
                if item.directory {
                    IconName::Folder
                } else {
                    IconName::File
                },
                if item.directory { ORANGE } else { MUTED },
            ))
            .child(label(title.clone()).flex_1())
            .child(
                label(amount(item))
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .flex_shrink_0(),
            )
            .child(icon(IconName::ChevronRight, MUTED))
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.drill_step(Some((n, &path)), cx)))
        }))
    }

    pub(super) fn drill_child(
        &self,
        item: &Item,
        detail: impl Fn(&'static str, String) -> Div,
        cx: &mut Context<Self>,
    ) -> Div {
        column()
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                row().child(
                    self.btn("detail-back", tr!("返回上一级"), cx)
                        .child(icon(IconName::ArrowLeft, MUTED))
                        .child(tr!("返回上一级"))
                        .on_click(cx.listener(|this, _, _, cx| this.drill_step(None, cx))),
                ),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(
                        if item.directory {
                            IconName::Folder
                        } else {
                            IconName::File
                        },
                        ORANGE,
                    ))
                    .child(
                        label(name(item))
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .text_size(px(12.))
                    .child(display_path(&item.path)),
            )
            .child(detail(tr!("最近修改"), date(item.modified)))
            .child(detail(tr!("大小"), amount(item)))
            .when_some(self.drill.used.filter(|_| item.complete), |s, n| {
                s.child(detail(
                    tr!("占磁盘已用空间"),
                    format!("{:.1}%", 100. * item.size as f64 / n as f64),
                ))
            })
            .child(self.location_actions("detail-item", 0, &item.path, true, cx))
            .when(item.directory, |s| s.child(self.drill_list(cx)))
    }
}
