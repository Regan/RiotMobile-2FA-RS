use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::core::auth_totp::{get_code, remaining_in_period};
use crate::core::errors::describe_error;
use crate::core::legacy_import::{default_legacy_dir, inspect_legacy_source};
use crate::core::models::{Account, AppSettings};
use crate::core::storage::{AccountVault, AppStorage};
use crate::net::fcm::{FcmEvent, FcmServiceHandle, FcmStatus};
use crate::net::riot_api::RiotApiClient;
use crate::net::updater::check_for_update;
use crate::platform::autostart::{
    AutostartStatus, autostart_status, is_autostart_enabled, set_autostart_enabled,
};
use crate::platform::notifications::show_toast_notification;
use crate::platform::window_ext::{TrayWindow, hwnd_from_gpui_window, set_exclude_from_capture};
use crate::services::accounts::{AccountId, AccountKey, Accounts};
use crate::ui::mfa_prompt_window::{MfaPromptWindow, PUSH_TTL_SECS, PromptFinishedEvent};
use crate::ui::modals::{ActiveModal, ImportTab, UpdateModalState};
use crate::ui::scrollbar::ScrollbarState;
use crate::ui::text_input::TextInput;
use gpui::{Context, Entity, FocusHandle, Focusable, KeyDownEvent, Window, prelude::*};

#[cfg(test)]
mod dialog_tests;
mod export;
mod import;
mod login;
mod push;
mod qr;
#[cfg(test)]
mod reorder_test;
mod updates;
mod view;
mod window_state;

const MAX_PUSH_ACTIVITY: usize = 25;

#[derive(Debug, Clone)]
pub struct PushActivityEntry {
    pub account_name: String,
    pub outcome: &'static str,
    pub location: String,
    pub time_text: String,
}

/// Global handle to the native Windows system tray so settings toggles refresh the tray menu live.
pub struct GlobalTray(pub Option<gpui_tray::Tray>);
impl gpui::Global for GlobalTray {}

#[derive(Debug, Clone)]
pub enum AppCommand {
    ShowMainWindow,
    StartQrScan,
    OpenImportLegacy,
    OpenSettings,
    ToggleAutostart,
    OpenDebugLog,
    QuitApp,
}

/// Constructed at the application entry point, where the live adapters are selected.
pub struct WindowDependencies {
    pub storage: AppStorage,
    pub accounts: AccountVault,
    pub api: RiotApiClient,
    pub runtime: tokio::runtime::Handle,
    pub fcm: FcmServiceHandle,
    pub fcm_rx: async_channel::Receiver<FcmEvent>,
    pub cmd_rx: async_channel::Receiver<AppCommand>,
    pub window_visible: Arc<AtomicBool>,
}

pub struct MainWindow {
    storage: AppStorage,
    settings: AppSettings,
    api: RiotApiClient,
    runtime: tokio::runtime::Handle,
    fcm: FcmServiceHandle,

    accounts: Accounts,
    cached_step: u64,
    cached_codes: Vec<String>,
    remaining_frac: f32,
    remaining_secs: u64,

    // Tray Companion interaction state
    focus_handle: FocusHandle,
    filter_input: Entity<TextInput>,
    scroll_state: ScrollbarState,
    pub import_scroll_state: ScrollbarState,
    pub settings_scroll_state: ScrollbarState,
    pub activity_scroll_state: ScrollbarState,
    filter_query: String,
    hovered_account: Option<AccountId>,
    dragging_account: Option<AccountKey>,
    pinned_accounts: HashSet<AccountId>,
    menu_account: Option<AccountId>,

    // Runtime & status
    fcm_status: FcmStatus,
    main_hwnd: Option<windows::Win32::Foundation::HWND>,
    tray_window: TrayWindow,
    window_visible: Arc<AtomicBool>,
    login: login::LoginState,
    qr_busy: bool,
    file_dialog_busy: bool,
    push_repair_all_busy: bool,
    active_prompt_suuids: HashSet<String>,
    prompt_done_tx: async_channel::Sender<PromptFinishedEvent>,
    legacy_banner_count: Option<usize>,
    clock_skew_dismissed: bool,
    push_activity: Vec<PushActivityEntry>,

