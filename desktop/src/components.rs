//! Rune view components for the D3 production shell.
//!
//! View composition is pure with respect to state (`&AppState`); interaction callbacks mutate
//! `AppState` through typed methods. Components never touch the database, CA, sockets or large
//! files, and all diagnostic text rendered here is already redacted.

use crate::RUNE_REV;
use crate::app::{AppState, SnapshotState, ToastKind};
use crate::bridge::ConnectionState;
use crate::ca_qr::PublicCaQrModel;
use crate::d5_models::{D5DangerousAction, DeviceFilter, GatewayTrafficModel};
use crate::dialogs::{confirm_dialog_view, toasts_view};
use crate::doctor::{GatewayDoctorReport, GatewayDoctorStatus, availability_text, overall_text};
use crate::guide::{GuideModel, WIFI_ONLY_GATEWAY_NOTE, WIREGUARD_ADVANCED_NOTE};
use crate::lan::{NO_LAN_HINT, usable_lan_ip};
use crate::navigation::NavRoute;
use crate::redaction::RedactedText;
use crate::theme::{ThemeMode, Tokens};
use proxybot_core::{GatewayFlowCountersView, TransportId};
use rune::{Color, Cx, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, row, text, text_input};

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
    if state.guide_open {
        root = root
            .child(
                el().key("guide-scrim")
                    .pin(Some(0.0), Some(0.0), None, None)
                    .w_full()
                    .h_full()
                    .fill(tokens.overlay_scrim),
            )
            .child(guide_dialog_view(state, &tokens));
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
    let guide_button = button_base("guide-button", "使用指南", tokens, true, false)
        .role("button")
        .label("打开使用指南（开始使用）")
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.toggle_guide();
        });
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
                .child(guide_button)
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
    let page = if state.page_body_deferred() {
        page_reveal_shell(state, tokens)
    } else {
        match state.route {
            NavRoute::Traffic => traffic_page(state, tokens),
            NavRoute::Devices => devices_page(state, tokens),
            NavRoute::Gateway if state.gateway_primary_only() => {
                gateway_page(state, tokens, GatewayPageStage::Primary)
            }
            NavRoute::Gateway => gateway_page(state, tokens, GatewayPageStage::Full),
            NavRoute::Setup => setup_page(state, tokens),
        }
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

/// Cheap first frame after navigating to a heavy page (Gateway/Setup): the destination
/// heading and user-facing summary acknowledge the input immediately; the full page body
/// is rendered automatically on the next frame.
fn page_reveal_shell(state: &AppState, tokens: &Tokens) -> El {
    col()
        .key("page-reveal-shell")
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(
            text(state.route.shell_summary())
                .key("page-reveal-summary")
                .font(tokens.font_body)
                .color(tokens.base.text_secondary)
                .wrap(),
        )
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
        state.route.shell_summary()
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
                    .wrap_anywhere(),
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
            .wrap_anywhere();
    }
    if let Some(error) = &state.traffic.error {
        return text(format!("流量查询失败（已脱敏）：{}", error.as_str()))
            .key("traffic-error")
            .font(tokens.font_label)
            .color(tokens.danger)
            .wrap_anywhere();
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
        .min_w(0.0)
        .gap(tokens.gap_xs)
        .child(heading);
    if !narrow {
        content = content.grow(1.0).min_h(0.0);
    }
    if state.guide_prompt_visible() {
        content = content.child(guide_prompt_card(state, tokens));
    }
    content = content.child(banner).child(filters);
    // Pagination is a fixed toolbar above optional detail/export panels and the
    // scrollable virtual list. Keeping it after the growable list made it fall
    // below the actual window in narrow layouts, where the page cannot scroll.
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
    // Keep pagination ahead of the growable virtual list so it remains
    // reachable in narrow windows and when the list has only its minimum
    // height. Optional detail/export panels still render above it in their
    // established order.
    content = content.child(controls);
    content = content.child(traffic_list(state, tokens, narrow));
    if narrow {
        // Narrow windows do not have room for prompt, filters, detail/export
        // panels, pagination and the virtual list at once. Make the whole page
        // vertically scrollable instead of letting the growable list collapse
        // to a zero-height clip rect.
        return col()
            .key("traffic-page-scroll")
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(content);
    }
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
                .wrap_anywhere(),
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
                .wrap_anywhere(),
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

fn traffic_list(state: &AppState, tokens: &Tokens, narrow_with_fixed_height: bool) -> El {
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
    let mut list = col().key("rows-scroll").w_full().min_w(0.0).min_h(120.0);
    if narrow_with_fixed_height {
        // In the narrow outer-scroll layout this list has an explicit height
        // and owns only its own row scrolling; it can no longer be flexed to 0.
        list = list.h(240.0);
    } else {
        list = list.grow(1.0);
    }
    list.scroll(ScrollSpec {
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
    let mut content = col()
        .key("devices-list")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(snapshot_banner(
            state,
            tokens,
            "devices",
            |_snapshot| {
                format!(
                    "{} 个设备（typed Devices 查询，含已撤销历史）",
                    state.d5_devices.rows().len()
                )
            },
            "暂无设备（空状态）",
        ));
    if let Some(error) = state.d5_devices.last_error() {
        let error = RedactedText::new(error);
        content = content.child(
            text(format!("设备操作/加载失败（已脱敏）：{}", error.as_str()))
                .key("d5-devices-error")
                .font(tokens.font_label)
                .color(tokens.danger)
                .wrap_anywhere(),
        );
    }
    content = content.child(
        text(format!(
            "GLOBAL evidence view：{} 行 · unknown sources={} · 不显示私钥或 Peer 配置",
            state.d5_devices.rows().len(),
            state.d5_devices.unknown_source_count()
        ))
        .key("d5-devices-summary")
        .font(tokens.font_caption)
        .color(tokens.base.text_secondary)
        .wrap(),
    );
    let mut filters = row()
        .key("d5-device-filters")
        .w_full()
        .gap(tokens.gap_xs)
        .items_center()
        .flex_wrap();
    for (key, label, filter) in [
        ("all", "全部", DeviceFilter::All),
        ("confirmed", "Confirmed", DeviceFilter::Confirmed),
        ("inferred", "Inferred", DeviceFilter::Inferred),
        ("unknown", "Unknown", DeviceFilter::Unknown),
        ("revoked", "Revoked 历史", DeviceFilter::Revoked),
    ] {
        filters = filters.child(
            button_base(
                &format!("d5-devices-filter-{key}"),
                label,
                tokens,
                false,
                false,
            )
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.note_input(tx.input_time());
                s.set_d5_device_filter(filter);
            }),
        );
    }
    content = content.child(filters);
    for (index, row) in state
        .d5_devices
        .filtered_rows()
        .into_iter()
        .enumerate()
        .take(128)
    {
        let device_id = row.id.clone();
        let label = format!(
            "{} · {} · {} · {} · {} · sessions={}",
            row.display_name,
            row.transport
                .map(|transport| transport.as_str())
                .unwrap_or("unknown"),
            row.evidence.label(),
            if row.revoked {
                "revoked history"
            } else {
                "active"
            },
            row.id,
            row.session_count
        );
        let label_for_cell = label.clone();
        content = content.child(
            el().key(format!("d5-device-row-{index}"))
                .role("button")
                .label(label)
                .focusable(true)
                .w_full()
                .px(tokens.gap_md)
                .py(tokens.gap_sm)
                .radius(tokens.radius_md)
                .fill(tokens.base.card)
                .border(1.0, tokens.base.card_border)
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.note_input(tx.input_time());
                    s.select_d5_device(&device_id);
                })
                .child(
                    text(label_for_cell)
                        .font(tokens.font_body)
                        .color(tokens.base.text)
                        .wrap(),
                ),
        );
    }
    if let Some(detail) = state.d5_devices.detail() {
        let device_id = detail.device_id.clone();
        let rename_input = text_input(&state.d5_device_rename, TextStyle::new(13.0, 400.0))
            .key("d5-device-rename-input")
            .label("设备名称")
            .w_full()
            .min_h(30.0)
            .px(tokens.gap_xs)
            .py(3.0)
            .radius(tokens.radius_sm)
            .fill(tokens.base.bg)
            .color(tokens.base.text)
            .on_edit(|s: &mut AppState| &mut s.d5_device_rename);
        let notes_input = text_input(&state.d5_device_notes, TextStyle::new(13.0, 400.0))
            .key("d5-device-notes-input")
            .label("设备备注")
            .w_full()
            .min_h(30.0)
            .px(tokens.gap_xs)
            .py(3.0)
            .radius(tokens.radius_sm)
            .fill(tokens.base.bg)
            .color(tokens.base.text)
            .on_edit(|s: &mut AppState| &mut s.d5_device_notes);
        let save = button_base(
            "d5-device-rename-button",
            "保存名称/备注",
            tokens,
            false,
            false,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.request_d5_device_rename();
        });
        let revoke_id = device_id.clone();
        let revoke = button_base("d5-device-revoke-button", "撤销设备", tokens, false, true)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.note_input(tx.input_time());
                s.open_d5_confirm(D5DangerousAction::RevokeDevice {
                    device_id: revoke_id.clone(),
                });
            });
        let delete_id = device_id.clone();
        let delete = button_base("d5-device-delete-button", "删除设备", tokens, false, true)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.note_input(tx.input_time());
                s.open_d5_confirm(D5DangerousAction::DeleteDevice {
                    device_id: delete_id.clone(),
                });
            });
        content = content.child(
            col()
                .key("d5-device-detail")
                .w_full()
                .gap(tokens.gap_xs)
                .px(tokens.gap_md)
                .py(tokens.gap_sm)
                .radius(tokens.radius_md)
                .fill(tokens.base.card)
                .border(1.0, tokens.base.card_border)
                .child(
                    text(format!(
                        "详情 {} · {} · {} · status={} · identity={} · confidence={} · public_key_present={} · revoked_at={:?}",
                        detail.device_id,
                        detail.display_name,
                        detail.evidence.label(),
                        detail.status.as_str(),
                        detail.identity_source,
                        detail.confidence,
                        detail.public_key_present,
                        detail.revoked_at_ms
                    ))
                    .key("d5-device-detail-summary")
                    .font(tokens.font_body)
                    .color(tokens.base.text)
                    .wrap(),
                )
                .child(
                    text(format!(
                        "notes={} · tunnel={} · source_ip={} · sessions={} · network={}",
                        detail.notes,
                        detail.tunnel_addr.as_deref().unwrap_or("–"),
                        detail.source_ip.as_deref().unwrap_or("–"),
                        detail.session_count,
                        detail.network.as_deref().unwrap_or("–")
                    ))
                    .key("d5-device-detail-notes")
                    .font(tokens.font_caption)
                    .color(tokens.base.text_secondary)
                    .wrap(),
                )
                .child(rename_input)
                .child(notes_input)
                .child(
                    row()
                        .gap(tokens.gap_xs)
                        .items_center()
                        .child(save)
                        .child(revoke)
                        .child(delete),
                ),
        );
    } else {
        content = content.child(
            text("选择设备查看详情、重命名/编辑备注、撤销或删除（危险操作二次确认）。")
                .key("d5-device-detail-empty")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap(),
        );
    }
    content
}

