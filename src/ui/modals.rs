use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{ClipboardItem, Context, IntoElement, Window, div, prelude::*, px};

use crate::core::legacy_import::{
    ImportAction, ImportMatchKind, ImportPlanRow, LegacySourceInspection,
};
use crate::core::models::Account;
use crate::net::updater::UpdateInfo;
use crate::ui::main_window::MainWindow;
use crate::ui::scrollbar::vertical_scrollbar;
use crate::ui::theme;
use crate::version::VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportTab {
    Legacy,
    ShareCode,
    Manual,
}

#[derive(Debug, Clone)]
pub struct ImportModalState {
    pub tab: ImportTab,
    pub source_path: Option<PathBuf>,
    pub inspection: Option<LegacySourceInspection>,
    pub legacy_error: Option<String>,
    pub plan_rows: Vec<ImportPlanRow>,
    pub migrate_fcm: bool,
    pub status_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QrConfirmState {
    pub account_name: String,
    pub access_token: String,
    pub suuid: String,
    pub cluster: String,
    pub location_text: String,
    pub maps_url: Option<String>,
    pub time_text: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct UpdateModalState {
    pub info: UpdateInfo,
    pub downloading: bool,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub cancel_flag: Arc<AtomicBool>,
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    Import(ImportModalState),
    Share {
        name: String,
        code: String,
        copied: bool,
    },
    ViewSeed {
        name: String,
        seed: String,
        copied: bool,
    },
    RemoveConfirm {
        index: usize,
        name: String,
    },
    AccountPicker {
        suuid: String,
        cluster: String,
        /// `(account_index, display_label)`
        choices: Vec<(usize, String)>,
    },
    QrConfirm(QrConfirmState),
    Error {
        title: String,
        message: String,
        details: String,
        expanded: bool,
        copied: bool,
    },
    Notice {
        title: String,
        message: String,
        is_warning: bool,
    },
    Settings {
        autostart: bool,
        auto_remember: bool,
        checking_update: bool,
        registering_all_push: bool,
    },
    Update(UpdateModalState),
}

pub fn render_modal_overlay(
    modal: &ActiveModal,
    win: &MainWindow,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let content = match modal {
        ActiveModal::Import(state) => render_import_modal(state, win, cx).into_any_element(),
        ActiveModal::Share { name, code, copied } => {
            render_share_modal(name, code, *copied, cx).into_any_element()
        }
        ActiveModal::ViewSeed { name, seed, copied } => {
            render_view_seed_modal(name, seed, *copied, cx).into_any_element()
        }
        ActiveModal::RemoveConfirm { index, name } => {
            render_remove_modal(*index, name, cx).into_any_element()
        }
        ActiveModal::AccountPicker {
            suuid,
            cluster,
            choices,
        } => render_account_picker(suuid, cluster, choices, cx).into_any_element(),
        ActiveModal::QrConfirm(state) => render_qr_confirm(state, cx).into_any_element(),
        ActiveModal::Error {
            title,
            message,
            details,
            expanded,
            copied,
        } => render_error_modal(title, message, details, *expanded, *copied, cx).into_any_element(),
        ActiveModal::Notice {
            title,
            message,
            is_warning,
        } => render_notice_modal(title, message, *is_warning, cx).into_any_element(),
        ActiveModal::Settings {
            autostart,
            auto_remember,
            checking_update,
            registering_all_push,
        } => render_settings_modal(
            *autostart,
            *auto_remember,
            *checking_update,
            *registering_all_push,
            win,
            cx,
        )
        .into_any_element(),
        ActiveModal::Update(state) => render_update_modal(state, cx).into_any_element(),
    };

    div()
        .id("modal-backdrop")
        .absolute()
        .inset_0()
        .bg(theme::backdrop())
        .flex()
        .items_center()
        .justify_center()
        .p(px(14.0))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(content)
}

fn modal_shell(title: impl Into<String>, cx: &mut Context<MainWindow>) -> gpui::Div {
    div()
        .w_full()
        .max_h(px(460.0))
        .flex()
        .flex_col()
        .bg(theme::win_bg())
        .border_1()
        .border_color(theme::border_strong())
        .rounded(px(10.0))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(34.0))
                .px(px(12.0))
                .bg(theme::title_bg())
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::subtext())
                        .child(title.into()),
                )
                .child(
                    div()
                        .id("modal-x-close")
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .text_color(theme::muted())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::card_hover()).text_color(theme::text()))
                        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)))
                        .child("✕"),
                ),
        )
}

