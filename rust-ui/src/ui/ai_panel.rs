use super::*;
use dashao_huo::ai::{Reuse, RunMode};
use dashao_huo::ai_config::{Choice, Health, Protocol};
use dashao_huo::tr;
use gpui_kit::component::tooltip::Tooltip;

fn caption(text: &'static str) -> Div {
    div()
        .text_color(rgb(MUTED))
        .text_size(px(12.))
        .pt(px(5.))
        .child(text)
}
/// Short form of the panel status line. A finished-run status packs
/// statistics, then `。` and the failure reasons joined by `；`; the
/// collapsed panel shows only the first reason (the counts above it
/// already carry the statistics), in the error colour. Other statuses
/// show their first clause, muted when they are progress/results and
/// in the error colour when they need attention. Returns the short
/// text and whether it is an error clause.
fn short_status(status: &str) -> (String, bool) {
    if let Some((_, reasons)) = status.split_once('。') {
        let first = reasons.split('；').next().unwrap_or_default().trim();
        if !first.is_empty() {
            return (first.to_owned(), true);
        }
    }
    let first = status.split('；').next().unwrap_or_default().trim();
    let muted = first.contains("已识别")
        || first.contains("已暂停")
        || first.starts_with("没有需要识别")
        || first.starts_with("连接成功");
    (first.to_owned(), !muted)
}

/// Short scope wording for action labels: a drive root reads as the
/// whole disk, a folder by its own name. The full path stays on the
/// scope line above the buttons.
fn scope_name(root: &std::path::Path) -> String {
    if root.parent().is_none() {
        tr!("整个磁盘").to_owned()
    } else {
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string())
    }
}