fn doctor_status_color(status: GatewayDoctorStatus, tokens: &Tokens) -> Color {
    match status {
        GatewayDoctorStatus::Blocked => tokens.danger,
        GatewayDoctorStatus::Warning | GatewayDoctorStatus::Unknown => tokens.warning,
        GatewayDoctorStatus::Info => tokens.base.text_secondary,
        GatewayDoctorStatus::Ok => tokens.success,
    }
}

fn doctor_overall_color(
    report: Option<&GatewayDoctorReport>,
    error: Option<&str>,
    tokens: &Tokens,
) -> Color {
    match (report, error) {
        (Some(report), _) => doctor_status_color(report.overall, tokens),
        (None, Some(_)) => tokens.danger,
        (None, None) => tokens.warning,
    }
}

fn doctor_check_key(prefix: &str, id: &str) -> String {
    let safe: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("{prefix}-{safe}")
}

fn doctor_overall_element(
    prefix: &str,
    label: &str,
    report: Option<&GatewayDoctorReport>,
    error: Option<&str>,
    tokens: &Tokens,
) -> El {
    text(format!("{label}：{}", overall_text(report, error)))
        .key(format!("{prefix}-overall"))
        .font(tokens.font_label)
        .color(doctor_overall_color(report, error, tokens))
        .wrap_anywhere()
}

fn doctor_check_elements(
    prefix: &str,
    report: Option<&GatewayDoctorReport>,
    tokens: &Tokens,
) -> Vec<El> {
    let Some(report) = report else {
        return Vec::new();
    };
    report
        .checks
        .iter()
        .map(|check| {
            text(check.render_line())
                .key(doctor_check_key(prefix, &check.id))
                .font(tokens.font_caption)
                .color(doctor_status_color(check.status, tokens))
                .wrap_anywhere()
        })
        .collect()
}

