//! Rune view components for the D3 production shell.
//!
//! View composition is pure with respect to state (`&AppState`); interaction callbacks mutate
//! `AppState` through typed methods. Components never touch the database, CA, sockets or large
//! files, and all diagnostic text rendered here is already redacted.

use crate::RUNE_REV;
use crate::app::{AppState, SnapshotState, ToastKind};
use crate::bridge::ConnectionState;
use crate::dialogs::{confirm_dialog_view, toasts_view};
use crate::navigation::NavRoute;
use crate::redaction::RedactedText;
use crate::theme::{ThemeMode, Tokens};
use rune::{Cx, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, row, text, text_input};

pub fn view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let tokens = Tokens::for_mode(if state.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    });
    let header = header_view(state, &tokens);
    let body = row()
        .key("app-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(sidebar_view(state, &tokens))
        .child(main_view(state, &tokens));
    let mut root = col()
        .key("app-root")
        .w_full()
        .h_full()
        .fill(tokens.base.bg)
        .on_drawn_layout(|s: &mut AppState, rect: [f32; 4]| {
            if rect[2].is_finite() && rect[3].is_finite() && rect[2] > 0.0 && rect[3] > 0.0 {
                s.lifecycle.window_size = (rect[2], rect[3]);
            }
        })
        .child(header)
        .child(body);
    if !state.toasts.is_empty() {
        root = root.child(toasts_view(state, &tokens));
    }
    if let Some(dialog) = confirm_dialog_view(state, &tokens) {
        root = root
            .child(
                el().key("confirm-scrim")
                    .pin(Some(0.0), Some(0.0), None, None)
                    .w_full()
                    .h_full()
                    .fill(tokens.overlay_scrim),
            )
            .child(dialog);
    }
    root
}

fn header_view(state: &AppState, tokens: &Tokens) -> El {
    let current_theme = if state.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let theme_label = format!("切换到{}主题", current_theme.toggled().label());
    let theme_button = button_base("theme-toggle", &theme_label, tokens, false, false)
        .role("button")
        .label(theme_label)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.toggle_theme();
        });
    let copy_diag = button_base(
        "copy-diagnostics-button",
        "复制诊断（脱敏）",
        tokens,
        false,
        false,
    )
    .role("button")
    .label("复制脱敏诊断信息")
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input_event(tx.input_time());
        s.copy_diagnostics_to(tx);
    });
    let quit = button_base("quit-button", "退出", tokens, false, true)
        .role("button")
        .label("退出 ProxyBot")
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            if s.lifecycle.exit_requested || s.is_closing() {
                s.add_toast(ToastKind::Warning, "关闭中：重复退出请求已忽略");
                s.last_event = RedactedText::from_trusted_safe("quit already requested");
                return;
            }
            s.lifecycle.exit_requested = true;
            s.last_event = RedactedText::from_trusted_safe("quit button");
            s.write_status_now(RUNE_REV);
            tx.quit();
        });
    row()
        .key("app-header")
        .w_full()
        .px(tokens.gap_lg)
        .py(tokens.gap_md)
        .gap(tokens.gap_md)
        .items_center()
        .justify_between()
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text("ProxyBot 原生客户端 · Rune 生产外壳")
                .key("app-title")
                .font(tokens.font_title)
                .color(tokens.base.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate_fade(),
        )
        .child(
            row()
                .gap(tokens.gap_sm)
                .items_center()
                .child(theme_button)
                .child(copy_diag)
                .child(quit),
        )
}

fn sidebar_view(state: &AppState, tokens: &Tokens) -> El {
    let sidebar_width =
        if state.lifecycle.window_size.0 > 0.0 && state.lifecycle.window_size.0 < 760.0 {
            130.0
        } else {
            190.0
        };
    let mut sidebar = col()
        .key("sidebar")
        .w(sidebar_width)
        .h_full()
        .px(tokens.gap_md)
        .py(tokens.gap_md)
        .gap(tokens.gap_sm)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text("导航")
                .font(tokens.font_label)
                .color(tokens.base.text_secondary),
        );
    for route in NavRoute::ALL {
        let selected = state.route == route;
        let fill = if selected {
            tokens.accent
        } else {
            tokens.base.card
        };
        let label_color = if selected {
            tokens.accent_text
        } else {
            tokens.base.text
        };
        let route_label = format!("{}  {}", route.short_label(), route.title());
        let button = el()
            .key(route.nav_key())
            .role("button")
            .label(format!("导航到{}", route.title()))
            .focusable(true)
            .w_full()
            .px(tokens.gap_sm)
            .py(tokens.gap_sm)
            .radius(tokens.radius_sm)
            .fill(fill)
            .border(1.0, tokens.base.card_border)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.note_input_event(tx.input_time());
                s.navigate_to(route);
            })
            .child(
                text(route_label)
                    .font(tokens.font_body)
                    .color(label_color)
                    .truncate_fade(),
            );
        sidebar = sidebar.child(button);
    }
    let stats = state.bridge_stats();
    let status = format!(
        "bridge: {} | events={} dropped={} coalesced={} peak={}\nconnection: {} | operation: {}",
        if state.bridge_running() {
            "running"
        } else {
            "stopped/closed"
        },
        stats.received,
        stats.dropped_full,
        stats.coalesced,
        stats.peak_queue,
        state.connection.label(),
        state.operation.label(),
    );
    sidebar.child(
        text(status)
            .key("bridge-status")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap(),
    )
}

