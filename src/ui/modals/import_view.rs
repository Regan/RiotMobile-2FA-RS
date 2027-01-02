use gpui::{Context, IntoElement, div, prelude::*, px};

use super::{ImportModalState, ImportTab, MainWindow, modal_shell, primary_btn, secondary_btn};
use crate::core::legacy_import::{ImportAction, ImportMatchKind};
use crate::ui::scrollbar::vertical_scrollbar;
use crate::ui::theme;
use crate::ui::tooltip::tooltip;

pub(super) fn render_import_modal(
    state: &ImportModalState,
    win: &MainWindow,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let tab_btn = |id: &'static str, label: &'static str, tab: ImportTab, active: bool| {
        div()
            .id(id)
            .flex_1()
            .py(px(5.0))
            .rounded(px(6.0))
            .text_xs()
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(if active {
                theme::btn_primary_text()
            } else {
                theme::muted()
            })
            .bg(if active {
                theme::btn_primary_bg()
            } else {
                theme::title_bg()
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.switch_import_tab(tab, window, cx);
            }))
            .child(label)
    };

    let tab_bar = div()
        .flex()
        .gap(px(4.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme::title_bg())
        .border_1()
        .border_color(theme::border())
        .child(tab_btn(
            "imp-tab-legacy",
            "From File",
            ImportTab::Legacy,
            state.tab == ImportTab::Legacy,
        ))
        .child(tab_btn(
            "imp-tab-share",
            "Share Code",
            ImportTab::ShareCode,
            state.tab == ImportTab::ShareCode,
        ))
        .child(tab_btn(
            "imp-tab-manual",
            "Manual Seed",
            ImportTab::Manual,
            state.tab == ImportTab::Manual,
        ));

    let body = match state.tab {
        ImportTab::Legacy => {
            let source_label = state
                .source_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "%APPDATA%\\Riot2FA (not found)".to_string());

            let has_fcm = state
                .inspection
                .as_ref()
                .and_then(|i| i.fcm_credentials.as_ref())
                .is_some();
            let legacy_running = state
                .inspection
                .as_ref()
                .is_some_and(|i| i.legacy_app_running);

            let (mut adds, mut merges, mut replaces, mut skips) = (0usize, 0usize, 0usize, 0usize);
            for r in &state.plan_rows {
                match r.action {
                    ImportAction::Add | ImportAction::KeepBoth => adds += 1,
                    ImportAction::Merge => merges += 1,
                    ImportAction::Replace => replaces += 1,
                    ImportAction::Skip => skips += 1,
                }
            }

            let awaiting_backup_unlock =
                state.encrypted_backup_path.is_some() && !state.backup_unlocked;

            let rows_list = if awaiting_backup_unlock {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::subtext())
                            .child("Enter the passphrase used when exporting this encrypted backup:"),
                    )
                    .child(state.backup_passphrase_input.clone())
                    .when_some(state.status_error.clone(), |el, err| {
                        el.child(div().text_xs().text_color(theme::danger()).child(err))
                    })
                    .child(div().flex().justify_end().child(primary_btn(
                        "imp-backup-unlock",
                        if state.unlocking_backup {
                            "Unlocking…"
                        } else {
                            "Unlock"
                        },
                        cx.listener(|this, _, window, cx| {
                            this.unlock_encrypted_backup(window, cx);
                        }),
                    )))
                    .into_any_element()
            } else if let Some(err) = &state.legacy_error {
                div()
                    .p(px(12.0))
                    .text_xs()
                    .text_color(theme::muted())
                    .child(err.clone())
                    .into_any_element()
            } else if state.plan_rows.is_empty() {
                div()
                    .p(px(12.0))
                    .text_xs()
                    .text_color(theme::muted())
                    .child("No accounts found in selected source.")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .w_full()
                    .max_h(px(172.0))
                    .child(
                        div()
                            .id("import-diff-scroll")
                            .track_scroll(&win.import_scroll_state.handle)
                            .on_scroll(|_, window, _| {
                                window.refresh();
                            })
                            .flex_1()
                            .min_w_0()
                            .max_h(px(172.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(state.plan_rows.iter().enumerate().map(|(i, row)| {
                        let (badge_txt, badge_bg, badge_bd, badge_col) = match &row.kind {
                            ImportMatchKind::New => (
                                "+ Add",
                                theme::success_bg(),
                                theme::success_border(),
                                theme::success(),
                            ),
                            ImportMatchKind::UpgradeMerge { .. } => (
                                "↑ Merge",
                                theme::btn_primary_bg(),
                                theme::btn_primary_border(),
                                theme::accent(),
                            ),
                            ImportMatchKind::ExactDuplicate { .. } | ImportMatchKind::Blocked(_) => (
                                "= Skip",
                                theme::win_bg(),
                                theme::border(),
                                theme::muted(),
                            ),
                            ImportMatchKind::PuuidConflict { .. } | ImportMatchKind::BatchConflict => (
                                "⚠ Conflict",
                                theme::warn_bg(),
                                theme::warn_border(),
                                theme::warn(),
                            ),
                        };

                        let can_cycle = ImportAction::available_for(&row.kind).len() > 1;
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(7.0))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .truncate()
                                                    .child(row.incoming.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(badge_bg)
                                                    .border_1()
                                                    .border_color(badge_bd)
                                                    .text_size(px(10.0))
                                                    .text_color(badge_col)
                                                    .flex_none()
                                                    .child(badge_txt),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme::muted())
                                            .truncate()
                                            .child(row.summary_detail()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("imp-row-act", i))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(theme::win_bg())
                                    .border_1()
                                    .border_color(if can_cycle {
                                        theme::border_strong()
                                    } else {
                                        theme::border()
                                    })
                                    .text_size(px(11.0))
                                    .text_color(if can_cycle {
                                        theme::text()
                                    } else {
                                        theme::muted()
                                    })
                                    .when(can_cycle, |el| {
                                        el.cursor_pointer()
                                            .tooltip(tooltip("Click to cycle through import actions"))
                                            .hover(|s| s.border_color(theme::accent()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cycle_import_row_action(i, cx);
                                            }))
                                    })
                                    .flex_none()
                                    .child(if can_cycle {
                                        format!("{} ▾", row.action.label())
                                    } else {
                                        row.action.label().to_string()
                                    }),
                            )
                    }))
                    )
                    .child(vertical_scrollbar(
                        "import-diff-scrollbar",
                        &win.import_scroll_state,
                    ))
                    .into_any_element()
            };

            div()
                .flex()
                .flex_col()
                .min_w_0()
                .w_full()
                .gap(px(8.0))
                // Source path + Browse buttons
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(theme::card_bg())
                        .border_1()
                        .border_color(theme::border())
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(theme::subtext())
                                .truncate()
                                .flex_1()
                                .min_w_0()
                                .child(source_label),
                        )
                        .child(
                            div()
                                .id("imp-browse-btn")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(theme::btn_bg())
                                .border_1()
                                .border_color(theme::border_strong())
                                .text_size(px(11.0))
                                .text_color(theme::text())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_hover()))
                                .flex_none()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_legacy_file(window, cx);
                                }))
                                .child("Browse…"),
                        ),
                )
                // Diff table
                .child(
                    div()
                        .rounded(px(8.0))
                        .bg(theme::card_bg())
                        .border_1()
                        .border_color(theme::border())
                        .overflow_hidden()
                        .child(rows_list),
                )
                // Optional FCM migration checkbox
                .when(has_fcm, |el| {
                    let checked = state.migrate_fcm;
                    el.child(
                        div()
                            .id("imp-fcm-toggle")
                            .flex()
                            .items_start()
                            .gap(px(8.0))
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .bg(theme::card_bg())
                            .border_1()
                            .border_color(if checked && legacy_running {
                                theme::warn_border()
                            } else {
                                theme::border()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_import_migrate_fcm(cx);
                            }))
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .mt(px(1.0))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(if checked {
                                        theme::accent()
                                    } else {
                                        theme::border_strong()
                                    })
                                    .bg(if checked {
                                        theme::btn_primary_bg()
                                    } else {
                                        theme::win_bg()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.0))
                                    .text_color(theme::accent())
                                    .flex_none()
                                    .child(if checked { "✓" } else { "" }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text())
                                            .child("Migrate push device (fcm_credentials.json)"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(10.0))
                                            .text_color(if checked && legacy_running {
                                                theme::warn()
                                            } else {
                                                theme::muted()
                                            })
                                            .child(if checked && legacy_running {
                                                "Warning: Python Riot2FA is running — close it first to avoid push socket conflict."
                                            } else if checked {
                                                "Adopts your Python Riot2FA push device so existing accounts keep getting push prompts."
                                            } else if win.has_existing_fcm_creds() {
                                                "Off by default to protect your current push device. New accounts register automatically."
                                            } else {
                                                "Keeps a fresh push device for this app. Imported accounts register automatically."
                                            }),
                                    ),
                            ),
                    )
                })
                // Footer (stacked so counts & buttons never crowd inside the 420px window)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .pt(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .text_size(px(11.0))
                                .text_color(theme::muted())
                                .child(format!(
                                    "{adds} add · {merges} merge · {replaces} replace · {skips} skip"
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(6.0))
                                .child(secondary_btn("imp-cancel", "Cancel", cx.listener(|this, _, _, cx| this.close_modal(cx))))
                                .when(!awaiting_backup_unlock && !state.plan_rows.is_empty(), |el| {
                                    el.child(primary_btn(
                                        "imp-apply",
                                        "Apply & Encrypt",
                                        cx.listener(|this, _, window, cx| {
                                            this.apply_legacy_import(window, cx);
                                        }),
                                    ))
                                }),
                        ),
                )
                .into_any_element()
        }
        ImportTab::ShareCode => div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Paste a RIOT2FA1-... share code exported from either RiotMobile-2FA-RS or Riot2FA (Python):"),
            )
            .child(state.share_code_input.clone())
            .when_some(state.status_error.clone(), |el, err| {
                el.child(div().text_xs().text_color(theme::danger()).child(err))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(secondary_btn(
                        "imp-share-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "imp-share-go",
                        "Import Share Code",
                        cx.listener(|this, _, window, cx| this.submit_share_code_import(window, cx)),
                    )),
            )
            .into_any_element(),
        ImportTab::Manual => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Account name (e.g. Riot Name#TAG):"),
            )
            .child(state.manual_name_input.clone())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Base32 TOTP seed or otpauth:// URL:"),
            )
            .child(state.manual_seed_input.clone())
            .when_some(state.status_error.clone(), |el, err| {
                el.child(div().text_xs().text_color(theme::danger()).child(err))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(secondary_btn(
                        "imp-man-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "imp-man-go",
                        "Save Account",
                        cx.listener(|this, _, _, cx| this.submit_manual_seed_import(cx)),
                    )),
            )
            .into_any_element(),
    };

    modal_shell("IMPORT ACCOUNTS", cx).child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(px(10.0))
            .p(px(12.0))
            .child(tab_bar)
            .child(body),
    )
}