fn doctor_check_box(
    prefix: &str,
    report: Option<&GatewayDoctorReport>,
    tokens: &Tokens,
) -> Option<El> {
    let report = report?;
    if report.checks.is_empty() {
        return None;
    }
    // Doctor feedback belongs to the card's measured height so the outer
    // `gateway-scroll` reaches every check; nested fixed-height scroll boxes
    // clipped long feedback and left the outer scroll range too short.
    let mut box_el = col()
        .key(format!("{prefix}-box"))
        .w_full()
        .min_w(0.0)
        .gap(2.0);
    for child in doctor_check_elements(prefix, Some(report), tokens) {
        box_el = box_el.child(child);
    }
    Some(box_el)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GatewayPageStage {
    /// First full Gateway body frame after the input shell: status card and the
    /// primary Wi-Fi-only card stay interactive; advanced WireGuard card, doctor
    /// check rows and detail lists complete on the immediate follow-up frame.
    Primary,
    /// Complete Gateway page (all cards, doctor checks and detail lists).
    Full,
}

fn gateway_page(state: &AppState, tokens: &Tokens, stage: GatewayPageStage) -> El {
    let mut content = col()
        .key("gateway-page")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(guide_page_entry(tokens, "gateway"))
        .child(snapshot_banner(
            state,
            tokens,
            "gateway",
            |_snapshot| "Gateway 状态（真实 Engine 查询）".into(),
            "Gateway 未就绪",
        ));
    if let Some(error) = state.d5_gateway.last_error() {
        let error = RedactedText::new(error);
        content = content.child(
            text(format!("Gateway 错误（已脱敏）：{}", error.as_str()))
                .key("d5-gateway-error")
                .font(tokens.font_label)
                .color(tokens.danger)
                .wrap_anywhere(),
        );
    }
    let model = state.d5_gateway.model();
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
                    "{} · health={} · source={} · endpoint={} · block_quic={}",
                    model.transport_label,
                    model.health_label,
                    model.source,
                    model.listen_endpoint.as_deref().unwrap_or("unknown"),
                    model.requested_block_quic
                ))
                .key("d5-gateway-summary")
                .font(tokens.font_body)
                .color(tokens.base.text)
                .wrap(),
            )
            .child(
                text(match &model.traffic {
                    Some(traffic) => format!(
                        "counters: status={} age_ms={} http={} https={} dns_queries={} dns_failures={} udp_blocked={} quic_blocked={} quic_direct={} ipv6_dropped={} rejected={}",
                        traffic.status_label,
                        traffic
                            .age_ms
                            .map(|age| age.to_string())
                            .unwrap_or_else(|| "unknown".into()),
                        GatewayTrafficModel::counter_text(traffic.counters.http_captured),
                        GatewayTrafficModel::counter_text(traffic.counters.https_captured),
                        GatewayTrafficModel::counter_text(traffic.counters.dns_queries),
                        GatewayTrafficModel::counter_text(traffic.counters.dns_failures),
                        GatewayTrafficModel::counter_text(traffic.counters.udp_blocked),
                        GatewayTrafficModel::counter_text(traffic.counters.quic_blocked),
                        GatewayTrafficModel::counter_text(traffic.counters.quic_direct),
                        GatewayTrafficModel::counter_text(traffic.counters.ipv6_dropped),
                        GatewayTrafficModel::counter_text(traffic.counters.rejected_packets)
                    ),
                    None => "counters: unavailable (no traffic view; unknown, not zero)".into(),
                })
                .key("d5-gateway-counters")
                .font(tokens.font_mono)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            )
            .child(
                text(format!(
                    "flow: freshness={} l3_packets={} l3_bytes={} l4_flows={} l4_packets={} l4_bytes={} application_plaintext={} scope={} error={}",
                    model.flow_evidence.freshness_label,
                    GatewayTrafficModel::counter_text(model.flow_evidence.counters.l3_packets),
                    GatewayTrafficModel::counter_text(model.flow_evidence.counters.l3_bytes),
                    GatewayTrafficModel::counter_text(model.flow_evidence.counters.l4_flows),
                    GatewayTrafficModel::counter_text(model.flow_evidence.counters.l4_packets),
                    GatewayTrafficModel::counter_text(model.flow_evidence.counters.l4_bytes),
                    model.flow_evidence.application_plaintext,
                    model.flow_evidence.scope_text,
                    model.flow_evidence.capture_error.as_deref().unwrap_or("none")
                ))
                .key("d5-gateway-flow-evidence")
                .font(tokens.font_mono)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            )
            .child(
                text(format!(
                    "flow classes (observed L3 packets/bytes by class; not forwarding/drop proof): {}",
                    flow_classes_text(&model.flow_evidence.counters)
                ))
                .key("d5-gateway-flow-classes")
                .font(tokens.font_mono)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            )
            .child(
                text(format!(
                    "recovery: status={} errors={} timeline_events={}",
                    model.recovery.status,
                    model.recovery.errors.len(),
                    model.timeline.len()
                ))
                .key("d5-gateway-recovery")
                .font(tokens.font_label)
                .color(tokens.base.text)
                .wrap(),
            ),
    );
    let refresh = button_base(
        "d5-gateway-refresh",
        "刷新 Gateway 状态",
        tokens,
        false,
        false,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        let _ = s.request_d5_gateway_refresh();
    });
    let start_singbox = button_base(
        "d5-gateway-start-singbox",
        "启动 SingBox Beta（确认）",
        tokens,
        false,
        true,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        s.open_d5_confirm(D5DangerousAction::GatewayStart {
            transport: TransportId::SingBox,
        });
    });
    let stop_singbox = button_base(
        "d5-gateway-stop-singbox",
        "停止 SingBox Beta（确认）",
        tokens,
        false,
        true,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        s.open_d5_confirm(D5DangerousAction::GatewayStop {
            transport: TransportId::SingBox,
        });
    });
    let start_wireguard = button_base(
        "d5-gateway-start-wireguard",
        "启动 WireGuard（确认）",
        tokens,
        false,
        true,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        s.open_d5_confirm(D5DangerousAction::GatewayStart {
            transport: TransportId::WireGuard,
        });
    });
    let stop_wireguard = button_base(
        "d5-gateway-stop-wireguard",
        "停止 WireGuard（确认）",
        tokens,
        false,
        true,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        s.open_d5_confirm(D5DangerousAction::GatewayStop {
            transport: TransportId::WireGuard,
        });
    });
    let wifi_supported = state.d5_setup.model().gateway_supported || model.supported;
    let singbox_report = state.d5_gateway.doctor(TransportId::SingBox);
    let singbox_error = state.d5_gateway.doctor_error(TransportId::SingBox);
    let wireguard_report = state.d5_gateway.doctor(TransportId::WireGuard);
    let wireguard_error = state.d5_gateway.doctor_error(TransportId::WireGuard);
    let availability = if !wifi_supported {
        "BLOCKED：当前平台不支持 macOS 透明网关；请回退到 HTTP 代理 + 公开 CA 二维码。".to_string()
    } else {
        availability_text(singbox_report, singbox_error)
    };
    let availability_color = if !wifi_supported {
        tokens.danger
    } else {
        match (singbox_report, singbox_error) {
            (Some(report), _) => doctor_status_color(report.overall, tokens),
            (None, Some(_)) => tokens.danger,
            (None, None) => tokens.warning,
        }
    };
    let mut wifi_card = col()
        .key("gateway-wifi-card")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(2.0, tokens.accent)
        .child(
            text("普通网关（Wi‑Fi-only）：SingBox 透明网关（macOS Beta）")
                .key("gateway-wifi-title")
                .font(tokens.font_heading)
                .color(tokens.accent)
                .wrap(),
        )
        .child(
            text(WIFI_ONLY_GATEWAY_NOTE)
                .key("gateway-wifi-prerequisites")
                .font(tokens.font_caption)
                .color(tokens.base.text)
                .wrap(),
        )
        .child(
            text(availability)
                .key("gateway-wifi-availability")
                .font(tokens.font_label)
                .color(availability_color)
                .wrap(),
        )
        .child(
            row()
                .key("gateway-wifi-controls")
                .w_full()
                .gap(tokens.gap_xs)
                .items_center()
                .flex_wrap()
                .child(refresh)
                .child(start_singbox)
                .child(stop_singbox),
        )
        .child(doctor_overall_element(
            "gateway-wifi-doctor",
            "只读 doctor（SingBox/TUN/pf）",
            singbox_report,
            singbox_error,
            tokens,
        ));
    if stage == GatewayPageStage::Full
        && let Some(checks) = doctor_check_box("gateway-wifi-doctor-check", singbox_report, tokens)
    {
        wifi_card = wifi_card.child(checks);
    }
    wifi_card = wifi_card.child(
        text("不可用/未知时回退：使用 HTTP 代理 + Setup/使用指南的公开 CA 二维码（不需要 root、TUN/pf 或外部 GPL-3.0 sing-box）。doctor 仅只读检查，不会启动/停止网关，也不会提权或输出密钥。")
            .key("gateway-wifi-fallback")
            .font(tokens.font_caption)
            .color(tokens.base.text_secondary)
            .wrap(),
    );
    let mut gateway_controls = col()
        .key("d5-gateway-controls")
        .w_full()
        .gap(tokens.gap_sm)
        .child(wifi_card);
    if stage == GatewayPageStage::Full {
        let mut wireguard_advanced_card = col()
            .key("gateway-wireguard-advanced-card")
            .w_full()
            .gap(tokens.gap_xs)
            .px(tokens.gap_md)
            .py(tokens.gap_sm)
            .radius(tokens.radius_md)
            .fill(tokens.base.card)
            .border(1.0, tokens.base.card_border)
            .child(
                text("高级/开发者 opt-in：WireGuard RC（不属于普通 Wi‑Fi-only 网关主流程）")
                    .key("gateway-wireguard-advanced-title")
                    .font(tokens.font_heading)
                    .color(tokens.base.text)
                    .wrap(),
            )
            .child(
                text(WIREGUARD_ADVANCED_NOTE)
                    .key("gateway-wireguard-advanced-note")
                    .font(tokens.font_caption)
                    .color(tokens.warning)
                    .wrap(),
            )
            .child(
                row()
                    .key("gateway-wireguard-advanced-controls")
                    .w_full()
                    .gap(tokens.gap_xs)
                    .items_center()
                    .flex_wrap()
                    .child(start_wireguard)
                    .child(stop_wireguard),
            )
            .child(doctor_overall_element(
                "gateway-wireguard-doctor",
                "只读 doctor（WireGuard VPN opt-in）",
                wireguard_report,
                wireguard_error,
                tokens,
            ));
        if let Some(checks) =
            doctor_check_box("gateway-wireguard-doctor-check", wireguard_report, tokens)
        {
            wireguard_advanced_card = wireguard_advanced_card.child(checks);
        }
        wireguard_advanced_card = wireguard_advanced_card.child(
            text("高级 WireGuard 前置未满足时请回退 HTTP 代理 + 公开 CA 二维码；doctor 仅只读检查，不会启动/停止、提权或输出密钥。")
                .key("gateway-wireguard-doctor-fallback")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap(),
        );
        gateway_controls = gateway_controls.child(wireguard_advanced_card);
        if let Some(outcome) = state.d5_gateway.last_control_outcome() {
            content = content.child(
                text(format!(
                    "最近控制结果（仅记录 typed outcome，状态仍需真实查询）：{outcome}"
                ))
                .key("d5-gateway-last-outcome")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            );
        }
        for (index, error) in model.recovery.errors.iter().enumerate() {
            content = content.child(
                text(format!("recovery error：{error}"))
                    .key(format!("d5-gateway-recovery-error-{index}"))
                    .font(tokens.font_caption)
                    .color(tokens.danger)
                    .wrap_anywhere(),
            );
        }
        for (index, entry) in model.timeline.iter().take(32).enumerate() {
            content = content.child(
                text(format!(
                    "timeline {} · {} · {}",
                    entry.at_ms, entry.kind, entry.detail
                ))
                .key(format!("d5-gateway-timeline-{index}"))
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            );
        }
        for (index, peer) in model.peers.iter().take(64).enumerate() {
            content = content.child(
                text(format!(
                    "peer {} · identity={} · online={} · handshake_at_ms={} · rx={} · tx={} · error={}",
                    peer.display_name.as_deref().unwrap_or("unnamed"),
                    peer.identity,
                    peer.online,
                    peer.last_handshake_at_ms
                        .map(|at| at.to_string())
                        .unwrap_or_else(|| "never".into()),
                    peer.rx_bytes,
                    peer.tx_bytes,
                    peer.last_error.as_deref().unwrap_or("none")
                ))
                .key(format!("d5-gateway-peer-{index}"))
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
            );
        }
    }
    content = content.child(gateway_controls);
    col()
        .key("gateway-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content)
}