fn option(key: String, name: &'static str, selected: bool, disabled: bool) -> Stateful<Div> {
    row()
        .id(key.clone())
        .accessibility_id(key)
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_selected(selected)
        .cursor_pointer()
        .flex_1()
        .justify_center()
        .rounded(px(6.))
        .h(px(30.))
        .px(px(9.))
        .text_size(px(12.))
        .when(selected, |s| {
            s.bg(rgb(TINT))
                .text_color(rgb(RUST))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(disabled, |s| s.opacity(0.6))
        .child(name)
}

impl Browser {
    fn refresh_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = tr!("重新识别整个磁盘");
        let scope_word = tr!("整个磁盘");
        self.btn("refresh-ai", label, cx)
            .h(px(34.))
            .px(px(10.))
            .border_1()
            .border_color(rgb(LINE))
            .child(label)
            .tooltip(move |w, cx| {
                Tooltip::new(tr!("跳过缓存，重新识别{}，会消耗 Token", scope_word)).build(w, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.identify_run(RunMode::New, Reuse::ForceRefresh, None, cx)
            }))
    }

    fn model_choices(&self, page: usize, cx: &mut Context<Self>) -> Div {
        const PAGE: usize = 6;
        let Some(form) = &self.ai.form else {
            return div();
        };
        let pages = form.models.len().div_ceil(PAGE).max(1);
        let page = page.min(pages - 1);
        let selected = form.model.read(cx).value().to_string();
        let busy = self.ai.busy();
        let mut list = column()
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgb(SIDE))
            .p(px(4.));
        for (i, id) in form.models.iter().enumerate().skip(page * PAGE).take(PAGE) {
            let value = id.clone();
            let tip = id.clone();
            list = list.child(
                self.button(
                    &format!("ai-model-option-{i}"),
                    ("ai-model-option", i),
                    value.clone(),
                    cx,
                )
                .justify_between()
                .h(px(26.))
                .text_size(px(12.))
                .child(label(value.clone()).flex_1())
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .when(id == &selected, |s| {
                    s.bg(rgb(TINT)).child(icon(IconName::Check, RUST))
                })
                .when(!busy, |s| {
                    s.on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(form) = &mut this.ai.form {
                            form.model_page = None;
                            if form.model.read(cx).value().trim() != value.as_str() {
                                form.config.health = Health::Unknown;
                                form.model
                                    .update(cx, |field, cx| field.set_value(value.clone(), w, cx));
                            }
                            this.ai.status.clear();
                            cx.notify();
                        }
                    }))
                }),
            );
        }
        list.child(
            row()
                .justify_between()
                .text_size(px(12.))
                .child(
                    self.btn("ai-model-previous", tr!("上一页"), cx)
                        .child(tr!("上一页"))
                        .when(busy || page == 0, |s| s.opacity(0.4))
                        .when(!busy && page > 0, |s| {
                            s.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.ai.form {
                                    form.model_page = Some(page - 1);
                                    cx.notify();
                                }
                            }))
                        }),
                )
                .child(label(format!("{} / {}", page + 1, pages)))
                .child(
                    self.btn("ai-model-next", tr!("下一页"), cx)
                        .child(tr!("下一页"))
                        .when(busy || page + 1 >= pages, |s| s.opacity(0.4))
                        .when(!busy && page + 1 < pages, |s| {
                            s.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.ai.form {
                                    form.model_page = Some(page + 1);
                                    cx.notify();
                                }
                            }))
                        }),
                ),
        )
    }
    pub(super) fn ai_panel(&self, cx: &mut Context<Self>) -> Div {
        let ai = &self.ai;
        let busy = ai.busy();
        let running = ai.active.is_some();
        let mut body = column().flex_shrink_0().gap(px(7.));
        let Some(form) = &ai.form else {
            return body.child(ai.status.clone()).when(!busy, |s| {
                s.child(
                    self.btn("ai-retry", tr!("重新读取"), cx)
                        .child(tr!("重新读取"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_ai(None, cx))),
                )
            });
        };
        let custom = form.config.provider == "custom";
        let current = form.config.account();
        let title = match current {
            Some(account) if account.active => tr!("默认 · {}", account.display_name()),
            Some(account) => account.display_name(),
            None => tr!("新账号").into(),
        };
        body = body.child(
            row()
                .gap(px(4.))
                .child(
                    self.button("ai-accounts", "ai-accounts", tr!("选择已保存的账号"), cx)
                        .flex_1()
                        .min_w_0()
                        .justify_between()
                        .bg(rgb(SIDE))
                        .child(label(title).flex_1())
                        .child(icon(
                            if ai.choosing {
                                IconName::X
                            } else {
                                IconName::ChevronRight
                            },
                            MUTED,
                        ))
                        .tooltip(|w, cx| Tooltip::new(tr!("选择已保存的账号")).build(w, cx))
                        .when(!busy, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| {
                                this.ai.choosing = !this.ai.choosing;
                                this.ai.removing = false;
                                cx.notify();
                            }))
                        }),
                )
                .child(
                    self.btn("ai-new", tr!("新建"), cx)
                        .text_color(rgb(RUST))
                        .child(tr!("新建"))
                        .when(!busy, |s| {
                            s.on_click(cx.listener(|this, _, _, cx| {
                                this.choose_account(Choice::NewCustom, cx)
                            }))
                        }),
                )
                .when(current.is_some(), |s| {
                    s.child(
                        self.btn("ai-delete", tr!("移除账号"), cx)
                            .px(px(5.))
                            .child(icon(IconName::Trash, MUTED))
                            .tooltip(|w, cx| Tooltip::new(tr!("移除账号")).build(w, cx))
                            .when(!busy, |s| {
                                s.on_click(cx.listener(|this, _, _, cx| {
                                    this.ai.choosing = false;
                                    this.ai.removing = !this.ai.removing;
                                    cx.notify();
                                }))
                            }),
                    )
                }),
        );
        if ai.removing {
            return body
                .child(
                    div()
                        .text_color(rgb(RUST))
                        .child(tr!("移除此账号和本机保存的密钥？")),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .child(
                            self.btn("ai-delete-cancel", tr!("取消"), cx)
                                .flex_1()
                                .child(tr!("取消"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ai.removing = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.btn("ai-delete-confirm", tr!("确认移除"), cx)
                                .flex_1()
                                .bg(rgb(TINT))
                                .text_color(rgb(RUST))
                                .child(tr!("确认移除"))
                                .on_click(cx.listener(|this, _, _, cx| this.remove_account(cx))),
                        ),
                );
        }
        if ai.choosing {
            return body
                .when(form.accounts.is_empty(), |s| {
                    s.child(caption(tr!("尚未保存账号")))
                })
                .children(form.accounts.iter().enumerate().map(|(i, account)| {
                    let id = account.id.clone();
                    let selected = current.is_some_and(|a| a.id == id);
                    self.wired(
                        &format!("ai-account-{i}"),
                        row()
                            .id(("ai-account", i))
                            .h(px(38.))
                            .px(px(7.))
                            .gap(px(6.))
                            .rounded(px(5.))
                            .when(selected, |s| s.bg(rgb(TINT)))
                            .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(rgb(
                                match account.health {
                                    Health::Unknown => MUTED,
                                    Health::Ok => 0x28865C,
                                    Health::Failed => RUST,
                                },
                            )))
                            .child(label(account.display_name()).flex_1())
                            .child(
                                label(account.model.clone())
                                    .max_w(relative(0.42))
                                    .text_color(rgb(MUTED))
                                    .text_size(px(12.)),
                            )
                            .when(account.active, |s| {
                                s.child(
                                    div()
                                        .text_color(rgb(RUST))
                                        .text_size(px(12.))
                                        .child(tr!("默认")),
                                )
                            })
                            .when(!busy, |s| {
                                s.cursor_pointer()
                                    .hover(|s| s.bg(rgb(SIDE)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.choose_account(Choice::Saved(id.clone()), cx)
                                    }))
                            }),
                        account.display_name(),
                        cx,
                    )
                    .role(Role::Button)
                }))
                .child(
                    self.btn("ai-refresh-accounts", tr!("重新读取"), cx)
                        .child(icon(IconName::RefreshCw, MUTED))
                        .child(tr!("重新读取"))
                        .on_click(
                            cx.listener(|this, _, _, cx| this.choose_account(Choice::Active, cx)),
                        ),
                );
        }
        // Model settings start collapsed so the current path, scope,
        // status and the primary action lead the panel; the summary
        // row with its expand toggle stays visible either way.
        let settings_open = ai.settings_open.unwrap_or(false);
        let model_text = form.model.read(cx).value().trim().to_owned();
        let model_summary = if model_text.is_empty() {
            tr!("尚未配置模型").to_owned()
        } else {
            tr!("模型 {}", model_text)
        };
        let settings_label = if settings_open {
            tr!("收起设置")
        } else {
            tr!("展开设置")
        };
        let next_settings_open = !settings_open;
        body = body.child(
            row()
                .h(px(34.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(6.))
                .bg(rgb(SIDE))
                .child(icon(IconName::Settings, MUTED))
                .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(rgb(
                    match form.config.health {
                        Health::Unknown => MUTED,
                        Health::Ok => 0x28865C,
                        Health::Failed => RUST,
                    },
                )))
                .child(
                    label(format!(
                        "{} · {} · {}",
                        tr!("模型设置"),
                        model_summary,
                        form.config.health.label()
                    ))
                    .flex_1()
                    .text_color(rgb(MUTED))
                    .text_size(px(12.)),
                )
                .child(
                    self.btn("ai-settings-toggle", settings_label, cx)
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .child(settings_label)
                        .when(busy, |s| s.opacity(0.45))
                        .when(!busy, |s| {
                            s.on_click(cx.listener(move |this, _, _, cx| {
                                this.ai.settings_open = Some(next_settings_open);
                                if !next_settings_open && let Some(form) = &mut this.ai.form {
                                    form.model_page = None;
                                }
                                cx.notify();
                            }))
                        }),
                )
                .child(icon(
                    if settings_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    MUTED,
                )),
        );
        if settings_open {
            body = body.child(
                Input::new(&form.name)
                    .small()
                    .disabled(busy)
                    .accessibility_id("ai-name")
                    .aria_label(tr!("账号名称")),
            );
            body = body.child(
                row().bg(rgb(SIDE)).p(px(2.)).rounded(px(6.)).children(
                    [
                        ("deepseek", "DeepSeek"),
                        ("gemini", "Gemini"),
                        ("custom", tr!("自定义")),
                    ]
                    .map(|(id, name)| {
                        let selected = id == form.config.provider;
                        option(format!("provider-{id}"), name, selected, busy).when(
                            !busy && !selected,
                            |s| {
                                s.on_click(
                                    cx.listener(move |this, _, _, cx| this.open_ai(Some(id), cx)),
                                )
                            },
                        )
                    }),
                ),
            );
            if custom {
                body = body.child(caption(tr!("接口协议")));
                for pair in [
                    [(Protocol::Chat, "Chat"), (Protocol::Responses, "Responses")],
                    [
                        (Protocol::Anthropic, "Anthropic"),
                        (Protocol::Gemini, "Gemini"),
                    ],
                ] {
                    body = body.child(row().bg(rgb(SIDE)).rounded(px(6.)).children(pair.map(
                        |(p, name)| {
                            let key = match p {
                                Protocol::Chat => "protocol-chat",
                                Protocol::Responses => "protocol-responses",
                                Protocol::Anthropic => "protocol-anthropic",
                                Protocol::Gemini => "protocol-gemini",
                            };
                            option(key.to_owned(), name, p == form.config.protocol, busy).when(
                                !busy,
                                |s| {
                                    s.on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_protocol(p, cx)
                                    }))
                                },
                            )
                        },
                    )));
                }
            }
        }
        let enabled = self.can_identify_current_drive();
        // The summarized scope follows the run origin while the user is
        // inside it (a folder analysis keeps its own checkpoint summary
        // and Continue target); elsewhere it is the whole drive.
        let panel_root;
        let root = if running {
            Some(ai.origin.as_path())
        } else {
            panel_root = self.checkpoint_scope();
            panel_root.as_deref()
        };
        let scope_root = root.map(std::path::Path::to_owned);
        let existing = !form.config.api_key.is_empty();
        let scope_text: String = if running {
            tr!("后台分析中，可切换磁盘或浏览目录，页面不会逐项跳动；结束时统一发布。暂停后可继续未开始项，取消则不发布本次结果。").to_owned()
        } else {
            tr!("全面分析当前磁盘，按模型用量计费。仅发送脱敏线索和核对结果，不上传文件正文。AI 提供方案，回收由你勾选并确认。").to_owned()
        };
        let scope_short = scope_text
            .split('。')
            .next()
            .unwrap_or(&scope_text)
            .to_owned();
        let page_pending = self.page.ai_pending_count();
        let page_analyzed = self.page.ai_analyzed();
        // The scope line names the scope the primary action/resume
        // will actually use: the run origin while running, the
        // checkpoint scope while it still has unfinished items,
        // otherwise the default next scope (current folder, or the
        // whole disk at a drive root).
        let header_root = scope_root.clone();
        let header_whole = header_root.as_deref().is_some_and(|p| p.parent().is_none());
        let whole_confirm = ai.whole_drive_confirm.clone();
        if settings_open {
            body = body
                .child(caption(tr!("服务地址")))
                .child(
                    Input::new(&form.endpoint)
                        .small()
                        .disabled(busy || !custom)
                        .accessibility_id("ai-endpoint")
                        .aria_label(tr!("服务地址")),
                )
                .child(
                    row().justify_between().child(caption(tr!("模型"))).child(
                        row()
                            .gap(px(2.))
                            .text_size(px(12.))
                            .text_color(rgb(RUST))
                            .when(!form.models.is_empty(), |s| {
                                let title = if form.model_page.is_some() {
                                    tr!("收起列表").to_owned()
                                } else {
                                    tr!("{} 个模型", form.models.len())
                                };
                                s.child(
                                    self.btn("ai-model-list", title.clone(), cx)
                                        .h(px(24.))
                                        .child(title)
                                        .when(!busy, |s| {
                                            s.on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(form) = &mut this.ai.form {
                                                    form.model_page =
                                                        form.model_page.is_none().then_some(0);
                                                    cx.notify();
                                                }
                                            }))
                                        }),
                                )
                            })
                            .child(
                                self.btn("ai-fetch-models", tr!("获取模型"), cx)
                                    .h(px(24.))
                                    .child(tr!("获取模型"))
                                    .when(busy, |s| s.opacity(0.45))
                                    .when(!busy, |s| {
                                        s.on_click(
                                            cx.listener(|this, _, _, cx| this.fetch_models(cx)),
                                        )
                                    }),
                            ),
                    ),
                )
                .child(
                    Input::new(&form.model)
                        .small()
                        .disabled(busy)
                        .accessibility_id("ai-model")
                        .aria_label(tr!("模型")),
                )
                .when_some(form.model_page, |s, page| {
                    s.child(self.model_choices(page, cx))
                })
                .child(
                    row()
                        .justify_between()
                        .child(caption(if existing {
                            tr!("密钥 · 已保存，留空沿用")
                        } else {
                            tr!("密钥")
                        }))
                        .when(existing && !busy, |s| {
                            s.child(
                                self.btn("clear-key", tr!("移除"), cx)
                                    .h(px(22.))
                                    .text_color(rgb(RUST))
                                    .text_size(px(12.))
                                    .child(tr!("移除"))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if let Some(form) = &mut this.ai.form {
                                            form.clear_catalog();
                                            form.config.api_key.clear();
                                            form.key.update(cx, |s, cx| s.set_value("", w, cx));
                                            this.ai.status = tr!("保存后移除已存密钥").into();
                                            cx.notify();
                                        }
                                    })),
                            )
                        }),
                )
                .child(
                    Input::new(&form.key)
                        .small()
                        .disabled(busy)
                        .accessibility_id("ai-key")
                        .aria_label(tr!("密钥")),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(rgb(
                            match form.config.health {
                                Health::Unknown => MUTED,
                                Health::Ok => 0x28865C,
                                Health::Failed => RUST,
                            },
                        )))
                        .child(form.config.health.label()),
                )
                .when(form.config.api_key.is_empty() && !custom, |s| {
                    s.child(caption(tr!(
                        "尚未配置 AI。你可以浏览占用并手动处理，连接后可获取清理方案。"
                    )))
                })
                .child(
                    row().gap(px(8.)).children(
                        [
                            (true, tr!("测试连接"), IconName::RefreshCw),
                            (
                                false,
                                if current.is_some_and(|a| a.active) {
                                    tr!("保存设置")
                                } else {
                                    tr!("保存并启用")
                                },
                                IconName::Check,
                            ),
                        ]
                        .map(|(probe, name, symbol)| {
                            self.button(
                                if probe { "ai-test" } else { "ai-save" },
                                if probe { "ai-test" } else { "ai-save" },
                                name,
                                cx,
                            )
                            .flex_1()
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(icon(symbol, MUTED))
                            .child(name)
                            .when(busy, |s| s.opacity(0.5))
                            .when(!busy, |s| {
                                s.on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings_action(probe, cx)
                                }))
                            })
                        }),
                    ),
                );
        }
        body.child(
            div()
                .mt(px(8.))
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(header_root.as_deref().map_or_else(
                    || tr!("AI 分析范围：整个磁盘").to_owned(),
                    |h| {
                        if header_whole {
                            format!("{} · {}", tr!("AI 分析范围：整个磁盘"), h.display())
                        } else {
                            tr!("AI 分析范围：{}", h.display())
                        }
                    },
                )),
        )
        .child(
            div()
                .text_color(rgb(MUTED))
                .text_size(px(12.))
                .child(if ai.help_open {
                    scope_text.clone()
                } else {
                    scope_short.clone()
                }),
        )
        .child(
            row().justify_end().child(
                self.btn(
                    "ai-help-toggle",
                    if ai.help_open {
                        tr!("收起说明")
                    } else {
                        tr!("展开说明")
                    },
                    cx,
                )
                .h(px(24.))
                .px(px(8.))
                .text_size(px(12.))
                .child(if ai.help_open {
                    tr!("收起说明")
                } else {
                    tr!("展开说明")
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ai.help_open = !this.ai.help_open;
                    cx.notify();
                })),
            ),
        )
        .when_some(
            root.and_then(|root| {
                ai.checkpoint
                    .as_ref()
                    .filter(|(path, _)| path == root)
                    .map(|(_, info)| info)
            }),
            |s, info| {
                if info.total == 0 {
                    s
                } else {
                    // Two short lines so the scope denominator never
                    // truncates: identified (incl. cache) first, then
                    // the scope-wide pending total with its three
                    // parts (failed + not started + identified but
                    // incomplete). When the current page's pending
                    // count differs (the sidebar entry counts page
                    // rows), say so instead of letting two different
                    // numbers look like an error.
                    let pending = info.pending();
                    let s = s
                        .child(div().text_color(rgb(MUTED)).text_size(px(12.)).child(tr!(
                            "唯一候选 {} · 已识别 {}（缓存复用 {}）",
                            info.total,
                            info.identified,
                            info.cached
                        )))
                        .child(div().text_color(rgb(MUTED)).text_size(px(12.)).child(tr!(
                            "待处理 {}（失败 {} · 未开始 {} · 已识别未完成 {}）",
                            pending,
                            info.failed,
                            info.not_started,
                            info.incomplete
                        )));
                    if page_analyzed && page_pending != pending {
                        s.child(
                            div()
                                .text_color(rgb(MUTED))
                                .text_size(px(12.))
                                .child(tr!("当前页待处理 {} 项", page_pending)),
                        )
                    } else {
                        s
                    }
                }
            },
        )
        .when_some(whole_confirm, |s, (root, mode, reuse)| {
            // Whole-drive confirmation: nothing has been indexed or
            // sent yet. Confirming arms the one-shot token and starts
            // exactly the run the user asked for, on this root only.
            s.child(div().text_color(rgb(RUST)).text_size(px(12.)).child(tr!(
                "将分析整个磁盘 {}：先建全盘索引，可能产生大量请求。确认范围后才会开始。",
                root.display()
            )))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        self.btn("ai-whole-cancel", tr!("取消"), cx)
                            .flex_1()
                            .h(px(34.))
                            .px(px(10.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(tr!("取消"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai.whole_drive_confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        self.btn("ai-whole-confirm", tr!("确认分析整个磁盘"), cx)
                            .flex_1()
                            .h(px(34.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .hover(|s| s.bg(rgb(RUST)))
                            .child(tr!("确认分析整个磁盘"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ai.whole_drive_armed = Some(root.clone());
                                this.ai.whole_drive_confirm = None;
                                this.identify_run(mode, reuse, Some(root.clone()), cx);
                            })),
                    ),
            )
        })
        .when(!running && page_analyzed && page_pending > 0, |s| {
            // Pending detail for the current page (the scope-wide
            // counts above use the checkpoint scope): each unfinished
            // row with its source parent and per-row status wording.
            let toggle_label = if ai.pending_detail_open {
                tr!("收起待处理明细").to_owned()
            } else {
                tr!("查看待处理明细（{}）", page_pending)
            };
            let mut detail = column().gap(px(8.)).child(
                self.btn("ai-pending-toggle", toggle_label.clone(), cx)
                    .h(px(28.))
                    .px(px(8.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(toggle_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ai.pending_detail_open = !this.ai.pending_detail_open;
                        cx.notify();
                    })),
            );
            if ai.pending_detail_open {
                let mut shown = 0usize;
                for (i, e) in self.page.entries.iter().enumerate() {
                    if !self.page.ai_pending(i) {
                        continue;
                    }
                    if shown >= 8 {
                        break;
                    }
                    shown += 1;
                    let parent = self
                        .page
                        .relative_parent(i)
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let owner = if parent.is_empty() {
                        e.name.clone()
                    } else {
                        format!("{} · {}", e.name, parent)
                    };
                    detail = detail.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(format!("{} · {}", owner, self.page.advice_source_label(i))),
                    );
                }
                if page_pending > shown {
                    detail = detail.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(tr!("还有 {} 项未显示", page_pending - shown)),
                    );
                }
            }
            s.child(detail)
        })
        .child({
            let info = root.and_then(|root| {
                ai.checkpoint
                    .as_ref()
                    .filter(|(path, _)| path == root)
                    .map(|(_, info)| info)
            });
            let has_continue = info.is_some_and(|info| info.not_started > 0);
            let has_retry = info.is_some_and(|info| info.failed > 0);
            // Resume/retry labels carry the locked scope they will run
            // on, so the button can never be mistaken for a whole-
            // drive request (or a different folder's).
            let scope_label = scope_root
                .as_deref()
                .map(scope_name)
                .unwrap_or_else(|| tr!("整个磁盘").to_owned());
            if running {
                let pause_label = tr!("暂停识别");
                let cancel_label = tr!("取消");
                row()
                    .gap(px(8.))
                    .child(
                        self.btn("pause-ai", pause_label, cx)
                            .flex_1()
                            .h(px(34.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .child(pause_label)
                            .on_click(cx.listener(|this, _, _, cx| this.pause_ai(cx))),
                    )
                    .child(
                        self.btn("cancel-ai", cancel_label, cx)
                            .h(px(34.))
                            .px(px(10.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(cancel_label)
                            .tooltip(|w, cx| {
                                Tooltip::new(tr!(
                                    "停止本次分析且不发布它的结果；已写入缓存的部分下次分析仍可复用"
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_ai(cx))),
                    )
            } else if !enabled {
                let label = if self.page.sample() {
                    tr!("示例数据不可识别")
                } else if root.is_none() {
                    tr!("仅支持本机磁盘识别")
                } else {
                    tr!("等待磁盘扫描完成")
                };
                row().gap(px(8.)).child(
                    self.btn("run-ai", label, cx)
                        .flex_1()
                        .h(px(34.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .opacity(0.45)
                        .child(label),
                )
            } else if has_continue {
                let continue_scope = scope_root.clone();
                let continue_label = tr!(
                    "继续未开始项（{}）· {}",
                    info.unwrap().not_started,
                    scope_label.clone()
                );
                let continue_name = continue_label.clone();
                // Every labelled action takes its own full-width row:
                // long Chinese and English scope labels stay complete and
                // the orange primary action stays visually first.
                let mut actions = column().gap(px(8.)).child(
                    self.btn("continue-ai", continue_label, cx)
                        .w_full()
                        .h(px(34.))
                        .bg(rgb(ORANGE))
                        .text_color(rgb(WHITE))
                        .hover(|s| s.bg(rgb(RUST)))
                        .child(continue_name)
                        .tooltip(|w, cx| {
                            Tooltip::new(tr!(
                                "先恢复有效缓存，仅请求未开始且没有缓存的候选；不重试失败项"
                            ))
                            .build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.identify_run(
                                RunMode::Continue,
                                Reuse::Allowed,
                                continue_scope.clone(),
                                cx,
                            )
                        })),
                );
                if has_retry {
                    let retry_scope = scope_root.clone();
                    let retry_label = tr!(
                        "重试失败项（{}）· {}",
                        info.unwrap().failed,
                        scope_label.clone()
                    );
                    let retry_name = retry_label.clone();
                    actions = actions.child(
                        self.btn("retry-ai", retry_label, cx)
                            .w_full()
                            .h(px(34.))
                            .px(px(10.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(retry_name)
                            .tooltip(|w, cx| {
                                Tooltip::new(tr!(
                                    "仅重试失败候选，不重复请求已识别项；会发起请求并可能计费"
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.identify_run(
                                    RunMode::RetryFailed,
                                    Reuse::Allowed,
                                    retry_scope.clone(),
                                    cx,
                                )
                            })),
                    );
                }
                if !(self.page.sample() || root.is_none()) {
                    actions = actions.child(self.refresh_button(cx).w_full());
                }
                actions
            } else if has_retry {
                let retry_label = tr!("重试失败项（{}）· {}", info.unwrap().failed, scope_label);
                let retry_name = retry_label.clone();
                column()
                    .gap(px(8.))
                    .child(
                        self.btn("retry-ai", retry_label, cx)
                            .w_full()
                            .h(px(34.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .hover(|s| s.bg(rgb(RUST)))
                            .child(retry_name)
                            .tooltip(|w, cx| {
                                Tooltip::new(tr!(
                                    "仅重试失败候选，不重复请求已识别项；会发起请求并可能计费"
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.identify_run(
                                    RunMode::RetryFailed,
                                    Reuse::Allowed,
                                    scope_root.clone(),
                                    cx,
                                )
                            })),
                    )
                    .child(self.refresh_button(cx).w_full())
            } else {
                let run_label = tr!("AI 分析整个磁盘");
                column()
                    .gap(px(8.))
                    .child(
                        self.btn("run-ai", run_label, cx)
                            .w_full()
                            .h(px(34.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .hover(|s| s.bg(rgb(RUST)))
                            .child(run_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let scope = this
                                    .current_drive_root()
                                    .unwrap_or_else(|| this.page.path.clone());
                                if !scope.as_os_str().is_empty() {
                                    this.start_flow_analysis(scope, cx);
                                    if this.ai.active.is_some() {
                                        this.show(None, cx);
                                        this.product_view = ProductView::Overview;
                                        cx.notify();
                                    }
                                }
                            })),
                    )
                    .child(self.refresh_button(cx).w_full())
            }
        })
        .when(!ai.status.is_empty(), |s| {
            let (short, is_error) = short_status(&ai.status);
            let truncated = short != ai.status;
            s.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(if is_error { RUST } else { MUTED }))
                    .child(if ai.status_open {
                        ai.status.clone()
                    } else {
                        short
                    }),
            )
            .when(truncated, |s| {
                s.child(
                    row().justify_end().child(
                        self.btn(
                            "ai-status-toggle",
                            if ai.status_open {
                                tr!("收起详情")
                            } else {
                                tr!("查看详情")
                            },
                            cx,
                        )
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .child(if ai.status_open {
                            tr!("收起详情")
                        } else {
                            tr!("查看详情")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ai.status_open = !this.ai.status_open;
                            cx.notify();
                        })),
                    ),
                )
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::short_status;

    #[core::prelude::v1::test]
    fn finished_run_status_shows_only_the_first_error_reason() {
        // Finished-run shape: "{root} · {statistics}。{reason1}；{reason2}".
        // The collapsed panel shows the first reason only (statistics
        // live in the counts lines); expanding reveals the rest.
        let status = "C:\\ · 已识别 300 项（缓存复用 0 · 新请求 300）· 失败 19 项 · 13 未开始 · 28 次请求 · 38665 Token。目录不可读或缺少可用线索；模型回复格式不符合要求";
        let (short, is_error) = short_status(status);
        assert_eq!(short, "目录不可读或缺少可用线索");
        assert!(is_error);
    }

    #[core::prelude::v1::test]
    fn plain_statuses_keep_their_first_clause_and_colour() {
        let (short, is_error) = short_status("请先输入密钥");
        assert_eq!(short, "请先输入密钥");
        assert!(is_error);
        let (short, is_error) = short_status("连接成功 · 42 Token");
        assert_eq!(short, "连接成功 · 42 Token");
        assert!(!is_error);
        let (short, is_error) =
            short_status("已识别 3 项（缓存复用 1 · 新请求 2）· 2 次请求 · 9 Token");
        assert!(short.starts_with("已识别 3 项"));
        assert!(!is_error);
    }
}