fn main_view(state: &AppState, tokens: &Tokens) -> El {
    let page = match state.route {
        NavRoute::Traffic => traffic_page(state, tokens),
        NavRoute::Devices => devices_page(state, tokens),
        NavRoute::Gateway => gateway_page(state, tokens),
        NavRoute::Setup => setup_page(state, tokens),
    };
    col()
        .key("main-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .px(tokens.gap_lg)
        .py(tokens.gap_md)
        .gap(tokens.gap_md)
        .child(bridge_toolbar(state, tokens))
        .child(page)
}

fn bridge_toolbar(state: &AppState, tokens: &Tokens) -> El {
    let connection_color = match state.connection {
        ConnectionState::Connected => tokens.success,
        ConnectionState::Disconnected => tokens.danger,
        ConnectionState::Reconnecting | ConnectionState::Connecting => tokens.warning,
        ConnectionState::Closing | ConnectionState::Closed => tokens.base.text_secondary,
    };
    let summary = format!(
        "{} · {} · {}",
        state.connection.label(),
        state.operation.label(),
        state.route.placeholder_summary()
    );
    let refresh = button_base("refresh-button", "刷新", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.request_refresh();
        },
    );
    let cancel = button_base("cancel-button", "取消", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.cancel_operation();
        },
    );
    let disconnect = button_base("disconnect-button", "断开", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.disconnect();
        },
    );
    let reconnect = button_base("reconnect-button", "重连", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.reconnect();
        },
    );
    row()
        .key("bridge-toolbar")
        .w_full()
        .gap(tokens.gap_sm)
        .items_center()
        .justify_between()
        .child(
            col().key("bridge-summary").grow(1.0).min_h(0.0).child(
                text(summary)
                    .key("operation-status")
                    .font(tokens.font_caption)
                    .color(connection_color)
                    .wrap(),
            ),
        )
        .child(
            row()
                .gap(tokens.gap_xs)
                .items_center()
                .child(refresh)
                .child(cancel)
                .child(disconnect)
                .child(reconnect),
        )
}

fn button_base(key: &str, label: &str, tokens: &Tokens, accent: bool, danger: bool) -> El {
    let fill = if danger {
        tokens.danger
    } else if accent {
        tokens.accent
    } else {
        tokens.base.card
    };
    let color = if danger || accent {
        tokens.accent_text
    } else {
        tokens.base.text
    };
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .px(tokens.gap_md)
        .py(6.0)
        .radius(tokens.radius_sm)
        .fill(fill)
        .border(1.0, tokens.base.card_border)
        .child(
            text(label)
                .font(tokens.font_label)
                .color(color)
                .max_lines(1),
        )
}

fn snapshot_banner(
    state: &AppState,
    tokens: &Tokens,
    prefix: &str,
    ready_text: impl FnOnce(&crate::bridge::AppSnapshot) -> String,
    empty_text: &str,
) -> El {
    match &state.snapshot {
        SnapshotState::Loading => text("加载中：等待后台快照…")
            .key(format!("{prefix}-loading"))
            .font(tokens.font_label)
            .color(tokens.warning)
            .wrap(),
        SnapshotState::Error(error) => col()
            .key(format!("{prefix}-error"))
            .w_full()
            .gap(tokens.gap_xs)
            .child(
                text("加载失败（错误信息已脱敏）")
                    .font(tokens.font_label)
                    .color(tokens.danger),
            )
            .child(
                text(error.as_str().to_string())
                    .font(tokens.font_caption)
                    .color(tokens.base.text_secondary)
                    .wrap(),
            ),
        SnapshotState::Ready(snapshot) if snapshot.traffic.is_empty() && prefix == "traffic" => {
            text(empty_text)
                .key(format!("{prefix}-empty"))
                .font(tokens.font_body)
                .color(tokens.base.text_secondary)
                .wrap()
        }
        SnapshotState::Ready(snapshot) if snapshot.devices.is_empty() && prefix == "devices" => {
            text(empty_text)
                .key(format!("{prefix}-empty"))
                .font(tokens.font_body)
                .color(tokens.base.text_secondary)
                .wrap()
        }
        SnapshotState::Ready(snapshot) => text(ready_text(snapshot))
            .key(format!("{prefix}-ready"))
            .font(tokens.font_label)
            .color(tokens.base.text_secondary)
            .wrap(),
    }
}