fn flow_classes_text(counters: &GatewayFlowCountersView) -> String {
    if counters.per_class.is_empty() {
        return "unknown".into();
    }
    counters
        .per_class
        .iter()
        .map(|(class, counter)| {
            format!(
                "{}={}/{}",
                class.as_str(),
                GatewayTrafficModel::counter_text(counter.packets),
                GatewayTrafficModel::counter_text(counter.bytes)
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn setup_page(state: &AppState, tokens: &Tokens) -> El {
    let mut content = col()
        .key("setup-page")
        .w_full()
        .gap(tokens.gap_sm)
        .child(page_heading(state.route.title(), tokens))
        .child(guide_page_entry(tokens, "setup"))
        .child(snapshot_banner(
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
        ));
    if let Some(error) = state.d5_setup.last_error() {
        let error = RedactedText::new(error);
        content = content.child(
            text(format!("Setup/Peer 错误（已脱敏）：{}", error.as_str()))
                .key("d5-setup-error")
                .font(tokens.font_label)
                .color(tokens.danger)
                .wrap_anywhere(),
        );
    }
    let setup = state.d5_setup.model();
    let setup_lan = usable_lan_ip(&setup.lan_ip);
    let setup_lan_display = setup_lan
        .clone()
        .unwrap_or_else(|| "未检测到可用局域网地址".into());
    let public_ca = PublicCaQrModel::from_setup_fields(
        setup_lan.as_deref().unwrap_or(""),
        setup.ca_port,
        &setup.ca_url,
        &setup.ca_page_url,
    );
    let setup_ca_page_url = public_ca.ca_page_url.clone();
    let mut setup_card = col()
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
                "platform={} · proxy={} · transparent={} · web={} · ca={} · lan={}",
                setup.platform,
                setup.proxy_port,
                setup.transparent_port,
                if setup.web_port == 0 {
                    "未监听".to_string()
                } else {
                    setup.web_port.to_string()
                },
                if setup.ca_port == 0 {
                    "未监听".to_string()
                } else {
                    setup.ca_port.to_string()
                },
                setup_lan_display
            ))
            .key("setup-ports")
            .font(tokens.font_label)
            .color(tokens.base.text)
            .wrap(),
        );
    if setup_lan.is_none() {
        setup_card = setup_card.child(
            text(NO_LAN_HINT)
                .key("setup-lan-hint")
                .font(tokens.font_caption)
                .color(tokens.danger)
                .wrap(),
        );
    }
    if let SnapshotState::Ready(snapshot) = &state.snapshot {
        setup_card = setup_card
            .child(
                text(format!(
                    "profile path={} · CA SHA-256={}",
                    snapshot.profile.path,
                    if snapshot.profile.ca_fingerprint_sha256.is_empty() {
                        "unavailable"
                    } else {
                        snapshot.profile.ca_fingerprint_sha256.as_str()
                    }
                ))
                .key("setup-profile-identity")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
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
            );
        for (index, notice) in snapshot.profile.notices.iter().enumerate() {
            setup_card = setup_card.child(
                text(format!("profile notice: {notice}"))
                    .key(format!("setup-profile-notice-{index}"))
                    .font(tokens.font_caption)
                    .color(tokens.warning)
                    .wrap_anywhere(),
            );
        }
    }
    content = content.child(setup_card);
    let ca_visible = state.d5_setup.copy_ca_certificate().is_some();
    let mut ca_card = col()
        .key("d5-ca-card")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text(format!(
                "CA：page={} · certificate_visible={}",
                setup_ca_page_url, ca_visible
            ))
            .key("d5-ca-summary")
            .font(tokens.font_label)
            .color(tokens.base.text)
            .wrap(),
        );
    if setup_lan.is_none() {
        ca_card = ca_card.child(
            text("CA 页面 URL 需要可用局域网地址；请先修复 LAN 地址/设置 PROXYBOT_LAN_IP，或使用下方“显示 CA 证书/复制 CA 证书”。")
                .key("d5-ca-lan-hint")
                .font(tokens.font_caption)
                .color(tokens.danger)
                .wrap(),
        );
    }
    ca_card = ca_card.child(public_ca_qr_panel("setup", &public_ca, tokens));
    if let Some(pem) = state.d5_setup.copy_ca_certificate() {
        ca_card = ca_card.child(
            text(pem.to_string())
                .key("d5-ca-pem")
                .font(tokens.font_mono)
                .color(tokens.base.text_secondary)
                .wrap_anywhere(),
        );
    }
    let ca_show = button_base("d5-ca-show", "显示 CA 证书", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_show_ca_certificate();
        },
    );
    let ca_copy = button_base("d5-ca-copy", "复制 CA 证书", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_copy_ca_to(tx);
        },
    );
    let ca_clear = button_base("d5-ca-clear", "清理 CA 显示", tokens, false, true).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_clear_ca_certificate();
        },
    );
    ca_card = ca_card.child(
        row()
            .gap(tokens.gap_xs)
            .items_center()
            .flex_wrap()
            .child(ca_show)
            .child(ca_copy)
            .child(ca_clear),
    );
    content = content.child(ca_card);

    let peer_input = text_input(&state.d5_peer_name, TextStyle::new(13.0, 400.0))
        .key("d5-peer-name-input")
        .label("新 WireGuard peer 名称")
        .grow(1.0)
        .min_w(0.0)
        .min_h(30.0)
        .px(tokens.gap_xs)
        .py(3.0)
        .radius(tokens.radius_sm)
        .fill(tokens.base.bg)
        .color(tokens.base.text)
        .on_edit(|s: &mut AppState| &mut s.d5_peer_name);
    let peer_add = button_base(
        "d5-peer-add-button",
        "添加 peer（确认）",
        tokens,
        false,
        false,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        let name = s.d5_peer_name.text.clone();
        s.d5_peer_add(&name);
    });
    let rotate_server = button_base(
        "d5-peer-rotate-server",
        "轮换 server key（确认）",
        tokens,
        false,
        true,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input(tx.input_time());
        s.d5_peer_rotate_server();
    });
    let mut peer_card = col()
        .key("d5-peer-card")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .child(
            text(
                "WireGuard peers（public metadata；一次性 config/QR 默认隐藏，显式显示/复制/清理）",
            )
            .font(tokens.font_label)
            .color(tokens.base.text)
            .wrap(),
        )
        .child(
            text(WIREGUARD_ADVANCED_NOTE)
                .key("d5-peer-advanced-note")
                .font(tokens.font_caption)
                .color(tokens.warning)
                .wrap(),
        )
        .child(
            row()
                .gap(tokens.gap_xs)
                .items_center()
                .flex_wrap()
                .child(peer_input)
                .child(peer_add)
                .child(rotate_server),
        );
    for (index, peer) in state.d5_setup.peers().iter().take(64).enumerate() {
        let peer_id_revoke = peer.id.clone();
        let peer_id_reissue = peer.id.clone();
        let peer_id_rotate = peer.id.clone();
        let revoke = button_base(
            &format!("d5-peer-revoke-{index}"),
            "撤销",
            tokens,
            false,
            true,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_peer_revoke(&peer_id_revoke);
        });
        let reissue = button_base(
            &format!("d5-peer-reissue-{index}"),
            "重新签发",
            tokens,
            false,
            false,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_peer_reissue(&peer_id_reissue);
        });
        let rotate = button_base(
            &format!("d5-peer-rotate-{index}"),
            "轮换 key",
            tokens,
            false,
            true,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_peer_rotate_key(&peer_id_rotate);
        });
        peer_card = peer_card.child(
            col()
                .key(format!("d5-peer-{index}"))
                .w_full()
                .gap(tokens.gap_xs)
                .child(
                    text(format!(
                        "{} · {} · {:?} · tunnel={} · endpoint={} · generation={}",
                        peer.id,
                        peer.name,
                        peer.status,
                        peer.tunnel_ip,
                        peer.issued_endpoint,
                        peer.generation
                    ))
                    .font(tokens.font_body)
                    .color(tokens.base.text)
                    .wrap(),
                )
                .child(
                    row()
                        .gap(tokens.gap_xs)
                        .items_center()
                        .flex_wrap()
                        .child(revoke)
                        .child(reissue)
                        .child(rotate),
                ),
        );
    }
    let revealed = state.d5_setup.peer_secret_revealed();
    peer_card = peer_card.child(
        text(if revealed {
            "peer secret：one-time delivery ready；config/QR 仅在显式 show/copy 时显示，清理/离开页面即 zeroize"
        } else {
            "peer secret：not revealed"
        })
        .key("d5-peer-secret-status")
        .font(tokens.font_caption)
        .color(if revealed { tokens.warning } else { tokens.base.text_secondary })
        .wrap(),
    );
    let show_config = button_base("d5-peer-show-config", "显示配置", tokens, false, false)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_show_peer_config();
        });
    let copy_config = button_base("d5-peer-copy-config", "复制配置", tokens, false, false)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_copy_peer_config_to(tx);
        });
    let show_qr = button_base("d5-peer-show-qr", "显示 QR", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_show_peer_qr();
        },
    );
    let copy_qr = button_base("d5-peer-copy-qr", "复制 QR", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_copy_peer_qr_to(tx);
        },
    );
    let clear_secret = button_base("d5-peer-clear", "清理一次性 secret", tokens, false, true)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.d5_clear_peer_delivery();
        });
    peer_card = peer_card.child(
        row()
            .gap(tokens.gap_xs)
            .items_center()
            .flex_wrap()
            .child(show_config)
            .child(copy_config)
            .child(show_qr)
            .child(copy_qr)
            .child(clear_secret),
    );
    if let Some(config) = state.d5_setup.copy_peer_config() {
        peer_card = peer_card.child(
            text(config.to_string())
                .key("d5-peer-config-text")
                .font(tokens.font_mono)
                .color(tokens.base.text)
                .wrap_anywhere(),
        );
    }
    if let Some(qr) = state.d5_setup.copy_peer_qr() {
        peer_card = peer_card.child(
            text(qr.to_string())
                .key("d5-peer-qr-svg")
                .font(tokens.font_mono)
                .color(tokens.base.text)
                .wrap_anywhere(),
        );
    }
    content = content.child(peer_card);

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