fn render_import_modal(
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
            "From Riot2FA",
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

            let rows_list = if let Some(err) = &state.legacy_error {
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
                            ImportMatchKind::ExactDuplicate { .. } => (
                                "= Skip",
                                theme::win_bg(),
                                theme::border(),
                                theme::muted(),
                            ),
                            ImportMatchKind::PuuidConflict { .. } => (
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
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_legacy_file(cx);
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
                                .child(primary_btn(
                                    "imp-apply",
                                    "Apply & Encrypt",
                                    cx.listener(|this, _, window, cx| {
                                        this.apply_legacy_import(window, cx);
                                    }),
                                )),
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
            .child(win.share_code_input.clone())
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
                    .child("Account name (e.g. GameName#TAG):"),
            )
            .child(win.manual_name_input.clone())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Base32 TOTP seed or otpauth:// URL:"),
            )
            .child(win.manual_seed_input.clone())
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

fn render_share_modal(
    name: &str,
    code: &str,
    copied: bool,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let code_copy = code.to_string();
    modal_shell(format!("SHARE \"{name}\""), cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(theme::warn_bg())
                    .border_1()
                    .border_color(theme::warn_border())
                    .text_xs()
                    .text_color(theme::warn())
                    .child("Anyone with this code gets full access to your 2FA seed and sign-in session. Only share with people you trust."),
            )
            .child(
                div()
                    .id("share-code-box")
                    .max_h(px(130.0))
                    .overflow_y_scroll()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(theme::title_bg())
                    .border_1()
                    .border_color(theme::border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.0))
                    .text_color(theme::text())
                    .child(code.to_string()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(secondary_btn(
                        "share-copy-btn",
                        if copied { "Copied ✓" } else { "Copy code" },
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code_copy.clone()));
                            this.mark_modal_copied(cx);
                        }),
                    ))
                    .child(primary_btn(
                        "share-done-btn",
                        "Done",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_view_seed_modal(
    name: &str,
    seed: &str,
    copied: bool,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let seed_copy = seed.to_string();
    modal_shell("ACCOUNT SEED", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(name.to_string()),
            )
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(theme::title_bg())
                    .border_1()
                    .border_color(theme::border())
                    .font_family(theme::MONO_FONT)
                    .text_xs()
                    .text_color(theme::accent())
                    .child(seed.to_string()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(secondary_btn(
                        "seed-copy-btn",
                        if copied { "Copied ✓" } else { "Copy seed" },
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(seed_copy.clone()));
                            this.mark_modal_copied(cx);
                        }),
                    ))
                    .child(primary_btn(
                        "seed-close-btn",
                        "Close",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_remove_modal(
    index: usize,
    name: &str,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    modal_shell("REMOVE ACCOUNT", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(14.0))
            .child(
                div()
                    .text_sm()
                    .text_color(theme::text())
                    .child(format!("Remove 2FA for \"{name}\"?")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child("This removes the secret from your encrypted vault and cannot be undone."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(secondary_btn(
                        "rem-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(
                        div()
                            .id("rem-confirm")
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(theme::danger_bg())
                            .border_1()
                            .border_color(theme::danger())
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::danger())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::danger()).text_color(theme::win_bg()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_remove_account(index, cx);
                            }))
                            .child("Remove"),
                    ),
            ),
    )
}

fn render_account_picker(
    suuid: &str,
    cluster: &str,
    choices: &[(usize, String)],
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let suuid_owned = suuid.to_string();
    let cluster_owned = cluster.to_string();
    modal_shell("SIGN IN WITH QR", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Choose which account to sign into the Riot Client:"),
            )
            .child(
                div()
                    .id("qr-picker-scroll")
                    .max_h(px(220.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(choices.iter().map(|(idx, label)| {
                        let idx = *idx;
                        let s = suuid_owned.clone();
                        let c = cluster_owned.clone();
                        div()
                            .id(("qr-pick", idx))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(8.0))
                            .bg(theme::card_bg())
                            .border_1()
                            .border_color(theme::border())
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .cursor_pointer()
                            .hover(|st| st.bg(theme::card_hover()).border_color(theme::accent()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.begin_qr_session_fetch(idx, s.clone(), c.clone(), window, cx);
                            }))
                            .child(label.clone())
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(secondary_btn(
                        "qr-pick-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_qr_confirm(state: &QrConfirmState, cx: &mut Context<MainWindow>) -> impl IntoElement {
    let maps_url = state.maps_url.clone();
    modal_shell("APPROVE QR SIGN-IN", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::accent())
                            .child("SIGN IN AS"),
                    )
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(state.account_name.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(theme::card_bg())
                    .border_1()
                    .border_color(theme::border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(div().text_color(theme::muted()).child("Location"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(div().text_color(theme::text()).child(state.location_text.clone()))
                                    .when_some(maps_url, |el, url| {
                                        el.child(
                                            div()
                                                .id("qr-confirm-map")
                                                .text_color(theme::accent())
                                                .underline()
                                                .cursor_pointer()
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(&url);
                                                })
                                                .child("(map)"),
                                        )
                                    }),
                            ),
                    )
                    .when_some(state.time_text.clone(), |el, t| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_color(theme::muted()).child("Time"))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_color(theme::subtext())
                                        .child(t),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(secondary_btn(
                        "qr-confirm-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "qr-confirm-allow",
                        if state.busy { "Approving…" } else { "Allow" },
                        cx.listener(|this, _, window, cx| this.approve_qr_confirm(window, cx)),
                    )),
            ),
    )
}

fn render_error_modal(
    title: &str,
    message: &str,
    details: &str,
    expanded: bool,
    copied: bool,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let has_details = !details.trim().is_empty();
    let details_copy = details.to_string();
    modal_shell(title.to_uppercase(), cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text())
                    .child(message.to_string()),
            )
            .when(has_details, |el| {
                el.child(
                    div()
                        .id("err-toggle-details")
                        .text_xs()
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_error_details(cx)))
                        .child(if expanded {
                            "Hide details ▴"
                        } else {
                            "Show details ▾"
                        }),
                )
            })
            .when(has_details && expanded, |el| {
                el.child(
                    div()
                        .id("err-details-scroll")
                        .max_h(px(190.0))
                        .overflow_y_scroll()
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(theme::title_bg())
                        .border_1()
                        .border_color(theme::border())
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.0))
                        .text_color(theme::subtext())
                        .child(details.to_string()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(2.0))
                    .child(if has_details {
                        secondary_btn(
                            "err-copy",
                            if copied { "Copied ✓" } else { "Copy details" },
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(details_copy.clone()));
                                this.mark_modal_copied(cx);
                            }),
                        )
                        .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(primary_btn(
                        "err-close",
                        "Close",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_notice_modal(
    title: &str,
    message: &str,
    is_warning: bool,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    modal_shell(title.to_uppercase(), cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(14.0))
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(if is_warning {
                        theme::warn_bg()
                    } else {
                        theme::card_bg()
                    })
                    .border_1()
                    .border_color(if is_warning {
                        theme::warn_border()
                    } else {
                        theme::border()
                    })
                    .text_xs()
                    .text_color(if is_warning {
                        theme::warn()
                    } else {
                        theme::text()
                    })
                    .child(message.to_string()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(primary_btn(
                        "notice-ok",
                        "OK",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_settings_modal(
    autostart: bool,
    auto_remember: bool,
    checking_update: bool,
    registering_all_push: bool,
    win: &MainWindow,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let checkbox_row = |id: &'static str,
                        checked: bool,
                        title: &'static str,
                        subtitle: &'static str,
                        on_click: Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>| {
        div()
            .id(id)
            .flex()
            .items_start()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(theme::card_bg())
            .border_1()
            .border_color(theme::border())
            .cursor_pointer()
            .hover(|s| s.border_color(theme::border_strong()))
            .on_click(move |ev, window, cx| on_click(ev, window, cx))
            .child(
                div()
                    .w(px(15.0))
                    .h(px(15.0))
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
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(10.0))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
    };

    let vault_dir = win.vault_dir_display();

    modal_shell("SETTINGS", cx).child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(px(10.0))
            .p(px(14.0))
            .child(checkbox_row(
                "set-autostart",
                autostart,
                "Start with Windows (minimized to tray)",
                "Automatically launch RiotMobile-2FA-RS at Windows sign-in so push approvals are always ready.",
                Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_autostart(cx);
                })),
            ))
            .child(checkbox_row(
                "set-rememberme",
                auto_remember,
                "Auto-tick \"Stay signed in\" on Riot login",
                "Keeps your QR sign-in session long-lived when adding accounts via browser.",
                Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_auto_rememberme(cx);
                })),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(theme::card_bg())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme::muted())
                            .child("ENCRYPTED VAULT FOLDER"),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.0))
                            .text_color(theme::subtext())
                            .truncate()
                            .child(vault_dir),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .pt(px(2.0))
                            .child(secondary_btn(
                                "set-open-vault",
                                "Open folder",
                                cx.listener(|this, _, _, _| {
                                    this.open_vault_folder();
                                }),
                            ))
                            .child(secondary_btn(
                                "set-check-upd",
                                if checking_update {
                                    "Checking…"
                                } else {
                                    "Check updates"
                                },
                                cx.listener(|this, _, window, cx| {
                                    this.manual_check_for_update(window, cx);
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(theme::card_bg())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Push notifications repair"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child("Re-registers this PC as the active push device for all SSO accounts."),
                            ),
                    )
                    .child(secondary_btn(
                        "set-rereg-all",
                        if registering_all_push {
                            "Working…"
                        } else {
                            "Re-register all"
                        },
                        cx.listener(|this, _, window, cx| {
                            this.reregister_push_all_accounts(window, cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(2.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(format!("RiotMobile-2FA-RS v{VERSION}")),
                    )
                    .child(primary_btn(
                        "set-done",
                        "Done",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_update_modal(state: &UpdateModalState, cx: &mut Context<MainWindow>) -> impl IntoElement {
    let pct = if state.total_bytes > 0 {
        ((state.done_bytes as f32 / state.total_bytes as f32) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let notes = if state.info.notes.is_empty() {
        "No release notes provided.".to_string()
    } else {
        state.info.notes.clone()
    };

    modal_shell(format!("UPDATE AVAILABLE · v{}", state.info.version), cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child(format!("Installed: v{VERSION} → Latest: v{}", state.info.version)),
            )
            .child(
                div()
                    .id("upd-notes-scroll")
                    .max_h(px(180.0))
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(theme::title_bg())
                    .border_1()
                    .border_color(theme::border())
                    .text_xs()
                    .text_color(theme::text())
                    .child(notes),
            )
            .when(state.downloading, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::accent())
                                .child(if state.total_bytes > 0 {
                                    format!(
                                        "Downloading… {:.1} / {:.1} MB ({:.0}%)",
                                        state.done_bytes as f64 / 1_048_576.0,
                                        state.total_bytes as f64 / 1_048_576.0,
                                        pct
                                    )
                                } else {
                                    format!(
                                        "Downloading… {:.1} MB",
                                        state.done_bytes as f64 / 1_048_576.0
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(5.0))
                                .rounded_full()
                                .bg(theme::bar_track())
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(pct / 100.0))
                                        .bg(theme::accent()),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(secondary_btn(
                        "upd-later",
                        if state.downloading { "Cancel" } else { "Later" },
                        cx.listener(|this, _, _, cx| this.cancel_or_close_update(cx)),
                    ))
                    .when(!state.downloading, |el| {
                        el.child(primary_btn(
                            "upd-now",
                            "Update now",
                            cx.listener(|this, _, window, cx| this.begin_update_download(window, cx)),
                        ))
                    }),
            ),
    )
}

pub fn primary_btn(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(14.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(theme::btn_primary_bg())
        .border_1()
        .border_color(theme::btn_primary_border())
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::btn_primary_text())
        .cursor_pointer()
        .hover(|s| s.bg(theme::btn_primary_hover()))
        .on_click(on_click)
        .child(label)
}

pub fn secondary_btn(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .bg(theme::btn_bg())
        .border_1()
        .border_color(theme::border_strong())
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .cursor_pointer()
        .hover(|s| s.bg(theme::btn_hover()))
        .on_click(on_click)
        .child(label)
}

pub fn build_qr_account_choices(accounts: &[Account]) -> Vec<(usize, String)> {
    let usable: Vec<(usize, &Account)> = accounts
        .iter()
        .enumerate()
        .filter(|(_, a)| a.has_qr_capability())
        .collect();
    let names: Vec<&str> = usable.iter().map(|(_, a)| a.name.as_str()).collect();

    usable
        .into_iter()
        .enumerate()
        .map(|(pos, (orig_idx, acc))| {
            let dup_count = names.iter().filter(|&&n| n == acc.name.as_str()).count();
            let label = if dup_count > 1 {
                let tail = acc
                    .puuid
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    .map(|p| p.chars().take(6).collect::<String>())
                    .unwrap_or_else(|| format!("{}", pos + 1));
                format!("{}  ·  {tail}", acc.name)
            } else {
                acc.name.clone()
            };
            (orig_idx, label)
        })
        .collect()
}