fn page_heading(title: &str, tokens: &Tokens) -> El {
    text(title)
        .key("page-title")
        .font(tokens.font_heading)
        .color(tokens.base.text)
        .max_lines(1)
}

fn input_card_view(state: &AppState, tokens: &Tokens) -> El {
    let draft = text_input(&state.draft, TextStyle::new(14.0, 400.0))
        .key("draft-input")
        .label("草稿输入")
        .w_full()
        .min_h(64.0)
        .px(tokens.gap_sm)
        .py(6.0)
        .radius(tokens.radius_sm)
        .fill(tokens.base.bg)
        .color(tokens.base.text)
        .return_inserts_newline(true)
        .on_edit(|s: &mut AppState| &mut s.draft)
        .on_input_change(|s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
        });
    let copy = button_base("copy-button", "复制草稿", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            tx.copy(s.draft.text.clone());
            s.draft_copy_count = s.draft_copy_count.saturating_add(1);
            s.last_event =
                RedactedText::from_trusted_safe(format!("copied {} bytes", s.draft.text.len()));
            s.add_toast(ToastKind::Info, "草稿已请求复制");
        },
    );
    let paste = button_base("paste-button", "粘贴到草稿", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            tx.read_clipboard(|s: &mut AppState, content, _tx: &mut Tx| {
                s.draft.insert(content.text());
                s.draft_paste_count = s.draft_paste_count.saturating_add(1);
                s.last_event = RedactedText::from_trusted_safe(format!(
                    "pasted {} bytes",
                    content.text().len()
                ));
                s.add_toast(ToastKind::Info, "已粘贴剪贴板内容到草稿");
            });
            s.last_event = RedactedText::from_trusted_safe("paste requested");
        },
    );
    col()
        .key("input-card")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text("可编辑多行输入 / 中文 IME / 复制粘贴自检（占位）")
                .font(tokens.font_label)
                .color(tokens.base.text_secondary),
        )
        .child(draft)
        .child(
            text(format!(
                "当前草稿：{} 字节（状态/日志不写入正文）",
                state.draft_text().len()
            ))
            .key("draft-preview")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary),
        )
        .child(
            row()
                .gap(tokens.gap_sm)
                .items_center()
                .child(copy)
                .child(paste),
        )
}

fn traffic_banner(state: &AppState, tokens: &Tokens) -> El {
    if let SnapshotState::Error(error) = &state.snapshot {
        return text(format!("加载失败（错误信息已脱敏）：{}", error.as_str()))
            .key("traffic-error")
            .font(tokens.font_label)
            .color(tokens.danger)
            .wrap();
    }
    if let Some(error) = &state.traffic.error {
        return text(format!("流量查询失败（已脱敏）：{}", error.as_str()))
            .key("traffic-error")
            .font(tokens.font_label)
            .color(tokens.danger)
            .wrap();
    }
    let traffic = &state.traffic;
    if !traffic.loaded_once && traffic.loading {
        return text("加载中：正在通过后台 worker 查询流量…")
            .key("traffic-loading")
            .font(tokens.font_label)
            .color(tokens.warning)
            .wrap();
    }
    if traffic.loaded_once && traffic.rows.is_empty() {
        return col()
            .key("traffic-empty")
            .w_full()
            .gap(tokens.gap_xs)
            .child(
                text("暂无流量：当前筛选无匹配，或尚未捕获请求（可刷新或重置筛选）")
                    .font(tokens.font_label)
                    .color(tokens.base.text_secondary)
                    .wrap(),
            );
    }
    if traffic.rows.is_empty() && !traffic.loaded_once {
        return text("加载中：等待后台流量查询…")
            .key("traffic-loading")
            .font(tokens.font_label)
            .color(tokens.warning)
            .wrap();
    }
    let loaded = traffic.rows.len();
    let total = traffic.total.max(loaded as u64);
    let total_label = if traffic.total_exact {
        format!("{loaded} / {total}")
    } else {
        format!("{loaded} / ≥{total}（服务端筛选近似总数）")
    };
    let mut flags = Vec::new();
    if traffic.filter.active() {
        flags.push(format!("筛选 {}", traffic.filter.summary_label()));
    } else {
        flags.push("全部流量".into());
    }
    if traffic.paused {
        flags.push("视图已冻结（暂停 UI 更新；捕获继续）".into());
        if traffic.pending_live > 0 {
            flags.push(format!("暂停期间新增 {}", traffic.pending_live));
        }
    } else {
        flags.push("实时更新中".into());
    }
    if traffic.stream_gap {
        flags.push(format!(
            "实时流缺口 {} 条（手动刷新可补齐）",
            traffic.live_overflow
        ));
    }
    if traffic.scan_limited || traffic.retention_capped() {
        flags.push(format!(
            "已加载上限/扫描上限（最多 {} 行）",
            traffic.max_rows
        ));
    }
    col()
        .key("traffic-ready")
        .w_full()
        .gap(tokens.gap_xs)
        .child(
            text(format!(
                "真实 Engine 流量 · 已加载 {} · 实时插入 {} · 重复 {} · 过滤外 {} · {}",
                total_label,
                traffic.live_inserted,
                traffic.live_duplicates,
                traffic.live_filtered,
                flags.join(" · ")
            ))
            .font(tokens.font_label)
            .color(tokens.base.text_secondary)
            .wrap(),
        )
}