fn public_ca_qr_panel(prefix: &str, model: &PublicCaQrModel, tokens: &Tokens) -> El {
    let panel_key = format!("{prefix}-ca-qr-panel");
    let title_key = format!("{prefix}-ca-qr-title");
    let instructions_key = format!("{prefix}-ca-qr-instructions");
    let mut panel = col()
        .key(panel_key)
        .w_full()
        .min_w(0.0)
        .gap(2.0)
        .px(tokens.gap_sm)
        .py(2.0)
        .radius(tokens.radius_md)
        .fill(tokens.base.bg)
        .border(1.0, tokens.base.card_border)
        .child(
            text(model.title())
                .key(title_key)
                .font(tokens.font_label)
                .color(tokens.accent),
        );
    if model.available {
        if let Some((pixels, side)) = model.qr_render() {
            let display = (side as f32).min(92.0);
            let qr_box = col()
                .key(format!("{prefix}-ca-qr-image-box"))
                .px(2.0)
                .py(2.0)
                .radius(tokens.radius_sm)
                .fill(rune::Color::WHITE)
                .border(1.0, tokens.base.card_border)
                .child(
                    el().key(format!("{prefix}-ca-qr-image"))
                        .role("img")
                        .label(
                            "公开 CA 二维码：手机扫码先打开公开 CA 页面，再下载 ca.crt 并手动安装",
                        )
                        .size(display, display)
                        .pixels(&pixels)
                        .image_filter(rune::ImageFilter::Nearest),
                );
            let instructions = col()
                .key(format!("{prefix}-ca-qr-instructions-col"))
                .gap(tokens.gap_xs)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(model.instructions())
                        .key(instructions_key)
                        .font(tokens.font_body)
                        .color(tokens.base.text)
                        .wrap(),
                )
                .child(
                    text(format!("公开 CA 页面：{}", model.ca_page_url))
                        .key(format!("{prefix}-ca-qr-url"))
                        .font(tokens.font_label)
                        .color(tokens.base.text_secondary)
                        .wrap(),
                );
            panel = panel.child(
                row()
                    .key(format!("{prefix}-ca-qr-row"))
                    .w_full()
                    .min_w(0.0)
                    .gap(tokens.gap_md)
                    .items_center()
                    .flex_wrap()
                    .child(qr_box)
                    .child(instructions),
            );
        } else {
            panel = panel.child(
                text("公开 CA 二维码生成失败：无法渲染二维码，请检查公开 CA 页面 URL。")
                    .key(format!("{prefix}-ca-qr-unavailable"))
                    .font(tokens.font_label)
                    .color(tokens.danger)
                    .wrap(),
            );
        }
    } else {
        panel = panel
            .child(
                text(model.instructions())
                    .key(instructions_key)
                    .font(tokens.font_label)
                    .color(tokens.base.text)
                    .wrap(),
            )
            .child(
                text(format!("暂不可用原因：{}", model.unavailable_reason))
                    .key(format!("{prefix}-ca-qr-unavailable"))
                    .font(tokens.font_caption)
                    .color(tokens.danger)
                    .wrap(),
            );
    }
    panel
}

