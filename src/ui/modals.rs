use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{ClipboardItem, Context, IntoElement, Window, div, prelude::*, px};

use crate::core::legacy_import::{ImportPlanRow, LegacySourceInspection};
use crate::core::models::Account;
use crate::net::updater::UpdateInfo;
use crate::platform::autostart::AutostartStatus;
use crate::services::accounts::{AccountKey, Accounts};
use crate::ui::main_window::MainWindow;
use crate::ui::scrollbar::vertical_scrollbar;
use crate::ui::text_input::TextInput;
use crate::ui::theme;
use crate::ui::tooltip::tooltip;
use crate::version::VERSION;

mod import_view;
use import_view::render_import_modal;

type ClickHandler = dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportTab {
    Legacy,
    ShareCode,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportTab {
    Encrypted,
    Riot2faJson,
}

#[derive(Clone)]
pub struct ExportModalState {
    pub tab: ExportTab,
    pub passphrase_input: gpui::Entity<TextInput>,
    pub confirm_input: gpui::Entity<TextInput>,
    pub include_sessions: bool,
    pub include_fcm: bool,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct ImportModalState {
    pub backup_passphrase_input: gpui::Entity<TextInput>,
    pub share_code_input: gpui::Entity<TextInput>,
    pub manual_name_input: gpui::Entity<TextInput>,
    pub manual_seed_input: gpui::Entity<TextInput>,
    pub tab: ImportTab,
    pub source_path: Option<PathBuf>,
    pub encrypted_backup_path: Option<PathBuf>,
    pub unlocking_backup: bool,
    pub backup_unlocked: bool,
    pub inspection: Option<LegacySourceInspection>,
    pub legacy_error: Option<String>,
    pub generation: u64,
    pub plan_rows: Vec<ImportPlanRow>,
    pub migrate_fcm: bool,
    pub status_error: Option<String>,
}

#[derive(Clone)]
pub struct QrConfirmState {
    pub account_name: String,
    pub key: AccountKey,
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

#[derive(Clone)]
pub enum ActiveModal {
    Import(Box<ImportModalState>),
    Export(Box<ExportModalState>),
    Rename {
        key: AccountKey,
        input: gpui::Entity<TextInput>,
        error: Option<String>,
    },
    Activity,
    Share {
        key: AccountKey,
        name: String,
        code: String,
        has_session: bool,
        include_session: bool,
        copied: bool,
    },
    ViewSeed {
        name: String,
        seed: String,
        copied: bool,
    },
    RemoveConfirm {
        key: AccountKey,
        name: String,
    },
    AccountPicker {
        suuid: String,
        cluster: String,
        /// `(account_key, display_label)`
        choices: Vec<(AccountKey, String)>,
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
        autostart_status: AutostartStatus,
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
        ActiveModal::Export(state) => render_export_modal(state, win, cx).into_any_element(),
        ActiveModal::Rename { input, error, .. } => {
            render_rename_modal(input, error.as_deref(), cx).into_any_element()
        }
        ActiveModal::Activity => render_activity_modal(win, cx).into_any_element(),
        ActiveModal::Share {
            name,
            code,
            has_session,
            include_session,
            copied,
            ..
        } => render_share_modal(name, code, *has_session, *include_session, *copied, cx)
            .into_any_element(),
        ActiveModal::ViewSeed { name, seed, copied } => {
            render_view_seed_modal(name, seed, *copied, cx).into_any_element()
        }
        ActiveModal::RemoveConfirm { key, name } => {
            render_remove_modal(*key, name, cx).into_any_element()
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
            autostart_status,
            checking_update,
            registering_all_push,
        } => render_settings_modal(
            autostart_status,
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
        .occlude()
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
                        .tooltip(tooltip("Close dialog"))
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

fn render_share_modal(
    name: &str,
    code: &str,
    has_session: bool,
    include_session: bool,
    copied: bool,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let code_copy = code.to_string();
    let warning = if include_session {
        "Anyone with this code gets your 2FA seed and saved sign-in session. Only share with people you trust."
    } else {
        "Contains your 2FA seed only (no login session). Keep it private."
    };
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
                    .child(warning),
            )
            .when(has_session, |el| {
                el.child(checkbox_row(
                    "share-include-session",
                    include_session,
                    "Include saved Riot session (Push & QR)",
                    "Uncheck to export only the 6-digit TOTP seed.",
                    Box::new(cx.listener(|this, _, _, cx| {
                        this.toggle_share_include_session(cx);
                    })),
                ))
            })
            .child(
                div()
                    .id("share-code-box")
                    .max_h(px(110.0))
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
                            if this.copy_secret_text(&code_copy, None, cx) {
                                this.mark_modal_copied(cx);
                            }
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
                            if this.copy_secret_text(&seed_copy, None, cx) {
                                this.mark_modal_copied(cx);
                            }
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

fn render_rename_modal(
    input: &gpui::Entity<TextInput>,
    error: Option<&str>,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    modal_shell("RENAME ACCOUNT", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Display name:"),
            )
            .child(input.clone())
            .when_some(error, |el, err| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme::danger())
                        .child(err.to_string()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(secondary_btn(
                        "rename-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "rename-save",
                        "Save",
                        cx.listener(|this, _, _, cx| this.submit_rename_account(cx)),
                    )),
            ),
    )
}

fn render_export_modal(
    state: &ExportModalState,
    win: &MainWindow,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let tab_btn = |id: &'static str, label: &'static str, tab: ExportTab, active: bool| {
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
                this.switch_export_tab(tab, window, cx);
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
            "exp-tab-enc",
            "Encrypted Backup",
            ExportTab::Encrypted,
            state.tab == ExportTab::Encrypted,
        ))
        .child(tab_btn(
            "exp-tab-json",
            "Riot2FA JSON",
            ExportTab::Riot2faJson,
            state.tab == ExportTab::Riot2faJson,
        ));

    let body = match state.tab {
        ExportTab::Encrypted => div()
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child("Save a portable, passphrase-encrypted .r2fabak file you can restore on another PC or after reinstalling Windows."),
            )
            .child(state.passphrase_input.clone())
            .child(state.confirm_input.clone())
            .child(checkbox_row(
                "exp-include-sessions",
                state.include_sessions,
                "Include Riot sessions (Push & QR)",
                "Off by default for cold backups. Check this when moving directly to a new PC.",
                Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_export_include_sessions(cx);
                })),
            ))
            .when_some(state.error.clone(), |el, err| {
                el.child(div().text_xs().text_color(theme::danger()).child(err))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .child(secondary_btn(
                        "exp-enc-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "exp-enc-save",
                        if state.busy {
                            "Encrypting…"
                        } else {
                            "Save backup…"
                        },
                        cx.listener(|this, _, window, cx| {
                            this.submit_encrypted_export(window, cx);
                        }),
                    )),
            )
            .into_any_element(),
        ExportTab::Riot2faJson => div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .p(px(9.0))
                    .rounded(px(7.0))
                    .bg(theme::warn_bg())
                    .border_1()
                    .border_color(theme::warn_border())
                    .text_xs()
                    .text_color(theme::warn())
                    .child("Saved unencrypted as accounts.json for switching to Riot2FA (Python). Anyone who can read it gets your seeds and sessions — delete it after moving."),
            )
            .when(win.has_saved_fcm_credentials(), |el| {
                el.child(checkbox_row(
                    "exp-include-fcm",
                    state.include_fcm,
                    "Also export push device (fcm_credentials.json)",
                    "Lets Riot2FA keep receiving push prompts. Close this app before launching Riot2FA.",
                    Box::new(cx.listener(|this, _, _, cx| {
                        this.toggle_export_include_fcm(cx);
                    })),
                ))
            })
            .when_some(state.error.clone(), |el, err| {
                el.child(div().text_xs().text_color(theme::danger()).child(err))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .child(secondary_btn(
                        "exp-json-cancel",
                        "Cancel",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .child(primary_btn(
                        "exp-json-save",
                        "Export folder…",
                        cx.listener(|this, _, window, cx| {
                            this.submit_riot2fa_json_export(window, cx);
                        }),
                    )),
            )
            .into_any_element(),
    };

    modal_shell("EXPORT VAULT", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .child(tab_bar)
            .child(body),
    )
}

fn render_activity_modal(win: &MainWindow, cx: &mut Context<MainWindow>) -> impl IntoElement {
    let entries = win.push_activity();
    let list = if entries.is_empty() {
        div()
            .py(px(36.0))
            .flex()
            .justify_center()
            .text_xs()
            .text_color(theme::muted())
            .child("No push requests handled in this session yet.")
            .into_any_element()
    } else {
        div()
            .flex()
            .w_full()
            .max_h(px(280.0))
            .child(
                div()
                    .id("activity-scroll")
                    .track_scroll(&win.activity_scroll_state.handle)
                    .on_scroll(|_, window, _| window.refresh())
                    .flex_1()
                    .min_w_0()
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(entries.iter().map(|entry| {
                        let (badge_col, badge_bg, badge_bd) = match entry.outcome {
                            "approved" => (
                                theme::success(),
                                theme::success_bg(),
                                theme::success_border(),
                            ),
                            "denied" => {
                                (theme::danger(), theme::danger_bg(), theme::danger_border())
                            }
                            _ => (theme::muted(), theme::win_bg(), theme::border()),
                        };
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .p(px(9.0))
                            .rounded(px(7.0))
                            .bg(theme::card_bg())
                            .border_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .truncate()
                                            .child(entry.account_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(theme::muted())
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                entry.time_text, entry.location
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(badge_bg)
                                    .border_1()
                                    .border_color(badge_bd)
                                    .text_size(px(10.0))
                                    .text_color(badge_col)
                                    .flex_none()
                                    .child(entry.outcome),
                            )
                    })),
            )
            .child(vertical_scrollbar(
                "activity-scrollbar",
                &win.activity_scroll_state,
            ))
            .into_any_element()
    };

    modal_shell("RECENT PUSH ACTIVITY", cx).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(secondary_btn(
                        "act-back",
                        "Back to Settings",
                        cx.listener(|this, _, _, cx| this.open_settings_modal(cx)),
                    ))
                    .child(primary_btn(
                        "act-close",
                        "Done",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )),
            ),
    )
}

fn render_remove_modal(
    key: AccountKey,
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
                div().text_xs().text_color(theme::muted()).child(
                    "This removes the secret from your encrypted vault and cannot be undone.",
                ),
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
                                this.confirm_remove_account(key, cx);
                            }))
                            .child("Remove"),
                    ),
            ),
    )
}