fn traffic_filter_input(
    _state: &AppState,
    tokens: &Tokens,
    key: &str,
    label: &str,
    value: &rune::TextEdit,
    setter: fn(&mut AppState) -> &mut rune::TextEdit,
) -> El {
    let input = text_input(value, TextStyle::new(12.5, 400.0))
        .key(key)
        .label(label)
        .grow(1.0)
        .min_w(0.0)
        .min_h(28.0)
        .px(tokens.gap_xs)
        .py(3.0)
        .radius(tokens.radius_sm)
        .fill(tokens.base.bg)
        .color(tokens.base.text)
        .on_edit(move |s: &mut AppState| setter(s));
    col()
        .key(format!("{key}-wrap"))
        .gap(2.0)
        .grow(1.0)
        .min_h(0.0)
        .child(
            text(label)
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .truncate_fade(),
        )
        .child(input)
}

fn traffic_filter_card(state: &AppState, tokens: &Tokens) -> El {
    let narrow = state.lifecycle.window_size.0 > 0.0 && state.lifecycle.window_size.0 < 760.0;
    let q = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-q",
        "搜索 host / path / app (q)",
        &state.traffic_filter_draft.q,
        |s| &mut s.traffic_filter_draft.q,
    );
    let host = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-host",
        "host 精确",
        &state.traffic_filter_draft.host,
        |s| &mut s.traffic_filter_draft.host,
    );
    let path = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-path",
        "path 包含",
        &state.traffic_filter_draft.path,
        |s| &mut s.traffic_filter_draft.path,
    );
    let app = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-app",
        "app 精确",
        &state.traffic_filter_draft.app,
        |s| &mut s.traffic_filter_draft.app,
    );
    let method = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-method",
        "method (GET/POST/all)",
        &state.traffic_filter_draft.method,
        |s| &mut s.traffic_filter_draft.method,
    );
    let status = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-status",
        "status 类 (2/3/4/5/all)",
        &state.traffic_filter_draft.status,
        |s| &mut s.traffic_filter_draft.status,
    );
    let source = traffic_filter_input(
        state,
        tokens,
        "traffic-filter-source",
        "source (source_type)",
        &state.traffic_filter_draft.source,
        |s| &mut s.traffic_filter_draft.source,
    );
    let apply = button_base("traffic-apply-filter", "应用筛选", tokens, true, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.apply_traffic_filter();
        },
    );
    let reset = button_base("traffic-reset-filter", "重置筛选", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.reset_traffic_filter();
        },
    );
    let mut card = col()
        .key("traffic-filters")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_sm)
        .py(tokens.gap_xs)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border);
    if narrow {
        card = card
            .child(
                row()
                    .key("traffic-filter-row-q-host")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(q)
                    .child(host),
            )
            .child(
                row()
                    .key("traffic-filter-row-path-app")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(path)
                    .child(app),
            )
            .child(
                row()
                    .key("traffic-filter-row-method-status")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(method)
                    .child(status),
            )
            .child(
                row()
                    .key("traffic-filter-row-source-actions")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(source)
                    .child(apply)
                    .child(reset),
            );
    } else {
        card = card
            .child(
                row()
                    .key("traffic-filter-row-q-host-path")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(q)
                    .child(host)
                    .child(path),
            )
            .child(
                row()
                    .key("traffic-filter-row-app-method-status-source")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(app)
                    .child(method)
                    .child(status)
                    .child(source),
            )
            .child(
                row()
                    .key("traffic-filter-row-actions")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .child(apply)
                    .child(reset),
            );
    }
    card
}