fn guide_prompt_card(state: &AppState, tokens: &Tokens) -> El {
    let guide = GuideModel::from_state(state);
    let open = button_base("guide-prompt-open", "打开使用指南", tokens, true, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.open_guide();
        },
    );
    let dismiss = button_base("guide-prompt-dismiss", "收起", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.dismiss_guide_prompt();
        },
    );
    let proxy_compact = guide.proxy_prompt_line();
    let gateway_compact = format!(
        "Gateway {} · {}",
        guide.gateway_transport, guide.gateway_state
    );
    col()
        .key("guide-prompt")
        .w_full()
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(2.0, tokens.accent)
        .child(
            row()
                .key("guide-prompt-header")
                .w_full()
                .gap(tokens.gap_sm)
                .items_center()
                .flex_wrap()
                .child(
                    text("开始使用")
                        .key("guide-prompt-title")
                        .font(tokens.font_heading)
                        .color(tokens.accent),
                )
                .child(
                    text(proxy_compact)
                        .key("guide-prompt-proxy")
                        .font(tokens.font_label)
                        .color(tokens.base.text)
                        .min_w(0.0)
                        .truncate_fade(),
                )
                .child(
                    text(gateway_compact)
                        .key("guide-prompt-gateway")
                        .font(tokens.font_caption)
                        .color(tokens.base.text_secondary)
                        .min_w(0.0)
                        .truncate_fade(),
                )
                .child(open)
                .child(dismiss),
        )
        .child(
            text(guide.ca_prompt_line())
                .key("guide-prompt-ca")
                .font(tokens.font_label)
                .color(tokens.base.text)
                .wrap(),
        )
}

