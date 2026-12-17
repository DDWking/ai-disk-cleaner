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
        self.btn("refresh-ai", tr!("重新识别"), cx)
            .h(px(34.))
            .px(px(10.))
            .border_1()
            .border_color(rgb(LINE))
            .child(tr!("重新识别"))
            .tooltip(|w, cx| {
                Tooltip::new(tr!("跳过缓存，重新识别当前磁盘，会消耗 Token")).build(w, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.identify_run(RunMode::New, Reuse::ForceRefresh, cx)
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
                                s.on_click(
                                    cx.listener(move |this, _, _, cx| this.select_protocol(p, cx)),
                                )
                            },
                        )
                    },
                )));
            }
        }
        let enabled = self.can_identify_current_drive();
        let root = if running {
            Some(ai.origin.as_path())
        } else {
            self.recognition_root()
        };
        let existing = !form.config.api_key.is_empty();
        body.child(caption(tr!("服务地址")))
            .child(
                Input::new(&form.endpoint)
                    .small()
                    .disabled(busy || !custom)
                    .accessibility_id("ai-endpoint")
                    .aria_label(tr!("服务地址")),
            )
            .child(row().justify_between().child(caption(tr!("模型")))
                .child(row().gap(px(2.)).text_size(px(12.)).text_color(rgb(RUST))
                    .when(!form.models.is_empty(),|s| {
                        let title=if form.model_page.is_some() {tr!("收起列表").to_owned()} else {tr!("{} 个模型",form.models.len())};
                        s.child(self.btn("ai-model-list",title.clone(),cx).h(px(24.)).child(title).when(!busy, |s| s.on_click(cx.listener(|this,_,_,cx| {
                            if let Some(form)=&mut this.ai.form {form.model_page=form.model_page.is_none().then_some(0);cx.notify();}
                        }))))
                    })
                    .child(self.btn("ai-fetch-models",tr!("获取模型"),cx).h(px(24.)).child(tr!("获取模型"))
                        .when(busy,|s|s.opacity(0.45))
                        .when(!busy,|s|s.on_click(cx.listener(|this,_,_,cx|this.fetch_models(cx)))))))
            .child(
                Input::new(&form.model)
                    .small()
                    .disabled(busy)
                    .accessibility_id("ai-model")
                    .aria_label(tr!("模型")),
            )
            .when_some(form.model_page, |s,page|s.child(self.model_choices(page,cx)))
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
            .child(row().gap(px(6.)).text_size(px(12.)).text_color(rgb(MUTED))
                .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(rgb(match form.config.health {Health::Unknown=>MUTED,Health::Ok=>0x28865C,Health::Failed=>RUST})))
                .child(form.config.health.label()))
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
                        self.button(if probe { "ai-test" } else { "ai-save" }, if probe { "ai-test" } else { "ai-save" }, name, cx)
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
            )
            .child(
                div()
                    .mt(px(8.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(root.map_or_else(
                        || tr!("全盘识别").to_owned(),
                        |root| format!("{} · {}", tr!("全盘识别"), root.display()),
                    )),
            )
            .child(div().text_color(rgb(MUTED)).text_size(px(12.)).child(
                if running {
                    tr!("后台识别中，可切换磁盘或浏览目录。停止后再次识别会复用已完成的结果。")
                } else {
                    tr!("识别当前磁盘，不受浏览目录、搜索或筛选影响。仅发送脱敏目录线索，跳过已纠正、受保护和白名单项。AI 不会勾选或授权删除。")
                },
            ))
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
                        s.child(
                            div().text_color(rgb(MUTED)).text_size(px(12.)).child(tr!(
                                "唯一候选 {} · 已识别 {}（缓存复用 {}）· 失败 {} · 未开始 {}",
                                info.total,
                                info.identified,
                                info.cached,
                                info.failed,
                                info.not_started
                            )),
                        )
                    }
                },
            )
            .child(
                {
                    let info = root.and_then(|root| {
                        ai.checkpoint
                            .as_ref()
                            .filter(|(path, _)| path == root)
                            .map(|(_, info)| info)
                    });
                    let has_continue = info.is_some_and(|info| info.not_started > 0);
                    let has_retry = info.is_some_and(|info| info.failed > 0);
                    if running {
                        let label = tr!("停止识别");
                        row().gap(px(8.)).child(
                            self.btn("run-ai", label, cx)
                                .flex_1()
                                .h(px(34.))
                                .bg(rgb(ORANGE))
                                .text_color(rgb(WHITE))
                                .child(label)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.identify_run(RunMode::New, Reuse::Allowed, cx)
                                })),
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
                        let continue_label =
                            tr!("继续未开始项（{}）", info.unwrap().not_started);
                        let continue_name = continue_label.clone();
                        let mut row = row().gap(px(8.)).child(
                            self.btn("continue-ai", continue_label, cx)
                                .flex_1()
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
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.identify_run(RunMode::Continue, Reuse::Allowed, cx)
                                })),
                        );
                        if has_retry {
                            let retry_label =
                                tr!("重试失败项（{}）", info.unwrap().failed);
                            let retry_name = retry_label.clone();
                            row = row.child(
                                self.btn("retry-ai", retry_label, cx)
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.identify_run(RunMode::RetryFailed, Reuse::Allowed, cx)
                                    })),
                            );
                        }
                        if self.page.sample() || root.is_none() {
                            row
                        } else {
                            row.child(self.refresh_button(cx))
                        }
                    } else if has_retry {
                        let retry_label = tr!("重试失败项（{}）", info.unwrap().failed);
                        let retry_name = retry_label.clone();
                        row().gap(px(8.))
                            .child(
                                self.btn("retry-ai", retry_label, cx)
                                    .flex_1()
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.identify_run(RunMode::RetryFailed, Reuse::Allowed, cx)
                                    })),
                            )
                            .child(self.refresh_button(cx))
                    } else {
                        let run_label = tr!("识别用途与建议");
                        row().gap(px(8.)).child(self.btn("run-ai", run_label, cx)
                            .flex_1()
                            .h(px(34.))
                            .bg(rgb(ORANGE))
                            .text_color(rgb(WHITE))
                            .hover(|s| s.bg(rgb(RUST)))
                            .child(run_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.identify_run(RunMode::New, Reuse::Allowed, cx)
                            })))
                            .child(self.refresh_button(cx))
                    }
                },
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(RUST))
                    .child(ai.status.clone()),
            )
    }
}