fn traffic_page(state: &AppState, tokens: &Tokens) -> El {
    let narrow = state.lifecycle.window_size.0 > 0.0 && state.lifecycle.window_size.0 < 760.0;
    let pause_label = if state.traffic.paused {
        "恢复 UI 更新"
    } else {
        "暂停 UI 更新"
    };
    let heading = row()
        .w_full()
        .gap(tokens.gap_xs)
        .items_center()
        .justify_between()
        .child(page_heading(state.route.title(), tokens))
        .child(
            row()
                .gap(tokens.gap_xs)
                .items_center()
                .child(
                    button_base("traffic-pause-toggle", pause_label, tokens, false, false)
                        .on_press(|s: &mut AppState, tx: &mut Tx| {
                            s.note_input_event(tx.input_time());
                            s.toggle_traffic_pause();
                        }),
                )
                .child(
                    button_base("traffic-refresh-button", "刷新流量", tokens, false, false)
                        .on_press(|s: &mut AppState, tx: &mut Tx| {
                            s.note_input_event(tx.input_time());
                            s.request_traffic_refresh();
                        }),
                )
                .child(
                    button_base(
                        "traffic-export-har-button",
                        "导出 HAR",
                        tokens,
                        false,
                        false,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| {
                        s.note_input_event(tx.input_time());
                        s.request_traffic_export_har();
                    }),
                )
                .child(
                    button_base(
                        "danger-clear-button",
                        if narrow {
                            "清除"
                        } else {
                            "清除流量（危险操作）"
                        },
                        tokens,
                        false,
                        true,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| {
                        s.note_input_event(tx.input_time());
                        s.open_clear_traffic_confirm();
                    }),
                ),
        );
    let banner = traffic_banner(state, tokens);
    let filters = traffic_filter_card(state, tokens);
    let mut content = col()
        .key("page-traffic")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(tokens.gap_xs)
        .child(heading)
        .child(banner)
        .child(filters);
    if state.traffic.export_error.is_some()
        || state.traffic.export.is_some()
        || state.traffic.export_loading
    {
        content = content.child(traffic_export_card(state, tokens));
    }
    if state.traffic.selected_id.is_some() {
        content = content.child(traffic_detail_card(state, tokens));
    }
    if !narrow {
        content = content.child(input_card_view(state, tokens));
    }
    content = content.child(traffic_list(state, tokens));
    let controls = row()
        .key("traffic-list-controls")
        .w_full()
        .gap(tokens.gap_sm)
        .items_center()
        .justify_between()
        .child(
            button_base(
                "traffic-load-older-button",
                "加载更早",
                tokens,
                false,
                false,
            )
            .on_press(|s: &mut AppState, tx: &mut Tx| {
                s.note_input_event(tx.input_time());
                s.request_traffic_older();
            }),
        )
        .child(
            text(if state.traffic.loading_older {
                "正在加载更早流量…".to_string()
            } else if state.traffic.next_cursor.is_some() {
                "还有更早的历史流量".to_string()
            } else {
                "已加载到最早已有分页".to_string()
            })
            .key("traffic-pagination-status")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary),
        );
    content = content.child(controls);
    content
}

fn traffic_export_card(state: &AppState, tokens: &Tokens) -> El {
    let mut card = col()
        .key("traffic-export-panel")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_sm)
        .py(tokens.gap_xs)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(tokens.gap_sm)
                .child(
                    text("HAR 导出（显式操作；内容仅在此面板显示，不写入日志/诊断/状态）")
                        .font(tokens.font_label)
                        .color(tokens.base.text)
                        .grow(1.0),
                )
                .child(
                    button_base("traffic-copy-har-button", "复制 HAR", tokens, false, false)
                        .on_press(|s: &mut AppState, tx: &mut Tx| {
                            s.note_input_event(tx.input_time());
                            s.copy_traffic_export_to(tx);
                        }),
                ),
        );
    if state.traffic.export_loading {
        return card.child(
            text("正在导出 HAR…")
                .key("traffic-export-loading")
                .font(tokens.font_caption)
                .color(tokens.warning),
        );
    }
    if let Some(error) = &state.traffic.export_error {
        return card.child(
            text(error.as_str().to_string())
                .key("traffic-export-error")
                .font(tokens.font_caption)
                .color(tokens.danger)
                .wrap(),
        );
    }
    if let Some(export) = &state.traffic.export {
        let (preview, _) = crate::traffic::truncate_utf8(
            &export.content,
            crate::traffic::EXPORT_PREVIEW_MAX_BYTES,
        );
        let summary = &export.summary;
        card = card
            .child(
                text(format!(
                    "{} bytes · scope={} · total={} · exported={} · truncated req={} resp={}",
                    export.bytes,
                    summary.scope,
                    summary.total,
                    summary.exported,
                    summary.truncated_request_bodies,
                    summary.truncated_response_bodies
                ))
                .key("traffic-export-summary")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap(),
            )
            .child(
                text(preview)
                    .key("traffic-export-preview")
                    .font(tokens.font_mono)
                    .color(tokens.base.text_secondary)
                    .wrap_anywhere(),
            );
    }
    card
}