fn guide_page_entry(tokens: &Tokens, page: &str) -> El {
    let open = button_base(
        "guide-entry-open-button",
        "打开使用指南",
        tokens,
        true,
        false,
    )
    .on_press(|s: &mut AppState, tx: &mut Tx| {
        s.note_input_event(tx.input_time());
        s.open_guide();
    });
    row()
        .key(format!("guide-entry-{page}"))
        .w_full()
        .gap(tokens.gap_sm)
        .items_center()
        .justify_between()
        .flex_wrap()
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.card)
        .border(2.0, tokens.accent)
        .child(
            text("第一次使用？打开应用内使用指南：HTTP 代理+CA / WireGuard Gateway Beta/RC / SingBox 限制 / 排障与卸载")
                .key(format!("guide-entry-{page}-text"))
                .font(tokens.font_label)
                .color(tokens.base.text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(open)
}

fn guide_text(tokens: &Tokens, key: &str, value: impl Into<String>, heading: bool) -> El {
    let value: String = value.into();
    text(value)
        .key(key)
        .font(if heading {
            tokens.font_heading
        } else {
            tokens.font_body
        })
        .color(if heading {
            tokens.accent
        } else {
            tokens.base.text
        })
        .w_full()
        .min_w(0.0)
        .wrap()
}

fn guide_section(tokens: &Tokens, key: &str, title: &str, lines: Vec<El>) -> El {
    let title_key = format!("{key}-title");
    let mut section = col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_xs)
        .child(guide_text(tokens, title_key.as_str(), title, true));
    for line in lines {
        section = section.child(line);
    }
    section
}

