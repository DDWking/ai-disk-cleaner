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

// An inventory is a display fallback only, never an editable label or a recognition result.
pub(super) fn display_text(page: &Page, i: usize) -> String {
    if let Some((text, _)) = page.purpose(i) {
        return text.to_owned();
    }
    let entry = &page.entries[i];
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

    #[test]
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