fn traffic_detail_card(state: &AppState, tokens: &Tokens) -> El {
    let card = col()
        .key("traffic-detail")
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_xs)
        .px(tokens.gap_sm)
        .py(tokens.gap_xs)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            col()
                .key("detail-header")
                .w_full()
                .gap(tokens.gap_xs)
                .child(
                    text(format!(
                        "请求详情 #{}（按需加载；敏感 Header/Body 仅在此处显式显示）",
                        state.traffic.selected_id.unwrap_or(0)
                    ))
                    .font(tokens.font_label)
                    .color(tokens.base.text)
                    .w_full()
                    .wrap_anywhere(),
                )
                .child(
                    row()
                        .key("detail-actions")
                        .w_full()
                        .gap(tokens.gap_xs)
                        .items_center()
                        .child(
                            button_base("copy-curl-button", "复制 cURL", tokens, false, false)
                                .on_press(|s: &mut AppState, tx: &mut Tx| {
                                    s.note_input_event(tx.input_time());
                                    s.copy_traffic_curl_to(tx);
                                }),
                        )
                        .child(
                            button_base("detail-close-button", "关闭详情", tokens, false, false)
                                .on_press(|s: &mut AppState, tx: &mut Tx| {
                                    s.note_input_event(tx.input_time());
                                    s.close_traffic_detail();
                                }),
                        ),
                ),
        );
    if let Some(error) = &state.traffic.detail_error {
        return card.child(
            text(error.as_str().to_string())
                .key("detail-error")
                .font(tokens.font_caption)
                .color(tokens.danger)
                .wrap(),
        );
    }
    if state.traffic.detail_loading {
        return card.child(
            text("正在加载请求详情…")
                .key("detail-loading")
                .font(tokens.font_caption)
                .color(tokens.warning),
        );
    }
    let Some(detail) = state.traffic.detail() else {
        return card.child(
            text("请求详情不可用")
                .key("detail-missing")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary),
        );
    };
    let status = detail
        .status
        .map(|value| value.to_string())
        .unwrap_or_else(|| "–".into());
    let duration = detail
        .duration_ms
        .map(|value| format!("{value}ms"))
        .unwrap_or_else(|| "–".into());
    let headers_text = |headers: &[(String, String)]| -> String {
        if headers.is_empty() {
            return "(none)".into();
        }
        headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let body_text = |body: &Option<crate::traffic::BodyPreview>| -> String {
        match body {
            Some(body) => format!(
                "encoding={} size={} truncated={} ui_truncated={}\n{}",
                body.encoding, body.size, body.truncated, body.ui_truncated, body.text
            ),
            None => "(no body captured)".into(),
        }
    };
    let tls_text = if detail.tls_hosts.is_empty() {
        "(no matching TLS attempts)".into()
    } else {
        detail
            .tls_hosts
            .iter()
            .map(|tls| {
                format!(
                    "{} attempts={} last_ts={} passthrough={}",
                    tls.host, tls.attempts, tls.last_ts_ms, tls.passthrough
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let ws_text = if detail.ws_frames.is_empty() {
        match &detail.ws_host {
            Some(host) => format!(
                "host={} frames={} (frames not loaded)",
                host.host, host.frames
            ),
            None => "(no matching WS host/frames)".into(),
        }
    } else {
        detail
            .ws_frames
            .iter()
            .map(|frame| {
                format!(
                    "#{} ts={} {} opcode={} size={} encoding={} payload={} truncated={} ui_truncated={}",
                    frame.id,
                    frame.ts_ms,
                    frame.direction,
                    frame.opcode,
                    frame.size,
                    frame.encoding,
                    frame.payload,
                    frame.truncated,
                    frame.payload_ui_truncated
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let body_line = format!(
        "duration={duration} error={} sni={} truncated_by_ui={} approx_bytes={}",
        detail.error.as_deref().unwrap_or("–"),
        detail.sni,
        detail.truncated_by_ui,
        detail.approx_bytes
    );
    card.child(
        text(format!(
            "{} {}://{}{} · status={} · app={} · source={}",
            detail.method,
            detail.scheme,
            detail.host,
            detail.path,
            status,
            detail.app.as_deref().unwrap_or("–"),
            detail.client_ip.as_deref().unwrap_or("–")
        ))
        .key("detail-summary")
        .font(tokens.font_label)
        .color(tokens.base.text)
        .wrap_anywhere(),
    )
    .child(
        text(body_line)
            .key("detail-meta")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap(),
    )
    .child(
        text(format!("SNI / TLS:\n{tls_text}"))
            .key("detail-tls")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap_anywhere(),
    )
    .child(
        text(format!("WebSocket frames:\n{ws_text}"))
            .key("detail-ws-frames")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap_anywhere(),
    )
    .child(
        text(format!(
            "Request headers:\n{}",
            headers_text(&detail.req_headers)
        ))
        .key("detail-req-headers")
        .font(tokens.font_mono)
        .color(tokens.base.text_secondary)
        .wrap_anywhere(),
    )
    .child(
        text(format!("Request body:\n{}", body_text(&detail.req_body)))
            .key("detail-req-body")
            .font(tokens.font_mono)
            .color(tokens.base.text_secondary)
            .wrap_anywhere(),
    )
    .child(
        text(format!(
            "Response headers:\n{}",
            headers_text(&detail.resp_headers)
        ))
        .key("detail-resp-headers")
        .font(tokens.font_mono)
        .color(tokens.base.text_secondary)
        .wrap_anywhere(),
    )
    .child(
        text(format!("Response body:\n{}", body_text(&detail.resp_body)))
            .key("detail-resp-body")
            .font(tokens.font_mono)
            .color(tokens.base.text_secondary)
            .wrap_anywhere(),
    )
}

fn traffic_list(state: &AppState, tokens: &Tokens) -> El {
    let count = state.traffic_row_count();
    if count == 0 {
        return col()
            .key("traffic-list-empty")
            .w_full()
            .grow(1.0)
            .min_h(0.0);
    }
    let row_color = tokens.base.text;
    let secondary_color = tokens.base.text_secondary;
    let row_style = TextStyle::new(12.0, 400.0);
    col()
        .key("rows-scroll")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(120.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .fill(tokens.base.card)
        .radius(tokens.radius_md)
        .border(1.0, tokens.base.card_border)
        .child(
            col()
                .key("rows")
                .w_full()
                .px(tokens.gap_sm)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    30.0,
                    move |_s: &AppState, index| format!("row-{index}").into(),
                    move |s: &AppState, index| {
                        if let Some(traffic_row) = s.traffic.rows.get(index) {
                            let id = traffic_row.id;
                            let label = traffic_row.display_label();
                            row()
                                .key(format!("row-{index}"))
                                .role("button")
                                .label(label.clone())
                                .focusable(true)
                                .w_full()
                                .h(30.0)
                                .items_center()
                                .px(6.0)
                                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                                    s.note_input_event(tx.input_time());
                                    s.select_traffic_row(id);
                                })
                                .child(text(label).font(row_style).color(row_color).truncate_fade())
                        } else {
                            row()
                                .key(format!("row-{index}"))
                                .w_full()
                                .h(30.0)
                                .items_center()
                                .px(6.0)
                                .child(
                                    text(format!("{index:05} · 加载中 · Traffic 虚拟列表"))
                                        .font(row_style)
                                        .color(secondary_color)
                                        .truncate_fade(),
                                )
                        }
                    },
                ),
        )
}

fn devices_page(state: &AppState, tokens: &Tokens) -> El {
    let banner = snapshot_banner(
        state,
        tokens,
        "devices",
        |snapshot| format!("{} 个脱敏设备摘要", snapshot.devices.len()),
        "暂无设备（空状态）",
    );
    let mut content = col()
        .key("devices-list")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(banner);
    if let SnapshotState::Ready(snapshot) = &state.snapshot {
        if !snapshot.sources.is_empty() {
            content = content.child(
                text(format!(
                    "Sources：{} 组来源（真实 Engine Sources 查询，已脱敏）",
                    snapshot.sources.len()
                ))
                .key("sources-summary")
                .font(tokens.font_label)
                .color(tokens.base.text),
            );
            for (index, source) in snapshot.sources.iter().take(256).enumerate() {
                content = content.child(
                    col()
                        .key(format!("source-{index}"))
                        .w_full()
                        .gap(tokens.gap_xs)
                        .px(tokens.gap_md)
                        .py(tokens.gap_sm)
                        .radius(tokens.radius_md)
                        .fill(tokens.base.card)
                        .border(1.0, tokens.base.card_border)
                        .child(
                            text(format!(
                                "{} · source_type={} · identity={} · confidence={}",
                                source.client_ip,
                                source.source_type,
                                source.identity_source,
                                source.confidence
                            ))
                            .font(tokens.font_body)
                            .color(tokens.base.text)
                            .wrap(),
                        )
                        .child(
                            text(format!(
                                "device={} · count={} · last_ts={}",
                                source.device_id, source.count, source.last_ts_ms
                            ))
                            .font(tokens.font_caption)
                            .color(tokens.base.text_secondary)
                            .wrap(),
                        ),
                );
            }
        }
        for (index, device) in snapshot.devices.iter().enumerate() {
            content = content.child(
                col()
                    .key(format!("device-{index}"))
                    .w_full()
                    .gap(tokens.gap_xs)
                    .px(tokens.gap_md)
                    .py(tokens.gap_sm)
                    .radius(tokens.radius_md)
                    .fill(tokens.base.card)
                    .border(1.0, tokens.base.card_border)
                    .child(
                        text(format!("{} · {}", device.display_name, device.status))
                            .font(tokens.font_body)
                            .color(tokens.base.text),
                    )
                    .child(
                        text(format!(
                            "{} · transport={} · confidence={} · 不显示密钥/Peer配置",
                            device.id, device.transport, device.confidence
                        ))
                        .font(tokens.font_caption)
                        .color(tokens.base.text_secondary)
                        .wrap(),
                    ),
            );
        }
    }
    content.child(
        text(state.route.placeholder_summary())
            .key("devices-placeholder")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap(),
    )
}

fn gateway_page(state: &AppState, tokens: &Tokens) -> El {
    let banner = snapshot_banner(
        state,
        tokens,
        "gateway",
        |snapshot| format!("Gateway 状态（真实 Engine）：{}", snapshot.gateway.state),
        "Gateway 未就绪",
    );
    let mut content = col()
        .key("gateway-page")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(banner);
    if let SnapshotState::Ready(snapshot) = &state.snapshot {
        let gateway = &snapshot.gateway;
        content = content.child(
            col()
                .key("gateway-card")
                .w_full()
                .gap(tokens.gap_xs)
                .px(tokens.gap_md)
                .py(tokens.gap_sm)
                .radius(tokens.radius_md)
                .fill(tokens.base.card)
                .border(1.0, tokens.base.card_border)
                .child(
                    text(format!(
                        "{} · transport={} · active_peers={}",
                        gateway.state, gateway.transport, gateway.active_peers
                    ))
                    .font(tokens.font_body)
                    .color(tokens.base.text)
                    .wrap(),
                )
                .child(
                    text(gateway.detail.as_str().to_string())
                        .font(tokens.font_caption)
                        .color(tokens.base.text_secondary)
                        .wrap(),
                ),
        );
    }
    content.child(
        text(state.route.placeholder_summary())
            .key("gateway-placeholder")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap(),
    )
}

fn setup_page(state: &AppState, tokens: &Tokens) -> El {
    let banner = snapshot_banner(
        state,
        tokens,
        "setup",
        |snapshot| {
            format!(
                "profile={} · schema generation={} min_reader={} max_writer={}",
                snapshot.profile.label,
                snapshot.profile.schema_generation,
                snapshot.profile.schema_min_reader,
                snapshot.profile.schema_max_writer
            )
        },
        "设置加载中",
    );
    let mut content = col()
        .key("setup-page")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(banner);
    if let SnapshotState::Ready(snapshot) = &state.snapshot {
        content = content.child(
            col()
                .key("setup-card")
                .w_full()
                .gap(tokens.gap_xs)
                .px(tokens.gap_md)
                .py(tokens.gap_sm)
                .radius(tokens.radius_md)
                .fill(tokens.base.card)
                .border(1.0, tokens.base.card_border)
                .child(
                    text(format!(
                        "platform={} · proxy={} · transparent={} · web={} · ca={}",
                        snapshot.setup.platform,
                        snapshot.setup.proxy_port,
                        snapshot.setup.transparent_port,
                        if snapshot.setup.web_port == 0 {
                            "未监听".to_string()
                        } else {
                            snapshot.setup.web_port.to_string()
                        },
                        if snapshot.setup.ca_port == 0 {
                            "未监听".to_string()
                        } else {
                            snapshot.setup.ca_port.to_string()
                        }
                    ))
                    .key("setup-ports")
                    .font(tokens.font_label)
                    .color(tokens.base.text)
                    .wrap(),
                )
                .child(
                    text(snapshot.profile.ownership.clone())
                        .key("profile-ownership")
                        .font(tokens.font_caption)
                        .color(tokens.base.text_secondary)
                        .wrap(),
                )
                .child(
                    text(format!(
                        "capabilities: {}",
                        snapshot.capabilities.join(", ")
                    ))
                    .key("setup-capabilities")
                    .font(tokens.font_caption)
                    .color(tokens.base.text_secondary)
                    .wrap(),
                ),
        );
    }
    let summary = state.diagnostics_summary();
    let diagnostics_card = col()
        .key("diagnostics-card")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text("脱敏诊断（可复制；不含 Token/Key/Peer 配置/Body/Draft）")
                .font(tokens.font_label)
                .color(tokens.base.text),
        )
        .child(
            text(summary)
                .key("diagnostics-summary")
                .font(tokens.font_mono)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
        );
    content.child(diagnostics_card)
}