fn guide_dialog_view(state: &AppState, tokens: &Tokens) -> El {
    let guide = GuideModel::from_state(state);
    let win_w = if state.lifecycle.window_size.0 > 0.0 {
        state.lifecycle.window_size.0
    } else {
        920.0
    };
    let win_h = if state.lifecycle.window_size.1 > 0.0 {
        state.lifecycle.window_size.1
    } else {
        720.0
    };
    let narrow = win_w < 760.0;
    let modal_w = if narrow {
        (win_w - 24.0).max(280.0)
    } else {
        (win_w - 80.0).clamp(480.0, 760.0)
    };
    let modal_h = (win_h - 40.0).clamp(260.0, 660.0);
    let left = ((win_w - modal_w) / 2.0).max(0.0);
    let top = ((win_h - modal_h) / 2.0).max(0.0);

    let close = button_base("guide-close-button", "关闭指南", tokens, false, false).on_press(
        |s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.close_guide();
        },
    );
    let footer_close = button_base("guide-footer-close-button", "关闭指南", tokens, true, false)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input_event(tx.input_time());
            s.close_guide();
        });
    let status_card = col()
        .key("guide-dynamic")
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_xs)
        .px(tokens.gap_md)
        .py(tokens.gap_sm)
        .radius(tokens.radius_md)
        .fill(tokens.base.bg)
        .border(1.0, tokens.base.card_border)
        .child(
            text(format!(
                "当前状态：连接 {} · profile {} · 平台 {}",
                guide.connection, guide.profile_label, guide.platform
            ))
            .key("guide-dynamic-connection")
            .font(tokens.font_label)
            .color(tokens.base.text)
            .wrap(),
        )
        .child(
            text(guide.proxy_line())
                .key("guide-dynamic-http")
                .font(tokens.font_label)
                .color(tokens.base.text)
                .wrap(),
        )
        .child(
            text(guide.ca_page_line())
                .key("guide-dynamic-ca")
                .font(tokens.font_label)
                .color(tokens.base.text)
                .wrap(),
        )
        .child(
            text(guide.gateway_line())
                .key("guide-dynamic-gateway")
                .font(tokens.font_label)
                .color(tokens.base.text)
                .wrap(),
        )
        .child(
            text("以上地址/端口/状态来自当前真实 Engine 设置与快照；若显示“读取中”，等待连接恢复后会自动更新。")
                .key("guide-dynamic-note")
                .font(tokens.font_caption)
                .color(tokens.base.text_secondary)
                .wrap(),
        );

    let http_section = guide_section(
        tokens,
        "guide-section-http",
        "1. 推荐：通过 Wi‑Fi 设置接入（HTTP 代理 + 公开 CA 二维码）",
        vec![
            guide_text(tokens, "guide-http-step-1", guide.ca_install_step(), false),
            public_ca_qr_panel("guide", &guide.public_ca, tokens),
            guide_text(
                tokens,
                "guide-android-ca-note",
                guide.android_ca_note(),
                false,
            ),
            guide_text(tokens, "guide-http-step-2", guide.proxy_step(), false),
            guide_text(tokens, "guide-http-step-3", guide.verify_step(), false),
            guide_text(tokens, "guide-http-step-4", guide.cleanup_step(), false),
            guide_text(
                tokens,
                "guide-http-note",
                "说明：只对 HTTP 代理流量解密 HTTPS；应用证书固定（pinning）或非 HTTP(S) 流量可能看不到；不要在未授权设备上使用。",
                false,
            ),
        ],
    );
    let mut wifi_gateway_lines = vec![guide_text(
        tokens,
        "guide-wifi-gateway-note",
        WIFI_ONLY_GATEWAY_NOTE,
        false,
    )];
    for (index, step) in guide.wifi_only_gateway_steps().iter().enumerate() {
        let key = format!("guide-singbox-step-{}", index + 1);
        wifi_gateway_lines.push(guide_text(tokens, key.as_str(), step.clone(), false));
    }
    let wifi_gateway_section = guide_section(
        tokens,
        "guide-section-singbox",
        "2. 普通网关（Wi‑Fi-only）：SingBox 透明网关（macOS Beta，需 root/TUN/pf + 外部 sing-box）",
        wifi_gateway_lines,
    );
    let mut wireguard_lines = vec![guide_text(
        tokens,
        "guide-wireguard-advanced-note",
        WIREGUARD_ADVANCED_NOTE,
        false,
    )];
    for (index, step) in guide.advanced_wireguard_steps().iter().enumerate() {
        let key = format!("guide-wireguard-step-{}", index + 1);
        wireguard_lines.push(guide_text(tokens, key.as_str(), step.clone(), false));
    }
    let wireguard_section = guide_section(
        tokens,
        "guide-section-wireguard",
        "3. 高级/开发者 opt-in：WireGuard RC（不属于普通 Wi‑Fi-only 网关主流程）",
        wireguard_lines,
    );
    let pages_section = guide_section(
        tokens,
        "guide-section-pages",
        "4. 页面说明（Traffic / Devices / Gateway / Setup）",
        vec![
            guide_text(
                tokens,
                "guide-page-traffic",
                "Traffic · 流量：实时/历史请求列表、筛选、点击行看详情（Headers/Body/TLS）、暂停 UI 更新（捕获仍在继续）、导出 HAR、清除流量（危险操作二次确认）。",
                false,
            ),
            guide_text(
                tokens,
                "guide-page-devices",
                "Devices · 设备：已确认/推断/未知/已撤销设备，重命名、备注、撤销/删除（二次确认）；不展示私钥。",
                false,
            ),
            guide_text(
                tokens,
                "guide-page-gateway",
                "Gateway · 网关：普通 Wi‑Fi-only 网关仅支持 SingBox 透明网关（需 macOS root/TUN/pf + 外部 GPL-3.0 sing-box，Desktop 不自提权；不可用/未知时回退 HTTP 代理）；WireGuard 仅作为高级/开发者 opt-in（需 WireGuard 客户端/VPN，不属于普通流程）；实际监听/健康/计数器/恢复/启动停止均需确认。",
                false,
            ),
            guide_text(
                tokens,
                "guide-page-setup",
                "Setup · 设置与诊断：真实端口、公开 CA 二维码/显示复制/清理、高级 WireGuard peers/一次性配置/QR（opt-in）、脱敏诊断；离开会清理一次性 secret。",
                false,
            ),
        ],
    );
    let safety_section = guide_section(
        tokens,
        "guide-section-safety",
        "5. 敏感信息、停止/卸载与最低排障",
        vec![
            guide_text(
                tokens,
                "guide-safety-1",
                "敏感信息：公开 CA 证书可安装，但 ca.key/私钥、Traffic 抓包内容、peer 配置/QR、Token 都不要发给别人或上传公共位置；一次性 peer 配置/QR 只用一次，清理/离开页面后需重新签发。",
                false,
            ),
            guide_text(
                tokens,
                "guide-stop-uninstall",
                "停止/卸载：退出应用会停止捕获并释放 profile/端口；卸载 Preview 版可退出后把 ProxyBot.app 移到废纸篓。默认不会自动删除 profile/CA/抓包数据；如需彻底清理，先在 Setup 核对当前 profile，再删除其数据目录，并在系统钥匙串/设备上移除 ProxyBot CA、恢复手机 Wi‑Fi 的代理/网关为自动；不要误删他人数据。",
                false,
            ),
            guide_text(
                tokens,
                "guide-troubleshooting",
                "最低排障：① 看不到流量→确认同一 Wi‑Fi、手机只在 Wi‑Fi 设置填上面的 HTTP 代理地址/端口、通过公开 CA 二维码安装并信任 CA、未暂停/筛选/清空；② 公开 CA 二维码打不开→确认 Setup/指南显示后端真实绑定的公开 CA 页面 URL、无防火墙/AP 隔离，或临时改用 Setup 的显示/复制 CA 证书；③ TLS 失败→确认信任 CA，部分 pinning 应用/非 HTTP 流量不支持；④ 普通 Wi‑Fi-only 网关异常→检查是否 macOS、root/TUN/pf + 外部 GPL-3.0 sing-box 是否满足、Gateway 可用性状态/错误（Xiaomi/MIUI 需在 Wi‑Fi 详情 → IP 设置 → 静态 填同网段手机 IP/网关/DNS）；未知或失败时回退 HTTP 代理，不要把高级 WireGuard opt-in 当作普通网关；⑤ profile busy→关闭占用同一数据目录的另一个实例；⑥ 显式代理清理→把 Wi‑Fi HTTP 代理恢复“关闭/自动”后，若 Xiaomi/MIUI 仍把网络验证/流量发往旧代理（仅切换 Wi‑Fi 可能无效），重启手机清除缓存代理并确认联网恢复，再判定清理成功（不要关闭或绕过 TLS 安全警告）。",
                false,
            ),
            guide_text(
                tokens,
                "guide-release-boundary",
                "发布边界：开源社区 Preview 为 unsigned/未 notarized；不声称 Apple Developer ID、公证、stapling 或 Gatekeeper；Gateway 仍为 Beta，WireGuard 仅高级/开发者 opt-in，不声称物理设备验收；以上信息不是法律意见。",
                false,
            ),
        ],
    );

    let heading = row()
        .key("guide-header")
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_sm)
        .items_center()
        .justify_between()
        .px(tokens.gap_lg)
        .py(tokens.gap_md)
        .child(
            text("使用指南 · 开始使用")
                .key("guide-title")
                .font(tokens.font_title)
                .color(tokens.base.text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(close);

    let content = col()
        .key("guide-content")
        .w_full()
        .min_w(0.0)
        .gap(tokens.gap_md)
        .px(tokens.gap_lg)
        .py(tokens.gap_md)
        .child(status_card)
        .child(http_section)
        .child(wifi_gateway_section)
        .child(wireguard_section)
        .child(pages_section)
        .child(safety_section);
    let scroll = col()
        .key("guide-scroll")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content);
    let footer = row()
        .key("guide-footer")
        .w_full()
        .justify_end()
        .px(tokens.gap_lg)
        .py(tokens.gap_sm)
        .child(footer_close);

    col()
        .key("guide-modal")
        .role("dialog")
        .label("使用指南（开始使用）")
        .w(modal_w)
        .h(modal_h)
        .min_w(0.0)
        .min_h(0.0)
        .gap(0.0)
        .radius(tokens.radius_lg)
        .fill(tokens.base.card)
        .border(2.0, tokens.accent)
        .pin(Some(left), Some(top), None, None)
        .modal(true, |s: &mut AppState| {
            s.close_guide();
        })
        .child(heading)
        .child(scroll)
        .child(footer)
}