fn render_account_picker(
    suuid: &str,
    cluster: &str,
    choices: &[(AccountKey, String)],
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
                    .children(choices.iter().enumerate().map(|(idx, (key, label))| {
                        let key = *key;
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
                                this.begin_qr_session_fetch(key, s.clone(), c.clone(), window, cx);
                            }))
                            .child(label.clone())
                    })),
            )
            .child(div().flex().justify_end().child(secondary_btn(
                "qr-pick-cancel",
                "Cancel",
                cx.listener(|this, _, _, cx| this.close_modal(cx)),
            ))),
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
                                    .child(
                                        div()
                                            .text_color(theme::text())
                                            .child(state.location_text.clone()),
                                    )
                                    .when_some(maps_url, |el, url| {
                                        el.child(
                                            div()
                                                .id("qr-confirm-map")
                                                .tooltip(tooltip(
                                                    "Open the sign-in location in Google Maps",
                                                ))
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
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    details_copy.clone(),
                                ));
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
            .child(div().flex().justify_end().child(primary_btn(
                "notice-ok",
                "OK",
                cx.listener(|this, _, _, cx| this.close_modal(cx)),
            ))),
    )
}

fn checkbox_row(
    id: &'static str,
    checked: bool,
    title: &'static str,
    subtitle: &'static str,
    on_click: Box<ClickHandler>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(8.0))
        .p(px(9.0))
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
}

