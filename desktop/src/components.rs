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
                .max_lines(1),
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
    let mut sidebar = col()
        .key("sidebar")
        .w(190.0)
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
                    .wrap(),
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

fn traffic_page(state: &AppState, tokens: &Tokens) -> El {
    let heading = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(page_heading(state.route.title(), tokens))
        .child(
            button_base(
                "danger-clear-button",
                "清除流量（危险操作）",
                tokens,
                false,
                true,
            )
            .on_press(|s: &mut AppState, tx: &mut Tx| {
                s.note_input_event(tx.input_time());
                s.open_clear_traffic_confirm();
            }),
        );
    let banner = snapshot_banner(
        state,
        tokens,
        "traffic",
        |snapshot| {
            format!(
                "快照 r{} · {} 条真实 Engine 元数据行（无 Body/Headers/Token）",
                snapshot.revision,
                snapshot.traffic.len()
            )
        },
        "暂无流量：使用确认清除后显示空状态",
    );
    let input_card = input_card_view(state, tokens);
    let list = traffic_list(state, tokens);
    col()
        .key("page-traffic")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(tokens.gap_sm)
        .child(heading)
        .child(banner)
        .child(input_card)
        .child(list)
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
    let row_style = TextStyle::new(12.5, 400.0);
    col()
        .key("rows-scroll")
        .w_full()
        .grow(1.0)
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
                        let label = match &s.snapshot {
                            SnapshotState::Ready(snapshot) => snapshot
                                .traffic
                                .get(index)
                                .map(|row| {
                                    format!(
                                        "{:05} · {} {} · {} · {} · {}ms · {}",
                                        row.id,
                                        row.method,
                                        row.host,
                                        row.path,
                                        row.status,
                                        row.duration_ms,
                                        row.source
                                    )
                                })
                                .unwrap_or_else(|| format!("{index:05} · 元数据占位行")),
                            _ => format!("{index:05} · 加载中 · 虚拟列表行 · 中文可读性检查"),
                        };
                        row()
                            .key(format!("row-{index}"))
                            .w_full()
                            .h(30.0)
                            .items_center()
                            .px(6.0)
                            .child(text(label).font(row_style).color(row_color).max_lines(1))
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
