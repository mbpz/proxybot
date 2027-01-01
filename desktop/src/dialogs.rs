//! Toast stack and dangerous-action confirmation modal components.

use crate::app::{AppState, ToastKind};
use crate::theme::Tokens;
use rune::{El, Tx, col, el, row, text};

pub fn toast_color(kind: ToastKind, tokens: &Tokens) -> rune::Color {
    match kind {
        ToastKind::Info => tokens.accent,
        ToastKind::Success => tokens.success,
        ToastKind::Warning => tokens.warning,
        ToastKind::Error => tokens.danger,
    }
}

/// Renders the bounded toast stack with per-toast typed dismissal.
pub fn toasts_view(state: &AppState, tokens: &Tokens) -> El {
    let mut stack = col()
        .key("toast-stack")
        .w_full()
        .px(tokens.gap_lg)
        .pb(tokens.gap_sm)
        .gap(tokens.gap_xs);
    for toast in &state.toasts {
        let id = toast.id;
        let accent = toast_color(toast.kind, tokens);
        let dismiss_label = format!("关闭{}提示 {}", toast.kind.label(), toast.message);
        let dismiss = el()
            .key(format!("toast-dismiss-{id}"))
            .role("button")
            .label(dismiss_label)
            .focusable(true)
            .px(tokens.gap_sm)
            .py(4.0)
            .radius(tokens.radius_sm)
            .fill(tokens.muted_fill)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                s.note_input(tx.input_time());
                s.dismiss_toast(id);
            })
            .child(text("关闭").font(tokens.font_label).color(tokens.base.text));
        let card = row()
            .key(format!("toast-{id}"))
            .role("status")
            .w_full()
            .items_center()
            .justify_between()
            .gap(tokens.gap_sm)
            .px(tokens.gap_md)
            .py(tokens.gap_sm)
            .radius(tokens.radius_md)
            .fill(if matches!(toast.kind, ToastKind::Error) {
                tokens.danger_soft
            } else {
                tokens.base.card
            })
            .border(1.0, accent)
            .child(
                text(toast.message.as_str().to_string())
                    .font(tokens.font_label)
                    .color(tokens.base.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
            .child(dismiss);
        stack = stack.child(card);
    }
    stack
}

/// Renders the modal confirmation card only while a dangerous action is pending.
pub fn confirm_dialog_view(state: &AppState, tokens: &Tokens) -> Option<El> {
    let dialog = state.dialog.as_ref()?;
    let cancel = el()
        .key("confirm-cancel")
        .role("button")
        .label(format!("取消{}", dialog.title))
        .focusable(true)
        .autofocus()
        .press_on_return()
        .px(tokens.gap_md)
        .py(7.0)
        .radius(tokens.radius_sm)
        .fill(tokens.base.card)
        .border(1.0, tokens.base.card_border)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.cancel_dialog();
        })
        .child(
            text(dialog.cancel_label.clone())
                .font(tokens.font_label)
                .color(tokens.base.text),
        );
    let confirm = el()
        .key("confirm-confirm")
        .role("button")
        .label(format!("确认{}", dialog.title))
        .focusable(true)
        .press_on_return()
        .px(tokens.gap_md)
        .py(7.0)
        .radius(tokens.radius_sm)
        .fill(tokens.danger)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.note_input(tx.input_time());
            s.confirm_dialog();
        })
        .child(
            text(dialog.confirm_label.clone())
                .font(tokens.font_label)
                .color(tokens.accent_text),
        );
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
        (win_w - 80.0).clamp(480.0, 520.0)
    };
    let left = ((win_w - modal_w) / 2.0).max(0.0);
    let top = if narrow {
        170.0_f32.min((win_h - 140.0).max(12.0))
    } else {
        170.0
    };
    let modal = col()
        .key("confirm-modal")
        .role("dialog")
        .label(dialog.title.clone())
        .w(modal_w)
        .min_w(0.0)
        .px(tokens.gap_lg)
        .py(tokens.gap_md)
        .gap(tokens.gap_sm)
        .radius(tokens.radius_lg)
        .fill(tokens.base.card)
        .border(2.0, tokens.danger)
        .pin(Some(left), Some(top), None, None)
        // Modal semantics: initial focus lands on the autofocused safe Cancel
        // button, Tab/Shift+Tab stay inside this dialog, the background is
        // inert, and Escape requests dismissal (same as Cancel).
        .modal(false, |s: &mut AppState| {
            s.cancel_dialog();
        })
        .child(
            text(dialog.title.clone())
                .font(tokens.font_heading)
                .color(tokens.danger)
                .wrap(),
        )
        .child(
            text(dialog.detail.as_str().to_string())
                .font(tokens.font_body)
                .color(tokens.base.text)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .justify_end()
                .gap(tokens.gap_sm)
                .flex_wrap()
                .child(cancel)
                .child(confirm),
        );
    Some(modal)
}