    // Toast & Modals
    toast_text: Option<String>,
    toast_deadline: Option<Instant>,
    modal: Option<ActiveModal>,
}

impl MainWindow {
    pub fn new(deps: WindowDependencies, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let WindowDependencies {
            storage,
            accounts,
            api,
            runtime,
            fcm,
            fcm_rx,
            cmd_rx,
            window_visible,
        } = deps;
        let (settings, modal) = match storage.load_settings() {
            Ok(settings) => (settings, None),
            Err(_) => (
                AppSettings::default(),
                Some(ActiveModal::Notice {
                    title: "Settings unavailable".into(),
                    message:
                        "Using defaults for this session. The existing settings file is unchanged."
                            .into(),
                    is_warning: true,
                }),
            ),
        };

        let (step, frac, secs) = remaining_in_period();
        let cached_codes = compute_codes(&accounts);

        // First-run Python auto-detection banner (read-only)
        let legacy_banner_count = if accounts.is_empty() && !settings.legacy_import_dismissed {
            default_legacy_dir()
                .and_then(|d| inspect_legacy_source(&d).ok())
                .map(|i| i.accounts.len())
                .filter(|&n| n > 0)
        } else {
            None
        };

        let main_hwnd = hwnd_from_gpui_window(window);
        if settings.hide_from_capture
            && let Some(hwnd) = main_hwnd
        {
            set_exclude_from_capture(hwnd, true);
        }

        let focus_handle = cx.focus_handle();
        let weak_self = cx.entity().downgrade();
        TrayWindow::observe(window, cx, Self::dismiss_on_focus_loss);
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.scroll_state.cancel_drag();
                view.import_scroll_state.cancel_drag();
                view.settings_scroll_state.cancel_drag();
                view.activity_scroll_state.cancel_drag();
                cx.notify();
            }
        })
        .detach();
        let close_target = weak_self.clone();
        window.on_window_should_close(cx, move |window, cx| {
            close_target
                .update(cx, |view, cx| view.hide_to_tray(window, cx))
                .is_err()
        });
        let filter_input = cx.new(|cx| {
            let weak_change = weak_self.clone();
            let weak_submit = weak_self.clone();
            TextInput::search("Search accounts…", cx)
                .with_on_change(move |val, _win, cx| {
                    let q = val.to_string();
                    let _ = weak_change.update(cx, |this, cx| {
                        this.filter_query = q;
                        this.menu_account = None;
                        this.scroll_state.handle.set_offset(Default::default());
                        cx.notify();
                    });
                })
                .with_on_submit(move |_, _win, cx| {
                    let _ = weak_submit.update(cx, |this, cx| {
                        if this.modal.is_none() {
                            this.copy_first_visible_code(cx);
                        }
                    });
                })
        });
        let (prompt_done_tx, prompt_done_rx) = async_channel::unbounded();

        // 1. Live 100ms TOTP ring & toast tick loop (auto-pauses when hidden in tray!)
        let vis_for_tick = window_visible.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let is_vis = vis_for_tick.load(Ordering::Relaxed);
                let delay = if is_vis {
                    Duration::from_millis(100)
                } else {
                    Duration::from_millis(500)
                };
                cx.background_executor().timer(delay).await;
                if !vis_for_tick.load(Ordering::Relaxed) {
                    continue;
                }
                let ok = this.update(cx, |view, cx| {
                    view.on_tick(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 2. FCM Push event listener
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(evt) = fcm_rx.recv().await {
                let res = this.update_in(cx, |view, window, cx| {
                    view.handle_fcm_event(evt, window, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 3. Push prompt completion listener
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(evt) = prompt_done_rx.recv().await {
                let res = this.update(cx, |view, cx| {
                    view.handle_prompt_finished(evt, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 4. Tray & Single-Instance IPC command loop
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(cmd) = cmd_rx.recv().await {
                let res = this.update_in(cx, |view, window, cx| {
                    view.handle_app_command(cmd, window, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 5. Non-blocking startup GitHub Releases update check
        let rt_upd = runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(info))) = rt_upd.spawn(check_for_update()).await {
                let _ = this.update(cx, |view, cx| {
                    if view.modal.is_none() {
                        view.modal = Some(ActiveModal::Update(UpdateModalState::new(info)));
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        let mut view = Self {
            storage,
            settings,
            api,
            runtime,
            fcm,
            accounts: Accounts::new(accounts),
            cached_step: step,
            cached_codes,
            remaining_frac: frac,
            remaining_secs: secs,
            focus_handle,
            filter_input,
            scroll_state: ScrollbarState::new(),
            import_scroll_state: ScrollbarState::new(),
            settings_scroll_state: ScrollbarState::new(),
            activity_scroll_state: ScrollbarState::new(),
            filter_query: String::new(),
            hovered_account: None,
            dragging_account: None,
            pinned_accounts: HashSet::new(),
            menu_account: None,
            fcm_status: FcmStatus::Connecting,
            main_hwnd,
            tray_window: TrayWindow::new(!window_visible.load(Ordering::Relaxed)),
            window_visible,
            login: login::LoginState::Idle,
            qr_busy: false,
            file_dialog_busy: false,
            push_repair_all_busy: false,
            active_prompt_suuids: HashSet::new(),
            prompt_done_tx,
            legacy_banner_count,
            clock_skew_dismissed: false,
            push_activity: Vec::new(),
            toast_text: None,
            toast_deadline: None,
            modal,
        };
        view.recover_login(cx);
        view
    }

    pub fn has_existing_fcm_creds(&self) -> bool {
        self.storage.has_fcm_credentials() && !self.accounts.is_empty()
    }

    pub fn has_saved_fcm_credentials(&self) -> bool {
        self.storage.has_fcm_credentials()
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn push_activity(&self) -> &[PushActivityEntry] {
        &self.push_activity
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        match ks.key.as_str() {
            "f" | "F" if ctrl && self.modal.is_none() => {
                let fh = self.filter_input.focus_handle(cx);
                window.focus(&fh, cx);
                cx.stop_propagation();
            }
            "escape" => {
                if self.modal.is_some() {
                    self.close_modal(cx);
                } else if self.menu_account.is_some() {
                    self.menu_account = None;
                    cx.notify();
                } else if !self.filter_query.is_empty() {
                    self.filter_query.clear();
                    self.filter_input.update(cx, |input, cx| input.clear(cx));
                    self.scroll_state.handle.set_offset(Default::default());
                    cx.notify();
                } else {
                    self.hide_to_tray(window, cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn copy_first_visible_code(&mut self, cx: &mut Context<Self>) {
        let q_lower = self.filter_query.trim().to_lowercase();
        let first = self
            .accounts
            .iter()
            .enumerate()
            .find(|(_, a)| q_lower.is_empty() || a.name.to_lowercase().contains(&q_lower))
            .map(|(idx, a)| (self.accounts.key(idx), a.name.clone()));
        if let Some((key, name)) = first
            && let Some(account) = self.accounts.lookup(key)
            && let Ok(code) = get_code(&account.seed)
        {
            self.copy_secret_text(&code, Some(&format!("Copied code for {name}")), cx);
        }
    }

    fn on_tick(&mut self, cx: &mut Context<Self>) {
        let (step, frac, secs) = remaining_in_period();
        self.remaining_frac = frac;
        self.remaining_secs = secs;
        if step != self.cached_step {
            self.cached_step = step;
            self.cached_codes = compute_codes(&self.accounts);
        }
        if self
            .toast_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.toast_text = None;
            self.toast_deadline = None;
        }
        cx.notify();
    }

    pub fn show_toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_text = Some(text.into());
        self.toast_deadline = Some(Instant::now() + Duration::from_millis(2000));
        cx.notify();
    }

    fn handle_app_command(&mut self, cmd: AppCommand, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            AppCommand::ShowMainWindow => self.restore_from_tray(window, cx),
            AppCommand::StartQrScan => {
                self.restore_from_tray(window, cx);
                self.start_qr_scan(None, window, cx);
            }
            AppCommand::OpenImportLegacy => {
                self.restore_from_tray(window, cx);
                self.open_import_modal(ImportTab::Legacy, window, cx);
            }
            AppCommand::OpenSettings => {
                self.restore_from_tray(window, cx);
                self.open_settings_modal(cx);
            }
            AppCommand::ToggleAutostart => {
                self.toggle_autostart(cx);
            }
            AppCommand::OpenDebugLog => {
                if let Some(path) = crate::core::debug_log::log_file_path() {
                    let _ = open::that(path);
                }
            }
            AppCommand::QuitApp => {
                if self.login.prevents_exit() {
                    self.restore_from_tray(window, cx);
                    self.warn(
                        "Account not yet saved",
                        "Wait for enrollment to finish or use Retry save before quitting.",
                        cx,
                    );
                    return;
                }
                self.login.cancel();
                self.fcm.stop();
                cx.quit();
            }
        }
    }

    fn handle_fcm_event(&mut self, evt: FcmEvent, window: &mut Window, cx: &mut Context<Self>) {
        match evt {
            FcmEvent::StatusChanged(st) => {
                self.fcm_status = st;
                cx.notify();
            }
            FcmEvent::DeviceTokenChanged => {
                self.auto_repair_push_accounts(window, cx);
            }
            FcmEvent::PushReceived(push) => {
                let Some(puuid) = push.puuid.as_deref() else {
                    tracing::warn!("Incoming push missing puuid — dropped");
                    return;
                };
                let matches: Vec<&Account> = self
                    .accounts
                    .iter()
                    .filter(|a| a.riot_id_key() == Some(puuid))
                    .collect();
                if matches.len() > 1 {
                    tracing::debug!(
                        "Incoming push matched {} stored accounts with the same Riot ID; preferring active session",
                        matches.len()
                    );
                }
                let Some(account) = matches
                    .iter()
                    .find(|a| a.has_sso() && !a.is_sso_known_expired())
                    .or_else(|| matches.iter().find(|a| a.has_sso()))
                    .or_else(|| matches.first())
                    .map(|a| (*a).clone())
                else {
                    tracing::warn!("Incoming push matched no stored account");
                    return;
                };

                // Stale guard (180s TTL matching reference main_window.py)
                if let Some(ms) = push.attempted_at {
                    let now_secs = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    let age = now_secs - (ms / 1000);
                    if age > PUSH_TTL_SECS {
                        tracing::debug!("Dropped stale push (age={age}s > {PUSH_TTL_SECS}s)");
                        return;
                    }
                }

                // Deduplicate open prompts by suuid
                if let Some(suuid) = push.suuid.as_ref()
                    && !self.active_prompt_suuids.insert(suuid.clone())
                {
                    tracing::debug!("Dropped duplicate push");
                    return;
                }

                let body =
                    push_notification_body(self.settings.hide_from_capture, &push, &account.name);
                show_toast_notification("Riot login attempt", &body);

                MfaPromptWindow::open(
                    *push,
                    account,
                    self.api.clone(),
                    self.runtime.clone(),
                    self.prompt_done_tx.clone(),
                    self.settings.hide_from_capture,
                    self.settings.reverse_geocode_enabled,
                    cx,
                );
            }
        }
    }

    fn handle_prompt_finished(&mut self, evt: PromptFinishedEvent, cx: &mut Context<Self>) {
        match evt {
            PromptFinishedEvent::Handled {
                suuid,
                account_name,
                location,
                time_text,
                outcome,
            } => {
                if let Some(s) = suuid {
                    self.active_prompt_suuids.remove(&s);
                }
                self.record_push_activity(PushActivityEntry {
                    account_name,
                    outcome,
                    location,
                    time_text,
                });
                if self.window_visible.load(Ordering::Relaxed) {
                    self.show_toast(format!("Login {outcome}"), cx);
                }
            }
            PromptFinishedEvent::Dismissed {
                suuid,
                account_name,
                location,
                time_text,
            } => {
                if let Some(s) = suuid {
                    self.active_prompt_suuids.remove(&s);
                }
                self.record_push_activity(PushActivityEntry {
                    account_name,
                    outcome: "dismissed",
                    location,
                    time_text,
                });
            }
        }
    }

    fn record_push_activity(&mut self, entry: PushActivityEntry) {
        self.push_activity.insert(0, entry);
        self.push_activity.truncate(MAX_PUSH_ACTIVITY);
    }
    fn warn(&mut self, title: &str, message: impl Into<String>, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::Notice {
            title: title.into(),
            message: message.into(),
            is_warning: true,
        });
        cx.notify();
    }

    pub(super) fn modal_is_busy(&self) -> bool {
        matches!(&self.modal, Some(ActiveModal::Export(s)) if s.busy)
            || matches!(&self.modal, Some(ActiveModal::Import(s)) if s.unlocking_backup)
            || matches!(&self.modal, Some(ActiveModal::QrConfirm(s)) if s.busy)
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        if self.modal_is_busy() {
            return;
        }
        if let Some(ActiveModal::Update(state)) = &self.modal {
            state.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.modal = None;
        cx.notify();
    }

    pub fn mark_modal_copied(&mut self, cx: &mut Context<Self>) {
        match self.modal.as_mut() {
            Some(ActiveModal::Share { copied, .. })
            | Some(ActiveModal::ViewSeed { copied, .. })
            | Some(ActiveModal::Error { copied, .. }) => *copied = true,
            _ => {}
        }
        cx.notify();
    }

    pub fn toggle_error_details(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Error { expanded, .. }) = self.modal.as_mut() {
            *expanded = !*expanded;
            cx.notify();
        }
    }

    pub(super) fn confirm_remove_account(&mut self, key: AccountKey, cx: &mut Context<Self>) {
        let Some(removed) = self.edit_accounts(cx, |accounts| accounts.remove(key)) else {
            return;
        };
        self.modal = None;
        self.show_toast(format!("Removed {}", removed.name), cx);
    }
    pub fn vault_dir_display(&self) -> String {
        self.storage.base_dir().display().to_string()
    }

    pub fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.menu_account = None;
        self.settings_scroll_state
            .handle
            .set_offset(Default::default());
        self.modal = Some(ActiveModal::Settings {
            autostart_status: autostart_status(),
            checking_update: false,
            registering_all_push: self.push_repair_all_busy,
        });
        cx.notify();
    }

    pub fn open_activity_modal(&mut self, cx: &mut Context<Self>) {
        self.activity_scroll_state
            .handle
            .set_offset(Default::default());
        self.modal = Some(ActiveModal::Activity);
        cx.notify();
    }

    pub fn fix_autostart_path(&mut self, cx: &mut Context<Self>) {
        match set_autostart_enabled(true) {
            Ok(()) => {
                if let Some(ActiveModal::Settings {
                    autostart_status: status,
                    ..
                }) = self.modal.as_mut()
                {
                    *status = AutostartStatus::EnabledCurrent;
                }
                if let Some(tray) = cx.try_global::<GlobalTray>().and_then(|g| g.0.clone()) {
                    let _ = tray.refresh_menu(cx);
                }
                self.show_toast("Updated Windows startup path", cx);
            }
            Err(err) => {
                self.modal = Some(ActiveModal::Error {
                    title: "Auto-Start Failed".to_string(),
                    message: "Could not update the Windows startup registry entry.".to_string(),
                    details: describe_error(&err),
                    expanded: false,
                    copied: false,
                });
                cx.notify();
            }
        }
    }

    pub fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let next = !is_autostart_enabled();
        match set_autostart_enabled(next) {
            Ok(()) => {
                if let Some(ActiveModal::Settings {
                    autostart_status: status,
                    ..
                }) = self.modal.as_mut()
                {
                    *status = autostart_status();
                }
                if let Some(tray) = cx.try_global::<GlobalTray>().and_then(|g| g.0.clone()) {
                    let _ = tray.refresh_menu(cx);
                }
                self.show_toast(
                    if next {
                        "Auto-start with Windows enabled"
                    } else {
                        "Auto-start with Windows disabled"
                    },
                    cx,
                );
            }
            Err(err) => {
                self.modal = Some(ActiveModal::Error {
                    title: "Auto-Start Failed".to_string(),
                    message: "Could not update the Windows startup registry entry.".to_string(),
                    details: describe_error(&err),
                    expanded: false,
                    copied: false,
                });
                cx.notify();
            }
        }
    }

    pub fn toggle_auto_clear_clipboard(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.auto_clear_clipboard;
        if self.update_settings(|s| s.auto_clear_clipboard = next, cx) {
            cx.notify();
        }
    }

    pub fn toggle_hide_from_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.settings.hide_from_capture;
        if self.update_settings(|s| s.hide_from_capture = next, cx) {
            if let Some(hwnd) = hwnd_from_gpui_window(window) {
                set_exclude_from_capture(hwnd, next);
            }
            self.show_toast(
                if next {
                    "Window hidden from screen capture"
                } else {
                    "Window visible to screen capture"
                },
                cx,
            );
            cx.notify();
        }
    }

    pub fn toggle_reverse_geocode(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.reverse_geocode_enabled;
        if self.update_settings(|s| s.reverse_geocode_enabled = next, cx) {
            cx.notify();
        }
    }

    pub fn browse_custom_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_dialog_busy {
            return;
        }
        self.file_dialog_busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let picked = rfd::AsyncFileDialog::new()
                .set_title("Choose Chromium-based browser executable")
                .add_filter("Executable", &["exe"])
                .pick_file()
                .await
                .map(|h| h.path().to_path_buf());
            let _ = this.update_in(cx, |view, window, cx| {
                view.file_dialog_busy = false;
                window.activate_window();
                if let Some(chosen) = picked {
                    let path_str = chosen.display().to_string();
                    if view.update_settings(|s| s.custom_browser_path = Some(path_str), cx) {
                        view.show_toast("Custom sign-in browser saved", cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn clear_custom_browser(&mut self, cx: &mut Context<Self>) {
        if self.update_settings(|s| s.custom_browser_path = None, cx) {
            self.show_toast("Reset browser to auto-detect", cx);
            cx.notify();
        }
    }

    pub fn open_vault_folder(&self) {
        let _ = std::fs::create_dir_all(self.storage.base_dir());
        let _ = open::that(self.storage.base_dir());
    }
}

impl Focusable for MainWindow {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
fn push_notification_body(
    private: bool,
    push: &crate::core::models::MfaPushPayload,
    account: &str,
) -> String {
    if private {
        "Open the app to review the login request.".into()
    } else {
        format!(
            "Approve or deny the login for {}.",
            push.display_riot_id(account)
        )
    }
}

fn compute_codes(accounts: &[Account]) -> Vec<String> {
    accounts
        .iter()
        .map(|a| get_code(&a.seed).unwrap_or_else(|_| "ERROR".to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::MfaPushPayload;

    #[test]
    fn streamer_mode_redacts_account_name_in_push_notification() {
        let mut push = MfaPushPayload::from_json_map(serde_json::Map::new());
        push.riot_id_game_name = Some("Jett".into());
        push.riot_id_tag_line = Some("NA1".into());
        let public = push_notification_body(false, &push, "Jett#NA1");
        assert!(public.contains("Jett#NA1"));

        let private = push_notification_body(true, &push, "Jett#NA1");
        assert_eq!(private, "Open the app to review the login request.");
        assert!(!private.contains("Jett"));
    }
}