fn render_settings_modal(
    autostart_status: &AutostartStatus,
    checking_update: bool,
    registering_all_push: bool,
    win: &MainWindow,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let autostart = !matches!(autostart_status, AutostartStatus::Disabled);
    let autostart_stale = matches!(autostart_status, AutostartStatus::EnabledStale(_));
    let settings = win.settings();
    let vault_dir = win.vault_dir_display();
    let browser_label = settings
        .custom_browser_path
        .as_deref()
        .unwrap_or("Auto (Chrome / Edge / Brave)")
        .to_string();
    let has_custom_browser = settings.custom_browser_path.is_some();
    let activity_count = win.push_activity().len();

    modal_shell("SETTINGS", cx)
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .pl(px(14.0))
                .pr(px(4.0))
                .pt(px(12.0))
                .pb(px(8.0))
                .gap(px(4.0))
                .child(
                    div()
                        .id("settings-scroll")
                        .track_scroll(&win.settings_scroll_state.handle)
                        .on_scroll(|_, window, _| window.refresh())
                        .flex_1()
                        .min_w_0()
                        .max_h(px(345.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(checkbox_row(
                            "set-autostart",
                            autostart,
                            "Start with Windows (minimized to tray)",
                            "Launch at Windows sign-in so push approvals stay ready.",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.toggle_autostart(cx);
                            })),
                        ))
                        .when(autostart_stale, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .bg(theme::warn_bg())
                                    .border_1()
                                    .border_color(theme::warn_border())
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.0))
                                            .text_color(theme::warn())
                                            .child("Startup points to a moved executable."),
                                    )
                                    .child(
                                        secondary_btn(
                                            "set-fix-autostart",
                                            "Fix path",
                                            cx.listener(|this, _, _, cx| {
                                                this.fix_autostart_path(cx);
                                            }),
                                        )
                                        .tooltip(tooltip(
                                            "Update the Windows startup entry to this executable’s current location",
                                        )),
                                    ),
                            )
                        })
                        .child(checkbox_row(
                            "set-auto-clear-clip",
                            settings.auto_clear_clipboard,
                            "Auto-clear copied secrets after 30s",
                            "Excludes codes and seeds from Win+V history and clears them if unchanged.",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.toggle_auto_clear_clipboard(cx);
                            })),
                        ))
                        .child(checkbox_row(
                            "set-hide-capture",
                            settings.hide_from_capture,
                            "Hide window from screen capture",
                            "Streamer mode: hides window and push prompts from OBS/Discord (may pause NVIDIA ShadowPlay).",
                            Box::new(cx.listener(|this, _, window, cx| {
                                this.toggle_hide_from_capture(window, cx);
                            })),
                        ))
                        .child(checkbox_row(
                            "set-reverse-geo",
                            settings.reverse_geocode_enabled,
                            "Look up login city via OpenStreetMap",
                            "Sends push/QR coordinates to Nominatim. Turn off to show raw coordinates.",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.toggle_reverse_geocode(cx);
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
                                        .child("VAULT & BACKUP"),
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
                                        .child(
                                            secondary_btn(
                                                "set-export",
                                                "Export…",
                                                cx.listener(|this, _, window, cx| {
                                                    this.open_export_modal(window, cx);
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Save an encrypted .r2fabak backup or export Riot2FA JSON",
                                            )),
                                        )
                                        .child(
                                            secondary_btn(
                                                "set-open-vault",
                                                "Open folder",
                                                cx.listener(|this, _, _, _| {
                                                    this.open_vault_folder();
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Open the encrypted vault folder in File Explorer",
                                            )),
                                        ),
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
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme::muted())
                                        .child("SIGN-IN BROWSER"),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(theme::subtext())
                                        .truncate()
                                        .child(browser_label),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pt(px(2.0))
                                        .child(
                                            secondary_btn(
                                                "set-browser-pick",
                                                "Browse…",
                                                cx.listener(|this, _, window, cx| {
                                                    this.browse_custom_browser(window, cx);
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Pick a Chromium browser executable (Chrome, Edge, Brave, Vivaldi…)",
                                            )),
                                        )
                                        .when(has_custom_browser, |el| {
                                            el.child(
                                                secondary_btn(
                                                    "set-browser-reset",
                                                    "Reset",
                                                    cx.listener(|this, _, _, cx| {
                                                        this.clear_custom_browser(cx);
                                                    }),
                                                )
                                                .tooltip(tooltip(
                                                    "Switch back to automatic browser detection",
                                                )),
                                            )
                                        }),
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
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme::muted())
                                        .child("PUSH NOTIFICATIONS"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme::muted())
                                        .child("Re-registers this PC as the active push device for all SSO accounts."),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pt(px(2.0))
                                        .child(
                                            secondary_btn(
                                                "set-rereg-all",
                                                if registering_all_push {
                                                    "Working…"
                                                } else {
                                                    "Re-register all"
                                                },
                                                cx.listener(|this, _, window, cx| {
                                                    this.reregister_push_all_accounts(window, cx);
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Register this PC for push approvals on every account with a saved Riot session",
                                            )),
                                        )
                                        .child(
                                            secondary_btn(
                                                "set-activity",
                                                if activity_count > 0 {
                                                    "Recent activity…"
                                                } else {
                                                    "Activity"
                                                },
                                                cx.listener(|this, _, _, cx| {
                                                    this.open_activity_modal(cx);
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Review push login requests handled during this session",
                                            )),
                                        ),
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
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme::muted())
                                        .child("SOFTWARE UPDATES"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme::muted())
                                        .child(format!(
                                            "Installed: v{VERSION} · Checks GitHub Releases automatically on startup."
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pt(px(2.0))
                                        .child(
                                            secondary_btn(
                                                "set-check-upd",
                                                if checking_update {
                                                    "Checking…"
                                                } else {
                                                    "Check for updates"
                                                },
                                                cx.listener(|this, _, window, cx| {
                                                    this.manual_check_for_update(window, cx);
                                                }),
                                            )
                                            .tooltip(tooltip(
                                                "Check GitHub Releases for a newer version of RiotMobile-2FA-RS",
                                            )),
                                        ),
                                ),
                        ),
                )
                .child(vertical_scrollbar(
                    "settings-scrollbar",
                    &win.settings_scroll_state,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(theme::border())
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(format!("RiotMobile-2FA-RS v{VERSION}")),
                )
                .child(
                    primary_btn(
                        "set-done",
                        "Done",
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    )
                    .tooltip(tooltip("Close Settings")),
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
            .child(div().text_xs().text_color(theme::subtext()).child(format!(
                "Installed: v{VERSION} → Latest: v{}",
                state.info.version
            )))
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
                        .child(div().text_xs().text_color(theme::accent()).child(
                            if state.total_bytes > 0 {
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
                            },
                        ))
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
                        cx.listener(|this, _, _, cx| this.close_modal(cx)),
                    ))
                    .when(!state.downloading, |el| {
                        el.child(primary_btn(
                            "upd-now",
                            if state.info.asset_url.is_some() {
                                "Update now"
                            } else {
                                "View release"
                            },
                            cx.listener(|this, _, window, cx| {
                                this.begin_update_download(window, cx)
                            }),
                        ))
                    }),
            ),
    )
}

fn button(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .py(px(6.0))
        .rounded(px(7.0))
        .border_1()
        .text_xs()
        .cursor_pointer()
        .on_click(on_click)
        .child(label)
}

pub fn primary_btn(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    button(id, label, on_click)
        .px(px(14.0))
        .bg(theme::btn_primary_bg())
        .border_color(theme::btn_primary_border())
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::btn_primary_text())
        .hover(|s| s.bg(theme::btn_primary_hover()))
}

pub fn secondary_btn(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    button(id, label, on_click)
        .px(px(12.0))
        .bg(theme::btn_bg())
        .border_color(theme::border_strong())
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .hover(|s| s.bg(theme::btn_hover()))
}

pub fn build_qr_account_choices(accounts: &Accounts) -> Vec<(AccountKey, String)> {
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
            (accounts.key(orig_idx), label)
        })
        .collect()
}
